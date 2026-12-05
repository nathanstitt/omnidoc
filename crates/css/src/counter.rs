//! Counters and generated content. Port of Go `counter_format.go`.

use crate::number::parse_integer;
use crate::port::{go_enum, go_struct};
use crate::util::unquote;

go_struct! {
    /// One counter of `counter-reset`, `counter-increment` or `counter-set`.
    #[derive(Debug, Clone, PartialEq, Eq, Default)]
    pub struct CounterOp {
        pub name: String = "Name",
        pub value: i64 = "Value",
    }
}

go_enum! {
    pub enum ContentKind {
        /// A string.
        String,
        /// `counter(name, style)`.
        Counter,
        /// `counters(name, separator, style)`.
        Counters,
    }
}

go_struct! {
    /// One piece of a `content` value.
    #[derive(Debug, Clone, PartialEq, Eq, Default)]
    pub struct ContentPart {
        pub kind: ContentKind = "Kind",
        /// The text of a string.
        pub text: String = "Text",
        /// The counter name.
        pub name: String = "Name",
        /// The separator of `counters()`.
        pub sep: String = "Sep",
        /// The counter style; `decimal` if none is given.
        pub style: String = "Style",
    }
}

/// The counters of a value: names, each with an optional integer after it.
/// `none` gives no counter.
pub(crate) fn parse_counter_ops(value: &str, default_value: i64) -> Vec<CounterOp> {
    let fields: Vec<&str> = value.split_whitespace().collect();
    let mut ops = Vec::new();
    let mut i = 0;
    while i < fields.len() {
        let name = fields[i];
        i += 1;
        if name == "none" {
            continue;
        }
        let mut v = default_value;
        if let Some(n) = fields.get(i).and_then(|f| parse_integer(f)) {
            v = n;
            i += 1;
        }
        ops.push(CounterOp {
            name: name.to_string(),
            value: v,
        });
    }
    ops
}

/// The pieces of a `content` value that this engine renders: strings,
/// `counter()` and `counters()`. Other tokens are skipped. A function with
/// no end stops the list.
pub(crate) fn parse_content(value: &str) -> Vec<ContentPart> {
    let s = value.trim();
    let mut parts = Vec::new();
    if matches!(s, "" | "none" | "normal") {
        return parts;
    }
    let b = s.as_bytes();
    let starts_with = |i: usize, prefix: &[u8]| {
        b[i..]
            .get(..prefix.len())
            .is_some_and(|h| h.eq_ignore_ascii_case(prefix))
    };
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'"' || b[i] == b'\'' {
            let end = b[i + 1..]
                .iter()
                .position(|&c| c == b[i])
                .map_or(b.len(), |n| i + 1 + n);
            parts.push(ContentPart {
                text: s[i + 1..end].to_string(),
                ..Default::default()
            });
            i = end + 1;
            continue;
        }
        let (kind, name_len) = if starts_with(i, b"counters(") {
            (ContentKind::Counters, "counters(".len())
        } else if starts_with(i, b"counter(") {
            (ContentKind::Counter, "counter(".len())
        } else {
            i += 1; // whitespace, or a character that is not known
            continue;
        };
        let Some((inner, next)) = paren_args(s, i + name_len) else {
            return parts;
        };
        let args = split_args(inner);
        let arg = |n: usize| args.get(n).map(|a| unquote(a).to_string());
        let mut part = ContentPart {
            kind,
            style: "decimal".into(),
            ..Default::default()
        };
        part.name = arg(0).unwrap_or_default();
        // `counters()` has a separator before the style.
        let style_at = if kind == ContentKind::Counters {
            part.sep = arg(1).unwrap_or_default();
            2
        } else {
            1
        };
        if let Some(style) = arg(style_at) {
            part.style = style;
        }
        parts.push(part);
        i = next;
    }
    parts
}

/// The text from `start` to the `)` that is not in quotes, and the index
/// after the `)`.
fn paren_args(s: &str, start: usize) -> Option<(&str, usize)> {
    let mut quote = 0u8;
    for (i, c) in s.bytes().enumerate().skip(start) {
        if quote != 0 {
            if c == quote {
                quote = 0;
            }
        } else if c == b'"' || c == b'\'' {
            quote = c;
        } else if c == b')' {
            return Some((&s[start..i], i + 1));
        }
    }
    None
}

/// Splits at each comma that is not in quotes; each part is trimmed.
fn split_args(s: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let (mut start, mut quote) = (0, 0u8);
    for (i, c) in s.bytes().enumerate() {
        if quote != 0 {
            if c == quote {
                quote = 0;
            }
        } else if c == b'"' || c == b'\'' {
            quote = c;
        } else if c == b',' {
            parts.push(s[start..i].trim());
            start = i + 1;
        }
    }
    parts.push(s[start..].trim());
    parts
}

/// A counter value in a list style. A value that the style cannot show
/// (0 in Roman numerals) is decimal, and a style that is not known is
/// decimal.
pub fn format_counter(value: i64, style: &str) -> String {
    let decimal = || value.to_string();
    match style {
        "disc" => "\u{2022}".into(),
        "circle" => "\u{25E6}".into(),
        "square" => "\u{25AA}".into(),
        "none" => String::new(),
        "decimal-leading-zero" if (0..10).contains(&value) => format!("0{value}"),
        "lower-roman" => roman(value).map_or_else(decimal, |r| r.to_ascii_lowercase()),
        "upper-roman" => roman(value).unwrap_or_else(decimal),
        "lower-alpha" | "lower-latin" => {
            alpha(value).map_or_else(decimal, |a| a.to_ascii_lowercase())
        }
        "upper-alpha" | "upper-latin" => alpha(value).unwrap_or_else(decimal),
        _ => decimal(),
    }
}

/// Roman numerals for 1 to 3999.
fn roman(mut v: i64) -> Option<String> {
    if v <= 0 || v >= 4000 {
        return None;
    }
    const SYMBOLS: [(i64, &str); 13] = [
        (1000, "M"),
        (900, "CM"),
        (500, "D"),
        (400, "CD"),
        (100, "C"),
        (90, "XC"),
        (50, "L"),
        (40, "XL"),
        (10, "X"),
        (9, "IX"),
        (5, "V"),
        (4, "IV"),
        (1, "I"),
    ];
    let mut out = String::new();
    for (n, symbol) in SYMBOLS {
        while v >= n {
            out.push_str(symbol);
            v -= n;
        }
    }
    Some(out)
}

/// Letters for 1 and above: A to Z, then AA, AB.
fn alpha(mut v: i64) -> Option<String> {
    if v <= 0 {
        return None;
    }
    let mut out = Vec::new();
    while v > 0 {
        v -= 1;
        out.push(b'A' + (v % 26) as u8);
        v /= 26;
    }
    out.reverse();
    String::from_utf8(out).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    // Go TestParseCounterOps.
    #[test]
    fn counter_ops() {
        let ops = |v: &str, d: i64| {
            parse_counter_ops(v, d)
                .into_iter()
                .map(|o| (o.name, o.value))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            ops("a 2 b c -1", 0),
            [("a".to_string(), 2), ("b".into(), 0), ("c".into(), -1)]
        );
        assert_eq!(ops("section", 1), [("section".to_string(), 1)]);
        assert_eq!(ops("none", 0), []);
        // A number is a name if it is not after a name.
        assert_eq!(
            ops("none a none 5", 0),
            [("a".to_string(), 0), ("5".into(), 0)]
        );
        assert_eq!(ops("", 0), []);
    }

    // Go TestParseContent*.
    #[test]
    fn content() {
        let parts = parse_content("\"a b\" counter(x) 'c' COUNTERS(y, '.', lower-roman) attr(z) counter( n , upper-alpha )");
        let got: Vec<_> = parts
            .iter()
            .map(|p| {
                (
                    p.kind,
                    p.text.as_str(),
                    p.name.as_str(),
                    p.sep.as_str(),
                    p.style.as_str(),
                )
            })
            .collect();
        assert_eq!(
            got,
            [
                (ContentKind::String, "a b", "", "", ""),
                (ContentKind::Counter, "", "x", "", "decimal"),
                (ContentKind::String, "c", "", "", ""),
                (ContentKind::Counters, "", "y", ".", "lower-roman"),
                (ContentKind::Counter, "", "n", "", "upper-alpha"),
            ]
        );
        assert!(parse_content("none").is_empty() && parse_content(" normal ").is_empty());
        assert_eq!(parse_content("'open").len(), 1);
        assert_eq!(parse_content("'a' counter(x").len(), 1);
        assert_eq!(parse_content("counters(a, ')')")[0].sep, ")");
        assert_eq!(parse_content("é 'ü'")[0].text, "ü");
    }

    // Go TestFormatCounter.
    #[test]
    fn formats() {
        assert_eq!(format_counter(4, "lower-roman"), "iv");
        assert_eq!(format_counter(1994, "upper-roman"), "MCMXCIV");
        assert_eq!(format_counter(0, "upper-roman"), "0");
        assert_eq!(format_counter(4000, "lower-roman"), "4000");
        assert_eq!(format_counter(1, "lower-alpha"), "a");
        assert_eq!(format_counter(27, "upper-latin"), "AA");
        assert_eq!(format_counter(703, "upper-alpha"), "AAA");
        assert_eq!(format_counter(-1, "lower-alpha"), "-1");
        assert_eq!(format_counter(7, "decimal-leading-zero"), "07");
        assert_eq!(format_counter(-7, "decimal-leading-zero"), "-7");
        assert_eq!(format_counter(12, "decimal-leading-zero"), "12");
        assert_eq!(format_counter(5, "disc"), "•");
        assert_eq!(format_counter(5, "none"), "");
        assert_eq!(format_counter(5, "bogus"), "5");
    }
}
