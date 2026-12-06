//! The "convert" command (Go `cmd/omnidoc/convert.go`): any supported
//! input to any supported output.

use std::io::Write;
use std::num::NonZeroUsize;

use clap::Parser;
use omnidoc::{
    can_convert, ConvertOptions, Document, DocxOptions, Error, Format, HtmlWriteOptions,
    ImageOptions, MarkdownOptions, PdfOptions, RasterOptions, SvgOptions,
};
use omnidoc_zip::path;

use crate::crop::crop_options;
use crate::rasterize::{
    check_page_size, default_workers, fit_dpi, html_opts, is_http_url, output_path, pixels,
    quality, resolve_pages,
};
use crate::{chain, finite, parse_flags, write_help, Io};

/// The flags of "convert".
#[derive(Debug, Parser)]
#[command(
    name = "convert",
    bin_name = "omnidoc convert",
    about = "Converts a document or web page to another format.",
    long_about = "Converts a document or web page to another format: any of pdf, docx, xlsx, pptx, epub, rtf, html, md, txt, csv, tsv, png, jpg, webp, svg (plus heic and xls in). The formats come from the content and the extensions, or from --from and --to.",
    allow_negative_numbers = true
)]
pub(crate) struct ConvertFlags {
    /// The input file or http(s) URL, then the output file
    #[arg(value_name = "INPUT OUTPUT")]
    paths: Vec<String>,
    /// Input document or http(s) URL (alternative to the first positional argument)
    #[arg(long = "in", value_name = "FILE")]
    input: Option<String>,
    /// Output file (alternative to the second positional argument; "-" writes to stdout and requires --to)
    #[arg(long, value_name = "FILE")]
    out: Option<String>,
    /// Input format override: pdf, docx, xlsx, xls, pptx, epub, rtf, html, md, txt, csv, tsv, png, jpg, webp, heic, or svg (default: detected from content and extension)
    #[arg(long, value_name = "FORMAT")]
    from: Option<String>,
    /// Output format override: pdf, docx, xlsx, pptx, epub, rtf, html, md, txt, csv, tsv, png, jpg, webp, or svg (default: from the output extension)
    #[arg(long, value_name = "FORMAT")]
    to: Option<String>,
    /// HTML pagination: "letter" paginates onto US-Letter pages, "tall" renders one tall page
    #[arg(long, default_value = "letter")]
    page_size: String,
    /// Max concurrent page renderers (pdf and image outputs)
    #[arg(long, default_value_t = default_workers())]
    workers: i64,
    /// PDF page width in points (default US Letter, 612)
    #[arg(long, value_parser = finite)]
    page_width: Option<f64>,
    /// PDF page height in points (default US Letter, 792)
    #[arg(long, value_parser = finite)]
    page_height: Option<f64>,
    /// PDF content margin in points (default 36 = 0.5in; 0 for none)
    #[arg(long, value_parser = finite)]
    margin: Option<f64>,
    /// Honor @media print rules (exclude screen-only rules)
    #[arg(long)]
    print: bool,
    /// PDF /Title metadata
    #[arg(long)]
    title: Option<String>,
    /// Emit plain text instead of Markdown (md output)
    #[arg(long)]
    plain: bool,
    /// Save embedded images as files in this directory and link them, instead of inlining data: URIs (md and html output; the links are relative to the output file)
    #[arg(long, value_name = "DIR")]
    images_dir: Option<String>,
    /// Emit only body markup, no <html>/<head> wrapper (html output)
    #[arg(long)]
    fragment: bool,
    /// Render resolution in DPI (image output; default 150; with --max-width/--max-height: a resolution ceiling)
    #[arg(long, value_parser = finite)]
    dpi: Option<f64>,
    /// Fit the render within this many pixels wide, aspect preserved (image output; 0 = off)
    #[arg(long, default_value_t = 0)]
    max_width: i64,
    /// Fit the render within this many pixels tall, aspect preserved (image output; 0 = off)
    #[arg(long, default_value_t = 0)]
    max_height: i64,
    /// Crop to --crop-size: center, north, south, east, west, saliency (image output; empty = off)
    #[arg(long)]
    crop: Option<String>,
    /// Exact output size as WxH, e.g. 720x720 (required with --crop)
    #[arg(long, value_name = "WxH")]
    crop_size: Option<String>,
    /// JPEG quality 1-100 (jpg output; webp is lossless)
    #[arg(long, default_value_t = 90)]
    quality: i64,
    /// 1-based page to render (image output)
    #[arg(long, default_value_t = 1)]
    page: i64,
    /// Page range for image output, e.g. 1-3,5 or "all" (overrides --page; needs %d in the output name)
    #[arg(long, value_name = "RANGE")]
    pages: Option<String>,
    /// Use only the bundled substitute fonts (hermetic); default uses installed system fonts
    #[arg(long)]
    bundled_fonts: bool,
    /// Report to stderr what could not be rendered (skipped pages, unsupported constructs)
    #[arg(short = 'v', long = "verbose", alias = "v")]
    verbose: bool,
    /// Format of the -v report: "text" (one "omnidoc: <message>" line each) or "json" (one JSON object each, with level, target, fields and spans)
    #[arg(long, default_value = "text", value_name = "FORMAT")]
    log_format: String,
    /// Xlsx/xls input: render only this worksheet by name; repeat or comma-separate for several, in order (default: all visible sheets)
    #[arg(long = "sheet", value_name = "NAME")]
    sheets: Vec<String>,
}

impl ConvertFlags {
    /// The names of `--sheet`: each use is a comma-separated list, and
    /// each name is trimmed; empty names are dropped.
    fn sheet_names(&self) -> Vec<String> {
        self.sheets
            .iter()
            .flat_map(|s| s.split(','))
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from)
            .collect()
    }

    /// The `--margin` flag: absent is the default of the writer, 0 is no
    /// margin, and a negative value is an error.
    fn margin(&self) -> Result<Option<f64>, String> {
        match self.margin {
            Some(margin) if margin < 0.0 => {
                Err(format!("--margin must be 0 or more, not {margin}"))
            }
            margin => Ok(margin),
        }
    }
}

/// Go `convertCmd`. The input format comes from the content and the
/// extension (`--from` wins); the output format from the extension of the
/// output (`--to` wins).
pub(crate) fn convert_cmd(args: &[String], io: &mut Io) -> Result<(), String> {
    let Some(flags) = parse_flags::<ConvertFlags>(args, io)? else {
        return Ok(());
    };
    let (input, output) = match resolve_in_out(
        flags.input.as_deref().unwrap_or_default(),
        flags.out.as_deref().unwrap_or_default(),
        &flags.paths,
    ) {
        Ok(v) => v,
        Err(e) => {
            write_help::<ConvertFlags>(io);
            return Err(e);
        }
    };
    let page_size = flags.page_size.as_str();
    check_page_size(page_size)?;
    let workers = flags.workers;
    if workers < 1 {
        return Err(format!("--workers must be at least 1, got {workers}"));
    }
    let to = resolve_target_format(flags.to.as_deref().unwrap_or_default(), &output)?;
    let from = match flags.from.as_deref().unwrap_or_default() {
        "" => Format::Unknown,
        f => Format::parse(f).map_err(|e| format!("--from: {}", chain(&e)))?,
    };
    let bundled_fonts = flags.bundled_fonts;
    let _log = crate::log::install(flags.verbose, &flags.log_format)?;
    let doc = open_input(
        &input,
        from,
        page_size,
        bundled_fonts,
        flags.print,
        &flags.sheet_names(),
    )
    .map_err(|e| format!("open {input}: {e}"))?;
    let workers = usize::try_from(workers).ok().and_then(NonZeroUsize::new);
    let pages = flags.pages.as_deref().unwrap_or_default();

    // SVG holds one page for each document, as an image does.
    if to == Format::Svg {
        if output == "-" {
            return Err("svg output requires a file path (use %d for multi-page output)".into());
        }
        can_convert(doc.format(), to).map_err(|e| chain(&e))?;
        let indices = resolve_pages(pages, flags.page, doc.page_count())?;
        let opts = SvgOptions {
            bundled_fonts,
            ..Default::default()
        };
        return write_svg_pages(&doc, &indices, &output, &opts, io);
    }

    // An image output is one file for each page.
    if matches!(to, Format::Png | Format::Jpeg | Format::WebP) {
        if output == "-" {
            return Err("image output requires a file path (use %d for multi-page output)".into());
        }
        can_convert(doc.format(), to).map_err(|e| chain(&e))?;
        let (max_width, max_height) = (flags.max_width, flags.max_height);
        if max_width < 0 || max_height < 0 {
            return Err(format!(
                "--max-width/--max-height must be non-negative, got {max_width}/{max_height}"
            ));
        }
        let crop = crop_options(
            flags.crop.as_deref().unwrap_or_default(),
            flags.crop_size.as_deref().unwrap_or_default(),
        )?;
        let indices = resolve_pages(pages, flags.page, doc.page_count())?;
        let opts = ImageOptions {
            format: to,
            quality: quality(flags.quality),
            crop,
            raster: RasterOptions {
                dpi: fit_dpi(flags.dpi, max_width, max_height),
                max_width_px: pixels(max_width),
                max_height_px: pixels(max_height),
                workers,
                bundled_fonts,
                ..Default::default()
            },
            ..Default::default()
        };
        return render_pages(&doc, &indices, &output, &opts, io);
    }

    let (mut image_dir, mut image_ref) = (None, None);
    let images_dir = flags.images_dir.as_deref().unwrap_or_default();
    if !images_dir.is_empty() {
        if to != Format::Markdown && to != Format::Html {
            return Err(format!(
                "--images-dir applies to md and html output, not {to}"
            ));
        }
        image_dir = Some(images_dir.to_string());
        image_ref = Some(image_link_prefix(images_dir, &output));
    }

    // Check the pair before the output is made, so that a conversion that
    // cannot be done leaves no empty file.
    can_convert(doc.format(), to).map_err(|e| chain(&e))?;

    // A page size of 0 or less is the default size.
    let positive = |v: Option<f64>| v.filter(|&v| v > 0.0);
    let margin = flags.margin()?;
    let (page_w, page_h) = (positive(flags.page_width), positive(flags.page_height));
    let opts = ConvertOptions {
        pdf: PdfOptions {
            page_width_pt: page_w,
            page_height_pt: page_h,
            margin_pt: margin,
            print: flags.print,
            title: flags.title.clone().filter(|t| !t.is_empty()),
            workers,
        },
        docx: DocxOptions {
            page_width_pt: page_w,
            page_height_pt: page_h,
            margin_pt: margin,
        },
        markdown: MarkdownOptions {
            plain: flags.plain,
            image_dir: image_dir.clone(),
            image_ref: image_ref.clone(),
            ..Default::default()
        },
        html_out: HtmlWriteOptions {
            fragment: flags.fragment,
            image_dir,
            image_ref,
        },
        bundled_fonts,
        ..Default::default()
    };
    if output == "-" {
        return doc.write(io.out, to, &opts).map_err(|e| chain(&e));
    }
    write_file(&output, |w| doc.write(w, to, &opts))
}

/// Go `imageLinkPrefix`: the link prefix of the images in `dir`, relative
/// to the directory of the output, so that the links resolve when the two
/// move together. For stdout, or a directory with no relative path, it is
/// `dir` as given.
fn image_link_prefix(dir: &str, output: &str) -> String {
    if output != "-" {
        if let Some(rel) = rel(&path::dir(output), dir) {
            return rel;
        }
    }
    dir.to_string()
}

/// Go `filepath.Rel` (on Unix): `target` relative to `base`, or `None`
/// when one is absolute and the other is not, or when `base` goes up
/// past the start of `target`.
fn rel(base: &str, target: &str) -> Option<String> {
    let base = path::clean(base);
    let targ = path::clean(target);
    if targ == base {
        return Some(".".into());
    }
    let base = if base == "." { "" } else { base.as_str() };
    if base.starts_with('/') != targ.starts_with('/') {
        return None;
    }
    let (b, t) = (base.as_bytes(), targ.as_bytes());
    let (bl, tl) = (b.len(), t.len());
    let (mut b0, mut bi, mut t0, mut ti) = (0, 0, 0, 0);
    loop {
        while bi < bl && b[bi] != b'/' {
            bi += 1;
        }
        while ti < tl && t[ti] != b'/' {
            ti += 1;
        }
        if t[t0..ti] != b[b0..bi] {
            break;
        }
        if bi < bl {
            bi += 1;
        }
        if ti < tl {
            ti += 1;
        }
        b0 = bi;
        t0 = ti;
    }
    if &base[b0..bi] == ".." {
        return None;
    }
    if b0 != bl {
        // Up out of what is left of the base, then down into the target.
        let mut up = "..".to_string();
        for _ in 0..base[b0..bl].matches('/').count() {
            up.push_str("/..");
        }
        if t0 != tl {
            up.push('/');
            up.push_str(&targ[t0..]);
        }
        return Some(path::clean(&up));
    }
    Some(targ[t0..].to_string())
}

/// Go `resolveTargetFormat`: `--to`, else the extension of the output.
fn resolve_target_format(to_flag: &str, output: &str) -> Result<Format, String> {
    if !to_flag.is_empty() {
        return Format::parse(to_flag).map_err(|e| format!("--to: {}", chain(&e)));
    }
    if output == "-" {
        return Err("--to is required when writing to stdout".into());
    }
    match Format::from_path(output) {
        Format::Unknown => Err(format!(
            "cannot infer the output format from {output:?}; use a recognizable extension or --to (pdf, md, txt, html, png, jpg)"
        )),
        f => Ok(f),
    }
}

/// Go `resolveInOut`: the input and the output from `--in`, `--out` and
/// the positional arguments (`<input> <output>`).
fn resolve_in_out(
    in_flag: &str,
    out_flag: &str,
    positional: &[String],
) -> Result<(String, String), String> {
    let (mut input, mut output) = (in_flag.to_string(), out_flag.to_string());
    match positional {
        [] => {}
        [p] if input.is_empty() => input = p.clone(),
        [p] if output.is_empty() => output = p.clone(),
        [p] => {
            return Err(format!(
                "unexpected argument {p:?}: input and output are already set via --in/--out"
            ))
        }
        [i, o] => {
            if !input.is_empty() || !output.is_empty() {
                return Err("give the input/output either as positional arguments or via --in/--out, not both".into());
            }
            (input, output) = (i.clone(), o.clone());
        }
        more => {
            return Err(format!(
                "expected <input> <output>, got {} positional arguments",
                more.len()
            ))
        }
    }
    if input.is_empty() {
        return Err("no input document given (use --in <file> or a positional argument)".into());
    }
    if output.is_empty() {
        return Err("no output given (use --out <file> or a second positional argument)".into());
    }
    Ok((input, output))
}

/// Go `openInput`: an http(s) URL is a web page; a file opens as `from`,
/// or by its content when `from` is unknown. The page size, the fonts and
/// print media shape the layout of an input that goes through HTML.
pub(crate) fn open_input(
    input: &str,
    from: Format,
    page_size: &str,
    bundled_fonts: bool,
    print_media: bool,
    sheets: &[String],
) -> Result<Document, String> {
    let opts = html_opts(page_size, bundled_fonts, print_media).sheets(sheets.iter().cloned());
    let url = is_http_url(input);
    if url && from != Format::Unknown && from != Format::Html {
        return Err(format!(
            "an http(s) URL is always fetched as a web page; --from {from} does not apply"
        ));
    }
    // `Document::open` and `Document::open_as` with HTML fetch an http(s)
    // URL as a web page (Go `OpenURL`).
    if from == Format::Unknown {
        Document::open(input, opts)
    } else {
        Document::open_as(from, input, opts)
    }
    .map_err(|e| chain(&e))
}

/// Go `renderPages`: rasterizes the pages and writes one image file for
/// each (a "%d" in `pattern` is the 1-based page number; more than one page
/// needs it). A page that fails is reported to stderr and the others are
/// still written; the first error is returned.
///
/// Go keeps each raster in memory until all the pages are done; Rust
/// renders `workers` pages at a time and writes them before the next.
pub(crate) fn render_pages(
    doc: &Document,
    indices: &[usize],
    pattern: &str,
    opts: &ImageOptions,
    io: &mut Io,
) -> Result<(), String> {
    if indices.len() > 1 && !pattern.contains("%d") {
        let ext = match opts.format {
            Format::Jpeg => "jpg",
            Format::WebP => "webp",
            _ => "png",
        };
        return Err(format!(
            "rendering {} pages requires a %d placeholder in the output name (e.g. page-%d.{ext})",
            indices.len()
        ));
    }
    let mut first_err = None;
    let mut written = 0;
    for chunk in indices.chunks(opts.raster.workers.map_or(1, NonZeroUsize::get)) {
        for r in doc.rasterize_pages(chunk, &opts.raster) {
            let image = match r.image {
                Ok(image) => image,
                Err(e) => {
                    let e = chain(&e);
                    let _ = writeln!(io.err, "omnidoc: page {}: {e}", r.index + 1);
                    first_err.get_or_insert(e);
                    continue;
                }
            };
            let path = output_path(pattern, r.index);
            if let Err(e) = write_file(&path, |w| omnidoc::encode_image(w, &image, opts)) {
                let _ = writeln!(io.err, "omnidoc: writing {path}: {e}");
                first_err.get_or_insert(e);
                continue;
            }
            written += 1;
        }
    }
    batch_result(indices.len(), written, first_err)
}

/// Go `writeSVGPages`: one SVG file for each page, with the contract of
/// [`render_pages`].
fn write_svg_pages(
    doc: &Document,
    indices: &[usize],
    pattern: &str,
    opts: &SvgOptions,
    io: &mut Io,
) -> Result<(), String> {
    if indices.len() > 1 && !pattern.contains("%d") {
        return Err(format!(
            "writing {} pages requires a %d placeholder in the output name (e.g. page-%d.svg)",
            indices.len()
        ));
    }
    let mut first_err = None;
    let mut written = 0;
    for &index in indices {
        let path = output_path(pattern, index);
        if let Err(e) = write_file(&path, |w| doc.write_svg(w, index, opts)) {
            let _ = writeln!(io.err, "omnidoc: page {}: {e}", index + 1);
            first_err.get_or_insert(e);
            continue;
        }
        written += 1;
    }
    batch_result(indices.len(), written, first_err)
}

fn batch_result(total: usize, written: usize, first_err: Option<String>) -> Result<(), String> {
    match first_err {
        Some(e) => Err(format!(
            "{} of {total} pages failed; first error: {e}",
            total - written
        )),
        None => Ok(()),
    }
}

/// Creates `path` and writes it with `write`. A flush error is reported
/// only when `write` succeeds (Go: the close error).
fn write_file(
    path: &str,
    write: impl FnOnce(&mut dyn Write) -> Result<(), Error>,
) -> Result<(), String> {
    let file = std::fs::File::create(path).map_err(|e| format!("create {path}: {e}"))?;
    let mut w = std::io::BufWriter::new(file);
    write(&mut w).map_err(|e| chain(&e))?;
    w.flush().map_err(|e| format!("write {path}: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flags(args: &[&str]) -> Result<ConvertFlags, clap::Error> {
        ConvertFlags::try_parse_from(std::iter::once("omnidoc").chain(args.iter().copied()))
    }

    #[test]
    fn command() {
        use clap::CommandFactory;
        ConvertFlags::command().debug_assert();
    }

    #[test]
    fn margin() {
        let margin = |args: &[&str]| flags(args).unwrap().margin();
        assert_eq!(margin(&[]), Ok(None));
        assert_eq!(margin(&["--margin", "0"]), Ok(Some(0.0)));
        assert_eq!(margin(&["--margin", "12.5"]), Ok(Some(12.5)));
        assert_eq!(margin(&["--margin=12.5"]), Ok(Some(12.5)));
        assert!(margin(&["--margin", "-1"]).is_err());
        assert!(flags(&["--margin", "inf"]).is_err());
        assert!(flags(&["--margin", "NaN"]).is_err());
    }

    #[test]
    fn syntax() {
        // The paths may come before, between and after the flags; "-" is a
        // path (stdout).
        let f = flags(&["in.md", "--to", "html", "-", "--print", "-v"]).unwrap();
        assert_eq!(f.paths, ["in.md", "-"]);
        assert_eq!(f.to.as_deref(), Some("html"));
        assert!(f.print && f.verbose);
        assert!(flags(&["--v"]).unwrap().verbose);
        assert!(flags(&["--verbose"]).unwrap().verbose);
        // `--` ends the flags.
        assert_eq!(flags(&["--", "--a", "b"]).unwrap().paths, ["--a", "b"]);
        // The defaults.
        let f = flags(&[]).unwrap();
        assert_eq!((f.page, f.quality, f.max_width), (1, 90, 0));
        assert_eq!(
            (f.page_size.as_str(), f.log_format.as_str()),
            ("letter", "text")
        );
        assert_eq!(f.dpi, None);
        assert!(f.workers >= 1);
        // A negative number is a value, and the command checks it.
        assert_eq!(flags(&["--max-width", "-3"]).unwrap().max_width, -3);
        // A long flag takes two dashes; a bool flag takes no value.
        assert!(flags(&["-print"]).is_err());
        assert!(flags(&["--print=false"]).is_err());
        assert!(flags(&["--quality", "0x10"]).is_err());
        assert!(flags(&["--nope"]).is_err());
        assert!(flags(&["--out"]).is_err());
    }

    #[test]
    fn sheets() {
        let f = flags(&["--sheet", " a , ,b", "--sheet=c"]).unwrap();
        assert_eq!(f.sheet_names(), ["a", "b", "c"]);
    }

    #[test]
    fn parse_errors() {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let mut io = Io {
            out: &mut out,
            err: &mut err,
        };
        let r = parse_flags::<ConvertFlags>(&["--nope".to_string()], &mut io);
        assert_eq!(r.unwrap_err(), "unexpected argument '--nope' found");
        let r = parse_flags::<ConvertFlags>(&["-h".to_string()], &mut io);
        assert!(matches!(r, Ok(None)));
        let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let r = parse_flags::<ConvertFlags>(&args(&["a", "-dpi=3"]), &mut io);
        assert_eq!(
            r.unwrap_err(),
            "-dpi=3: a long flag takes two dashes (--dpi=3)"
        );
        let r = parse_flags::<ConvertFlags>(&args(&["-vh"]), &mut io);
        assert!(matches!(r, Ok(None)));
        let r = parse_flags::<ConvertFlags>(&args(&["--", "-dpi"]), &mut io);
        assert!(r.unwrap().is_some());
        let err = String::from_utf8(err).unwrap();
        assert!(
            err.starts_with(
                "tip: to pass '--nope' as a value, use '-- --nope'\n\nUsage: omnidoc convert"
            ),
            "{err}"
        );
        assert!(err.contains("--page-size <PAGE_SIZE>"), "{err}");
        assert!(out.is_empty());
    }

    #[test]
    fn relative() {
        let cases = [
            ("a/b", "a/b", Some(".")),
            (".", "imgs", Some("imgs")),
            ("", "imgs", Some("imgs")),
            ("/a/b", "/a/c/d", Some("../c/d")),
            ("/a/b/c", "/a", Some("../..")),
            ("/a", "/a/b", Some("b")),
            ("/", "/a", Some("a")),
            ("a", "/b", None),
            ("/a", "b", None),
            ("..", "a", None),
            ("../x", "../y", Some("../y")),
            ("a/./b/../c", "a/c/d", Some("d")),
            ("x", "x/../y", Some("../y")),
            ("a", ".", Some("..")),
            ("a/b", "a", Some("..")),
        ];
        for (base, target, want) in cases {
            assert_eq!(rel(base, target).as_deref(), want, "{base} {target}");
        }
        assert_eq!(image_link_prefix("imgs", "-"), "imgs");
        assert_eq!(image_link_prefix("/abs/imgs", "o.md"), "/abs/imgs");
        assert_eq!(image_link_prefix("out/imgs", "out/o.md"), "imgs");
    }

    #[test]
    fn in_out() {
        let s = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            resolve_in_out("", "", &s(&["a", "b"])),
            Ok(("a".into(), "b".into()))
        );
        assert_eq!(
            resolve_in_out("i", "", &s(&["b"])),
            Ok(("i".into(), "b".into()))
        );
        assert_eq!(
            resolve_in_out("", "o", &s(&["a"])),
            Ok(("a".into(), "o".into()))
        );
        assert!(resolve_in_out("i", "o", &s(&["a"]))
            .unwrap_err()
            .starts_with("unexpected argument \"a\""));
        assert!(resolve_in_out("i", "", &s(&["a", "b"]))
            .unwrap_err()
            .contains("not both"));
        assert!(resolve_in_out("", "o", &s(&["a", "b"]))
            .unwrap_err()
            .contains("not both"));
        assert!(resolve_in_out("", "", &s(&["a"]))
            .unwrap_err()
            .starts_with("no output"));
        assert!(resolve_in_out("", "o", &[])
            .unwrap_err()
            .starts_with("no input"));
        assert!(resolve_in_out("", "", &s(&["a", "b", "c"]))
            .unwrap_err()
            .contains("got 3"));
    }
}
