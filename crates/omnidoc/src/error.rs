//! The errors of the public API: a stable [`ErrorKind`] to match on, the
//! text of the failure, and the cause through [`std::error::Error::source`].

use crate::crop::Rect;
use crate::Format;

/// The class of an error, for a caller that matches on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ErrorKind {
    /// The format of the input or the output is not known.
    UnknownFormat,
    /// The format is known, but not supported for this use.
    UnsupportedFormat,
    /// The input and the output have the same format.
    SameFormat,
    /// The document has no structure that the writer can use.
    NoStructure,
    /// A page index past the last page.
    PageOutOfRange,
    /// The document nests deeper than the reader accepts.
    TooDeeplyNested,
    /// A region of the page cannot be written.
    RegionUnsupported,
    /// A sheet that the options name is not in the workbook.
    SheetNotFound,
    /// A crop size or rectangle that is not valid, or a crop over a size
    /// limit.
    InvalidSize,
    /// A URL that is not http(s).
    UnsupportedScheme,
    /// A resource that is not there (a URL whose fetch gives a status that
    /// is not 2xx).
    NotFound,
    /// Any other error (a parse error, a read error).
    Other,
}

/// An error of the public API. [`Error::kind`] gives its class; the
/// `Display` text tells what failed, and [`std::error::Error::source`]
/// gives the cause.
pub struct Error {
    kind: ErrorKind,
    repr: Box<Repr>,
}

/// The operation that an [`Error`] wraps with [`Repr::Context`].
#[derive(Debug)]
pub(crate) enum Op {
    PageSize(usize),
    Rasterize(usize),
    WriteSvg,
    WriteSvgPage(usize),
    CropImage,
}

impl std::fmt::Display for Op {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Op::PageSize(i) => write!(f, "size of page {i}"),
            Op::Rasterize(i) => write!(f, "rasterize page {i}"),
            Op::WriteSvg => f.write_str("write SVG"),
            Op::WriteSvgPage(i) => write!(f, "write SVG page {i}"),
            Op::CropImage => f.write_str("crop image"),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum Repr {
    #[error("read input")]
    ReadInput(#[source] std::io::Error),
    #[error("open {path:?}")]
    Open {
        path: String,
        #[source]
        source: std::io::Error,
    },
    #[error("create {path:?}")]
    Create {
        path: String,
        #[source]
        source: std::io::Error,
    },
    #[error("write {path:?}")]
    WriteFile {
        path: String,
        #[source]
        source: std::io::Error,
    },
    #[error("cannot detect the input format; give the format")]
    Undetected,
    #[error("cannot detect the format of {0:?}; give the format")]
    UndetectedPath(String),
    #[error("cannot infer the output format from the extension of {0:?}; give the format")]
    NoOutputFormat(String),
    #[error("unknown document format {0:?}")]
    FormatName(String),
    #[error("input format is unknown")]
    UnknownInput,
    #[error("output format is unknown")]
    UnknownOutput,
    #[error("{0} is not a supported input format")]
    UnsupportedInput(Format),
    #[error("{0} is not a supported output format")]
    UnsupportedOutput(Format),
    #[error("cannot convert {0} to {0}: source and target are the same format")]
    SameFormat(Format),
    #[error("no writer for {0} output")]
    NoWriter(Format),
    #[error("{url:?} is read as an HTML web page, not as {format}")]
    UrlNotHtml { url: String, format: Format },
    #[error("empty URL")]
    EmptyUrl,
    #[error(transparent)]
    Url(omnidoc_resource::url::ParseError),
    #[error("unsupported URL scheme {scheme:?} in {url:?}")]
    Scheme { url: String, scheme: String },
    #[error(transparent)]
    Fetch(omnidoc_resource::LoadError),
    #[error("document has no structure to write as {0}")]
    NoStructure(Format),
    #[error("page {index} out of range; the document has {count} pages")]
    PageOutOfRange { index: usize, count: usize },
    #[error("page {index} has an invalid MediaBox {width}x{height}")]
    MediaBox {
        index: usize,
        width: f64,
        height: f64,
    },
    #[error("{op}")]
    Context {
        op: Op,
        #[source]
        source: Error,
    },
    #[error("page {0} was not rasterized")]
    NotRun(usize),
    #[error(transparent)]
    Raster(omnidoc_raster::RasterError),
    #[error("page size {width}x{height} at the resolution is not finite")]
    ScaledSize { width: f64, height: f64 },
    #[error("page of {width}x{height} pixels is larger than the limit of {limit} pixels; use a lower resolution")]
    PageTooLarge { width: f64, height: f64, limit: u64 },
    #[error("no device for a page of {width}x{height} pixels")]
    Device { width: u32, height: u32 },
    #[error("SVG page size {width}x{height} is not valid")]
    SvgPageSize { width: f64, height: f64 },
    #[error("panic while painting page {index}: {message}")]
    Panic { index: usize, message: String },
    #[error("read PDF")]
    Pdf(#[source] omnidoc_pdf::Error),
    #[error("read Markdown")]
    Markdown(#[source] crate::markdown::TooDeep),
    #[error("read HTML")]
    Html(#[source] omnidoc_html::ParseError),
    #[error("read XLSX")]
    Xlsx(#[source] omnidoc_xlsx::Error),
    #[error("read XLS")]
    Xls(#[source] omnidoc_xls::Error),
    /// A CSV or TSV input past the sheet cell budget: the source is the
    /// `GridTooLarge` error of the sheet budget.
    #[error("read {}", .format.as_str().to_ascii_uppercase())]
    Separated {
        format: Format,
        #[source]
        source: omnidoc_xlsx::Error,
    },
    #[error("read RTF")]
    Rtf(#[source] crate::rtf::NotRtf),
    #[error("read DOCX")]
    Docx(#[source] omnidoc_docx::Error),
    #[error("read PPTX")]
    Pptx(#[source] crate::pptx::PptxError),
    #[error("read EPUB")]
    Epub(#[source] crate::epub::EpubError),
    #[error("read ODF")]
    Odf(#[source] crate::odf::OdfError),
    #[error("read image")]
    ImageConfig(#[source] crate::image_config::ConfigError),
    #[error("animated WebP images are not supported")]
    AnimatedWebp,
    #[error("image format {0:?} is not supported")]
    ImageFormat(&'static str),
    #[error("image size {width}x{height} is not positive")]
    ImageSize { width: i64, height: i64 },
    #[error("decompress SVGZ")]
    Svgz(#[source] crate::gzip::GzipError),
    #[error("SVGZ data decompresses to more than {0} bytes")]
    SvgzTooLarge(usize),
    #[error("read SVG")]
    Svg(#[source] omnidoc_svg::doc::Error),
    #[error("no sheet named {0:?}")]
    SheetNotFound(String),
    #[error("crop size {width}x{height} is not positive")]
    CropSize { width: u32, height: u32 },
    #[error("cannot crop an empty image")]
    CropEmpty,
    #[error("crop rectangle {rect} is outside the image {bounds}")]
    CropRect { rect: Rect, bounds: Rect },
    #[error("{width}x{height} image is larger than the saliency limit of {limit} pixels")]
    CropSaliency { width: u32, height: u32, limit: u64 },
    #[error("crop output {width}x{height} is larger than the limit of {limit} pixels")]
    CropTooLarge { width: u32, height: u32, limit: u64 },
    #[error("write {format}")]
    Output {
        format: Format,
        #[source]
        source: std::io::Error,
    },
    #[error("write PDF")]
    PdfWrite(#[source] omnidoc_pdfwrite::Error),
    #[error("write DOCX")]
    DocxWrite(#[source] omnidoc_docx::Error),
    #[error("{0} package too large")]
    Package(Format, #[source] omnidoc_zip::Error),
    #[error("encode {format}")]
    Encode {
        format: Format,
        #[source]
        source: crate::image_out::EncodeError,
    },
    #[error("{0} is not an image format")]
    NotImageFormat(Format),
}

impl Repr {
    fn kind(&self) -> ErrorKind {
        match self {
            Repr::Undetected
            | Repr::UndetectedPath(_)
            | Repr::NoOutputFormat(_)
            | Repr::FormatName(_)
            | Repr::UnknownInput
            | Repr::UnknownOutput => ErrorKind::UnknownFormat,
            Repr::UnsupportedInput(_)
            | Repr::UnsupportedOutput(_)
            | Repr::NoWriter(_)
            | Repr::UrlNotHtml { .. }
            | Repr::ImageFormat(_)
            | Repr::NotImageFormat(_) => ErrorKind::UnsupportedFormat,
            Repr::SameFormat(_) => ErrorKind::SameFormat,
            Repr::NoStructure(_) => ErrorKind::NoStructure,
            Repr::PageOutOfRange { .. } => ErrorKind::PageOutOfRange,
            Repr::Markdown(_)
            | Repr::Html(omnidoc_html::ParseError::TooDeeplyNested { .. })
            | Repr::Docx(omnidoc_docx::Error::TooDeeplyNested) => ErrorKind::TooDeeplyNested,
            Repr::SheetNotFound(_) => ErrorKind::SheetNotFound,
            Repr::CropSize { .. }
            | Repr::CropEmpty
            | Repr::CropRect { .. }
            | Repr::CropSaliency { .. }
            | Repr::CropTooLarge { .. } => ErrorKind::InvalidSize,
            Repr::Scheme { .. } => ErrorKind::UnsupportedScheme,
            Repr::Fetch(e) if e.is_not_found() => ErrorKind::NotFound,
            Repr::Context { source, .. } => source.kind,
            _ => ErrorKind::Other,
        }
    }
}

impl From<Repr> for Error {
    fn from(repr: Repr) -> Error {
        Error {
            kind: repr.kind(),
            repr: Box::new(repr),
        }
    }
}

impl Error {
    /// The error with a kind that is not the kind of its condition.
    pub(crate) fn with_kind(mut self, kind: ErrorKind) -> Error {
        self.kind = kind;
        self
    }

    /// The error as the cause of a failed operation.
    pub(crate) fn context(self, op: Op) -> Error {
        Repr::Context { op, source: self }.into()
    }

    pub fn kind(&self) -> ErrorKind {
        self.kind
    }
}

// Manual impls: the text and the cause are those of the private `Repr`, so
// that the chain has no extra link for the wrapper.
impl std::fmt::Debug for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Error")
            .field("kind", &self.kind)
            .field("repr", &self.repr)
            .finish()
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.repr.fmt(f)
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        self.repr.source()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_is_send_and_sync() {
        fn check<T: Send + Sync + 'static>() {}
        check::<Error>();
    }

    #[test]
    fn context_keeps_the_kind_and_the_cause() {
        let e: Error = Repr::PageOutOfRange { index: 3, count: 2 }.into();
        let e = e.context(Op::Rasterize(3));
        assert_eq!(e.kind(), ErrorKind::PageOutOfRange);
        assert_eq!(e.to_string(), "rasterize page 3");
        let cause = std::error::Error::source(&e).map(|c| c.to_string());
        assert_eq!(
            cause.as_deref(),
            Some("page 3 out of range; the document has 2 pages")
        );
    }
}
