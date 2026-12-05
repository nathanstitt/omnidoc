use std::borrow::Cow;

use crate::error::{malformed, Error};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TokenKind {
    Eof,
    Integer,
    Real,
    /// Literal `(..)` or hex `<..>`; the value is decoded.
    String,
    /// The value has no leading slash and its escapes are decoded.
    Name,
    ArrayOpen,
    ArrayClose,
    DictOpen,
    DictClose,
    /// A bare word: `obj`, `endobj`, `stream`, `R`, `true`, `xref`, ...
    Keyword,
}

#[derive(Debug, Clone)]
pub(crate) struct Token<'a> {
    pub kind: TokenKind,
    /// The decoded bytes of a string or name; the raw text of a keyword or
    /// number.
    pub val: Cow<'a, [u8]>,
    /// The value of an `Integer` or `Real` token.
    pub num: f64,
    /// The byte offset of the start of the token.
    pub pos: usize,
}

impl<'a> Token<'a> {
    fn plain(kind: TokenKind, pos: usize) -> Self {
        Token {
            kind,
            val: Cow::Borrowed(&[]),
            num: 0.0,
            pos,
        }
    }

    pub fn is_keyword(&self, word: &str) -> bool {
        self.kind == TokenKind::Keyword && *self.val == *word.as_bytes()
    }

    /// The integer value. Numbers go through `f64` as in Go, so an integer
    /// above 2^53 loses precision; a value out of range saturates.
    pub fn int(&self) -> i64 {
        self.num as i64
    }
}

/// Tokenizes PDF object syntax from a slice. The position can be set freely.
#[derive(Debug, Clone)]
pub(crate) struct Lexer<'a> {
    pub src: &'a [u8],
    pub pos: usize,
}

pub(crate) fn is_whitespace(b: u8) -> bool {
    matches!(b, 0x00 | 0x09 | 0x0A | 0x0C | 0x0D | 0x20)
}

pub(crate) fn is_delimiter(b: u8) -> bool {
    matches!(
        b,
        b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%'
    )
}

fn is_regular(b: u8) -> bool {
    !is_whitespace(b) && !is_delimiter(b)
}

fn hex_digit(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

impl<'a> Lexer<'a> {
    pub fn new(src: &'a [u8]) -> Self {
        Lexer { src, pos: 0 }
    }

    fn peek_at(&self, offset: usize) -> Option<u8> {
        self.src.get(self.pos + offset).copied()
    }

    /// Advances past whitespace and comments (`%` to the end of the line).
    pub fn skip_space(&mut self) {
        while let Some(b) = self.peek_at(0) {
            if is_whitespace(b) {
                self.pos += 1;
            } else if b == b'%' {
                while self.peek_at(0).is_some_and(|c| c != b'\n' && c != b'\r') {
                    self.pos += 1;
                }
            } else {
                return;
            }
        }
    }

    /// The next token. At the end of the input it is an `Eof` token.
    pub fn next_token(&mut self) -> Result<Token<'a>, Error> {
        self.skip_space();
        let start = self.pos;
        let Some(b) = self.peek_at(0) else {
            return Ok(Token::plain(TokenKind::Eof, start));
        };
        match b {
            b'[' => {
                self.pos += 1;
                Ok(Token::plain(TokenKind::ArrayOpen, start))
            }
            b']' => {
                self.pos += 1;
                Ok(Token::plain(TokenKind::ArrayClose, start))
            }
            b'<' if self.peek_at(1) == Some(b'<') => {
                self.pos += 2;
                Ok(Token::plain(TokenKind::DictOpen, start))
            }
            b'<' => self.lex_hex_string(),
            b'>' if self.peek_at(1) == Some(b'>') => {
                self.pos += 2;
                Ok(Token::plain(TokenKind::DictClose, start))
            }
            b'>' => malformed(format!("unexpected '>' at offset {start}")),
            b'(' => self.lex_literal_string(),
            b'/' => Ok(self.lex_name()),
            // PostScript-calculator delimiters: standalone keywords, so that
            // the parser can skip them.
            b'{' | b'}' => {
                self.pos += 1;
                Ok(self.slice_token(TokenKind::Keyword, start))
            }
            b'+' | b'-' | b'.' | b'0'..=b'9' => self.lex_number(),
            _ => self.lex_keyword(),
        }
    }

    fn slice_token(&self, kind: TokenKind, start: usize) -> Token<'a> {
        Token {
            kind,
            val: Cow::Borrowed(&self.src[start..self.pos]),
            num: 0.0,
            pos: start,
        }
    }

    fn lex_name(&mut self) -> Token<'a> {
        let start = self.pos;
        self.pos += 1; // '/'
        let mut out = Vec::new();
        while let Some(c) = self.peek_at(0).filter(|&c| is_regular(c)) {
            // An escape needs two more bytes; `#` near the end is literal.
            if c == b'#' && self.pos + 2 < self.src.len() {
                let (h1, h2) = (
                    hex_digit(self.src[self.pos + 1]),
                    hex_digit(self.src[self.pos + 2]),
                );
                if let (Some(h1), Some(h2)) = (h1, h2) {
                    out.push(h1 << 4 | h2);
                    self.pos += 3;
                    continue;
                }
            }
            out.push(c);
            self.pos += 1;
        }
        Token {
            kind: TokenKind::Name,
            val: Cow::Owned(out),
            num: 0.0,
            pos: start,
        }
    }

    fn lex_number(&mut self) -> Result<Token<'a>, Error> {
        let start = self.pos;
        let mut is_real = false;
        if matches!(self.src[self.pos], b'+' | b'-') {
            self.pos += 1;
        }
        while let Some(c) = self.peek_at(0) {
            match c {
                b'0'..=b'9' => {}
                b'.' => is_real = true,
                _ => break,
            }
            self.pos += 1;
        }
        let text = &self.src[start..self.pos];
        let Some(num) = parse_number(text) else {
            return malformed(format!(
                "bad number {:?} at offset {start}",
                String::from_utf8_lossy(text)
            ));
        };
        let kind = if is_real {
            TokenKind::Real
        } else {
            TokenKind::Integer
        };
        Ok(Token {
            kind,
            val: Cow::Borrowed(text),
            num,
            pos: start,
        })
    }

    fn lex_keyword(&mut self) -> Result<Token<'a>, Error> {
        let start = self.pos;
        while self.peek_at(0).is_some_and(is_regular) {
            self.pos += 1;
        }
        if self.pos == start {
            // A delimiter that has no other handling. Consume one byte, so
            // that the caller cannot loop on it.
            self.pos += 1;
            return malformed(format!(
                "unexpected byte {:?} at offset {start}",
                self.src[start] as char
            ));
        }
        Ok(self.slice_token(TokenKind::Keyword, start))
    }

    fn lex_literal_string(&mut self) -> Result<Token<'a>, Error> {
        let start = self.pos;
        self.pos += 1; // '('
        let mut out = Vec::new();
        let mut depth = 1;
        while let Some(c) = self.peek_at(0) {
            match c {
                b'\\' => {
                    self.pos += 1;
                    let Some(e) = self.peek_at(0) else {
                        return malformed(format!("unterminated string escape at offset {start}"));
                    };
                    match e {
                        b'n' => out.push(b'\n'),
                        b'r' => out.push(b'\r'),
                        b't' => out.push(b'\t'),
                        b'b' => out.push(0x08),
                        b'f' => out.push(0x0C),
                        b'(' | b')' | b'\\' => out.push(e),
                        // Line continuation: skip the end of line.
                        b'\r' => {
                            if self.peek_at(1) == Some(b'\n') {
                                self.pos += 1;
                            }
                        }
                        b'\n' => {}
                        b'0'..=b'7' => {
                            // Three octal digits at most; a value above 255
                            // wraps.
                            let mut val = u32::from(e - b'0');
                            for _ in 0..2 {
                                match self.peek_at(1) {
                                    Some(d @ b'0'..=b'7') => {
                                        self.pos += 1;
                                        val = val * 8 + u32::from(d - b'0');
                                    }
                                    _ => break,
                                }
                            }
                            out.push(val as u8);
                        }
                        // A backslash before another byte: the byte is literal.
                        _ => out.push(e),
                    }
                    self.pos += 1;
                }
                b'(' => {
                    depth += 1;
                    out.push(c);
                    self.pos += 1;
                }
                b')' => {
                    depth -= 1;
                    self.pos += 1;
                    if depth == 0 {
                        return Ok(Token {
                            kind: TokenKind::String,
                            val: Cow::Owned(out),
                            num: 0.0,
                            pos: start,
                        });
                    }
                    out.push(c);
                }
                _ => {
                    out.push(c);
                    self.pos += 1;
                }
            }
        }
        malformed(format!("unterminated literal string at offset {start}"))
    }

    fn lex_hex_string(&mut self) -> Result<Token<'a>, Error> {
        let start = self.pos;
        self.pos += 1; // '<'
        let mut nibbles = Vec::new();
        while let Some(c) = self.peek_at(0) {
            if c == b'>' {
                self.pos += 1;
                // An odd last digit is read as if a 0 follows it.
                if nibbles.len() % 2 == 1 {
                    nibbles.push(0);
                }
                let out = nibbles.chunks_exact(2).map(|p| p[0] << 4 | p[1]).collect();
                return Ok(Token {
                    kind: TokenKind::String,
                    val: Cow::Owned(out),
                    num: 0.0,
                    pos: start,
                });
            }
            if !is_whitespace(c) {
                let Some(h) = hex_digit(c) else {
                    return malformed(format!(
                        "bad hex digit {:?} at offset {}",
                        c as char, self.pos
                    ));
                };
                nibbles.push(h);
            }
            self.pos += 1;
        }
        malformed(format!("unterminated hex string at offset {start}"))
    }
}

/// Parses a numeric token: an optional sign, then digits and dots. PDF number
/// syntax in real files is loose, so a lone sign or dot is 0.
///
/// `None` if the text has more than one dot, or if the value is too large for
/// a float (Go `strconv.ParseFloat` gives a range error there).
pub(crate) fn parse_number(text: &[u8]) -> Option<f64> {
    let s = std::str::from_utf8(text).ok()?;
    if s.is_empty() {
        return None;
    }
    if let Ok(i) = s.parse::<i64>() {
        return Some(i as f64);
    }
    let (negative, rest) = match s.as_bytes()[0] {
        b'+' => (false, &s[1..]),
        b'-' => (true, &s[1..]),
        _ => (false, s),
    };
    if rest.is_empty() || rest == "." {
        return Some(0.0);
    }
    // The lexer gives only digits and dots here. Reject each other form that
    // `f64::from_str` accepts ("inf", "nan", an exponent).
    if !rest.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return None;
    }
    let f = rest.parse::<f64>().ok().filter(|f| f.is_finite())?;
    Some(if negative { -f } else { f })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers() {
        assert_eq!(parse_number(b"12"), Some(12.0));
        assert_eq!(parse_number(b"+12"), Some(12.0));
        assert_eq!(parse_number(b"-12"), Some(-12.0));
        assert_eq!(parse_number(b"-.5"), Some(-0.5));
        assert_eq!(parse_number(b"5."), Some(5.0));
        assert_eq!(parse_number(b"."), Some(0.0));
        assert_eq!(parse_number(b"-"), Some(0.0));
        assert_eq!(parse_number(b"+."), Some(0.0));
        assert_eq!(parse_number(b"1.2.3"), None);
        assert_eq!(parse_number(b""), None);
        // An integer too large for i64 becomes a float.
        assert_eq!(parse_number(b"99999999999999999999"), Some(1e20));
        assert_eq!(
            parse_number("9".repeat(400).as_bytes()),
            None,
            "range error"
        );
    }

    fn kinds(src: &[u8]) -> Vec<TokenKind> {
        let mut lex = Lexer::new(src);
        let mut out = Vec::new();
        loop {
            let t = lex.next_token().unwrap();
            out.push(t.kind);
            if t.kind == TokenKind::Eof {
                return out;
            }
        }
    }

    #[test]
    fn token_kinds() {
        use TokenKind::*;
        assert_eq!(
            kinds(b"<< /A [1 2.0 (s) <4142>] >> obj % c\n{ }"),
            [
                DictOpen, Name, ArrayOpen, Integer, Real, String, String, ArrayClose, DictClose,
                Keyword, Keyword, Keyword, Eof
            ]
        );
    }

    #[test]
    fn strings_and_names() {
        let val = |src: &[u8]| Lexer::new(src).next_token().unwrap().val.into_owned();
        assert_eq!(
            val(b"(a\\(b\\)c (nested) \\101\\7x\\\nz)"),
            b"a(b)c (nested) A\x07xz"
        );
        assert_eq!(val(b"(\\777)"), [0xFF], "octal wraps");
        assert_eq!(val(b"<41 4>"), b"A@");
        assert_eq!(val(b"/A#20B#"), b"A B#");
        assert!(Lexer::new(b"(open").next_token().is_err());
        assert!(Lexer::new(b"<4G>").next_token().is_err());
        assert!(Lexer::new(b")").next_token().is_err());
    }
}
