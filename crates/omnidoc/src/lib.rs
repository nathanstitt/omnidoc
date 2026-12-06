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
