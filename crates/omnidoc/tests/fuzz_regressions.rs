//! The inputs that the fuzz targets of `omnidoc` found, replayed with the
//! call of the target. A file is `<target>-<n>.bin`; each must open and
//! write, or give an `Err`, never panic.

use std::path::{Path, PathBuf};

use omnidoc::{ConvertOptions, Document, Format, OpenOptions};

/// The regression files of `target`, in name order.
fn inputs(target: &str) -> Vec<PathBuf> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fuzz_regressions");
    let prefix = format!("{target}-");
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with(&prefix) && n.ends_with(".bin"))
        })
        .collect();
    files.sort();
    files
}

/// The bytes of the regression file `name` (`<target>-<n>`).
fn input(name: &str) -> Vec<u8> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fuzz_regressions");
    std::fs::read(dir.join(format!("{name}.bin"))).unwrap()
}

/// The body of an `open_*` target: open `data` as `format`; when that
/// works, decode its images and write the text of the document.
fn open_and_write(format: Format, data: Vec<u8>) {
    let Ok(doc) = Document::open_bytes_as(format, data, OpenOptions::new()) else {
        return;
    };
    doc.decode_images();
    let _ = doc.write(
        &mut std::io::sink(),
        Format::Text,
        &ConvertOptions::default(),
    );
}

// Variants of a scanned page (a JBIG2 image of 2550 x 3305 pixels at one
// bit) that took 5 s to 30 s in the fuzz build before the one-bit image
// fixes of the raster and image extraction code. In open_pdf-4 the symbol
// data is damaged: hayro-jbig2 0.4 read 2^32 empty height classes of a
// symbol dictionary past the end of its data (28 s natively, a timeout in
// the fuzz build). In open_pdf-5 the symbol data is cut short: its symbol
// dictionary decoded 2.8 billion pixels of symbols past the end of its data
// within the work budget (37 s in the fuzz build) until the decoder got a
// memory limit.
#[test]
fn open_pdf_inputs_write_text() {
    assert_eq!(inputs("open_pdf").len(), 6);
    for n in 1..=5 {
        open_and_write(Format::Pdf, input(&format!("open_pdf-{n}")));
    }
}

// jbig2-scan.pdf with /Width 22550: an image of 74.5 Mpx (under the decoder
// cap), whose decode and PNG encode took 16 s in the fuzz build, linear in
// its pixels. The fuzz targets set an image pixel limit of 9 Mpx, so the
// image is dropped before any decode.
#[test]
fn open_pdf_image_over_the_fuzz_pixel_limit_is_not_decoded() {
    let opts = OpenOptions::new().image_pixel_limit(9_000_000);
    let doc = Document::open_bytes_as(Format::Pdf, input("open_pdf-6"), opts).unwrap();
    assert_eq!(doc.decode_images(), 0);
}

// An .xls of 11 KB with a cell at row 25857: its used range is 310 284
// bordered cells, which took 231 s in the fuzz build. The fuzz targets set
// a sheet cell budget of 3 000 cells, so the open fails at once.
#[test]
fn open_xls_inputs_over_the_fuzz_cell_budget_do_not_open() {
    let files = inputs("open_xls");
    assert_eq!(files.len(), 1);
    for file in files {
        let opts = OpenOptions::new().sheet_cell_budget(3_000);
        let res = Document::open_bytes_as(Format::Xls, std::fs::read(&file).unwrap(), opts);
        let err = res.err().expect("over the budget");
        assert!(format!("{err:?}").contains("GridTooLarge"), "{err:?}");
    }
}

// The first 64 KiB of an HTML page of 85 KB where an unclosed tag in a
// `white-space: nowrap` block made the rest of the page one unbreakable
// run. The line breaker searched the whole run again for each glyph past
// the width: 2.5 s natively, over 250 s in the fuzz build for the full page.
#[test]
fn open_html_inputs_write_text() {
    let files = inputs("open_html");
    assert_eq!(files.len(), 1);
    for file in files {
        open_and_write(Format::Html, std::fs::read(&file).unwrap());
    }
}

// A lossless WebP of 44 bytes and 13319 x 9633 pixels. Its open took 45 s
// in the fuzz build when the layout decoded the pixels to get the size.
#[test]
fn open_webp_inputs_write_text() {
    let files = inputs("open_webp");
    assert_eq!(files.len(), 1);
    for file in files {
        open_and_write(Format::WebP, std::fs::read(&file).unwrap());
    }
}

// A DOCX with 113 bytes put in, so that detection gives `Unknown`: byte 0
// (11) of the target selects the SVG writer and the Markdown reader. The
// 28 KB of binary as Markdown draw 16 724 glyphs; the SVG writer wrote each
// glyph as path data again to find its definition, 10.5 s in the fuzz
// build.
#[test]
fn convert_write_inputs_write_svg() {
    assert_eq!(inputs("convert_write").len(), 2);
    let data = input("convert_write-1");
    let (&selector, rest) = data.split_first().unwrap();
    assert_eq!(selector, 11);
    assert_eq!(omnidoc::detect_format(rest, ""), Format::Unknown);
    let opts = OpenOptions::new().sheet_cell_budget(3_000);
    let Ok(doc) = Document::open_bytes_as(Format::Markdown, rest.to_vec(), opts) else {
        return;
    };
    let _ = doc.write(
        &mut std::io::sink(),
        Format::Svg,
        &ConvertOptions::default(),
    );
}

// Licence text with tabs put in, so that detection gives `Unknown`: byte 0
// (59) selects the WebP writer and the TSV reader. Its first row has 47
// fields and the other rows one or two; the reader pads each row to the
// widest, and the 527 x 47 bordered cells took 11 s in the fuzz build. The
// fuzz cell budget of 3 000 now counts them, so the open fails at once.
#[test]
fn convert_write_tsv_over_the_fuzz_cell_budget_does_not_open() {
    let data = input("convert_write-2");
    let (&selector, rest) = data.split_first().unwrap();
    assert_eq!(selector, 59);
    assert_eq!(omnidoc::detect_format(rest, ""), Format::Unknown);
    let opts = OpenOptions::new().sheet_cell_budget(3_000);
    let res = Document::open_bytes_as(Format::Tsv, rest.to_vec(), opts);
    let err = res.err().expect("over the budget");
    assert_eq!(grid_too_large(&err), Some((527, 47, 3000)), "{err:?}");
}

/// The `GridTooLarge` error in the source chain of `err`, as (rows, cols,
/// limit).
fn grid_too_large(err: &omnidoc::Error) -> Option<(usize, usize, usize)> {
    let mut cause: Option<&(dyn std::error::Error + 'static)> = Some(err);
    while let Some(e) = cause {
        match e.downcast_ref::<omnidoc_xlsx::Error>() {
            Some(omnidoc_xlsx::Error::GridTooLarge { rows, cols, limit }) => {
                return Some((*rows, *cols, *limit))
            }
            _ => cause = e.source(),
        }
    }
    None
}
