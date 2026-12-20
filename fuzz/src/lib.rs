//! Shared bodies of the fuzz targets.

use std::num::NonZeroU32;

use omnidoc::{ConvertOptions, Document, Format, ImageOptions, OpenOptions, RasterOptions};

/// The output formats of `convert_write`, selected by the first input byte.
pub const WRITERS: [Format; 15] = [
    Format::Pdf,
    Format::Docx,
    Format::Markdown,
    Format::Text,
    Format::Csv,
    Format::Tsv,
    Format::Xlsx,
    Format::Rtf,
    Format::Pptx,
    Format::Epub,
    Format::Html,
    Format::Svg,
    Format::Png,
    Format::Jpeg,
    Format::WebP,
];

/// Opens `data` as `format`; when that works, runs the writer for `to` on
/// the result. An `Err` is a correct answer for hostile input; only a panic,
/// a hang or a memory blow-up is a finding.
pub fn open_and_write(format: Format, to: Format, data: &[u8]) {
    let Ok(doc) = Document::open_bytes_as(format, data.to_vec(), open_options()) else {
        return;
    };
    // The text writer drops the images of a PDF and does not decode them;
    // the decode here keeps the PDF image decoders in the targets.
    doc.decode_images();
    let _ = doc.write(&mut std::io::sink(), to, &ConvertOptions::default());
}

/// The most cells that the sheets of one input may lay out in the fuzz
/// targets.
const SHEET_CELL_BUDGET: usize = 3_000;

/// The most pixels of an image of the structure of a PDF in the fuzz
/// targets. A declared image of 22550 x 3305 pixels (a 9 KB PDF) took 16 s
/// for one run in the fuzz build, linear in its pixels (decode, upright,
/// PNG encode, about 215 ns a pixel). 9 Mpx keeps a US Letter page at 300
/// dpi (2550 x 3305, 8.4 Mpx, the scanned page of jbig2-scan.pdf), so the
/// JBIG2 seeds stay decoded. Over the limit the image is dropped with a
/// warning, which is code that the default does not run.
const IMAGE_PIXEL_LIMIT: u64 = 9_000_000;

/// The bytes that a JBIG2 image may hold for its dictionaries in the fuzz
/// targets (the default is 32 MiB). A damaged dictionary decodes symbols
/// until the memory limit; for a page of 2550 x 3305 that took 4.0 to 5.4 s
/// for one run in the fuzz build with 32 MiB, and 2.2 s with 16 MiB.
const JBIG2_DICTIONARY_BYTES: usize = 16 << 20;

/// The options of each open: the defaults, with a sheet cell budget of
/// `SHEET_CELL_BUDGET`. Each place of the used range of a sheet is a
/// bordered table cell, and one laid-out cell costs about 1.2 ms in the
/// fuzz build (linear in the cells, with no fault in the code): the first
/// 128 rows of a 77-column sheet (45 KB, 9856 cells) took 11.7 s for one
/// run. 3 000 cells is about 3.6 s, under the 5 s bound of one run. Over
/// the budget the open fails with `GridTooLarge`, which is code that the
/// default does not run. The images of a PDF have the limit
/// `IMAGE_PIXEL_LIMIT`, and a JBIG2 image `JBIG2_DICTIONARY_BYTES`.
fn open_options() -> OpenOptions {
    OpenOptions::new()
        .sheet_cell_budget(SHEET_CELL_BUDGET)
        .image_pixel_limit(IMAGE_PIXEL_LIMIT)
        .jbig2_dictionary_bytes(JBIG2_DICTIONARY_BYTES)
}

/// The worker path: detect the format, then run the writer that byte 0
/// selects.
pub fn convert_write(data: &[u8]) {
    let Some((selector, rest)) = data.split_first() else {
        return;
    };
    let to = WRITERS[usize::from(*selector) % WRITERS.len()];
    let Some(doc) = convert_open(*selector, rest) else {
        return;
    };
    let _ = doc.write(&mut std::io::sink(), to, &convert_options());
}

/// The input formats of `convert_write` that detection cannot know: they
/// have no magic bytes, and a host names them by the file name.
pub const TEXT_READERS: [Format; 4] = [Format::Markdown, Format::Text, Format::Csv, Format::Tsv];

/// The open of `convert_write`: the detected format; when detection gives
/// `Unknown`, the text reader that `selector / 15` selects (`% 4`), in place
/// of the file name of a host.
fn convert_open(selector: u8, data: &[u8]) -> Option<Document> {
    let format = match omnidoc::detect_format(data, "") {
        Format::Unknown => {
            let i = usize::from(selector) / WRITERS.len() % TEXT_READERS.len();
            TEXT_READERS[i]
        }
        format => format,
    };
    Document::open_bytes_as(format, data.to_vec(), open_options()).ok()
}

/// The largest raster of the image writers in `convert_write`.
const MAX_RASTER_PX: Option<NonZeroU32> = NonZeroU32::new(512);

/// The options of `convert_write`: the defaults, with a raster of the image
/// writers that fits in `MAX_RASTER_PX`. A page at the default 150 dpi has
/// 2 million pixels, and its PNG or JPEG encoding alone took 3 to 7 s for
/// one run in the fuzz build, with no fault in the code. The fit to the
/// largest raster is code that the default does not run.
fn convert_options() -> ConvertOptions {
    let raster = RasterOptions {
        max_width_px: MAX_RASTER_PX,
        max_height_px: MAX_RASTER_PX,
        ..RasterOptions::default()
    };
    ConvertOptions {
        image: ImageOptions {
            raster,
            ..ImageOptions::default()
        },
        ..ConvertOptions::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Text formats have no magic bytes, so detection gives `Unknown`; the
    /// selector byte names the format, as a host names it by the file
    /// name. The seeds of these formats did not reach a reader.
    #[test]
    fn convert_write_opens_text_by_the_selector() {
        let md = b"# Title\n\nSome *text*.\n";
        let csv = b"a,b\n1,2\n";
        for (selector, data, want) in [
            (0u8, &md[..], Format::Markdown),
            (14, &md[..], Format::Markdown),
            (15, &md[..], Format::Text),
            (30, &csv[..], Format::Csv),
            (45, &csv[..], Format::Tsv),
            (60, &md[..], Format::Markdown),
        ] {
            let doc = convert_open(selector, data);
            assert_eq!(doc.map(|d| d.format()), Some(want), "selector {selector}");
        }
    }

    /// A detected format keeps its reader whatever the selector.
    #[test]
    fn convert_write_keeps_a_detected_format() {
        let html = b"<!DOCTYPE html><p>x</p>";
        let doc = convert_open(15, html);
        assert_eq!(doc.map(|d| d.format()), Some(Format::Html));
    }
}
