//! WordprocessingML (.docx) documents: the model and the reader. Port of
//! Go `pkg/docx` (the reader half; the writer is a later part of the port).
//!
//! [`Document::open_bytes`] reads a package into the model. Unknown
//! elements are dropped; a part that is not well-formed XML is an error.

mod model;
mod package;
mod parse;

pub use model::*;

/// Why a package could not be read (Go `ErrNotDocx`, `ErrMissingPart`,
/// `ErrMalformedXML`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorKind {
    /// Not a ZIP, or no `[Content_Types].xml`.
    NotDocx,
    /// No main document part.
    MissingPart,
    /// A part that must be XML is not well-formed.
    MalformedXml,
    /// Tables, content controls and revisions nest deeper than
    /// [`MAX_NESTING`].
    TooDeeplyNested,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    pub kind: ErrorKind,
    message: String,
}

impl Error {
    pub(crate) fn new(kind: ErrorKind, detail: impl std::fmt::Display) -> Error {
        let head = match kind {
            ErrorKind::NotDocx => "docx: not an OOXML package",
            ErrorKind::MissingPart => "docx: required part missing",
            ErrorKind::MalformedXml => "docx: malformed XML",
            ErrorKind::TooDeeplyNested => "docx: too deeply nested",
        };
        Error {
            kind,
            message: format!("{head}: {detail}"),
        }
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Error {}

/// The deepest nesting of tables, content controls and revisions that the
/// reader accepts. (Go has no limit; the recursion of the reader, the
/// lowering and the layout needs one.)
pub const MAX_NESTING: usize = 64;

impl Document {
    /// Reads a .docx package (Go `OpenBytes`).
    pub fn open_bytes(data: &[u8]) -> Result<Document, Error> {
        let pkg = package::Package::open(data)?;
        parse::parse_package(&pkg)
    }

    /// Reads a .docx file (Go `Open`).
    pub fn open(path: impl AsRef<std::path::Path>) -> Result<Document, std::io::Error> {
        let path = path.as_ref();
        let data = std::fs::read(path)?;
        Document::open_bytes(&data).map_err(std::io::Error::other)
    }
}
