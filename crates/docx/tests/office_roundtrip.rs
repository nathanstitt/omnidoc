//! Round-trip regressions for independently authored Word documents.
use std::path::{Path, PathBuf};
use std::process::Command;

use omnidoc_docx::{Document, NumFmt};
use omnidoc_zip::Archive;

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../testdata/external/docx")
        .join(name)
}

fn part(zip: &[u8], name: &str) -> Vec<u8> {
    let archive = Archive::new(zip).unwrap();
    let entry = archive
        .files
        .iter()
        .find(|f| f.name == name.as_bytes())
        .unwrap();
    archive.read(entry, 1 << 24).unwrap()
}

#[test]
fn overridden_numbering_keeps_its_format_and_honors_edits() {
    let original = std::fs::read(fixture("NumberingWOverrides.docx")).unwrap();
    let mut doc = Document::open_bytes(&original).unwrap();
    let saved = doc.to_bytes().unwrap();
    assert_eq!(
        part(&saved, "word/numbering.xml"),
        part(&original, "word/numbering.xml")
    );
    let num = doc.numbering.as_mut().unwrap();
    assert_eq!(num.level(22, 0).unwrap().format, NumFmt::UpperLetter);
    let level = num
        .instances
        .get_mut(&22)
        .unwrap()
        .overrides
        .get_mut(&0)
        .unwrap();
    level.level.as_mut().unwrap().text = "(%1)".into();
    level.start = Some(4);
    let saved = Document::open_bytes(&doc.to_bytes().unwrap()).unwrap();
    let num = saved.numbering.unwrap();
    assert_eq!(num.level(22, 0).unwrap().text, "(%1)");
    assert_eq!(num.level(22, 0).unwrap().format, NumFmt::UpperLetter);
    assert_eq!(num.start_at(22, 0), 4);
}

#[test]
fn layout_parts_survive_body_edits_and_style_changes_remain_editable() {
    let original = std::fs::read(fixture("TestTableCellAlign.docx")).unwrap();
    let mut doc = Document::open_bytes(&original).unwrap();
    doc.body
        .push(omnidoc_docx::Block::Paragraph(Default::default()));
    let saved = doc.to_bytes().unwrap();
    for name in [
        "word/styles.xml",
        "word/theme/theme1.xml",
        "word/settings.xml",
        "word/fontTable.xml",
    ] {
        assert_eq!(part(&original, name), part(&saved, name), "{name}");
    }
    let xml = String::from_utf8(part(&saved, "word/document.xml")).unwrap();
    assert!(xml.contains(r#"<w:tblStyle w:val="TableGrid"/>"#));
    doc.styles.as_mut().unwrap().doc_default_run.size_half_pts = Some(40);
    let edited = Document::open_bytes(&doc.to_bytes().unwrap()).unwrap();
    assert_eq!(
        edited.styles.unwrap().doc_default_run.size_half_pts,
        Some(40)
    );
}

#[test]
fn grouped_shapes_and_their_tracked_text_survive_two_saves() {
    let doc = Document::open(fixture("groupshape-trackedchanges.docx")).unwrap();
    let saved = Document::open_bytes(&doc.to_bytes().unwrap())
        .unwrap()
        .to_bytes()
        .unwrap();
    let xml = String::from_utf8(part(&saved, "word/document.xml")).unwrap();
    for (element, expected) in [
        ("<mc:AlternateContent", 1),
        ("<wpg:wgp>", 1),
        ("<wps:wsp>", 2),
        ("<w:txbxContent>", 2),
    ] {
        assert_eq!(xml.matches(element).count(), expected, "{element}");
    }
    for text in ["<w:ins ", "<w:del ", "> Inserted<", ">Deleted<"] {
        assert!(xml.contains(text), "{text}");
    }
}

#[test]
#[ignore = "requires LibreOffice (SOFFICE or soffice on PATH) and pdftoppm"]
fn writer_renders_resaved_fixtures_identically() {
    let scratch = std::env::temp_dir().join(format!("omnidoc-writer-{}", std::process::id()));
    std::fs::create_dir(&scratch).unwrap();
    let profile = scratch.join("profile");
    let profile = profile
        .to_str()
        .unwrap()
        .replace('\\', "/")
        .replace('%', "%25")
        .replace(' ', "%20");
    let profile = format!(
        "-env:UserInstallation=file://{}{}",
        if profile.starts_with('/') { "" } else { "/" },
        profile
    );
    let mut convert = Command::new(std::env::var_os("SOFFICE").unwrap_or_else(|| "soffice".into()));
    convert
        .arg(profile)
        .args(["--headless", "--convert-to", "pdf", "--outdir"])
        .arg(&scratch);
    let mut names = Vec::new();
    for entry in fixture("").read_dir().unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|ext| ext != "docx") {
            continue;
        }
        let name = path.file_stem().unwrap().to_str().unwrap().to_owned();
        let saved = scratch.join(format!("{name}-saved.docx"));
        Document::open(&path).unwrap().save(&saved).unwrap();
        convert.arg(path).arg(saved);
        names.push(name);
    }
    assert!(!names.is_empty());
    assert!(convert.status().unwrap().success());
    let raster = |file: &str| {
        let image = Command::new("pdftoppm")
            .args(["-r", "72"])
            .arg(scratch.join(file))
            .output()
            .unwrap();
        assert!(image.status.success() && !image.stdout.is_empty(), "{file}");
        image.stdout
    };
    for name in names {
        assert!(
            raster(&format!("{name}.pdf")) == raster(&format!("{name}-saved.pdf")),
            "{name}: see {}",
            scratch.display()
        );
    }
    std::fs::remove_dir_all(scratch).unwrap();
}
