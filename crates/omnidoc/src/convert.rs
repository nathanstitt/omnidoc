//! The conversion entry points (Go `convert.go`): [`convert`],
//! [`convert_file`] and [`Document::write`].

use std::io::{Read, Write};

use crate::document::{dir_of, is_http_url, open_detected, read_file};
use crate::{
    can_convert, detect_format, CsvOptions, Document, DocxOptions, EpubOptions, Error, ErrorKind,
    Format, HtmlWriteOptions, ImageOptions, MarkdownOptions, OpenOptions, PdfOptions, PptxOptions,
    RtfOptions, SvgOptions, XlsxOptions,
};

/// Go `ConvertOptions`: the options of [`convert`], [`convert_file`] and
/// [`Document::write`]. Only the options of the output format are read.
/// `bundled_fonts` applies to each stage that does not set its own.
#[derive(Clone, Default)]
pub struct ConvertOptions {
    /// The input format; [`Format::Unknown`] to find it from the content
    /// (and, for [`convert_file`], the file name).
    pub from: Format,
    /// The output format. [`convert`] needs it; [`convert_file`] finds it
    /// from the extension of the output path when it is not set.
    pub to: Format,
    /// The layout of an input that goes through the HTML pipeline (Go
    /// `HTML`). Its settings win over the ones that the conversion adds
    /// (`bundled_fonts`, print media).
    pub open: OpenOptions,
    /// For [`Format::Pdf`]. `pdf.print` also lays out an HTML-family input
    /// for print media.
    pub pdf: PdfOptions,
    pub docx: DocxOptions,
    /// For [`Format::Markdown`] and [`Format::Text`].
    pub markdown: MarkdownOptions,
    /// For [`Format::Csv`] and [`Format::Tsv`].
    pub csv: CsvOptions,
    pub xlsx: XlsxOptions,
    pub rtf: RtfOptions,
    pub pptx: PptxOptions,
    pub epub: EpubOptions,
    /// For [`Format::Html`] (Go `HTMLOut`).
    pub html_out: HtmlWriteOptions,
    /// For [`Format::Png`], [`Format::Jpeg`] and [`Format::WebP`];
    /// `image.page` is the page that is written.
    pub image: ImageOptions,
    /// For [`Format::Svg`]; `svg.page` is the page that is written.
    pub svg: SvgOptions,
    /// Bundled fonts for all the conversion (the layout of the input and
    /// the rasterization).
    pub bundled_fonts: bool,
}

impl ConvertOptions {
    /// Go `inputOptions`.
    fn input_options(&self) -> OpenOptions {
        self.open
            .clone()
            .with_convert_defaults(self.bundled_fonts, self.to == Format::Pdf && self.pdf.print)
    }
}

/// Go `Convert`: reads one document from `input` and writes it to `out` as
/// `opts.to`. The input format is `opts.from`, or found from the content
/// (Markdown and plain text have no signature, so they need `from`). A pair
/// that cannot convert fails before any layout.
pub fn convert(
    mut input: impl Read,
    out: &mut dyn Write,
    opts: &ConvertOptions,
) -> Result<(), Error> {
    let span = convert_span("", opts).entered();
    let mut data = Vec::new();
    input
        .read_to_end(&mut data)
        .map_err(|e| Error::other(format!("omnidoc: read input: {e}")))?;
    let mut from = opts.from;
    if from == Format::Unknown {
        from = detect_format(&data, "");
        span.record("from", tracing::field::display(from));
        if from == Format::Unknown {
            return Err(Error::new(
                ErrorKind::UnknownFormat,
                "omnidoc: convert: cannot detect the input format (set ConvertOptions.From): unknown document format",
            ));
        }
    }
    can_convert(from, opts.to)?;
    let doc = open_detected(from, data, "", opts.input_options())?;
    doc.write(out, opts.to, opts)
}

/// Go `ConvertFile`: converts the file at `in_path` into `out_path`
/// (created or truncated). The input format is `opts.from`, or found from
/// the content and the name; the output format is `opts.to`, or found from
/// the extension of `out_path`.
pub fn convert_file(in_path: &str, out_path: &str, opts: &ConvertOptions) -> Result<(), Error> {
    let mut opts = opts.clone();
    if opts.to == Format::Unknown {
        opts.to = Format::from_path(out_path);
        if opts.to == Format::Unknown {
            return Err(Error::new(
                ErrorKind::UnknownFormat,
                format!(
                    "omnidoc: convert to {}: cannot infer the output format from the extension (set ConvertOptions.To): unknown document format",
                    omnidoc_gostd::quote(out_path)
                ),
            ));
        }
    }
    let span = convert_span(in_path, &opts).entered();
    let mut from = opts.from;
    if is_http_url(in_path) {
        if from != Format::Unknown && from != Format::Html {
            return Err(Error::new(
                ErrorKind::UnsupportedFormat,
                format!(
                    "omnidoc: convert {}: an http(s) URL is fetched as a web page (HTML), not {from}: unsupported format",
                    omnidoc_gostd::quote(in_path)
                ),
            ));
        }
        can_convert(Format::Html, opts.to)?;
        let doc = Document::open_url(in_path, opts.input_options())?;
        return write_converted(doc, out_path, &opts);
    }
    let data = read_file(in_path)?;
    if from == Format::Unknown {
        from = detect_format(&data, in_path);
        span.record("from", tracing::field::display(from));
        if from == Format::Unknown {
            return Err(Error::new(
                ErrorKind::UnknownFormat,
                format!(
                    "omnidoc: convert {}: cannot detect the input format (set ConvertOptions.From): unknown document format",
                    omnidoc_gostd::quote(in_path)
                ),
            ));
        }
    }
    can_convert(from, opts.to)?;
    let doc = open_detected(from, data, &dir_of(in_path), opts.input_options())?;
    write_converted(doc, out_path, &opts)
}

/// The span of a conversion: `path` is the input file or URL (empty for a
/// reader), and `from` is recorded after detection when it is not given.
fn convert_span(path: &str, opts: &ConvertOptions) -> tracing::Span {
    let span = tracing::info_span!(
        "omnidoc.convert",
        path,
        from = tracing::field::Empty,
        to = %opts.to
    );
    if opts.from != Format::Unknown {
        span.record("from", tracing::field::display(opts.from));
    }
    span
}

/// Go `Convert` after the open: the document written to a new file.
fn write_converted(doc: Document, out_path: &str, opts: &ConvertOptions) -> Result<(), Error> {
    let mut f = omnidoc_gostd::os::create(out_path).map_err(|e| {
        Error::other(format!(
            "omnidoc: create {}: {e}",
            omnidoc_gostd::quote(out_path)
        ))
    })?;
    let mut w = std::io::BufWriter::new(&mut f);
    doc.write(&mut w, opts.to, opts)?;
    // A flush error counts only when the conversion succeeded (a full disk).
    w.flush()
        .map_err(|e| Error::other(omnidoc_gostd::os::path_error("write", out_path, &e)))
}

/// The SVG options of a conversion.
fn svg_options(opts: &ConvertOptions) -> SvgOptions {
    SvgOptions {
        bundled_fonts: opts.svg.bundled_fonts || opts.bundled_fonts,
        ..opts.svg.clone()
    }
}

/// The image options of a conversion to `to`.
fn image_options(opts: &ConvertOptions, to: Format) -> ImageOptions {
    let mut o = opts.image.clone();
    o.format = to;
    o.raster.bundled_fonts |= opts.bundled_fonts;
    o
}

impl Document {
    /// Go `Document.Write`: the document as `to`. It checks
    /// [`can_convert`] against the format of the document, so a document
    /// to its own format is [`ErrorKind::SameFormat`] (the writers for each
    /// format do not check this).
    pub fn write(
        &self,
        out: &mut dyn Write,
        to: Format,
        opts: &ConvertOptions,
    ) -> Result<(), Error> {
        can_convert(self.format(), to)?;
        match to {
            Format::Pdf => self.write_pdf(out, &opts.pdf),
            Format::Docx => self.write_docx(out, &opts.docx),
            Format::Markdown => self.write_markdown(out, &opts.markdown),
            Format::Text => self.write_text(out, &opts.markdown),
            Format::Csv => self.write_csv(out, &opts.csv),
            Format::Tsv => self.write_tsv(out, &opts.csv),
            Format::Xlsx => self.write_xlsx(out, &opts.xlsx),
            Format::Rtf => self.write_rtf(out, &opts.rtf),
            Format::Pptx => self.write_pptx(out, &opts.pptx),
            Format::Epub => self.write_epub(out, &opts.epub),
            Format::Html => self.write_html(out, &opts.html_out),
            Format::Svg => {
                let o = svg_options(opts);
                self.write_svg(out, o.page, &o)
            }
            Format::Png | Format::Jpeg | Format::WebP => {
                let o = image_options(opts, to);
                self.write_image(out, o.page, &o)
            }
            _ => Err(Error::new(
                ErrorKind::UnsupportedFormat,
                format!("omnidoc: write: no writer wired for {to} output: unsupported format"),
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stage_options_take_the_conversion_defaults() {
        let mut opts = ConvertOptions {
            bundled_fonts: true,
            ..Default::default()
        };
        let img = image_options(&opts, Format::Jpeg);
        assert_eq!(img.format, Format::Jpeg);
        assert!(img.raster.bundled_fonts);
        assert!(svg_options(&opts).bundled_fonts);
        opts.bundled_fonts = false;
        assert!(!image_options(&opts, Format::Png).raster.bundled_fonts);
        assert!(!svg_options(&opts).bundled_fonts);
    }

    #[test]
    fn print_media_only_for_a_pdf_output() {
        let mut opts = ConvertOptions {
            to: Format::Markdown,
            pdf: PdfOptions {
                print: true,
                ..Default::default()
            },
            ..Default::default()
        };
        assert!(!opts.input_options().is_print_media());
        opts.to = Format::Pdf;
        assert!(opts.input_options().is_print_media());
    }
}
