//! The structure of a PDF (Go `pkg/internal/extract`): paragraphs, headings,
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

pub(crate) use lower::lower;
pub(crate) use words::Grouping;

/// The log function of the extraction.
pub(crate) type Logf = omnidoc_raster::Logf;

fn log(logf: &Logf, message: impl FnOnce() -> String) {
    if let Some(f) = logf {
        f(&message());
    }
}

/// A glyph in device space (points, y down).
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
