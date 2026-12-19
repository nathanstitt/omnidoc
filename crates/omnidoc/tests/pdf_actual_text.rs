//! The PDF structure extraction reads the `/ActualText` of a marked-content
//! sequence (ISO 32000-1 14.9.4) in place of the text of its glyphs.

use omnidoc::{Document, MarkdownOptions, OpenOptions};

/// A one-page PDF with the font `/F0` (Helvetica, not embedded), the
/// property list `/P0` (`props`) and the content stream `content`.
fn pdf(props: &str, content: &str) -> Vec<u8> {
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F0 5 0 R >> /Properties << /P0 {props} >> >> /Contents 4 0 R >>"
        ),
        format!(
            "<< /Length {} >>\nstream\n{content}endstream",
            content.len()
        ),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
    ];
    let mut out = b"%PDF-1.7\n".to_vec();
    let mut offsets = Vec::new();
    for (i, o) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n{o}\nendobj\n", i + 1).as_bytes());
    }
    let xref = out.len();
    let size = objects.len() + 1;
    out.extend_from_slice(format!("xref\n0 {size}\n0000000000 65535 f \n").as_bytes());
    for off in offsets {
        out.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(
        format!("trailer\n<< /Size {size} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n").as_bytes(),
    );
    out
}

fn text(pdf: Vec<u8>) -> String {
    let doc = Document::open_bytes(pdf, OpenOptions::new().bundled_fonts()).expect("the PDF opens");
    let mut buf = Vec::new();
    doc.write_text(&mut buf, &MarkdownOptions::default())
        .expect("the text writes");
    String::from_utf8(buf).expect("UTF-8").trim().to_string()
}

/// A UTF-16BE `/ActualText` replaces the text of its glyphs; an empty one
/// gives no text; a span with no `/ActualText` and a `BMC` keep the text.
#[test]
fn actual_text_replaces_the_glyphs() {
    let content = "BT /F0 12 Tf 72 700 Td \
                   /Span << /ActualText <FEFF006600660069> >> BDC (X) Tj EMC \
                   (ce) Tj \
                   /Span << /ActualText () >> BDC (Z) Tj EMC \
                   /Span << /Lang (en) >> BDC ( and) Tj EMC \
                   /Artifact BMC ( more) Tj EMC ET\n";
    assert_eq!(text(pdf("<< >>", content)), "ffice and more");
}

/// A named property list of the page resources, and a PDFDocEncoding
/// string.
#[test]
fn named_property_list_gives_the_actual_text() {
    let content = "BT /F0 12 Tf 72 700 Td (A) Tj /Span /P0 BDC (B) Tj EMC (C) Tj ET\n";
    assert_eq!(
        text(pdf("<< /ActualText (\\215x\\216) >>", content)),
        "A\u{201C}x\u{201D}C"
    );
}

/// The glyphs of a right-to-left cluster are in visual order, and its
/// `/ActualText` is in logical order: the extraction keeps that order.
#[test]
fn right_to_left_actual_text_stays_logical() {
    // The word shin, lamed with dagesh, drawn from left to right: first
    // the lamed cluster (two glyphs for a letter and its mark), then the
    // shin.
    let content = "BT /F0 12 Tf 72 700 Td \
                   /Span << /ActualText <FEFF05DC05BC> >> BDC (ab) Tj EMC \
                   /Span << /ActualText <FEFF05E9> >> BDC (cd) Tj EMC ET\n";
    assert_eq!(text(pdf("<< >>", content)), "\u{05E9}\u{05DC}\u{05BC}");
}
