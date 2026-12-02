//! Differential test of the paint code against Go (parity unit 1: the
//! Device op stream). Go `pkg/omnidoc/paintrecord_test.go` records the
//! Device calls of `paint.PaintPage` for laid out HTML pages:
//!
//!     OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/internal/layout/css -run TestRecordPagedLayouts
//!     OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/omnidoc -run TestRecordPaintOps
//!     OMNIDOC_RECORD_DIR=/abs/dir cargo test --release -p omnidoc-layout-paint --test paint -- --nocapture
//!
//! With no `OMNIDOC_RECORD_DIR` the test does nothing.
//!
//! The Rust side does the whole pipeline (parse, box generation, layout,
//! paint) on a recording Device. A surface for a blur (a shadow, a filter)
//! is rendered with the Rust raster backend; Go rendered it with the Go
//! rasterizer, so the image that is drawn from it is compared with a
//! tolerance.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

use omnidoc_css::Media;
use omnidoc_html::Document;
use omnidoc_layout_css::{build, propagate_canvas_background, Engine, PagedConfig};
use omnidoc_layout_font::FaceCache;
use omnidoc_layout_paint::paint_page;
use omnidoc_odr::{compare_with, Recorder};
use omnidoc_render::{Device, Matrix, Pixmap, Rgba8};
use omnidoc_resource::DirLoader;

/// PARITY-CONTRACT.md: a coordinate of the op stream can differ by 1e-6
/// device pixels.
const TOLERANCE: f64 = 1e-6;
/// The mean difference of an image that comes from a rasterized surface.
const IMAGE_TOLERANCE: f64 = 1.0;
const SCALE: f64 = 1.5;

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> &'a [u8] {
        let (head, tail) = self.0.split_at(n);
        self.0 = tail;
        head
    }
    fn flag(&mut self) -> bool {
        self.take(1)[0] != 0
    }
    fn u32(&mut self) -> u32 {
        u32::from_le_bytes(self.take(4).try_into().unwrap())
    }
    fn bytes(&mut self) -> &'a [u8] {
        let n = self.u32() as usize;
        self.take(n)
    }
}

/// Renders an offscreen surface with the raster backend.
fn render_offscreen(size: (u32, u32), paint: &mut dyn FnMut(&mut dyn Device)) -> Option<Pixmap> {
    let mut dev = omnidoc_raster::RasterDevice::new(size.0, size.1, Rgba8::default())?;
    paint(&mut dev);
    Some(dev.finish())
}

#[test]
fn paint() {
    let Some(dir) = std::env::var_os("OMNIDOC_RECORD_DIR") else {
        eprintln!("paint: skipped (OMNIDOC_RECORD_DIR is not set)");
        return;
    };
    let path = std::path::Path::new(&dir).join("paint-cases.bin");
    let file = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let mut r = Reader(&file);
    assert_eq!(r.take(6), b"OPTV1\0");
    let showcase = DirLoader {
        base: concat!(env!("CARGO_MANIFEST_DIR"), "/../../../testdata/htmldoc").into(),
    };
    let faces = Arc::new(FaceCache::new());
    let only: Option<u32> = std::env::var("PAINT_DOC").ok().and_then(|v| v.parse().ok());

    let documents = r.u32();
    let (mut compared, mut pages_compared, mut ops) = (0usize, 0usize, 0usize);
    let mut unported: BTreeMap<&'static str, usize> = BTreeMap::new();
    let mut differences = Vec::new();
    for d in 0..documents {
        let src = r.bytes();
        let with_loader = r.flag();
        if !r.flag() || !r.flag() {
            continue; // Go did not parse the document, or did not record it
        }
        let go_pages: Vec<(u32, &[u8])> = (0..r.u32()).map(|_| (r.u32(), r.bytes())).collect();
        if only.is_some_and(|o| o != d) {
            continue;
        }
        let doc = Document::parse(src).expect("Go parses the document");
        let loader = with_loader.then_some(&showcase as &dyn omnidoc_resource::ResourceLoader);
        let mut tree = build(&doc, loader, Media::Print, None);
        propagate_canvas_background(&mut tree.root);
        let mut engine = Engine::new(faces.clone(), loader, None);
        engine.set_author_sheets(tree.author_sheets.clone());
        let cfg = PagedConfig {
            paged: true,
            fallback_w: 420.0,
            fallback_h: 300.0,
            explicit_size: false,
            pages: tree.pages.clone(),
            running: Some(&tree.running),
        };
        let pages = engine.layout_paged_doc(&tree.root, &cfg);
        if !engine.unported.is_empty() {
            for feature in &engine.unported {
                *unported.entry(feature).or_default() += 1;
            }
            continue;
        }
        compared += 1;
        for (pi, (go_logs, odr)) in go_pages.iter().enumerate() {
            let want =
                omnidoc_odr::parse(odr).unwrap_or_else(|e| panic!("document {d} page {pi}: {e}"));
            pages_compared += 1;
            ops += want.ops.len();
            let Some(page) = pages.pages.get(pi) else {
                differences.push(format!("document {d}: no page {pi}"));
                break;
            };
            let logs = AtomicU32::new(0);
            let logf = |m: &str| {
                logs.fetch_add(1, Ordering::Relaxed);
                if only.is_some() {
                    eprintln!("  log: {m}");
                }
            };
            let mut dev = Recorder::new(want.width, want.height);
            dev.offscreen = Some(render_offscreen);
            paint_page(&mut dev, page, Matrix::scale(SCALE, SCALE), Some(&logf));
            let rust_logs = logs.load(Ordering::Relaxed);
            if let Err(e) = compare_with(&want.ops, &dev.ops, TOLERANCE, IMAGE_TOLERANCE) {
                differences.push(format!("document {d} page {pi}: {e}"));
            } else if want.ops.len() != dev.ops.len() {
                differences.push(format!(
                    "document {d} page {pi}: go {} ops, rust {}",
                    want.ops.len(),
                    dev.ops.len()
                ));
            } else if rust_logs != *go_logs {
                differences.push(format!(
                    "document {d} page {pi}: go logs {go_logs} messages, rust {rust_logs}"
                ));
            }
        }
    }
    eprintln!(
        "paint: {documents} documents, {compared} compared ({pages_compared} pages, {ops} ops), {} differences; not compared: {unported:?}",
        differences.len()
    );
    for d in differences.iter().take(40) {
        eprintln!("  {d:.400}");
    }
    assert!(
        differences.is_empty(),
        "{} pages differ from Go",
        differences.len()
    );
}
