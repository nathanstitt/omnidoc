use std::fmt;

/// A PDF error. Callers branch on the variant (Go: `errors.Is` with
/// `ErrEncrypted`, `ErrEncryptedNeedsPassword` and the filter sentinels).
#[derive(Debug)]
#[non_exhaustive]
pub enum Error {
    /// The file could not be read.
    Io(std::io::Error),
    /// The document uses an encryption scheme that is not supported: a
    /// security handler that is not Standard, or an unsupported `/V` or `/R`.
    Encrypted(String),
    /// The document is encrypted and the empty user password does not open
    /// it.
    NeedsPassword,
    /// A stream filter failed.
    Filter {
        context: String,
        source: omnidoc_filter::Error,
    },
    /// The document, or a part of it, is malformed.
    Malformed(String),
    /// Another error with context (Go `fmt.Errorf("...%w...", err)`). The
    /// text is the full Go text; the variant of `source` is the kind.
    Context { message: String, source: Box<Error> },
}

impl Error {
    /// The error without its context: the variant a caller branches on.
    pub fn root(&self) -> &Error {
        match self {
            Error::Context { source, .. } => source.root(),
            e => e,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io(e) => write!(f, "pdf: {e}"),
            Error::Encrypted(m) => write!(f, "pdf: {m}: unsupported encryption"),
            Error::NeedsPassword => f.write_str("pdf: document requires a password"),
            Error::Filter { context, source } => write!(f, "pdf: {context}: {source}"),
            Error::Malformed(m) => write!(f, "pdf: {m}"),
            Error::Context { message, .. } => f.write_str(message),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Io(e) => Some(e),
            Error::Filter { source, .. } => Some(source),
            Error::Context { source, .. } => Some(source.as_ref()),
            _ => None,
        }
    }
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e)
    }
}

pub(crate) fn malformed<T>(message: impl Into<String>) -> Result<T, Error> {
    Err(Error::Malformed(message.into()))
}
