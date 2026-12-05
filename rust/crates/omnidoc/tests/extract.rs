//! The structure extraction of a PDF against Go: `TestRecordExtract`
//! (`pkg/omnidoc/portextract_test.go`) records, for each PDF, the box tree
//! of `extract.Lower` as text and the log lines. The PDFs are the external
//! test files, the content test files, crafted HTML documents and the
//! documents of the structure writers, written as PDFs by Go.
//!
//! The trees are compared line by line. An `<img>` is compared by the
//! pixels of its `data:` URI, because the PNG and JPEG encoders of Go and
//! Rust do not make the same bytes: the sizes must be the same, and the
//! pixels must agree (luma for a JPEG, as in `PARITY-CONTRACT.md`). The log
//! lines are compared in order.
//!
//! The recording also has the outputs of the structure writers for each
//! PDF that Go can open (`Document` with a PDF input): the Markdown, the
//! plain text, an HTML fragment, the CSV and the names of the DOCX parts,
//! with their log lines. They are compared as text, with each `data:` URI
//! replaced by a mark (the images are compared in the tree). They are not
//! compared for a document under the rule `extract-line-grouping`. The
//! plain text of a document with a table or an image is not compared (the
//! rule `plain-text` of `write.rs`).
//!
//! Named rules:
//!
//! - `extract-line-grouping`: Go sorts the glyphs of a page with a
//!   comparison that treats two baselines within the line tolerance as
//!   equal. That is not an order, so near lines are mixed ("TA sinhgle
//!   deocumRent" for a heading over a line of smaller text). And a glyph
//!   joins a line when its baseline is near enough for the size of the
//!   glyph before it, so a small glyph after a large one cuts the line.
//!   Rust sorts by baseline and then x, and a glyph joins the line when
//!   its baseline is within the tolerance of the largest size of the line.
//!   Rust also extracts each document with the grouping of Go (a port of
//!   Go `sort.SliceStable`); that result must be the same as Go, and a
//!   document whose two Rust results differ counts under this rule.
//! - `extract-grid-limit`: Go makes a table of any ruling grid, and keeps a
//!   list for each cell; Rust refuses a grid of more than 100 000 cells,
//!   which a small file can make. `raw/big-grid` has a grid of 329 × 329:
//!   Go makes the table, and Rust logs the limit and makes no table.
//! - `deflate-text`: the text of a corrupt deflate stream, which is not
//!   the same (Go `flate: corrupt input before offset N`, Rust `corrupt
//!   deflate stream (...)`; see the filter notes in `PORTING.md`).
//! - `jpeg-decode`: an image of a PDF with JPEG data is compared by luma
//!   (mean difference 3 at most), as in `PARITY-CONTRACT.md`.
//!
//! - `extract-image-encoding`: an opaque image is a JPEG when the JPEG is
//!   less than half the size of the PNG. The encoders of Go and Rust make
//!   files of different sizes, so near that limit one side can choose a
//!   JPEG and the other a PNG. Such an image is compared as a JPEG.

use std::fmt::Write as _;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use base64::Engine as _;
use omnidoc_layout_css::{BoxKind, BoxNode};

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

struct Case {
    name: String,
    pdf: Vec<u8>,
    dump: String,
    log: String,
    /// The outputs of the structure writers (`portExtractWriters`).
    writers: String,
}

/// The dump of `portExtractDump`.
fn dump(b: &BoxNode, depth: usize, out: &mut String) {
    let q = omnidoc_gostd::quote;
    let _ = write!(
        out,
        "{}k{} d{} f{} sem={} h{} span{},{}",
        "  ".repeat(depth),
        b.kind as u8,
        b.display as u8,
        b.formatting as u8,
        q(b.sem_tag),
        b.heading_lvl,
        b.col_span,
        b.row_span
    );
    if let Some(m) = &b.marker {
        let _ = write!(out, " marker={},{}", q(&m.text), m.outside);
    }
    let st = &b.style;
    let _ = write!(
        out,
        " st={},{:016x},{},{}",
        q(&st.display),
        st.font_size_pt.to_bits(),
        st.bold,
        st.italic
    );
    if b.kind == BoxKind::Text {
        let _ = write!(out, " text={}", q(&b.text));
    }
    if let Some(r) = &b.replaced {
        let _ = write!(out, " {}", r.tag);
        for (k, v) in &r.attrs {
            let _ = write!(out, " {k}={}", q(v));
        }
    }
    out.push('\n');
    for c in &b.children {
        dump(c, depth + 1, out);
    }
}

/// A decoded `data:` URI: width, height, RGBA pixels, and whether it is a
/// JPEG.
fn decode_uri(uri: &str) -> Result<(u32, u32, Vec<u8>, bool), String> {
    let (head, data) = uri.split_once(',').ok_or("no comma")?;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data)
        .map_err(|e| e.to_string())?;
    match head {
        "data:image/png;base64" => {
            let dec = png::Decoder::new(std::io::Cursor::new(bytes));
            let mut r = dec.read_info().map_err(|e| e.to_string())?;
            let mut buf = vec![0; r.output_buffer_size().ok_or("size")?];
            let info = r.next_frame(&mut buf).map_err(|e| e.to_string())?;
            let rgba: Vec<u8> = match info.color_type {
                png::ColorType::Rgba => buf[..info.buffer_size()].to_vec(),
                png::ColorType::Rgb => buf[..info.buffer_size()]
                    .chunks_exact(3)
                    .flat_map(|p| [p[0], p[1], p[2], 255])
                    .collect(),
                png::ColorType::Grayscale => buf[..info.buffer_size()]
                    .iter()
                    .flat_map(|&g| [g, g, g, 255])
                    .collect(),
                png::ColorType::GrayscaleAlpha => buf[..info.buffer_size()]
                    .chunks_exact(2)
                    .flat_map(|p| [p[0], p[0], p[0], p[1]])
                    .collect(),
                c => return Err(format!("png color {c:?}")),
            };
            Ok((info.width, info.height, rgba, false))
        }
        "data:image/jpeg;base64" => {
            let mut dec =
                zune_jpeg::JpegDecoder::new(zune_jpeg::zune_core::bytestream::ZCursor::new(&bytes));
            let px = dec.decode().map_err(|e| e.to_string())?;
            let (w, h) = dec.dimensions().ok_or("dims")?;
            let n = px.len() / (w * h);
            let rgba = px
                .chunks_exact(n)
                .flat_map(|p| match n {
                    1 => [p[0], p[0], p[0], 255],
                    _ => [p[0], p[1], p[2], 255],
                })
                .collect();
            Ok((w as u32, h as u32, rgba, true))
        }
        _ => Err(format!("mime {head}")),
    }
}

fn luma(p: &[u8]) -> f64 {
    0.299 * f64::from(p[0]) + 0.587 * f64::from(p[1]) + 0.114 * f64::from(p[2])
}

/// The mean difference of the luma (and the alpha) of two images.
fn luma_mean(a: &[u8], b: &[u8]) -> f64 {
    let sum: f64 = a
        .chunks_exact(4)
        .zip(b.chunks_exact(4))
        .map(|(x, y)| (luma(x) - luma(y)).abs() + f64::from(x[3].abs_diff(y[3])))
        .sum();
    sum / (a.len() / 4).max(1) as f64
}

/// The two images agree: the same size, and at most 1 % of the pixels
/// differ by more than 4. A JPEG, or an image of a PDF with JPEG data, is
/// compared by luma: mean difference 3 at most.
fn same_image(
    go: &str,
    rs: &str,
    has_jpeg: bool,
    rules: &mut Vec<&'static str>,
) -> Result<(), String> {
    let (gw, gh, gp, gj) = decode_uri(go).map_err(|e| format!("go image: {e}"))?;
    let (rw, rh, rp, rj) = decode_uri(rs).map_err(|e| format!("rust image: {e}"))?;
    if (gw, gh) != (rw, rh) {
        return Err(format!("image size go {gw}x{gh} rust {rw}x{rh}"));
    }
    if gj != rj {
        rules.push("extract-image-encoding");
    }
    let bad = gp
        .chunks_exact(4)
        .zip(rp.chunks_exact(4))
        .filter(|(g, r)| g.iter().zip(r.iter()).any(|(a, b)| a.abs_diff(*b) > 4))
        .count();
    if bad * 100 <= (gw * gh) as usize {
        return Ok(());
    }
    if gj || rj || has_jpeg {
        let mean = luma_mean(&gp, &rp);
        if mean <= 3.0 {
            if has_jpeg {
                rules.push("jpeg-decode");
            }
            return Ok(());
        }
        return Err(format!("image luma: mean difference {mean:.2}"));
    }
    Err(format!("image pixels: {bad} of {} differ", gw * gh))
}

/// The line with the text of a corrupt deflate stream replaced by a mark.
fn deflate_text(line: &str, rules: &mut Vec<&'static str>) -> String {
    for (start, end_mark) in [
        ("flate: corrupt input before offset ", None),
        ("corrupt deflate stream (", Some(')')),
    ] {
        if let Some(at) = line.find(start) {
            let rest = &line[at + start.len()..];
            let end = match end_mark {
                Some(c) => rest.find(c).map_or(rest.len(), |i| i + 1),
                None => rest
                    .find(|c: char| !c.is_ascii_digit())
                    .unwrap_or(rest.len()),
            };
            rules.push("deflate-text");
            return format!("{}<corrupt deflate>{}", &line[..at], &rest[end..]);
        }
    }
    line.to_string()
}

/// Splits a dump line at its `src=` attribute.
fn split_src(line: &str) -> (String, Option<String>) {
    let Some(at) = line.find(" src=\"") else {
        return (line.to_string(), None);
    };
    let rest = &line[at + 6..];
    let end = rest.find('"').unwrap_or(rest.len());
    (
        format!("{} src=…{}", &line[..at], &rest[end + 1..]),
        Some(rest[..end].to_string()),
    )
}

fn compare(c: &Case, rs_dump: &str, rs_log: &str) -> Result<Vec<&'static str>, String> {
    let mut rules = Vec::new();
    let has_jpeg = c.pdf.windows(9).any(|w| w == b"DCTDecode");
    let (gl, rl): (Vec<&str>, Vec<&str>) = (c.dump.lines().collect(), rs_dump.lines().collect());
    for (i, (g, r)) in gl.iter().zip(&rl).enumerate() {
        let ((gt, gsrc), (rt, rsrc)) = (split_src(g), split_src(r));
        if gt != rt {
            return Err(format!("tree line {}:\n  go   {gt}\n  rust {rt}", i + 1));
        }
        if let (Some(g), Some(r)) = (gsrc, rsrc) {
            same_image(&g, &r, has_jpeg, &mut rules)
                .map_err(|e| format!("tree line {}: {e}", i + 1))?;
        }
    }
    if gl.len() != rl.len() {
        return Err(format!("tree lines go {} rust {}", gl.len(), rl.len()));
    }
    let (gl, rl): (Vec<String>, Vec<String>) = (
        c.log.lines().map(|l| deflate_text(l, &mut rules)).collect(),
        rs_log
            .lines()
            .map(|l| deflate_text(l, &mut Vec::new()))
            .collect(),
    );
    if gl != rl {
        let i = gl.iter().zip(&rl).take_while(|(a, b)| a == b).count();
        return Err(format!(
            "log line {} of go {} rust {}:\n  go   {:?}\n  rust {:?}",
            i + 1,
            gl.len(),
            rl.len(),
            gl.get(i),
            rl.get(i)
        ));
    }
    Ok(rules)
}

/// The tree dump and the log of the Rust extraction.
fn extract(c: &Case, go_lines: bool) -> (String, String) {
    let log = Arc::new(Mutex::new(String::new()));
    let l2 = log.clone();
    let logf: Arc<dyn Fn(&str) + Send + Sync> = Arc::new(move |s: &str| {
        let mut l = l2.lock().unwrap();
        l.push_str(s);
        l.push('\n');
    });
    let mut out = String::new();
    match omnidoc::differential::extract(c.pdf.clone(), Some(logf), go_lines) {
        Ok(root) => dump(&root, 0, &mut out),
        Err(e) => {
            let _ = writeln!(log.lock().unwrap(), "parse: {e}");
        }
    }
    let log = log.lock().unwrap().clone();
    (out, log)
}

/// The outputs of the structure writers, as `portExtractWriters` writes
/// them.
fn writers(pdf: &[u8]) -> String {
    let doc = match omnidoc::Document::open_bytes_as(
        omnidoc::Format::Pdf,
        pdf.to_vec(),
        omnidoc::OpenOptions::default(),
    ) {
        Ok(d) => d,
        Err(e) => return format!("open: {e}\n"),
    };
    type Writer<'a> =
        Box<dyn Fn(&mut Vec<u8>, Option<omnidoc::Logf>) -> Result<(), omnidoc::Error> + 'a>;
    let writers: Vec<(&str, Writer)> = vec![
        (
            "md",
            Box::new(|out, logf| {
                doc.write_markdown(
                    out,
                    &omnidoc::MarkdownOptions {
                        logf,
                        ..Default::default()
                    },
                )
            }),
        ),
        (
            "text",
            Box::new(|out, logf| {
                doc.write_text(
                    out,
                    &omnidoc::MarkdownOptions {
                        logf,
                        ..Default::default()
                    },
                )
            }),
        ),
        (
            "html-frag",
            Box::new(|out, logf| {
                doc.write_html(
                    out,
                    &omnidoc::HtmlWriteOptions {
                        logf,
                        fragment: true,
                        ..Default::default()
                    },
                )
            }),
        ),
        (
            "csv",
            Box::new(|out, logf| doc.write_csv(out, &omnidoc::CsvOptions { logf })),
        ),
        (
            "docx-parts",
            Box::new(|out, logf| {
                let mut d = Vec::new();
                doc.write_docx(
                    &mut d,
                    &omnidoc::DocxOptions {
                        logf,
                        ..Default::default()
                    },
                )?;
                let mut names: Vec<String> = match omnidoc_zip::Archive::new(&d) {
                    Ok(zip) => zip
                        .files
                        .iter()
                        .map(|f| String::from_utf8_lossy(&f.name).into_owned())
                        .collect(),
                    Err(e) => vec![format!("bad zip: {e}")],
                };
                names.sort();
                out.extend_from_slice(names.join("\n").as_bytes());
                Ok(())
            }),
        ),
    ];
    let mut b = String::new();
    for (name, write) in writers {
        let log = Arc::new(Mutex::new(String::new()));
        let l2 = log.clone();
        let logf: omnidoc::Logf = Arc::new(move |s: &str| {
            let _ = writeln!(l2.lock().unwrap(), "log: {s}");
        });
        let mut out = Vec::new();
        let res = write(&mut out, Some(logf));
        let _ = write!(b, "== {name}\n{}", log.lock().unwrap());
        if let Err(e) = res {
            let _ = writeln!(b, "error: {e}");
        }
        b.push_str(&String::from_utf8_lossy(&out));
        b.push('\n');
    }
    b
}

/// The text with each `data:` URI replaced by a mark.
fn mask_data_uris(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(at) = rest.find("data:image/") {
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

/// The text without its plain-text section.
fn without_text(s: &str) -> String {
    let Some(at) = s.find("== text\n") else {
        return s.to_string();
    };
    let end = s[at..].find("== html-frag\n").map_or(s.len(), |i| at + i);
    format!("{}{}", &s[..at], &s[end..])
}

fn same_writers(c: &Case, rules: &mut Vec<&'static str>) -> Result<(), String> {
    if c.writers.is_empty() {
        return Ok(());
    }
    let (mut go, mut rs) = (mask_data_uris(&c.writers), mask_data_uris(&writers(&c.pdf)));
    // The rule `plain-text` of the write test: in plain text, Go writes
    // the cells of a table as Markdown, and the alt text of an image with
    // its Markdown escapes.
    if c.dump.contains("st=\"table\"") || c.dump.contains(" img ") {
        let (g, r) = (without_text(&go), without_text(&rs));
        if g != go || r != rs {
            rules.push("plain-text");
        }
        (go, rs) = (g, r);
    }
    if let Ok(dir) = std::env::var("EXTRACT_DUMP_DIR") {
        let base = format!("{dir}/{}", c.name.replace('/', "_"));
        let _ = std::fs::write(format!("{base}.go.writers.txt"), &go);
        let _ = std::fs::write(format!("{base}.rs.writers.txt"), &rs);
    }
    if go == rs {
        return Ok(());
    }
    let (gl, rl): (Vec<&str>, Vec<&str>) = (go.lines().collect(), rs.lines().collect());
    let i = gl.iter().zip(&rl).take_while(|(a, b)| a == b).count();
    Err(format!(
        "writers line {}:\n  go   {:?}\n  rust {:?}",
        i + 1,
        gl.get(i).map(|l| l.chars().take(200).collect::<String>()),
        rl.get(i).map(|l| l.chars().take(200).collect::<String>())
    ))
}

fn run(c: &Case) -> Result<Vec<&'static str>, String> {
    let (out, log) = extract(c, true);
    let (rs_out, rs_log) = extract(c, false);
    if c.name == "raw/big-grid" {
        let go_table = c
            .log
            .contains("table detected via lattice strategy (329x329)");
        let rs_limit = log.contains(
            "extract: ruling grid 329x329 is over the limit of 100000 cells; not a table",
        );
        let rs_table = out.contains("st=\"table\"");
        if go_table && rs_limit && !rs_table {
            return Ok(vec!["extract-grid-limit"]);
        }
        return Err(format!(
            "grid limit: go table {go_table}, rust limit {rs_limit}, rust table {rs_table}"
        ));
    }
    if let Ok(dir) = std::env::var("EXTRACT_DUMP_DIR") {
        let base = format!("{dir}/{}", c.name.replace('/', "_"));
        let _ = std::fs::write(
            format!("{base}.go.txt"),
            format!("{}\n--- log\n{}", c.dump, c.log),
        );
        let _ = std::fs::write(format!("{base}.rs.txt"), format!("{out}\n--- log\n{log}"));
        let _ = std::fs::write(
            format!("{base}.baseline.txt"),
            format!("{rs_out}\n--- log\n{rs_log}"),
        );
        let _ = std::fs::write(format!("{base}.pdf"), &c.pdf);
    }
    let mut rules = compare(c, &out, &log)?;
    if (rs_out, rs_log) != (out, log) {
        rules.push("extract-line-grouping");
    } else {
        same_writers(c, &mut rules)?;
    }
    Ok(rules)
}

#[test]
fn extract_matches_go() {
    let Ok(dir) = std::env::var("OMNIDOC_RECORD_DIR") else {
        eprintln!("OMNIDOC_RECORD_DIR is not set");
        return;
    };
    let data = std::fs::read(format!("{dir}/extract.bin")).expect("extract.bin");
    let mut r = Reader(&data);
    let n = r.u32() as usize;
    let only = std::env::var("EXTRACT_ONLY").ok();
    let skip: Vec<String> = std::env::var("EXTRACT_SKIP")
        .map(|s| s.split(',').map(str::to_string).collect())
        .unwrap_or_default();
    let mut cases = Vec::with_capacity(n);
    for _ in 0..n {
        let c = Case {
            name: r.string(),
            pdf: r.bytes().to_vec(),
            dump: r.string(),
            log: r.string(),
            writers: r.string(),
        };
        if only.as_deref().is_none_or(|o| c.name.contains(o))
            && !skip.iter().any(|k| c.name.contains(k.as_str()))
        {
            cases.push(c);
        }
    }

    let next = AtomicUsize::new(0);
    let results = Mutex::new(Vec::new());
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                let Some(c) = cases.get(i) else { break };
                let res =
                    std::panic::catch_unwind(|| run(c)).unwrap_or_else(|_| Err("panic".into()));
                results.lock().unwrap().push((i, res));
            });
        }
    });
    let mut results = results.into_inner().unwrap();
    results.sort_by_key(|r| r.0);

    let mut differ = 0;
    let mut counts: std::collections::BTreeMap<&str, usize> = Default::default();
    for (i, res) in &results {
        match res {
            Ok(rules) => {
                let mut rules = rules.clone();
                rules.sort_unstable();
                rules.dedup();
                for r in rules {
                    *counts.entry(r).or_default() += 1;
                }
            }
            Err(e) => {
                differ += 1;
                eprintln!("DIFFER {}: {e}", cases[*i].name);
            }
        }
    }
    eprintln!(
        "extract: {} documents, {differ} differ, rules {counts:?}",
        cases.len()
    );
    assert_eq!(differ, 0);
}
