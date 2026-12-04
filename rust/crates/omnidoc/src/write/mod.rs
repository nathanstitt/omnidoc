//! The structure writers: a document's box tree to another format. Port of
//! the `Write*` methods of Go `pkg/omnidoc` and of `pkg/internal/*write`.

pub(crate) mod boxwalk;
mod csv;
mod docx;
mod html;
mod imageconv;
mod images;
mod markdown;
mod rtf;
mod xlsx;

pub use csv::CsvOptions;
pub use docx::DocxOptions;
pub use html::HtmlWriteOptions;
pub use markdown::MarkdownOptions;
pub use rtf::RtfOptions;
pub use xlsx::XlsxOptions;
