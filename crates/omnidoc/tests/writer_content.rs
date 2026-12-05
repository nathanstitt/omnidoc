//! The structure writers keep all the content of the box tree. Each test is
//! a shape of the tree that a writer lost content of (a defect that the
//! port copied from Go, fixed after the port; `docs/port/PORTING.md`).

use omnidoc::{ConvertOptions, Document, Format, HtmlWriteOptions, OpenOptions};

/// The output of `html` written as `to`. For an output in a ZIP container,
/// the XML and XHTML parts, in archive order.
fn write(html: &str, to: Format) -> String {
    let doc = Document::open_bytes_as(Format::Html, html.as_bytes().to_vec(), OpenOptions::new())
        .expect("the HTML opens");
    let mut buf = Vec::new();
    // The conversion refuses HTML to HTML; the writer does not.
    let written = if to == Format::Html {
        doc.write_html(&mut buf, &HtmlWriteOptions::default())
    } else {
        doc.write(&mut buf, to, &ConvertOptions::default())
    };
    written.unwrap_or_else(|e| panic!("write {to}: {e}"));
    if !matches!(
        to,
        Format::Docx | Format::Pptx | Format::Epub | Format::Xlsx
    ) {
        return String::from_utf8(buf).expect("UTF-8 output");
    }
    let zip = omnidoc_zip::Archive::new(&buf).expect("a ZIP container");
    let mut out = String::new();
    for f in &zip.files {
        let name = String::from_utf8_lossy(&f.name);
        if name.ends_with(".xml") || name.ends_with(".xhtml") {
            let data = zip.read(f, 1 << 24).expect("the part reads");
            out.push_str(&String::from_utf8_lossy(&data));
            out.push('\n');
        }
    }
    out
}

/// The text of markup: each tag is a line break.
fn text_of(markup: &str) -> String {
    let mut out = String::with_capacity(markup.len());
    let mut in_tag = false;
    for c in markup.chars() {
        match c {
            '<' => in_tag = true,
            '>' if in_tag => {
                in_tag = false;
                out.push('\n');
            }
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    out
}

/// `words` are in the text of `to`, in this order.
fn assert_in_order(html: &str, to: Format, words: &[&str]) -> String {
    let text = text_of(&write(html, to));
    let mut from = 0;
    for w in words {
        match text[from..].find(w) {
            Some(at) => from += at + w.len(),
            None => panic!("{to}: {w:?} is missing or out of order in:\n{text}"),
        }
    }
    text
}

const LIST_WRITERS: [Format; 7] = [
    Format::Markdown,
    Format::Text,
    Format::Html,
    Format::Rtf,
    Format::Docx,
    Format::Pptx,
    Format::Epub,
];

/// A block next to a list item: the block is not dropped (rule
/// writer-list-siblings).
#[test]
fn list_container_keeps_other_children() {
    let html = "<body><p>alpha</p><li>beta</li><p>gamma</p></body>";
    for to in LIST_WRITERS {
        assert_in_order(html, to, &["alpha", "beta", "gamma"]);
    }
}

/// A block in a nested list, next to its items.
#[test]
fn nested_list_keeps_other_children() {
    let html = "<ul><li>one<ul><li>two</li><p>three</p><li>four</li></ul></li></ul>";
    for to in LIST_WRITERS {
        assert_in_order(html, to, &["one", "two", "three", "four"]);
    }
}

/// The blocks in a wrapper of a cell are blocks of the cell, not one glued
/// block (rule writer-cell-blocks).
#[test]
fn cell_blocks_in_a_wrapper() {
    let html = "<table><tr><td><p>one</p><div><p>two</p><p>three</p></div></td></tr></table>";
    for to in [
        Format::Csv,
        Format::Tsv,
        Format::Xlsx,
        Format::Markdown,
        Format::Text,
        Format::Html,
        Format::Rtf,
        Format::Epub,
        Format::Docx,
        Format::Pptx,
    ] {
        let text = assert_in_order(html, to, &["one", "two", "three"]);
        assert!(!text.contains("twothree"), "{to}: blocks glued in:\n{text}");
    }
}
