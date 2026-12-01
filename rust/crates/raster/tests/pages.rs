//! Differential test of the PDF path against Go, end to end (parity unit 1:
//! the Device op stream). Go `TestRecordDeviceOps` records the Device calls
//! of each fixture PDF page through the full Go pipeline (parser, fonts,
//! interpreter, images, shadings). This test runs the Rust pipeline on the
//! same PDFs and compares the op streams.
//!
//!     OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/omnidoc -run 'TestRecord(DeviceOps|ContentOps)'
//!     OMNIDOC_RECORD_DIR=/abs/dir cargo test -p omnidoc-raster --test pages -- --nocapture
//!
//! The PDFs come from the `content` directory of the content recorder.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use omnidoc_pdf::Document;
use omnidoc_raster::{run_page, Options};

/// PARITY-CONTRACT.md: 1e-6 device pixels for a coordinate. A JPEG image is
/// compared by luma (mean difference 3 at most): the Rust decoder
/// interpolates the chroma planes, as libjpeg does, and Go `image/jpeg`
/// repeats the chroma samples. All other images must be equal.
const TOLERANCE: f64 = 1e-6;
const JPEG_MEAN_TOLERANCE: f64 = 3.0;

#[test]
fn pages() {
    let Some(dir) = std::env::var_os("OMNIDOC_RECORD_DIR") else {
        eprintln!("pages: skipped (OMNIDOC_RECORD_DIR is not set)");
        return;
    };
    let dir = std::path::Path::new(&dir);
    let manifest = std::fs::read_to_string(dir.join("odr/manifest.tsv")).expect("odr/manifest.tsv");
    let (mut pages, mut ops, mut differences) = (0, 0, Vec::new());
    for line in manifest.lines() {
        let name = line.split('\t').next().unwrap_or("");
        // The PDF pages only (not DOCX, HTML or SVG).
        let pdf_name = if let Some(rest) = name.strip_prefix("pdf-") {
            format!("ext-{rest}")
        } else if name.starts_with("core-") {
            name.to_string()
        } else {
            continue;
        };
        let Ok(pdf) = std::fs::read(dir.join(format!("content/{pdf_name}.pdf"))) else {
            differences.push(format!("{name}: no content/{pdf_name}.pdf"));
            continue;
        };
        let page_index: usize = name
            .rsplit_once("-p")
            .and_then(|(_, n)| n.parse().ok())
            .unwrap_or(1)
            - 1;
        let odr = std::fs::read(dir.join(format!("odr/{name}.odr"))).expect("odr file");
        let want = omnidoc_odr::parse(&odr).unwrap_or_else(|e| panic!("{name}.odr: {e}"));
        let has_jpeg = pdf.windows(9).any(|w| w == b"DCTDecode");
        let image_tolerance = if has_jpeg { JPEG_MEAN_TOLERANCE } else { 0.0 };
        let doc = Arc::new(Document::parse(pdf).unwrap_or_else(|e| panic!("{pdf_name}.pdf: {e}")));
        let page = doc.page(page_index).unwrap();

        let logs = Arc::new(AtomicUsize::new(0));
        let counter = logs.clone();
        let opts = Options {
            dpi: 150.0,
            logf: Some(Arc::new(move |_: &str| {
                counter.fetch_add(1, Ordering::Relaxed);
            })),
            ..Default::default()
        };
        let mut dev = omnidoc_odr::Recorder::new(want.width, want.height);
        run_page(&doc, page, &mut dev, 150.0 / 72.0, &opts);

        // The bitmap entry point: the page must render, at the recorded size.
        let bitmap = omnidoc_raster::render_page(
            &doc,
            page,
            &Options {
                dpi: 150.0,
                ..Default::default()
            },
        )
        .unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(
            (bitmap.width, bitmap.height),
            (want.width, want.height),
            "{name}"
        );

        pages += 1;
        ops += want.ops.len();
        if let Err(e) = omnidoc_odr::compare_with(&want.ops, &dev.ops, TOLERANCE, image_tolerance) {
            differences.push(format!("{name}: {e}"));
        }
    }
    eprintln!(
        "pages: {pages} PDF pages, {ops} ops compared, {} differences",
        differences.len()
    );
    for d in &differences {
        eprintln!("  {d:.400}");
    }
    assert!(pages > 0, "no PDF page in the recording");
    assert!(
        differences.is_empty(),
        "{} pages differ from Go",
        differences.len()
    );
}
