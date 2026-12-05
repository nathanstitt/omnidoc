//! WordprocessingML (.docx) documents: the model, the reader and the
//! writer. Port of Go `pkg/docx`.
//!
//! [`Document::open_bytes`] reads a package into the model. Unknown
//! elements are dropped; a part that is not well-formed XML is an error.
//! [`Document::to_bytes`] writes a model, read or made with
//! [`default_styles`] and [`Document::add_image`], as a package.

mod model;
mod package;
mod parse;
mod write;

pub use model::*;
pub use write::default_styles;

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
    /// The writer cannot write the document: a drawing or a hyperlink
    /// names a relationship or a media part that is not there (Go
    /// `ErrInvalidDocument`).
    InvalidDocument,
    /// The package is larger than a ZIP archive without ZIP64 can hold.
    TooLarge,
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
            ErrorKind::InvalidDocument => "docx: invalid document",
            ErrorKind::TooLarge => "docx: package too large",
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

    /// Writes the document as a .docx package (Go `Bytes`). The inverse of
    /// [`Document::open_bytes`] for the model: a read of the result gives
    /// the document again, with new ids for the relationships of hyperlinks
    /// that have only a target. Two writes of one document give the same
    /// bytes.
    pub fn to_bytes(&self) -> Result<Vec<u8>, Error> {
        write::package(self)
    }

    /// Writes the document to a .docx file.
    pub fn save(&self, path: impl AsRef<std::path::Path>) -> Result<(), std::io::Error> {
        let data = self.to_bytes().map_err(std::io::Error::other)?;
        std::fs::write(path, data)
    }

    /// The parts of the package, in the order of the archive. Not a public
    /// API: the differential tests compare the parts.
    #[doc(hidden)]
    pub fn package_parts(&self) -> Result<Vec<(String, Vec<u8>)>, Error> {
        write::parts(self)
    }

    /// Reads a .docx file (Go `Open`).
    pub fn open(path: impl AsRef<std::path::Path>) -> Result<Document, std::io::Error> {
        let path = path.as_ref();
        let data = std::fs::read(path)?;
        Document::open_bytes(&data).map_err(std::io::Error::other)
    }
}
