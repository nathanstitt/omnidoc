//! Grapheme cluster boundaries (UAX #29), on the glyphs of a line.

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

/// The length, in characters, of the grapheme cluster at the start of
/// `text` (UAX #29 extended clusters); 0 for no text.
pub(crate) fn cluster_len(text: &[u32]) -> usize {
    let Some(first) = text.first().and_then(|&r| char::from_u32(r)) else {
        return text.len().min(1);
    };
    let mut state = State::default();
    let mut last = class(first);
    state.advance(first, last);
    for (i, &r) in text.iter().enumerate().skip(1) {
        #[cfg(test)]
        crate::work::step(1);
        let Some(c) = char::from_u32(r) else {
            return i;
        };
        let next = class(c);
        if boundary(c, last, next, state) {
            return i;
        }
        state.advance(c, next);
        last = next;
    }
    text.len()
}

/// U+20E3 COMBINING ENCLOSING KEYCAP, the end of a keycap sequence.
pub(crate) const KEYCAP: u32 = 0x20E3;

/// Reports whether a cluster is an emoji sequence: more than one character,
/// with a pictograph, a regional indicator or a keycap (a ZWJ sequence, a
/// flag, a skin tone, an emoji presentation selector, `1️⃣`).
pub(crate) fn is_emoji_sequence(cluster: &[u32]) -> bool {
    let emoji = |c: char| is_extended_pictographic(c) || class(c) == REGIONAL_INDICATOR;
    cluster.len() > 1
        && cluster
            .iter()
            .any(|&r| r == KEYCAP || char::from_u32(r).is_some_and(emoji))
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
///
/// Each call walks back over the cluster before `i`; a search that asks for
/// glyph after glyph uses [`ClusterStarts`].
#[cfg(test)]
pub(crate) fn cluster_start(glyphs: &[Glyph], i: usize) -> bool {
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

/// The cluster starts of the glyphs of one line ([`cluster_start`] for
/// each glyph), worked out forward once and kept. The state before glyph
/// `i` folds the glyphs from the start of its cluster; the state before
/// `i + 1` is that state and glyph `i` when glyph `i - 1` can be in a
/// cluster with it, and glyph `i` alone if not. So the starts of n glyphs
/// cost O(n), where asking [`cluster_start`] for each glyph of one long
/// cluster (a letter and many marks) costs O(n^2).
///
/// The glyphs must stay the same, or only grow at the end, between calls;
/// [`ClusterStarts::clear`] starts again.
#[derive(Default)]
pub(crate) struct ClusterStarts {
    starts: Vec<bool>,
    state: State,
    last: u8,
    /// The glyphs folded into the state, a work counter for the tests.
    pub(crate) work: usize,
}

impl ClusterStarts {
    pub(crate) fn clear(&mut self) {
        self.starts.clear();
        (self.state, self.last) = (State::default(), OTHER);
    }

    /// [`cluster_start`] of glyph `i`.
    pub(crate) fn is_start(&mut self, glyphs: &[Glyph], i: usize) -> bool {
        if i >= glyphs.len() {
            return false;
        }
        while self.starts.len() <= i {
            let s = self.next_start(glyphs, self.starts.len());
            self.starts.push(s);
        }
        self.starts[i]
    }

    /// The start of glyph `i`, with the state before glyph `i - 1` held.
    fn next_start(&mut self, glyphs: &[Glyph], i: usize) -> bool {
        if i == 0 {
            return false;
        }
        if i == 1 || !contributes_state(&glyphs[i - 2]) {
            (self.state, self.last) = (State::default(), OTHER);
        }
        let (prev, cur) = (&glyphs[i - 1], &glyphs[i]);
        self.work += 1;
        for &r in prev.runes.as_slice() {
            self.last = class(r);
            self.state.advance(r, self.last);
        }
        if cur.atomic.is_some() || prev.atomic.is_some() || cur.hard_break || prev.hard_break {
            return true;
        }
        let Some(&next) = cur.runes.as_slice().first() else {
            return true;
        };
        if prev.runes.as_slice().is_empty() {
            return true;
        }
        boundary(next, self.last, class(next), self.state)
    }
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

    #[test]
    fn cluster_lengths() {
        let len = |s: &str| cluster_len(&s.chars().map(u32::from).collect::<Vec<_>>());
        assert_eq!(len(""), 0);
        assert_eq!(len("ab"), 1);
        assert_eq!(len("e\u{301}a"), 2);
        assert_eq!(len("\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}a"), 5);
        assert_eq!(len("\u{1F1FA}\u{1F1F8}\u{1F1EB}\u{1F1F7}"), 2);
        assert_eq!(len("\u{1F44D}\u{1F3FD}!"), 2);
        assert_eq!(len("\u{2764}\u{FE0F}x"), 2);
        let seq = |s: &str| is_emoji_sequence(&s.chars().map(u32::from).collect::<Vec<_>>());
        assert!(seq("\u{1F1FA}\u{1F1F8}") && seq("\u{2764}\u{FE0F}"));
        assert_eq!(len("1\u{FE0F}\u{20E3}2"), 3);
        assert!(seq("1\u{FE0F}\u{20E3}") && seq("#\u{20E3}"));
        assert!(!seq("e\u{301}") && !seq("\u{1F600}"));
    }

    /// The pieces of the generated glyph rows: a letter, a mark, a joiner,
    /// a pictograph, a regional indicator, CR, LF, Hangul L and V, a glyph
    /// with no characters, a break, and a glyph of two characters.
    fn piece(k: usize) -> Glyph {
        let one = |c: char| Glyph {
            runes: std::iter::once(c).collect(),
            ..Default::default()
        };
        match k {
            0 => one('a'),
            1 => one('\u{301}'),
            2 => one('\u{200D}'),
            3 => one('\u{1F468}'),
            4 => one('\u{1F1FA}'),
            5 => one('\r'),
            6 => one('\n'),
            7 => one('\u{1100}'),
            8 => one('\u{1161}'),
            9 => Glyph::default(),
            10 => Glyph {
                hard_break: true,
                ..Default::default()
            },
            _ => Glyph {
                runes: ['\u{1F468}', '\u{200D}'].into_iter().collect(),
                ..Default::default()
            },
        }
    }

    const PIECES: usize = 12;

    fn same_starts(g: &[Glyph]) {
        let mut cs = ClusterStarts::default();
        for i in 0..=g.len() {
            assert_eq!(cs.is_start(g, i), cluster_start(g, i), "glyph {i}");
        }
        // Asked in reverse, as the break search asks.
        let mut cs = ClusterStarts::default();
        for i in (0..=g.len()).rev() {
            assert_eq!(cs.is_start(g, i), cluster_start(g, i), "glyph {i}, reverse");
        }
    }

    /// The kept starts are the starts of `cluster_start`: every row of up
    /// to four pieces, and rows of 40 pieces from a fixed generator.
    #[test]
    fn kept_starts_are_the_starts() {
        for len in 0..=4u32 {
            for mut code in 0..PIECES.pow(len) {
                let mut g = Vec::new();
                for _ in 0..len {
                    g.push(piece(code % PIECES));
                    code /= PIECES;
                }
                same_starts(&g);
            }
        }
        let mut x: u64 = 0x9E37_79B9_7F4A_7C15;
        for _ in 0..2000 {
            let g: Vec<Glyph> = (0..40)
                .map(|_| {
                    x = x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
                    piece((x >> 33) as usize % PIECES)
                })
                .collect();
            same_starts(&g);
        }
    }
}
