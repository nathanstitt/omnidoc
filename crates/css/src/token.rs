//! The tokenizer: a subset of CSS Syntax 3 §4 that is sufficient for
//! selectors and declarations, with escapes (§4.3.7) and url tokens
//! (§4.3.6). Port of Go `token.go`, which had neither.

use std::borrow::Cow;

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
    /// A string with a newline in it; the text is from the quote to the
    /// newline, which is not in it.
    BadString,
    /// An unquoted `url(...)`; the text is all of it, the value is the URL.
    Url,
    /// A `url(...)` with a character that an unquoted URL cannot have.
    BadUrl,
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
/// unit). `value` is the text with each escape decoded: the name of an
/// ident and a hash, the content of a string, the URL of a url token; for
/// the other kinds it is `text`. `num` and `unit` (decoded) are set for a
/// number, a dimension and a percentage.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Token<'a> {
    pub kind: TokenKind,
    pub text: &'a str,
    pub value: Cow<'a, str>,
    pub num: f64,
    pub unit: Cow<'a, str>,
}

impl<'a> Token<'a> {
    fn new(kind: TokenKind, text: &'a str) -> Token<'a> {
        Token {
            kind,
            text,
            value: Cow::Borrowed(text),
            num: 0.0,
            unit: Cow::Borrowed(""),
        }
    }

    fn with_value(kind: TokenKind, text: &'a str, value: Cow<'a, str>) -> Token<'a> {
        Token {
            value,
            ..Token::new(kind, text)
        }
    }

    /// The text of the token in a component list: a hash gets its `#` back,
    /// and a string is its decoded content, with no quotes.
    pub fn source(&self) -> Cow<'a, str> {
        match self.kind {
            TokenKind::Hash => format!("#{}", self.text).into(),
            TokenKind::String => self.value.clone(),
            _ => self.text.into(),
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

/// The source text starts an ident sequence (CSS Syntax 3 §4.3.9): a name
/// start, a valid escape, or a `-` followed by a name start, a `-` or a
/// valid escape. A hash token whose name does is of type "id".
pub(crate) fn starts_ident(src: &str) -> bool {
    let b = src.as_bytes();
    let escape =
        |at: usize| b.get(at) == Some(&b'\\') && !b.get(at + 1).is_some_and(|&c| is_newline(c));
    match b.first() {
        Some(b'-') => b.get(1).is_some_and(|&c| is_name_start(c)) || escape(1),
        Some(&c) if is_name_start(c) => true,
        _ => escape(0),
    }
}

fn is_newline(c: u8) -> bool {
    matches!(c, b'\n' | b'\r' | 0x0C)
}

/// A character that an unquoted URL cannot have (CSS Syntax 3 §4.2,
/// "non-printable code point").
fn is_non_printable(c: u8) -> bool {
    matches!(c, 0..=0x08 | 0x0B | 0x0E..=0x1F | 0x7F)
}

/// The decoded text of a token: a slice of the source until the first
/// escape, then owned.
struct Decoded<'a> {
    src: &'a str,
    /// The start of the source text that is not yet in `owned`.
    run: usize,
    owned: Option<String>,
}

impl<'a> Decoded<'a> {
    fn new(src: &'a str, start: usize) -> Decoded<'a> {
        Decoded {
            src,
            run: start,
            owned: None,
        }
    }

    /// The source text from the run to `at`, then `c`; the run starts
    /// again at `next`. `None` for `c` adds nothing (an escaped newline).
    fn push(&mut self, at: usize, c: Option<char>, next: usize) {
        let owned = self.owned.get_or_insert_with(String::new);
        owned.push_str(&self.src[self.run..at]);
        owned.extend(c);
        self.run = next;
    }

    /// The text up to `end`.
    fn finish(self, end: usize) -> Cow<'a, str> {
        match self.owned {
            None => Cow::Borrowed(&self.src[self.run..end]),
            Some(mut owned) => {
                owned.push_str(&self.src[self.run..end]);
                Cow::Owned(owned)
            }
        }
    }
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
                    let start = self.pos;
                    let name = self.read_name();
                    Token::with_value(TokenKind::Hash, &self.src[start..self.pos], name)
                }
                b'"' | b'\'' => self.read_string(c),
                b'+' | b'-' | b'.' | b'0'..=b'9'
                    if number_len(&self.src.as_bytes()[self.pos..]) > 0 =>
                {
                    self.read_numeric()
                }
                _ if is_name_start(c) || self.is_escape(self.pos) => self.read_ident_like(),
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

    /// A backslash at `at` starts a valid escape: it is not followed by a
    /// newline (CSS Syntax 3 §4.3.8). At the end of the input it is valid
    /// in a name, where it gives U+FFFD.
    fn is_escape(&self, at: usize) -> bool {
        self.byte(at) == Some(b'\\') && !self.byte(at + 1).is_some_and(is_newline)
    }

    /// The character of the escape whose backslash is at `self.pos`
    /// (§4.3.7); `self.pos` goes past it. Up to six hex digits and one
    /// white space after them, or one character. A value of zero, of a
    /// surrogate or above U+10FFFF is U+FFFD, as is the end of the input.
    fn read_escape(&mut self) -> char {
        self.pos += 1;
        let hex = self.src.as_bytes()[self.pos..]
            .iter()
            .take(6)
            .take_while(|c| c.is_ascii_hexdigit())
            .count();
        if hex > 0 {
            let digits = &self.src[self.pos..self.pos + hex];
            self.pos += hex;
            if self.src[self.pos..].starts_with("\r\n") {
                self.pos += 2;
            } else if self.byte(self.pos).is_some_and(is_whitespace) {
                self.pos += 1;
            }
            return u32::from_str_radix(digits, 16)
                .ok()
                .filter(|&v| v != 0)
                .and_then(char::from_u32)
                .unwrap_or(char::REPLACEMENT_CHARACTER);
        }
        match self.src[self.pos..].chars().next() {
            Some(c) => {
                self.pos += c.len_utf8();
                c
            }
            None => char::REPLACEMENT_CHARACTER,
        }
    }

    /// A name (§4.3.12): name characters and escapes.
    fn read_name(&mut self) -> Cow<'a, str> {
        let mut out = Decoded::new(self.src, self.pos);
        loop {
            match self.byte(self.pos) {
                Some(c) if is_name_char(c) => self.pos += 1,
                Some(b'\\') if self.is_escape(self.pos) => {
                    let at = self.pos;
                    let c = self.read_escape();
                    out.push(at, Some(c), self.pos);
                }
                _ => return out.finish(self.pos),
            }
        }
    }

    /// An ident, or a url token for `url(` with no quote (§4.3.4).
    fn read_ident_like(&mut self) -> Token<'a> {
        let start = self.pos;
        let name = self.read_name();
        if name.eq_ignore_ascii_case("url") && self.byte(self.pos) == Some(b'(') {
            let mut arg = self.pos + 1;
            while self.byte(arg).is_some_and(is_whitespace) {
                arg += 1;
            }
            if !matches!(self.byte(arg), Some(b'"' | b'\'')) {
                self.pos = arg;
                return self.read_url(start);
            }
        }
        Token::with_value(TokenKind::Ident, &self.src[start..self.pos], name)
    }

    /// The rest of a url token from its first character that is not white
    /// space (§4.3.6).
    fn read_url(&mut self, start: usize) -> Token<'a> {
        let mut out = Decoded::new(self.src, self.pos);
        loop {
            let at = self.pos;
            match self.byte(at) {
                None => break,
                Some(b')') => {
                    self.pos += 1;
                    let url = out.finish(at);
                    return Token::with_value(TokenKind::Url, &self.src[start..self.pos], url);
                }
                Some(c) if is_whitespace(c) => {
                    while self.byte(self.pos).is_some_and(is_whitespace) {
                        self.pos += 1;
                    }
                    match self.byte(self.pos) {
                        None => return self.url_token(start, out.finish(at)),
                        Some(b')') => {
                            self.pos += 1;
                            return self.url_token(start, out.finish(at));
                        }
                        Some(_) => return self.read_bad_url(start),
                    }
                }
                Some(b'"' | b'\'' | b'(') => return self.read_bad_url(start),
                Some(c) if is_non_printable(c) => return self.read_bad_url(start),
                Some(b'\\') if self.is_escape(at) => {
                    let c = self.read_escape();
                    out.push(at, Some(c), self.pos);
                }
                Some(b'\\') => return self.read_bad_url(start),
                Some(_) => {
                    let c = self.src[at..].chars().next().unwrap_or_default();
                    self.pos += c.len_utf8();
                }
            }
        }
        let url = out.finish(self.pos);
        self.url_token(start, url)
    }

    fn url_token(&self, start: usize, url: Cow<'a, str>) -> Token<'a> {
        Token::with_value(TokenKind::Url, &self.src[start..self.pos], url)
    }

    /// The rest of a bad url: up to its `)`, past escapes (§4.3.14).
    fn read_bad_url(&mut self, start: usize) -> Token<'a> {
        loop {
            match self.byte(self.pos) {
                None => break,
                Some(b')') => {
                    self.pos += 1;
                    break;
                }
                Some(b'\\') if self.is_escape(self.pos) => {
                    self.read_escape();
                }
                Some(_) => self.pos += 1,
            }
        }
        Token::new(TokenKind::BadUrl, &self.src[start..self.pos])
    }

    /// A string (§4.3.5). A newline ends it as a bad string; a backslash
    /// before a newline is a line continuation; a backslash at the end of
    /// the input is nothing.
    fn read_string(&mut self, quote: u8) -> Token<'a> {
        let open = self.pos;
        self.pos += 1;
        let start = self.pos;
        let mut out = Decoded::new(self.src, start);
        loop {
            let at = self.pos;
            match self.byte(at) {
                None => break,
                Some(c) if c == quote => {
                    self.pos += 1;
                    let value = out.finish(at);
                    return Token::with_value(TokenKind::String, &self.src[start..at], value);
                }
                Some(c) if is_newline(c) => {
                    return Token::new(TokenKind::BadString, &self.src[open..at]);
                }
                Some(b'\\') => match self.byte(at + 1) {
                    None => {
                        self.pos += 1;
                        out.push(at, None, self.pos);
                    }
                    Some(c) if is_newline(c) => {
                        let crlf = self.src[at + 1..].starts_with("\r\n");
                        self.pos += if crlf { 3 } else { 2 };
                        out.push(at, None, self.pos);
                    }
                    Some(_) => {
                        let c = self.read_escape();
                        out.push(at, Some(c), self.pos);
                    }
                },
                Some(_) => self.pos += 1,
            }
        }
        let value = out.finish(self.pos);
        Token::with_value(TokenKind::String, &self.src[start..self.pos], value)
    }

    fn read_numeric(&mut self) -> Token<'a> {
        let start = self.pos;
        self.pos += number_len(&self.src.as_bytes()[start..]);
        let num_end = self.pos;
        let num = number_value(&self.src[start..num_end]);
        let (kind, unit) = match self.byte(self.pos) {
            Some(b'%') => {
                self.pos += 1;
                (
                    TokenKind::Percent,
                    Cow::Borrowed(&self.src[num_end..self.pos]),
                )
            }
            Some(c) if is_name_start(c) || self.is_escape(self.pos) => {
                (TokenKind::Dimension, self.read_name())
            }
            _ => (TokenKind::Number, Cow::Borrowed("")),
        };
        let text = &self.src[start..self.pos];
        Token {
            kind,
            text,
            value: Cow::Borrowed(text),
            num,
            unit,
        }
    }
}

/// `\` and the hex code of `c`, with the space that ends a hex escape.
fn push_hex_escape(out: &mut String, c: char) {
    out.push_str(&format!("\\{:x} ", u32::from(c)));
}

/// An ident with the escapes that it needs to be one ident token again
/// (CSSOM "serialize an identifier").
pub(crate) fn serialize_ident(name: &str) -> String {
    serialize_name(name, true)
}

/// The name of a hash token: as an ident, but it can start with a digit.
pub(crate) fn serialize_hash_name(name: &str) -> String {
    serialize_name(name, false)
}

fn serialize_name(name: &str, ident: bool) -> String {
    let mut out = String::new();
    let bytes = name.as_bytes();
    for (i, c) in name.char_indices() {
        let digit_start = ident && c.is_ascii_digit() && (i == 0 || (i == 1 && bytes[0] == b'-'));
        match c {
            '\0' => out.push(char::REPLACEMENT_CHARACTER),
            '\u{1}'..='\u{1F}' | '\u{7F}' => push_hex_escape(&mut out, c),
            _ if digit_start => push_hex_escape(&mut out, c),
            '-' if ident && name.len() == 1 => out.push_str("\\-"),
            _ if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') || !c.is_ascii() => {
                out.push(c)
            }
            _ => {
                out.push('\\');
                out.push(c);
            }
        }
    }
    out
}

/// A string token with this content (CSSOM "serialize a string"): in
/// double quotes, or in single quotes if the content has a double quote
/// and no single quote, so that a value that has no escape keeps none.
pub(crate) fn serialize_string(content: &str) -> String {
    let quote = if content.contains('"') && !content.contains('\'') {
        '\''
    } else {
        '"'
    };
    let mut out = String::from(quote);
    for c in content.chars() {
        match c {
            '\0' => out.push(char::REPLACEMENT_CHARACTER),
            '\u{1}'..='\u{1F}' | '\u{7F}' => push_hex_escape(&mut out, c),
            '\\' => out.push_str("\\\\"),
            _ if c == quote => {
                out.push('\\');
                out.push(c);
            }
            _ => out.push(c),
        }
    }
    out.push(quote);
    out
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
        assert_eq!((t.kind, t.num, &*t.unit), (TokenKind::Dimension, 1.5, "em"));
        assert_eq!(tz.next_non_whitespace().num, 0.5);
        assert_eq!(tz.next_non_whitespace().num, -3.0);
        // CSS Syntax 3 §4.3.12: a number has one point at most.
        let t = tz.next_non_whitespace();
        assert_eq!((t.kind, t.num, t.text), (TokenKind::Number, 1.2, "1.2"));
        let t = tz.next_non_whitespace();
        assert_eq!((t.num, &*t.unit, t.text), (0.3, "px", ".3px"));
        // An out of range number is 0.
        assert_eq!(tz.next_non_whitespace().num, 0.0);
        // `-.` is no number.
        let t = tz.next_non_whitespace();
        assert_eq!((t.kind, t.text), (TokenKind::Ident, "-"));
        assert_eq!(tz.next_non_whitespace().kind, TokenKind::Delim);
        let t = tz.next_non_whitespace();
        assert_eq!(
            (t.kind, t.num, &*t.unit),
            (TokenKind::Dimension, 100.0, "px")
        );
        // `e` with no digits is the unit.
        let t = tz.next_non_whitespace();
        assert_eq!((t.kind, t.num, &*t.unit), (TokenKind::Dimension, 1.0, "e"));
    }

    // CSS Syntax 3 §4.3.7 (escapes), §4.3.5 (strings), §4.3.6 (url).
    #[test]
    fn escapes_and_urls() {
        use TokenKind::*;
        let values = |src: &str| {
            let mut tz = Tokenizer::new(src);
            let mut out = Vec::new();
            loop {
                let t = tz.next();
                match t.kind {
                    Eof => return out,
                    Whitespace => {}
                    _ => out.push((t.kind, t.value.to_string(), t.unit.to_string())),
                }
            }
        };
        let one = |kind, value: &str| (kind, value.to_string(), std::string::String::new());
        // A hex escape ends at a white space, which it takes.
        assert_eq!(values("\\31 0px"), [one(Ident, "10px")]);
        assert_eq!(
            values("r\\65 d a\\:b \\-x"),
            [one(Ident, "red"), one(Ident, "a:b"), one(Ident, "-x")]
        );
        assert_eq!(
            values("\\0 \\110000 \\D800"),
            [one(Ident, "\u{FFFD}\u{FFFD}\u{FFFD}")]
        );
        assert_eq!(
            values("a\\\r\nb"),
            [one(Ident, "a"), one(Delim, "\\"), one(Ident, "b")]
        );
        assert_eq!(values("x\\"), [one(Ident, "x\u{FFFD}")]);
        assert_eq!(values("\\é1"), [one(Ident, "é1")]);
        assert_eq!(
            values("#\\31 0 #a\\.b"),
            [one(Hash, "10"), one(Hash, "a.b")]
        );
        assert_eq!(
            values("1\\70 x"),
            [(Dimension, "1\\70 x".to_string(), "px".to_string())]
        );
        assert_eq!(
            values("\"\\201C x\" 'a\\'b' \"c\\\nd\" \"e\\"),
            [
                one(String, "\u{201C}x"),
                one(String, "a'b"),
                one(String, "cd"),
                one(String, "e")
            ]
        );
        // A newline in a string makes a bad string; the newline is not in it.
        assert_eq!(
            values("\"a\nb\""),
            [one(BadString, "\"a"), one(Ident, "b"), one(String, "")]
        );
        assert_eq!(
            values("url(a;b.png) URL( c\\)d ) url(a/*b*/c) url(\"q\") url("),
            [
                one(Url, "a;b.png"),
                one(Url, "c)d"),
                one(Url, "a/*b*/c"),
                one(Ident, "url"),
                one(LParen, "("),
                one(String, "q"),
                one(RParen, ")"),
                one(Url, ""),
            ]
        );
        for bad in ["url(a b)", "url(a'b)", "url(a(b)", "url(a\\\nb)"] {
            assert_eq!(values(bad), [one(BadUrl, bad)], "{bad}");
        }
        // The rest of a bad url goes to its `)`, past escapes.
        assert_eq!(
            values("url(a b\\)c) d"),
            [one(BadUrl, "url(a b\\)c)"), one(Ident, "d")]
        );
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
