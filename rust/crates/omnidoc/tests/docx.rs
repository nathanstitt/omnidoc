//! Differential test of the DOCX frontend against Go: the pages and the
//! pixels of each document of `pkg/omnidoc/portdocxbox_test.go`
//! TestRecordDOCXFrontend. The reader and the lowering have their own
//! tests (omnidoc-docx tests/docx.rs, tests/docx_boxes.rs).
//!
//!     OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/omnidoc -run TestRecordDOCXFrontend
//!     OMNIDOC_RECORD_DIR=/abs/dir cargo test --release -p omnidoc --test docx -- --nocapture

mod common;

use omnidoc::Format;

#[test]
fn docx_frontend() {
    common::frontend("docx-frontend.bin", Format::Docx, None);
}

/// One case of docx-frontend.bin by index (`DOCX_CASE`): open and raster
/// it as the frontend test does, for a run with a memory cap.
#[test]
#[ignore]
fn docx_one_case() {
    use omnidoc::{Document, OpenOptions, RasterOptions};
    let (Ok(dir), Ok(index)) = (
        std::env::var("OMNIDOC_RECORD_DIR"),
        std::env::var("DOCX_CASE"),
    ) else {
        return;
    };
    let index: usize = index.parse().unwrap();
    let data = std::fs::read(format!("{dir}/docx-frontend.bin")).unwrap();
    let mut rest = &data[..];
    fn u32_at(b: &mut &[u8]) -> usize {
        let v = u32::from_le_bytes(b[..4].try_into().unwrap()) as usize;
        *b = &b[4..];
        v
    }
    fn bytes<'a>(b: &mut &'a [u8]) -> &'a [u8] {
        let n = u32_at(b);
        let out = &b[..n];
        *b = &b[n..];
        out
    }
    let n = u32_at(&mut rest);
    for i in 0..n {
        let name = String::from_utf8_lossy(bytes(&mut rest)).into_owned();
        bytes(&mut rest);
        u32_at(&mut rest);
        let input = bytes(&mut rest).to_vec();
        bytes(&mut rest);
        for _ in 0..u32_at(&mut rest) {
            u32_at(&mut rest);
            u32_at(&mut rest);
            bytes(&mut rest);
        }
        if i != index {
            continue;
        }
        eprintln!("case {i}: {name}");
        let Ok(doc) = Document::open_bytes_as(Format::Docx, input, OpenOptions::new()) else {
            return;
        };
        eprintln!("{} pages", doc.page_count());
        for ro in [
            RasterOptions {
                max_width_px: 160,
                max_height_px: 160,
                ..Default::default()
            },
            RasterOptions {
                dpi: 20.0,
                ..Default::default()
            },
        ] {
            let _ = doc.rasterize_page(0, &ro);
        }
        return;
    }
}
