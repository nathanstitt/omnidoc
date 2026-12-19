//! Font faces for reflow text (HTML, DOCX). A family name becomes a face
//! from, in order: an `@font-face` rule, a font provider (a directory or
//! the system fonts), and the bundled substitutes.

mod cache;
mod scan;
mod system;

pub use cache::{FaceCache, DEFAULT_PROVIDER_BUDGET};
pub use system::{
    ChainFontProvider, DiskFontProvider, FontId, Located, OsFontProvider, SystemFontProvider,
};
