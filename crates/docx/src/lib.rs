//! WordprocessingML (.docx) documents: the model, the reader and the
//! writer.
//!
//! [`Document::open_bytes`] reads a package into the model. Unknown
//! elements are dropped; a part that is not well-formed XML is an error.
//! [`Document::open_bytes_with`] with [`ReadOptions::keep_unknown`] keeps
//! them as [`RawXml`] nodes instead. [`Document::to_bytes`] writes a model,
//! read or made with [`default_styles`] and [`Document::add_image`], as a
//! package. [`Editor`] opens a package for changes and saves it with each
//! part that did not change as it was stored.

mod editor;
mod keep;
mod model;
mod package;
mod parse;
#[cfg(feature = "serde")]
mod serde_bytes_b64;
mod write;

pub use editor::Editor;
pub use model::*;
pub use write::default_styles;

/// How [`Document::open_bytes_with`] reads a package.
#[derive(Clone, Copy, Debug, Default)]
pub struct ReadOptions {
    /// Keep each element that the model does not read, at body, paragraph
    /// and run level, as a [`RawXml`] node ([`Block::Unknown`],
    /// [`ParaChild::Unknown`], [`RunContent::Unknown`]), so that a write
    /// gives it back at its place. Keep also, in the [`Kept`] of each
    /// element, the attributes and property children that the model does
    /// not read, the content controls around it and the frame of an image;
    /// and the root of each part that the model reads. Off: they are
    /// dropped, as [`Document::open_bytes`] does.
    pub keep_unknown: bool,
}

/// Why a package could not be read or written.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// The data is not a ZIP archive.
    #[error("not an OOXML package")]
    NotZip(#[source] omnidoc_zip::Error),
    /// The archive has no `[Content_Types].xml`.
    #[error("not an OOXML package: no [Content_Types].xml")]
    NoContentTypes,
    /// A part that the package must have is not there.
    #[error("required part {0:?} missing")]
    MissingPart(String),
    /// A part that must be XML is not well-formed. `context` is the element
    /// that the reader was in.
    #[error("malformed XML in {context}")]
    MalformedXml {
        context: String,
        #[source]
        source: omnidoc_xml::dom::XmlError,
    },
    /// Tables, content controls and revisions nest deeper than
    /// [`MAX_NESTING`].
    #[error(
        "tables, content controls and revisions nest deeper than {} levels",
        MAX_NESTING
    )]
    TooDeeplyNested,
    /// A hyperlink names a relationship that the document does not have.
    #[error("hyperlink names unknown relationship {0:?}")]
    HyperlinkRelationship(String),
    /// A drawing has no relationship id.
    #[error("drawing has no relationship id")]
    DrawingNoRelationship,
    /// A drawing names a relationship that the document does not have.
    #[error("drawing names unknown relationship {0:?}")]
    DrawingRelationship(String),
    /// The relationship of a drawing targets a media part that the
    /// document does not have.
    #[error("drawing relationship {rel_id:?} targets missing media part {target:?}")]
    DrawingMedia { rel_id: String, target: String },
    /// The package is larger than a ZIP archive without ZIP64 can hold.
    #[error("package too large")]
    TooLarge(#[source] omnidoc_zip::Error),
    /// A file could not be read or written.
    #[error("{}", path.display())]
    Io {
        path: std::path::PathBuf,
        #[source]
        source: std::io::Error,
    },
}

/// The deepest nesting of tables, content controls and revisions that the
/// reader accepts. The recursion of the reader, the lowering and the layout
/// needs a limit.
pub const MAX_NESTING: usize = 64;

impl Document {
    /// Reads a .docx package.
    pub fn open_bytes(data: &[u8]) -> Result<Document, Error> {
        Document::open_bytes_with(data, ReadOptions::default())
    }

    /// Reads a .docx package with the given options.
    pub fn open_bytes_with(data: &[u8], options: ReadOptions) -> Result<Document, Error> {
        let pkg = package::Package::open(data)?;
        parse::parse_package(&pkg, options)
    }

    /// Writes the document as a .docx package. The inverse of
    /// [`Document::open_bytes`] for the model: a read of the result gives
    /// the document again, with new ids for the relationships of hyperlinks
    /// that have only a target. Two writes of one document give the same
    /// bytes.
    pub fn to_bytes(&self) -> Result<Vec<u8>, Error> {
        write::package(self)
    }

    /// Writes the document to a .docx file.
    pub fn save(&self, path: impl AsRef<std::path::Path>) -> Result<(), Error> {
        let path = path.as_ref();
        let data = self.to_bytes()?;
        std::fs::write(path, data).map_err(|source| Error::Io {
            path: path.to_path_buf(),
            source,
        })
    }

    /// Reads a .docx file.
    pub fn open(path: impl AsRef<std::path::Path>) -> Result<Document, Error> {
        let path = path.as_ref();
        let data = std::fs::read(path).map_err(|source| Error::Io {
            path: path.to_path_buf(),
            source,
        })?;
        Document::open_bytes(&data)
    }

    /// The `w:footnotePr` and the `w:endnotePr` of the settings part (the
    /// defaults of the document, which a section can override): `None`
    /// for each that the settings do not have, or with no settings part.
    pub fn note_settings(&self) -> (Option<NoteProps>, Option<NoteProps>) {
        let Some(part) = self
            .layout_parts
            .values()
            .find(|p| p.content_type.ends_with(".settings+xml"))
        else {
            return (None, None);
        };
        parse::parse_note_settings(&part.data).unwrap_or_else(|e| {
            tracing::warn!("docx: the note settings are not read: {e}");
            (None, None)
        })
    }
}
