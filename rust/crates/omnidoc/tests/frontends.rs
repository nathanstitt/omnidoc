//! Differential test of the text, CSV, TSV, image and SVG frontends
//! against Go. Go `pkg/omnidoc/portfrontends_test.go` opens each input with
//! `OpenBytesAs` and records the HTML that the text, CSV and TSV frontends
//! build, the open error or the pages, and two rasters of the first page:
//!
//!     OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/omnidoc -run TestRecordFrontends
//!     OMNIDOC_RECORD_DIR=/abs/dir cargo test --release -p omnidoc --test frontends -- --nocapture
//!
//! The transcripts must be equal, with one counted rule: the text of an
//! XML syntax error is the text of the Rust XML reader (`quick-xml`), not of
//! Go `encoding/xml`; the error itself must be there.
//!
//! The rasters are compared by the mean difference of the channels: 3 or
//! less. Counted rules:
//!
//! - A raster of fewer than 64 pixels: by size only.
//! - A raster of fewer than 4096 pixels: 6 or less. Images and pattern
//!   tiles drawn at a small scale are resampled differently.
//! - A JPEG input: 8 or less (the JPEG decoders differ).
//! - `stroke-miterlimit/value-with-percent`: not compared (a Go defect the
//!   owner accepted: Go draws a miter that the limit cuts).

use std::fmt::Write;

use omnidoc::differential::{parse_separated_values, rows_to_html, text_to_html};
use omnidoc::{Document, Format, OpenOptions, Pixmap, RasterOptions};
use omnidoc_gostd::{format_g, quote, quote_bytes};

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

fn transcript(format: Format, data: &[u8]) -> (String, Vec<Pixmap>) {
    let mut tr = String::new();
    match format {
        Format::Text => {
            let _ = writeln!(tr, "html {}", quote_bytes(&text_to_html(data)));
        }
        Format::Csv | Format::Tsv => {
            let comma = if format == Format::Csv { b',' } else { b'\t' };
            let rows = parse_separated_values(data, comma);
            let _ = writeln!(tr, "html {}", quote_bytes(&rows_to_html(&rows)));
        }
        _ => {}
    }
    let mut rasters = Vec::new();
    let doc = match Document::open_bytes_as(format, data.to_vec(), OpenOptions::new()) {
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
        max_width_px: 160,
        max_height_px: 160,
        ..Default::default()
    };
    let dpi = RasterOptions {
        dpi: 20.0,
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

fn mean_difference(a: &[u8], b: &[u8]) -> f64 {
    let sum: u64 = a
        .iter()
        .zip(b)
        .map(|(x, y)| u64::from(x.abs_diff(*y)))
        .sum();
    sum as f64 / a.len().max(1) as f64
}

#[test]
fn frontends() {
    let Ok(dir) = std::env::var("OMNIDOC_RECORD_DIR") else {
        return;
    };
    let data = std::fs::read(format!("{dir}/frontend-cases.bin")).expect("frontend-cases.bin");
    let mut r = Reader(&data);
    let n = r.u32();
    let (mut differences, mut compared, mut over, mut small) = (0, 0, 0, 0);
    let (mut xml_errors, mut jpegs, mut resampled, mut defects) = (0, 0, 0, 0);
    let mut worst = (0.0f64, String::new());
    let (mut worst_small, mut worst_jpeg) = (0.0f64, 0.0f64);
    for _ in 0..n {
        let name = r.text();
        let format = Format::parse(&r.text()).expect("format");
        let input = r.bytes();
        let want = r.text();
        let want_rasters: Vec<(u32, u32, &[u8])> = (0..r.u32())
            .map(|_| {
                let (w, h) = (r.u32(), r.u32());
                (w, h, r.bytes())
            })
            .collect();
        let (got, rasters) = transcript(format, input);
        let xml_rule = |g: &str, w: &str| {
            w.starts_with("open: omnidoc: parse svg: svg: XML syntax error")
                && g.starts_with("open: omnidoc: parse svg: svg: syntax error")
        };
        if got != want && got.lines().count() == 1 && xml_rule(got.trim_end(), want.trim_end()) {
            xml_errors += 1;
        } else if got != want {
            differences += 1;
            let line = got
                .lines()
                .zip(want.lines())
                .find(|(g, w)| g != w)
                .map(|(g, w)| {
                    format!(
                        "got  {}\nwant {}",
                        &g[..g.len().min(400)],
                        &w[..w.len().min(400)]
                    )
                })
                .unwrap_or_else(|| {
                    format!(
                        "got {} lines, want {}",
                        got.lines().count(),
                        want.lines().count()
                    )
                });
            eprintln!("{name}:\n{line}");
            continue;
        }
        let jpeg = format == Format::Jpeg;
        let go_defect = name.contains("stroke-miterlimit/value-with-percent");
        for (i, (p, (w, h, pix))) in rasters.iter().zip(&want_rasters).enumerate() {
            assert_eq!((p.width, p.height), (*w, *h), "{name}");
            compared += 1;
            let pixels = p.width * p.height;
            if pixels < 64 {
                small += 1;
                continue;
            }
            if go_defect {
                defects += 1;
                continue;
            }
            let d = mean_difference(&p.data, pix);
            let bound = if jpeg {
                jpegs += 1;
                worst_jpeg = worst_jpeg.max(d);
                8.0
            } else if pixels < 4096 {
                resampled += 1;
                worst_small = worst_small.max(d);
                6.0
            } else {
                if d > worst.0 {
                    worst = (d, format!("{name} raster {i}"));
                }
                3.0
            };
            if d > bound {
                over += 1;
                eprintln!(
                    "{name} raster {i} ({}x{}): mean difference {d:.2}",
                    p.width, p.height
                );
            }
        }
    }
    eprintln!(
        "frontends: {n} cases, {differences} transcript differences ({xml_errors} XML error texts); {compared} rasters, {over} over the bound (worst {:.2} of the rasters at bound 3: {}); rules: {small} under 64 pixels, {resampled} under 4096 pixels (worst {worst_small:.2}), {jpegs} JPEG (worst {worst_jpeg:.2}), {defects} Go defect",
        worst.0, worst.1
    );
    assert_eq!(differences + over, 0, "the frontends differ from Go");
}
