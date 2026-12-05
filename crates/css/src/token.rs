//! The tokenizer: a subset of CSS Syntax §4 that is sufficient for selectors
//! and declarations. Port of Go `token.go`.

use crate::number::number_len;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TokenKind {
    Eof,
    Whitespace,
    /// A name: `div`, `margin-top`, `red`.
    Ident,
    /// `#name`; the text has no `#`.
    Hash,
    /// `"..."` or `'...'`; the text has no quotes.
    String,
    Number,
    Dimension,
    Percent,
    /// One character that is none of the others.
    Delim,
    Colon,
    Semicolon,
    Comma,
    LBrace,
    RBrace,
    LParen,
    RParen,
}

/// One token. `text` is the source text (for a dimension, the number and the
/// unit); `num` and `unit` are set for a number, a dimension and a percentage.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Token<'a> {
    pub kind: TokenKind,
    pub text: &'a str,
    pub num: f64,
    pub unit: &'a str,
}

impl<'a> Token<'a> {
    fn new(kind: TokenKind, text: &'a str) -> Token<'a> {
        Token {
            kind,
            text,
            num: 0.0,
            unit: "",
        }
    }

    /// The source text of the token: a hash gets its `#` back.
    pub fn source(&self) -> std::borrow::Cow<'a, str> {
        if self.kind == TokenKind::Hash {
            format!("#{}", self.text).into()
        } else {
            self.text.into()
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Tokenizer<'a> {
    pub src: &'a str,
    pub pos: usize,
    /// The start of the last token (after the comments before it).
    pub start: usize,
}

pub(crate) fn is_whitespace(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\n' | b'\r' | 0x0C)
}

/// A byte of a multi-byte character is a name character, so a token never
/// ends in the middle of a character.
fn is_name_start(c: u8) -> bool {
    c == b'_' || c == b'-' || c.is_ascii_alphabetic() || c >= 0x80
}

fn is_name_char(c: u8) -> bool {
    is_name_start(c) || c.is_ascii_digit()
}

/// The value of a number token; 0 for a literal that is out of range (an
/// infinite value makes, for example, the flex loop never end).
fn number_value(s: &str) -> f64 {
    match s.parse::<f64>() {
        Ok(v) if v.is_finite() => v,
        _ => 0.0,
    }
}

impl<'a> Tokenizer<'a> {
    pub fn new(src: &'a str) -> Tokenizer<'a> {
        Tokenizer {
            src,
            pos: 0,
            start: 0,
        }
    }

    /// The input that is not yet consumed.
    #[cfg(test)]
    pub fn rest(&self) -> &'a str {
        &self.src[self.pos..]
    }

    fn byte(&self, at: usize) -> Option<u8> {
        self.src.as_bytes().get(at).copied()
    }

    fn take_while(&mut self, f: impl Fn(u8) -> bool) -> &'a str {
        let start = self.pos;
        while self.byte(self.pos).is_some_and(&f) {
            self.pos += 1;
        }
        &self.src[start..self.pos]
    }

    fn one(&mut self, kind: TokenKind) -> Token<'a> {
        self.pos += 1;
        Token::new(kind, &self.src[self.pos - 1..self.pos])
    }

    pub fn next(&mut self) -> Token<'a> {
        loop {
            self.start = self.pos;
            let Some(c) = self.byte(self.pos) else {
                return Token::new(TokenKind::Eof, "");
            };
            let next = self.byte(self.pos + 1);
            if c == b'/' && next == Some(b'*') {
                self.skip_comment();
                continue;
            }
            return match c {
                _ if is_whitespace(c) => {
                    Token::new(TokenKind::Whitespace, self.take_while(is_whitespace))
                }
                b',' => self.one(TokenKind::Comma),
                b'#' => {
                    self.pos += 1;
                    Token::new(TokenKind::Hash, self.take_while(is_name_char))
                }
                b'"' | b'\'' => self.read_string(c),
                b'+' | b'-' | b'.' | b'0'..=b'9'
                    if number_len(&self.src.as_bytes()[self.pos..]) > 0 =>
                {
                    self.read_numeric()
                }
                _ if is_name_start(c) => {
                    Token::new(TokenKind::Ident, self.take_while(is_name_char))
                }
                b':' => self.one(TokenKind::Colon),
                b';' => self.one(TokenKind::Semicolon),
                b'{' => self.one(TokenKind::LBrace),
                b'}' => self.one(TokenKind::RBrace),
                b'(' => self.one(TokenKind::LParen),
                b')' => self.one(TokenKind::RParen),
                _ => self.one(TokenKind::Delim),
            };
        }
    }

    /// The next token that is not whitespace.
    pub fn next_non_whitespace(&mut self) -> Token<'a> {
        loop {
            let t = self.next();
            if t.kind != TokenKind::Whitespace {
                return t;
            }
        }
    }

    /// A comment with no end goes to the end of the input.
    fn skip_comment(&mut self) {
        self.pos = match self.src[self.pos + 2..].find("*/") {
            Some(i) => self.pos + 2 + i + 2,
            None => self.src.len(),
        };
    }

    fn read_string(&mut self, quote: u8) -> Token<'a> {
        self.pos += 1;
        let text = self.take_while(|c| c != quote);
        if self.pos < self.src.len() {
            self.pos += 1; // the closing quote
        }
        Token::new(TokenKind::String, text)
    }

    fn read_numeric(&mut self) -> Token<'a> {
        let start = self.pos;
        self.pos += number_len(&self.src.as_bytes()[start..]);
        let num_end = self.pos;
        let num = number_value(&self.src[start..num_end]);
        let (kind, unit) = match self.byte(self.pos) {
            Some(b'%') => {
                self.pos += 1;
                (TokenKind::Percent, &self.src[num_end..self.pos])
            }
            Some(c) if is_name_start(c) => (TokenKind::Dimension, self.take_while(is_name_char)),
            _ => (TokenKind::Number, ""),
        };
        Token {
            kind,
            text: &self.src[start..self.pos],
            num,
            unit,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(src: &str) -> Vec<(TokenKind, String)> {
        let mut tz = Tokenizer::new(src);
        let mut out = Vec::new();
        loop {
            let t = tz.next();
            if t.kind == TokenKind::Eof {
                return out;
            }
            out.push((t.kind, t.text.to_string()));
        }
    }

    // Go TestTokenize*.
    #[test]
    fn tokens() {
        use TokenKind::*;
        let got = kinds("div.a#b{margin:-1.5px 50% 0;}/*c*/ 'x\"y' ,(>)");
        let want = [
            (Ident, "div"),
            (Delim, "."),
            (Ident, "a"),
            (Hash, "b"),
            (LBrace, "{"),
            (Ident, "margin"),
            (Colon, ":"),
            (Dimension, "-1.5px"),
            (Whitespace, " "),
            (Percent, "50%"),
            (Whitespace, " "),
            (Number, "0"),
            (Semicolon, ";"),
            (RBrace, "}"),
            (Whitespace, " "),
            (String, "x\"y"),
            (Whitespace, " "),
            (Comma, ","),
            (LParen, "("),
            (Delim, ">"),
            (RParen, ")"),
        ];
        assert_eq!(got.len(), want.len());
        for (g, w) in got.iter().zip(want) {
            assert_eq!((g.0, g.1.as_str()), w);
        }
    }

    #[test]
    fn numbers() {
        let mut tz = Tokenizer::new("1.5em .5 -3 1.2.3px 99999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999999 -. +1e2px 1e");
        let t = tz.next_non_whitespace();
        assert_eq!((t.kind, t.num, t.unit), (TokenKind::Dimension, 1.5, "em"));
        assert_eq!(tz.next_non_whitespace().num, 0.5);
        assert_eq!(tz.next_non_whitespace().num, -3.0);
        // CSS Syntax 3 §4.3.12: a number has one point at most.
        let t = tz.next_non_whitespace();
        assert_eq!((t.kind, t.num, t.text), (TokenKind::Number, 1.2, "1.2"));
        let t = tz.next_non_whitespace();
        assert_eq!((t.num, t.unit, t.text), (0.3, "px", ".3px"));
        // An out of range number is 0.
        assert_eq!(tz.next_non_whitespace().num, 0.0);
        // `-.` is no number.
        let t = tz.next_non_whitespace();
        assert_eq!((t.kind, t.text), (TokenKind::Ident, "-"));
        assert_eq!(tz.next_non_whitespace().kind, TokenKind::Delim);
        let t = tz.next_non_whitespace();
        assert_eq!((t.kind, t.num, t.unit), (TokenKind::Dimension, 100.0, "px"));
        // `e` with no digits is the unit.
        let t = tz.next_non_whitespace();
        assert_eq!((t.kind, t.num, t.unit), (TokenKind::Dimension, 1.0, "e"));
    }

    #[test]
    fn unterminated() {
        assert_eq!(
            kinds("a /* b"),
            [
                (TokenKind::Ident, "a".into()),
                (TokenKind::Whitespace, " ".into())
            ]
        );
        assert_eq!(kinds("'abc"), [(TokenKind::String, "abc".into())]);
        // A multi-byte character is one name.
        assert_eq!(kinds("é1"), [(TokenKind::Ident, "é1".into())]);
    }
}
