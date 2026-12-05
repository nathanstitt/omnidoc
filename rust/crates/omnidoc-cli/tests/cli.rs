//! Differential test of the command line against the Go recording
//! `cli.bin` (`TestRecordCLI` in `cmd/omnidoc/portcli_test.go`).
//!
//! Each case runs the `omnidoc` binary in a directory of the recorded
//! input files, with the recorded arguments ("$DIR" is the directory). It
//! compares the exit code, stderr (with the directory as "$DIR"), and
//! stdout and each file that the run wrote: equal bytes, or else equal
//! summaries. A summary is the text of a Markdown, plain-text, CSV or TSV
//! output; HTML with each `data:` URI replaced by a mark; else the detected
//! format, with the part names of a ZIP, the size of an image, or the page
//! sizes and the `/Title` of a PDF. Images, and the first page of a PDF or
//! SVG output (rendered by the Rust rasterizer at 20 DPI), are compared by
//! the mean difference of the channels: 1 or less, and 3 or less under
//! 4096 pixels or for JPEG (another encoder: the rule `jpeg-encode` of
//! `omnidoc/tests/image.rs`). The mean of each tile of 32 × 32 pixels must
//! be 16 or less (a local change, such as another font). The largest
//! differences measured are 0.06 (page) and 3.38 (tile).
//!
//! Rules:
//!
//! - `usage-banner`: the first line of the usage names Rust, not Go.
//! - `transport-text`: an http(s) input whose host cannot be found: the
//!   error of the connection has the text of the Rust HTTP client (and no
//!   `Get "<url>": `, rule `transport-url-dropped` of
//!   `omnidoc-resource/tests/http.rs`). The text up to `fetch <url>: ` and
//!   the exit code must be the same.
//! - `plain-text`: in plain text, Go writes the cells of a table as
//!   Markdown (the rule of `omnidoc/tests/write.rs`); the plain text of an
//!   input with a table or an image is not compared.
//! - `crop-size-strict`: Go splits `--crop-size` at each `x` and drops the
//!   empty parts, so "x20x30" is 20 × 30; Rust rejects it.
//! - `dir-relative-base`: Go `DirLoader` does not load a file of the
//!   working directory for an input opened by a relative name (rule
//!   `dir-relative-base` of `omnidoc-resource/tests/dirloader.rs`). The Go
//!   stderr lines `load image "<name>" failed: ... resource not found` for a
//!   file that is in the inputs are removed; Rust loads the file.
//! - `output-pattern`: Go formats the output name with `fmt.Sprintf`, so
//!   another verb gives "%!s(MISSING)"; Rust replaces "%d" only.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use omnidoc::Format;

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn u32(&mut self) -> u32 {
        let (n, tail) = self.0.split_at(4);
        self.0 = tail;
        u32::from_le_bytes(n.try_into().unwrap())
    }
    fn bytes(&mut self) -> &'a [u8] {
        let n = self.u32() as usize;
        let (b, tail) = self.0.split_at(n);
        self.0 = tail;
        b
    }
    fn string(&mut self) -> String {
        String::from_utf8(self.bytes().to_vec()).unwrap()
    }
}

struct Run {
    code: i32,
    stdout: Vec<u8>,
    stderr: String,
    files: BTreeMap<String, Vec<u8>>,
}

fn mask_data_uris(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(at) = rest.find("data:") {
        out.push_str(&rest[..at]);
        let tail = &rest[at..];
        let end = tail
            .find(|c: char| c == '"' || c == ')' || c == '\'' || c.is_whitespace())
            .unwrap_or(tail.len());
        out.push_str("data:…");
        rest = &tail[end..];
    }
    out.push_str(rest);
    out
}

/// The size of a PNG, JPEG or WebP image.
fn image_size(data: &[u8]) -> Option<(u32, u32)> {
    if data.starts_with(b"\x89PNG") {
        let r = png::Decoder::new(std::io::Cursor::new(data))
            .read_info()
            .ok()?;
        let i = r.info();
        return Some((i.width, i.height));
    }
    if data.starts_with(b"RIFF") {
        let d = image_webp::WebPDecoder::new(std::io::Cursor::new(data)).ok()?;
        return Some(d.dimensions());
    }
    let mut d = zune_jpeg::JpegDecoder::new(zune_jpeg::zune_core::bytestream::ZCursor::new(data));
    d.decode_headers().ok()?;
    let (w, h) = d.dimensions()?;
    Some((w as u32, h as u32))
}

/// The summary of an output whose format is `hint` (from `--to` or the
/// name); an image is found from its content.
fn summary(hint: Format, out: &[u8]) -> String {
    let detected = omnidoc::detect_format(out, "");
    let image = matches!(detected, Format::Png | Format::Jpeg | Format::WebP);
    match hint {
        _ if image => {}
        Format::Markdown | Format::Text | Format::Csv | Format::Tsv | Format::Unknown => {
            return format!("text:\n{}", String::from_utf8_lossy(out));
        }
        Format::Html => {
            return format!("html:\n{}", mask_data_uris(&String::from_utf8_lossy(out)));
        }
        _ => {}
    }
    let mut s = format!("format={detected} bytes>0={}", !out.is_empty());
    if matches!(detected, Format::Pdf | Format::Svg) {
        if let Ok(doc) = omnidoc::Document::open_bytes(out.to_vec(), omnidoc::OpenOptions::new()) {
            let _ = write!(s, " pages={}", doc.page_count());
            for i in 0..doc.page_count() {
                let (w, h) = doc.page_size(i).unwrap_or_default();
                let _ = write!(s, " {w:.3}x{h:.3}");
            }
        }
        if let Some(title) = pdf_title(out) {
            let _ = write!(s, " title={title:?}");
        }
    }
    if image {
        if let Some((w, h)) = image_size(out) {
            let _ = write!(s, " {w}x{h}");
        }
    } else if let Ok(zip) = omnidoc_zip::Archive::new(out) {
        let mut names: Vec<String> = zip
            .files
            .iter()
            .map(|f| String::from_utf8_lossy(&f.name).into_owned())
            .collect();
        names.sort();
        s.push('\n');
        s.push_str(&names.join("\n"));
    }
    s
}

/// The `/Title` string of a PDF (a literal string).
fn pdf_title(pdf: &[u8]) -> Option<String> {
    let at = pdf.windows(6).position(|w| w == b"/Title")?;
    let rest = &pdf[at + 6..];
    let open = rest.iter().position(|&c| !c.is_ascii_whitespace())?;
    if rest[open] != b'(' {
        return Some(format!("<{}>", rest[open] as char));
    }
    let close = rest[open..].iter().position(|&c| c == b')')?;
    Some(String::from_utf8_lossy(&rest[open + 1..open + close]).into_owned())
}

/// The width, the height and the RGBA pixels of an image.
type Raster = (u32, u32, Vec<u8>);

/// Decoded RGBA pixels of a PNG, JPEG or WebP image.
fn decode(data: &[u8]) -> Option<Raster> {
    if data.starts_with(b"\x89PNG") {
        let mut d = png::Decoder::new(std::io::Cursor::new(data));
        d.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
        let mut r = d.read_info().ok()?;
        let mut buf = vec![0; r.output_buffer_size()?];
        let info = r.next_frame(&mut buf).ok()?;
        buf.truncate(info.buffer_size());
        let channels = buf.len() / (info.width * info.height) as usize;
        return Some((info.width, info.height, rgba(&buf, channels)));
    }
    if data.starts_with(b"RIFF") {
        let mut d = image_webp::WebPDecoder::new(std::io::Cursor::new(data)).ok()?;
        let (w, h) = d.dimensions();
        let mut buf = vec![0; d.output_buffer_size()?];
        d.read_image(&mut buf).ok()?;
        let channels = buf.len() / (w * h) as usize;
        return Some((w, h, rgba(&buf, channels)));
    }
    let mut d = zune_jpeg::JpegDecoder::new(zune_jpeg::zune_core::bytestream::ZCursor::new(data));
    let buf = d.decode().ok()?;
    let (w, h) = d.dimensions()?;
    let channels = buf.len() / (w * h);
    Some((w as u32, h as u32, rgba(&buf, channels)))
}

fn rgba(buf: &[u8], channels: usize) -> Vec<u8> {
    buf.chunks_exact(channels)
        .flat_map(|p| match channels {
            1 => [p[0], p[0], p[0], 255],
            2 => [p[0], p[0], p[0], p[1]],
            3 => [p[0], p[1], p[2], 255],
            _ => [p[0], p[1], p[2], p[3]],
        })
        .collect()
}

/// The first page of a PDF or SVG document at 72 DPI.
fn first_page(data: &[u8]) -> Option<Raster> {
    let doc = omnidoc::Document::open_bytes(data.to_vec(), omnidoc::OpenOptions::new()).ok()?;
    let p = doc
        .rasterize_page(
            0,
            &omnidoc::RasterOptions {
                dpi: 72.0,
                bundled_fonts: true,
                ..Default::default()
            },
        )
        .ok()?;
    Some((p.width, p.height, p.data))
}

/// The pixels of an output, if it is an image, a PDF or an SVG document;
/// and the bound of the mean difference.
fn pixels_of(data: &[u8]) -> Option<(Raster, f64)> {
    match omnidoc::detect_format(data, "") {
        Format::Png | Format::WebP => decode(data).map(|p| (p, 1.0)),
        Format::Jpeg => decode(data).map(|p| (p, 3.0)),
        Format::Pdf | Format::Svg => first_page(data).map(|p| (p, 1.0)),
        _ => None,
    }
}

/// The bound of [`tile_diff`]. The largest measured is 3.38; the SVG of a
/// PDF with system fonts in place of the bundled ones gives 61.
const TILE_BOUND: f64 = 16.0;

/// The largest mean difference of the channels in a tile of 32 × 32
/// pixels (a local change, such as another glyph shape, that the mean of
/// the page hides).
fn tile_diff(w: u32, h: u32, a: &[u8], b: &[u8]) -> f64 {
    const T: u32 = 32;
    let mut max: f64 = 0.0;
    for ty in (0..h).step_by(T as usize) {
        for tx in (0..w).step_by(T as usize) {
            let (mut sum, mut n) = (0u64, 0u64);
            for y in ty..(ty + T).min(h) {
                let row = (y * w) as usize * 4;
                let (x0, x1) = (row + tx as usize * 4, row + (tx + T).min(w) as usize * 4);
                sum += a[x0..x1]
                    .iter()
                    .zip(&b[x0..x1])
                    .map(|(x, y)| u64::from(x.abs_diff(*y)))
                    .sum::<u64>();
                n += (x1 - x0) as u64;
            }
            max = max.max(sum as f64 / n as f64);
        }
    }
    max
}

thread_local! {
    /// The rasters compared, and the largest mean difference.
    static RASTERS: std::cell::Cell<(usize, f64, f64)> = const { std::cell::Cell::new((0, 0.0, 0.0)) };
}

/// The mean difference of the channels of two images of one size.
fn mean_diff(a: &[u8], b: &[u8]) -> f64 {
    let sum: u64 = a
        .iter()
        .zip(b)
        .map(|(x, y)| u64::from(x.abs_diff(*y)))
        .sum();
    sum as f64 / a.len().max(1) as f64
}

fn flag_value<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let bare = a.trim_start_matches('-');
        if a.starts_with('-') && bare == name {
            return it.next().map(String::as_str);
        }
        if let Some(v) = bare.strip_prefix(name).and_then(|v| v.strip_prefix('=')) {
            if a.starts_with('-') {
                return Some(v);
            }
        }
    }
    None
}

/// The format of an output: `--to` for stdout or an unknown extension,
/// else the extension.
fn hint(args: &[String], path: Option<&str>) -> Format {
    let to = flag_value(args, "to").map_or(Format::Unknown, |t| {
        Format::parse(t).unwrap_or(Format::Unknown)
    });
    match path.map(Format::from_path) {
        Some(Format::Unknown) | None => to,
        Some(f) => f,
    }
}

fn run(bin: &Path, work: &Path, args: &[String], inputs: &BTreeMap<String, Vec<u8>>) -> Run {
    let expanded: Vec<String> = args
        .iter()
        .map(|a| a.replace("$DIR", work.to_str().unwrap()))
        .collect();
    let out = Command::new(bin)
        .args(&expanded)
        .current_dir(work)
        .output()
        .unwrap();
    let mut files = BTreeMap::new();
    collect(work, work, inputs, &mut files);
    for rel in files.keys() {
        let _ = std::fs::remove_file(work.join(rel));
    }
    for entry in std::fs::read_dir(work).unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name().into_string().unwrap();
        let root = |k: &String| k.split('/').next() == Some(name.as_str());
        if !inputs.keys().any(root) {
            let p = entry.path();
            if p.is_dir() {
                std::fs::remove_dir_all(p).unwrap();
            } else {
                std::fs::remove_file(p).unwrap();
            }
        }
    }
    Run {
        code: out.status.code().unwrap_or(-1),
        stdout: out.stdout,
        stderr: String::from_utf8_lossy(&out.stderr).replace(work.to_str().unwrap(), "$DIR"),
        files,
    }
}

fn collect(
    root: &Path,
    dir: &Path,
    inputs: &BTreeMap<String, Vec<u8>>,
    files: &mut BTreeMap<String, Vec<u8>>,
) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let p = entry.unwrap().path();
        if p.is_dir() {
            collect(root, &p, inputs, files);
            continue;
        }
        let rel = p.strip_prefix(root).unwrap().to_str().unwrap().to_string();
        if !inputs.contains_key(&rel) {
            files.insert(rel, std::fs::read(&p).unwrap());
        }
    }
}

/// Equal bytes, or equal summaries; the work directories are "$DIR".
fn same_output(
    hint: Format,
    go: &[u8],
    go_dir: &str,
    rs: &[u8],
    rs_dir: &str,
) -> Result<(), String> {
    if go == rs {
        return Ok(());
    }
    let g = summary(hint, go).replace(go_dir, "$DIR");
    let r = summary(hint, rs).replace(rs_dir, "$DIR");
    if g != r {
        return Err(format!("go:\n{g}\nrust:\n{r}"));
    }
    match (pixels_of(go), pixels_of(rs)) {
        (None, None) => Ok(()),
        (Some(((gw, gh, gp), bound)), Some(((rw, rh, rp), _))) => {
            if (gw, gh) != (rw, rh) {
                return Err(format!("raster go {gw}x{gh} rust {rw}x{rh}"));
            }
            let bound = if gw * gh < 4096 {
                bound.max(3.0)
            } else {
                bound
            };
            let d = mean_diff(&gp, &rp);
            let t = tile_diff(gw, gh, &gp, &rp);
            RASTERS.with(|r| {
                let (n, max, tmax) = r.get();
                r.set((n + 1, max.max(d), tmax.max(t)));
            });
            if std::env::var_os("CLI_TILES").is_some() {
                eprintln!("TILE {t:.2} mean {d:.3} {gw}x{gh}");
            }
            if d > bound {
                return Err(format!(
                    "raster {gw}x{gh}: mean difference {d:.2} > {bound}"
                ));
            }
            if t > TILE_BOUND {
                return Err(format!(
                    "raster {gw}x{gh}: mean difference {t:.2} in a tile > {TILE_BOUND}"
                ));
            }
            Ok(())
        }
        (g, r) => Err(format!("pixels: go {} rust {}", g.is_some(), r.is_some())),
    }
}

#[test]
fn cli_matches_go() {
    let Some(dir) = std::env::var_os("OMNIDOC_RECORD_DIR") else {
        eprintln!("OMNIDOC_RECORD_DIR is not set; skipped");
        return;
    };
    let data = std::fs::read(PathBuf::from(dir).join("cli.bin")).expect("cli.bin");
    let mut r = Reader(&data);
    let go_dir = r.string();
    let mut inputs = BTreeMap::new();
    for _ in 0..r.u32() {
        let name = r.string();
        inputs.insert(name, r.bytes().to_vec());
    }
    let work = std::env::temp_dir().join(format!("omnidoc-cli-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(&work).unwrap();
    // The canonical path: the stderr of the command names it so.
    let work = work.canonicalize().unwrap();
    for (name, data) in &inputs {
        let p = work.join(name);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, data).unwrap();
    }
    let rs_dir = work.to_str().unwrap().to_string();
    let bin = Path::new(env!("CARGO_BIN_EXE_omnidoc"));

    let (mut runs, mut differ) = (0, 0);
    let mut rules: BTreeMap<&str, usize> = BTreeMap::new();
    let n = r.u32();
    for _ in 0..n {
        let args: Vec<String> = (0..r.u32()).map(|_| r.string()).collect();
        let code = r.u32() as i32;
        let stdout = r.bytes().to_vec();
        let mut stderr = r.string();
        let mut files = BTreeMap::new();
        for _ in 0..r.u32() {
            let name = r.string();
            files.insert(name, r.bytes().to_vec());
        }
        let go = Run {
            code,
            stdout,
            stderr: stderr.clone(),
            files,
        };
        runs += 1;
        let rs = run(bin, &work, &args, &inputs);

        let http = args
            .iter()
            .any(|a| a.starts_with("http://") || a.starts_with("https://"));
        if http && go.stderr.contains(": Get \"") {
            *rules.entry("transport-text").or_default() += 1;
            let prefix = |t: &str| {
                let at = t.find(": fetch ")? + 2;
                Some(t[..at + t[at..].find(": ")? + 2].to_string())
            };
            let same = rs.code == go.code
                && rs.files.is_empty()
                && prefix(&go.stderr).is_some()
                && prefix(&go.stderr) == prefix(&rs.stderr);
            if !same {
                differ += 1;
                eprintln!("DIFF {args:?}: transport-text:\n{}", rs.stderr);
            }
            continue;
        }
        let crop_size = flag_value(&args, "crop-size").unwrap_or_default();
        if go.code == 0 && (crop_size.starts_with('x') || crop_size.contains("xx")) {
            *rules.entry("crop-size-strict").or_default() += 1;
            let want = format!(
                "omnidoc: --crop-size {}: want WxH, e.g. 720x720\n",
                omnidoc_gostd::quote(crop_size)
            );
            if rs.code != 1 || rs.stderr != want || !rs.files.is_empty() {
                differ += 1;
                eprintln!("DIFF {args:?}: crop-size-strict:\n{}", rs.stderr);
            }
            continue;
        }
        let lost = |line: &str| {
            line.strip_prefix("omnidoc: css layout: load image \"")
                .and_then(|rest| rest.split_once('"'))
                .is_some_and(|(name, rest)| {
                    inputs.contains_key(name)
                        && rest.starts_with(" failed: ")
                        && rest.ends_with("resource not found")
                })
        };
        if stderr.lines().any(lost) {
            *rules.entry("dir-relative-base").or_default() += 1;
            stderr = stderr
                .lines()
                .filter(|l| !lost(l))
                .map(|l| format!("{l}\n"))
                .collect();
        }
        if stderr.contains("pure-Go document toolkit") {
            *rules.entry("usage-banner").or_default() += 1;
            stderr = stderr.replace("pure-Go document toolkit", "pure-Rust document toolkit");
        }

        let mut problems = Vec::new();
        if go.code != rs.code {
            problems.push(format!("exit go {} rust {}", go.code, rs.code));
        }
        if stderr != rs.stderr {
            problems.push(format!(
                "stderr:\n  go   {:?}\n  rust {:?}",
                stderr, rs.stderr
            ));
        }
        let plain = (hint(&args, None) == Format::Text
            || args
                .iter()
                .any(|a| a.starts_with("-plain") || a.starts_with("--plain")))
            && args.iter().any(|a| {
                inputs
                    .get(a)
                    .is_some_and(|d| d.windows(6).any(|w| w == b"<table" || w == b"<img s"))
            });
        let mut plain_skipped = false;
        let mut compare = |what: &str, h: Format, g: &[u8], r: &[u8]| {
            if let Err(e) = same_output(h, g, &go_dir, r, &rs_dir) {
                if plain && matches!(h, Format::Text | Format::Markdown | Format::Unknown) {
                    plain_skipped = true;
                    return;
                }
                problems.push(format!("{what}: {e}"));
            }
        };
        compare("stdout", hint(&args, None), &go.stdout, &rs.stdout);
        let mut go = go;
        if go.files.keys().any(|k| k.contains("%!s(MISSING)")) {
            *rules.entry("output-pattern").or_default() += 1;
            go.files = go
                .files
                .into_iter()
                .map(|(k, v)| (k.replace("%!s(MISSING)", "%s"), v))
                .collect();
        }
        let go_names: Vec<&String> = go.files.keys().collect();
        let rs_names: Vec<&String> = rs.files.keys().collect();
        if go_names != rs_names {
            problems.push(format!("files: go {go_names:?} rust {rs_names:?}"));
        } else {
            for (name, g) in &go.files {
                compare(name, hint(&args, Some(name)), g, &rs.files[name]);
            }
        }
        if plain_skipped {
            *rules.entry("plain-text").or_default() += 1;
        }
        if !problems.is_empty() {
            differ += 1;
            eprintln!("DIFF {args:?}:\n{}", problems.join("\n"));
        }
    }
    let _ = std::fs::remove_dir_all(&work);
    let (rasters, max, tile) = RASTERS.with(std::cell::Cell::get);
    eprintln!(
        "cli: {runs} runs, {differ} differ, rules {rules:?}; {rasters} rasters compared, largest mean difference {max:.2}, in a tile {tile:.2}"
    );
    assert_eq!(differ, 0);
}
