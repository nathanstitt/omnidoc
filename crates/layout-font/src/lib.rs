//! Font faces for reflow text (HTML, DOCX). A family name becomes a face
//! from, in order: an `@font-face` rule, a font provider (a directory or
//! the system fonts), and the bundled substitutes. Port of Go
//! `pkg/internal/layout/font`.

mod cache;
mod scan;
mod system;

pub use cache::FaceCache;
pub use system::{ChainFontProvider, DiskFontProvider, OsFontProvider, SystemFontProvider};

/// A debug logger.
pub type Logf = Box<dyn Fn(&str) + Send + Sync>;
