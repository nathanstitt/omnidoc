//! The public API of omnidoc: open, render and convert documents. Port of
//! Go `pkg/omnidoc`.

mod detect;
mod format;
mod gzip;

pub use detect::detect_format;
pub use format::{can_convert, Error, Format};
