//! `@font-face` rules. Port of Go `fontface.go`.

use crate::parse::{Declaration, UnsupportedSelector};
use crate::port::go_struct;
use crate::util::{split_top_level, take_func, unquote};

go_struct! {
    #[derive(Debug, Clone, PartialEq, Eq, Default)]
    pub struct FontFace {
        /// The `font-family` descriptor, with no quotes.
        pub family: String = "Family",
        /// The `src` list, in fallback order.
        pub sources: Vec<FontSource> = "Sources",
        /// The `font-weight` descriptor (`normal`, `bold`, `700`); empty if
        /// there is none.
        pub weight: String = "Weight",
        /// The `font-style` descriptor; empty if there is none.
        pub style: String = "Style",
    }
}

go_struct! {
    #[derive(Debug, Clone, PartialEq, Eq, Default)]
    pub struct FontSource {
        /// The `url()` reference; empty for a `local()` source.
        pub url: String = "URL",
        /// The `local()` family name; empty for a `url()` source.
        pub local: String = "Local",
        /// The `format()` hint, lowercase; empty if there is none.
        pub format: String = "Format",
    }
}

/// A face from the declarations of an `@font-face` block, and a record for
/// each descriptor that has no effect (`unicode-range`, `font-display`).
/// `None` for a block with no family or no source that can be used.
pub(crate) fn parse_font_face(
    decls: &[Declaration],
) -> Option<(FontFace, Vec<UnsupportedSelector>)> {
    let mut face = FontFace::default();
    let mut diag = Vec::new();
    let mut unsupported = |construct: &str, value: &str| {
        diag.push(UnsupportedSelector {
            construct: construct.to_string(),
            selector: value.trim().to_string(),
            descriptor: true,
        });
    };
    for d in decls {
        match d.property.to_ascii_lowercase().as_str() {
            "font-family" => face.family = unquote(d.value.trim()).to_string(),
            "src" => face.sources = parse_src_list(&d.value),
            "font-weight" => face.weight = d.value.trim().to_ascii_lowercase(),
            "font-style" => face.style = d.value.trim().to_ascii_lowercase(),
            "unicode-range" => unsupported("@font-face unicode-range", &d.value),
            "font-display" => unsupported("@font-face font-display", &d.value),
            _ => {}
        }
    }
    (!face.family.is_empty() && !face.sources.is_empty()).then_some((face, diag))
}

fn parse_src_list(value: &str) -> Vec<FontSource> {
    split_top_level(value, b',')
        .into_iter()
        .filter_map(|entry| parse_src_entry(entry.trim()))
        .collect()
}

fn parse_src_entry(entry: &str) -> Option<FontSource> {
    if let Some((reference, rest)) = take_func(entry, "url") {
        let url = unquote(reference.trim());
        if url.is_empty() {
            return None;
        }
        let format = take_func(rest.trim(), "format")
            .map(|(f, _)| unquote(f.trim()).to_ascii_lowercase())
            .unwrap_or_default();
        return Some(FontSource {
            url: url.to_string(),
            local: String::new(),
            format,
        });
    }
    let (name, _) = take_func(entry, "local")?;
    let name = unquote(name.trim());
    (!name.is_empty()).then(|| FontSource {
        local: name.to_string(),
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse_declarations;

    // Go TestParseFontFace*.
    #[test]
    fn font_face() {
        let decls = parse_declarations(
            "font-family: 'My Font'; src: local(My), url(\"a,b.woff2\") format('WOFF2'), url(c.ttf), bogus(x), url(); \
             font-weight: BOLD; unicode-range: U+0-7F",
        );
        let (face, diag) = parse_font_face(&decls).unwrap();
        assert_eq!(
            (
                face.family.as_str(),
                face.weight.as_str(),
                face.style.as_str()
            ),
            ("My Font", "bold", "")
        );
        let sources: Vec<_> = face
            .sources
            .iter()
            .map(|s| (s.url.as_str(), s.local.as_str(), s.format.as_str()))
            .collect();
        assert_eq!(
            sources,
            [
                ("", "My", ""),
                ("a,b.woff2", "", "woff2"),
                ("c.ttf", "", "")
            ]
        );
        assert_eq!(diag.len(), 1);
        assert!(diag[0].descriptor && diag[0].selector == "U+0-7F");
        assert!(parse_font_face(&parse_declarations("src: url(a)")).is_none());
        assert!(parse_font_face(&parse_declarations("font-family: F")).is_none());
    }
}
