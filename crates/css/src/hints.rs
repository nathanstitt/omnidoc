//! Presentational hints: HTML attributes (`bgcolor`, `align`, `width`,
//! `cellpadding`, …) as declarations. They are above the user-agent sheet
//! and below each author rule. Port of Go `hints.go`.

use crate::color::parse_color;
use crate::dom::Node;
use crate::number::parse_integer;
use crate::parse::Declaration;

fn decl(property: &str, value: impl Into<String>) -> Declaration {
    Declaration {
        property: property.to_string(),
        value: value.into(),
        important: false,
    }
}

/// The declarations that the attributes of an element give.
pub(crate) fn presentational_hints<'a, N: Node<'a>>(n: N) -> Vec<Declaration> {
    let mut ds = Vec::new();
    let tag = n.tag();
    let color = |ds: &mut Vec<Declaration>, property: &str, attr: &str| {
        if let Some(c) = n.attr(attr).and_then(parse_legacy_color) {
            ds.push(decl(property, c));
        }
    };
    // `background="url"` on the body and on a cell.
    let background = |ds: &mut Vec<Declaration>| {
        if let Some(v) = n
            .attr("background")
            .map(str::trim)
            .filter(|v| !v.is_empty())
        {
            ds.push(decl("background-image", format!("url({v})")));
        }
    };
    match tag {
        "body" => {
            color(&mut ds, "color", "text");
            color(&mut ds, "background-color", "bgcolor");
            background(&mut ds);
        }
        "table" | "tr" | "td" | "th" | "col" | "colgroup" | "tbody" | "thead" | "tfoot" => {
            color(&mut ds, "background-color", "bgcolor");
            color(&mut ds, "border-color", "bordercolor");
            if matches!(tag, "td" | "th") {
                background(&mut ds);
            }
        }
        "font" => {
            color(&mut ds, "color", "color");
            if let Some(face) = n.attr("face").filter(|v| !v.trim().is_empty()) {
                ds.push(decl("font-family", face));
            }
            if let Some(px) = n.attr("size").and_then(legacy_font_size_px) {
                ds.push(decl("font-size", format!("{px}px")));
            }
        }
        _ => {}
    }
    if matches!(
        tag,
        "table" | "td" | "th" | "col" | "colgroup" | "hr" | "tr"
    ) {
        for property in ["width", "height"] {
            if let Some(v) = n.attr(property).and_then(legacy_length) {
                ds.push(decl(property, v));
            }
        }
    }
    append_align(&mut ds, n, tag);
    append_valign(&mut ds, n, tag);
    append_table_chrome(&mut ds, n, tag);
    if tag == "img" {
        let px = |attr: &str| {
            n.attr(attr)
                .and_then(legacy_number)
                .map(|v| format!("{v}px"))
        };
        if let Some(px) = px("hspace") {
            ds.extend([decl("margin-left", px.clone()), decl("margin-right", px)]);
        }
        if let Some(px) = px("vspace") {
            ds.extend([decl("margin-top", px.clone()), decl("margin-bottom", px)]);
        }
        if let Some(px) = px("border") {
            ds.extend([decl("border-width", px), decl("border-style", "solid")]);
        }
    }
    if matches!(tag, "td" | "th") && n.attr("nowrap").is_some() {
        ds.push(decl("white-space", "nowrap"));
    }
    append_list_hints(&mut ds, n, tag);
    // A link takes the `link` colour of the body.
    if tag == "a" && n.attr("href").is_some_and(|h| !h.is_empty()) {
        if let Some(c) = ancestor_attr(n, "link", &["body"]).and_then(parse_legacy_color) {
            ds.push(decl("color", c));
        }
    }
    // `dir`: the direction, isolated (`<bdo>` overrides the bidi algorithm).
    if let Some(dir) = n
        .attr("dir")
        .map(|v| v.trim().to_ascii_lowercase())
        .filter(|d| d == "ltr" || d == "rtl")
    {
        ds.push(decl("direction", dir));
        ds.push(decl(
            "unicode-bidi",
            if tag == "bdo" {
                "isolate-override"
            } else {
                "isolate"
            },
        ));
    }
    ds
}

/// Reports whether the element has `dir="auto"`, which is not supported.
pub(crate) fn dir_auto_requested<'a, N: Node<'a>>(n: N) -> bool {
    n.attr("dir")
        .is_some_and(|v| v.trim().eq_ignore_ascii_case("auto"))
}

fn append_align<'a, N: Node<'a>>(ds: &mut Vec<Declaration>, n: N, tag: &str) {
    let Some(align) = n.attr("align").map(|v| v.trim().to_ascii_lowercase()) else {
        return;
    };
    let a = align.as_str();
    match (tag, a) {
        // On an image and a table, `align` is a float or a position.
        ("img" | "table", "left" | "right") => ds.push(decl("float", a)),
        ("table", "center") => {
            ds.extend([decl("margin-left", "auto"), decl("margin-right", "auto")])
        }
        ("img", "top" | "middle" | "bottom") => ds.push(decl("vertical-align", a)),
        ("img" | "table", _) => {}
        (_, "left" | "right" | "center" | "justify") => ds.push(decl("text-align", a)),
        _ => {}
    }
}

/// `valign` of a cell, or of its row, row group or table.
fn append_valign<'a, N: Node<'a>>(ds: &mut Vec<Declaration>, n: N, tag: &str) {
    if !matches!(tag, "td" | "th") {
        return;
    }
    let Some(v) = n
        .attr("valign")
        .or_else(|| ancestor_attr(n, "valign", &["tr", "thead", "tbody", "tfoot", "table"]))
    else {
        return;
    };
    let v = v.trim().to_ascii_lowercase();
    if matches!(v.as_str(), "top" | "middle" | "bottom" | "baseline") {
        ds.push(decl("vertical-align", v));
    }
}

/// `cellspacing`, `cellpadding` and `border` of a table.
fn append_table_chrome<'a, N: Node<'a>>(ds: &mut Vec<Declaration>, n: N, tag: &str) {
    match tag {
        "table" => {
            if let Some(px) = n.attr("cellspacing").and_then(legacy_number) {
                ds.push(decl("border-spacing", format!("{px}px")));
            }
            if let Some(px) = n
                .attr("border")
                .and_then(legacy_number)
                .filter(|&px| px > 0)
            {
                ds.extend([
                    decl("border-width", format!("{px}px")),
                    decl("border-style", "outset"),
                ]);
            }
        }
        "td" | "th" => {
            if let Some(px) = ancestor_attr(n, "cellpadding", &["table"]).and_then(legacy_number) {
                ds.push(decl("padding", format!("{px}px")));
            }
            // A table with a border gives each cell a border of 1 px.
            if ancestor_attr(n, "border", &["table"])
                .and_then(legacy_number)
                .is_some_and(|px| px > 0)
            {
                ds.extend([decl("border-width", "1px"), decl("border-style", "inset")]);
            }
        }
        _ => {}
    }
}

/// `type`, `start` and `value` of lists and list items.
fn append_list_hints<'a, N: Node<'a>>(ds: &mut Vec<Declaration>, n: N, tag: &str) {
    let int = |attr: &str| n.attr(attr).and_then(|v| parse_integer(v.trim()));
    let list_type = |list_tag: &str| n.attr("type").and_then(|v| legacy_list_type(v, list_tag));
    match tag {
        "ol" | "ul" => {
            if let Some(t) = list_type(tag) {
                ds.push(decl("list-style-type", t));
            }
            if let Some(start) = int("start") {
                ds.push(decl(
                    "counter-reset",
                    format!("list-item {}", start.saturating_sub(1)),
                ));
            }
        }
        "li" => {
            if let Some(t) = list_type("ol") {
                ds.push(decl("list-style-type", t));
            }
            if let Some(value) = int("value") {
                ds.push(decl("counter-set", format!("list-item {value}")));
            }
        }
        _ => {}
    }
}

/// The attribute of the nearest ancestor that has one of the tags and has
/// the attribute.
fn ancestor_attr<'a, N: Node<'a>>(n: N, key: &str, tags: &[&str]) -> Option<&'a str> {
    let mut cur = n.parent();
    while let Some(p) = cur {
        if tags.contains(&p.tag()) {
            if let Some(v) = p.attr(key) {
                return Some(v);
            }
        }
        cur = p.parent();
    }
    None
}

/// A legacy colour attribute as a CSS colour: hex digits with no `#` get
/// one.
fn parse_legacy_color(v: &str) -> Option<String> {
    let s = v.trim();
    if s.is_empty() {
        return None;
    }
    if !s.starts_with('#') && matches!(s.len(), 3 | 6) && s.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Some(format!("#{s}"));
    }
    parse_color(s).map(|_| s.to_string())
}

/// A legacy length attribute: a number is pixels; a percentage stays.
fn legacy_length(v: &str) -> Option<String> {
    let s = v.trim();
    match s.strip_suffix('%') {
        Some(n) => is_number(n).then(|| s.to_string()),
        None => is_number(s).then(|| format!("{s}px")),
    }
}

/// The integer at the start of an attribute.
fn legacy_number(v: &str) -> Option<i64> {
    let s = v.trim();
    let end = s
        .bytes()
        .position(|c| !c.is_ascii_digit())
        .unwrap_or(s.len());
    parse_integer(&s[..end])
}

/// Digits with one optional point.
fn is_number(s: &str) -> bool {
    !s.is_empty()
        && s.bytes().all(|c| c.is_ascii_digit() || c == b'.')
        && s.bytes().filter(|&c| c == b'.').count() <= 1
}

fn legacy_list_type(v: &str, list_tag: &str) -> Option<String> {
    let s = v.trim();
    if list_tag == "ul" {
        let lower = s.to_ascii_lowercase();
        return matches!(lower.as_str(), "disc" | "circle" | "square").then_some(lower);
    }
    Some(
        match s {
            "1" => "decimal",
            "a" => "lower-alpha",
            "A" => "upper-alpha",
            "i" => "lower-roman",
            "I" => "upper-roman",
            _ => return None,
        }
        .to_string(),
    )
}

/// `<font size>`: 1 to 7, or a change from 3 (`+1`, `-2`), as pixels. The
/// HTML rules for parsing a legacy font size: white space, one optional
/// sign, then ASCII digits; the text after the digits is ignored.
fn legacy_font_size_px(v: &str) -> Option<i64> {
    let s = v.trim_start_matches(['\t', '\n', '\x0C', '\r', ' ']);
    let (relative, rest) = match s.as_bytes().first()? {
        b'+' => (1, &s[1..]),
        b'-' => (-1, &s[1..]),
        _ => (0, s),
    };
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    let n = parse_integer(&rest[..digits])?;
    let level = if relative != 0 {
        3i64.saturating_add(n.saturating_mul(relative))
    } else {
        n
    };
    Some([10, 13, 16, 18, 24, 32, 48][level.clamp(1, 7) as usize - 1])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_values() {
        assert_eq!(parse_legacy_color(" fff "), Some("#fff".into()));
        assert_eq!(parse_legacy_color("#12"), None);
        assert_eq!(parse_legacy_color("Red"), Some("Red".into()));
        assert_eq!(parse_legacy_color("abcdefg"), None);
        assert_eq!(legacy_length("50%"), Some("50%".into()));
        assert_eq!(legacy_length(" 12.5 "), Some("12.5px".into()));
        assert_eq!(
            (
                legacy_length("1.2.3"),
                legacy_length("x%"),
                legacy_length("")
            ),
            (None, None, None)
        );
        assert_eq!(
            (legacy_number("12px"), legacy_number("x")),
            (Some(12), None)
        );
        assert_eq!(
            (
                legacy_font_size_px("+2"),
                legacy_font_size_px("9"),
                legacy_font_size_px("-5")
            ),
            (Some(24), Some(48), Some(10))
        );
        // The HTML rules for parsing a legacy font size: one sign, then
        // digits; text after the digits is ignored.
        for bad in ["++1", "+-1", "", " ", "+", "x3", "+ 1"] {
            assert_eq!(legacy_font_size_px(bad), None, "{bad:?}");
        }
        assert_eq!(
            (legacy_font_size_px(" +1x"), legacy_font_size_px("5.5")),
            (Some(18), Some(24))
        );
        // An integer out of range is clamped, and 3 + n does not wrap.
        assert_eq!(
            (
                legacy_font_size_px("+9223372036854775807"),
                legacy_font_size_px("-99999999999999999999")
            ),
            (Some(48), Some(10))
        );
        assert_eq!(legacy_list_type("A", "ol"), Some("upper-alpha".into()));
        assert_eq!(
            (legacy_list_type("DISC", "ul"), legacy_list_type("a", "ul")),
            (Some("disc".into()), None)
        );
    }
}
