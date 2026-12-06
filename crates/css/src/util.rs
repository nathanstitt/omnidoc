//! Text helpers that several value grammars use. Ports of small Go functions
//! from `fontface.go`, `colormix.go`, `shorthand.go` and `counter_format.go`.
//! Each works on bytes, as Go does; a cut is always at an ASCII delimiter.

use std::borrow::Cow;

use crate::token::{TokenKind, Tokenizer};

/// Splits at each comma that is not in parentheses, a string or a URL.
pub(crate) fn split_top_level(s: &str) -> Vec<&str> {
    split_commas(s, |depth| *depth = depth.saturating_sub(1).max(0))
}

/// Splits at each comma that is not in parentheses, a string or a URL. A
/// `)` with no `(` makes the depth negative, so that later commas do not
/// split (as in Go).
pub(crate) fn split_top_level_commas(s: &str) -> Vec<&str> {
    split_commas(s, |depth| *depth -= 1)
}

/// Splits at the comma tokens of depth 0; `close` changes the depth at a
/// `)`. The cuts are at the source positions of the tokens.
fn split_commas(s: &str, close: impl Fn(&mut i64)) -> Vec<&str> {
    let mut tz = Tokenizer::new(s);
    let mut out = Vec::new();
    let (mut depth, mut start) = (0i64, 0);
    loop {
        let tok = tz.next();
        match tok.kind {
            TokenKind::Eof => break,
            TokenKind::LParen => depth += 1,
            TokenKind::RParen => close(&mut depth),
            TokenKind::Comma if depth == 0 => {
                out.push(&s[start..tz.start]);
                start = tz.pos;
            }
            _ => {}
        }
    }
    out.push(&s[start..]);
    out
}

/// The argument of `name(...)` at the start of `s`, and the text after the
/// closing parenthesis. The name must be equal with its case. A
/// parenthesis in a string does not count.
pub(crate) fn take_func<'a>(s: &'a str, name: &str) -> Option<(&'a str, &'a str)> {
    let open = name.len();
    if !s.starts_with(name) || s.as_bytes().get(open) != Some(&b'(') {
        return None;
    }
    let mut tz = Tokenizer::new(&s[open..]);
    let mut depth = 0u32;
    loop {
        match tz.next().kind {
            TokenKind::Eof => return None,
            TokenKind::LParen => depth += 1,
            TokenKind::RParen => {
                // `depth` is 1 or more here: the first token is the `(`.
                depth -= 1;
                if depth == 0 {
                    let close = open + tz.start;
                    return Some((&s[open + 1..close], &s[close + 1..]));
                }
            }
            _ => {}
        }
    }
}

/// The inner text of `name(...)`, where the whole of `s` (trimmed) is the
/// function. The name is compared with no regard to case.
pub(crate) fn trim_func<'a>(s: &'a str, name: &str) -> Option<&'a str> {
    let t = s.trim();
    let b = t.as_bytes();
    if b.len() <= name.len() + 1 || !b[..name.len()].eq_ignore_ascii_case(name.as_bytes()) {
        return None;
    }
    if b[name.len()] != b'(' || b[b.len() - 1] != b')' {
        return None;
    }
    Some(&t[name.len() + 1..t.len() - 1])
}

/// Reports whether `s` starts with `prefix`, with no regard to ASCII case.
pub(crate) fn has_fold_prefix(s: &str, prefix: &str) -> bool {
    s.as_bytes()
        .get(..prefix.len())
        .is_some_and(|head| head.eq_ignore_ascii_case(prefix.as_bytes()))
}

/// The content of a CSS string, with its escapes decoded, if all of `s` is
/// one string with its closing quote; else `s`.
pub fn unquote(s: &str) -> Cow<'_, str> {
    let b = s.as_bytes();
    if b.len() < 2 || !matches!(b[0], b'"' | b'\'') || b[b.len() - 1] != b[0] {
        return Cow::Borrowed(s);
    }
    let mut tz = Tokenizer::new(s);
    let tok = tz.next();
    if tok.kind == TokenKind::String && tz.pos == s.len() {
        tok.value
    } else {
        Cow::Borrowed(s)
    }
}

/// Splits a value into components at whitespace that is not in parentheses,
/// so that `rgb(0, 0, 0)` and `calc(1px + 2px)` are one component each. The
/// text of each component comes from the tokens: a comment is removed, a
/// string has no quotes, and whitespace in parentheses is one space.
pub(crate) fn split_components(value: &str) -> Vec<String> {
    let mut tz = Tokenizer::new(value);
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut depth = 0u32;
    loop {
        let tok = tz.next();
        match tok.kind {
            TokenKind::Eof => break,
            TokenKind::Whitespace if depth == 0 => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            TokenKind::Whitespace => cur.push(' '),
            TokenKind::LParen => {
                depth += 1;
                cur.push('(');
            }
            TokenKind::RParen => {
                depth = depth.saturating_sub(1);
                cur.push(')');
            }
            _ => cur.push_str(&tok.source()),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// The four sides (top, right, bottom, left) of one to four values, by the
/// CSS box rule. The corner rule (top-left, top-right, bottom-right,
/// bottom-left) is the same.
pub(crate) fn expand_box<T: Clone>(comps: &[T]) -> Option<[T; 4]> {
    let c = |i: usize| comps[i].clone();
    match comps.len() {
        1 => Some([c(0), c(0), c(0), c(0)]),
        2 => Some([c(0), c(1), c(0), c(1)]),
        3 => Some([c(0), c(1), c(2), c(1)]),
        4 => Some([c(0), c(1), c(2), c(3)]),
        _ => None,
    }
}

/// The parts of a value around each `/` token; `None` if it has no `/`.
pub(crate) fn split_slash_parts(s: &str) -> Option<Vec<&str>> {
    let mut tz = Tokenizer::new(s);
    let mut parts = Vec::new();
    let (mut start, mut pos) = (0, 0);
    loop {
        let tok = tz.next();
        if tok.kind == TokenKind::Eof {
            parts.push(&s[start..]);
            break;
        }
        if tok.kind == TokenKind::Delim && tok.text == "/" {
            parts.push(&s[start..pos]);
            start = pos + 1;
        }
        pos = tz.pos;
    }
    (parts.len() > 1).then_some(parts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splitting() {
        assert_eq!(
            split_top_level("a, f(b, c), 'd,e', 'f\\',g'"),
            ["a", " f(b, c)", " 'd,e'", " 'f\\',g'"]
        );
        assert_eq!(split_top_level("a),b"), ["a)", "b"]);
        assert_eq!(split_top_level_commas("a,f(b,c),d"), ["a", "f(b,c)", "d"]);
        assert_eq!(split_top_level_commas("'a,b',c"), ["'a,b'", "c"]);
        assert_eq!(split_top_level_commas("a),b"), ["a),b"]);
        assert_eq!(
            split_components("1px  rgb(0, 0,\t0) #fff 'a b'/*c*/x"),
            ["1px", "rgb(0, 0, 0)", "#fff", "a bx"]
        );
        assert_eq!(split_slash_parts("1 / 2/3"), Some(vec!["1 ", " 2", "3"]));
        assert_eq!(split_slash_parts("1 2"), None);
        assert_eq!(expand_box(&[1, 2, 3]), Some([1, 2, 3, 2]));
        assert_eq!(expand_box::<u8>(&[]), None);
    }

    #[test]
    fn functions() {
        assert_eq!(take_func("url(a(b)c) d", "url"), Some(("a(b)c", " d")));
        assert_eq!(take_func("URL(a)", "url"), None);
        assert_eq!(take_func("url(a", "url"), None);
        assert_eq!(trim_func(" Color-Mix(a, b) ", "color-mix"), Some("a, b"));
        assert_eq!(trim_func("color-mix()", "color-mix"), Some(""));
        assert_eq!(trim_func("color-mix(", "color-mix"), None);
        assert_eq!(take_func("url(\"a)b\") c", "url"), Some(("\"a)b\"", " c")));
        assert_eq!(unquote("'a'"), "a");
        assert_eq!(unquote("'a\""), "'a\"");
        assert_eq!(unquote("\"a\\\"b\\201C\""), "a\"b\u{201C}");
        assert_eq!(unquote("'a' 'b'"), "'a' 'b'");
        assert!(has_fold_prefix("Counter(x", "counter(") && !has_fold_prefix("count", "counter("));
    }
}
