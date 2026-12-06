//! PDF content-stream interpreter: it reads the operators of a content
//! stream and drives a `render::Device`. It does not touch pixels, so each
//! backend (raster, SVG, PDF) uses it.
//!
//! Port of Go `pkg/internal/content`.

mod font;
mod interp;
mod resources;
mod sink;
mod state;

pub use font::{FontStyle, Glyph, GlyphSource};
pub use interp::{Interpreter, Options};
pub use resources::{ExtGStateParams, Form, Resources, SoftMask, TintFn, TintTransform};
pub use sink::{TextGlyph, VectorKind, VectorOp};
