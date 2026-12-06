//! Stylesheets and declaration lists. Port of Go `parse.go`.

use crate::fontface::{parse_font_face, FontFace};
use crate::media::{media_from_prelude, Media};
use crate::page::{parse_page_rule, PageRule};
use crate::selector::{parse_selector_list, Selector};
use std::borrow::Cow;

use crate::number::number_len;
use crate::token::{serialize_hash_name, serialize_ident, serialize_string, TokenKind, Tokenizer};
use crate::util::has_fold_prefix;

/// One `property: value` of a rule body. The value is text; the cascade
/// reads it, so a property that is not known is kept.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Declaration {
    pub property: String,
    pub value: String,
    pub important: bool,
}

/// A style rule: selectors and declarations, and the media type of the
/// `@media` block that it is in.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Rule {
    pub selectors: Vec<Selector>,
    pub declarations: Vec<Declaration>,
    pub media: Media,
}

/// A selector that was dropped, or an `@font-face` descriptor that has no
/// effect, because this engine does not have the construct.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct UnsupportedSelector {
    /// A short name of the CSS feature, for a log message.
    pub construct: String,
    /// The source text.
    pub selector: String,
    /// A descriptor, not a selector: the rule stays in effect.
    pub descriptor: bool,
}

/// A parsed stylesheet, in source order (the cascade uses the order).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Stylesheet {
    pub rules: Vec<Rule>,
    pub font_faces: Vec<FontFace>,
    pub pages: Vec<PageRule>,
    /// The constructs that made a selector of this sheet be dropped; each
    /// (construct, selector) one time, 64 at most. A dropped selector never
    /// matches, with no other sign, so a caller with a logger reports
    /// these.
    pub unsupported: Vec<UnsupportedSelector>,
}

const MAX_UNSUPPORTED_SELECTORS: usize = 64;
const MAX_MEDIA_NESTING: usize = 64;

impl Stylesheet {
    /// Parses a stylesheet. A malformed rule and an at-rule that is not
    /// known are skipped with their block; the rest of the sheet stays.
    pub fn parse(src: &str) -> Stylesheet {
        Stylesheet::parse_nested(src, 0)
    }

    /// `depth` counts `@media` blocks around the text. Go has no limit (its
    /// stack grows); here a block that is nested too deeply is ignored.
    fn parse_nested(src: &str, depth: usize) -> Stylesheet {
        let mut sheet = Stylesheet::default();
        let mut scanner = RuleScanner { src, pos: 0 };
        while let Some((prelude, body)) = scanner.next_rule() {
            let prelude = prelude.trim();
            if prelude.is_empty() {
                continue;
            }
            if !prelude.starts_with('@') {
                let (selectors, diag) = parse_selector_list(prelude);
                sheet.add_unsupported(diag.into_iter().map(|(construct, selector)| {
                    UnsupportedSelector {
                        construct: construct.to_string(),
                        selector,
                        descriptor: false,
                    }
                }));
                if !selectors.is_empty() {
                    let declarations = parse_declarations(&body);
                    sheet.rules.push(Rule {
                        selectors,
                        declarations,
                        media: Media::All,
                    });
                }
            } else if prelude.eq_ignore_ascii_case("@font-face") {
                if let Some((face, diag)) = parse_font_face(&parse_declarations(&body)) {
                    sheet.font_faces.push(face);
                    sheet.add_unsupported(diag);
                }
            } else if let Some(rest) = at_keyword(prelude, "@page") {
                let order = sheet.pages.len() as i64;
                sheet.pages.push(parse_page_rule(rest, &body, order));
            } else if let Some(rest) =
                at_keyword(prelude, "@media").filter(|_| depth < MAX_MEDIA_NESTING)
            {
                // The body is a stylesheet. Its rules get the media type of
                // this block; a rule of a nested block keeps its own.
                let media = media_from_prelude(rest);
                let inner = Stylesheet::parse_nested(&body, depth + 1);
                sheet.rules.extend(inner.rules.into_iter().map(|mut r| {
                    if r.media == Media::All {
                        r.media = media;
                    }
                    r
                }));
                sheet.font_faces.extend(inner.font_faces);
                sheet.pages.extend(inner.pages);
                sheet.add_unsupported(inner.unsupported);
            }
            // The block of each other at-rule is consumed and ignored.
        }
        sheet
    }

    fn add_unsupported(&mut self, diag: impl IntoIterator<Item = UnsupportedSelector>) {
        for d in diag {
            if self.unsupported.len() >= MAX_UNSUPPORTED_SELECTORS {
                return;
            }
            if !self.unsupported.contains(&d) {
                self.unsupported.push(d);
            }
        }
    }

    /// The rules that apply in a media context: those for each context and
    /// those for `media`.
    pub fn rules_for_media(&self, media: Media) -> Vec<Rule> {
        self.rules
            .iter()
            .filter(|r| r.media == Media::All || r.media == media)
            .cloned()
            .collect()
    }
}

/// The text after an at-keyword, trimmed; `None` if the prelude starts with
/// a longer keyword (`@page-break`).
fn at_keyword<'a>(prelude: &'a str, keyword: &str) -> Option<&'a str> {
    if !has_fold_prefix(prelude, keyword) {
        return None;
    }
    let rest = &prelude[keyword.len()..];
    match rest.as_bytes().first() {
        None => Some(""),
        Some(b' ' | b'\t' | b'\n' | b'\r' | 0x0C | b':') => Some(rest.trim()),
        Some(_) => None,
    }
}

/// Gives the (prelude, body) of each top-level `{...}` block. Comments are
/// removed from the two, so a brace in a comment has no effect.
pub(crate) struct RuleScanner<'a> {
    pub src: &'a str,
    pub pos: usize,
}

impl RuleScanner<'_> {
    fn at(&self, c: u8) -> bool {
        self.src.as_bytes().get(self.pos) == Some(&c)
    }

    fn at_comment(&self) -> bool {
        self.src.as_bytes().get(self.pos..self.pos + 2) == Some(b"/*")
    }

    /// A comment with no end goes to the end of the input.
    fn skip_comment(&mut self) {
        self.pos = match self.src[self.pos + 2..].find("*/") {
            Some(i) => self.pos + 2 + i + 2,
            None => self.src.len(),
        };
    }

    pub fn next_rule(&mut self) -> Option<(String, String)> {
        let mut prelude = String::new();
        let mut span = self.pos;
        while self.pos < self.src.len() {
            if self.at_comment() {
                prelude.push_str(&self.src[span..self.pos]);
                self.skip_comment();
                span = self.pos;
            } else if self.at(b'{') {
                prelude.push_str(&self.src[span..self.pos]);
                self.pos += 1;
                return Some((prelude, self.read_body()));
            } else {
                self.pos += 1;
            }
        }
        None
    }

    /// The text up to the closing brace of the block. Nested braces are
    /// counted, so the block of an at-rule is consumed whole.
    fn read_body(&mut self) -> String {
        let mut body = String::new();
        let mut span = self.pos;
        let mut depth = 0u32;
        while self.pos < self.src.len() {
            if self.at_comment() {
                body.push_str(&self.src[span..self.pos]);
                self.skip_comment();
                span = self.pos;
                continue;
            }
            if self.at(b'{') {
                depth += 1;
            } else if self.at(b'}') {
                if depth == 0 {
                    body.push_str(&self.src[span..self.pos]);
                    self.pos += 1;
                    return body;
                }
                depth -= 1;
            }
            self.pos += 1;
        }
        body.push_str(&self.src[span..self.pos]); // a body with no end
        body
    }
}

/// The declarations of a list as text, with the comments removed: the list
/// is split at each `;` that is not in a string, a function or a block
/// (CSS Syntax 3 §5.4.5, "consume a list of declarations"). A declaration
/// with a bad string or a bad URL is dropped: no property accepts one.
fn split_declarations(body: &str) -> Vec<String> {
    let mut tz = Tokenizer::new(body);
    let mut chunks = Vec::new();
    let mut chunk = String::new();
    let mut bad = false;
    // The closing token of each open block, innermost last.
    let mut open: Vec<&str> = Vec::new();
    loop {
        let tok = tz.next();
        match tok.kind {
            TokenKind::Eof => break,
            TokenKind::Semicolon if open.is_empty() => {
                if !std::mem::take(&mut bad) {
                    chunks.push(std::mem::take(&mut chunk));
                }
                chunk.clear();
                continue;
            }
            TokenKind::BadString | TokenKind::BadUrl => bad = true,
            TokenKind::LParen => open.push(")"),
            TokenKind::LBrace => open.push("}"),
            TokenKind::Delim if tok.text == "[" => open.push("]"),
            TokenKind::RParen | TokenKind::RBrace | TokenKind::Delim
                if open.last() == Some(&tok.text) =>
            {
                open.pop();
            }
            _ => {}
        }
        chunk.push_str(&body[tz.start..tz.pos]);
    }
    if !bad {
        chunks.push(chunk);
    }
    chunks
}

/// Parses a declaration list: the body of a rule or the value of a `style`
/// attribute. A declaration with no colon, no property or no value is
/// dropped; the others stay.
///
/// `!important` is recognized as the end of the value, in each case;
/// `! important` is not.
pub fn parse_declarations(body: &str) -> Vec<Declaration> {
    const BANG: &str = "!important";
    let mut out = Vec::new();
    for chunk in split_declarations(body) {
        let Some((prop, val)) = chunk.trim().split_once(':') else {
            continue;
        };
        let (prop, mut val) = (prop.trim(), val.trim());
        if prop.is_empty() || val.is_empty() {
            continue;
        }
        let cut = val.len().saturating_sub(BANG.len());
        let important = val.as_bytes()[cut..].eq_ignore_ascii_case(BANG.as_bytes());
        if important {
            // The bytes before an ASCII suffix end at a character boundary.
            val = val[..cut].trim();
            if val.is_empty() {
                continue;
            }
        }
        let Some(value) = normalize_value(val) else {
            continue;
        };
        let prop = decode_ident(prop);
        // A property name has no case, but a custom property name has:
        // `--Foo` and `--foo` are two properties.
        let property = if crate::is_custom_property(&prop) {
            prop.into_owned()
        } else {
            prop.to_ascii_lowercase()
        };
        out.push(Declaration {
            property,
            value,
            important,
        });
    }
    out
}

/// The name of `s` if all of it is one ident, with its escapes decoded;
/// else `s`.
fn decode_ident(s: &str) -> Cow<'_, str> {
    let mut tz = Tokenizer::new(s);
    let tok = tz.next();
    if tok.kind == TokenKind::Ident && tz.pos == s.len() {
        tok.value
    } else {
        Cow::Borrowed(s)
    }
}

/// A declaration value with each escape decoded where the value stays the
/// same tokens (CSS Syntax 3 §4.3.7), so that the value grammars, which
/// read text, see `red` for `r\65 d`; an ident, a hash and a unit keep
/// the escapes that they need. An unquoted URL becomes a quoted one, so
/// that the text in it is a string to the value grammars. `None` if the
/// value has a bad string or a bad URL, which no property accepts.
fn normalize_value(value: &str) -> Option<String> {
    let mut tz = Tokenizer::new(value);
    let mut out = String::with_capacity(value.len());
    loop {
        let tok = tz.next();
        let source = &value[tz.start..tz.pos];
        let escaped = source.contains('\\');
        match tok.kind {
            TokenKind::Eof => return Some(out),
            TokenKind::BadString | TokenKind::BadUrl => return None,
            TokenKind::Url => {
                out.push_str("url(");
                out.push_str(&serialize_string(&tok.value));
                out.push(')');
            }
            TokenKind::String if escaped => out.push_str(&serialize_string(&tok.value)),
            TokenKind::Ident if escaped => out.push_str(&serialize_ident(&tok.value)),
            TokenKind::Hash if escaped => {
                out.push('#');
                out.push_str(&serialize_hash_name(&tok.value));
            }
            TokenKind::Dimension if escaped => {
                out.push_str(&tok.text[..number_len(tok.text.as_bytes())]);
                let unit = serialize_ident(&tok.unit);
                // A unit that starts with `e` would make an exponent.
                match unit.strip_prefix(['e', 'E']) {
                    Some(rest) => {
                        out.push_str(if unit.starts_with('e') {
                            "\\65 "
                        } else {
                            "\\45 "
                        });
                        out.push_str(rest);
                    }
                    None => out.push_str(&unit),
                }
            }
            _ => out.push_str(source),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decl(p: &str, v: &str, important: bool) -> Declaration {
        Declaration {
            property: p.into(),
            value: v.into(),
            important,
        }
    }

    // Go TestParseDeclarations*.
    #[test]
    fn declarations() {
        let got = parse_declarations(" Color : RED ; margin:0 auto!IMPORTANT; --Foo: a b ;bad; :x; y:; z: !important;/*c*/fill:green/*c*/");
        assert_eq!(
            got,
            [
                decl("color", "RED", false),
                decl("margin", "0 auto", true),
                decl("--Foo", "a b", false),
                decl("fill", "green", false)
            ]
        );
        assert_eq!(parse_declarations("a:b /* open"), [decl("a", "b", false)]);
        assert_eq!(
            parse_declarations("a:url(x!important.png)"),
            [decl("a", "url(\"x!important.png\")", false)]
        );
    }

    // CSS Syntax 3 §4.3.7 and §4.3.6: a value is kept with each escape
    // decoded where the tokens stay the same (an ident that needs an
    // escape keeps one), and an unquoted URL as a string. A value with a bad
    // string or a bad URL is not valid for any property.
    #[test]
    fn escapes_and_urls_in_declarations() {
        assert_eq!(
            parse_declarations(
                "col\\6f r: r\\65 d; content: \"\\201C\" '\\'' \"a\\\"b'\" 'c\\\\'; width: \\31 0px; \
                 b: url(a/*b*/c) url( d\\)e ) url(\"f\") #\\66 00 1\\70 x"
            ),
            [
                decl("color", "red", false),
                decl("content", "\"\u{201C}\" \"'\" \"a\\\"b'\" \"c\\\\\"", false),
                decl("width", "\\31 0px", false),
                decl(
                    "b",
                    "url(\"a/*b*/c\") url(\"d)e\") url(\"f\") #f00 1px",
                    false
                ),
            ]
        );
        assert_eq!(
            parse_declarations("a: \"x\n; b: c; d: url(e f); g: h"),
            [decl("b", "c", false), decl("g", "h", false)]
        );
        assert_eq!(
            parse_declarations("content: \"a;\\\"b\"; c: \"\\a\""),
            [
                decl("content", "'a;\"b'", false),
                decl("c", "\"\\a \"", false)
            ]
        );
    }

    // CSS Syntax 3 §5.4.5: a `;` in a string, a function or a block does not
    // end the declaration. A comment in a string is text.
    #[test]
    fn declarations_split_at_top_level_semicolons() {
        assert_eq!(
            parse_declarations(
                "background: url(a;b.png) red; content: \"x;/*y*/\"; c: f(g; h) [i;j] {k;l}; d:e"
            ),
            [
                decl("background", "url(\"a;b.png\") red", false),
                decl("content", "\"x;/*y*/\"", false),
                decl("c", "f(g; h) [i;j] {k;l}", false),
                decl("d", "e", false)
            ]
        );
        assert_eq!(
            parse_declarations("a: b/*;*/c; d: 'e;"),
            [decl("a", "bc", false), decl("d", "'e;", false)]
        );
    }

    // Go TestParse*.
    #[test]
    fn sheets() {
        let sheet = Stylesheet::parse(
            "p, a > b { color: red } /* { */ @import url(x); div{margin:0}\
             @media print { p { color: blue } @media screen { q { x: y } } }\
             @font-face { font-family: F; src: url(f.woff2) } @page :first { margin: 1in }\
             @supports (x) { r { a: b } } @PAGE-break { } s { ",
        );
        let media: Vec<_> = sheet.rules.iter().map(|r| r.media).collect();
        // `@import url(x); div` is the prelude of one at-rule that is not
        // known, so the `div` block is consumed with it.
        assert_eq!(media, [Media::All, Media::Print, Media::Screen, Media::All]);
        assert_eq!(sheet.rules[0].selectors.len(), 1);
        assert_eq!(sheet.unsupported.len(), 1);
        assert_eq!(sheet.unsupported[0].construct, "child combinator (>)");
        assert_eq!((sheet.font_faces.len(), sheet.pages.len()), (1, 1));
        assert_eq!(sheet.rules_for_media(Media::Screen).len(), 3);
        assert_eq!(sheet.rules[3].declarations, []);
        // Deep nesting does not use the stack without limit.
        let deep = format!(
            "{}p {{ color: red }}{}",
            "@media print {".repeat(100_000),
            "}".repeat(100_000)
        );
        assert!(Stylesheet::parse(&deep).rules.is_empty());
        let nested = format!(
            "{}p {{ color: red }}{}",
            "@media print {".repeat(10),
            "}".repeat(10)
        );
        assert_eq!(Stylesheet::parse(&nested).rules.len(), 1);
    }

    #[test]
    fn at_keywords() {
        assert_eq!(at_keyword("@page", "@page"), Some(""));
        assert_eq!(at_keyword("@PAGE :first", "@page"), Some(":first"));
        assert_eq!(at_keyword("@page:first", "@page"), Some(":first"));
        assert_eq!(at_keyword("@page-break", "@page"), None);
        assert_eq!(at_keyword("@pag", "@page"), None);
    }
}
