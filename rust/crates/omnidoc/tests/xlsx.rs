//! Differential test of the XLSX frontend against Go. Go
//! `pkg/omnidoc/portxlsxfront_test.go` opens each workbook with
//! `OpenBytesAs(FormatXLSX)`, with or without `WithSheets`, and records the
//! HTML of the frontend, the open error or the pages, and two rasters of
//! the first page:
//!
//!     OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/omnidoc -run TestRecordXLSXFrontend
//!     OMNIDOC_RECORD_DIR=/abs/dir cargo test --release -p omnidoc --test xlsx -- --nocapture
//!
//! The transcripts must be equal. The rasters are compared by the mean
//! difference of the channels: 3 or less, and 6 or less under 4096 pixels
//! (the bounds of `tests/frontends.rs`).

use std::fmt::Write;

use omnidoc::differential::{workbook_html, xls_workbook_html};
use omnidoc::{Document, ErrorKind, Format, OpenOptions, Pixmap, RasterOptions};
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

type HtmlFn = fn(&[u8], &[String]) -> Result<Vec<u8>, omnidoc::Error>;

fn transcript(
    format: Format,
    html_of: HtmlFn,
    data: &[u8],
    sheets: &[String],
) -> (String, Vec<Pixmap>) {
    let mut tr = String::new();
    if let Ok(html) = html_of(data, sheets) {
        let _ = writeln!(tr, "html {}", quote_bytes(&html));
    }
    let mut rasters = Vec::new();
    let opts = OpenOptions::new().sheets(sheets.iter().cloned());
    let doc = match Document::open_bytes_as(format, data.to_vec(), opts) {
        Ok(d) => d,
        Err(e) => {
            let _ = writeln!(
                tr,
                "open: {e} (sheet-not-found {})",
                e.kind() == ErrorKind::SheetNotFound
            );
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
fn xlsx_frontend() {
    frontend("xlsx-frontend.bin", Format::Xlsx, workbook_html);
}

/// The XLS frontend: Go `pkg/omnidoc/portxlsfront_test.go`
/// (`TestRecordXLSFrontend`) records the same transcript.
#[test]
fn xls_frontend() {
    frontend("xls-frontend.bin", Format::Xls, xls_workbook_html);
}

fn frontend(file: &str, format: Format, html_of: HtmlFn) {
    let Ok(dir) = std::env::var("OMNIDOC_RECORD_DIR") else {
        return;
    };
    let data = std::fs::read(format!("{dir}/{file}")).expect(file);
    let mut r = Reader(&data);
    let n = r.u32();
    let (mut differences, mut compared, mut over, mut small) = (0, 0, 0, 0);
    let mut worst = (0.0f64, String::new());
    for _ in 0..n {
        let name = r.text();
        let joined = r.text();
        let count = r.u32() as usize;
        let sheets: Vec<String> = if count == 0 {
            Vec::new()
        } else {
            joined.split('\0').map(str::to_string).collect()
        };
        assert_eq!(sheets.len(), count, "{name}");
        let input = r.bytes();
        let want = r.text();
        let want_rasters: Vec<(u32, u32, &[u8])> = (0..r.u32())
            .map(|_| {
                let (w, h) = (r.u32(), r.u32());
                (w, h, r.bytes())
            })
            .collect();
        let (got, rasters) = transcript(format, html_of, input, &sheets);
        if got != want {
            differences += 1;
            let line = got
                .lines()
                .zip(want.lines())
                .find(|(g, w)| g != w)
                .map(|(g, w)| {
                    format!(
                        "got  {}\nwant {}",
                        &g[..g.len().min(600)],
                        &w[..w.len().min(600)]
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
        for (i, (p, (w, h, pix))) in rasters.iter().zip(&want_rasters).enumerate() {
            assert_eq!((p.width, p.height), (*w, *h), "{name}");
            compared += 1;
            let d = mean_difference(&p.data, pix);
            let bound = if p.width * p.height < 4096 {
                small += 1;
                6.0
            } else {
                3.0
            };
            if d > worst.0 {
                worst = (d, format!("{name} raster {i}"));
            }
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
        "{file}: {n} cases, {differences} transcript differences; {compared} rasters, {over} over the bound ({small} under 4096 pixels; worst {:.2}: {})",
        worst.0, worst.1
    );
    assert_eq!(
        differences + over,
        0,
        "the {format} frontend differs from Go"
    );
}
