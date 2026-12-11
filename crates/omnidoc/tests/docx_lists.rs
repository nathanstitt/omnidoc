//! The layout of a DOCX list with a nested level keeps the nested items.
//! The lowering puts the nested list in the box of its item; the item must
//! not stay an inline formatting context (CSS 2.1 9.2.1.1), or the layout
//! skips the nested list.

use std::path::Path;

use omnidoc::{ConvertOptions, Document, Format, OpenOptions};

/// Extract text from the native PDF so the assertions include the list markers.
fn rendered_text(fixture: &str) -> (String, Vec<String>) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../testdata/external/docx")
        .join(fixture);
    let opts = ConvertOptions {
        bundled_fonts: true,
        ..Default::default()
    };
    let (pdf, log) = omnidoc_testlog::messages(|| {
        let doc =
            Document::open(&path.to_string_lossy(), OpenOptions::new().bundled_fonts()).unwrap();
        let mut pdf = Vec::new();
        doc.write(&mut pdf, Format::Pdf, &opts).unwrap();
        pdf
    });
    let doc = Document::open_bytes_as(Format::Pdf, pdf, OpenOptions::new()).unwrap();
    let mut text = Vec::new();
    doc.write(&mut text, Format::Text, &opts).unwrap();
    (String::from_utf8(text).unwrap(), log)
}

#[test]
fn format_overrides_continue_the_list_counter() {
    let (text, _) = rendered_text("NumberingWOverrides.docx");
    let (_, entries) = text.split_once("ListFormatOverride").unwrap();
    assert_eq!(
        entries.split_whitespace().collect::<Vec<_>>(),
        ["1", "1", "B", "B", "C", "C", "A", "A", "B", "B", "4", "4"]
    );
}

#[test]
fn nested_list_items_are_laid_out() {
    let (text, log) = rendered_text("ComplexNumberedLists.docx");
    assert!(
        !log.iter().any(|m| m.contains("non-inline child")),
        "log: {log:?}"
    );
    for item in ["Entry #2, with children", "2-a", "2-b", "2-c", "Entry #3"] {
        assert!(text.contains(item), "{item:?} is missing in:\n{text}");
    }
}
