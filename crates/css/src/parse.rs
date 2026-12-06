//! Stylesheets and declaration lists.

use crate::fontface::{parse_font_face, FontFace};
use crate::import::{parse_import, Import};
use crate::media::{media_from_prelude, Media};
use crate::page::{parse_page_rule, PageRule};
use crate::selector::{parse_selector_list, Selector};
use std::borrow::Cow;

use crate::number::number_len;
use crate::token::{
    serialize_hash_name, serialize_ident, serialize_string, starts_ident, TokenKind, Tokenizer,
};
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
    /// The `@import` rules, in source order. The caller loads them: their
    /// rules come before the rules of this sheet (CSS Cascade 4 §2.1).
    pub imports: Vec<Import>,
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

    /// `depth` counts `@media` blocks around the text. A block that is nested
    /// too deeply is ignored.
    fn parse_nested(src: &str, depth: usize) -> Stylesheet {
        let mut sheet = Stylesheet::default();
        let mut scanner = RuleScanner { src, pos: 0 };
        // An `@import` after a rule other than `@charset`, an `@layer`
        // statement and `@import` is not valid (CSS Cascade 4 §2.1).
        let mut imports_allowed = depth == 0;
        while let Some((prelude, body)) = scanner.next_rule() {
            let prelude = prelude.trim();
            if prelude.is_empty() {
                continue;
            }
            if let Some(rest) = at_keyword(prelude, "@import") {
                if let Some(import) = parse_import(rest).filter(|_| imports_allowed) {
                    sheet.imports.push(import);
                }
                continue;
            }
            let statement = |k| at_keyword(prelude, k).is_some() && body.is_empty();
            if !statement("@charset") && !statement("@layer") {
                imports_allowed = false;
            }
            if !starts_at_keyword(prelude) {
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

/// Gives the (prelude, body) of each rule of a list of rules, read as
/// tokens (CSS Syntax 3 §5.4.1, §5.4.2, §5.4.3): a brace in a string or a
/// comment has no effect. The prelude has no comments; the body is the
/// text of the block. An at-rule with no block ends at its `;` and has an
/// empty body.
pub(crate) struct RuleScanner<'a> {
    pub src: &'a str,
    pub pos: usize,
}

/// The prelude starts with an at-keyword token: `@` and an ident sequence
/// (CSS Syntax 3 §4.3.1). `@-1import` is a delimiter and a dimension, so
/// it starts a qualified rule.
fn starts_at_keyword(prelude: &str) -> bool {
    prelude
        .trim_start()
        .strip_prefix('@')
        .is_some_and(starts_ident)
}

/// The token that closes a block that `tok` opens.
fn closer(tok: &crate::token::Token) -> Option<&'static str> {
    match tok.kind {
        TokenKind::LParen => Some(")"),
        TokenKind::LBrace => Some("}"),
        TokenKind::Delim if tok.text == "[" => Some("]"),
        _ => None,
    }
}

/// The token closes the innermost open block of `open`.
fn closes(tok: &crate::token::Token, open: &[&str]) -> bool {
    matches!(
        tok.kind,
        TokenKind::RParen | TokenKind::RBrace | TokenKind::Delim
    ) && open.last() == Some(&tok.text)
}

impl RuleScanner<'_> {
    pub(crate) fn next_rule(&mut self) -> Option<(String, String)> {
        let mut tz = Tokenizer::new(self.src);
        tz.pos = self.pos;
        let mut prelude = String::new();
        // The closing tokens of the blocks open in the prelude.
        let mut open: Vec<&str> = Vec::new();
        loop {
            let tok = tz.next();
            if tok.kind == TokenKind::Eof {
                // A rule with no block is dropped.
                self.pos = self.src.len();
                return None;
            }
            if open.is_empty() {
                if tok.kind == TokenKind::LBrace {
                    self.pos = tz.pos;
                    return Some((prelude, self.read_body()));
                }
                if tok.kind == TokenKind::Semicolon && starts_at_keyword(&prelude) {
                    self.pos = tz.pos;
                    return Some((prelude, String::new()));
                }
            }
            if let Some(c) = closer(&tok) {
                open.push(c);
            } else if closes(&tok, &open) {
                open.pop();
            }
            prelude.push_str(&self.src[tz.start..tz.pos]);
        }
    }

    /// The text up to the `}` that closes the block. Nested blocks are
    /// counted, so the block of an at-rule is consumed whole; a block with
    /// no end goes to the end of the input.
    fn read_body(&mut self) -> String {
        let mut tz = Tokenizer::new(self.src);
        tz.pos = self.pos;
        let start = self.pos;
        let mut open: Vec<&str> = Vec::new();
        loop {
            let tok = tz.next();
            if tok.kind == TokenKind::Eof {
                self.pos = self.src.len();
                return self.src[start..].to_string();
            }
            if tok.kind == TokenKind::RBrace && open.is_empty() {
                self.pos = tz.pos;
                return self.src[start..tz.start].to_string();
            }
            if let Some(c) = closer(&tok) {
                open.push(c);
            } else if closes(&tok, &open) {
                open.pop();
            }
        }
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
/// The property that a legacy name is an alias of (CSS Box Alignment 3
/// §8.4: the gaps of a grid).
fn legacy_alias(name: &str) -> Option<&'static str> {
    Some(match name {
        "grid-gap" => "gap",
        "grid-row-gap" => "row-gap",
        "grid-column-gap" => "column-gap",
        _ => return None,
    })
}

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
            let name = prop.to_ascii_lowercase();
            legacy_alias(&name).map_or(name, String::from)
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

    // Rule `css-gap-legacy-aliases`: CSS Box Alignment 3 §8.4: `grid-gap`,
    // `grid-row-gap` and `grid-column-gap` are names of `gap`, `row-gap`
    // and `column-gap`.
    #[test]
    fn legacy_gap_names_are_aliases() {
        assert_eq!(
            parse_declarations("Grid-Gap: 1px; grid-row-gap: 2px; grid-column-gap: 3px"),
            [
                decl("gap", "1px", false),
                decl("row-gap", "2px", false),
                decl("column-gap", "3px", false)
            ]
        );
    }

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

    #[test]
    fn sheets() {
        let sheet = Stylesheet::parse(
            "p, a|b { color: red } /* { */ @import url(x); div{margin:0}\
             @media print { p { color: blue } @media screen { q { x: y } } }\
             @font-face { font-family: F; src: url(f.woff2) } @page :first { margin: 1in }\
             @supports (x) { r { a: b } } @PAGE-break { } s { ",
        );
        let media: Vec<_> = sheet.rules.iter().map(|r| r.media).collect();
        // `@import url(x);` ends at its `;`, so the `div` rule follows it.
        assert_eq!(
            media,
            [
                Media::All,
                Media::All,
                Media::Print,
                Media::Screen,
                Media::All
            ]
        );
        assert_eq!(sheet.rules[0].selectors.len(), 1);
        assert_eq!(sheet.unsupported.len(), 1);
        assert_eq!(sheet.unsupported[0].construct, "namespace selector (|)");
        assert_eq!((sheet.font_faces.len(), sheet.pages.len()), (1, 1));
        assert_eq!(sheet.rules[4].declarations, []);
        // CSS Cascade 4 §2.1: an `@import` after a style rule is not valid.
        assert!(sheet.imports.is_empty());
        let sheet = Stylesheet::parse(
            "@charset \"utf-8\"; @layer a; @import 'a.css' print; @import url(b.css);\
             p { } @import 'c.css'; @media print { @import 'd.css'; }",
        );
        let urls: Vec<_> = sheet.imports.iter().map(|i| (&*i.url, i.media)).collect();
        assert_eq!(urls, [("a.css", Media::Print), ("b.css", Media::All)]);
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

    // CSS Syntax 3 §5.4: a list of rules is read as tokens, so a brace in a
    // string or a comment does not open or close a block, and an at-rule
    // with no block ends at its `;`.
    #[test]
    fn rules_are_read_as_tokens() {
        let sheet = Stylesheet::parse(
            "p { content: \"}\"; color: red } q { content: '{' } /* } */ r { color: blue }\
             @charset \"x\"; s { margin: 0 } @media screen { t { content: \"{\" } }",
        );
        let props: Vec<Vec<&str>> = sheet
            .rules
            .iter()
            .map(|r| r.declarations.iter().map(|d| d.property.as_str()).collect())
            .collect();
        assert_eq!(
            props,
            [
                vec!["content", "color"],
                vec!["content"],
                vec!["color"],
                vec!["margin"],
                vec!["content"]
            ]
        );
        assert_eq!(sheet.rules[0].declarations[0].value, "\"}\"");
        assert_eq!(sheet.rules[4].media, Media::Screen);
        // `@-1import` is no at-keyword: the prelude up to the next block is
        // one qualified rule with a bad selector.
        let sheet = Stylesheet::parse("@-1import \"a\"; div { color: red } p { color: blue }");
        assert_eq!(sheet.rules.len(), 1);
        assert_eq!(sheet.rules[0].declarations[0].value, "blue");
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
