//! OpenDocument packages (odt, ods, odp) made in the test: each opens
//! through the HTML pipeline, and each part that the reader skips has its
//! log line.

use omnidoc::{ConvertOptions, Document, Format, OpenOptions};
use omnidoc_zip::{dos_time, Archive, Writer};

const ODT: &str = "application/vnd.oasis.opendocument.text";

/// The namespace declarations of the parts.
const NS: &str = concat!(
    r#"xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" "#,
    r#"xmlns:style="urn:oasis:names:tc:opendocument:xmlns:style:1.0" "#,
    r#"xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0" "#,
    r#"xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0" "#,
    r#"xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" "#,
    r#"xmlns:fo="urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0" "#,
    r#"xmlns:xlink="http://www.w3.org/1999/xlink" "#,
    r#"xmlns:dc="http://purl.org/dc/elements/1.1/" "#,
    r#"xmlns:svg="urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0""#,
);

const MANIFEST: &str = concat!(
    r#"<?xml version="1.0" encoding="UTF-8"?>"#,
    r#"<manifest:manifest xmlns:manifest="urn:oasis:names:tc:opendocument:xmlns:manifest:1.0" manifest:version="1.3">"#,
    r#"<manifest:file-entry manifest:full-path="/" manifest:media-type="application/vnd.oasis.opendocument.text"/>"#,
    r#"<manifest:file-entry manifest:full-path="content.xml" manifest:media-type="text/xml"/>"#,
    r#"</manifest:manifest>"#,
);

/// A package: the `mimetype` entry first and stored, then `parts`.
fn package(mime: &str, parts: &[(&str, &[u8])]) -> Vec<u8> {
    let (t, d) = dos_time(2026, 12, 18, 0, 0, 0);
    let mut w = Writer::new();
    w.add_stored(b"mimetype", mime.as_bytes(), t, d).unwrap();
    for (name, data) in parts {
        w.add_deflated(name.as_bytes(), data, t, d).unwrap();
    }
    w.finish().unwrap()
}

/// A `content.xml` with the automatic styles `styles` and the text body
/// `body`.
fn content(styles: &str, body: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><office:document-content {NS} office:version="1.3"><office:automatic-styles>{styles}</office:automatic-styles><office:body><office:text>{body}</office:text></office:body></office:document-content>"#
    )
}

/// An odt with the manifest, `content.xml` and the other `parts`.
fn odt(content: &str, parts: &[(&str, &[u8])]) -> Vec<u8> {
    let mut all: Vec<(&str, &[u8])> = vec![
        ("META-INF/manifest.xml", MANIFEST.as_bytes()),
        ("content.xml", content.as_bytes()),
    ];
    all.extend_from_slice(parts);
    package(ODT, &all)
}

/// The output of `data` in `to`, and the log lines of the reader (those
/// that start with "odf:").
fn output(data: Vec<u8>, to: Format) -> (String, Vec<String>) {
    output_of(data, Format::Odt, to)
}

/// `output` for a package that is read as `format`.
fn output_of(data: Vec<u8>, format: Format, to: Format) -> (String, Vec<String>) {
    let (out, log) = omnidoc_testlog::messages(|| {
        let doc = Document::open_bytes(data, OpenOptions::new().bundled_fonts()).unwrap();
        assert_eq!(doc.format(), format);
        let opts = ConvertOptions {
            bundled_fonts: true,
            ..Default::default()
        };
        let mut out = Vec::new();
        doc.write(&mut out, to, &opts).unwrap();
        String::from_utf8(out).unwrap()
    });
    let lines = log.into_iter().filter(|l| l.starts_with("odf:")).collect();
    (out, lines)
}

/// The error of an open, with its causes, as one line.
fn open_error(data: Vec<u8>) -> String {
    let Err(e) = Document::open_bytes(data, OpenOptions::new()) else {
        panic!("the open did not fail");
    };
    let mut text = e.to_string();
    let mut cause = std::error::Error::source(&e);
    while let Some(c) = cause {
        text.push_str(": ");
        text.push_str(&c.to_string());
        cause = c.source();
    }
    text
}

/// A 1x1 red PNG.
fn png() -> Vec<u8> {
    let mut buf = Vec::new();
    let mut enc = png::Encoder::new(&mut buf, 1, 1);
    enc.set_color(png::ColorType::Rgb);
    enc.set_depth(png::BitDepth::Eight);
    let mut w = enc.write_header().unwrap();
    w.write_image_data(&[255, 0, 0]).unwrap();
    w.finish().unwrap();
    buf
}

// B1: the writer gives a stored first entry `mimetype`, so the packages of
// these tests are real ODF packages (ODF 1.3 Part 2, 3.3).
#[test]
fn a_text_document_gives_its_text() {
    let body = concat!(
        r#"<text:h text:outline-level="1">Report</text:h>"#,
        r#"<text:h text:outline-level="3">Part <text:span text:style-name="T1">one</text:span></text:h>"#,
        r#"<text:p>Alpha<text:s text:c="3"/>beta<text:tab/>gamma<text:line-break/>delta</text:p>"#,
        r#"<text:p>Second <text:span text:style-name="T1">paragraph</text:span> here.</text:p>"#,
    );
    let data = odt(&content("", body), &[]);
    let zip = Archive::new(&data).unwrap();
    assert_eq!(zip.files[0].name, b"mimetype");
    assert_eq!(zip.files[0].method, 0);
    assert_eq!(&data[38..38 + ODT.len()], ODT.as_bytes());
    assert_eq!(omnidoc::detect_format(&data, ""), Format::Odt);

    let (text, log) = output(data.clone(), Format::Text);
    assert_eq!(
        text,
        "Report\n\nPart one\n\nAlpha beta gamma delta\n\nSecond paragraph here.\n"
    );
    assert_eq!(log, Vec::<String>::new());
    let (md, _) = output(data, Format::Markdown);
    assert_eq!(
        md,
        "# Report\n\n### Part one\n\nAlpha beta gamma delta\n\nSecond paragraph here.\n"
    );
}

#[test]
fn lists_notes_and_links() {
    let styles = concat!(
        r#"<text:list-style style:name="L1">"#,
        r#"<text:list-level-style-number text:level="1" style:num-format="1"/>"#,
        r#"<text:list-level-style-bullet text:level="2" text:bullet-char="•"/>"#,
        r#"</text:list-style>"#,
        r#"<text:list-style style:name="L2">"#,
        r#"<text:list-level-style-bullet text:level="1" text:bullet-char="•"/>"#,
        r#"</text:list-style>"#,
    );
    // A numbered style of styles.xml, not of content.xml.
    let styles_xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><office:document-styles {NS}><office:styles><text:list-style style:name="Numbering_20_123"><text:list-level-style-number text:level="1" style:num-format="1"/></text:list-style></office:styles></office:document-styles>"#
    );
    let body = concat!(
        r#"<text:list text:style-name="L1">"#,
        r#"<text:list-item><text:p>First</text:p>"#,
        r#"<text:list><text:list-item><text:p>Inner</text:p></text:list-item></text:list>"#,
        r#"</text:list-item>"#,
        r#"<text:list-item><text:p>Second</text:p></text:list-item>"#,
        r#"</text:list>"#,
        r#"<text:list text:style-name="L2">"#,
        r#"<text:list-item><text:p>Apple</text:p></text:list-item>"#,
        r#"<text:list-item><text:p>Pear</text:p></text:list-item>"#,
        r#"</text:list>"#,
        r#"<text:list text:style-name="Numbering_20_123">"#,
        r#"<text:list-item><text:p>Alpha</text:p></text:list-item>"#,
        r#"</text:list>"#,
        r#"<text:p>See<text:note text:id="ftn1" text:note-class="footnote">"#,
        r#"<text:note-citation>1</text:note-citation>"#,
        r#"<text:note-body><text:p>The note body.</text:p></text:note-body></text:note>"#,
        r#" and <text:a xlink:type="simple" xlink:href="https://example.org/odf">the site</text:a>.</text:p>"#,
        r#"<text:p>Last paragraph.</text:p>"#,
    );
    let data = odt(
        &content(styles, body),
        &[("styles.xml", styles_xml.as_bytes())],
    );
    let (md, _) = output(data.clone(), Format::Markdown);
    assert_eq!(
        md,
        concat!(
            "1. First\n  - Inner\n2. Second\n\n",
            "- Apple\n- Pear\n\n",
            "1. Alpha\n\n",
            "See[1](#odf-note-1) and [the site](https://example.org/odf).\n\n",
            "Last paragraph.\n\n",
            "1. The note body.\n",
        )
    );
    let (text, _) = output(data, Format::Text);
    assert_eq!(
        text,
        concat!(
            "1. First\n  - Inner\n2. Second\n\n",
            "- Apple\n- Pear\n\n",
            "1. Alpha\n\n",
            "See1 and the site.\n\n",
            "Last paragraph.\n\n",
            "1. The note body.\n",
        )
    );
}

/// A comment, a tracked deletion, a picture that is not in the package and
/// paragraph styles: each is left out with its line. The twin has none of
/// them and no line.
#[test]
fn skipped_parts_have_their_lines() {
    let styles = concat!(
        r#"<style:style style:name="P1" style:family="paragraph">"#,
        r##"<style:text-properties fo:color="#ff0000"/></style:style>"##,
    );
    let body = concat!(
        r#"<text:tracked-changes><text:changed-region text:id="ct1"><text:deletion>"#,
        r#"<office:change-info><dc:creator>A</dc:creator></office:change-info>"#,
        r#"<text:p>Deleted words</text:p></text:deletion></text:changed-region></text:tracked-changes>"#,
        r#"<text:p text:style-name="P1">Kept<text:change text:change-id="ct1"/> text"#,
        r#"<office:annotation><dc:creator>B</dc:creator><text:p>Comment words</text:p></office:annotation>.</text:p>"#,
        r#"<text:p><draw:frame draw:name="i1" svg:width="2cm" svg:height="1cm">"#,
        r#"<draw:image xlink:href="Pictures/missing.png"/></draw:frame>After picture."#,
        r#"<office:annotation><text:p>Second comment</text:p></office:annotation></text:p>"#,
    );
    let (text, log) = output(odt(&content(styles, body), &[]), Format::Text);
    assert_eq!(text, "Kept text.\n\nAfter picture.\n");
    // The skips of a kind are counted: one line for each kind.
    assert_eq!(
        log,
        [
            "odf: skipping 1 text:deletion (tracked deletions)",
            "odf: skipping 2 office:annotation (comments)",
            "odf: skipping 1 draw:image (pictures that cannot be shown), the first: \"Pictures/missing.png\": not in the package",
            "odf: the styles of text and paragraphs (fonts, colours, sizes) are not read",
        ]
    );

    let twin = concat!(
        r#"<text:p>Kept text.</text:p>"#,
        r#"<text:p><draw:frame draw:name="i1" svg:width="2cm" svg:height="1cm">"#,
        r#"<draw:image xlink:href="Pictures/red.png"/></draw:frame>After picture.</text:p>"#,
    );
    let red = png();
    let data = odt(&content("", twin), &[("Pictures/red.png", &red)]);
    let (text, log) = output(data, Format::Text);
    assert_eq!(text, "Kept text.\n\nAfter picture.\n");
    assert_eq!(log, Vec::<String>::new());
}

#[test]
fn an_encrypted_package_is_refused() {
    let manifest = concat!(
        r#"<?xml version="1.0" encoding="UTF-8"?>"#,
        r#"<manifest:manifest xmlns:manifest="urn:oasis:names:tc:opendocument:xmlns:manifest:1.0" manifest:version="1.3">"#,
        r#"<manifest:file-entry manifest:full-path="/" manifest:media-type="application/vnd.oasis.opendocument.text"/>"#,
        r#"<manifest:file-entry manifest:full-path="content.xml" manifest:media-type="text/xml" manifest:size="9000">"#,
        r#"<manifest:encryption-data manifest:checksum-type="SHA1/1K" manifest:checksum="AAAA">"#,
        r#"<manifest:algorithm manifest:algorithm-name="Blowfish CFB" manifest:initialisation-vector="AAAA"/>"#,
        r#"</manifest:encryption-data></manifest:file-entry>"#,
        r#"</manifest:manifest>"#,
    );
    let data = package(
        ODT,
        &[
            ("META-INF/manifest.xml", manifest.as_bytes()),
            ("content.xml", b"\x93\x01\xfe not XML"),
        ],
    );
    assert_eq!(
        open_error(data),
        "read ODF: the ODF file is encrypted",
        "the error names the encryption, not the bytes"
    );
    // Twin: the same package with no encryption data opens.
    let (text, _) = output(
        odt(&content("", "<text:p>Open</text:p>"), &[]),
        Format::Text,
    );
    assert_eq!(text, "Open\n");
}

#[test]
fn a_package_with_no_content_is_refused() {
    let data = package(ODT, &[("META-INF/manifest.xml", MANIFEST.as_bytes())]);
    assert_eq!(
        open_error(data),
        "read ODF: not an ODF file: no content.xml"
    );
}

#[test]
fn fields_give_their_text() {
    let body = concat!(
        r#"<text:p>Date <text:date text:date-value="2026-12-18">12/18/2026</text:date>, "#,
        r#"page <text:page-number text:select-page="current">7</text:page-number>, "#,
        r#"figure <text:sequence text:name="Illustration" text:formula="ooow:Illustration+1" style:num-format="1">2</text:sequence>.</text:p>"#,
    );
    let (text, _) = output(odt(&content("", body), &[]), Format::Text);
    assert_eq!(text, "Date 12/18/2026, page 7, figure 2.\n");
}

const ODS: &str = "application/vnd.oasis.opendocument.spreadsheet";

/// An ods with the sheets `body` (the `table:table` elements).
fn ods(body: &str) -> Vec<u8> {
    let content = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><office:document-content {NS} office:version="1.3"><office:body><office:spreadsheet>{body}</office:spreadsheet></office:body></office:document-content>"#
    );
    package(ODS, &[("content.xml", content.as_bytes())])
}

// O6
#[test]
fn sheets_give_named_tables() {
    let cell = |t: &str| format!("<table:table-cell><text:p>{t}</text:p></table:table-cell>");
    let row = |cells: &[&str]| {
        let cells: String = cells.iter().map(|t| cell(t)).collect();
        format!("<table:table-row>{cells}</table:table-row>")
    };
    let body = format!(
        r#"<table:table table:name="Budget">{}{}</table:table><table:table table:name="Notes">{}</table:table>"#,
        row(&["Item", "Cost"]),
        row(&["Rent", "900"]),
        row(&["Pay on the first"]),
    );
    let (html, log) = output_of(ods(&body), Format::Ods, Format::Html);
    let at = |s: &str| html.find(s).unwrap_or_else(|| panic!("{s} not in {html}"));
    assert!(at("<h2>Budget</h2>") < at("<table>"));
    assert!(at("Cost") < at("<h2>Notes</h2>"));
    assert!(at("<h2>Notes</h2>") < at("Pay on the first"));
    assert_eq!(html.matches("<table").count(), 2, "{html}");
    let (text, _) = output_of(ods(&body), Format::Ods, Format::Text);
    let order: Vec<usize> = [
        "Budget",
        "Item",
        "Cost",
        "Rent",
        "900",
        "Notes",
        "Pay on the first",
    ]
    .iter()
    .map(|t| {
        text.find(t)
            .unwrap_or_else(|| panic!("{t} not in {text:?}"))
    })
    .collect();
    assert!(order.windows(2).all(|w| w[0] < w[1]), "{text:?}");
    assert_eq!(log, Vec::<String>::new());
}

/// The offset of the central directory entry of `name`.
fn find_central(data: &[u8], name: &[u8]) -> Option<usize> {
    (0..data.len().saturating_sub(46)).find(|&i| {
        data[i..].starts_with(b"PK\x01\x02")
            && data[i + 46..].starts_with(name)
            && u16::from_le_bytes([data[i + 28], data[i + 29]]) as usize == name.len()
    })
}

// O10
#[test]
fn a_part_over_the_limit_is_refused() {
    let data = odt(&content("", "<text:p>Small</text:p>"), &[]);
    // The size field of the central directory entry of content.xml.
    let at = find_central(&data, b"content.xml").unwrap();
    let mut big = data.clone();
    big[at + 24..at + 28].copy_from_slice(&0x2000_0001u32.to_le_bytes());
    assert_eq!(
        open_error(big),
        "read ODF: content.xml is larger than 268435456 bytes"
    );
    // Twin: the real size opens.
    let (text, _) = output(data, Format::Text);
    assert_eq!(text, "Small\n");
}
