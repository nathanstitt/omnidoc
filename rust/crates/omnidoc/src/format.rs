//! Document formats. Port of Go `format.go`.

use omnidoc_gostd::{quote, to_lower};

/// A document format. Go `Format` is a string type; `Unknown` is the
/// empty string.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Format {
    Unknown,
    Pdf,
    Docx,
    Html,
    Markdown,
    Text,
    Csv,
    Tsv,
    Xlsx,
    Xls,
    Rtf,
    Pptx,
    Epub,
    Png,
    Jpeg,
    Heic,
    WebP,
    Svg,
}

/// The sentinel errors of Go `format.go`, with the Go text of the wrapping
/// error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// `ErrUnknownFormat`.
    UnknownFormat(String),
    /// `ErrUnsupportedFormat`.
    UnsupportedFormat(String),
    /// `ErrSameFormat`.
    SameFormat(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::UnknownFormat(m) | Error::UnsupportedFormat(m) | Error::SameFormat(m) => {
                f.write_str(m)
            }
        }
    }
}

impl std::error::Error for Error {}

const ALL: [Format; 17] = [
    Format::Pdf,
    Format::Docx,
    Format::Html,
    Format::Markdown,
    Format::Text,
    Format::Csv,
    Format::Tsv,
    Format::Xlsx,
    Format::Xls,
    Format::Rtf,
    Format::Pptx,
    Format::Epub,
    Format::Png,
    Format::Jpeg,
    Format::Heic,
    Format::WebP,
    Format::Svg,
];

impl Format {
    /// Each known format (not `Unknown`).
    pub fn all() -> &'static [Format] {
        &ALL
    }

    /// The Go string value.
    pub fn as_str(self) -> &'static str {
        match self {
            Format::Unknown => "",
            Format::Pdf => "pdf",
            Format::Docx => "docx",
            Format::Html => "html",
            Format::Markdown => "markdown",
            Format::Text => "text",
            Format::Csv => "csv",
            Format::Tsv => "tsv",
            Format::Xlsx => "xlsx",
            Format::Xls => "xls",
            Format::Rtf => "rtf",
            Format::Pptx => "pptx",
            Format::Epub => "epub",
            Format::Png => "png",
            Format::Jpeg => "jpeg",
            Format::Heic => "heic",
            Format::WebP => "webp",
            Format::Svg => "svg",
        }
    }

    /// The input and output capabilities (Go `formatCaps`).
    fn caps(self) -> Option<(bool, bool)> {
        match self {
            Format::Unknown => None,
            Format::Xls | Format::Heic => Some((true, false)),
            _ => Some((true, true)),
        }
    }

    /// Whether omnidoc can read this format.
    pub fn valid_input(self) -> bool {
        self.caps().is_some_and(|c| c.0)
    }

    /// Whether omnidoc can write this format.
    pub fn valid_output(self) -> bool {
        self.caps().is_some_and(|c| c.1)
    }

    /// Go `ParseFormat`: a format name or a file extension, case and a
    /// leading dot ignored.
    pub fn parse(s: &str) -> Result<Format, Error> {
        let word = to_lower(s.trim_matches(is_go_space));
        let word = word.strip_prefix('.').unwrap_or(&word);
        Ok(match word {
            "pdf" => Format::Pdf,
            "docx" => Format::Docx,
            "html" | "htm" | "xhtml" => Format::Html,
            "markdown" | "md" => Format::Markdown,
            "text" | "txt" | "plain" => Format::Text,
            "csv" => Format::Csv,
            "tsv" | "tab" => Format::Tsv,
            "xlsx" | "xlsm" => Format::Xlsx,
            "xls" => Format::Xls,
            "rtf" => Format::Rtf,
            "pptx" | "pptm" => Format::Pptx,
            "epub" => Format::Epub,
            "png" => Format::Png,
            "jpeg" | "jpg" => Format::Jpeg,
            "heic" | "heif" => Format::Heic,
            "webp" => Format::WebP,
            "svg" | "svgz" => Format::Svg,
            _ => {
                return Err(Error::UnknownFormat(format!(
                    "omnidoc: format {}: unknown document format",
                    quote(s)
                )))
            }
        })
    }

    /// Go `FormatFromMIME`. Parameters are ignored; an unknown `text/*`
    /// type is plain text.
    pub fn from_mime(mime_type: &str) -> Format {
        let base = mime_type.split(';').next().unwrap_or("");
        let mt = to_lower(base).trim_matches(is_go_space).to_string();
        match mt.as_str() {
            "application/pdf" | "application/x-pdf" => Format::Pdf,
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document" => {
                Format::Docx
            }
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet" => Format::Xlsx,
            "text/html" | "application/xhtml+xml" => Format::Html,
            "text/markdown" | "text/x-markdown" => Format::Markdown,
            "text/plain" => Format::Text,
            "text/csv" | "application/csv" => Format::Csv,
            "text/tab-separated-values" => Format::Tsv,
            "application/rtf" | "text/rtf" => Format::Rtf,
            "application/vnd.openxmlformats-officedocument.presentationml.presentation" => {
                Format::Pptx
            }
            "application/epub+zip" => Format::Epub,
            "image/png" => Format::Png,
            "image/jpeg" | "image/jpg" => Format::Jpeg,
            "image/heic" | "image/heif" => Format::Heic,
            "image/webp" => Format::WebP,
            "image/svg+xml" => Format::Svg,
            "application/vnd.ms-excel" => Format::Xls,
            // Known types that omnidoc does not read.
            "application/msword"
            | "application/vnd.ms-word"
            | "application/vnd.ms-powerpoint"
            | "image/heic-sequence"
            | "image/heif-sequence"
            | "application/zip"
            | "application/octet-stream" => Format::Unknown,
            t if t.starts_with("text/") => Format::Text,
            _ => Format::Unknown,
        }
    }

    /// Go `Format.MIME`: the canonical MIME type, or "" for `Unknown`.
    pub fn mime(self) -> &'static str {
        match self {
            Format::Unknown => "",
            Format::Pdf => "application/pdf",
            Format::Docx => {
                "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
            }
            Format::Html => "text/html",
            Format::Markdown => "text/markdown",
            Format::Text => "text/plain",
            Format::Csv => "text/csv",
            Format::Tsv => "text/tab-separated-values",
            Format::Xlsx => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
            Format::Xls => "application/vnd.ms-excel",
            Format::Rtf => "application/rtf",
            Format::Pptx => {
                "application/vnd.openxmlformats-officedocument.presentationml.presentation"
            }
            Format::Epub => "application/epub+zip",
            Format::Png => "image/png",
            Format::Jpeg => "image/jpeg",
            Format::Heic => "image/heic",
            Format::WebP => "image/webp",
            Format::Svg => "image/svg+xml",
        }
    }

    /// Go `FormatFromPath`: the format of a file extension.
    pub fn from_path(path: &str) -> Format {
        match to_lower(go_ext(path)).as_str() {
            ".pdf" => Format::Pdf,
            ".docx" => Format::Docx,
            ".html" | ".htm" | ".xhtml" => Format::Html,
            ".md" | ".markdown" => Format::Markdown,
            ".txt" | ".text" => Format::Text,
            ".csv" => Format::Csv,
            ".tsv" | ".tab" => Format::Tsv,
            ".xlsx" | ".xlsm" => Format::Xlsx,
            ".xls" => Format::Xls,
            ".rtf" => Format::Rtf,
            ".pptx" | ".pptm" => Format::Pptx,
            ".epub" => Format::Epub,
            ".png" => Format::Png,
            ".jpg" | ".jpeg" => Format::Jpeg,
            ".heic" | ".heif" => Format::Heic,
            ".webp" => Format::WebP,
            ".svg" | ".svgz" => Format::Svg,
            _ => Format::Unknown,
        }
    }
}

impl std::fmt::Display for Format {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Go `filepath.Ext` (Unix): the suffix from the last dot of the last
/// element.
fn go_ext(path: &str) -> &str {
    for (i, c) in path.char_indices().rev() {
        match c {
            '/' => return "",
            '.' => return &path[i..],
            _ => {}
        }
    }
    ""
}

/// Go `unicode.IsSpace` (the White_Space property), which
/// `strings.TrimSpace` uses.
fn is_go_space(c: char) -> bool {
    c.is_whitespace()
}

/// Go `CanConvert`: whether `from` can be converted to `to`.
pub fn can_convert(from: Format, to: Format) -> Result<(), Error> {
    if from == Format::Unknown {
        return Err(Error::UnknownFormat(format!(
            "omnidoc: input format {}: unknown document format",
            quote(from.as_str())
        )));
    }
    if to == Format::Unknown {
        return Err(Error::UnknownFormat(format!(
            "omnidoc: output format {}: unknown document format",
            quote(to.as_str())
        )));
    }
    if !from.valid_input() {
        return Err(Error::UnsupportedFormat(format!(
            "omnidoc: {from} is not a supported input format: unsupported format"
        )));
    }
    if !to.valid_output() {
        return Err(Error::UnsupportedFormat(format!(
            "omnidoc: {to} is not a supported output format: unsupported format"
        )));
    }
    if from == to {
        return Err(Error::SameFormat(format!(
            "omnidoc: cannot convert {from} to {to}: source and target are the same format"
        )));
    }
    Ok(())
}
