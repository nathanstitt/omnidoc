//! PDF parser: object syntax, cross-reference tables and streams, object
//! streams, repair of a broken cross-reference, the Standard security
//! handler, and the page tree.
//!
//! Port of Go `pkg/pdf`.
//!
//! A [`Document`] is read-only after [`Document::parse`] and is safe to share
//! between threads.

mod content_scan;
mod crypt;
mod document;
mod error;
mod lexer;
mod object;
mod objstream;
mod page;
mod parser;
mod rebuild;
mod resolve;
mod xref;

pub use content_scan::{ContentItem, ContentScanner};
pub use document::Document;
pub use error::{Encryption, Error, FilterSite, Malformed};
pub use object::{debug, int_value, number, Dict, Name, Object, Reference, Stream};
pub use page::{Page, Rectangle};
