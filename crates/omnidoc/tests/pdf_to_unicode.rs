//! A code of a `/ToUnicode` CMap can map to more than one character: a
//! ligature (`fi`), or an emoji sequence that the font draws as one glyph
//! (a ZWJ sequence, a flag, a skin tone). The text extraction gives all of
//! the characters.

use omnidoc::{Document, MarkdownOptions, OpenOptions};

/// A one-page PDF with the font `/F0` (Helvetica, not embedded, with the
/// `/ToUnicode` CMap `cmap`) and the content stream `content`.
fn pdf(cmap: &str, content: &str) -> Vec<u8> {
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F0 5 0 R >> >> /Contents 4 0 R >>"
            .to_string(),
        format!(
            "<< /Length {} >>\nstream\n{content}endstream",
            content.len()
        ),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /ToUnicode 6 0 R >>".to_string(),
        format!("<< /Length {} >>\nstream\n{cmap}endstream", cmap.len()),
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

const CMAP: &str = "/CIDInit /ProcSet findresource begin 12 dict begin begincmap\n\
    1 begincodespacerange <00> <FF> endcodespacerange\n\
    4 beginbfchar\n\
    <58> <00660069>\n\
    <59> <D83DDC68200DD83DDC69200DD83DDC67>\n\
    <5A> <D83CDDEFD83CDDF5>\n\
    <5B> <2764FE0F>\n\
    endbfchar\n\
    1 beginbfrange <5C> <5D> <00660066> endbfrange\n\
    endcmap end end\n";

#[test]
fn a_code_gives_all_of_its_characters() {
    let content = "BT /F0 12 Tf 72 700 Td (aXb Y Z [ \\\\]) Tj ET\n";
    assert_eq!(
        text(pdf(CMAP, content)),
        "afib \u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467} \u{1F1EF}\u{1F1F5} \u{2764}\u{FE0F} fffg"
    );
}
