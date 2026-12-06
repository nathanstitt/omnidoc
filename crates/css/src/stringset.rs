//! `string-set` (CSS Generated Content for Paged Media). Port of Go
//! `stringset.go`.

use crate::util::{split_top_level, unquote};

/// One named string: literal text before and after the text of the
/// element.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StringSetEntry {
    /// The name, a custom ident: case-sensitive.
    pub name: String,
    /// The literal text before `content()`.
    pub prefix: String,
    /// The literal text after `content()`.
    pub suffix: String,
    /// The value has `content()`: the text of the element.
    pub use_content: bool,
}

/// The entries of a `string-set` value: `name <content-list>` with commas
/// between them. An entry with no content is dropped.
pub(crate) fn parse_string_set(value: &str) -> Vec<StringSetEntry> {
    let mut out = Vec::new();
    for assign in split_top_level(value) {
        let fields = split_tokens(assign.trim());
        let Some((name, list)) = fields.split_first() else {
            continue;
        };
        let mut e = StringSetEntry {
            name: name.clone(),
            ..Default::default()
        };
        for tok in list {
            if tok == "content()" || tok == "content(text)" {
                e.use_content = true;
            } else if tok.len() >= 2 && tok.starts_with(['"', '\'']) {
                let text = unquote(tok);
                if e.use_content {
                    e.suffix.push_str(&text);
                } else {
                    e.prefix.push_str(&text);
                }
            }
        }
        if !e.name.is_empty() && (e.use_content || !e.prefix.is_empty() || !e.suffix.is_empty()) {
            out.push(e);
        }
    }
    out
}

/// Splits at spaces and tabs that are not in quotes and not in parentheses.
/// A quoted string and a function are one token each.
fn split_tokens(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur: Vec<u8> = Vec::new();
    let (mut quote, mut depth, mut escaped) = (0u8, 0i64, false);
    let mut flush = |cur: &mut Vec<u8>| {
        if !cur.is_empty() {
            // The cuts are at ASCII bytes, so the bytes are valid text.
            out.push(String::from_utf8_lossy(cur).into_owned());
            cur.clear();
        }
    };
    for c in s.bytes() {
        if quote != 0 {
            cur.push(c);
            // A backslash escapes the next character, also a quote.
            if escaped {
                escaped = false;
            } else if c == b'\\' {
                escaped = true;
            } else if c == quote {
                quote = 0;
                flush(&mut cur);
            }
        } else if c == b'"' || c == b'\'' {
            flush(&mut cur);
            quote = c;
            cur.push(c);
        } else if c == b'(' {
            depth += 1;
            cur.push(c);
        } else if c == b')' {
            depth -= 1;
            cur.push(c);
            if depth == 0 {
                flush(&mut cur);
            }
        } else if (c == b' ' || c == b'\t') && depth == 0 {
            flush(&mut cur);
        } else {
            cur.push(c);
        }
    }
    flush(&mut cur);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    // Go TestParseStringSet*.
    #[test]
    fn string_set() {
        let got = parse_string_set(
            "Title \"Ch. \" content() ' end', other 'x', empty, 'q' content(text)",
        );
        let got: Vec<_> = got
            .iter()
            .map(|e| {
                (
                    e.name.as_str(),
                    e.prefix.as_str(),
                    e.suffix.as_str(),
                    e.use_content,
                )
            })
            .collect();
        assert_eq!(
            got,
            [
                ("Title", "Ch. ", " end", true),
                ("other", "x", "", false),
                ("'q'", "", "", true)
            ]
        );
        assert!(parse_string_set("").is_empty() && parse_string_set("name").is_empty());
        assert_eq!(
            split_tokens("a 'b c'd content( x )e"),
            ["a", "'b c'", "d", "content( x )", "e"]
        );
    }
}
