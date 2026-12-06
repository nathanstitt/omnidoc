//! The layout of a DOCX list with a nested level keeps the nested items.
//! The lowering puts the nested list in the box of its item; the item must
//! not stay an inline formatting context (CSS 2.1 9.2.1.1), or the layout
//! skips the nested list.

use std::path::Path;

use omnidoc::{ConvertOptions, Document, Format, OpenOptions};

#[test]
fn nested_list_items_are_laid_out() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../testdata/external/docx/ComplexNumberedLists.docx");
    let opts = ConvertOptions {
        bundled_fonts: true,
        ..Default::default()
    };
    let (pdf, log) = omnidoc_testlog::messages(|| {
        let doc = Document::open(&path.to_string_lossy(), OpenOptions::new().bundled_fonts())
            .expect("the DOCX opens");
        let mut pdf = Vec::new();
        doc.write(&mut pdf, Format::Pdf, &opts).expect("PDF");
        pdf
    });
    assert!(
        !log.iter().any(|m| m.contains("non-inline child")),
        "log: {log:?}"
    );
    let doc = Document::open_bytes_as(Format::Pdf, pdf, OpenOptions::new()).expect("the PDF opens");
    let mut text = Vec::new();
    doc.write(&mut text, Format::Text, &opts).expect("text");
    let text = String::from_utf8(text).expect("UTF-8");
    for item in ["Entry #2, with children", "2-a", "2-b", "2-c", "Entry #3"] {
        assert!(text.contains(item), "{item:?} is missing in:\n{text}");
    }
}
