//! Glyph orientation in vertical text. Port of Go `orientation.go`.

use crate::tables::UPRIGHT;
use crate::Glyph;

/// A quarter turn clockwise, in radians.
pub const QUARTER_TURN: f64 = std::f64::consts::FRAC_PI_2;

/// The rotation of a glyph in a vertical line for a `text-orientation`
/// value, and whether the glyph is sideways. With `mixed` (and each value
/// that is not known) the script decides: CJK is upright, other text is
/// turned.
pub fn glyph_rotation(orient: &str, runes: &[char]) -> (f64, bool) {
    match orient {
        "upright" => (0.0, false),
        "sideways" => (QUARTER_TURN, true),
        _ if upright_in_vertical(runes) => (0.0, false),
        _ => (QUARTER_TURN, true),
    }
}

/// Reports whether each character is upright in vertical text. `false` for
/// no character.
pub fn upright_in_vertical(runes: &[char]) -> bool {
    !runes.is_empty()
        && runes
            .iter()
            .all(|&r| in_ranges(UPRIGHT, u32::from(r)).is_some())
}

/// The value of the range that has `r`.
pub(crate) fn in_ranges<T: Copy>(table: &[(u32, u32, T)], r: u32) -> Option<T> {
    let i = table.partition_point(|&(_, hi, _)| hi < r);
    table
        .get(i)
        .filter(|&&(lo, _, _)| lo <= r)
        .map(|&(_, _, v)| v)
}

/// The advance of a glyph down a vertical line: the vertical advance of
/// its face, or its horizontal advance if it has no face.
pub fn vertical_advance_pt(g: &Glyph) -> f64 {
    match &g.face {
        Some(face) => face.glyph_v_advance(u32::from(g.gid)) * g.size_pt,
        None => g.advance,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Go TestGlyphRotation*, TestUprightInVertical.
    #[test]
    fn rotation() {
        assert_eq!(glyph_rotation("mixed", &['中']), (0.0, false));
        assert_eq!(glyph_rotation("mixed", &['a']), (QUARTER_TURN, true));
        assert_eq!(glyph_rotation("mixed", &['中', 'a']), (QUARTER_TURN, true));
        assert_eq!(glyph_rotation("upright", &['a']), (0.0, false));
        assert_eq!(glyph_rotation("sideways", &['中']), (QUARTER_TURN, true));
        assert!(!upright_in_vertical(&[]));
        assert!(upright_in_vertical(&[
            'あ', 'ア', '가', '\u{3000}', '\u{FF01}'
        ]));
        assert_eq!(in_ranges(&[(1, 2, 'a'), (5, 9, 'b')], 5), Some('b'));
        assert_eq!(in_ranges(&[(1, 2, 'a'), (5, 9, 'b')], 3), None);
    }
}
