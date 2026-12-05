//! Grapheme cluster boundaries (UAX #29), on the glyphs of a line. Port of
//! Go `grapheme.go` and the cluster code of `wordbreak.go`.

use crate::orientation::in_ranges;
use crate::tables::{EXTENDED_PICTOGRAPHIC, GRAPHEME_CLASS};
use crate::Glyph;

// The grapheme cluster break classes, with the numbers of the table.
const OTHER: u8 = 0;
const CR: u8 = 1;
const LF: u8 = 2;
const CONTROL: u8 = 3;
const EXTEND: u8 = 4;
const ZWJ: u8 = 5;
const REGIONAL_INDICATOR: u8 = 6;
const PREPEND: u8 = 7;
const SPACING_MARK: u8 = 8;
const L: u8 = 9;
const V: u8 = 10;
const T: u8 = 11;
const LV: u8 = 12;
const LVT: u8 = 13;

fn class(r: char) -> u8 {
    in_ranges(GRAPHEME_CLASS, u32::from(r)).unwrap_or(OTHER)
}

fn is_extended_pictographic(r: char) -> bool {
    in_ranges(EXTENDED_PICTOGRAPHIC, u32::from(r)).is_some()
}

/// The state that the rules for emoji sequences (GB11) and flags (GB12,
/// GB13) need.
#[derive(Default, Clone, Copy)]
struct State {
    /// The text ends with a pictograph, marks, and a joiner.
    picto_zwj: bool,
    in_picto: bool,
    /// The count of regional indicators at the end of the text.
    ri_run: usize,
}

impl State {
    fn advance(&mut self, r: char, c: u8) {
        self.ri_run = if c == REGIONAL_INDICATOR {
            self.ri_run + 1
        } else {
            0
        };
        if is_extended_pictographic(r) {
            (self.in_picto, self.picto_zwj) = (true, false);
        } else if c == EXTEND {
            self.picto_zwj = false;
        } else if c == ZWJ {
            self.picto_zwj = self.in_picto;
            self.in_picto = false;
        } else {
            (self.in_picto, self.picto_zwj) = (false, false);
        }
    }
}

/// Reports whether there is a cluster boundary before `next`, after a
/// character of class `prev` with the state `s`.
fn boundary(next: char, prev: u8, next_class: u8, s: State) -> bool {
    let n = next_class;
    let no_break = (prev == CR && n == LF)
        // GB4 and GB5 are breaks, and are before the rules below.
        || (!matches!(prev, CONTROL | CR | LF)
            && !matches!(n, CONTROL | CR | LF)
            && ((prev == L && matches!(n, L | V | LV | LVT))
                || (matches!(prev, LV | V) && matches!(n, V | T))
                || (matches!(prev, LVT | T) && n == T)
                || matches!(n, EXTEND | ZWJ | SPACING_MARK)
                || prev == PREPEND
                || (s.picto_zwj && is_extended_pictographic(next))
                || (prev == REGIONAL_INDICATOR && n == REGIONAL_INDICATOR && s.ri_run % 2 == 1)));
    !no_break
}

/// A glyph that can be in the middle of a cluster: only marks, joiners,
/// regional indicators and pictographs.
fn contributes_state(g: &Glyph) -> bool {
    g.atomic.is_none()
        && !g.hard_break
        && !g.runes.as_slice().is_empty()
        && g.runes.as_slice().iter().all(|&r| {
            matches!(class(r), EXTEND | ZWJ | REGIONAL_INDICATOR) || is_extended_pictographic(r)
        })
}

/// Reports whether a line can break before glyph `i`: glyph `i` is the
/// start of a grapheme cluster. A glyph with no characters, a break and an
/// atomic box are boundaries.
pub fn cluster_start(glyphs: &[Glyph], i: usize) -> bool {
    if i == 0 || i >= glyphs.len() {
        return false;
    }
    let (prev, cur) = (&glyphs[i - 1], &glyphs[i]);
    if cur.atomic.is_some() || prev.atomic.is_some() || cur.hard_break || prev.hard_break {
        return true;
    }
    let Some(&next) = cur.runes.as_slice().first() else {
        return true;
    };
    if prev.runes.as_slice().is_empty() {
        return true;
    }
    // The state needs the glyphs before `i - 1` that can be in its cluster.
    let mut start = i - 1;
    while start > 0 && contributes_state(&glyphs[start - 1]) {
        start -= 1;
    }
    let mut state = State::default();
    let mut last = OTHER;
    for g in &glyphs[start..i] {
        for &r in g.runes.as_slice() {
            last = class(r);
            state.advance(r, last);
        }
    }
    boundary(next, last, class(next), state)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn glyphs(text: &str) -> Vec<Glyph> {
        text.chars()
            .map(|c| Glyph {
                runes: std::iter::once(c).collect(),
                ..Default::default()
            })
            .collect()
    }

    fn starts(text: &str) -> String {
        let g = glyphs(text);
        (0..g.len())
            .map(|i| if cluster_start(&g, i) { '|' } else { '.' })
            .collect()
    }

    // Go TestClusterStart*.
    #[test]
    fn clusters() {
        assert_eq!(starts("abc"), ".||");
        assert_eq!(starts("e\u{301}a"), "..|");
        assert_eq!(starts("\r\na"), "..|");
        // Two flags: a break between the pairs.
        assert_eq!(starts("\u{1F1FA}\u{1F1F8}\u{1F1EB}\u{1F1F7}"), "..|.");
        // A family: pictographs with joiners are one cluster.
        assert_eq!(
            starts("\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}a"),
            ".....|"
        );
        // Hangul syllable parts.
        assert_eq!(starts("\u{1100}\u{1161}\u{11A8}\u{1100}"), "...|");
        let mut g = glyphs("ab");
        g[1].runes = Default::default();
        assert!(cluster_start(&g, 1) && !cluster_start(&g, 0) && !cluster_start(&g, 2));
    }
}
