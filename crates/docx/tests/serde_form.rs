//! The JSON form of the document model (feature `serde`): a round trip for
//! each real document, the pinned form, the bytes as base64, and the refusal
//! of a stray key.
#![cfg(feature = "serde")]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use omnidoc_docx::{
    Block, Color, Comment, Document, Drawing, Hyperlink, LayoutPart, ParaChild, Paragraph, Run,
    RunContent, RunProps, Table, TableCell, TableRow, TableWidth, Twips, Wrap,
};

fn fixtures() -> Vec<PathBuf> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/external/docx");
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "docx"))
        .collect();
    files.sort();
    files
}

/// A small document made of fixed values: one of each kind of node that has
/// a shape of its own in the form.
fn fixed_document(bold: bool) -> Document {
    let mut doc = Document::default();
    let run = |text: &str| Run {
        props: RunProps {
            bold: Some(bold),
            color: Some(Color {
                r: 255,
                g: 0,
                b: 16,
            }),
            ..RunProps::default()
        },
        content: RunContent::Text(text.into()),
    };
    doc.body.push(Block::Paragraph(Paragraph {
        content: vec![
            ParaChild::Run(run("Hello")),
            ParaChild::CommentStart(3),
            ParaChild::Hyperlink(Hyperlink {
                rel_id: "rId2".into(),
                target: "https://example.com/".into(),
                runs: vec![run("link")],
                ..Hyperlink::default()
            }),
            ParaChild::Drawing(Drawing {
                rel_id: "rId1".into(),
                width_emu: 914_400,
                height_emu: 457_200,
                anchored: true,
                wrap: Some(Wrap::TopAndBottom),
                ..Drawing::default()
            }),
        ],
        ..Paragraph::default()
    }));
    let mut table = Table::default();
    table.grid.push(Twips(4000));
    table.props.width = Some(TableWidth::Pct(2500));
    table.rows.push(TableRow {
        cells: vec![TableCell::default()],
        ..TableRow::default()
    });
    doc.body.push(Block::Table(table));
    // An integer map key is a JSON string.
    doc.comments = Some(BTreeMap::from([(
        3,
        Comment {
            id: 3,
            author: "Ada".into(),
            ..Comment::default()
        },
    )]));
    doc.media
        .insert("word/media/a.png".into(), vec![0, 1, 2, 250, 255]);
    doc.layout_parts.insert(
        "word/theme/theme1.xml".into(),
        LayoutPart {
            content_type: "application/xml".into(),
            data: b"<a/>".to_vec(),
        },
    );
    doc
}

fn pretty(doc: &Document) -> String {
    serde_json::to_string_pretty(doc).unwrap()
}

#[test]
fn a_docx_model_round_trips_through_json() {
    let files = fixtures();
    assert!(files.len() >= 10, "{} fixtures", files.len());
    for path in files {
        let doc = Document::open(&path).unwrap();
        let text = serde_json::to_string(&doc).unwrap();
        let back: Document = serde_json::from_str(&text).unwrap();
        assert!(back == doc, "{}", path.display());
    }
}

#[test]
fn the_form_is_pinned() {
    // After a model change, `OMNIDOC_UPDATE_GOLDEN=1 cargo test -p
    // omnidoc-docx --features serde` rewrites the file; the diff of the
    // file is the review of the change of the form.
    if std::env::var_os("OMNIDOC_UPDATE_GOLDEN").is_some() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/serde_golden.json");
        std::fs::write(path, pretty(&fixed_document(true)) + "\n").unwrap();
    }
    let golden = include_str!("serde_golden.json");
    assert_eq!(pretty(&fixed_document(true)), golden.trim_end());
    // The twin: one changed field changes the text.
    assert_ne!(pretty(&fixed_document(false)), golden.trim_end());
}

#[test]
fn bytes_are_base64() {
    let doc = fixed_document(true);
    let value = serde_json::to_value(&doc).unwrap();
    let text = value["media"]["word/media/a.png"].as_str().unwrap();
    assert_eq!(STANDARD.decode(text).unwrap(), vec![0, 1, 2, 250, 255]);
    let part = value["layoutParts"]["word/theme/theme1.xml"]["data"]
        .as_str()
        .unwrap();
    assert_eq!(STANDARD.decode(part).unwrap(), b"<a/>");
    // Text that is not base64 is an error, not a silent empty value.
    let mut bad = value.clone();
    bad["media"]["word/media/a.png"] = "not base64!".into();
    assert!(serde_json::from_value::<Document>(bad).is_err());
}

#[test]
fn an_unknown_field_is_refused() {
    let mut value = serde_json::to_value(fixed_document(true)).unwrap();
    value["stray"] = true.into();
    assert!(serde_json::from_value::<Document>(value).is_err());
    let mut nested = serde_json::to_value(fixed_document(true)).unwrap();
    nested["section"]["stray"] = 1.into();
    assert!(serde_json::from_value::<Document>(nested).is_err());
}
