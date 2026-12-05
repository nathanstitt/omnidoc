//! Font programs, faces and PDF fonts. Port of Go `pkg/internal/font`.
//!
//! [`Program`] is the glyph program layer. [`Face`] is the font of reflow
//! text (HTML, DOCX): characters to outlines, WOFF and WOFF2 containers,
//! colour glyphs. [`new`] makes the font of a PDF font dictionary.
//! [`standard`] has the bundled substitutes.

mod bitmap;
mod bullet;
mod colr;
mod encoding;
mod face;
mod glyf;
mod glyph_names;
mod pdf_font;
mod program;
mod runes;
mod sfnt;
pub mod standard;
mod tounicode;
mod woff;

pub use bitmap::ColorBitmap;
pub use bullet::circle_path;
pub use colr::{ColorGradient, ColorLayer, Extend, GradientStop};
pub use face::{Face, LoadError, Style};
pub use pdf_font::{new, FontError, Logf, Provider};
pub use program::{Program, ProgramKind, UnsupportedFontProgram};
pub use runes::Runes;
pub use sfnt::{build_sfnt, parse_sfnt_tables, SfntTables};
pub use woff::InvalidWoff;
