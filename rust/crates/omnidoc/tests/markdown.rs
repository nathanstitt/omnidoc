//! Differential test of the Markdown frontend against Go. Go
//! `pkg/omnidoc/portmarkdown_test.go` records the HTML of goldmark for the
//! CommonMark spec examples, the GFM extension examples, nesting cases and
//! the Markdown files of the repository, and for some of them the pages and
//! two rasters:
//!
//!     OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/omnidoc -run TestRecordMarkdown
//!     OMNIDOC_RECORD_DIR=/abs/dir cargo test --release -p omnidoc --test markdown -- --nocapture
//!
//! The Rust frontend uses `comrak`, not goldmark, so the HTML text can
//! differ. The HTML is compared after one rule, which gives the same HTML
//! tree: comrak writes void elements in the XHTML form (`<hr />`,
//! `<img … />`) and the task-list checkbox with its attributes in another
//! order. The remaining HTML differences are reported by name (see
//! `PORTING.md`); the errors (the nesting limit) and the open results must be
//! equal, and the rasters are compared by the mean channel difference: 3 or
//! less, and 6 or less for a raster under 4096 pixels (as in
//! `tests/frontends.rs`: a tall page that fits 200 pixels is drawn at about
//! 1/40, where a glyph is less than a pixel and the antialiasing differs
//! most).
//!
//! Rule "fused multiply-add" (counted; see `omnidoc-layout-css`
//! `tests/layouts.rs`): `testdata/fonts/PROVENANCE.md` has a table column
//! that Go on arm64 computes with a fused multiply-add, so one header wraps
//! in Rust and the page is one line taller.

use std::fmt::Write;

/// The cases whose HTML differs from goldmark, each with the reason (see
/// `PORTING.md`, "Markdown"). The test fails when another case differs, or
/// when one of these no longer differs.
const HTML_DIFFERENCES: [(&str, &str); 8] = [
    (
        "spec/226 Paragraphs",
        "goldmark keeps the spaces before a hard break",
    ),
    (
        "spec/635 Hard line breaks",
        "goldmark keeps the spaces before a hard break",
    ),
    (
        "spec/602 Autolinks",
        "comrak finds a www autolink inside `<…>`",
    ),
    (
        "table/13",
        "goldmark reads a `--` line as a table delimiter row",
    ),
    ("linkify/11", "comrak writes `'` in an href as `&#x27;`"),
    (
        "pkg/internal/webp/testdata/README.md",
        "goldmark links an e-mail address in another span",
    ),
    ("nesting/at-cap", "comrak stops nesting at 100 levels"),
    (
        "invalid-utf8",
        "comrak reads U+FFFD for invalid UTF-8; goldmark keeps the bytes",
    ),
];

use omnidoc::differential::markdown_to_html;
use omnidoc::{Document, Format, OpenOptions, Pixmap, RasterOptions};
use omnidoc_gostd::{format_g, quote};

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn u32(&mut self) -> u32 {
        let (n, tail) = self.0.split_at(4);
        self.0 = tail;
        u32::from_le_bytes(n.try_into().unwrap())
    }
    fn bytes(&mut self) -> &'a [u8] {
        let n = self.u32() as usize;
        let (head, tail) = self.0.split_at(n);
        self.0 = tail;
        head
    }
    fn text(&mut self) -> String {
        String::from_utf8(self.bytes().to_vec()).unwrap()
    }
}

fn open(src: &[u8]) -> (String, Vec<Pixmap>) {
    let mut tr = String::new();
    let mut rasters = Vec::new();
    let doc = match Document::open_bytes_as(Format::Markdown, src.to_vec(), OpenOptions::new()) {
        Ok(d) => d,
        Err(e) => {
            let _ = writeln!(tr, "open: {e}");
            return (tr, rasters);
        }
    };
    let n = doc.page_count();
    let _ = writeln!(tr, "format {}, {n} pages", quote(doc.format().as_str()));
    for i in 0..n.min(2) {
        let (w, h) = doc.page_size(i).unwrap_or((0.0, 0.0));
        let _ = writeln!(tr, "page {i} size {} x {}", format_g(w), format_g(h));
    }
    let fit = RasterOptions {
        max_width_px: 200,
        max_height_px: 200,
        ..Default::default()
    };
    let dpi = RasterOptions {
        dpi: 30.0,
        ..Default::default()
    };
    for ro in [fit, dpi] {
        match doc.rasterize_page(0, &ro) {
            Ok(p) => {
                let _ = writeln!(tr, "raster {}x{}", p.width, p.height);
                rasters.push(p);
            }
            Err(e) => {
                let _ = writeln!(tr, "raster: {e}");
            }
        }
    }
    (tr, rasters)
}

/// The comrak HTML in the goldmark syntax: `<hr>` for `<hr />`, and the
/// checkbox attributes in the goldmark order.
fn normalize(html: &[u8]) -> Vec<u8> {
    String::from_utf8_lossy(html)
        .replace(" />", ">")
        .replace(
            "<input type=\"checkbox\" checked=\"\" disabled=\"\">",
            "<input checked=\"\" disabled=\"\" type=\"checkbox\">",
        )
        .replace(
            "<input type=\"checkbox\" disabled=\"\">",
            "<input disabled=\"\" type=\"checkbox\">",
        )
        .into_bytes()
}

/// The text after `<body>`, for the report.
fn body(html: &[u8]) -> String {
    let text = String::from_utf8_lossy(html);
    text.split_once("<body>\n")
        .map_or(text.to_string(), |(_, b)| b.to_string())
}

fn mean_difference(a: &[u8], b: &[u8]) -> f64 {
    let sum: u64 = a
        .iter()
        .zip(b)
        .map(|(x, y)| u64::from(x.abs_diff(*y)))
        .sum();
    sum as f64 / a.len().max(1) as f64
}

#[test]
fn markdown() {
    let Ok(dir) = std::env::var("OMNIDOC_RECORD_DIR") else {
        return;
    };
    let data = std::fs::read(format!("{dir}/markdown-cases.bin")).expect("markdown-cases.bin");
    let mut r = Reader(&data);
    let n = r.u32();
    let (mut html_same, mut html_syntax, mut html_differ, mut error_differ) = (0, 0, 0, 0);
    let mut unlisted = Vec::new();
    let (mut opened, mut open_differ, mut compared, mut fused) = (0, 0, 0, 0);
    let mut means = Vec::new();
    let show = std::env::var("SHOW").is_ok();
    for _ in 0..n {
        let name = r.text();
        let src = r.bytes();
        let want_html = r.bytes();
        let want = r.text();
        let want_rasters: Vec<(u32, u32, &[u8])> = (0..r.u32())
            .map(|_| {
                let (w, h) = (r.u32(), r.u32());
                (w, h, r.bytes())
            })
            .collect();
        let got_html = match markdown_to_html(src) {
            Ok(h) => h,
            Err(e) => format!("error: {e}").into_bytes(),
        };
        let want_error = want_html.starts_with(b"error: ");
        if want_error || got_html.starts_with(b"error: ") {
            if got_html != want_html {
                error_differ += 1;
                eprintln!(
                    "{name}: error\n  got  {}\n  want {}",
                    String::from_utf8_lossy(&got_html),
                    String::from_utf8_lossy(want_html)
                );
            }
        } else if got_html == want_html {
            html_same += 1;
        } else if normalize(&got_html) == want_html {
            html_syntax += 1;
        } else {
            html_differ += 1;
            if HTML_DIFFERENCES.iter().all(|(n, _)| *n != name) {
                unlisted.push(name.clone());
            }
            eprintln!("{name}: HTML differs");
            if show {
                eprintln!(
                    "--- {name}\n{}\n--- got\n{}\n--- want\n{}",
                    String::from_utf8_lossy(src),
                    body(&normalize(&got_html)),
                    body(want_html)
                );
            }
        }
        if want.is_empty() {
            continue;
        }
        opened += 1;
        let (got, rasters) = open(src);
        if name == "testdata/fonts/PROVENANCE.md" && got != want {
            fused += 1;
            continue;
        }
        // The page count can differ when the HTML differs; the rest of the
        // transcript is then not comparable.
        if got != want {
            open_differ += 1;
            eprintln!(
                "{name}: open\n  got  {}\n  want {}",
                got.replace('\n', " | "),
                want.replace('\n', " | ")
            );
            continue;
        }
        for (k, (p, (w, h, pix))) in rasters.iter().zip(&want_rasters).enumerate() {
            assert_eq!((p.width, p.height), (*w, *h), "{name}");
            compared += 1;
            let bound = if p.width * p.height < 4096 { 6.0 } else { 3.0 };
            means.push((
                mean_difference(&p.data, pix),
                bound,
                format!("{name} raster {k}"),
            ));
        }
    }
    means.sort_by(|a, b| b.0.total_cmp(&a.0));
    let over: Vec<_> = means.iter().filter(|m| m.0 > m.1).collect();
    for (d, bound, name) in &over {
        eprintln!("{name}: mean difference {d:.2} over {bound}");
    }
    for (d, _, name) in means.iter().take(5) {
        eprintln!("  worst: {name}: {d:.2}");
    }
    eprintln!(
        "markdown: {n} cases; HTML equal {html_same}, equal by the syntax rule {html_syntax}, differs {html_differ}, error differences {error_differ}; {opened} opened, {open_differ} transcript differences; {compared} rasters, {} over the bound (worst {:.2}); rule fused multiply-add: {fused} documents",
        over.len(),
        means.first().map_or(0.0, |m| m.0)
    );
    assert_eq!(
        error_differ + open_differ + over.len(),
        0,
        "the Markdown frontend differs from Go"
    );
    assert!(
        unlisted.is_empty(),
        "the HTML of {unlisted:?} differs from goldmark"
    );
    assert_eq!(
        html_differ,
        HTML_DIFFERENCES.len(),
        "a listed HTML difference is gone"
    );
    assert_eq!(
        fused, 1,
        "the fused multiply-add rule matched {fused} documents, not 1"
    );
}
