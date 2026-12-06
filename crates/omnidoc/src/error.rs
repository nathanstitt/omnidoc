//! The errors of the public API. Go wraps its sentinel errors with
//! context; the Rust error has the kind of the sentinel (for Go
//! `errors.Is`) and the Go text.

/// The Go sentinel that an error wraps, if any.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorKind {
    /// `ErrUnknownFormat`.
    UnknownFormat,
    /// `ErrUnsupportedFormat`.
    UnsupportedFormat,
    /// `ErrSameFormat`.
    SameFormat,
    /// `ErrNoStructure`.
    NoStructure,
    /// `ErrPageOutOfRange`.
    PageOutOfRange,
    /// `ErrTooDeeplyNested`.
    TooDeeplyNested,
    /// `ErrRegionUnsupported`.
    RegionUnsupported,
    /// `ErrSheetNotFound` (the same value as `xlsx.ErrSheetNotFound`).
    SheetNotFound,
    /// Go `crop.ErrInvalidSize`: a crop size or rectangle that is not
    /// valid, or (not in Go) a crop over a size limit.
    InvalidSize,
    /// `ErrUnsupportedScheme`: a URL that is not http(s).
    UnsupportedScheme,
    /// `resource.ErrNotFound`: a resource that is not there (a URL whose
    /// fetch gives a status that is not 2xx).
    NotFound,
    /// Any other error (a parse error, a read error).
    Other,
}

/// An error with the Go text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    kind: ErrorKind,
    message: String,
}

impl Error {
    pub(crate) fn new(kind: ErrorKind, message: impl Into<String>) -> Error {
        Error {
            kind,
            message: message.into(),
        }
    }

    pub(crate) fn other(message: impl Into<String>) -> Error {
        Error::new(ErrorKind::Other, message)
    }

    /// Go `fmt.Errorf("<context>: %w", err)`.
    pub(crate) fn context(self, context: impl std::fmt::Display) -> Error {
        Error {
            kind: self.kind,
            message: format!("{context}: {}", self.message),
        }
    }

    pub fn kind(&self) -> ErrorKind {
        self.kind
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Error {}
