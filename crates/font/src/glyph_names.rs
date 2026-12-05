//! Glyph names to characters. Port of `glyphsnames.GlyphToRune` of the Go
//! font library (textlayout), which the Go font package uses for Type 1
//! character maps and for the lookup by Adobe Glyph List name.

#[path = "glyph_names_table.rs"]
mod table;

use table::{GLYPH_TO_ALIAS, GLYPH_TO_RUNE};

fn lookup<T: Copy>(table: &[(&str, T)], name: &str) -> Option<T> {
    table
        .binary_search_by(|(n, _)| n.as_bytes().cmp(name.as_bytes()))
        .ok()
        .map(|i| table[i].1)
}

fn is_word(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_'
}

/// The character of a glyph name, if it has one.
///
/// The value is a `u32`, not a `char`: a name such as `uniD800` gives a
/// surrogate value in Go, and `C99999` gives its number.
pub(crate) fn glyph_to_rune(glyph: &str) -> Option<u32> {
    let mut glyph = glyph;
    // "eight.lf" is "eight": `^(\w+)\.\w+$`, so one dot only.
    if let Some((head, tail)) = glyph.split_once('.') {
        let word = |s: &str| !s.is_empty() && s.bytes().all(is_word);
        if word(head) && word(tail) {
            glyph = head;
        }
    }
    if let Some(alias) = lookup(GLYPH_TO_ALIAS, glyph) {
        glyph = alias;
    }
    if let Some(r) = lookup(GLYPH_TO_RUNE, glyph).filter(|&r| r != 0) {
        return Some(r);
    }
    // Ligatures with no code point are in the private use area.
    let ligature = match glyph {
        "f_t" => 0xE000,
        "f_j" => 0xE001,
        "f_b" => 0xE002,
        "f_h" => 0xE003,
        "f_k" => 0xE004,
        "t_t" => 0xE005,
        "t_f" => 0xE006,
        "f_f_j" => 0xE007,
        "f_f_b" => 0xE008,
        "f_f_h" => 0xE009,
        "f_f_k" => 0xE00A,
        "T_h" => 0xE00B,
        _ => 0,
    };
    if ligature != 0 {
        return Some(ligature);
    }
    // `^uni([\dA-F]{4})$`
    if let Some(hex) = glyph.strip_prefix("uni") {
        if hex.len() == 4
            && hex
                .bytes()
                .all(|c| c.is_ascii_digit() || (b'A'..=b'F').contains(&c))
        {
            return u32::from_str_radix(hex, 16).ok();
        }
    }
    // `^[A-Za-z](\d{1,5})$`
    let bytes = glyph.as_bytes();
    if (2..=6).contains(&bytes.len())
        && bytes[0].is_ascii_alphabetic()
        && bytes[1..].iter().all(u8::is_ascii_digit)
    {
        return glyph[1..].parse().ok();
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(glyph_to_rune("A"), Some(0x41));
        assert_eq!(glyph_to_rune("eacute"), Some(0xE9));
        assert_eq!(glyph_to_rune("eight.lf"), Some(0x38));
        assert_eq!(glyph_to_rune("uniFB03"), Some(0xFB03));
        assert_eq!(glyph_to_rune("unifb03"), None);
        assert_eq!(glyph_to_rune("C211"), Some(211));
        assert_eq!(glyph_to_rune("f_f_k"), Some(0xE00A));
        assert_eq!(glyph_to_rune(".notdef"), Some(0xFFFD));
        assert_eq!(glyph_to_rune("a.b.c"), None);
        assert_eq!(glyph_to_rune("nosuchglyphname"), None);
        assert_eq!(glyph_to_rune(""), None);
    }

    #[test]
    fn tables_are_sorted() {
        assert!(GLYPH_TO_RUNE
            .windows(2)
            .all(|w| w[0].0.as_bytes() < w[1].0.as_bytes()));
        assert!(GLYPH_TO_ALIAS
            .windows(2)
            .all(|w| w[0].0.as_bytes() < w[1].0.as_bytes()));
    }
}
