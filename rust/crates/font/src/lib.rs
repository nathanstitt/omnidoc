//! Font programs and PDF fonts. Port of Go `pkg/internal/font`, in progress.
//!
//! Ported: the glyph program layer ([`Program`]), the PDF font types
//! ([`new`]), the encodings, `/ToUnicode`, and the bundled substitutes
//! ([`standard`]). Not ported: the `Face` type for reflow text, WOFF, colour
//! glyphs and bitmaps.

mod encoding;
mod glyf;
mod glyph_names;
mod pdf_font;
mod program;
mod sfnt;
pub mod standard;
mod tounicode;

pub use pdf_font::{new, FontError, Logf, Provider};
pub use program::{Program, ProgramKind, UnsupportedFontProgram};
pub use sfnt::{build_sfnt, parse_sfnt_tables, SfntTables};
