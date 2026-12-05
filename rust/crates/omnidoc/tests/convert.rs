//! Differential test of the conversion entry points against the Go
//! recording `convert.bin` (`TestRecordConvert` in
//! `pkg/omnidoc/portconvert_test.go`).
//!
//! - Section 1: `Convert` of each input (with its format, and with the
//!   format found from the content) to each target.
//! - Section 2: `ConvertFile` with the formats found from the paths, and
//!   its errors.
//!
//! Each run compares the error text, or a summary of the output: the text
//! of a Markdown, plain-text, CSV or TSV output; an HTML output with each
//! `data:` URI replaced by a mark; else the detected format, with the part
//! names of a ZIP or the size of an image. The log lines are compared in
//! order.
//!
//! Rules (the rules of `write.rs`):
//!
//! - `plain-text`: in plain text, Go writes the cells of a table as
//!   Markdown; the plain text of a document with a table or an image is not
//!   compared.
//! - `docx-data-uri`: Go writes an image of a `data:` URL to DOCX only with
//!   a resource loader, and an image input has none; Rust writes it. The
//!   part names are compared without the Rust media parts, and the log is
//!   not compared.
//! - `transport-text`: an http(s) input whose host cannot be found: the
//!   error of the connection has the text of the Rust HTTP client. The text
//!   up to `fetch <url>: ` must be the same.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::{Arc, Mutex};

use omnidoc::{ConvertOptions, Format, ImageOptions, RasterOptions};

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

fn format(s: &str) -> Format {
    if s.is_empty() {
        return Format::Unknown;
    }
    Format::parse(s).unwrap_or_else(|_| panic!("format {s}"))
}

/// Go `portConvertDataURI` replacement.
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

/// Go `portConvertSummary`.
fn summary(to: Format, out: &[u8]) -> String {
    match to {
        Format::Markdown | Format::Text | Format::Csv | Format::Tsv => {
            return format!("text:\n{}", String::from_utf8_lossy(out));
        }
        Format::Html => {
            return format!("html:\n{}", mask_data_uris(&String::from_utf8_lossy(out)));
        }
        _ => {}
    }
    let mut s = format!(
        "format={} bytes>0={}",
        omnidoc::detect_format(out, ""),
        !out.is_empty()
    );
    match to {
        Format::Docx | Format::Xlsx | Format::Pptx | Format::Epub => {
            if let Ok(zip) = omnidoc_zip::Archive::new(out) {
                let mut names: Vec<String> = zip
                    .files
                    .iter()
                    .map(|f| String::from_utf8_lossy(&f.name).into_owned())
                    .collect();
                names.sort();
                s.push('\n');
                s.push_str(&names.join("\n"));
            }
        }
        Format::Png | Format::Jpeg | Format::WebP => {
            if let Some((w, h)) = image_size(out) {
                let _ = write!(s, " {w}x{h}");
            }
        }
        _ => {}
    }
    s
}

/// The first line where two texts differ.
fn first_diff(go: &str, rs: &str) -> String {
    let (g, r): (Vec<&str>, Vec<&str>) = (go.lines().collect(), rs.lines().collect());
    let i = g.iter().zip(&r).take_while(|(a, b)| a == b).count();
    format!(
        "line {}:\n  go   {:?}\n  rust {:?}",
        i + 1,
        g.get(i).map(|l| l.chars().take(200).collect::<String>()),
        r.get(i).map(|l| l.chars().take(200).collect::<String>())
    )
}

/// The Rust Markdown of the input has a table or an image.
fn has_table_or_image(input: &[u8], opts: &ConvertOptions) -> bool {
    let mut md = Vec::new();
    let o = ConvertOptions {
        to: Format::Markdown,
        ..opts.clone()
    };
    if omnidoc::convert(input, &mut md, &o).is_err() {
        return false;
    }
    let md = String::from_utf8_lossy(&md);
    md.lines().any(|l| l.starts_with('|')) || md.contains("![")
}

#[test]
fn convert_matches_go() {
    let Ok(dir) = std::env::var("OMNIDOC_RECORD_DIR") else {
        eprintln!("OMNIDOC_RECORD_DIR is not set; skipped");
        return;
    };
    let data = std::fs::read(format!("{dir}/convert.bin")).expect("convert.bin");
    let mut r = Reader(&data);
    let mut rules: BTreeMap<&str, usize> = BTreeMap::new();
    let mut failures = Vec::new();
    let mut runs = 0;

    let inputs: Vec<(String, Format, Vec<u8>)> = (0..r.u32())
        .map(|_| (r.string(), format(&r.string()), r.bytes().to_vec()))
        .collect();
    let targets: Vec<Format> = (0..r.u32()).map(|_| format(&r.string())).collect();
    for (name, from, input) in &inputs {
        for &to in &targets {
            runs += 1;
            let (want, want_log) = (r.string(), r.string());
            let log = Arc::new(Mutex::new(String::new()));
            let l2 = log.clone();
            let opts = ConvertOptions {
                from: *from,
                to,
                bundled_fonts: true,
                image: ImageOptions {
                    raster: RasterOptions {
                        dpi: 20.0,
                        ..Default::default()
                    },
                    ..Default::default()
                },
                logf: Some(Arc::new(move |s: &str| {
                    let _ = writeln!(l2.lock().unwrap(), "{s}");
                })),
                ..Default::default()
            };
            let mut out = Vec::new();
            let got = match omnidoc::convert(input.as_slice(), &mut out, &opts) {
                Ok(()) => summary(to, &out),
                Err(e) => format!("error: {e}"),
            };
            let what = format!("convert {name} to {to}");
            if to == Format::Text && got != want && has_table_or_image(input, &opts) {
                *rules.entry("plain-text").or_default() += 1;
                continue;
            }
            if to == Format::Docx && got != want && got.contains("word/media/") {
                let without: Vec<&str> = got
                    .lines()
                    .filter(|l| !l.starts_with("word/media/"))
                    .collect();
                if without.join("\n") == want.trim_end_matches('\n') {
                    *rules.entry("docx-data-uri").or_default() += 1;
                    continue;
                }
            }
            if got != want {
                failures.push(format!("{what}: {}", first_diff(&want, &got)));
            } else if *log.lock().unwrap() != want_log {
                failures.push(format!(
                    "{what}: log {}",
                    first_diff(&want_log, &log.lock().unwrap())
                ));
            }
        }
    }

    let tmp = std::env::temp_dir().join(format!("omnidoc-convert-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    for _ in 0..r.u32() {
        let name = r.string();
        std::fs::write(tmp.join(name), r.bytes()).unwrap();
    }
    let tmp_s = tmp.to_string_lossy().into_owned();
    for _ in 0..r.u32() {
        runs += 1;
        let (input, output) = (r.string(), r.string());
        let (from, to) = (format(&r.string()), format(&r.string()));
        let want = r.string();
        let in_path = if input.starts_with("https://") {
            input.clone()
        } else {
            format!("{tmp_s}/{input}")
        };
        let out_path = format!("{tmp_s}/{output}");
        let _ = std::fs::remove_file(&out_path);
        let opts = ConvertOptions {
            from,
            to,
            bundled_fonts: true,
            ..Default::default()
        };
        let got = match omnidoc::convert_file(&in_path, &out_path, &opts) {
            Ok(()) => {
                let data = std::fs::read(&out_path).unwrap();
                let to = if to == Format::Unknown {
                    Format::from_path(&output)
                } else {
                    to
                };
                summary(to, &data)
            }
            Err(e) => format!("error: {}", e.to_string().replace(&tmp_s, "$DIR")),
        };
        let what = format!("convert_file {input} to {output}");
        if got == want {
            continue;
        }
        // An http(s) input whose host cannot be found.
        let prefix = |t: &str| {
            let at = t.find(": fetch ")? + 2;
            Some(t[..at + t[at..].find(": ")? + 2].to_string())
        };
        if want.contains(": Get \"") && prefix(&want).is_some() && prefix(&want) == prefix(&got) {
            *rules.entry("transport-text").or_default() += 1;
            continue;
        }
        failures.push(format!("{what}: {}", first_diff(&want, &got)));
    }
    let _ = std::fs::remove_dir_all(&tmp);

    // Section 3: other entry points and options.
    let html = inputs
        .iter()
        .find(|i| i.0 == "html")
        .map(|i| i.2.clone())
        .unwrap();
    for _ in 0..r.u32() {
        runs += 1;
        let (name, want) = (r.string(), r.string());
        let base = ConvertOptions {
            from: Format::Html,
            bundled_fonts: true,
            ..Default::default()
        };
        let mut out = Vec::new();
        let (to, res) = match name.as_str() {
            "image-page-out-of-range" => {
                let mut o = ConvertOptions {
                    to: Format::Png,
                    ..base
                };
                o.image.page = 3;
                o.image.raster.dpi = 20.0;
                (Format::Png, omnidoc::convert(html.as_slice(), &mut out, &o))
            }
            "svg-page-out-of-range" => {
                let mut o = ConvertOptions {
                    to: Format::Svg,
                    ..base
                };
                o.svg.page = 2;
                (Format::Svg, omnidoc::convert(html.as_slice(), &mut out, &o))
            }
            "write-same-format" | "write-markdown" => {
                let to = if name == "write-same-format" {
                    Format::Html
                } else {
                    Format::Markdown
                };
                let doc = omnidoc::Document::open_html_bytes(
                    &html,
                    omnidoc::OpenOptions::new().bundled_fonts(),
                )
                .unwrap();
                (to, doc.write(&mut out, to, &ConvertOptions::default()))
            }
            n => panic!("case {n}"),
        };
        let got = match res {
            Ok(()) => summary(to, &out),
            Err(e) => format!("error: {e}"),
        };
        if got != want {
            failures.push(format!("{name}: {}", first_diff(&want, &got)));
        }
    }
    assert!(r.0.is_empty(), "bytes left in convert.bin");

    for f in &failures {
        eprintln!("DIFFER {f}");
    }
    eprintln!(
        "convert: {runs} runs, {} differ, rules {rules:?}",
        failures.len()
    );
    assert_eq!(failures.len(), 0);
}
