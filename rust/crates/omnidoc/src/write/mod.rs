//! The structure writers: a document's box tree to another format. Port of
//! the `Write*` methods of Go `pkg/omnidoc` and of `pkg/internal/*write`.

pub(crate) mod boxwalk;
mod csv;
mod html;
mod images;
mod markdown;

pub use csv::CsvOptions;
pub use html::HtmlWriteOptions;
pub use markdown::MarkdownOptions;
