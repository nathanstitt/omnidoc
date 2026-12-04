//! The public API of omnidoc: open, render and convert documents. Port of
//! Go `pkg/omnidoc`.

mod detect;
mod document;
mod error;
mod format;
mod gzip;

pub use detect::detect_format;
pub use document::{Document, Logf, OpenOptions, PageResult, RasterOptions};
pub use error::{Error, ErrorKind};
pub use format::{can_convert, Format};
pub use omnidoc_render::{Pixmap, Rgba8};
