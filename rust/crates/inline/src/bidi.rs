//! The visual order of a line (UAX #9). Port of Go `bidi.go`; the levels
//! come from the `unicode-bidi` crate.

use unicode_bidi::{bidi_class, BidiClass, BidiInfo, Level};

use crate::tables::MIRROR;
use crate::Glyph;

/// The base direction of a paragraph.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ParagraphDirection {
    #[default]
    Ltr,
    Rtl,
}

/// The directional formatting characters: marks, embeddings, overrides and
/// isolates.
pub(crate) fn is_bidi_control(r: u32) -> bool {
    matches!(r, 0x200E | 0x200F | 0x061C | 0x202A..=0x202E | 0x2066..=0x2069)
}

/// Reports whether text can have a right-to-left run: a character of a
/// right-to-left script, or a directional formatting character. Text of
/// an LTR paragraph with none is in visual order already.
fn has_bidi_content(text: &[char]) -> bool {
    text.iter().any(|&c| {
        matches!(
            u32::from(c),
            0x0590..=0x08FF | 0x200E..=0x200F | 0x202A..=0x202E | 0x2066..=0x2069 | 0xFB1D..=0xFDFF
                | 0xFE70..=0xFEFF | 0x10800..=0x10FFF | 0x1E800..=0x1EFFF
        )
    })
}

/// The characters of a line, and the glyph of each. A glyph with no
/// character is its cluster character, or U+FFFC (an object).
fn line_text(glyphs: &[Glyph]) -> (Vec<char>, Vec<usize>) {
    let (mut text, mut glyph_of) = (
        Vec::with_capacity(glyphs.len()),
        Vec::with_capacity(glyphs.len()),
    );
    for (i, g) in glyphs.iter().enumerate() {
        let runes = g.runes.as_slice();
        if runes.is_empty() {
            let cluster = char::from_u32(g.bidi_rune).filter(|_| g.bidi_rune != 0);
            text.push(cluster.unwrap_or('\u{FFFC}'));
            glyph_of.push(i);
        } else {
            text.extend_from_slice(runes);
            glyph_of.extend(std::iter::repeat_n(i, runes.len()));
        }
    }
    (text, glyph_of)
}

/// The glyphs of a line in visual order, left to right. `None` if the
/// logical order is the visual order already.
///
/// The order is that of the Go engine: the line is cut into runs where the
/// direction of the level changes; an RTL paragraph has its runs in
/// reverse order; the glyphs of an RTL run are in reverse order. A glyph
/// in an RTL run is mirrored (rule L4). For levels above 1 (a number in
/// right-to-left text) this is not the full rule L2.
pub fn reorder(glyphs: &[Glyph], dir: ParagraphDirection) -> Option<Vec<Glyph>> {
    if glyphs.len() < 2 {
        return None;
    }
    let (text, glyph_of) = line_text(glyphs);
    if dir == ParagraphDirection::Ltr && !has_bidi_content(&text) {
        return None;
    }
    // The levels are those of the text before the first paragraph
    // separator (a carriage return is one). The last run goes on to the end
    // of the line, with its direction. That is what the Go library gives.
    let prefix = text
        .iter()
        .position(|&c| bidi_class(c) == BidiClass::B)
        .unwrap_or(text.len());
    if prefix == 0 {
        return None;
    }
    // An LTR paragraph takes its direction from its first strong
    // character; an RTL paragraph is RTL.
    let string: String = text[..prefix].iter().collect();
    let base = (dir == ParagraphDirection::Rtl).then(Level::rtl);
    let info = BidiInfo::new(&string, base);
    let [paragraph] = info.paragraphs.as_slice() else {
        return None;
    };
    let levels = info.reordered_levels_per_char(paragraph, paragraph.range.clone());
    if levels.len() != prefix {
        return None;
    }

    // Runs of one direction, in logical order: (start, end).
    let mut runs: Vec<(usize, usize)> = Vec::new();
    for i in 0..levels.len() {
        match runs.last_mut() {
            Some(run) if levels[run.0].is_rtl() == levels[i].is_rtl() => run.1 = i + 1,
            _ => runs.push((i, i + 1)),
        }
    }
    if let Some(last) = runs.last_mut() {
        last.1 = text.len();
    }
    if dir == ParagraphDirection::Rtl {
        runs.reverse();
    }
    let mut out = Vec::with_capacity(glyphs.len());
    let mut emitted = vec![false; glyphs.len()];
    for (start, end) in runs {
        let rtl = levels[start].is_rtl();
        let positions: Box<dyn Iterator<Item = usize>> = if rtl {
            Box::new((start..end).rev())
        } else {
            Box::new(start..end)
        };
        for pos in positions {
            // A glyph with more than one character is placed at its first
            // position in the visual order.
            let gi = glyph_of[pos];
            if std::mem::replace(&mut emitted[gi], true) {
                continue;
            }
            let mut g = glyphs[gi].clone();
            if rtl {
                mirror(&mut g);
            }
            out.push(g);
        }
    }
    Some(out)
}

/// Replaces a glyph by the glyph of its mirror character (`(` and `)`), if
/// its face has one.
fn mirror(g: &mut Glyph) {
    let ([r], Some(face)) = (g.runes.as_slice(), &g.face) else {
        return;
    };
    let r = u32::from(*r);
    let i = match MIRROR.binary_search_by_key(&r, |&(from, _)| from) {
        Ok(i) => i,
        Err(_) => return,
    };
    let m = MIRROR[i].1;
    let Some((outline, advance)) = face.glyph_shared(m) else {
        return;
    };
    g.outline = outline;
    g.advance = advance * g.size_pt;
    if let Some(gid) = face.gid(m) {
        g.gid = gid as u16;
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

    fn visual(text: &str, dir: ParagraphDirection) -> Option<String> {
        reorder(&glyphs(text), dir)
            .map(|g| g.iter().flat_map(|g| g.runes.as_slice().to_vec()).collect())
    }

    // Go TestReorder*.
    #[test]
    fn order() {
        use ParagraphDirection::*;
        assert_eq!(visual("plain latin", Ltr), None);
        assert_eq!(
            visual("abc \u{5D0}\u{5D1}\u{5D2} def", Ltr),
            Some("abc \u{5D2}\u{5D1}\u{5D0} def".into())
        );
        assert_eq!(
            visual("\u{5D0}\u{5D1}\u{5D2}", Ltr),
            Some("\u{5D2}\u{5D1}\u{5D0}".into())
        );
        // In an RTL paragraph the Latin run is at the left.
        assert_eq!(
            visual("\u{5D0}\u{5D1} ab", Rtl),
            Some("ab \u{5D1}\u{5D0}".into())
        );
        assert_eq!(visual("ab", Rtl), Some("ab".into()));
        assert_eq!(visual("a", Rtl), None);
        // After a paragraph separator the text has the direction of the
        // run before it.
        assert_eq!(
            visual("\u{5D0}\u{5D1}\rab", Ltr),
            Some("ba\r\u{5D1}\u{5D0}".into())
        );
        assert_eq!(visual("\r\u{5D0}\u{5D1}", Ltr), None);
        assert!(is_bidi_control(0x200F) && !is_bidi_control(0x200D));
    }
}
