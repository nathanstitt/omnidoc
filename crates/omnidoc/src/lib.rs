//! The public API of omnidoc: open, render and convert documents. Port of
//! Go `pkg/omnidoc`.

mod convert;
pub mod crop;
mod detect;
mod document;
mod docx;
mod epub;
mod error;
mod extract;
mod format;
mod frontends;
mod gzip;
mod image_config;
mod image_out;
mod markdown;
mod pptx;
mod rtf;
mod write;
mod xlsx;

pub use convert::{convert, convert_file, ConvertOptions};
pub use detect::detect_format;
pub use document::{
    Document, Logf, OpenOptions, PageResult, PdfOptions, RasterOptions, SvgOptions,
    LETTER_HEIGHT_PT, LETTER_WIDTH_PT,
};
pub use error::{Error, ErrorKind};
pub use format::{can_convert, Format};
pub use image_out::{encode_image, encode_image_rect, ImageOptions};
pub use omnidoc_render::{AlphaKind, Pixmap, Rgba8};
pub use write::{
    CsvOptions, DocxOptions, EpubOptions, HtmlWriteOptions, MarkdownOptions, PptxOptions,
    RtfOptions, XlsxOptions,
};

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

    /// The structure of a PDF (Go `extract.Lower`); the text of a parse
    /// error.
    /// `go_lines` groups the glyphs into lines as Go does.
    pub fn extract(
        data: Vec<u8>,
        logf: Option<crate::Logf>,
        go_lines: bool,
    ) -> Result<omnidoc_layout_css::BoxNode, String> {
        let doc = omnidoc_pdf::Document::parse(data).map_err(|e| e.to_string())?;
        let grouping = if go_lines {
            crate::extract::Grouping::Go
        } else {
            crate::extract::Grouping::Baseline
        };
        Ok(crate::extract::lower(
            &std::sync::Arc::new(doc),
            &logf,
            grouping,
        ))
    }

    /// `Document::write_pdf` where a band of a cut page is not clipped and
    /// paints each item of the page, as Go does.
    pub fn write_pdf_all_items(
        doc: &crate::Document,
        out: &mut dyn std::io::Write,
        opts: &crate::PdfOptions,
    ) -> Result<(), crate::Error> {
        doc.write_pdf_with(out, opts, true)
    }

    /// The DOCX lowering: the box tree of the body, the running header and
    /// footer, and the `@page` rules; the text of a reader error.
    #[allow(clippy::type_complexity)]
    pub fn docx_boxes(
        data: &[u8],
    ) -> Result<
        (
            omnidoc_layout_css::BoxNode,
            std::collections::BTreeMap<String, omnidoc_layout_css::BoxNode>,
            omnidoc_css::Stylesheet,
        ),
        String,
    > {
        let doc = omnidoc_docx::Document::open_bytes(data).map_err(|e| e.to_string())?;
        let r = crate::docx::Resolver::new(&doc);
        let root = crate::docx::lower(&doc, &r);
        let running = crate::docx::lower_running(&doc, &r);
        let sheet = crate::docx::page_sheet(
            &doc,
            running.contains_key(crate::docx::RUNNING_HEADER),
            running.contains_key(crate::docx::RUNNING_FOOTER),
        );
        Ok((root, running, sheet))
    }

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
