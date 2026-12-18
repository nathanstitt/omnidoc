//! The editor keeps what the model does not read in a part that it writes
//! again: the unread properties and attributes, the content controls, the
//! frames of images, the root of each part; and a new image gets an id that
//! no kept drawing has.

use std::path::Path;

use omnidoc_docx::{
    Block, CellVAlign, Document, Drawing, Editor, ParaChild, Paragraph, Run, RunContent, Twips,
};
use omnidoc_zip::Archive;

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

fn text(zip: &[u8], name: &str) -> String {
    let data = entries(zip)
        .into_iter()
        .find(|(n, _)| n == name)
        .map(|(_, d)| d)
        .unwrap_or_else(|| panic!("no {name}"));
    String::from_utf8(data).unwrap()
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

/// Each element that starts with `open` (to its end tag `</close>`), in
/// order.
fn elements(xml: &str, open: &str, close: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(i) = rest.find(open) {
        let from = &rest[i..];
        let end = from
            .find(&format!("</{close}>"))
            .map(|j| j + close.len() + 3)
            .unwrap_or_else(|| panic!("no end of {open} in {from}"));
        out.push(from[..end].to_string());
        rest = &from[end..];
    }
    out
}

const ROOT: &str = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:w14="http://schemas.microsoft.com/office/word/2010/wordml" xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture" xmlns:x="urn:example:ext" mc:Ignorable="w14 x">"#;

const KEPT_PARAGRAPH: &str = r#"<w:p w14:paraId="11111111" w:rsidR="00AA"><w:pPr><w:keepNext/><w:spacing w:before="10" w:beforeAutospacing="1"/><w:jc w:val="center"/><w:rPr><w:lang w:val="fr-FR"/></w:rPr></w:pPr><w:r w:rsidR="00BB"><w:rPr><w:rFonts w:ascii="Arial" w:hAnsi="Arial" w:eastAsia="MS Mincho"/><w:lang w:val="fr-FR"/></w:rPr><w:t>Kept</w:t></w:r></w:p>"#;

const BLOCK_SDT: &str = r#"<w:sdt><w:sdtPr><w:alias w:val="Box"/><w:id w:val="7"/></w:sdtPr><w:sdtContent><w:p><w:r><w:t>Inside</w:t></w:r></w:p></w:sdtContent></w:sdt>"#;

const INLINE_SDT: &str = r#"<w:sdt><w:sdtPr><w:id w:val="8"/></w:sdtPr><w:sdtContent><w:r><w:t>Inline</w:t></w:r></w:sdtContent></w:sdt>"#;

const TABLE: &str = r#"<w:tbl w:rsidR="00EE"><w:tblPr><w:tblW w:w="5000" w:type="pct"/><w:tblLook w:val="04A0"/></w:tblPr><w:tblGrid><w:gridCol w:w="2000"/></w:tblGrid><w:tr w:rsidR="00CC"><w:tblPrEx><w:tblCellMar><w:left w:w="0" w:type="dxa"/></w:tblCellMar></w:tblPrEx><w:trPr><w:cantSplit/></w:trPr><w:tc><w:tcPr><w:tcW w:w="2000" w:type="dxa"/><w:noWrap/></w:tcPr><w:p><w:r><w:t>Cell</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#;

const IMAGE: &str = r#"<w:drawing><wp:anchor distT="0" distB="0" distL="114300" distR="114300" simplePos="0" relativeHeight="3" behindDoc="0" locked="0" layoutInCell="1" allowOverlap="1"><wp:simplePos x="0" y="0"/><wp:positionH relativeFrom="column"><wp:posOffset>123</wp:posOffset></wp:positionH><wp:positionV relativeFrom="paragraph"><wp:posOffset>456</wp:posOffset></wp:positionV><wp:extent cx="100" cy="200"/><wp:wrapSquare wrapText="bothSides"/><wp:docPr id="1" name="Picture 1" descr="d"/><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic><pic:nvPicPr><pic:cNvPr id="0" name="p"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed="rId5"/><a:srcRect l="1000"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="100" cy="200"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:anchor></w:drawing>"#;

const CHART: &str = r#"<w:drawing><wp:inline><wp:extent cx="10" cy="10"/><wp:docPr id="2" name="Chart 2"/><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/chart"><x:chart r:id="rId6"/></a:graphicData></a:graphic></wp:inline></w:drawing>"#;

const SECTION: &str = r#"<w:sectPr w:rsidR="00DD"><w:headerReference w:type="default" r:id="rId1"/><w:headerReference w:type="first" r:id="rId2"/><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/><w:cols w:space="720"/><w:titlePg/><w:docGrid w:linePitch="360"/></w:sectPr>"#;

fn document_xml() -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n{ROOT}<w:body>{KEPT_PARAGRAPH}<w:p><w:r><w:t>Edit me</w:t></w:r></w:p>{BLOCK_SDT}<w:p>{INLINE_SDT}</w:p>{TABLE}<w:p><w:r>{IMAGE}</w:r></w:p><w:p><w:r>{CHART}</w:r></w:p><w:p><w:r><x:ext x:v=\"1\"/></w:r></w:p>{SECTION}</w:body></w:document>"
    )
}

const HEADER: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:hdr xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:p><w:r><w:t>Head</w:t></w:r></w:p></w:hdr>"#;

fn rich_package() -> Vec<u8> {
    let document = document_xml();
    zip_of(&[
        (
            "[Content_Types].xml",
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Default Extension="png" ContentType="image/png"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/word/header1.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml"/><Override PartName="/word/header2.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml"/><Override PartName="/word/charts/chart1.xml" ContentType="application/vnd.openxmlformats-officedocument.drawingml.chart+xml"/></Types>"#,
        ),
        (
            "_rels/.rels",
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#,
        ),
        ("word/document.xml", &document),
        (
            "word/_rels/document.xml.rels",
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/header" Target="header1.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/header" Target="header2.xml"/><Relationship Id="rId5" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/image1.png"/><Relationship Id="rId6" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/chart" Target="charts/chart1.xml"/></Relationships>"#,
        ),
        ("word/header1.xml", HEADER),
        ("word/header2.xml", HEADER),
        ("word/media/image1.png", "PNG"),
        (
            "word/charts/chart1.xml",
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart"/>"#,
        ),
    ])
}

/// Opens the rich package, changes its model, saves; the body and the log.
fn edited(change: impl FnOnce(&mut Document)) -> (String, Vec<String>) {
    let mut editor = Editor::open(&rich_package()).unwrap();
    let mut doc = editor.document().clone();
    change(&mut doc);
    editor.set_document(doc);
    let (saved, log) = omnidoc_testlog::messages(|| editor.save().unwrap());
    (text(&saved, "word/document.xml"), log)
}

/// The paragraph whose text starts with `start`, mutable.
fn paragraph<'d>(doc: &'d mut Document, start: &str) -> &'d mut Paragraph {
    doc.body
        .iter_mut()
        .find_map(|b| match b {
            Block::Paragraph(p)
                if p.content
                    .iter()
                    .any(|c| matches!(c, ParaChild::Run(r) if r.text().starts_with(start))) =>
            {
                Some(p)
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("no paragraph {start}"))
}

fn run(p: &mut Paragraph) -> &mut Run {
    p.content
        .iter_mut()
        .find_map(|c| match c {
            ParaChild::Run(r) if !r.text().is_empty() => Some(r),
            _ => None,
        })
        .unwrap()
}

fn edit_other_paragraph(doc: &mut Document) {
    run(paragraph(doc, "Edit me")).content = RunContent::Text("Edited".into());
}

#[test]
fn a_body_edit_keeps_unread_properties_and_attributes() {
    let (body, log) = edited(edit_other_paragraph);
    assert!(body.contains(">Edited<"), "{body}");
    for kept in [KEPT_PARAGRAPH, TABLE, SECTION] {
        assert!(body.contains(kept), "{kept}\nmissing in\n{body}");
    }
    assert!(log.is_empty(), "{log:?}");

    // The twin: a paragraph whose kept markup the host drops is written
    // from the model only.
    let (body, _) = edited(|doc| paragraph(doc, "Kept").kept = None);
    assert!(
        body.contains(r#"<w:p><w:pPr><w:spacing w:before="10"/><w:jc w:val="center"/></w:pPr><w:r w:rsidR="00BB">"#),
        "{body}"
    );
    assert!(!body.contains("w14:paraId"), "{body}");
}

#[test]
fn a_changed_property_keeps_the_unread_ones_in_schema_order() {
    // Bold on the kept run: `w:b` goes after `w:rFonts` and before `w:lang`.
    let (body, log) = edited(|doc| run(paragraph(doc, "Kept")).props.bold = Some(true));
    assert!(
        body.contains(r#"<w:r w:rsidR="00BB"><w:rPr><w:rFonts w:ascii="Arial" w:hAnsi="Arial" w:eastAsia="MS Mincho"/><w:b/><w:lang w:val="fr-FR"/></w:rPr><w:t>Kept</w:t></w:r>"#),
        "{body}"
    );
    assert!(log.is_empty(), "{log:?}");

    // A changed font is written from the model: the East Asian font goes,
    // and the log tells it.
    let (body, log) = edited(|doc| {
        run(paragraph(doc, "Kept")).props.family = Some("Courier".into());
    });
    assert!(
        body.contains(r#"<w:rPr><w:rFonts w:ascii="Courier" w:hAnsi="Courier"/><w:lang w:val="fr-FR"/></w:rPr>"#),
        "{body}"
    );
    assert_eq!(log.len(), 1, "{log:?}");
    assert!(log[0].contains("w:rFonts"), "{log:?}");

    // A cell: `w:vAlign` goes after `w:noWrap`; the row and table keep theirs.
    let (body, _) = edited(|doc| {
        let Some(Block::Table(t)) = doc.body.iter_mut().find(|b| matches!(b, Block::Table(_)))
        else {
            panic!("no table");
        };
        t.rows[0].cells[0].props.v_align = CellVAlign::Center;
    });
    assert!(
        body.contains(r#"<w:tcPr><w:tcW w:w="2000" w:type="dxa"/><w:noWrap/><w:vAlign w:val="center"/></w:tcPr>"#),
        "{body}"
    );
    assert!(
        body.contains(r#"<w:tr w:rsidR="00CC"><w:tblPrEx>"#),
        "{body}"
    );
    assert!(body.contains("<w:trPr><w:cantSplit/></w:trPr>"), "{body}");

    // The section: a new page width, and every reference and setting stays.
    let (body, _) = edited(|doc| doc.section.page_w = Twips(15840));
    assert!(
        body.contains(&SECTION.replace(r#"w:w="12240""#, r#"w:w="15840""#)),
        "{body}"
    );
}

#[test]
fn content_controls_keep_their_properties() {
    let (body, _) = edited(edit_other_paragraph);
    assert!(body.contains(BLOCK_SDT), "{body}");
    assert!(body.contains(&format!("<w:p>{INLINE_SDT}</w:p>")), "{body}");

    // The twin: a change in the content is written in the control.
    let (body, _) = edited(|doc| {
        run(paragraph(doc, "Inside")).content = RunContent::Text("Changed".into());
        run(paragraph(doc, "Inline")).content = RunContent::Text("Also".into());
    });
    assert!(
        body.contains(&BLOCK_SDT.replace(">Inside<", ">Changed<")),
        "{body}"
    );
    assert!(
        body.contains(&INLINE_SDT.replace(">Inline<", ">Also<")),
        "{body}"
    );
}

fn image(doc: &mut Document) -> &mut Drawing {
    doc.body
        .iter_mut()
        .find_map(|b| match b {
            Block::Paragraph(p) => p.content.iter_mut().find_map(|c| match c {
                ParaChild::Drawing(d) => Some(d),
                _ => None,
            }),
            _ => None,
        })
        .unwrap()
}

#[test]
fn an_image_keeps_its_frame() {
    let (body, _) = edited(edit_other_paragraph);
    assert!(body.contains(&format!("<w:r>{IMAGE}</w:r>")), "{body}");
    assert!(body.contains(&format!("<w:r>{CHART}</w:r>")), "{body}");

    // A new size and alt text change only those values of the frame.
    let (body, log) = edited(|doc| {
        let d = image(doc);
        d.width_emu = 300;
        d.height_emu = 400;
        d.description = "new".into();
    });
    let patched = IMAGE
        .replace(
            r#"<wp:extent cx="100" cy="200"/>"#,
            r#"<wp:extent cx="300" cy="400"/>"#,
        )
        .replace(
            r#"<a:ext cx="100" cy="200"/>"#,
            r#"<a:ext cx="300" cy="400"/>"#,
        )
        .replace(r#"descr="d""#, r#"descr="new""#);
    assert!(body.contains(&patched), "{body}");
    assert!(log.is_empty(), "{log:?}");

    // A change of the wrap is written from the model, and the log tells it.
    let (body, log) = edited(|doc| image(doc).wrap = Some(omnidoc_docx::Wrap::None));
    assert!(body.contains("<wp:wrapNone/>"), "{body}");
    assert!(!body.contains("<a:srcRect"), "{body}");
    assert_eq!(log.len(), 1, "{log:?}");
}

#[test]
fn a_rewritten_part_keeps_its_root() {
    let (body, _) = edited(edit_other_paragraph);
    assert!(body.contains(ROOT), "{body}");
    // The twin: the default read writes the root of the writer.
    let doc = Document::open_bytes(&rich_package()).unwrap();
    let body = text(&doc.to_bytes().unwrap(), "word/document.xml");
    assert!(!body.contains("mc:Ignorable"), "{body}");
}

/// The values of the `id` attribute of each `docPr` element.
fn docpr_ids(body: &str) -> Vec<String> {
    body.split("docPr ")
        .skip(1)
        .filter_map(|s| {
            let s = &s[s.find("id=\"")? + 4..];
            Some(s[..s.find('"')?].to_string())
        })
        .collect()
}

#[test]
fn a_new_image_gets_an_id_that_no_kept_drawing_has() {
    let (body, _) = edited(|doc| {
        let rel_id = doc.add_image("new.png", vec![1]);
        doc.body.push(Block::Paragraph(Paragraph {
            content: vec![ParaChild::Drawing(Drawing {
                rel_id,
                width_emu: 1,
                height_emu: 1,
                ..Drawing::default()
            })],
            ..Paragraph::default()
        }));
    });
    let mut ids = docpr_ids(&body);
    assert_eq!(ids.len(), 3, "{body}");
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), 3, "{ids:?} in {body}");
}

/// A host that copies an image copies its kept frame: the writer gives the
/// copy a new id, so that no two drawings of the part have one id.
#[test]
fn a_copied_image_gets_its_own_id() {
    let (body, _) = edited(|doc| {
        let copy = Block::Paragraph(Paragraph {
            content: vec![ParaChild::Drawing(image(doc).clone())],
            ..Paragraph::default()
        });
        doc.body.push(copy);
    });
    let mut ids = docpr_ids(&body);
    assert_eq!(ids.len(), 3, "{body}");
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), 3, "{ids:?} in {body}");
}

/// The reviewer's case: a paragraph added to a document with first and even
/// headers and footers keeps every section reference and setting.
#[test]
fn a_body_edit_keeps_every_section_setting() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../testdata/external/docx/headerFooter.docx");
    let source = std::fs::read(path).unwrap();
    let sections = |zip: &[u8]| elements(&text(zip, "word/document.xml"), "<w:sectPr", "w:sectPr");
    let mut editor = Editor::open(&source).unwrap();
    let mut doc = editor.document().clone();
    doc.body.insert(
        0,
        Block::Paragraph(Paragraph {
            content: vec![ParaChild::Run(Run {
                content: RunContent::Text("New".into()),
                ..Run::default()
            })],
            ..Paragraph::default()
        }),
    );
    editor.set_document(doc);
    let saved = editor.save().unwrap();
    let before = sections(&source);
    assert!(before[0].contains("w:type=\"even\""), "{before:?}");
    assert_eq!(sections(&saved), before);
    assert!(text(&saved, "word/document.xml").contains(">New<"));
}

/// What the model still does not keep: a changed part logs it.
#[test]
fn a_changed_part_tells_what_it_loses() {
    let document = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n{ROOT}<w:body><w:p><w:r><w:t>Edit me</w:t></w:r></w:p><w:p><w:hyperlink r:id=\"rId9\"><w:r><w:t>L</w:t></w:r><w:fldSimple w:instr=\"PAGE\"/></w:hyperlink><w:r><w:br w:clear=\"all\"/></w:r></w:p></w:body></w:document>"
    );
    let source = zip_of(&[
        (
            "[Content_Types].xml",
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#,
        ),
        (
            "_rels/.rels",
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#,
        ),
        ("word/document.xml", &document),
        (
            "word/_rels/document.xml.rels",
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId9" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" Target="https://example.com/" TargetMode="External"/></Relationships>"#,
        ),
    ]);
    let save = |change: fn(&mut Document)| {
        let mut editor = Editor::open(&source).unwrap();
        let mut doc = editor.document().clone();
        change(&mut doc);
        editor.set_document(doc);
        omnidoc_testlog::messages(|| editor.save().unwrap()).1
    };
    let log = save(edit_other_paragraph);
    assert_eq!(log.len(), 2, "{log:?}");
    assert!(log.iter().any(|m| m.contains("hyperlink")), "{log:?}");
    assert!(log.iter().any(|m| m.contains("w:br")), "{log:?}");
    assert!(
        log.iter().all(|m| m.contains("word/document.xml")),
        "{log:?}"
    );
    // The twin: a part that does not change loses nothing and logs nothing.
    assert!(save(|_| {}).is_empty());
}
