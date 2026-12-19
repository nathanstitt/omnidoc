//! Inline text layout: text runs to positioned glyphs, glyphs to lines, and
//! the visual order of a line.
//!
//! Text is shaped one character at a time through the character map of its
//! face. Only the scripts that need it (Arabic and its relatives) and emoji
//! sequences go through the OpenType shaper. A line breaks at spaces, and
//! at cluster boundaries where `word-break` or `overflow-wrap` permits.

mod bidi;
mod breaking;
mod complex;
mod ellipsis;
#[cfg(test)]
mod emoji_tests;
mod grapheme;
mod orientation;
mod shape;
#[rustfmt::skip]
mod tables;

/// Work counters for the tests of the cost of an algorithm: a test reads
/// how many steps a call took, which does not depend on the machine. They
/// are per thread, and only in tests.
#[cfg(test)]
pub(crate) mod work {
    use std::cell::Cell;

    thread_local! {
        static STEPS: Cell<usize> = const { Cell::new(0) };
        static SHAPINGS: Cell<usize> = const { Cell::new(0) };
    }

    pub(crate) fn step(n: usize) {
        STEPS.with(|c| c.set(c.get() + n));
    }

    pub(crate) fn shaping() {
        SHAPINGS.with(|c| c.set(c.get() + 1));
    }

    /// The steps and the shapings since the last call, and starts again.
    pub(crate) fn take() -> (usize, usize) {
        (
            STEPS.with(|c| c.replace(0)),
            SHAPINGS.with(|c| c.replace(0)),
        )
    }
}

use std::sync::Arc;

use omnidoc_font::{Face, Runes};
use omnidoc_render::{Path, Rgba8};

pub use bidi::{reorder, ParagraphDirection};
pub use breaking::{
    break_lines, break_next, break_next_wrap, count_spaces, make_line, make_visual_line, place,
    visible_width,
};
pub use breaking::{Align, Line, Placement};
pub use ellipsis::{append_ellipsis, shape_ellipsis, truncate_with_ellipsis};
pub use orientation::{glyph_rotation, vertical_advance_pt};
pub use shape::shape;

/// CSS `word-break` and `overflow-wrap`, as one mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WordBreakMode {
    #[default]
    Normal,
    /// `overflow-wrap: break-word`: a break in a word as a last resort.
    Word,
    /// `overflow-wrap: anywhere`: as `Word`, and it counts for the minimum
    /// content width.
    Anywhere,
    /// `word-break: break-all`: a break between each two clusters.
    All,
    /// `word-break: keep-all`.
    KeepAll,
}

impl WordBreakMode {
    /// A break in a word is taken before a break at a space.
    fn eager(self) -> bool {
        self == WordBreakMode::All
    }

    /// A break in a word is permitted if the line has no other break.
    fn last_resort(self) -> bool {
        matches!(
            self,
            WordBreakMode::Word | WordBreakMode::Anywhere | WordBreakMode::All
        )
    }

    /// Reports whether the mode makes the minimum content width smaller.
    pub fn affects_min_content(self) -> bool {
        matches!(self, WordBreakMode::Anywhere | WordBreakMode::All)
    }
}

/// The decoration of an inline box (`<span>` with a background, a border
/// or padding).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct InlineBoxStyle {
    pub background: Rgba8,
    pub border_color: Rgba8,
    pub border_width_pt: f64,
    pub padding_left_pt: f64,
    pub padding_right_pt: f64,
}

/// The edge of an inline box that a run or a glyph is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InlineEdge {
    #[default]
    None,
    Lead,
    Trail,
}

impl InlineBoxStyle {
    /// The border width, if the border is painted.
    fn border_pt(&self) -> f64 {
        if self.border_width_pt > 0.0 && self.border_color.a > 0 {
            self.border_width_pt
        } else {
            0.0
        }
    }

    /// The width that the start of the box takes: padding and border.
    pub(crate) fn lead_edge_pt(&self) -> f64 {
        self.padding_left_pt + self.border_pt()
    }

    pub(crate) fn trail_edge_pt(&self) -> f64 {
        self.padding_right_pt + self.border_pt()
    }

    pub(crate) fn edge_pt(&self, edge: InlineEdge) -> f64 {
        match edge {
            InlineEdge::Lead => self.lead_edge_pt(),
            InlineEdge::Trail => self.trail_edge_pt(),
            InlineEdge::None => 0.0,
        }
    }

    /// Reports whether the box has ink.
    pub fn paints(&self) -> bool {
        self.background.a > 0 || self.border_pt() > 0.0
    }

    /// Reports whether the box takes width at its edges.
    pub fn reserves(&self) -> bool {
        self.lead_edge_pt() != 0.0 || self.trail_edge_pt() != 0.0
    }
}

/// A box that a line does not break (an inline-block, a replaced element).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct AtomicItem {
    pub width_pt: f64,
    pub height_pt: f64,
    /// The left margin, in `width_pt`.
    pub margin_left_pt: f64,
    /// The distance from the top of the item down to its baseline.
    pub baseline_pt: f64,
    /// A number that the caller uses to find the fragment of the item.
    pub reference: usize,
}

/// One piece of inline content with one style.
#[derive(Debug, Clone, Default)]
pub struct Run {
    /// Not used if `hard_break` is set or `atomic` is `Some`.
    pub text: String,
    /// The `font-family` list.
    pub family: String,
    pub bold: bool,
    pub italic: bool,
    pub size_pt: f64,
    /// Alpha 0 means not set: the text is opaque.
    pub color: Rgba8,
    /// A forced line break; no glyph.
    pub hard_break: bool,
    pub atomic: Option<Arc<AtomicItem>>,
    /// CSS `white-space`.
    pub white_space: String,
    pub underline: bool,
    pub strike: bool,
    /// `vertical-align: sub` and `super`: up is positive.
    pub baseline_shift_pt: f64,
    pub word_break: WordBreakMode,
    pub inline_box: Option<Arc<InlineBoxStyle>>,
    /// The run is an edge of its inline box: it has the width of the edge
    /// and no text.
    pub inline_box_edge: InlineEdge,
    pub letter_spacing_pt: f64,
    pub word_spacing_pt: f64,
}

/// One shaped glyph, or a break, or an atomic box.
#[derive(Clone, Default)]
pub struct Glyph {
    /// Em units, y up; `None` for whitespace, a glyph with no ink, and an
    /// atomic box.
    pub outline: Option<Arc<Path>>,
    /// Points.
    pub advance: f64,
    pub color: Rgba8,
    pub size_pt: f64,
    pub ascent_pt: f64,
    pub descent_pt: f64,
    pub line_gap_pt: f64,
    /// A break opportunity; not in the width of a line that it ends.
    pub space: bool,
    /// A forced line break.
    pub hard_break: bool,
    pub atomic: Option<Arc<AtomicItem>>,
    pub no_wrap: bool,
    pub word_break: WordBreakMode,
    pub underline: bool,
    pub strike: bool,
    pub inline_box: Option<Arc<InlineBoxStyle>>,
    pub edge: InlineEdge,
    pub baseline_shift_pt: f64,
    /// For a glyph of the OpenType shaper with no characters of its own:
    /// the first character of its cluster, for the bidirectional order.
    /// 0 for none.
    pub bidi_rune: u32,
    /// An offset of the ink from the pen (mark positioning).
    pub x_shift_pt: f64,
    /// The face and the glyph, for a backend that writes text. `None` for a
    /// synthetic outline and for a character with no glyph.
    pub face: Option<Arc<Face>>,
    pub gid: u16,
    /// The characters that the glyph is.
    pub runes: Runes,
}
