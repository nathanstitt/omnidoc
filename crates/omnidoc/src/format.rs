//! Document formats.

use omnidoc_xml::case::to_lower;
use omnidoc_zip::path::ext;

use crate::error::{Error, Repr};

/// A document format. Each format has a short name (see [`Format::as_str`]);
/// the name of `Unknown` is the empty string.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub enum Format {
    #[default]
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
    Odt,
    Ods,
    Odp,
}

const ALL: [Format; 20] = [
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
    Format::Odt,
    Format::Ods,
    Format::Odp,
];

impl Format {
    /// Each known format (not `Unknown`).
    pub fn all() -> &'static [Format] {
        &ALL
    }

    /// The short lower-case name, or "" for `Unknown`.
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
            Format::Odt => "odt",
            Format::Ods => "ods",
            Format::Odp => "odp",
        }
    }

    /// The input and output capabilities: whether omnidoc can read it and
    /// whether it can write it. `None` for `Unknown`.
    fn caps(self) -> Option<(bool, bool)> {
        match self {
            Format::Unknown => None,
            Format::Xls | Format::Heic | Format::Odt | Format::Ods | Format::Odp => {
                Some((true, false))
            }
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

    /// The format of a name or a file extension. Case, white space around
    /// it and a leading dot are ignored.
    pub fn parse(s: &str) -> Result<Format, Error> {
        let word = to_lower(s.trim_matches(is_white_space));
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
            "odt" | "ott" => Format::Odt,
            "ods" | "ots" => Format::Ods,
            "odp" | "otp" => Format::Odp,
            _ => return Err(Repr::FormatName(s.to_string()).into()),
        })
    }

    /// The format of a MIME type. Parameters are ignored; an unknown `text/*`
    /// type is plain text.
    pub fn from_mime(mime_type: &str) -> Format {
        let base = mime_type.split(';').next().unwrap_or("");
        let mt = to_lower(base).trim_matches(is_white_space).to_string();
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
            "application/vnd.oasis.opendocument.text"
            | "application/vnd.oasis.opendocument.text-template" => Format::Odt,
            "application/vnd.oasis.opendocument.spreadsheet"
            | "application/vnd.oasis.opendocument.spreadsheet-template" => Format::Ods,
            "application/vnd.oasis.opendocument.presentation"
            | "application/vnd.oasis.opendocument.presentation-template" => Format::Odp,
            // Known types that omnidoc does not read.
            "application/vnd.oasis.opendocument.graphics"
            | "application/vnd.oasis.opendocument.chart"
            | "application/vnd.oasis.opendocument.formula"
            | "application/vnd.oasis.opendocument.text-master"
            | "application/vnd.oasis.opendocument.database"
            | "application/msword"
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

    /// The canonical MIME type, or "" for `Unknown`.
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
            Format::Odt => "application/vnd.oasis.opendocument.text",
            Format::Ods => "application/vnd.oasis.opendocument.spreadsheet",
            Format::Odp => "application/vnd.oasis.opendocument.presentation",
        }
    }

    /// The format of the file extension of `path`, case ignored.
    pub fn from_path(path: &str) -> Format {
        match to_lower(ext(path)).as_str() {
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
            ".odt" | ".ott" => Format::Odt,
            ".ods" | ".ots" => Format::Ods,
            ".odp" | ".otp" => Format::Odp,
            _ => Format::Unknown,
        }
    }
}

impl std::fmt::Display for Format {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Whether `c` has the Unicode White_Space property.
fn is_white_space(c: char) -> bool {
    c.is_whitespace()
}

/// Whether `from` can be converted to `to`.
pub fn can_convert(from: Format, to: Format) -> Result<(), Error> {
    if from == Format::Unknown {
        return Err(Repr::UnknownInput.into());
    }
    if to == Format::Unknown {
        return Err(Repr::UnknownOutput.into());
    }
    if !from.valid_input() {
        return Err(Repr::UnsupportedInput(from).into());
    }
    if !to.valid_output() {
        return Err(Repr::UnsupportedOutput(to).into());
    }
    if from == to {
        return Err(Repr::SameFormat(from).into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::ErrorKind;

    const TEXT: &str = "application/vnd.oasis.opendocument.text";
    const SHEET: &str = "application/vnd.oasis.opendocument.spreadsheet";
    const SLIDES: &str = "application/vnd.oasis.opendocument.presentation";

    #[test]
    fn odf_names_and_types() {
        let parsed = |s: &str| Format::parse(s).unwrap_or(Format::Unknown);
        assert_eq!(parsed("ODT"), Format::Odt);
        assert_eq!(parsed(".ott"), Format::Odt);
        assert_eq!(parsed("ods"), Format::Ods);
        assert_eq!(parsed("ots"), Format::Ods);
        assert_eq!(parsed("odp"), Format::Odp);
        assert_eq!(parsed("otp"), Format::Odp);
        assert_eq!(Format::from_path("a.ODS"), Format::Ods);
        assert_eq!(Format::from_path("a.ott"), Format::Odt);
        assert_eq!(Format::from_path("a.otp"), Format::Odp);
        assert_eq!(
            Format::from_mime("application/vnd.oasis.opendocument.presentation; charset=x"),
            Format::Odp
        );
        for (mime, f) in [
            (TEXT, Format::Odt),
            (
                "application/vnd.oasis.opendocument.text-template",
                Format::Odt,
            ),
            (SHEET, Format::Ods),
            (
                "application/vnd.oasis.opendocument.spreadsheet-template",
                Format::Ods,
            ),
            (SLIDES, Format::Odp),
            (
                "application/vnd.oasis.opendocument.presentation-template",
                Format::Odp,
            ),
        ] {
            assert_eq!(Format::from_mime(mime), f, "{mime}");
        }
        for (f, name, mime) in [
            (Format::Odt, "odt", TEXT),
            (Format::Ods, "ods", SHEET),
            (Format::Odp, "odp", SLIDES),
        ] {
            assert_eq!(f.as_str(), name);
            assert_eq!(f.mime(), mime);
            assert!(f.valid_input(), "{name} input");
            assert!(!f.valid_output(), "{name} output");
        }
        assert_eq!(Format::all().len(), 20);
    }

    #[test]
    fn other_odf_types_are_unknown() {
        for kind in ["graphics", "chart", "formula", "text-master", "database"] {
            let mime = format!("application/vnd.oasis.opendocument.{kind}");
            assert_eq!(Format::from_mime(&mime), Format::Unknown, "{mime}");
        }
        // Guard against a test that passes because the list above matched
        // nothing at all: the known type next to them is read.
        assert_eq!(Format::from_mime(TEXT), Format::Odt);
    }

    #[test]
    fn can_convert_odf_to_text() {
        assert!(can_convert(Format::Odt, Format::Text).is_ok());
        let err = can_convert(Format::Text, Format::Odt).err();
        assert_eq!(err.map(|e| e.kind()), Some(ErrorKind::UnsupportedFormat));
    }
}
