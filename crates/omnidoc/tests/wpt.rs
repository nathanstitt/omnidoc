//! Reftests from the Web Platform Tests (`testdata/wpt/`, 3-Clause BSD).
//!
//! Each line of `testdata/wpt/tests.txt` names a test page and its
//! reference page. Both are laid out with an 800 px viewport (or as pages
//! with print media, for a test whose name has `-print`), and their rasters
//! must be equal: a channel may differ by `CHANNEL_TOLERANCE`, or by the
//! limits of a `<meta name="fuzzy">` of the test.
//!
//! Many tests use features that omnidoc does not support yet. They are in
//! `testdata/wpt/expected-fail.txt`. The test fails when a test that passed
//! fails (a regression), and when a test in that list passes (the list is
//! stale). To write the list again, run with `OMNIDOC_UPDATE_WPT=1` and
//! review the diff.

use std::path::{Component, Path, PathBuf};
use std::sync::mpsc;
use std::sync::Arc;
use std::time::Duration;

use omnidoc::{Document, OpenOptions, Pixmap, RasterOptions};
use omnidoc_resource::{LoadError, Resource, ResourceLoader};

const VIEWPORT_PX: f64 = 800.0;
const VIEWPORT_HEIGHT_PX: u32 = 600;
const CHANNEL_TOLERANCE: u8 = 2;
const MAX_PRINT_PAGES: usize = 10;
const TIMEOUT: Duration = Duration::from_secs(20);

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/wpt")
}

/// Files below the WPT root: `/x` is from the root, other references are
/// from the folder of the page. A reference cannot leave the root.
struct WptLoader {
    root: PathBuf,
    dir: PathBuf,
}

impl ResourceLoader for WptLoader {
    fn load(&self, reference: &str) -> Result<Resource, LoadError> {
        let not_found = || LoadError::NotFound(reference.to_string());
        let path = reference.split(['?', '#']).next().unwrap_or_default();
        if path.is_empty() || path.contains("://") || path.starts_with("data:") {
            return Err(not_found());
        }
        let joined = match path.strip_prefix('/') {
            Some(rest) => self.root.join(rest),
            None => self.dir.join(path),
        };
        let mut full = PathBuf::new();
        for c in joined.components() {
            match c {
                Component::ParentDir => {
                    full.pop();
                }
                Component::CurDir => {}
                c => full.push(c),
            }
        }
        if !full.starts_with(&self.root) {
            return Err(not_found());
        }
        let data = std::fs::read(&full).map_err(|_| not_found())?;
        let content_type = match full.extension().and_then(|e| e.to_str()) {
            Some("css") => "text/css",
            Some("html" | "htm" | "xht" | "xhtml") => "text/html",
            Some("svg") => "image/svg+xml",
            _ => "",
        };
        Ok(Resource {
            data,
            content_type: content_type.to_string(),
        })
    }
}

/// The pages of one page as rasters at 1 px per CSS px.
fn render(rel: &str, print: bool) -> Result<Vec<Pixmap>, String> {
    let root = root().canonicalize().map_err(|e| e.to_string())?;
    let path = root.join(rel);
    let data = std::fs::read(&path).map_err(|e| e.to_string())?;
    let loader = WptLoader {
        root: root.clone(),
        dir: path.parent().unwrap().to_path_buf(),
    };
    let mut opts = OpenOptions::new()
        .bundled_fonts()
        .resource_loader(Arc::new(loader));
    opts = if print {
        opts.print_media().default_paged()
    } else {
        opts.viewport_width(VIEWPORT_PX)
    };
    let doc = Document::open_html_bytes(&data, opts).map_err(|e| e.to_string())?;
    let raster = RasterOptions {
        dpi: Some(72.0),
        bundled_fonts: true,
        workers: std::num::NonZeroUsize::new(1),
        ..Default::default()
    };
    let pages = if print {
        doc.page_count().min(MAX_PRINT_PAGES)
    } else {
        1
    };
    (0..pages)
        .map(|i| doc.rasterize_page(i, &raster).map_err(|e| e.to_string()))
        .collect()
}

/// The pixel at (x, y), or opaque white outside the image.
fn pixel(p: &Pixmap, x: u32, y: u32) -> [u8; 4] {
    if x >= p.width || y >= p.height {
        return [255; 4];
    }
    let i = ((y * p.width + x) * 4) as usize;
    [p.data[i], p.data[i + 1], p.data[i + 2], p.data[i + 3]]
}

/// The limits of `<meta name="fuzzy" content="…">`: the largest channel
/// difference and the largest count of pixels that differ.
fn fuzzy(test: &str) -> (u8, usize) {
    let lower = test.to_ascii_lowercase();
    let Some(i) = lower
        .find("name=\"fuzzy\"")
        .or_else(|| lower.find("name=fuzzy"))
    else {
        return (CHANNEL_TOLERANCE, 0);
    };
    let Some(c) = lower[i..].find("content=").map(|c| i + c + 8) else {
        return (CHANNEL_TOLERANCE, 0);
    };
    let value: String = lower[c..]
        .trim_start_matches(['"', '\''])
        .chars()
        .take_while(|ch| *ch != '"' && *ch != '\'' && *ch != '>')
        .collect();
    // The last `:` separates an optional reference name.
    let value = value.rsplit(':').next().unwrap_or_default();
    let upper = |part: &str| -> Option<usize> {
        let range = part.rsplit('=').next()?.trim();
        range.rsplit('-').next()?.trim().parse().ok()
    };
    let mut parts = value.split(';');
    let diff = parts.next().and_then(upper).unwrap_or(0);
    let pixels = parts.next().and_then(upper).unwrap_or(0);
    (
        u8::try_from(diff).unwrap_or(u8::MAX).max(CHANNEL_TOLERANCE),
        pixels,
    )
}

/// True if each page is one colour (white, or empty).
fn blank(pages: &[Pixmap]) -> bool {
    pages.iter().all(|p| {
        p.data
            .chunks_exact(4)
            .all(|px| px == [255, 255, 255, 255] || px[3] == 0)
    })
}

/// `None` if the two renders match, else the reason.
fn compare(
    test: &[Pixmap],
    reference: &[Pixmap],
    print: bool,
    limits: (u8, usize),
) -> Option<String> {
    if test.len() != reference.len() {
        return Some(format!(
            "{} pages, reference {}",
            test.len(),
            reference.len()
        ));
    }
    let mut differ = 0;
    for (t, r) in test.iter().zip(reference) {
        let (w, h) = if print {
            (t.width.max(r.width), t.height.max(r.height))
        } else {
            (VIEWPORT_PX as u32, VIEWPORT_HEIGHT_PX)
        };
        for y in 0..h {
            for x in 0..w {
                let (a, b) = (pixel(t, x, y), pixel(r, x, y));
                if a.iter().zip(b).any(|(p, q)| p.abs_diff(q) > limits.0) {
                    differ += 1;
                }
            }
        }
    }
    (differ > limits.1).then(|| format!("{differ} pixels differ"))
}

/// The result of one reftest: `None` for a pass, else the reason.
fn run(test: &str, reference: &str) -> Option<String> {
    let print = test.contains("-print");
    let source = std::fs::read_to_string(root().join(test)).unwrap_or_default();
    let limits = fuzzy(&source);
    let (t, r) = (test.to_string(), reference.to_string());
    let (tx, rx) = mpsc::channel();
    // A thread for each test, so that one that does not end is reported
    // and does not stop the run.
    std::thread::spawn(move || {
        let result = std::panic::catch_unwind(|| {
            let a = render(&t, print).map_err(|e| format!("test: {e}"))?;
            let b = render(&r, print).map_err(|e| format!("reference: {e}"))?;
            Ok::<_, String>((a, b))
        });
        let _ = tx.send(result);
    });
    match rx.recv_timeout(TIMEOUT) {
        // Two blank renders are equal also when nothing loaded or laid
        // out, so they prove nothing.
        Ok(Ok(Ok((a, b)))) if blank(&a) && blank(&b) => Some("blank".into()),
        Ok(Ok(Ok((a, b)))) => compare(&a, &b, print, limits),
        Ok(Ok(Err(e))) => Some(e),
        Ok(Err(_)) => Some("panic".into()),
        Err(_) => Some("timeout".into()),
    }
}

#[test]
fn wpt_reftests() {
    let root = root();
    let list = std::fs::read_to_string(root.join("tests.txt")).unwrap();
    let pairs: Vec<(String, String)> = list
        .lines()
        .filter_map(|l| l.split_once(' '))
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect();
    assert!(pairs.len() > 100, "WPT list not found");
    let expected_path = root.join("expected-fail.txt");
    let expected: std::collections::BTreeSet<String> = std::fs::read_to_string(&expected_path)
        .unwrap_or_default()
        .lines()
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| l.split_whitespace().next().unwrap_or_default().to_string())
        .collect();

    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    let next = std::sync::Mutex::new(0usize);
    let failed = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| loop {
                let i = {
                    let mut n = next.lock().unwrap();
                    *n += 1;
                    *n - 1
                };
                let Some((test, reference)) = pairs.get(i) else {
                    break;
                };
                if let Some(why) = run(test, reference) {
                    failed.lock().unwrap().push((test.clone(), why));
                }
            });
        }
    });
    let mut failed = failed.into_inner().unwrap();
    failed.sort();

    if std::env::var_os("OMNIDOC_UPDATE_WPT").is_some() {
        let mut text = String::from(
            "# WPT reftests that fail now, with the reason. Written by OMNIDOC_UPDATE_WPT=1.\n",
        );
        for (test, why) in &failed {
            text.push_str(&format!("{test} {why}\n"));
        }
        std::fs::write(&expected_path, text).unwrap();
        eprintln!(
            "{} of {} reftests pass",
            pairs.len() - failed.len(),
            pairs.len()
        );
        return;
    }
    let regressions: Vec<String> = failed
        .iter()
        .filter(|(t, _)| !expected.contains(t))
        .map(|(t, why)| format!("{t}: {why}"))
        .collect();
    let failed_names: std::collections::BTreeSet<&String> = failed.iter().map(|(t, _)| t).collect();
    let fixed: Vec<&String> = expected
        .iter()
        .filter(|t| !failed_names.contains(t))
        .collect();
    assert!(
        regressions.is_empty() && fixed.is_empty(),
        "{} reftests now fail:\n{}\n{} reftests in expected-fail.txt now pass (OMNIDOC_UPDATE_WPT=1 writes the list again):\n{}",
        regressions.len(),
        regressions.join("\n"),
        fixed.len(),
        fixed.iter().map(|s| s.as_str()).collect::<Vec<_>>().join("\n")
    );
}
