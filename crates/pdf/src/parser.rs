use std::collections::VecDeque;
use std::sync::Arc;

use crate::error::{malformed, Error, Malformed};
use crate::lexer::{is_whitespace, Lexer, Token, TokenKind};
use crate::object::{int_value, Dict, Name, Object, Reference, Stream};

/// The limit on the nesting of arrays and dictionaries. Nesting is parsed by
/// recursion, so a depth with no limit is a stack with no limit. 256 is far
/// more than a real document has.
const MAX_OBJECT_DEPTH: usize = 256;

/// Parses objects from a lexer. The `N G R` reference form needs a small
/// lookahead buffer.
#[derive(Debug, Clone)]
pub(crate) struct ObjParser<'a> {
    pub lex: Lexer<'a>,
    buffered: VecDeque<Token<'a>>,
    depth: usize,
}

impl<'a> ObjParser<'a> {
    pub(crate) fn new(src: &'a [u8]) -> Self {
        ObjParser {
            lex: Lexer::new(src),
            buffered: VecDeque::new(),
            depth: 0,
        }
    }

    fn peek(&mut self) -> Result<&Token<'a>, Error> {
        if self.buffered.is_empty() {
            let t = self.lex.next_token()?;
            self.buffered.push_back(t);
        }
        Ok(&self.buffered[0])
    }

    pub(crate) fn take(&mut self) -> Result<Token<'a>, Error> {
        match self.buffered.pop_front() {
            Some(t) => Ok(t),
            None => self.lex.next_token(),
        }
    }

    /// Parses one object value. An integer that `G R` does not follow is an
    /// `Integer`.
    pub(crate) fn parse_object(&mut self) -> Result<Object, Error> {
        let t = self.take()?;
        self.parse_from_token(t)
    }

    fn parse_from_token(&mut self, t: Token<'a>) -> Result<Object, Error> {
        match t.kind {
            TokenKind::Eof => malformed(Malformed::UnexpectedEof),
            TokenKind::Integer => self.parse_integer_or_ref(t),
            TokenKind::Real => Ok(Object::Real(t.num)),
            TokenKind::String => Ok(Object::String(t.val.into_owned())),
            TokenKind::Name => Ok(Object::Name(Name(t.val.into_owned()))),
            TokenKind::ArrayOpen => self.parse_array(),
            TokenKind::DictOpen => self.parse_dict_or_stream(),
            TokenKind::Keyword => match &*t.val {
                b"true" => Ok(Object::Boolean(true)),
                b"false" => Ok(Object::Boolean(false)),
                b"null" => Ok(Object::Null),
                other => malformed(Malformed::UnexpectedKeyword {
                    keyword: String::from_utf8_lossy(other).into_owned(),
                    offset: t.pos,
                }),
            },
            TokenKind::ArrayClose => malformed(Malformed::UnexpectedClose {
                token: "]",
                offset: t.pos,
            }),
            TokenKind::DictClose => malformed(Malformed::UnexpectedClose {
                token: ">>",
                offset: t.pos,
            }),
        }
    }

    /// An integer, or an indirect reference `N G R`. It looks two tokens
    /// ahead; an error in those tokens is an error here.
    fn parse_integer_or_ref(&mut self, first: Token<'a>) -> Result<Object, Error> {
        let t2 = self.take()?;
        if t2.kind == TokenKind::Integer {
            let t3 = self.take()?;
            if t3.is_keyword("R") {
                return Ok(Object::Reference(Reference {
                    number: first.int(),
                    generation: t2.int(),
                }));
            }
            self.buffered.push_front(t3);
        }
        self.buffered.push_front(t2);
        Ok(Object::Integer(first.int()))
    }

    pub(crate) fn parse_array(&mut self) -> Result<Object, Error> {
        if self.depth >= MAX_OBJECT_DEPTH {
            return malformed(Malformed::Nesting {
                what: "array",
                limit: MAX_OBJECT_DEPTH,
            });
        }
        self.depth += 1;
        let result = self.parse_array_body();
        self.depth -= 1;
        result
    }

    fn parse_array_body(&mut self) -> Result<Object, Error> {
        let mut arr = Vec::new();
        loop {
            let t = self.take()?;
            match t.kind {
                TokenKind::ArrayClose => return Ok(Object::Array(Arc::new(arr))),
                TokenKind::Eof => return malformed(Malformed::UnterminatedArray),
                _ => arr.push(self.parse_from_token(t)?),
            }
        }
    }

    pub(crate) fn parse_dict_or_stream(&mut self) -> Result<Object, Error> {
        if self.depth >= MAX_OBJECT_DEPTH {
            return malformed(Malformed::Nesting {
                what: "dictionary",
                limit: MAX_OBJECT_DEPTH,
            });
        }
        self.depth += 1;
        let result = self.parse_dict_body();
        self.depth -= 1;
        let dict = result?;

        // "stream" can follow a dictionary.
        if self.peek()?.is_keyword("stream") {
            self.take()?;
            return self.parse_stream_body(dict);
        }
        Ok(Object::Dict(Arc::new(dict)))
    }

    fn parse_dict_body(&mut self) -> Result<Dict, Error> {
        let mut dict = Dict::new();
        loop {
            let t = self.take()?;
            match t.kind {
                TokenKind::DictClose => return Ok(dict),
                TokenKind::Eof => return malformed(Malformed::UnterminatedDict),
                TokenKind::Name => {
                    let val = self.parse_object()?;
                    dict.insert(Name(t.val.into_owned()), val);
                }
                _ => return malformed(Malformed::DictKey(t.pos)),
            }
        }
    }

    /// Reads the raw stream bytes after the `stream` keyword: CRLF or LF, the
    /// bytes, then `endstream`. A literal `/Length` is used if `endstream`
    /// follows it; if not, the body ends at the first `endstream`.
    fn parse_stream_body(&mut self, dict: Dict) -> Result<Object, Error> {
        const ENDSTREAM: &[u8] = b"endstream";
        let src = self.lex.src;
        let mut pos = self.lex.pos;
        if !self.buffered.is_empty() {
            return malformed(Malformed::BufferedTokens);
        }
        if src.get(pos) == Some(&b'\r') {
            pos += 1;
        }
        if src.get(pos) == Some(&b'\n') {
            pos += 1;
        }
        let start = pos;
        let stream = |raw: &[u8]| {
            Object::Stream(Arc::new(Stream {
                dict: Arc::new(dict.clone()),
                raw: raw.to_vec(),
            }))
        };

        // `/Length` comes from the file: compare it with the remaining
        // length, so that the sum cannot overflow.
        let length = dict
            .get("Length")
            .and_then(int_value)
            .and_then(|n| usize::try_from(n).ok());
        if let Some(n) = length.filter(|&n| n <= src.len() - start) {
            let end = start + n;
            let after = end + src[end..].iter().take_while(|&&b| is_whitespace(b)).count();
            if src[after..].starts_with(ENDSTREAM) {
                self.lex.pos = after + ENDSTREAM.len();
                return Ok(stream(&src[start..end]));
            }
        }

        let Some(rel) = find(&src[start..], ENDSTREAM) else {
            return malformed(Malformed::NoEndstream(start));
        };
        let idx = start + rel;
        // Remove one end of line before `endstream`.
        let mut end = idx;
        if end > start && src[end - 1] == b'\n' {
            end -= 1;
        }
        if end > start && src[end - 1] == b'\r' {
            end -= 1;
        }
        self.lex.pos = idx + ENDSTREAM.len();
        Ok(stream(&src[start..end]))
    }
}

/// The offset of the first occurrence of `needle`.
pub(crate) fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

/// The offset of the last occurrence of `needle`.
pub(crate) fn rfind(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).rposition(|w| w == needle)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(src: &[u8]) -> Result<Object, Error> {
        ObjParser::new(src).parse_object()
    }

    #[test]
    fn reference_or_integers() {
        assert_eq!(
            parse(b"12 0 R").unwrap(),
            Object::Reference(Reference {
                number: 12,
                generation: 0
            })
        );
        assert_eq!(parse(b"12 0 obj").unwrap(), Object::Integer(12));
        let Object::Array(a) = parse(b"[1 2 3 0 R 4]").unwrap() else {
            panic!()
        };
        assert_eq!(a.len(), 4);
        assert_eq!(
            a[2],
            Object::Reference(Reference {
                number: 3,
                generation: 0
            })
        );
    }

    #[test]
    fn dict_last_key_wins() {
        let Object::Dict(d) = parse(b"<< /A 1 /A 2 /B null >>").unwrap() else {
            panic!()
        };
        assert_eq!(d.get("A"), Some(&Object::Integer(2)));
        assert_eq!(d.get("B"), Some(&Object::Null));
        assert_eq!(d.get("C"), None);
    }

    #[test]
    fn stream_with_and_with_no_length() {
        let Object::Stream(s) = parse(b"<< /Length 3 >>\nstream\nabc\nendstream").unwrap() else {
            panic!()
        };
        assert_eq!(s.raw, b"abc");
        // A wrong length: the body ends at the first endstream.
        let Object::Stream(s) = parse(b"<< /Length 99 >> stream\r\nabcd\r\nendstream").unwrap()
        else {
            panic!()
        };
        assert_eq!(s.raw, b"abcd");
        // A length near the integer limit must not overflow.
        let Object::Stream(s) =
            parse(b"<< /Length 9223372036854775807 >> stream\nx\nendstream").unwrap()
        else {
            panic!()
        };
        assert_eq!(s.raw, b"x");
        assert!(parse(b"<< >> stream\nabc").is_err());
    }

    #[test]
    fn nesting_limit() {
        let deep = |n: usize| [b"[".repeat(n), b"]".repeat(n)].concat();
        assert!(parse(&deep(256)).is_ok());
        assert!(parse(&deep(257)).is_err());
        assert!(parse(&b"<</A ".repeat(300)).is_err());
    }
}
