//! Font programs and PDF fonts. Port of Go `pkg/internal/font`, in progress:
//! the glyph program layer is ported; the PDF font types and the `Face` type
//! are not.

mod glyf;
mod glyph_names;
mod program;

pub use program::{Program, ProgramKind, UnsupportedFontProgram};
