//! Marked content with an `/ActualText` (ISO 32000-1 14.9.4): the text that
//! a sequence of glyphs stands for, when the glyph codes do not give it (a
//! ligature, a letter drawn as several glyphs, a glyph that several letters
//! share). The text sink gets that text in place of the text of the glyphs.

use crate::sink::TextGlyph;

/// The most characters that one `/ActualText` gives. A longer one is not
/// used: its span keeps the text of its glyphs. A span gives one text
/// glyph for each character, so without a limit a property list that many
/// spans share could make a small file give a very large text.
pub(crate) const MAX_ACTUAL_TEXT: usize = 1024;
/// The most characters that the `/ActualText` of the spans of one content
/// stream (a page and its forms) give, together. A span past it keeps the
/// text of its glyphs.
pub(crate) const ACTUAL_TEXT_BUDGET: usize = 64 * 1024;
/// The most characters past the first that the glyphs of one content
/// stream give, for glyphs whose code maps to more than one character (a
/// ligature, an emoji sequence). A glyph past it gives its first character.
pub(crate) const MORE_TEXT_BUDGET: usize = 64 * 1024;
/// The most marked-content sequences that are open in each other. Deeper
/// ones are only counted, so that their `EMC` operators stay balanced.
pub(crate) const MAX_DEPTH: usize = 256;

/// The open marked-content sequences: for each, whether it started the
/// `/ActualText` span that is open. An inner `/ActualText` in an open span
/// is part of it (the outer text stands for all of its glyphs).
pub(crate) struct MarkedContent {
    opened_span: Vec<bool>,
    /// The open sequences past [`MAX_DEPTH`].
    deeper: usize,
    /// The depth when the form that runs started: an `EMC` of the form
    /// does not end a sequence of its caller.
    floor: usize,
    span: Option<ActualSpan>,
    /// The characters that `/ActualText` can still give.
    budget: usize,
    /// The budget was too small for a span, and a log line tells it.
    over_budget: bool,
}

impl Default for MarkedContent {
    fn default() -> Self {
        MarkedContent {
            opened_span: Vec::new(),
            deeper: 0,
            floor: 0,
            span: None,
            budget: ACTUAL_TEXT_BUDGET,
            over_budget: false,
        }
    }
}

struct ActualSpan {
    text: Vec<char>,
    glyphs: Vec<TextGlyph>,
}

impl MarkedContent {
    /// A `BDC` here can start a span: none is open, and the sequence is
    /// not too deep. The caller gets the `/ActualText` only then.
    pub(crate) fn can_open_span(&self) -> bool {
        self.span.is_none() && self.opened_span.len() < MAX_DEPTH
    }

    /// A `BMC`, or a `BDC` with `actual` as its `/ActualText` (if it has
    /// one): a text string, not decoded.
    pub(crate) fn begin(&mut self, actual: Option<&[u8]>) {
        if self.opened_span.len() >= MAX_DEPTH {
            self.deeper += 1;
            return;
        }
        let text = actual
            .filter(|_| self.span.is_none())
            .and_then(|b| self.accept(b));
        let opens = text.is_some();
        if let Some(text) = text {
            self.span = Some(ActualSpan {
                text,
                glyphs: Vec::new(),
            });
        }
        self.opened_span.push(opens);
    }

    /// The characters of an `/ActualText`, if it is not too long and the
    /// budget has room for them.
    fn accept(&mut self, b: &[u8]) -> Option<Vec<char>> {
        // A character takes at least one byte after the byte order mark,
        // so a longer string is too long before it is decoded.
        if b.len() > 4 * MAX_ACTUAL_TEXT + 3 {
            tracing::warn!(
                "content: /ActualText of {} bytes is too long, the glyphs keep their text",
                b.len()
            );
            return None;
        }
        let text = decode_text_string(b);
        if text.len() > MAX_ACTUAL_TEXT {
            tracing::warn!(
                "content: /ActualText of {} characters is too long, the glyphs keep their text",
                text.len()
            );
            return None;
        }
        if text.len() > self.budget {
            if !self.over_budget {
                tracing::warn!(
                    "content: the /ActualText of the page passes {ACTUAL_TEXT_BUDGET} characters, the glyphs keep their text"
                );
                self.over_budget = true;
            }
            return None;
        }
        self.budget -= text.len();
        Some(text)
    }

    fn depth(&self) -> usize {
        self.opened_span.len() + self.deeper
    }

    /// An `EMC`: the glyphs of a span that ends, as its text. An `EMC` with
    /// no open sequence, or none that the running form opened, does
    /// nothing.
    pub(crate) fn end(&mut self) -> Vec<TextGlyph> {
        if self.depth() <= self.floor {
            return Vec::new();
        }
        self.end_one()
    }

    fn end_one(&mut self) -> Vec<TextGlyph> {
        if self.deeper > 0 {
            self.deeper -= 1;
            return Vec::new();
        }
        match self.opened_span.pop() {
            Some(true) => self.span.take().map(ActualSpan::finish).unwrap_or_default(),
            _ => Vec::new(),
        }
    }

    /// A form starts: its `EMC` operators end only the sequences that it
    /// opens. Gives the floor of the caller, for [`Self::leave_form`].
    pub(crate) fn enter_form(&mut self) -> usize {
        let depth = self.depth();
        std::mem::replace(&mut self.floor, depth)
    }

    /// A form ends: the sequences that it opened and did not end, end, and
    /// give their text.
    pub(crate) fn leave_form(&mut self, caller_floor: usize) -> Vec<TextGlyph> {
        let mut out = Vec::new();
        while self.depth() > self.floor {
            out.extend(self.end_one());
        }
        self.floor = caller_floor;
        out
    }

    /// The span that is still open at the end of the content, as its text.
    pub(crate) fn finish(&mut self) -> Vec<TextGlyph> {
        self.opened_span.clear();
        self.deeper = 0;
        self.floor = 0;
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
        // The extent along the baseline of the base (a quarter turn): the
        // place of each glyph along it. The other coordinate is the base's.
        let (ux, uy) = match base.rotation {
            1 => (0.0, 1.0),
            2 => (-1.0, 0.0),
            3 => (0.0, -1.0),
            _ => (1.0, 0.0),
        };
        let along = |g: &TextGlyph| g.x * ux + g.y * uy;
        let t0 = self.glyphs.iter().map(along).fold(f64::INFINITY, f64::min);
        let t1 = self
            .glyphs
            .iter()
            .map(|g| along(g) + g.advance)
            .fold(f64::NEG_INFINITY, f64::max);
        let from = if uy == 0.0 {
            (ux * t0, base.y)
        } else {
            (base.x, uy * t0)
        };
        let length = (t1 - t0).max(0.0);
        share_extent(&base, from, (ux * length, uy * length), &self.text)
    }
}

/// The characters `text` as glyphs like `base` that share the extent from
/// `from` along the baseline vector `along`, one for each character, in
/// the order of the text, or backwards for right-to-left text (the glyphs
/// of such text are in visual order, and the extraction reverses a
/// right-to-left word). A span of `/ActualText` and a glyph whose code
/// maps to more than one character give their text so.
pub(crate) fn share_extent(
    base: &TextGlyph,
    from: (f64, f64),
    along: (f64, f64),
    text: &[char],
) -> Vec<TextGlyph> {
    let n = text.len();
    if n == 0 {
        return Vec::new();
    }
    let step = (along.0 / n as f64, along.1 / n as f64);
    let advance = step.0.hypot(step.1);
    let rtl = first_strong_is_rtl(text);
    text.iter()
        .enumerate()
        .map(|(i, &c)| {
            let slot = if rtl { n - 1 - i } else { i } as f64;
            TextGlyph {
                rune: u32::from(c),
                x: from.0 + step.0 * slot,
                y: from.1 + step.1 * slot,
                advance,
                is_space: c.is_whitespace(),
                ..base.clone()
            }
        })
        .collect()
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
fn decode_text_string(b: &[u8]) -> Vec<char> {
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
        m.begin(Some(b"a"));
        m.begin(Some(b"b"));
        assert!(m.end().is_empty());
        assert!(m.finish().is_empty());
    }

    #[test]
    fn deep_nesting_keeps_a_bounded_stack() {
        let mut m = MarkedContent::default();
        for _ in 0..10_000 {
            m.begin(None);
        }
        assert_eq!(m.opened_span.len(), MAX_DEPTH);
        for _ in 0..10_000 {
            m.end();
        }
        assert_eq!(m.depth(), 0);
    }
}
