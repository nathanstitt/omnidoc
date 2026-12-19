//! The structure of a PDF: paragraphs, headings,
//! lists, tables and pictures, found from the positions of the glyphs and
//! the vector graphics, as a box tree that the structure writers walk.
//!
//! The steps:
//!
//! - collect: run the content interpreter with sinks that keep the glyphs,
//!   the ruling lines and the images of a page ([`collect`]).
//! - words: glyphs to words and lines ([`words`]).
//! - tables: lattice and stream tables ([`tables`]).
//! - blocks: reading order by XY-cut, and the kind of each block
//!   ([`blocks`]).
//! - lower: the box tree ([`lower`]).
//!
//! A bad page does not stop the document: the collection of a page catches
//! a panic and keeps what it has.

mod bidi;
mod blocks;
mod collect;
mod images;
mod lower;
mod tables;
mod words;

pub(crate) use collect::ImageLimits;
pub(crate) use lower::lower;

/// Logs a step of the extraction; `message` runs only when a subscriber
/// takes the event.
fn log(message: impl FnOnce() -> String) {
    tracing::warn!("{}", message());
}

/// A glyph in device space (points, y down), turned so that its baseline
/// goes to the right: the glyphs of one rotation group into lines as
/// upright text does.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Glyph {
    /// The character; 0 if the font gives none.
    pub rune: u32,
    /// The origin on the baseline.
    pub x: f64,
    pub y: f64,
    /// `x` plus the advance.
    pub x1: f64,
    pub size: f64,
    /// A space that breaks a word.
    pub is_space: bool,
    /// The weight and slant of the font.
    pub style: omnidoc_content::FontStyle,
    /// The quarter turn of the baseline on the page
    /// ([`omnidoc_content::TextGlyph::rotation`]) that `x` and `y` undo.
    pub rotation: u8,
}

/// A ruling line: horizontal (at y = `a`, from x `b0` to `b1`) or vertical
/// (at x = `a`, from y `b0` to `b1`). `b0 <= b1`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Rule {
    pub horizontal: bool,
    pub a: f64,
    pub b0: f64,
    pub b1: f64,
}
