//! The public API of omnidoc: open, render and convert documents. Port of
//! Go `pkg/omnidoc`.

mod detect;
mod document;
mod epub;
mod error;
mod format;
mod frontends;
mod gzip;
mod image_config;
mod markdown;
mod pptx;
mod rtf;
mod xlsx;

pub use detect::detect_format;
pub use document::{Document, Logf, OpenOptions, PageResult, RasterOptions};
pub use error::{Error, ErrorKind};
pub use format::{can_convert, Format};
pub use omnidoc_render::{Pixmap, Rgba8};

/// The internals that the differential tests against Go compare: the HTML
/// of the text, CSV and TSV frontends, the image headers and the gzip
/// reader.
#[doc(hidden)]
pub mod differential {
    pub use crate::epub::{book_to_html, epub_html, Book};
    pub use crate::pptx::{pptx_html, Presentation};
    pub use crate::rtf::{rtf_html, to_html as rtf_to_html};
    pub mod pptx {
        pub use crate::pptx::{Align, Bullet, Paragraph};
    }
    pub use crate::frontends::{parse_separated_values, rows_to_html, text_to_html};
    pub use crate::markdown::to_html as markdown_to_html;
    pub use crate::xlsx::{workbook_html, xls_workbook_html};

    /// Go `image.DecodeConfig` as "kind WxH" or "error: text".
    pub fn image_config(data: &[u8]) -> String {
        match crate::image_config::decode_config(data) {
            Ok(c) => format!("{} {}x{}", c.kind, c.width, c.height),
            Err(e) => format!("error: {e}"),
        }
    }

    /// Go `gzip.NewReader` and `io.ReadAll`: "header: text", "read: text",
    /// or the data.
    pub fn gzip_read_all(data: &[u8], limit: usize) -> Result<Vec<u8>, String> {
        crate::gzip::read_all(data, limit).map_err(|e| {
            let what = if e.header { "header" } else { "read" };
            format!("{what}: {}", e.text)
        })
    }
}
