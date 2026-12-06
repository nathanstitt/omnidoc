//! The "rasterize" command and the helpers that "convert" shares with it
//! (Go `cmd/omnidoc/rasterize.go`).

use std::sync::Arc;

use omnidoc::{Format, ImageOptions, Logf, OpenOptions, RasterOptions};
use omnidoc_gostd::quote;

use crate::convert::{open_input, render_pages};
use crate::crop::crop_options;
use crate::flag::{reorder_args, FlagSet, ParseError};
use crate::{resolve_input, Io};

/// The "rasterize" flags that take the next argument as their value.
const RASTERIZE_VALUE_FLAGS: &[&str] = &[
    "-in",
    "--in",
    "-page",
    "--page",
    "-pages",
    "--pages",
    "-out",
    "--out",
    "-dpi",
    "--dpi",
    "-max-width",
    "--max-width",
    "-max-height",
    "--max-height",
    "-crop",
    "--crop",
    "-crop-size",
    "--crop-size",
    "-format",
    "--format",
    "-quality",
    "--quality",
    "-workers",
    "--workers",
    "-page-size",
    "--page-size",
];

/// Go `runtime.GOMAXPROCS(0)`: the default of `--workers`.
pub(crate) fn default_workers() -> i64 {
    std::thread::available_parallelism().map_or(1, |n| n.get() as i64)
}

/// Go `rasterizeCmd`.
pub(crate) fn rasterize_cmd(args: &[String], io: &mut Io) -> Result<(), String> {
    let mut fs = FlagSet::new(
        "usage: omnidoc rasterize <input file or URL> [flags]\n       (any supported input format: pdf, docx, xlsx, xls, pptx, epub, rtf, html, md, txt, csv, tsv, images, svg)\n",
    );
    fs.string(
        "in",
        "",
        "input document (alternative to the positional argument)",
    );
    fs.int("page", 1, "1-based page number to render");
    fs.string(
        "pages",
        "",
        "page range, e.g. 1-3,5 or \"all\" (overrides --page)",
    );
    fs.string(
        "out",
        "",
        "output file or pattern (use %d for page number when rendering a range)",
    );
    fs.float(
        "dpi",
        150.0,
        "render resolution in DPI (with --max-width/--max-height: a resolution ceiling)",
    );
    fs.int(
        "max-width",
        0,
        "fit the render within this many pixels wide, aspect preserved (0 = off)",
    );
    fs.int(
        "max-height",
        0,
        "fit the render within this many pixels tall, aspect preserved (0 = off)",
    );
    fs.string(
        "crop",
        "",
        "crop to --crop-size: center, north, south, east, west, saliency (empty = off)",
    );
    fs.string(
        "crop-size",
        "",
        "exact output size as WxH, e.g. 720x720 (required with --crop)",
    );
    fs.string(
        "format",
        "png",
        "output image format: png, jpg, or webp (default: from the --out extension, else png)",
    );
    fs.int(
        "quality",
        90,
        "JPEG quality 1-100 (jpg only; webp is lossless)",
    );
    fs.int(
        "workers",
        default_workers(),
        "max concurrent page renderers",
    );
    fs.string(
        "page-size",
        "letter",
        "HTML page size: \"letter\" paginates onto US-Letter pages (default), \"tall\" renders one tall page (HTML only)",
    );
    fs.bool(
        "bundled-fonts",
        false,
        "use only the bundled substitute fonts (hermetic); default uses installed system fonts",
    );
    match fs.parse(reorder_args(args, RASTERIZE_VALUE_FLAGS), io.err) {
        Ok(()) => {}
        Err(ParseError::Help) => return Ok(()),
        Err(ParseError::Failed(msg)) => return Err(msg),
    }
    let input = match resolve_input(fs.get_str("in"), fs.args()) {
        Ok(i) => i,
        Err(e) => {
            fs.usage(io.err);
            return Err(e);
        }
    };
    let out = fs.get_str("out");
    if out.is_empty() {
        return Err("--out is required".into());
    }
    let dpi = fs.get_float("dpi");
    if dpi <= 0.0 {
        return Err(format!(
            "--dpi must be positive, got {}",
            omnidoc_gostd::format_g(dpi)
        ));
    }
    let (max_width, max_height) = (fs.get_int("max-width"), fs.get_int("max-height"));
    if max_width < 0 || max_height < 0 {
        return Err(format!(
            "--max-width/--max-height must be non-negative, got {max_width}/{max_height}"
        ));
    }
    // An explicit --format wins; else the output extension chooses the
    // encoding, and an unknown extension keeps png.
    let mut format = fs.get_str("format").to_string();
    if !fs.is_set("format") {
        match omnidoc_gostd::to_lower(omnidoc_gostd::path::ext(out)).as_str() {
            ".jpg" | ".jpeg" => format = "jpg".into(),
            ".webp" => format = "webp".into(),
            _ => {}
        }
    }
    let img_format = match format.as_str() {
        "png" => Format::Png,
        "jpg" | "jpeg" => Format::Jpeg,
        "webp" => Format::WebP,
        _ => {
            return Err(format!(
                "unsupported --format {} (want png, jpg, or webp)",
                quote(&format)
            ))
        }
    };
    let workers = fs.get_int("workers");
    if workers < 1 {
        return Err(format!("--workers must be at least 1, got {workers}"));
    }
    let page_size = fs.get_str("page-size");
    check_page_size(page_size)?;

    let bundled_fonts = fs.get_bool("bundled-fonts");
    let doc = open_input(
        &input,
        Format::Unknown,
        page_size,
        bundled_fonts,
        false,
        &[],
        None,
    )
    .map_err(|e| format!("open {input}: {e}"))?;
    let indices = resolve_pages(fs.get_str("pages"), fs.get_int("page"), doc.page_count())?;
    let crop = crop_options(fs.get_str("crop"), fs.get_str("crop-size"))?;
    let opts = ImageOptions {
        format: img_format,
        quality: quality(fs.get_int("quality")),
        crop,
        raster: RasterOptions {
            dpi: fit_dpi(&fs, dpi, max_width, max_height),
            max_width_px: pixels(max_width),
            max_height_px: pixels(max_height),
            workers: workers as usize,
            bundled_fonts,
            ..Default::default()
        },
        ..Default::default()
    };
    render_pages(&doc, &indices, out, &opts, io)
}

/// Go `--page-size` check.
pub(crate) fn check_page_size(page_size: &str) -> Result<(), String> {
    match page_size {
        "letter" | "tall" | "" => Ok(()),
        _ => Err(format!(
            "unsupported --page-size {} (want \"letter\" or \"tall\")",
            quote(page_size)
        )),
    }
}

/// The JPEG quality of the `--quality` flag: Go clamps it to 1–100, and 0
/// or less is 90.
pub(crate) fn quality(q: i64) -> u8 {
    match q {
        ..=0 => 0,
        101.. => 100,
        q => q as u8,
    }
}

/// A `--max-width` or `--max-height` that was checked to be 0 or more.
pub(crate) fn pixels(n: i64) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// Go `fitDPI`: with `--max-width` or `--max-height`, a DPI is a ceiling,
/// so the default of `--dpi` must not become one: an unset `--dpi` is 0
/// (the page fills the box).
pub(crate) fn fit_dpi(fs: &FlagSet, dpi: f64, max_width: i64, max_height: i64) -> f64 {
    if (max_width <= 0 && max_height <= 0) || fs.is_set("dpi") {
        dpi
    } else {
        0.0
    }
}

/// Go `isHTTPURL`.
pub(crate) fn is_http_url(input: &str) -> bool {
    input.starts_with("http://") || input.starts_with("https://")
}

/// Go `htmlOpts`: "letter" paginates onto US Letter pages; "tall" (or
/// empty) is one tall page.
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

/// Go `verboseLogf`: with `-v`, each line that the library logs (what it
/// could not render) goes to stderr.
pub(crate) fn verbose_logf(verbose: bool) -> Option<Logf> {
    verbose.then(|| -> Logf {
        Arc::new(|msg: &str| {
            use std::io::Write;
            let _ = writeln!(std::io::stderr(), "omnidoc: {msg}");
        })
    })
}

/// Go `resolvePages`: the 0-based pages of `--pages` ("1-3,5", "all"), or
/// else of `--page`.
pub(crate) fn resolve_pages(range: &str, single: i64, count: usize) -> Result<Vec<usize>, String> {
    if count == 0 {
        return Err("document has no pages".into());
    }
    if omnidoc_gostd::equal_fold(range.trim(), "all") {
        return Ok((0..count).collect());
    }
    let count_i = count as i64;
    if range.is_empty() {
        if single < 1 || single > count_i {
            return Err(format!("--page {single} out of range [1,{count}]"));
        }
        return Ok(vec![(single - 1) as usize]);
    }
    let mut indices = Vec::new();
    let mut seen = vec![false; count];
    for part in range.split(',') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let (lo, hi) = parse_range_part(part, count_i)?;
        // The first range that names a page puts it in the order.
        for p in lo..=hi {
            let i = (p - 1) as usize;
            if !seen[i] {
                seen[i] = true;
                indices.push(i);
            }
        }
    }
    if indices.is_empty() {
        return Err(format!("--pages {} selected no pages", quote(range)));
    }
    Ok(indices)
}

/// Go `strconv.Atoi` with its error text.
fn atoi(s: &str) -> Result<i64, String> {
    omnidoc_gostd::atoi(s).ok_or_else(|| {
        let digits = s.strip_prefix(['+', '-']).unwrap_or(s);
        let why = if !digits.is_empty() && digits.bytes().all(|c| c.is_ascii_digit()) {
            "value out of range"
        } else {
            "invalid syntax"
        };
        format!("strconv.Atoi: parsing {}: {why}", quote(s))
    })
}

/// Go `parseRangePart`: "N" or "N-M" (either order), in `[1, count]`.
fn parse_range_part(part: &str, count: i64) -> Result<(i64, i64), String> {
    let (mut lo, mut hi) = match part.find('-') {
        Some(dash) => {
            let bad = |e| format!("bad page range {}: {e}", quote(part));
            (
                atoi(part[..dash].trim()).map_err(bad)?,
                atoi(part[dash + 1..].trim()).map_err(bad)?,
            )
        }
        None => {
            let n = atoi(part).map_err(|e| format!("bad page number {}: {e}", quote(part)))?;
            (n, n)
        }
    };
    if lo > hi {
        (lo, hi) = (hi, lo);
    }
    if lo < 1 || hi > count {
        return Err(format!(
            "page range {} out of bounds [1,{count}]",
            quote(part)
        ));
    }
    Ok((lo, hi))
}

/// Go `outputPath`: each "%d" of the pattern is the 1-based page number.
///
/// Go formats the pattern with `fmt.Sprintf`, so another verb in the name
/// gives text such as "%!s(MISSING)", and "%%" gives "%". Rust replaces
/// "%d" only (rule `output-pattern`, `docs/port/PORTING.md`).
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
            Err("bad page number \"99999999999999999999\": strconv.Atoi: parsing \"99999999999999999999\": value out of range".into())
        );
    }

    #[test]
    fn misc() {
        assert_eq!(output_path("p-%d-%d.png", 1), "p-2-2.png");
        assert_eq!(output_path("p.png", 1), "p.png");
        assert_eq!(quality(0), 0);
        assert_eq!(quality(-3), 0);
        assert_eq!(quality(1), 1);
        assert_eq!(quality(100), 100);
        assert_eq!(quality(101), 100);
        assert_eq!(pixels(1 << 40), u32::MAX);
        assert!(check_page_size("").is_ok());
        assert!(check_page_size("tall").is_ok());
        assert!(check_page_size("a4").is_err());
        assert!(is_http_url("http://x"));
        assert!(!is_http_url("file://x"));
    }
}
