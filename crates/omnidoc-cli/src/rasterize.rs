//! The "rasterize" command and the helpers that "convert" shares with it.

use std::num::{NonZeroU32, NonZeroUsize};

use clap::Parser;
use omnidoc::{Format, ImageOptions, OpenOptions, RasterOptions};

use crate::convert::{open_input, render_pages};
use crate::crop::crop_options;
use crate::{finite, parse_flags, resolve_input, write_help, Io};

/// The resolution of an image output when `--dpi` is not given.
const DEFAULT_DPI: f64 = 150.0;

/// The default of `--workers`: the available parallelism, or 1 if it is
/// not known.
pub(crate) fn default_workers() -> i64 {
    std::thread::available_parallelism().map_or(1, |n| i64::try_from(n.get()).unwrap_or(i64::MAX))
}

/// The flags of "rasterize".
#[derive(Debug, Parser)]
#[command(
    name = "rasterize",
    bin_name = "omnidoc rasterize",
    about = "Renders pages of a document to images.",
    long_about = "Renders pages of a document to images. The input is any supported format: pdf, docx, xlsx, xls, pptx, odt, ods, odp, epub, rtf, html, md, txt, csv, tsv, images, svg, or an http(s) URL.",
    allow_negative_numbers = true
)]
pub(crate) struct RasterizeFlags {
    /// The input file or http(s) URL
    #[arg(value_name = "INPUT")]
    paths: Vec<String>,
    /// Input document (alternative to the positional argument)
    #[arg(long = "in", value_name = "FILE")]
    input: Option<String>,
    /// 1-based page number to render
    #[arg(long, default_value_t = 1)]
    page: i64,
    /// Page range, e.g. 1-3,5 or "all" (overrides --page)
    #[arg(long, value_name = "RANGE")]
    pages: Option<String>,
    /// Output file or pattern (use %d for page number when rendering a range)
    #[arg(long, value_name = "FILE")]
    out: Option<String>,
    /// Render resolution in DPI (default 150; with --max-width/--max-height: a resolution ceiling)
    #[arg(long, value_parser = finite)]
    dpi: Option<f64>,
    /// Fit the render within this many pixels wide, aspect preserved (0 = off)
    #[arg(long, default_value_t = 0)]
    max_width: i64,
    /// Fit the render within this many pixels tall, aspect preserved (0 = off)
    #[arg(long, default_value_t = 0)]
    max_height: i64,
    /// Crop to --crop-size: center, north, south, east, west, saliency (empty = off)
    #[arg(long)]
    crop: Option<String>,
    /// Exact output size as WxH, e.g. 720x720 (required with --crop)
    #[arg(long, value_name = "WxH")]
    crop_size: Option<String>,
    /// Output image format: png, jpg, or webp (default: from the --out extension, else png)
    #[arg(long)]
    format: Option<String>,
    /// JPEG quality 1-100 (jpg only; webp is lossless)
    #[arg(long, default_value_t = 90)]
    quality: i64,
    /// Max concurrent page renderers
    #[arg(long, default_value_t = default_workers())]
    workers: i64,
    /// HTML page size: "letter" paginates onto US-Letter pages, "tall" renders one tall page (HTML only)
    #[arg(long, default_value = "letter")]
    page_size: String,
    /// Use only the bundled substitute fonts (hermetic); default uses installed system fonts
    #[arg(long)]
    bundled_fonts: bool,
}

/// The "rasterize" command: checks the flags, opens the input and writes
/// an image file for each selected page.
pub(crate) fn rasterize_cmd(args: &[String], io: &mut Io) -> Result<(), String> {
    let Some(flags) = parse_flags::<RasterizeFlags>(args, io)? else {
        return Ok(());
    };
    let input = match resolve_input(flags.input.as_deref().unwrap_or_default(), &flags.paths) {
        Ok(i) => i,
        Err(e) => {
            write_help::<RasterizeFlags>(io);
            return Err(e);
        }
    };
    let out = flags.out.as_deref().unwrap_or_default();
    if out.is_empty() {
        return Err("--out is required".into());
    }
    if let Some(dpi) = flags.dpi.filter(|&dpi| dpi <= 0.0) {
        return Err(format!(
            "--dpi must be positive, got {}",
            omnidoc_xml::number::format_g(dpi)
        ));
    }
    let (max_width, max_height) = (flags.max_width, flags.max_height);
    if max_width < 0 || max_height < 0 {
        return Err(format!(
            "--max-width/--max-height must be non-negative, got {max_width}/{max_height}"
        ));
    }
    // An explicit --format wins; else the output extension chooses the
    // encoding, and an unknown extension keeps png.
    let format = match &flags.format {
        Some(format) => format.as_str(),
        None => match omnidoc_zip::path::ext(out).to_ascii_lowercase().as_str() {
            ".jpg" | ".jpeg" => "jpg",
            ".webp" => "webp",
            _ => "png",
        },
    };
    let img_format = match format {
        "png" => Format::Png,
        "jpg" | "jpeg" => Format::Jpeg,
        "webp" => Format::WebP,
        _ => {
            return Err(format!(
                "unsupported --format {format:?} (want png, jpg, or webp)"
            ))
        }
    };
    let workers = flags.workers;
    if workers < 1 {
        return Err(format!("--workers must be at least 1, got {workers}"));
    }
    let page_size = flags.page_size.as_str();
    check_page_size(page_size)?;

    let bundled_fonts = flags.bundled_fonts;
    let doc = open_input(
        &input,
        Format::Unknown,
        page_size,
        bundled_fonts,
        false,
        &[],
    )
    .map_err(|e| format!("open {input}: {e}"))?;
    let indices = resolve_pages(
        flags.pages.as_deref().unwrap_or_default(),
        flags.page,
        doc.page_count(),
    )?;
    let crop = crop_options(
        flags.crop.as_deref().unwrap_or_default(),
        flags.crop_size.as_deref().unwrap_or_default(),
    )?;
    let opts = ImageOptions {
        format: img_format,
        quality: quality(flags.quality),
        crop,
        raster: RasterOptions {
            dpi: fit_dpi(flags.dpi, max_width, max_height),
            max_width_px: pixels(max_width),
            max_height_px: pixels(max_height),
            workers: usize::try_from(workers).ok().and_then(NonZeroUsize::new),
            bundled_fonts,
            ..Default::default()
        },
        ..Default::default()
    };
    render_pages(&doc, &indices, out, &opts, io)
}

/// Checks `--page-size`: "letter", "tall" or empty.
pub(crate) fn check_page_size(page_size: &str) -> Result<(), String> {
    match page_size {
        "letter" | "tall" | "" => Ok(()),
        _ => Err(format!(
            "unsupported --page-size {page_size:?} (want \"letter\" or \"tall\")"
        )),
    }
}

/// The JPEG quality of the `--quality` flag, clamped to 1–100; 0 or less
/// is the default (90).
pub(crate) fn quality(q: i64) -> Option<u8> {
    match q {
        ..=0 => None,
        101.. => Some(100),
        q => u8::try_from(q).ok(),
    }
}

/// A `--max-width` or `--max-height` that was checked to be 0 or more; 0
/// is no limit.
pub(crate) fn pixels(n: i64) -> Option<NonZeroU32> {
    NonZeroU32::new(u32::try_from(n).unwrap_or(u32::MAX))
}

/// The DPI of a render. With `--max-width` or `--max-height`, a DPI is a
/// ceiling, so the default of `--dpi` must not become one: an unset `--dpi`
/// is `None` (the page fills the box).
pub(crate) fn fit_dpi(dpi: Option<f64>, max_width: i64, max_height: i64) -> Option<f64> {
    match dpi {
        None if max_width <= 0 && max_height <= 0 => Some(DEFAULT_DPI),
        dpi => dpi,
    }
}

/// Whether the input is an http(s) URL.
pub(crate) fn is_http_url(input: &str) -> bool {
    input.starts_with("http://") || input.starts_with("https://")
}

/// The open options of an input that goes through HTML: "letter"
/// paginates onto US Letter pages; "tall" (or empty) is one tall page.
pub(crate) fn html_opts(page_size: &str, bundled_fonts: bool, print_media: bool) -> OpenOptions {
    let mut o = OpenOptions::new();
    if page_size == "letter" {
        o = o.page_size(omnidoc::LETTER_WIDTH_PT, omnidoc::LETTER_HEIGHT_PT);
    }
    if bundled_fonts {
        o = o.bundled_fonts();
    }
    if print_media {
        o = o.print_media();
    }
    o
}

/// The 0-based pages of `--pages` ("1-3,5", "all"), or
/// else of `--page`.
pub(crate) fn resolve_pages(range: &str, single: i64, count: usize) -> Result<Vec<usize>, String> {
    if count == 0 {
        return Err("document has no pages".into());
    }
    if range.trim().eq_ignore_ascii_case("all") {
        return Ok((0..count).collect());
    }
    if range.is_empty() {
        return match page_index(single, count) {
            Some(i) => Ok(vec![i]),
            None => Err(format!("--page {single} out of range [1,{count}]")),
        };
    }
    let mut indices = Vec::new();
    let mut seen = vec![false; count];
    for part in range.split(',') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let (lo, hi) = parse_range_part(part, count)?;
        // The first range that names a page puts it in the order.
        for (i, seen) in seen.iter_mut().enumerate().take(hi + 1).skip(lo) {
            if !*seen {
                *seen = true;
                indices.push(i);
            }
        }
    }
    if indices.is_empty() {
        return Err(format!("--pages {range:?} selected no pages"));
    }
    Ok(indices)
}

/// A decimal page number, with the parse error as text.
fn atoi(s: &str) -> Result<i64, String> {
    s.parse()
        .map_err(|e: std::num::ParseIntError| e.to_string())
}

/// The 0-based index of a 1-based page number in `[1, count]`.
fn page_index(page: i64, count: usize) -> Option<usize> {
    usize::try_from(page)
        .ok()
        .filter(|p| (1..=count).contains(p))
        .map(|p| p - 1)
}

/// One part of a page range: "N" or "N-M" (either order), in `[1, count]`,
/// as 0-based indices.
fn parse_range_part(part: &str, count: usize) -> Result<(usize, usize), String> {
    let (mut lo, mut hi) = match part.find('-') {
        Some(dash) => {
            let bad = |e| format!("bad page range {part:?}: {e}");
            (
                atoi(part[..dash].trim()).map_err(bad)?,
                atoi(part[dash + 1..].trim()).map_err(bad)?,
            )
        }
        None => {
            let n = atoi(part).map_err(|e| format!("bad page number {part:?}: {e}"))?;
            (n, n)
        }
    };
    if lo > hi {
        (lo, hi) = (hi, lo);
    }
    match (page_index(lo, count), page_index(hi, count)) {
        (Some(lo), Some(hi)) => Ok((lo, hi)),
        _ => Err(format!("page range {part:?} out of bounds [1,{count}]")),
    }
}

/// The output path of a page: each "%d" of the pattern is the 1-based page
/// number. Another `%` sequence, "%%" too, stays as written (rule
/// `output-pattern`, `docs/port/PORTING.md`).
pub(crate) fn output_path(pattern: &str, index: usize) -> String {
    pattern.replace("%d", &(index + 1).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages() {
        assert_eq!(resolve_pages("", 2, 3), Ok(vec![1]));
        assert_eq!(resolve_pages(" All ", 9, 3), Ok(vec![0, 1, 2]));
        assert_eq!(resolve_pages("3-2,1,2", 1, 3), Ok(vec![1, 2, 0]));
        assert_eq!(resolve_pages("1,,1", 1, 3), Ok(vec![0]));
        assert_eq!(resolve_pages("3", 1, 3), Ok(vec![2]));
        assert_eq!(resolve_pages("1-1", 1, 3), Ok(vec![0]));
        assert_eq!(resolve_pages("", 1, 0), Err("document has no pages".into()));
        for p in [i64::MIN, -1, i64::MAX] {
            assert_eq!(
                resolve_pages("", p, 3),
                Err(format!("--page {p} out of range [1,3]"))
            );
        }
        assert_eq!(
            resolve_pages("", 4, 3),
            Err("--page 4 out of range [1,3]".into())
        );
        assert_eq!(
            resolve_pages("", 0, 3),
            Err("--page 0 out of range [1,3]".into())
        );
        assert_eq!(
            resolve_pages("4", 1, 3),
            Err("page range \"4\" out of bounds [1,3]".into())
        );
        assert_eq!(
            resolve_pages("0", 1, 3),
            Err("page range \"0\" out of bounds [1,3]".into())
        );
        assert_eq!(
            resolve_pages("99999999999999999999", 1, 3),
            Err(
                "bad page number \"99999999999999999999\": number too large to fit in target type"
                    .into()
            )
        );
    }

    fn flags(args: &[&str]) -> Result<RasterizeFlags, clap::Error> {
        RasterizeFlags::try_parse_from(std::iter::once("omnidoc").chain(args.iter().copied()))
    }

    #[test]
    fn command() {
        use clap::CommandFactory;
        RasterizeFlags::command().debug_assert();
    }

    #[test]
    fn syntax() {
        let f = flags(&["--page", "2", "in.pdf", "--out=p.png", "--dpi", "72"]).unwrap();
        assert_eq!(f.paths, ["in.pdf"]);
        assert_eq!(
            (f.page, f.out.as_deref(), f.dpi),
            (2, Some("p.png"), Some(72.0))
        );
        let f = flags(&[]).unwrap();
        assert_eq!((f.format, f.dpi, f.quality), (None, None, 90));
        assert!(flags(&["-dpi", "72"]).is_err());
        assert!(flags(&["--dpi", "x"]).is_err());
    }

    #[test]
    fn dpi() {
        assert_eq!(fit_dpi(None, 0, 0), Some(DEFAULT_DPI));
        assert_eq!(fit_dpi(None, 100, 0), None);
        assert_eq!(fit_dpi(Some(72.0), 100, 0), Some(72.0));
        assert_eq!(fit_dpi(Some(72.0), 0, 0), Some(72.0));
    }

    #[test]
    fn misc() {
        assert_eq!(output_path("p-%d-%d.png", 1), "p-2-2.png");
        assert_eq!(output_path("p.png", 1), "p.png");
        assert_eq!(quality(0), None);
        assert_eq!(quality(-3), None);
        assert_eq!(quality(1), Some(1));
        assert_eq!(quality(100), Some(100));
        assert_eq!(quality(101), Some(100));
        assert_eq!(pixels(1 << 40), NonZeroU32::new(u32::MAX));
        assert_eq!(pixels(0), None);
        assert!(check_page_size("").is_ok());
        assert!(check_page_size("tall").is_ok());
        assert!(check_page_size("a4").is_err());
        assert!(is_http_url("http://x"));
        assert!(!is_http_url("file://x"));
    }
}
