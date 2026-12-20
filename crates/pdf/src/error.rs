/// A PDF error. Callers branch on the variant; [`Error::root`] gives the
/// variant under the xref-rebuild wrappers.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// The file could not be read.
    #[error("read PDF")]
    Io(#[from] std::io::Error),
    /// The document uses an encryption scheme that is not supported.
    #[error("unsupported encryption")]
    Encrypted(#[source] Encryption),
    /// The document is encrypted and the empty user password does not open
    /// it.
    #[error("document requires a password")]
    NeedsPassword,
    /// A stream filter failed.
    #[error("{site}")]
    Filter {
        site: FilterSite,
        #[source]
        source: omnidoc_filter::Error,
    },
    /// The document, or a part of it, is malformed.
    #[error("malformed PDF")]
    Malformed(#[source] Malformed),
    /// The cross-reference table did not read, and a scan of the file for
    /// objects did not find them either. The source is the table error.
    #[error("cross-reference table unreadable, and the rebuild failed ({rebuild})")]
    Rebuild {
        #[source]
        source: Box<Error>,
        rebuild: Box<Error>,
    },
    /// The file has no trailer, and a scan of the file did not find one.
    #[error("no trailer found")]
    NoTrailer(#[source] Box<Error>),
}

impl Error {
    /// The error without the rebuild wrappers: the variant a caller
    /// branches on.
    pub fn root(&self) -> &Error {
        match self {
            Error::Rebuild { source, .. } | Error::NoTrailer(source) => source.root(),
            e => e,
        }
    }

    /// An object or the page tree nests deeper than the reader accepts.
    pub fn is_too_deep(&self) -> bool {
        match self.root() {
            Error::Malformed(Malformed::Nesting { .. } | Malformed::PageTreeDepth) => true,
            Error::Malformed(Malformed::Trailer(e)) => e.is_too_deep(),
            _ => false,
        }
    }

    /// A stream decodes to more than the size limit of the filters.
    pub fn is_too_large(&self) -> bool {
        matches!(
            self.root(),
            Error::Filter { source, .. } if source.kind() == omnidoc_filter::ErrorKind::TooLarge
        )
    }
}

impl From<Malformed> for Error {
    fn from(e: Malformed) -> Self {
        Error::Malformed(e)
    }
}

impl From<Encryption> for Error {
    fn from(e: Encryption) -> Self {
        Error::Encrypted(e)
    }
}

/// The stream whose filter failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum FilterSite {
    #[error("decode stream")]
    Stream,
    #[error("decode xref stream")]
    XrefStream,
    #[error("decode object stream {0}")]
    ObjectStream(i64),
    #[error("decode page content stream {0}")]
    ContentStream(usize),
}

/// Why an encrypted document cannot be opened.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum Encryption {
    #[error("/Encrypt is not a dictionary")]
    NotDict,
    #[error("security handler /{0}")]
    Handler(String),
    #[error("/Encrypt revision R={0}")]
    Revision(i64),
    #[error("/CF missing for crypt filter {0:?}")]
    NoCryptFilters(String),
    #[error("crypt filter {0:?} not in /CF")]
    CryptFilter(String),
    #[error("crypt filter method /{0}")]
    Method(String),
    #[error("malformed AESV3 /U or /UE")]
    AesV3Keys,
    #[error("AESV3 key derivation")]
    AesV3Key,
}

/// What is malformed. Offsets are byte offsets in the file or in the
/// stream that is read.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Malformed {
    // The lexer.
    #[error("unexpected '>' at offset {0}")]
    UnexpectedGt(usize),
    #[error("bad number {text:?} at offset {offset}")]
    Number { text: String, offset: usize },
    #[error("unexpected byte {byte:?} at offset {offset}")]
    UnexpectedByte { byte: char, offset: usize },
    #[error("unterminated string escape at offset {0}")]
    StringEscape(usize),
    #[error("unterminated literal string at offset {0}")]
    UnterminatedString(usize),
    #[error("bad hex digit {digit:?} at offset {offset}")]
    HexDigit { digit: char, offset: usize },
    #[error("unterminated hex string at offset {0}")]
    UnterminatedHex(usize),

    // The object parser.
    #[error("unexpected end of data in an object")]
    UnexpectedEof,
    #[error("unexpected keyword {keyword:?} at offset {offset}")]
    UnexpectedKeyword { keyword: String, offset: usize },
    #[error("unexpected {token:?} at offset {offset}")]
    UnexpectedClose { token: &'static str, offset: usize },
    #[error("{what} nesting deeper than {limit}")]
    Nesting { what: &'static str, limit: usize },
    #[error("unterminated array")]
    UnterminatedArray,
    #[error("unterminated dictionary")]
    UnterminatedDict,
    #[error("expected a name key in a dictionary at offset {0}")]
    DictKey(usize),
    #[error("tokens buffered before a stream body")]
    BufferedTokens,
    #[error("stream at offset {0} has no endstream")]
    NoEndstream(usize),

    // Inline images of a content stream.
    #[error("inline image has no ID")]
    InlineImageNoId,
    #[error("unexpected keyword {0:?} before the ID of an inline image")]
    InlineImageKeyword(String),
    #[error("inline image has a key that is not a name at offset {0}")]
    InlineImageKey(usize),
    #[error("inline image has no EI")]
    InlineImageNoEnd,

    // The cross-reference table and the trailer.
    #[error("empty cross-reference table")]
    EmptyXref,
    #[error("startxref not found")]
    NoStartxref,
    #[error("startxref has no offset")]
    StartxrefSyntax,
    #[error("startxref offset overflows")]
    StartxrefOverflow,
    #[error("startxref offset {0} out of range")]
    StartxrefRange(i64),
    #[error("xref offset {0} out of range")]
    XrefRange(i64),
    #[error("no xref stream at offset {0}")]
    NoXrefStream(i64),
    #[error("xref stream has no /W")]
    XrefStreamNoW,
    #[error("xref stream uses image filter {0}")]
    XrefStreamImage(String),
    #[error("bad /W in xref stream")]
    XrefWidths,
    #[error("object number overflows in an xref section")]
    XrefNumberOverflow,
    #[error("xref keyword missing")]
    NoXrefKeyword,
    #[error("malformed xref subsection header")]
    XrefSubsection,
    #[error("malformed xref entry {0}")]
    XrefEntry(&'static str),
    #[error("unreadable trailer")]
    Trailer(#[source] Box<Error>),
    #[error("trailer is not a dictionary")]
    TrailerType,

    // The rebuild of the cross-reference table.
    #[error("rebuild found no objects")]
    RebuildNoObjects,
    #[error("no trailer or catalog found during rebuild")]
    RebuildNoTrailer,

    // Object streams.
    #[error("object stream index {index} out of range ({count} objects)")]
    ObjectStreamIndex { index: i64, count: usize },
    #[error("object stream {0} refers to itself")]
    ObjectStreamCycle(i64),
    #[error("object stream {0} not found")]
    ObjectStreamMissing(i64),
    #[error("object {0} is not a stream")]
    NotStream(i64),
    #[error("object stream {0} uses an image filter")]
    ObjectStreamImage(i64),
    #[error("object stream declares {count} objects, more than its {len} bytes can hold")]
    ObjectStreamCount { count: i64, len: usize },
    #[error("malformed object stream header")]
    ObjectStreamHeader,

    // The page tree and page content.
    #[error("missing document catalog (/Root)")]
    NoCatalog,
    #[error("missing page tree (/Pages)")]
    NoPageTree,
    #[error("document has no pages")]
    NoPages,
    #[error("page tree too deep (possible cycle)")]
    PageTreeDepth,
    #[error("page /Contents array holds no readable streams")]
    ContentsUnreadable,
    #[error("page /Contents is {0}, not a stream or array")]
    ContentsType(&'static str),
    #[error("page content stream {0} is image-encoded")]
    ContentImage(usize),
}

pub(crate) fn malformed<T>(e: Malformed) -> Result<T, Error> {
    Err(Error::Malformed(e))
}
