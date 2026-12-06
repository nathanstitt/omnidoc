//! Font programs, faces and PDF fonts.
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

pub use bullet::circle_path;
pub use colr::{ColorGradient, Extend, GradientStop};
pub use encoding::is_standard_latin;
pub use face::{Face, FaceInfo, LoadError, Style};
pub use pdf_font::{new, new_with_warnings, FontError, Provider};
pub(crate) use program::Program;
pub use program::{ProgramKind, UnsupportedFontProgram};
pub use runes::Runes;
pub use sfnt::{build_sfnt, parse_sfnt_tables, SfntTables};
pub use woff::InvalidWoff;
