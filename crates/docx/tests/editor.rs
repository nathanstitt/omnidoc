//! The editor: a save keeps each part whose rendering did not change with
//! its stored bytes, keeps the parts that the model does not read, and keeps
//! the elements that the model does not read in a part that it writes again.

use std::path::{Path, PathBuf};

use omnidoc_docx::{
    Block, Document, Drawing, Editor, ParaChild, Paragraph, ReadOptions, Run, RunContent,
};
use omnidoc_zip::Archive;

fn fixtures() -> Vec<PathBuf> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/external/docx");
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "docx"))
        .collect();
    files.sort();
    assert!(!files.is_empty());
    files
}

/// The entries of an archive in order: name and content.
fn entries(zip: &[u8]) -> Vec<(String, Vec<u8>)> {
    let archive = Archive::new(zip).unwrap();
    archive
        .files
        .iter()
        .map(|f| {
            (
                String::from_utf8(f.name.clone()).unwrap(),
                archive.read(f, 1 << 26).unwrap(),
            )
        })
        .collect()
}

fn entry(zip: &[u8], name: &str) -> Option<Vec<u8>> {
    entries(zip)
        .into_iter()
        .find(|(n, _)| n == name)
        .map(|(_, d)| d)
}

fn text(zip: &[u8], name: &str) -> String {
    String::from_utf8(entry(zip, name).unwrap()).unwrap()
}

fn zip_of(parts: &[(&str, &str)]) -> Vec<u8> {
    let (time, date) = omnidoc_zip::dos_time(2001, 2, 3, 4, 5, 6);
    let mut w = omnidoc_zip::Writer::new();
    for (name, data) in parts {
        w.add_deflated(name.as_bytes(), data.as_bytes(), time, date)
            .unwrap();
    }
    w.finish().unwrap()
}

const DOCUMENT: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:w14="http://schemas.microsoft.com/office/word/2010/wordml">
  <w:body>
    <w:p><w:r><w:t>First</w:t></w:r></w:p>
    <w:bookmarkStart w:id="0" w:name="kept"/>
    <w:p><w:r><w:t>Second</w:t><w:lastRenderedPageBreak/><w:t>Third</w:t></w:r><w14:marker w14:val="x"><w14:inner/></w14:marker></w:p>
    <w:sectPr><w:headerReference w:type="default" r:id="rId1"/><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720"/></w:sectPr>
  </w:body>
</w:document>"#;

/// A package written by hand (not by the writer), with a header, a theme, a
/// customXml part, properties that the model does not read, and elements
/// that the model does not read at body, paragraph and run level.
fn fixed_package() -> Vec<u8> {
    zip_of(&[
        (
            "[Content_Types].xml",
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/word/header1.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml"/><Override PartName="/word/theme/theme1.xml" ContentType="application/vnd.openxmlformats-officedocument.theme+xml"/><Override PartName="/customXml/itemProps1.xml" ContentType="application/vnd.openxmlformats-officedocument.customXmlProperties+xml"/><Override PartName="/docProps/core.xml" ContentType="application/vnd.openxmlformats-package.core-properties+xml"/></Types>"#,
        ),
        (
            "_rels/.rels",
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties" Target="docProps/core.xml"/></Relationships>"#,
        ),
        (
            "docProps/core.xml",
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>Fixed</dc:title></cp:coreProperties>"#,
        ),
        ("word/document.xml", DOCUMENT),
        (
            "word/_rels/document.xml.rels",
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/header" Target="header1.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/theme" Target="theme/theme1.xml"/><Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/customXml" Target="../customXml/item1.xml"/></Relationships>"#,
        ),
        (
            "word/header1.xml",
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:hdr xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:p><w:r><w:t>Head</w:t></w:r></w:p></w:hdr>"#,
        ),
        (
            "word/_rels/header1.xml.rels",
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"></Relationships>"#,
        ),
        (
            "word/theme/theme1.xml",
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" name="Fixed"/>"#,
        ),
        (
            "customXml/item1.xml",
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><data><v>1</v></data>"#,
        ),
        (
            "customXml/itemProps1.xml",
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><ds:datastoreItem xmlns:ds="http://schemas.openxmlformats.org/officeDocument/2006/customXml" ds:itemID="{1}"/>"#,
        ),
        (
            "customXml/_rels/item1.xml.rels",
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/customXmlProps" Target="itemProps1.xml"/></Relationships>"#,
        ),
    ])
}

/// The fixed package with its main part at `word/document2.xml`.
fn fixed_package_document2() -> Vec<u8> {
    let parts: Vec<(String, String)> = entries(&fixed_package())
        .into_iter()
        .map(|(name, data)| {
            let name = name.replace("document.xml", "document2.xml");
            let data = String::from_utf8(data)
                .unwrap()
                .replace("word/document.xml", "word/document2.xml");
            (name, data)
        })
        .collect();
    let parts: Vec<(&str, &str)> = parts
        .iter()
        .map(|(n, d)| (n.as_str(), d.as_str()))
        .collect();
    zip_of(&parts)
}

/// The text runs of the first paragraph of the body, mutable.
fn first_run(doc: &mut Document) -> &mut Run {
    let Some(Block::Paragraph(p)) = doc.body.first_mut() else {
        panic!("no first paragraph");
    };
    p.content
        .iter_mut()
        .find_map(|c| match c {
            ParaChild::Run(r) => Some(r),
            _ => None,
        })
        .unwrap()
}

fn edited(change: impl FnOnce(&mut Document)) -> (Vec<u8>, Vec<String>) {
    let mut editor = Editor::open(&fixed_package()).unwrap();
    let mut doc = editor.document().clone();
    change(&mut doc);
    editor.set_document(doc);
    let (saved, log) = omnidoc_testlog::messages(|| editor.save().unwrap());
    (saved, log)
}

// B3: the writer gives the same bytes for one model, so the editor can
// compare two renders.
#[test]
fn two_renders_are_equal() {
    let mut inputs: Vec<Vec<u8>> = fixtures()
        .iter()
        .map(|p| std::fs::read(p).unwrap())
        .collect();
    inputs.push(fixed_package());
    for data in inputs {
        for keep_unknown in [false, true] {
            let doc = Document::open_bytes_with(&data, ReadOptions { keep_unknown }).unwrap();
            let first = doc.to_bytes().unwrap();
            assert_eq!(first, doc.clone().to_bytes().unwrap());
            assert_eq!(first, doc.to_bytes().unwrap());
        }
    }
}

#[test]
fn an_unchanged_document_saves_its_stored_bytes() {
    let mut inputs: Vec<(String, Vec<u8>)> = fixtures()
        .iter()
        .map(|p| (p.display().to_string(), std::fs::read(p).unwrap()))
        .collect();
    inputs.push(("fixed".into(), fixed_package()));
    for (name, data) in inputs {
        let saved = Editor::open(&data).unwrap().save().unwrap();
        assert_eq!(entries(&saved), entries(&data), "{name}");
    }
}

#[test]
fn one_changed_paragraph_changes_only_the_body() {
    let source = fixed_package();
    let (saved, log) = edited(|doc| first_run(doc).content = RunContent::Text("Changed".into()));
    let (before, after) = (entries(&source), entries(&saved));
    let names = |e: &[(String, Vec<u8>)]| e.iter().map(|(n, _)| n.clone()).collect::<Vec<_>>();
    assert_eq!(names(&after), names(&before));
    for ((name, old), (_, new)) in before.iter().zip(&after) {
        if name == "word/document.xml" {
            assert_ne!(old, new);
        } else {
            assert_eq!(old, new, "{name}");
        }
    }
    let body = text(&saved, "word/document.xml");
    assert!(body.contains(">Changed<"), "{body}");
    assert!(!body.contains(">First<"), "{body}");
    // A text change loses nothing, so the save logs nothing.
    assert!(log.is_empty(), "{log:?}");
}

#[test]
fn unknown_xml_is_kept_in_a_changed_body() {
    let (saved, _) = edited(|doc| first_run(doc).content = RunContent::Text("Changed".into()));
    let body = text(&saved, "word/document.xml");
    let at = |needle: &str| {
        body.find(needle)
            .unwrap_or_else(|| panic!("{needle} missing in {body}"))
    };
    // The kept root declares the namespaces; the kept elements do not
    // declare them again.
    const W14: &str = "xmlns:w14=\"http://schemas.microsoft.com/office/word/2010/wordml\"";
    assert!(at(W14) < at("<w:body>"));
    // The body element between the two paragraphs.
    let bookmark = "<w:bookmarkStart w:id=\"0\" w:name=\"kept\"/>";
    assert!(at(">Changed<") < at(bookmark));
    assert!(at(bookmark) < at(">Second<"));
    // The run child between the two texts of its run.
    let page_break = "<w:lastRenderedPageBreak/>";
    assert!(at(">Second<") < at(page_break));
    assert!(at(page_break) < at(">Third<"));
    // The w14 element after the run, in its paragraph.
    let marker = "<w14:marker w14:val=\"x\"><w14:inner/></w14:marker></w:p>";
    assert!(at(">Third<") < at(marker));
    // A read again keeps them.
    let back = Document::open_bytes_with(&saved, ReadOptions { keep_unknown: true }).unwrap();
    assert_eq!(back.body.len(), 3);
    assert!(
        matches!(&back.body[1], Block::Unknown(x) if x.as_str().starts_with("<w:bookmarkStart"))
    );

    // The twin: the default read drops them.
    let plain = Document::open_bytes(&fixed_package()).unwrap();
    assert_eq!(plain.body.len(), 2);
    let body = text(&plain.to_bytes().unwrap(), "word/document.xml");
    for gone in ["bookmarkStart", "lastRenderedPageBreak", "w14:marker"] {
        assert!(!body.contains(gone), "{gone} in {body}");
    }
    assert!(body.contains(">SecondThird<"), "{body}");

    // The twin in the editor: a node that the host removes is gone.
    let (saved, _) = edited(|doc| {
        doc.body.retain(|b| !matches!(b, Block::Unknown(_)));
    });
    let body = text(&saved, "word/document.xml");
    assert!(!body.contains("bookmarkStart"), "{body}");
    assert!(body.contains("<w14:marker"), "{body}");
}

#[test]
fn a_removed_header_removes_its_part_and_relationship() {
    let (saved, _) = edited(|doc| {
        doc.headers.remove("rId1");
    });
    let names: Vec<String> = entries(&saved).into_iter().map(|(n, _)| n).collect();
    assert!(!names.iter().any(|n| n.contains("header1")), "{names:?}");
    let rels = text(&saved, "word/_rels/document.xml.rels");
    assert!(!rels.contains("header"), "{rels}");
    assert!(rels.contains("theme/theme1.xml"), "{rels}");
    assert!(rels.contains("../customXml/item1.xml"), "{rels}");
    let types = text(&saved, "[Content_Types].xml");
    assert!(!types.contains("/word/header1.xml"), "{types}");
    assert!(types.contains("/docProps/core.xml"), "{types}");
    assert!(types.contains("/customXml/itemProps1.xml"), "{types}");
    let body = text(&saved, "word/document.xml");
    assert!(!body.contains("headerReference"), "{body}");
    // The parts that the change does not touch keep their stored bytes.
    let source = fixed_package();
    for name in [
        "word/theme/theme1.xml",
        "customXml/item1.xml",
        "docProps/core.xml",
        "_rels/.rels",
    ] {
        assert_eq!(entry(&saved, name), entry(&source, name), "{name}");
    }
    let back = Document::open_bytes(&saved).unwrap();
    assert!(back.headers.is_empty());
    assert_eq!(back.section.header_ref_default, "");
}

#[test]
fn an_added_image_adds_its_part_relationship_and_content_type() {
    let png = vec![0x89, b'P', b'N', b'G', 1, 2, 3];
    let (saved, _) = edited(|doc| {
        let rel_id = doc.add_image("pic.png", png.clone());
        doc.body.push(Block::Paragraph(Paragraph {
            content: vec![ParaChild::Drawing(Drawing {
                rel_id,
                width_emu: 914_400,
                height_emu: 914_400,
                ..Drawing::default()
            })],
            ..Paragraph::default()
        }));
    });
    assert_eq!(entry(&saved, "word/media/pic.png"), Some(png.clone()));
    let types = text(&saved, "[Content_Types].xml");
    assert!(
        types.contains("<Default Extension=\"png\" ContentType=\"image/png\"/>"),
        "{types}"
    );
    assert!(types.contains("/word/header1.xml"), "{types}");
    let rels = text(&saved, "word/_rels/document.xml.rels");
    assert!(rels.contains("Target=\"media/pic.png\""), "{rels}");
    let back = Document::open_bytes(&saved).unwrap();
    assert_eq!(back.media.get("word/media/pic.png"), Some(&png));
    assert!(back
        .body
        .iter()
        .any(|b| matches!(b, Block::Paragraph(p) if p.content.iter().any(|c| matches!(c, ParaChild::Drawing(_))))));
}

#[test]
fn a_main_part_with_another_name_keeps_its_name() {
    let source = fixed_package_document2();
    let mut editor = Editor::open(&source).unwrap();
    let mut doc = editor.document().clone();
    first_run(&mut doc).content = RunContent::Text("Changed".into());
    let rel_id = doc.add_image("pic.png", vec![1, 2, 3]);
    doc.body.push(Block::Paragraph(Paragraph {
        content: vec![ParaChild::Drawing(Drawing {
            rel_id,
            width_emu: 9525,
            height_emu: 9525,
            ..Drawing::default()
        })],
        ..Paragraph::default()
    }));
    editor.set_document(doc);
    let saved = editor.save().unwrap();
    assert_eq!(entry(&saved, "word/document.xml"), None);
    assert!(text(&saved, "word/document2.xml").contains(">Changed<"));
    let rels = text(&saved, "word/_rels/document2.xml.rels");
    assert!(rels.contains("Target=\"media/pic.png\""), "{rels}");
    assert!(rels.contains("Target=\"header1.xml\""), "{rels}");
    assert_eq!(entry(&saved, "_rels/.rels"), entry(&source, "_rels/.rels"));
    let back = Document::open_bytes(&saved).unwrap();
    assert_eq!(back.media.get("word/media/pic.png"), Some(&vec![1, 2, 3]));
    assert_eq!(back.headers.len(), 1);
}
