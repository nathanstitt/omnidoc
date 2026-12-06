//! Snapshot tests over the document corpus in `testdata/`.
//!
//! For each input file the test records, in `testdata/snapshots/<input>/`:
//! - `p<N>.png`: pages 1 to 3, rasterized at 72 dpi and at most 256 px
//!   wide;
//! - `out.md` and `out.txt`: the Markdown and text writers, for formats
//!   that have structure;
//! - `log.txt`: the degradation log (the `tracing` events) of the open,
//!   the rasters and the writers;
//! - `error.txt`: the error, when the file does not open.
//!
//! Texts must be equal. A raster may differ by the noise of the floating
//! point between targets: a channel difference above `CHANNEL_TOLERANCE`
//! is allowed on at most `PIXEL_FRACTION` of the pixels, and no channel may
//! differ by more than `MAX_CHANNEL_DIFF`. Noise between targets is small;
//! a real change (an edge that moves, a border that shows) is large, and on
//! a tall page it can stay below `PIXEL_FRACTION`.
//!
//! A change that is not meant to change output leaves all snapshots equal.
//! A fix changes the snapshots of its own inputs. To write the snapshots
//! again, run with `OMNIDOC_UPDATE_SNAPSHOTS=1` and review the diff.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use omnidoc::{ConvertOptions, Document, Format, OpenOptions, RasterOptions};

const PAGES: usize = 3;
const MAX_WIDTH_PX: u32 = 256;
const CHANNEL_TOLERANCE: u8 = 4;
const PIXEL_FRACTION: f64 = 0.002;
const MAX_CHANNEL_DIFF: u8 = 64;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn update() -> bool {
    std::env::var_os("OMNIDOC_UPDATE_SNAPSHOTS").is_some()
}

/// The input files of the corpus, as paths relative to `testdata/`.
fn inputs(dir: &Path, rel: &Path, out: &mut Vec<PathBuf>) {
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    entries.sort();
    for path in entries {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let rel = rel.join(&name);
        if path.is_dir() {
            // `wpt/` holds reftests, which `tests/wpt.rs` runs.
            if name != "snapshots" && name != "wpt" {
                inputs(&path, &rel, out);
            }
            continue;
        }
        let skip = name.starts_with("README") || name.starts_with("LICENSE");
        if !skip && Format::from_path(&name) != Format::Unknown {
            out.push(rel);
        }
    }
}

fn has_structure(format: Format) -> bool {
    !matches!(
        format,
        Format::Png | Format::Jpeg | Format::WebP | Format::Heic | Format::Svg
    )
}

/// The outputs of one input, by snapshot file name. The log is each
/// message of the `tracing` events on this thread, one to a line, with the
/// input path as `<input>`.
fn record(input: &Path, display: &str) -> Vec<(String, Vec<u8>)> {
    let ((mut out, opened), log) = omnidoc_testlog::messages(|| outputs(input, display));
    let log: String = log
        .iter()
        .map(|m| format!("{}\n", m.replace(display, "<input>")))
        .collect();
    if opened && !log.is_empty() {
        out.push(("log.txt".into(), log.into_bytes()));
    }
    out
}

/// The outputs of one input, and whether it opened.
fn outputs(input: &Path, display: &str) -> (Vec<(String, Vec<u8>)>, bool) {
    let mut out = Vec::new();
    let opts = OpenOptions::new().bundled_fonts();
    let doc = match Document::open(&input.to_string_lossy(), opts) {
        Ok(doc) => doc,
        Err(e) => {
            let text = e.to_string().replace(display, "<input>");
            out.push(("error.txt".into(), text.into_bytes()));
            return (out, false);
        }
    };
    let raster = RasterOptions {
        dpi: Some(72.0),
        max_width_px: std::num::NonZeroU32::new(MAX_WIDTH_PX),
        bundled_fonts: true,
        workers: std::num::NonZeroUsize::new(1),
        ..Default::default()
    };
    for i in 0..doc.page_count().min(PAGES) {
        let png = match doc.rasterize_page(i, &raster) {
            Ok(p) => encode_png(&p),
            Err(e) => format!("error: {e}").into_bytes(),
        };
        out.push((format!("p{}.png", i + 1), png));
    }
    let format = Format::from_path(&input.to_string_lossy());
    if has_structure(format) {
        let conv = ConvertOptions {
            bundled_fonts: true,
            ..Default::default()
        };
        for (to, name) in [(Format::Markdown, "out.md"), (Format::Text, "out.txt")] {
            let mut buf = Vec::new();
            if let Err(e) = doc.write(&mut buf, to, &conv) {
                buf = format!("error: {e}").into_bytes();
            }
            out.push((name.into(), buf));
        }
    }
    (out, true)
}

fn encode_png(p: &omnidoc::Pixmap) -> Vec<u8> {
    let mut buf = Vec::new();
    let mut enc = png::Encoder::new(&mut buf, p.width, p.height);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut w = enc.write_header().unwrap();
    w.write_image_data(&p.data).unwrap();
    w.finish().unwrap();
    buf
}

fn decode_png(data: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let mut dec = png::Decoder::new(std::io::Cursor::new(data));
    dec.set_transformations(png::Transformations::EXPAND);
    let mut r = dec.read_info().ok()?;
    let mut buf = vec![0; r.output_buffer_size()?];
    let info = r.next_frame(&mut buf).ok()?;
    if info.color_type != png::ColorType::Rgba {
        return None;
    }
    buf.truncate(info.buffer_size());
    Some((info.width, info.height, buf))
}

/// `None` if the two are equal within the tolerance, else the reason.
fn compare(name: &str, want: &[u8], got: &[u8]) -> Option<String> {
    if want == got {
        return None;
    }
    if !name.ends_with(".png") {
        return Some("text differs".into());
    }
    let (Some(w), Some(g)) = (decode_png(want), decode_png(got)) else {
        return Some("not a PNG".into());
    };
    if (w.0, w.1) != (g.0, g.1) {
        return Some(format!("size {}x{} != {}x{}", g.0, g.1, w.0, w.1));
    }
    let mut differ = 0usize;
    let mut largest = 0u8;
    for (a, b) in w.2.chunks_exact(4).zip(g.2.chunks_exact(4)) {
        let d = a
            .iter()
            .zip(b)
            .map(|(x, y)| x.abs_diff(*y))
            .max()
            .unwrap_or(0);
        largest = largest.max(d);
        if d > CHANNEL_TOLERANCE {
            differ += 1;
        }
    }
    let pixels = (w.0 as usize * w.1 as usize).max(1);
    let fraction = differ as f64 / pixels as f64;
    if largest > MAX_CHANNEL_DIFF {
        return Some(format!(
            "{differ} of {pixels} pixels differ, by up to {largest} (limit {MAX_CHANNEL_DIFF})"
        ));
    }
    (fraction > PIXEL_FRACTION).then(|| format!("{differ} of {pixels} pixels differ"))
}

/// Compares (or writes) the snapshots of one input; the failures.
fn check(rel: &Path) -> Vec<String> {
    let root = root();
    let input = root.join("testdata").join(rel);
    let dir = root.join("testdata/snapshots").join(rel);
    let display = input.to_string_lossy().into_owned();
    let got = match std::panic::catch_unwind(|| record(&input, &display)) {
        Ok(got) => got,
        Err(_) => vec![("panic.txt".into(), b"panic".to_vec())],
    };
    let mut failures = Vec::new();
    let mut names: Vec<String> = match std::fs::read_dir(&dir) {
        Ok(entries) => entries
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect(),
        Err(_) => Vec::new(),
    };
    if update() {
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for (name, data) in &got {
            std::fs::write(dir.join(name), data).unwrap();
        }
        return failures;
    }
    for (name, data) in &got {
        names.retain(|n| n != name);
        match std::fs::read(dir.join(name)) {
            Ok(want) => {
                if let Some(why) = compare(name, &want, data) {
                    failures.push(format!("{}/{name}: {why}", rel.display()));
                }
            }
            Err(_) => failures.push(format!("{}/{name}: no snapshot", rel.display())),
        }
    }
    for name in names {
        failures.push(format!("{}/{name}: not made any more", rel.display()));
    }
    failures
}

#[test]
fn corpus_snapshots() {
    let mut files = Vec::new();
    inputs(&root().join("testdata"), Path::new(""), &mut files);
    assert!(files.len() > 100, "corpus not found: {} files", files.len());
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    let next = Mutex::new(0usize);
    let failures = Mutex::new(Vec::new());
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| loop {
                let i = {
                    let mut n = next.lock().unwrap();
                    *n += 1;
                    *n - 1
                };
                let Some(rel) = files.get(i) else { break };
                let f = check(rel);
                failures.lock().unwrap().extend(f);
            });
        }
    });
    let mut failures = failures.into_inner().unwrap();
    failures.sort();
    assert!(
        failures.is_empty(),
        "{} snapshot failures (OMNIDOC_UPDATE_SNAPSHOTS=1 writes them again):\n{}",
        failures.len(),
        failures.join("\n")
    );
}
