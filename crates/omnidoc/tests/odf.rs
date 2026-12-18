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

/// ODF 1.4 can encrypt the whole package: the zip then holds one entry
/// `encrypted-package` with encryption data and no plain `content.xml`.
#[test]
fn a_package_encrypted_as_a_whole_is_refused() {
    let manifest = concat!(
        r#"<?xml version="1.0" encoding="UTF-8"?>"#,
        r#"<manifest:manifest xmlns:manifest="urn:oasis:names:tc:opendocument:xmlns:manifest:1.0" manifest:version="1.4">"#,
        r#"<manifest:file-entry manifest:full-path="/" manifest:media-type="application/vnd.oasis.opendocument.text"/>"#,
        r#"<manifest:file-entry manifest:full-path="encrypted-package" manifest:media-type="application/octet-stream" manifest:size="9000">"#,
        r#"<manifest:encryption-data><manifest:algorithm manifest:algorithm-name="http://www.w3.org/2009/xmlenc11#aes256-gcm" manifest:initialisation-vector="AAAA"/>"#,
        r#"</manifest:encryption-data></manifest:file-entry>"#,
        r#"</manifest:manifest>"#,
    );
    let data = package(
        ODT,
        &[
            ("META-INF/manifest.xml", manifest.as_bytes()),
            ("encrypted-package", b"\x93\x01\xfe encrypted bytes"),
        ],
    );
    assert_eq!(open_error(data), "read ODF: the ODF file is encrypted");
}

#[test]
fn a_package_with_no_content_is_refused() {
    let data = package(ODT, &[("META-INF/manifest.xml", MANIFEST.as_bytes())]);
    assert_eq!(
        open_error(data),
        "read ODF: not an ODF file: no content.xml"
    );
}

/// The header and the footer of the master page of a text document are
/// in the text output: the header before the body, the footer after it.
#[test]
fn headers_and_footers_give_their_text() {
    let styles = format!(
        concat!(
            r#"<office:document-styles {}><office:master-styles>"#,
            r#"<style:master-page style:name="Standard" style:page-layout-name="pm1">"#,
            r#"<style:header><text:p>Company report</text:p></style:header>"#,
            r#"<style:footer><text:p>Page <text:page-number>1</text:page-number></text:p></style:footer>"#,
            r#"</style:master-page></office:master-styles></office:document-styles>"#,
        ),
        NS
    );
    let data = odt(
        &content("", "<text:p>Body text</text:p>"),
        &[("styles.xml", styles.as_bytes())],
    );
    let (text, log) = output(data, Format::Text);
    assert_eq!(text, "Company report\n\nBody text\n\nPage 1\n");
    assert_eq!(log, Vec::<String>::new());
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

const ODP: &str = "application/vnd.oasis.opendocument.presentation";

/// A page layout `pm1` of `w` x `h` and a master page `Default` that uses
/// it, as `styles.xml` of a presentation holds them.
fn styles_xml(w: &str, h: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><office:document-styles {NS} office:version="1.3"><office:automatic-styles><style:page-layout style:name="pm1"><style:page-layout-properties fo:page-width="{w}" fo:page-height="{h}"/></style:page-layout></office:automatic-styles><office:master-styles><style:master-page style:name="Default" style:page-layout-name="pm1"/></office:master-styles></office:document-styles>"#
    )
}

/// An odp with the pages `body` (the `draw:page` elements) and the other
/// `parts`.
fn odp(body: &str, parts: &[(&str, &[u8])]) -> Vec<u8> {
    let content = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><office:document-content {NS} xmlns:presentation="urn:oasis:names:tc:opendocument:xmlns:presentation:1.0" office:version="1.3"><office:body><office:presentation>{body}</office:presentation></office:body></office:document-content>"#
    );
    let mut all: Vec<(&str, &[u8])> = vec![("content.xml", content.as_bytes())];
    all.extend_from_slice(parts);
    package(ODP, &all)
}

/// A page with the master page `master` and one text box.
fn page(master: &str, text: &str) -> String {
    format!(
        r#"<draw:page draw:name="p" draw:master-page-name="{master}"><draw:frame svg:width="10cm" svg:height="2cm"><draw:text-box><text:p>{text}</text:p></draw:text-box></draw:frame></draw:page>"#
    )
}

fn open_odp(data: Vec<u8>) -> Document {
    Document::open_bytes(data, OpenOptions::new().bundled_fonts()).unwrap()
}

// P1
#[test]
fn pages_give_sections() {
    let body = format!(
        "{}{}",
        page("Default", "First slide"),
        page("Default", "Second slide")
    );
    // With a page size the pipeline pages the output: one page for each
    // section.
    let styles = styles_xml("28cm", "15.75cm");
    let sized = odp(&body, &[("styles.xml", styles.as_bytes())]);
    assert_eq!(open_odp(sized).page_count(), 2);
    let data = odp(&body, &[]);
    let (text, log) = output_of(data, Format::Odp, Format::Text);
    let first = text.find("First slide").unwrap();
    let second = text.find("Second slide").unwrap();
    assert!(first < second, "{text:?}");
    assert_eq!(log, Vec::<String>::new());
}

// P2
#[test]
fn the_page_size_is_the_layout() {
    let body = page("Default", "Slide");
    let styles = styles_xml("28cm", "15.75cm");
    let doc = open_odp(odp(&body, &[("styles.xml", styles.as_bytes())]));
    let (w, h) = doc.page_size(0).unwrap();
    assert!(
        (w - 793.7).abs() < 0.1 && (h - 446.5).abs() < 0.1,
        "{w} x {h}"
    );

    // The twins: no layout, no master page, or a value that is not a
    // length give the default page size of the HTML pipeline.
    let plain = open_odp(odp(&body, &[])).page_size(0).unwrap();
    assert!((plain.0 - 793.7).abs() > 1.0, "{plain:?}");
    let no_master = open_odp(odp(
        &page("Other", "Slide"),
        &[("styles.xml", styles.as_bytes())],
    ));
    assert_eq!(no_master.page_size(0).unwrap(), plain);
    let bad = styles_xml("wide", "15.75cm");
    let bad = open_odp(odp(&body, &[("styles.xml", bad.as_bytes())]));
    assert_eq!(bad.page_size(0).unwrap(), plain);
}

// P2: the layout of the FIRST page decides.
#[test]
fn the_first_page_names_the_master() {
    let styles = styles_xml("20cm", "10cm");
    let body = format!("{}{}", page("Default", "A"), page("Other", "B"));
    let doc = open_odp(odp(&body, &[("styles.xml", styles.as_bytes())]));
    let (w, h) = doc.page_size(0).unwrap();
    assert!(
        (w - 566.9).abs() < 0.1 && (h - 283.5).abs() < 0.1,
        "{w} x {h}"
    );
}

// P3
#[test]
fn pictures_and_notes() {
    let body = format!(
        r#"<draw:page draw:master-page-name="Default"><draw:frame svg:width="2cm" svg:height="2cm"><draw:image xlink:href="Pictures/a.png"/></draw:frame><presentation:notes><draw:page-thumbnail/><draw:frame><draw:text-box><text:p>Say this aloud</text:p></draw:text-box></draw:frame></presentation:notes></draw:page>{}"#,
        r#"<draw:page draw:master-page-name="Default"><presentation:notes><draw:frame><draw:text-box><text:p>And this</text:p></draw:text-box></draw:frame></presentation:notes><draw:frame><draw:text-box><text:p>Visible</text:p></draw:text-box></draw:frame></draw:page>"#
    );
    let png = png();
    let data = odp(&body, &[("Pictures/a.png", &png)]);
    let (html, log) = output_of(data, Format::Odp, Format::Html);
    assert!(html.contains("data:image/png;base64,"), "{html}");
    assert!(!html.contains("Say this aloud") && !html.contains("And this"));
    assert!(html.contains("Visible"));
    assert_eq!(log, ["odf: skipping 2 presentation:notes (speaker notes)"]);
    // The twin: a page with no notes has no line.
    let (_, log) = output_of(
        odp(&page("Default", "Plain"), &[]),
        Format::Odp,
        Format::Text,
    );
    assert_eq!(log, Vec::<String>::new());
}
