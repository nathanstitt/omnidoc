//! Differential test of the Document API against Go. Go
//! `pkg/omnidoc/portdocument_test.go` records, for each case, the open
//! result, the page count and sizes, `RasterizePage` with five option sets
//! (DPI, the fit sizes, a background) and `RasterizePages`, with each error
//! text, and the rasters:
//!
//!     OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/omnidoc -run TestRecordDocument
//!     OMNIDOC_RECORD_DIR=/abs/dir cargo test --release -p omnidoc --test document -- --nocapture
//!
//! The transcripts must be equal. A raster is compared by the mean
//! difference of its channels: above 3 (of 255) fails. Antialiasing, image
//! resampling and glyph outlines differ a little; a wrong scale, size or
//! background differs on most pixels by much more. Rules, counted:
//!
//! - A raster of fewer than 64 pixels is compared by size only: the edge
//!   coverage of one image or one page edge decides a whole pixel.
//! - A page with a JPEG image: the JPEG decoders differ (as in the raster
//!   tests).
//! - An image page in a raster of fewer than 2500 pixels (a scale of about
//!   1/20): the image resampling differs. The larger rasters of the same
//!   pages are compared.
//! - `os-fonts-with-dir` (Go defect not copied): Go opens a file with the
//!   fonts of its directory in place of the fonts of the operating system,
//!   so a family that is installed is not found. Rust finds the directory
//!   fonts, then the installed ones. A file case whose transcript differs
//!   is opened again with the directory fonts only, and must then be equal.
//! - Translucent canvas: Go writes the straight colour of a translucent
//!   canvas into its premultiplied image (an invalid pixel such as
//!   (0,0,255,128)); Rust writes the premultiplied colour. A Go pixel with a
//!   colour channel above its alpha is premultiplied before the compare.
//!   An accepted Go defect (`PARITY-CONTRACT.md`, 2026-12-03).

use std::fmt::Write;

use omnidoc::{Document, OpenOptions, Pixmap, RasterOptions, Rgba8};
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

fn open_options(spec: &str) -> OpenOptions {
    let mut o = OpenOptions::new();
    for f in spec.split_whitespace() {
        if f == "paged" {
            o = o.default_paged();
        } else if f == "print" {
            o = o.print_media();
        } else if let Some(v) = f.strip_prefix("page=") {
            let (w, h) = v.split_once('x').unwrap();
            o = o.page_size(w.parse().unwrap(), h.parse().unwrap());
        } else if let Some(v) = f.strip_prefix("viewport=") {
            o = o.viewport_width(v.parse().unwrap());
        }
    }
    o
}

fn raster_options() -> Vec<(&'static str, RasterOptions)> {
    let o = |dpi: f64, w: u32, h: u32| RasterOptions {
        dpi,
        max_width_px: w,
        max_height_px: h,
        ..Default::default()
    };
    vec![
        ("dpi=30", o(30.0, 0, 0)),
        ("maxw=120", o(0.0, 120, 0)),
        ("maxw=90 maxh=50 dpi=300", o(300.0, 90, 50)),
        ("maxh=37 dpi=20", o(20.0, 0, 37)),
        (
            "dpi=12 bg",
            RasterOptions {
                background: Some(Rgba8::new(200, 30, 30, 255)),
                ..o(12.0, 0, 0)
            },
        ),
        ("dpi=9000", o(9000.0, 0, 0)),
    ]
}

fn transcript(doc: Result<Document, omnidoc::Error>) -> (String, Vec<Pixmap>) {
    let mut tr = String::new();
    let mut rasters = Vec::new();
    let doc = match doc {
        Ok(d) => d,
        Err(e) => {
            let _ = writeln!(tr, "open: {e}");
            return (tr, rasters);
        }
    };
    let n = doc.page_count();
    let _ = writeln!(tr, "format {}, {n} pages", quote(doc.format().as_str()));
    for i in 0..=n.min(2) {
        let (size, err) = match doc.page_size(i) {
            Ok((w, h)) => ((w, h), "<nil>".to_string()),
            Err(e) => ((0.0, 0.0), e.to_string()),
        };
        let _ = writeln!(
            tr,
            "page {i} size {} x {}: {err}",
            format_g(size.0),
            format_g(size.1)
        );
        for (spec, ro) in raster_options() {
            match doc.rasterize_page(i, &ro) {
                Ok(p) => {
                    let _ = writeln!(tr, "  raster {spec}: {}x{}", p.width, p.height);
                    rasters.push(p);
                }
                Err(e) => {
                    let _ = writeln!(tr, "  raster {spec}: {e}");
                }
            }
        }
    }
    if let Ok((w, h)) = doc.page_size(0) {
        if w * h <= 40000.0 {
            match doc.rasterize_page(0, &RasterOptions::default()) {
                Ok(p) => {
                    let _ = writeln!(tr, "default raster: {}x{}", p.width, p.height);
                }
                Err(e) => {
                    let _ = writeln!(tr, "default raster: {e}");
                }
            }
        }
    }
    let ro = RasterOptions {
        dpi: 10.0,
        workers: 2,
        ..Default::default()
    };
    for r in doc.rasterize_pages(&[0, n, 0], &ro) {
        match r.image {
            Ok(p) => {
                let _ = writeln!(tr, "pages {}: {}x{}", r.index, p.width, p.height);
            }
            Err(e) => {
                let _ = writeln!(tr, "pages {}: {e}", r.index);
            }
        }
    }
    (tr, rasters)
}

/// The mean difference of the channels. A Go pixel with a colour channel
/// above its alpha (straight colour in a premultiplied image) is
/// premultiplied first; `fixed` counts such pixels.
fn mean_difference(rust: &[u8], go: &[u8], fixed: &mut usize) -> f64 {
    let mut sum = 0u64;
    for (p, q) in rust.chunks_exact(4).zip(go.chunks_exact(4)) {
        let mut q = [q[0], q[1], q[2], q[3]];
        if q[..3].iter().any(|&c| c > q[3]) {
            *fixed += 1;
            let alpha = u32::from(q[3]);
            for c in &mut q[..3] {
                *c = ((u32::from(*c) * alpha + 127) / 255) as u8;
            }
        }
        sum += p
            .iter()
            .zip(q.iter())
            .map(|(a, b)| u64::from(a.abs_diff(*b)))
            .sum::<u64>();
    }
    sum as f64 / rust.len().max(1) as f64
}

#[test]
fn document() {
    let Ok(dir) = std::env::var("OMNIDOC_RECORD_DIR") else {
        return;
    };
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../..");
    let data = std::fs::read(format!("{dir}/document-cases.bin")).expect("document-cases.bin");
    let mut r = Reader(&data);
    let n = r.u32();
    let (mut differences, mut compared, mut over) = (0, 0, 0);
    let (mut small, mut jpegs, mut translucent, mut resampled) = (0, 0, 0, 0);
    let mut os_fonts = 0;
    let mut worst = (0.0f64, String::new());
    for _ in 0..n {
        let name = r.text();
        let kind = r.text();
        let input = r.bytes().to_vec();
        let path = format!("{root}/{}", r.text());
        let opts = open_options(&r.text());
        let want = r.text();
        let count = r.u32();
        let want_rasters: Vec<(u32, u32, &[u8])> = (0..count)
            .map(|_| {
                let (w, h) = (r.u32(), r.u32());
                (w, h, r.bytes())
            })
            .collect();
        let open = |opts: OpenOptions| match kind.as_str() {
            "bytes" => Document::open_bytes(input.clone(), opts),
            "html-bytes" => Document::open_html_bytes(&input, opts),
            "html-file" => Document::open_html_file(&path, opts),
            "open" => Document::open(&path, opts),
            k => panic!("kind {k}"),
        };
        let (mut got, mut rasters) = transcript(open(opts.clone()));
        if got != want && matches!(kind.as_str(), "html-file" | "open") {
            let dir = std::path::Path::new(&path).parent().unwrap().to_path_buf();
            let go_fonts = opts.system_font_provider(std::sync::Arc::new(
                omnidoc_layout_font::DiskFontProvider { dir },
            ));
            (got, rasters) = transcript(open(go_fonts));
            if got == want {
                os_fonts += 1;
            }
        }
        if got != want {
            differences += 1;
            let line = got
                .lines()
                .zip(want.lines())
                .find(|(g, w)| g != w)
                .map(|(g, w)| format!("got  {g}\nwant {w}"))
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
        let jpeg = name == "core/image-jpeg";
        let image_page = name.starts_with("core/image-") || name == "core/inline-image";
        for (i, (p, (w, h, pix))) in rasters.iter().zip(&want_rasters).enumerate() {
            assert_eq!((p.width, p.height), (*w, *h));
            compared += 1;
            if p.width * p.height < 64 {
                small += 1;
                continue;
            }
            let mut fixed = 0;
            let d = mean_difference(&p.data, pix, &mut fixed);
            if fixed > 0 {
                translucent += 1;
            }
            if jpeg {
                jpegs += 1;
                continue;
            }
            if image_page && p.width * p.height < 2500 {
                resampled += 1;
                continue;
            }
            if d > worst.0 {
                worst = (d, format!("{name} raster {i}"));
            }
            if d > 3.0 {
                over += 1;
                eprintln!(
                    "{name} raster {i} ({}x{}): mean difference {d:.2}",
                    p.width, p.height
                );
            }
        }
    }
    eprintln!(
        "document: {n} cases, {differences} transcript differences; {compared} rasters, {over} with a mean difference above 3 (worst {:.2}: {}); rules: {small} under 64 pixels, {jpegs} JPEG, {resampled} small image rasters, {translucent} translucent canvas, {os_fonts} os-fonts-with-dir",
        worst.0,
        worst.1
    );
    assert_eq!(differences + over, 0, "the Document API differs from Go");
}
