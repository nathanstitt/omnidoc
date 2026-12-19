//! Marked content with an `/ActualText` (ISO 32000-1 14.9.4): the text that
//! a sequence of glyphs stands for, when the glyph codes do not give it (a
//! ligature, a letter drawn as several glyphs, a glyph that several letters
//! share). The text sink gets that text in place of the text of the glyphs.

use crate::sink::TextGlyph;

/// The open marked-content sequences: for each, whether it started the
/// `/ActualText` span that is open. An inner `/ActualText` in an open span
/// is part of it (the outer text stands for all of its glyphs).
#[derive(Default)]
pub(crate) struct MarkedContent {
    opened_span: Vec<bool>,
    span: Option<ActualSpan>,
}

struct ActualSpan {
    text: Vec<char>,
    glyphs: Vec<TextGlyph>,
}

impl MarkedContent {
    /// A `BMC`, or a `BDC` with `actual` as its `/ActualText` (if it has
    /// one).
    pub(crate) fn begin(&mut self, actual: Option<Vec<char>>) {
        let opens = self.span.is_none() && actual.is_some();
        if let (true, Some(text)) = (opens, actual) {
            self.span = Some(ActualSpan {
                text,
                glyphs: Vec::new(),
            });
        }
        self.opened_span.push(opens);
    }

    /// An `EMC`: the glyphs of a span that ends, as its text. An `EMC` with
    /// no open sequence does nothing.
    pub(crate) fn end(&mut self) -> Vec<TextGlyph> {
        match self.opened_span.pop() {
            Some(true) => self.span.take().map(ActualSpan::finish).unwrap_or_default(),
            _ => Vec::new(),
        }
    }

    /// The span that is still open at the end of the content, as its text.
    pub(crate) fn finish(&mut self) -> Vec<TextGlyph> {
        self.opened_span.clear();
        self.span.take().map(ActualSpan::finish).unwrap_or_default()
    }

    /// Keeps a shown glyph for the open span; gives it back if no span is
    /// open.
    pub(crate) fn take(&mut self, g: TextGlyph) -> Option<TextGlyph> {
        match self.span.as_mut() {
            Some(span) => {
                span.glyphs.push(g);
                None
            }
            None => Some(g),
        }
    }
}

impl ActualSpan {
    /// The text as glyphs that share the extent of the glyphs of the span,
    /// one for each character, from left to right in the order of the text,
    /// or from right to left for right-to-left text: the glyphs of such
    /// text are in visual order, and the extraction reverses a
    /// right-to-left word. The glyph with the largest advance (the base of
    /// a cluster, not a mark or a dot) gives the baseline and the font. An
    /// empty text, or a span with no glyph, gives none.
    fn finish(self) -> Vec<TextGlyph> {
        let Some(base) = self
            .glyphs
            .iter()
            .max_by(|a, b| a.advance.total_cmp(&b.advance))
            .cloned()
        else {
            return Vec::new();
        };
        if self.text.is_empty() {
            return Vec::new();
        }
        let x0 = self
            .glyphs
            .iter()
            .map(|g| g.x)
            .fold(f64::INFINITY, f64::min);
        let x1 = self
            .glyphs
            .iter()
            .map(|g| g.x + g.advance)
            .fold(f64::NEG_INFINITY, f64::max);
        let n = self.text.len();
        let w = (x1 - x0).max(0.0) / n as f64;
        let rtl = first_strong_is_rtl(&self.text);
        self.text
            .iter()
            .enumerate()
            .map(|(i, &c)| {
                let slot = if rtl { n - 1 - i } else { i };
                TextGlyph {
                    rune: u32::from(c),
                    x: x0 + w * slot as f64,
                    advance: w,
                    is_space: c.is_whitespace(),
                    ..base.clone()
                }
            })
            .collect()
    }
}

/// The first character with a strong direction is right-to-left: Hebrew,
/// Arabic, Syriac, Thaana, N'Ko and the other right-to-left blocks, and
/// their presentation forms.
fn first_strong_is_rtl(text: &[char]) -> bool {
    for &c in text {
        if is_rtl(c) {
            return true;
        }
        if c.is_alphabetic() {
            return false;
        }
    }
    false
}

fn is_rtl(c: char) -> bool {
    let is_mark = matches!(c as u32, 0x0591..=0x05C7 | 0x0610..=0x061A | 0x064B..=0x065F | 0x0670 | 0x06D6..=0x06ED);
    !is_mark
        && matches!(c as u32,
            0x0590..=0x08FF
            | 0xFB1D..=0xFDFF
            | 0xFE70..=0xFEFF
            | 0x10800..=0x10FFF
            | 0x1E800..=0x1EFFF)
}

/// A text string (ISO 32000-1 7.9.2.2): UTF-16BE or UTF-8 after its byte
/// order mark, else PDFDocEncoding.
pub(crate) fn decode_text_string(b: &[u8]) -> Vec<char> {
    if let Some(rest) = b.strip_prefix(&[0xFE, 0xFF]) {
        let units: Vec<u16> = rest
            .chunks_exact(2)
            .map(|p| u16::from_be_bytes([p[0], p[1]]))
            .collect();
        return char::decode_utf16(units)
            .map(|r| r.unwrap_or('\u{FFFD}'))
            .collect();
    }
    if let Some(rest) = b.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return String::from_utf8_lossy(rest).chars().collect();
    }
    b.iter().map(|&c| pdf_doc_char(c)).collect()
}

/// A PDFDocEncoding code (ISO 32000-1 Annex D). Codes with no character
/// are U+FFFD.
fn pdf_doc_char(c: u8) -> char {
    const LOW: [u16; 8] = [
        0x02D8, 0x02C7, 0x02C6, 0x02D9, 0x02DD, 0x02DB, 0x02DA, 0x02DC,
    ];
    const HIGH: [u16; 33] = [
        0x2022, 0x2020, 0x2021, 0x2026, 0x2014, 0x2013, 0x0192, 0x2044, 0x2039, 0x203A, 0x2212,
        0x2030, 0x201E, 0x201C, 0x201D, 0x2018, 0x2019, 0x201A, 0x2122, 0xFB01, 0xFB02, 0x0141,
        0x0152, 0x0160, 0x0178, 0x017D, 0x0131, 0x0142, 0x0153, 0x0161, 0x017E, 0xFFFD, 0x20AC,
    ];
    let code = match c {
        0x18..=0x1F => LOW[usize::from(c - 0x18)],
        0x80..=0xA0 => HIGH[usize::from(c - 0x80)],
        0x7F | 0xAD => 0xFFFD,
        _ => u16::from(c),
    };
    char::from_u32(u32::from(code)).unwrap_or('\u{FFFD}')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_strings() {
        assert_eq!(decode_text_string(b"\xFE\xFF\x05\xE9"), vec!['\u{05E9}']);
        assert_eq!(decode_text_string(b"\xEF\xBB\xBFab"), vec!['a', 'b']);
        assert_eq!(
            decode_text_string(b"\x8D\x93\x18\xA0e"),
            vec!['\u{201C}', '\u{FB01}', '\u{02D8}', '\u{20AC}', 'e']
        );
        assert_eq!(decode_text_string(b"\x9F"), vec!['\u{FFFD}']);
    }

    #[test]
    fn unbalanced_end_does_nothing() {
        let mut m = MarkedContent::default();
        assert!(m.end().is_empty());
        m.begin(Some(vec!['a']));
        m.begin(Some(vec!['b']));
        assert!(m.end().is_empty());
        assert!(m.finish().is_empty());
    }
}
