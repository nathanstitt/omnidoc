//! The note properties of a section (`w:footnotePr`, `w:endnotePr` in
//! `w:sectPr`) are in the model and the writer writes them again; those of
//! the settings part are read from it.

use omnidoc_docx::{Document, NoteProps};

fn zip_of(parts: &[(&str, &str)]) -> Vec<u8> {
    let (time, date) = omnidoc_zip::dos_time(2001, 2, 3, 4, 5, 6);
    let mut w = omnidoc_zip::Writer::new();
    for (name, data) in parts {
        w.add_deflated(name.as_bytes(), data.as_bytes(), time, date)
            .unwrap();
    }
    w.finish().unwrap()
}

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

fn package(sect_children: &str, settings: &str) -> Vec<u8> {
    let document = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<w:document xmlns:w=\"{W}\" \
         xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"><w:body>\
         <w:p><w:r><w:t>Body</w:t></w:r></w:p><w:sectPr>{sect_children}<w:pgSz w:w=\"12240\" \
         w:h=\"15840\"/></w:sectPr></w:body></w:document>"
    );
    let settings = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<w:settings \
         xmlns:w=\"{W}\">{settings}</w:settings>"
    );
    zip_of(&[
        (
            "[Content_Types].xml",
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/word/settings.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.settings+xml"/></Types>"#,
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
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/settings" Target="settings.xml"/></Relationships>"#,
        ),
        ("word/settings.xml", &settings),
    ])
}

fn props(pos: &str, num_fmt: &str, num_start: Option<i64>, num_restart: &str) -> NoteProps {
    NoteProps {
        pos: pos.into(),
        num_fmt: num_fmt.into(),
        num_start,
        num_restart: num_restart.into(),
    }
}

#[test]
fn section_note_properties_are_read_and_written_again() {
    let sect = "<w:footnotePr><w:pos w:val=\"beneathText\"/><w:numFmt w:val=\"lowerRoman\"/>\
                <w:numStart w:val=\"3\"/><w:numRestart w:val=\"eachSect\"/></w:footnotePr>\
                <w:endnotePr><w:pos w:val=\"sectEnd\"/><w:numFmt w:val=\"chicago\"/></w:endnotePr>";
    let doc = Document::open_bytes(&package(sect, "")).unwrap();
    let foot = props("beneathText", "lowerRoman", Some(3), "eachSect");
    let end = props("sectEnd", "chicago", None, "");
    assert_eq!(doc.section.footnote_pr.as_ref(), Some(&foot));
    assert_eq!(doc.section.endnote_pr.as_ref(), Some(&end));
    let again = Document::open_bytes(&doc.to_bytes().unwrap()).unwrap();
    assert_eq!(again.section.footnote_pr, Some(foot));
    assert_eq!(again.section.endnote_pr, Some(end));
}

#[test]
fn a_section_with_no_note_properties_has_none() {
    let doc = Document::open_bytes(&package("", "")).unwrap();
    assert_eq!(doc.section.footnote_pr, None);
    assert_eq!(doc.section.endnote_pr, None);
}

#[test]
fn settings_note_properties_are_read() {
    let settings = "<w:footnotePr><w:numFmt w:val=\"upperLetter\"/><w:footnote w:id=\"-1\"/>\
                    <w:footnote w:id=\"0\"/></w:footnotePr><w:endnotePr><w:pos \
                    w:val=\"sectEnd\"/><w:numStart w:val=\"5\"/></w:endnotePr>";
    let doc = Document::open_bytes(&package("", settings)).unwrap();
    let (foot, end) = doc.note_settings();
    assert_eq!(foot, Some(props("", "upperLetter", None, "")));
    assert_eq!(end, Some(props("sectEnd", "", Some(5), "")));
    let none = Document::open_bytes(&package("", "")).unwrap();
    assert_eq!(none.note_settings(), (None, None));
}
