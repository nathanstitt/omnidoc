//! Simple-font encodings and the Latin glyph names of PDF (ISO 32000-1,
//! Annex D.2). The tables are in `encoding_tables.rs`, which
//! `tests/encoding_tables.rs` generates.

#[path = "encoding_tables.rs"]
mod tables;

use tables::{GLYPH_NAMES, MAC_ROMAN_HIGH, RUNE_NAMES, STANDARD_HIGH, STANDARD_LOW, WIN_ANSI_HIGH};

/// A base encoding of a simple font.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BaseEncoding {
    WinAnsi,
    MacRoman,
    Standard,
}

impl BaseEncoding {
    /// An unknown name is WinAnsi.
    pub(crate) fn by_name(name: &[u8]) -> Self {
        match name {
            b"MacRomanEncoding" => BaseEncoding::MacRoman,
            b"StandardEncoding" => BaseEncoding::Standard,
            _ => BaseEncoding::WinAnsi,
        }
    }

    /// The character of a code; 0 if the code has none.
    pub(crate) fn code_to_rune(self, code: u8) -> u32 {
        let find = |table: &[(u8, u32)]| {
            table
                .binary_search_by_key(&code, |e| e.0)
                .ok()
                .map(|i| table[i].1)
        };
        let special = match self {
            BaseEncoding::MacRoman => find(MAC_ROMAN_HIGH),
            BaseEncoding::Standard => find(STANDARD_LOW).or_else(|| find(STANDARD_HIGH)),
            BaseEncoding::WinAnsi => find(WIN_ANSI_HIGH),
        };
        match special {
            Some(r) => r,
            None if (0x20..=0x7E).contains(&code) => u32::from(code),
            None => 0,
        }
    }
}

/// Reports whether a character is in the standard Latin character set of
/// ISO 32000-1 Annex D: a code of `StandardEncoding`, `MacRomanEncoding` or
/// `WinAnsiEncoding` gives it. A font with a character outside the set is
/// symbolic (9.8.2).
pub fn is_standard_latin(r: char) -> bool {
    let r = u32::from(r);
    r != 0
        && [
            BaseEncoding::Standard,
            BaseEncoding::MacRoman,
            BaseEncoding::WinAnsi,
        ]
        .into_iter()
        .any(|e| (0..=u8::MAX).any(|c| e.code_to_rune(c) == r))
}

/// The Latin glyph name of a character; empty if it has none.
pub(crate) fn rune_to_glyph_name(r: u32) -> &'static str {
    name_of_rune(r, &mut 0)
}

/// [`rune_to_glyph_name`]; `probes` counts the table entries looked at.
fn name_of_rune(r: u32, probes: &mut usize) -> &'static str {
    if r == 0 {
        return "";
    }
    RUNE_NAMES
        .binary_search_by(|e| {
            *probes += 1;
            e.0.cmp(&r)
        })
        .map_or("", |i| RUNE_NAMES[i].1)
}

/// The character of a glyph name: the Latin names, then `uniXXXX` and
/// `uXXXX` to `uXXXXXX`. 0 if the name has none.
pub(crate) fn glyph_name_to_rune(name: &str) -> u32 {
    if let Ok(i) = GLYPH_NAMES.binary_search_by(|e| e.0.as_bytes().cmp(name.as_bytes())) {
        return GLYPH_NAMES[i].1;
    }
    // Only hex digits: `from_str_radix` alone also takes a plus sign.
    let hex = |s: &str| {
        s.bytes()
            .all(|c| c.is_ascii_hexdigit())
            .then(|| u32::from_str_radix(s, 16).ok())
            .flatten()
    };
    if name.len() == 7 && name.starts_with("uni") {
        if let Some(v) = hex(&name[3..]) {
            return v;
        }
    }
    if (5..=7).contains(&name.len()) && name.starts_with('u') {
        if let Some(v) = hex(&name[1..]) {
            return v;
        }
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tables_are_sorted() {
        for t in [WIN_ANSI_HIGH, MAC_ROMAN_HIGH, STANDARD_LOW, STANDARD_HIGH] {
            assert!(t.windows(2).all(|w| w[0].0 < w[1].0));
        }
        assert!(GLYPH_NAMES
            .windows(2)
            .all(|w| w[0].0.as_bytes() < w[1].0.as_bytes()));
        assert!(RUNE_NAMES.windows(2).all(|w| w[0].0 < w[1].0));
        assert_eq!(RUNE_NAMES.len(), GLYPH_NAMES.len());
    }

    /// The name of a character is a search of the table, not a walk: it
    /// runs for each glyph of a text with a bundled face, and a walk of the
    /// whole table was 7% of a PDF conversion in the fuzz build.
    #[test]
    fn the_name_of_a_character_is_a_binary_search() {
        let limit = GLYPH_NAMES.len().ilog2() as usize + 2;
        for &(name, r) in GLYPH_NAMES {
            let mut probes = 0;
            assert_eq!(name_of_rune(r, &mut probes), name);
            assert!(probes <= limit, "{probes} probes for {name}, limit {limit}");
        }
        let mut probes = 0;
        assert_eq!(name_of_rune(0x4E00, &mut probes), "");
        assert!(probes <= limit, "{probes} probes for U+4E00, limit {limit}");
    }

    #[test]
    fn lookups() {
        assert_eq!(BaseEncoding::WinAnsi.code_to_rune(0x41), 0x41);
        assert_eq!(BaseEncoding::WinAnsi.code_to_rune(0x80), 0x20AC);
        assert_eq!(BaseEncoding::WinAnsi.code_to_rune(0x81), 0);
        assert_eq!(BaseEncoding::WinAnsi.code_to_rune(0x1F), 0);
        assert_eq!(rune_to_glyph_name(0x41), "A");
        assert_eq!(rune_to_glyph_name(0), "");
        assert_eq!(glyph_name_to_rune("Euro"), 0x20AC);
        assert_eq!(glyph_name_to_rune("minus"), 0x2212);
        assert_eq!(glyph_name_to_rune("uni20AC"), 0x20AC);
        assert_eq!(glyph_name_to_rune("u1F600"), 0x1F600);
        assert_eq!(glyph_name_to_rune("u+1F60"), 0);
        assert_eq!(glyph_name_to_rune("nosuch"), 0);
    }

    // Each name of the Latin character set (Annex D.2) has its character,
    // the accented letters and the quotes too: a /Differences entry such as
    // `eacute` gives its character, not 0.
    #[test]
    fn latin_names_have_their_characters() {
        for (name, r) in [
            ("eacute", 0xE9),
            ("Udieresis", 0xDC),
            ("quoteleft", 0x2018),
            ("quoteright", 0x2019),
            ("scaron", 0x161),
            ("Thorn", 0xDE),
        ] {
            assert_eq!(glyph_name_to_rune(name), r, "{name}");
            assert_eq!(rune_to_glyph_name(r), name);
        }
    }
}
