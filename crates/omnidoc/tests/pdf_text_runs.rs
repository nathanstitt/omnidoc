//! The PDF writer puts a run of glyphs in one text object (rule
//! `pdf-text-runs`): one `BT`, a `Tf` when the font changes, one `Tm` for
//! each baseline, and a `TJ` array whose adjustments put each glyph at its
//! laid-out position. The positions and the extracted text are the same as
//! with one text object for each glyph.

use std::sync::Arc;

use omnidoc::{Document, MarkdownOptions, OpenOptions, PdfOptions};
use omnidoc_content::{Interpreter, TextGlyph};
use omnidoc_font::{Face, Runes, Style};
use omnidoc_layout::{GlyphItem, Item, Page, Pages, RuleItem};
use omnidoc_raster::{PageResources, RasterDevice};
use omnidoc_render::{Matrix, Rgba8};

/// The precision of a number that the writer writes: 4 decimals, so a
/// value is at most 0.00005 from its true value. A position adds two such
/// errors at most.
const PRECISION: f64 = 1e-4;

const BLACK: Rgba8 = Rgba8 {
    r: 0,
    g: 0,
    b: 0,
    a: 255,
};

const RED: Rgba8 = Rgba8 {
    r: 255,
    g: 0,
    b: 0,
    a: 255,
};

fn face(family: &str, bold: bool) -> Arc<Face> {
    Arc::new(
        Face::load_standard(
            family,
            Style {
                bold,
                italic: false,
            },
        )
        .expect("a bundled substitute"),
    )
}

fn glyph(face: &Arc<Face>, c: char, x: f64, y: f64, size: f64, color: Rgba8) -> Item {
    let gid = face.gid(c as u32).expect("the face maps the character");
    Item::Glyph(GlyphItem {
        outline: face.outline_shared(gid),
        x_pt: x,
        y_pt: y,
        size_pt: size,
        color,
        face: Some(face.clone()),
        gid: gid as u16,
        runes: Runes::One(c),
        rotate: 0.0,
    })
}

/// The glyphs of `text` from `x` on the baseline `y`; `extra(i, c)` is the
/// space added after glyph `i` (letter-spacing, a justified gap, a kern).
fn line(
    face: &Arc<Face>,
    text: &str,
    x: f64,
    y: f64,
    size: f64,
    color: Rgba8,
    extra: impl Fn(usize, char) -> f64,
) -> (Vec<Item>, f64) {
    let mut items = Vec::new();
    let mut pen = x;
    for (i, c) in text.chars().enumerate() {
        items.push(glyph(face, c, pen, y, size, color));
        let gid = face.gid(c as u32).expect("the face maps the character");
        pen += face.glyph_advance(gid) * size + extra(i, c);
    }
    (items, pen)
}

fn write(items: Vec<Item>) -> Vec<u8> {
    let pages = Pages {
        pages: vec![Page {
            width_pt: 400.0,
            height_pt: 300.0,
            items,
        }],
        ..Pages::default()
    };
    let mut out = Vec::new();
    omnidoc_pdfwrite::write_document(&mut out, &pages, &omnidoc_pdfwrite::Options::default())
        .expect("the PDF is written");
    out
}

/// The content stream of the first page, and the glyphs that the content
/// interpreter shows (origins in page space, y down).
fn read(pdf: Vec<u8>) -> (String, Vec<TextGlyph>) {
    let doc = Arc::new(omnidoc_pdf::Document::parse(pdf).expect("the PDF parses"));
    let page = doc.page(0).expect("one page");
    let content = page.content_bytes(&doc).expect("the content decodes");
    let h = page.media_box.height();
    let res = Arc::new(PageResources::new(
        doc.clone(),
        page.resources.clone(),
        None,
        "test",
    ));
    let mut dev = RasterDevice::new(400, 300, BLACK).expect("a device");
    let mut glyphs = Vec::new();
    let mut sink = |g: TextGlyph| glyphs.push(g);
    let opts = omnidoc_content::Options {
        text_sink: Some(&mut sink),
        ..omnidoc_content::Options::default()
    };
    let base = Matrix {
        a: 1.0,
        b: 0.0,
        c: 0.0,
        d: -1.0,
        e: 0.0,
        f: h,
    };
    Interpreter::new(&mut dev, Some(res), base, opts).run(&content);
    (
        String::from_utf8(content).expect("the content is ASCII"),
        glyphs,
    )
}

fn count_ops(content: &str, op: &str) -> usize {
    content.split_whitespace().filter(|t| *t == op).count()
}

/// Each glyph that the interpreter shows is at the laid-out origin of the
/// glyph item at the same index, with its character.
fn assert_positions(items: &[Item], shown: &[TextGlyph]) {
    assert_positions_in(items, shown, Matrix::IDENTITY);
}

/// [`assert_positions`] for glyph items in a transform `m` (a
/// [`Item::TransformPush`] around them): each shown glyph is at the
/// laid-out origin through `m`, with the size of its em through `m`.
fn assert_positions_in(items: &[Item], shown: &[TextGlyph], m: Matrix) {
    let laid: Vec<&GlyphItem> = items
        .iter()
        .filter_map(|it| match it {
            Item::Glyph(g) => Some(g),
            _ => None,
        })
        .collect();
    assert_eq!(laid.len(), shown.len(), "the glyph count");
    for (i, (l, s)) in laid.iter().zip(shown).enumerate() {
        let c = l.runes.as_slice()[0];
        let (x, y) = m.apply(l.x_pt, l.y_pt);
        let (ux, uy) = m.apply_vector(0.0, l.size_pt);
        assert_eq!(s.rune, c as u32, "glyph {i}");
        assert!(
            (s.x - x).abs() <= PRECISION && (s.y - y).abs() <= PRECISION,
            "glyph {i} ({c}) at ({}, {}), laid out at ({x}, {y})",
            s.x,
            s.y,
        );
        assert!(
            (s.size_pt - ux.hypot(uy)).abs() <= PRECISION,
            "glyph {i} size {}",
            s.size_pt
        );
    }
}

#[test]
fn line_is_one_text_object() {
    let helv = face("Helvetica", false);
    // The baseline is written 29.3438, half a unit of the last decimal
    // from its value: the glyphs after the first are still on it.
    let (items, _) = line(
        &helv,
        "Hello, world",
        10.0,
        29.34375,
        12.0,
        BLACK,
        |_, _| 0.0,
    );
    let (content, shown) = read(write(items.clone()));
    assert_eq!(count_ops(&content, "BT"), 1, "{content}");
    assert_eq!(count_ops(&content, "ET"), 1, "{content}");
    assert_eq!(count_ops(&content, "Tf"), 1, "{content}");
    assert_eq!(count_ops(&content, "Tm"), 1, "{content}");
    assert_eq!(count_ops(&content, "Tj"), 0, "{content}");
    assert!(count_ops(&content, "TJ") >= 1, "{content}");
    assert_positions(&items, &shown);
}

#[test]
fn font_change_writes_a_new_tf() {
    let helv = face("Helvetica", false);
    let bold = face("Helvetica", true);
    let mono = face("Courier", false);
    let (mut items, x) = line(&helv, "Plain ", 10.0, 50.0, 12.0, BLACK, |_, _| 0.0);
    let (more, x) = line(&bold, "bold ", x, 50.0, 12.0, BLACK, |_, _| 0.0);
    items.extend(more);
    let (more, _) = line(&mono, "mono", x, 50.0, 12.0, BLACK, |_, _| 0.0);
    items.extend(more);
    let (content, shown) = read(write(items.clone()));
    assert_eq!(count_ops(&content, "BT"), 1, "{content}");
    assert_eq!(count_ops(&content, "Tf"), 3, "{content}");
    assert_eq!(count_ops(&content, "Tm"), 1, "{content}");
    assert_positions(&items, &shown);
}

#[test]
fn positions_are_exact_with_spacing() {
    let helv = face("Helvetica", false);
    let mono = face("Courier", false);
    // A kern before "o", letter-spacing, a justified gap at each space, a
    // second line, a size change, a colour change and a glyph that is laid
    // out to the left of the pen.
    let (mut items, _) = line(&helv, "AVo To", 10.0, 40.0, 12.0, BLACK, |i, _| {
        if i == 1 {
            -0.734
        } else {
            0.0
        }
    });
    let (more, _) = line(&helv, "spaced", 10.0, 60.0, 11.0, BLACK, |_, _| 1.5);
    items.extend(more);
    let (more, x) = line(&mono, "just one line", 10.0, 80.0, 9.5, BLACK, |_, c| {
        if c == ' ' {
            7.123_456
        } else {
            0.0
        }
    });
    items.extend(more);
    let (more, _) = line(&mono, "red", x, 80.0, 9.5, RED, |_, _| 0.0);
    items.extend(more);
    let (more, _) = line(&helv, "big", x + 40.0, 80.0, 20.0, BLACK, |_, _| 0.0);
    items.extend(more);
    items.push(glyph(&helv, 'z', 5.0, 80.0, 20.0, BLACK));
    let (_, shown) = read(write(items.clone()));
    assert_positions(&items, &shown);
}

#[test]
fn paint_between_glyphs_ends_the_text_object() {
    let helv = face("Helvetica", false);
    let (mut items, x) = line(&helv, "ab", 10.0, 50.0, 12.0, BLACK, |_, _| 0.0);
    items.push(Item::Rule(RuleItem {
        x_pt: 10.0,
        y_pt: 52.0,
        w_pt: x - 10.0,
        h_pt: 1.0,
        color: RED,
        ..RuleItem::default()
    }));
    let (more, _) = line(&helv, "cd", x, 50.0, 12.0, BLACK, |_, _| 0.0);
    items.extend(more);
    let (content, shown) = read(write(items.clone()));
    assert_eq!(count_ops(&content, "BT"), 2, "{content}");
    // The rule is painted between the two text objects.
    let et = content.find("ET").expect("an ET");
    let fill = content.find("\nf\n").expect("a fill");
    let bt2 = content.rfind("BT").expect("a second BT");
    assert!(et < fill && fill < bt2, "{content}");
    assert_positions(&items, &shown);
}

/// A line with a kern, letter-spacing and a justified gap, in the
/// transform `m`; the content and the glyphs that the interpreter shows.
fn transformed_line(m: Matrix) -> (Vec<Item>, String, Vec<TextGlyph>) {
    let helv = face("Helvetica", false);
    let (glyphs, _) = line(
        &helv,
        "AVo To yes",
        40.0,
        150.0,
        12.0,
        BLACK,
        |i, c| match (i, c) {
            (1, _) => -0.734,
            (_, ' ') => 3.25,
            _ => 0.4,
        },
    );
    let mut items = vec![Item::TransformPush(m)];
    items.extend(glyphs);
    items.push(Item::TransformPop);
    let (content, shown) = read(write(items.clone()));
    (items, content, shown)
}

/// A line rotated by 30 degrees is one `Tm`, and each glyph is at its
/// place along the rotated baseline.
#[test]
fn rotated_line_is_exact() {
    let m = Matrix::translate(-150.0, -150.0)
        .then(Matrix::rotate(30f64.to_radians()))
        .then(Matrix::translate(150.0, 150.0));
    let (items, content, shown) = transformed_line(m);
    assert_eq!(count_ops(&content, "Tm"), 1, "{content}");
    assert_positions_in(&items, &shown, m);
}

/// A skewed line (a shear of the text matrix) is one `Tm`, and each glyph
/// is at its place.
#[test]
fn skewed_line_is_exact() {
    let m = Matrix::skew(0.3, 0.0).then(Matrix::translate(-40.0, 0.0));
    let (items, content, shown) = transformed_line(m);
    assert_eq!(count_ops(&content, "Tm"), 1, "{content}");
    assert_positions_in(&items, &shown, m);
}

/// A standard 14 face is embedded as Type 1, with one-byte codes: the
/// widths and the adjustments of a `TJ` array place each glyph as with the
/// two-byte codes of a TrueType face.
#[test]
fn type1_line_with_adjustments_is_exact() {
    let times = face("Times", false);
    assert!(!times.is_open_type(), "the bundled Times is Type 1");
    let (items, _) = line(
        &times,
        "Wave, AV ok",
        10.0,
        50.0,
        13.0,
        BLACK,
        |i, c| match (i, c) {
            (0, _) => -1.1,
            (_, ' ') => 5.5,
            _ => 0.25,
        },
    );
    let pdf = write(items.clone());
    assert!(
        String::from_utf8_lossy(&pdf).contains("/Subtype /Type1"),
        "a Type 1 font"
    );
    let (content, shown) = read(pdf);
    assert_eq!(count_ops(&content, "Tm"), 1, "{content}");
    // Each glyph is followed by letter-spacing, so each string of the
    // array is one glyph: one byte, two hex digits.
    let array = content
        .split('[')
        .nth(1)
        .and_then(|s| s.split(']').next())
        .expect("a TJ array");
    let parts: Vec<&str> = array.split(['<', '>']).collect();
    let strings: Vec<&str> = parts.iter().skip(1).step_by(2).copied().collect();
    let adjustments: Vec<&str> = parts.iter().step_by(2).copied().collect();
    assert_eq!(strings.len(), 11, "{content}");
    assert!(strings.iter().all(|s| s.len() == 2), "{content}");
    assert!(
        adjustments.iter().filter(|a| !a.trim().is_empty()).count() >= 10,
        "{content}"
    );
    assert_positions(&items, &shown);
}

/// A glyph above or below the baseline of the text object (a dot, a mark,
/// a superscript) gets a text rise, not two `Tm` operators (one to go to
/// it and one to come back).
#[test]
fn glyph_off_the_baseline_gets_a_rise() {
    let helv = face("Helvetica", false);
    let (mut items, x) = line(&helv, "ab", 10.0, 50.0, 12.0, BLACK, |_, _| 0.0);
    items.push(glyph(&helv, '.', x - 4.0, 46.123_456, 12.0, BLACK));
    items.push(glyph(&helv, '.', x - 3.0, 53.5, 12.0, BLACK));
    let (more, _) = line(&helv, "cd", x, 50.0, 12.0, BLACK, |_, _| 0.0);
    items.extend(more);
    let (content, shown) = read(write(items.clone()));
    assert_eq!(count_ops(&content, "Tm"), 1, "{content}");
    assert_positions(&items, &shown);
}

/// The PDF that the writer writes for an HTML document.
fn html_pdf(html: &str) -> Vec<u8> {
    let doc = Document::open_bytes_as(
        omnidoc::Format::Html,
        html.as_bytes().to_vec(),
        OpenOptions::new().bundled_fonts(),
    )
    .expect("the HTML opens");
    let mut pdf = Vec::new();
    doc.write_pdf(&mut pdf, &PdfOptions::default())
        .expect("the PDF is written");
    pdf
}

/// The Naskh face puts the dots of a letter above or below the baseline:
/// a line of Arabic is one `Tm`.
#[test]
fn arabic_line_is_one_text_matrix() {
    let pdf = html_pdf("<body><p dir=\"rtl\">مرحبا بالعالم، هذا نص عربي.</p></body>");
    let (content, _) = read(pdf);
    assert_eq!(count_ops(&content, "Tm"), 1, "{content}");
}

/// The text of an HTML document after a round trip through the PDF writer
/// and the PDF structure extraction.
fn round_trip_text(html: &str) -> String {
    let pdf = html_pdf(html);
    let doc = Document::open_bytes(pdf, OpenOptions::new().bundled_fonts()).expect("the PDF opens");
    let mut out = Vec::new();
    doc.write_text(&mut out, &MarkdownOptions::default())
        .expect("the text writes");
    String::from_utf8(out).expect("UTF-8")
}

fn words(s: &str) -> Vec<&str> {
    s.split_whitespace().collect()
}

#[test]
fn paragraph_extracts_its_words() {
    let text = "The quick brown fox jumps over the lazy dog, and then it sleeps.";
    let got = round_trip_text(&format!(
        "<body style=\"font-family: Helvetica\"><p>{text}</p></body>"
    ));
    assert_eq!(got.trim(), text, "{got}");
}

#[test]
fn justified_lines_extract_their_words() {
    let text = "Justified text puts the extra space of each line in the gaps between \
                its words, so the gaps are wider than one space and differ from line \
                to line, but each gap is still one break between two words.";
    let got = round_trip_text(&format!(
        "<body style=\"font-family: Times\"><p style=\"width: 220px; text-align: justify\">\
         {text}</p></body>"
    ));
    assert_eq!(words(&got), words(text), "{got}");
}

#[test]
fn letter_spacing_keeps_the_words() {
    let text = "Spaced out letters stay words";
    let got = round_trip_text(&format!(
        "<body style=\"font-family: Courier\"><p style=\"letter-spacing: 3px\">{text}</p></body>"
    ));
    assert_eq!(got.trim(), text, "{got}");
}

/// Arabic shapes into joined forms, and the bundled Naskh face draws the
/// dots of a letter as glyphs of their own on a tooth that several letters
/// share: the glyph codes do not give the text, so it comes back from the
/// `/ActualText` of each cluster, in logical order.
#[test]
fn arabic_line_extracts_in_logical_order() {
    let text = "مرحبا بالعالم، هذا نص عربي.";
    let got = round_trip_text(&format!("<body><p dir=\"rtl\">{text}</p></body>"));
    assert_eq!(got.trim(), text, "{got}");
}

#[test]
fn hebrew_line_extracts_in_logical_order() {
    let text = "שלום עולם, זה טקסט בעברית.";
    let got = round_trip_text(&format!("<body><p dir=\"rtl\">{text}</p></body>"));
    assert_eq!(got.trim(), text, "{got}");
}

#[test]
fn mixed_sizes_keep_the_words() {
    let got = round_trip_text(
        "<body style=\"font-family: Times\"><p><span style=\"font-size: 30px\">Big</span> \
         and <sup>super</sup> and <sub>sub</sub> and <small>small</small> on one line.</p></body>",
    );
    assert_eq!(
        got.trim(),
        "Big and super and sub and small on one line.",
        "{got}"
    );
}

/// Latin text in vertical writing is turned on its side: its baseline goes
/// down the page, and its words are along that baseline. The columns are
/// read from the right.
#[test]
fn vertical_text_extracts_its_words() {
    let got = round_trip_text(
        "<body style=\"font-family: Helvetica\"><p style=\"writing-mode: vertical-rl; \
         height: 150px\">Vertical text reads down the column</p></body>",
    );
    assert_eq!(
        words(&got),
        ["Vertical", "text", "reads", "down", "the", "column"],
        "{got}"
    );
}
