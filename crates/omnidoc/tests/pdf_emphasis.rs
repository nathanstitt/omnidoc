//! The PDF structure extraction finds bold and italic text from the style
//! of its font (rule `extract-emphasis` in `docs/port/PORTING.md`).

use omnidoc::{Document, MarkdownOptions, OpenOptions};

/// A one-page PDF with the fonts `/F0`, `/F1`, ... (`(base font name,
/// descriptor entries)`) and the content stream `content`. The fonts are
/// not embedded, so each gets a bundled substitute.
fn pdf(fonts: &[(&str, &str)], content: &str) -> Vec<u8> {
    let mut objects: Vec<String> = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".into(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into(),
    ];
    let first_font = 5;
    let names: String = (0..fonts.len())
        .map(|i| format!("/F{i} {} 0 R ", first_font + 2 * i))
        .collect();
    objects.push(format!(
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << {names}>> >> /Contents 4 0 R >>"
    ));
    objects.push(format!(
        "<< /Length {} >>\nstream\n{content}endstream",
        content.len()
    ));
    for (i, (name, desc)) in fonts.iter().enumerate() {
        let desc_ref = first_font + 2 * i + 1;
        objects.push(format!(
            "<< /Type /Font /Subtype /Type1 /BaseFont /{name} /FontDescriptor {desc_ref} 0 R >>"
        ));
        // Nonsymbolic, unless the test gives its own flags.
        let flags = if desc.contains("/Flags") {
            ""
        } else {
            "/Flags 32"
        };
        objects.push(format!(
            "<< /Type /FontDescriptor /FontName /{name} {flags} {desc} >>"
        ));
    }
    let mut out = b"%PDF-1.7\n".to_vec();
    let mut offsets = Vec::new();
    for (i, o) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n{o}\nendobj\n", i + 1).as_bytes());
    }
    let xref = out.len();
    let size = objects.len() + 1;
    out.extend_from_slice(format!("xref\n0 {size}\n0000000000 65535 f \n").as_bytes());
    for off in offsets {
        out.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(
        format!("trailer\n<< /Size {size} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n").as_bytes(),
    );
    out
}

/// One line of `text` in each font, 40 points apart.
fn lines(fonts: &[(&str, &str, &str)]) -> Vec<u8> {
    let mut content = String::new();
    for (i, (_, _, text)) in fonts.iter().enumerate() {
        let y = 700 - 40 * i;
        content.push_str(&format!("BT /F{i} 12 Tf 72 {y} Td ({text}) Tj ET\n"));
    }
    let fonts: Vec<(&str, &str)> = fonts.iter().map(|(n, d, _)| (*n, *d)).collect();
    pdf(&fonts, &content)
}

fn markdown(pdf: Vec<u8>) -> String {
    let doc = Document::open_bytes(pdf, OpenOptions::new().bundled_fonts()).expect("the PDF opens");
    let mut buf = Vec::new();
    doc.write_markdown(&mut buf, &MarkdownOptions::default())
        .expect("the Markdown writes");
    // A line break first, so that each line can be matched with its breaks.
    format!("\n{}", String::from_utf8(buf).expect("UTF-8"))
}

#[test]
fn bold_and_italic_from_the_font_name() {
    let md = markdown(lines(&[
        ("Helvetica", "", "Plain words here"),
        ("Helvetica-Bold", "", "Bold words here"),
        ("Helvetica-Oblique", "", "Slanted words here"),
        ("Times-BoldItalic", "", "Both words here"),
    ]));
    assert!(md.contains("\nPlain words here\n"), "{md}");
    assert!(md.contains("\n**Bold words here**\n"), "{md}");
    assert!(md.contains("\n_Slanted words here_\n"), "{md}");
    assert!(md.contains("\n_**Both words here**_\n"), "{md}");
}

// ISO 32000-1 9.8.2: the ForceBold and Italic flags, `/FontWeight` and
// `/ItalicAngle` of the descriptor.
#[test]
fn bold_and_italic_from_the_descriptor() {
    let md = markdown(lines(&[
        ("Arial", "", "Plain words here"),
        ("Arial", "/FontWeight 700", "Weight words here"),
        ("Arial", "/Flags 262176", "Forced words here"),
        ("Arial", "/ItalicAngle -12", "Angle words here"),
        ("Arial", "/Flags 96", "Flag words here"),
    ]));
    assert!(md.contains("\nPlain words here\n"), "{md}");
    assert!(md.contains("\n**Weight words here**\n"), "{md}");
    assert!(md.contains("\n**Forced words here**\n"), "{md}");
    assert!(md.contains("\n_Angle words here_\n"), "{md}");
    assert!(md.contains("\n_Flag words here_\n"), "{md}");
}

// Rule `pdfwrite-font-descriptor`: the PDF writer names each font by its
// PostScript name and gives the flags and the italic angle of the face
// (ISO 32000-1 9.6.4, 9.8), so bold and italic survive a round trip.
#[test]
fn written_pdf_keeps_bold_and_italic() {
    for family in ["Helvetica", "Times", "Go"] {
        let html = format!(
            "<body style=\"font-family: {family}\"><p>Plain words here</p>\
             <p><b>Bold words here</b></p><p><i>Slanted words here</i></p>\
             <p><b><i>Both words here</i></b></p></body>"
        );
        let doc = Document::open_bytes_as(
            omnidoc::Format::Html,
            html.into_bytes(),
            OpenOptions::new().bundled_fonts(),
        )
        .expect("the HTML opens");
        let mut pdf = Vec::new();
        doc.write_pdf(&mut pdf, &omnidoc::PdfOptions::default())
            .expect("the PDF is written");
        let md = markdown(pdf);
        assert!(md.contains("\nPlain words here\n"), "{family}: {md}");
        assert!(md.contains("\n**Bold words here**\n"), "{family}: {md}");
        assert!(md.contains("\n_Slanted words here_\n"), "{family}: {md}");
        assert!(md.contains("\n_**Both words here**_\n"), "{family}: {md}");
    }
}

// Rule `extract-synthetic-emphasis`: fill and stroke text (render mode 2)
// is bold, and a text matrix that slants the glyphs is italic; producers
// make bold and italic of a regular font this way.
#[test]
fn synthetic_bold_and_slant() {
    let md = markdown(pdf(
        &[("Helvetica", "")],
        "BT /F0 12 Tf 72 700 Td (Plain words here) Tj ET\n\
         q BT /F0 12 Tf 2 Tr 0.4 w 72 660 Td (Stroked words here) Tj ET Q\n\
         BT /F0 12 Tf 1 0 0.25 1 72 620 Tm (Slanted words here) Tj ET\n\
         BT /F0 12 Tf 1 Tr 72 580 Td (Outline words here) Tj ET\n",
    ));
    assert!(md.contains("\nPlain words here\n"), "{md}");
    assert!(md.contains("\n**Stroked words here**\n"), "{md}");
    assert!(md.contains("\n_Slanted words here_\n"), "{md}");
    assert!(md.contains("\nOutline words here\n"), "{md}");
}

// Rule `extract-emphasis-blocks`: a heading and a table cell keep the bold
// and italic runs of their words.
#[test]
fn emphasis_in_headings_and_cells() {
    let md = markdown(pdf(
        &[
            ("Helvetica", ""),
            ("Helvetica-Oblique", ""),
            ("Helvetica-Bold", ""),
        ],
        "BT /F0 24 Tf 72 720 Td (Title with ) Tj /F1 24 Tf (slanted words) Tj ET\n\
         BT /F0 12 Tf 72 680 Td (A paragraph of plain words under the title.) Tj ET\n\
         0.5 w 60 610 m 400 610 l S 60 595 m 400 595 l S 60 580 m 400 580 l S\n\
         60 565 m 400 565 l S 60 565 m 60 610 l S 260 565 m 260 610 l S\n\
         400 565 m 400 610 l S\n\
         BT /F0 12 Tf 72 600 Td (Name) Tj 200 0 Td (Value) Tj ET\n\
         BT /F2 12 Tf 72 585 Td (alpha) Tj /F0 12 Tf 200 0 Td (one) Tj ET\n\
         BT /F0 12 Tf 72 570 Td (beta) Tj /F1 12 Tf 200 0 Td (two) Tj ET\n",
    ));
    assert!(md.contains("# Title with _slanted words_"), "{md}");
    assert!(md.contains("**alpha**"), "{md}");
    assert!(md.contains("_two_"), "{md}");
}

// Bold words in a line of plain words are a bold run.
#[test]
fn bold_run_in_a_line() {
    let md = markdown(pdf(
        &[("Helvetica", ""), ("Helvetica-Bold", "")],
        "BT /F0 12 Tf 72 700 Td (one ) Tj /F1 12 Tf (two three) Tj /F0 12 Tf ( four) Tj ET\n",
    ));
    assert!(md.contains("one **two three** four"), "{md}");
}
