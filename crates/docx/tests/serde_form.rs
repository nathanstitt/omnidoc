//! The JSON form of the document model (feature `serde`): a round trip for
//! each real document, the pinned form, the bytes as base64, and the refusal
//! of a stray key.
#![cfg(feature = "serde")]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use omnidoc_docx::{
    Block, BreakKind, Color, Comment, Document, Drawing, Hyperlink, LayoutPart, LevelOverride,
    NoteSep, Notes, NumFmt, NumInstance, NumLevel, Numbering, ParaChild, Paragraph, Revision,
    RevisionKind, Run, RunContent, RunProps, Style, Styles, Table, TableCell, TableRow, TableWidth,
    Twips, Wrap,
};

/// A node that the crate makes only by reading: `AlternateContent` has no
/// public constructor, so its form is the way in.
fn alternate_content() -> RunContent {
    serde_json::from_value(serde_json::json!({
        "type": "alternateContent",
        "value": "<mc:AlternateContent/>"
    }))
    .unwrap()
}

/// An unknown element: `RawXml` has no public constructor either; its form
/// is a JSON string.
fn raw(xml: &str) -> omnidoc_docx::RawXml {
    serde_json::from_value(serde_json::json!(xml)).unwrap()
}

/// Kept markup: `Kept` has no public constructor; its form is an object of
/// texts.
fn kept(frame: bool) -> Option<Box<omnidoc_docx::Kept>> {
    let frame = frame.then(|| {
        serde_json::json!({
            "xml": "<w:drawing><wp:inline/></w:drawing>",
            "read": {
                "relId": "rId1",
                "widthEmu": 1,
                "heightEmu": 2,
                "anchored": false,
                "alignH": "",
                "description": "",
                "title": ""
            }
        })
    });
    serde_json::from_value(serde_json::json!({
        "attrs": " w14:paraId=\"1A2B\"",
        "props": ["<w:keepNext/>"],
        "propsRead": [],
        "lead": "",
        "tail": "",
        "sdt": [{
            "id": 1,
            "open": "<w:sdt><w:sdtContent>",
            "close": "</w:sdtContent></w:sdt>"
        }],
        "frame": frame
    }))
    .unwrap()
}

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
        kept: None,
    };
    doc.body.push(Block::Paragraph(Paragraph {
        kept: kept(false),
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
                kept: kept(true),
                ..Drawing::default()
            }),
        ],
        ..Paragraph::default()
    }));
    let plain = |content: RunContent| {
        ParaChild::Run(Run {
            content,
            ..Run::default()
        })
    };
    doc.body.push(Block::Paragraph(Paragraph {
        content: vec![
            plain(alternate_content()),
            plain(RunContent::Break(BreakKind::Page)),
            plain(RunContent::NoteSep(NoteSep::Continuation)),
            plain(RunContent::FootnoteRef(1)),
            plain(RunContent::EndnoteRef(2)),
            plain(RunContent::CommentRef(3)),
            plain(RunContent::Unknown(raw("<w:lastRenderedPageBreak/>"))),
            ParaChild::Unknown(raw("<w:proofErr w:type=\"spellStart\"/>")),
            ParaChild::Revision(Revision {
                kind: RevisionKind::Delete,
                id: 7,
                author: "Ada".into(),
                date: "2024-01-02T00:00:00Z".into(),
                content: vec![ParaChild::Run(run("gone"))],
                kept: None,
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
    doc.body.push(Block::Unknown(raw(
        "<w:bookmarkStart w:id=\"0\" w:name=\"b\"/>",
    )));
    // An integer map key is a JSON string.
    doc.comments = Some(BTreeMap::from([(
        3,
        Comment {
            id: 3,
            author: "Ada".into(),
            ..Comment::default()
        },
    )]));
    doc.styles = Some(Styles {
        by_id: BTreeMap::from([(
            "Heading1".into(),
            Style {
                id: "Heading1".into(),
                name: "heading 1".into(),
                kind: "paragraph".into(),
                ..Style::default()
            },
        )]),
        default_para_id: "Normal".into(),
        ..Styles::default()
    });
    let level = NumLevel {
        format: NumFmt::LowerRoman,
        text: "%1.".into(),
        start: Some(1),
        ..NumLevel::default()
    };
    doc.numbering = Some(Numbering {
        abstract_nums: BTreeMap::from([(0, BTreeMap::from([(0, level.clone())]))]),
        instances: BTreeMap::from([(
            1,
            NumInstance {
                abstract_id: Some(0),
                overrides: BTreeMap::from([(
                    0,
                    LevelOverride {
                        level: Some(level),
                        start: Some(4),
                    },
                )]),
            },
        )]),
    });
    doc.footnotes = Some(Notes {
        by_id: BTreeMap::from([(1, vec![Block::Paragraph(Paragraph::default())])]),
        types_by_id: BTreeMap::from([(0, "separator".into())]),
        ..Notes::default()
    });
    doc.endnotes = Some(Notes::default());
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
        let data = std::fs::read(&path).unwrap();
        // The model with the kept markup too.
        for keep_unknown in [false, true] {
            let options = omnidoc_docx::ReadOptions { keep_unknown };
            let doc = Document::open_bytes_with(&data, options).unwrap();
            let text = serde_json::to_string(&doc).unwrap();
            let back: Document = serde_json::from_str(&text).unwrap();
            assert!(back == doc, "{} {keep_unknown}", path.display());
        }
    }
}

#[test]
fn the_form_is_pinned() {
    // After a model change, `OMNIDOC_UPDATE_GOLDEN=1 cargo test -p
    // omnidoc-docx --features serde` rewrites the file; the diff of the
    // file is the review of the change of the form.
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/serde_golden.json");
    if std::env::var_os("OMNIDOC_UPDATE_GOLDEN").is_some() {
        std::fs::write(&path, pretty(&fixed_document(true)) + "\n").unwrap();
    }
    let golden = std::fs::read_to_string(path).unwrap();
    assert_eq!(pretty(&fixed_document(true)), golden.trim_end());
    // The twin: one changed field changes the text.
    assert_ne!(pretty(&fixed_document(false)), golden.trim_end());
}

#[test]
fn the_relationships_of_a_part_round_trip_and_an_empty_set_is_left_out() {
    let rel = |id: &str| {
        BTreeMap::from([(
            id.to_string(),
            omnidoc_docx::Relationship {
                id: id.into(),
                target: "word/media/a.png".into(),
                external: false,
                kind: "http://schemas.openxmlformats.org/officeDocument/2006/relationships/image"
                    .into(),
            },
        )])
    };
    let mut doc = Document::default();
    doc.headers.insert(
        "rId1".into(),
        omnidoc_docx::HeaderFooter {
            rels: rel("rId1"),
            ..Default::default()
        },
    );
    doc.footnotes = Some(Notes {
        rels: rel("rId2"),
        ..Notes::default()
    });
    doc.comments = Some(BTreeMap::new());
    doc.comment_rels = rel("rId3");
    let value = serde_json::to_value(&doc).unwrap();
    assert_eq!(value["headers"]["rId1"]["rels"]["rId1"]["id"], "rId1");
    assert_eq!(value["footnotes"]["rels"]["rId2"]["id"], "rId2");
    assert_eq!(value["commentRels"]["rId3"]["id"], "rId3");
    let back: Document = serde_json::from_value(value).unwrap();
    assert!(back == doc);
    // The twin: no relationships, no key.
    let plain = serde_json::to_value(Document::default()).unwrap();
    assert!(plain.get("commentRels").is_none(), "{plain}");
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

#[test]
fn a_stray_key_in_an_enum_object_is_refused() {
    let with_value = serde_json::json!({"type": "text", "value": "x"});
    assert!(serde_json::from_value::<RunContent>(with_value.clone()).is_ok());
    let mut stray = with_value;
    stray["stray"] = 1.into();
    assert!(serde_json::from_value::<RunContent>(stray).is_err());
    let unit = serde_json::json!({"type": "left"});
    assert!(serde_json::from_value::<omnidoc_docx::Justify>(unit.clone()).is_ok());
    let mut stray = unit;
    stray["stray"] = 1.into();
    assert!(serde_json::from_value::<omnidoc_docx::Justify>(stray).is_err());
}

#[test]
fn a_missing_option_reads_as_none_and_a_missing_required_field_is_refused() {
    // `styles` of the source formatting has a byte form of its own, `body`
    // is required.
    let mut value = serde_json::to_value(fixed_document(true)).unwrap();
    let source = value["sourceFormatting"].as_object_mut().unwrap();
    source.remove("styles");
    let doc: Document = serde_json::from_value(value.clone()).unwrap();
    assert_eq!(doc, {
        let mut want = fixed_document(true);
        want.source_formatting = Default::default();
        want
    });
    // A plain `Option` field.
    value.as_object_mut().unwrap().remove("footnotes");
    let doc: Document = serde_json::from_value(value.clone()).unwrap();
    assert!(doc.footnotes.is_none());
    // A required field.
    value.as_object_mut().unwrap().remove("body");
    assert!(serde_json::from_value::<Document>(value).is_err());
}
