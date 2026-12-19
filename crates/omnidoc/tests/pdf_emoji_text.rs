//! An emoji is painted as colour layers (COLR) or as an image (CBDT,
//! sbix), which are not text. The PDF writer also writes it as text that
//! is not seen (render mode 3), so that the text of a PDF that omnidoc
//! writes has its emoji.

use std::sync::Arc;

use omnidoc::{Document, Format, MarkdownOptions, OpenOptions, PdfOptions};

/// The text of the PDF that an HTML paragraph in `family` gives.
fn round_trip(family: &str, text: &str) -> String {
    let fonts = concat!(env!("CARGO_MANIFEST_DIR"), "/../../testdata/gen/fonts");
    let provider = Arc::new(omnidoc_layout_font::DiskFontProvider { dir: fonts.into() });
    let html = format!("<p style=\"font-family: '{family}'; font-size: 24pt\">{text}</p>");
    let doc = Document::open_bytes_as(
        Format::Html,
        html.into_bytes(),
        OpenOptions::new()
            .bundled_fonts()
            .system_font_provider(provider),
    )
    .expect("the HTML opens");
    let mut pdf = Vec::new();
    doc.write_pdf(&mut pdf, &PdfOptions::default())
        .expect("the PDF writes");
    let doc = Document::open_bytes(pdf, OpenOptions::new().bundled_fonts()).expect("the PDF opens");
    let mut out = Vec::new();
    doc.write_text(&mut out, &MarkdownOptions::default())
        .expect("the text writes");
    String::from_utf8(out).expect("UTF-8")
}

// The five code points of the fixtures. They have no U+FE0F and no
// ZWJ sequences: the ToUnicode map of a cluster of more than one code
// point is tested in `omnidoc-pdfwrite` (`colour_glyph_cluster_is_text`).
const EMOJI: &str = "\u{1F600}\u{1F389}\u{2764}\u{1F44D}\u{1F31F}";

#[test]
fn colr_emoji_extract_from_the_pdf() {
    let text = round_trip("NotoColorEmoji-COLRv1", EMOJI);
    assert_eq!(text.trim(), EMOJI, "{text:?}");
}

#[test]
fn bitmap_emoji_extract_from_the_pdf() {
    let text = round_trip("NotoColorEmoji-CBDT", EMOJI);
    assert_eq!(text.trim(), EMOJI, "{text:?}");
}
