//! The footnotes, endnotes and comments of a DOCX on its pages. Each
//! document is a model that the writer of `omnidoc-docx` writes and the
//! reader reads again, then the render of [`docx_document`].

use std::collections::BTreeMap;

use omnidoc_docx::{
    Block, Comment, Document as Docx, Drawing, NoteProps, NoteSep, Notes, ParaChild, Paragraph,
    Run, RunContent, SectionProps, Story, Table, TableCell, TableRow, Twips,
};
use omnidoc_layout::{EdgeSide, Item, Page};

use crate::document::docx_document;
use crate::Document;

fn run(content: RunContent) -> ParaChild {
    ParaChild::Run(Run {
        content,
        ..Run::default()
    })
}

fn text(t: &str) -> ParaChild {
    run(RunContent::Text(t.into()))
}

fn para(content: Vec<ParaChild>) -> Block {
    Block::Paragraph(Paragraph {
        content,
        ..Paragraph::default()
    })
}

/// A page of 4 by 4 inches with margins of half an inch: the page area is
/// 216 points high, from Y 36 to Y 252.
fn small_section() -> SectionProps {
    SectionProps {
        page_w: Twips(5760),
        page_h: Twips(5760),
        margin_top: Twips(720),
        margin_bottom: Twips(720),
        margin_left: Twips(720),
        margin_right: Twips(720),
        ..SectionProps::default()
    }
}

/// The separator notes of a notes part, as Word writes them.
fn notes_part(notes: Vec<(i64, Vec<Block>)>) -> Notes {
    let mut part = Notes::default();
    part.by_id.insert(
        -1,
        vec![para(vec![run(RunContent::NoteSep(NoteSep::Separator))])],
    );
    part.by_id.insert(
        0,
        vec![para(vec![run(RunContent::NoteSep(NoteSep::Continuation))])],
    );
    part.types_by_id.insert(-1, "separator".into());
    part.types_by_id.insert(0, "continuationSeparator".into());
    part.by_id.extend(notes);
    part
}

fn doc_with(body: Vec<Block>) -> Docx {
    Docx {
        body,
        section: small_section(),
        ..Docx::default()
    }
}

/// The document after the writer and the reader, rendered.
fn render(doc: &Docx) -> Document {
    let bytes = doc.to_bytes().expect("the writer writes the package");
    let again = Docx::open_bytes(&bytes).expect("the package opens");
    docx_document(&again)
}

/// The characters of the glyphs of a page with their Y, in paint order.
/// Spaces have no glyph.
fn glyphs(page: &Page) -> Vec<(char, f64)> {
    page.items
        .iter()
        .filter_map(|it| match it {
            Item::Glyph(g) => Some(
                g.runes
                    .as_slice()
                    .iter()
                    .map(|&c| (c, g.y_pt))
                    .collect::<Vec<_>>(),
            ),
            _ => None,
        })
        .flatten()
        .collect()
}

fn page_text(page: &Page) -> String {
    glyphs(page).into_iter().map(|(c, _)| c).collect()
}

/// The Y of the last glyph of the first place of `needle` (with no spaces)
/// on the page.
fn find_y(page: &Page, needle: &str) -> Option<f64> {
    let needle: Vec<char> = needle.chars().filter(|c| !c.is_whitespace()).collect();
    let g = glyphs(page);
    (0..g.len().saturating_sub(needle.len() - 1))
        .find(|&i| {
            g[i..i + needle.len()]
                .iter()
                .map(|x| x.0)
                .eq(needle.iter().copied())
        })
        .map(|i| g[i + needle.len() - 1].1)
}

/// The top borders of a page (the note separators): the Y and the width of
/// each.
fn rules(page: &Page) -> Vec<(f64, f64)> {
    page.items
        .iter()
        .filter_map(|it| match it {
            Item::Border(b) if b.side == EdgeSide::Top => Some((b.y_pt, b.w_pt)),
            _ => None,
        })
        .collect()
}

#[test]
fn a_footnote_is_at_the_foot_of_page_one() {
    let mut doc = doc_with(vec![para(vec![
        text("Body text"),
        run(RunContent::FootnoteRef(1)),
    ])]);
    doc.footnotes = Some(notes_part(vec![(1, vec![para(vec![text(" Note one")])])]));
    let d = render(&doc);
    let pages = d.test_pages();
    assert_eq!(pages.len(), 1);
    let body = find_y(&pages[0], "Body text1").expect("the call");
    let note = find_y(&pages[0], "1 Note one").expect("the note at the foot");
    assert!(note > 200.0 && note < 252.0, "note at {note}");
    assert!(body < 60.0, "body at {body}");
    let sep: Vec<_> = rules(&pages[0])
        .into_iter()
        .filter(|(y, w)| *y > body && *y < note && (*w - 144.0).abs() < 1.0)
        .collect();
    assert_eq!(sep.len(), 1, "{:?}", rules(&pages[0]));
}

#[test]
fn two_footnotes_of_a_page_are_numbered_in_reference_order() {
    let mut doc = doc_with(vec![para(vec![
        text("a"),
        run(RunContent::FootnoteRef(9)),
        text(" b"),
        run(RunContent::FootnoteRef(5)),
    ])]);
    doc.footnotes = Some(notes_part(vec![
        (9, vec![para(vec![text(" First")])]),
        (5, vec![para(vec![text(" Second")])]),
    ]));
    let d = render(&doc);
    let page = &d.test_pages()[0];
    assert!(find_y(page, "a1b2").is_some(), "{}", page_text(page));
    let first = find_y(page, "1First").expect("the first note");
    let second = find_y(page, "2Second").expect("the second note");
    assert!(first < second && first > 150.0, "{first} {second}");
}

/// Filler paragraphs, then a paragraph with a reference to note 1, whose
/// text is long.
fn near_the_end(fill: usize) -> Docx {
    let mut body: Vec<Block> = (0..fill)
        .map(|i| para(vec![text(&format!("Fill {i}"))]))
        .collect();
    body.push(para(vec![text("Call"), run(RunContent::FootnoteRef(1))]));
    let mut doc = doc_with(body);
    let words: Vec<String> = (0..60).map(|i| format!("n{i:02}")).collect();
    doc.footnotes = Some(notes_part(vec![(
        1,
        vec![para(vec![text(&format!(" {}", words.join(" ")))])],
    )]));
    doc
}

#[test]
fn a_footnote_at_the_page_end_splits_or_moves_with_its_call() {
    // The most filler that keeps the call on page 1.
    let fill = (1..40)
        .take_while(|&n| find_y(&render(&near_the_end(n)).test_pages()[0], "Call1").is_some())
        .last()
        .expect("a call on page 1");
    let d = render(&near_the_end(fill));
    let pages = d.test_pages();
    assert!(pages.len() >= 2);
    // The note starts under its call and continues on the next page, under
    // the continuation separator (the width of the page area, 216 points).
    assert!(
        find_y(&pages[0], "1n00").is_some(),
        "{}",
        page_text(&pages[0])
    );
    assert!(find_y(&pages[0], "n59").is_none());
    assert!(
        find_y(&pages[1], "n59").is_some(),
        "{}",
        page_text(&pages[1])
    );
    assert!(
        rules(&pages[1])
            .iter()
            .any(|(_, w)| (*w - 216.0).abs() < 1.0),
        "{:?}",
        rules(&pages[1])
    );
    for i in 0..60 {
        let w = format!("n{i:02}");
        let on = pages.iter().filter(|p| page_text(p).contains(&w)).count();
        assert_eq!(on, 1, "{w}");
    }
    // The text of page 1 ends above its notes.
    let call = find_y(&pages[0], "Call1").expect("the call");
    let note = find_y(&pages[0], "1n00").expect("the note");
    assert!(call < note);
    // One more paragraph takes the call to page 2, with the start of its note.
    let d = render(&near_the_end(fill + 1));
    let pages = d.test_pages();
    assert!(find_y(&pages[1], "Call1").is_some());
    assert!(find_y(&pages[1], "1n00").is_some());
}

#[test]
fn endnotes_are_at_the_end_of_the_document() {
    let mut doc = doc_with(vec![
        para(vec![text("Text"), run(RunContent::EndnoteRef(2))]),
        para(vec![text("More"), run(RunContent::EndnoteRef(3))]),
        para(vec![text("Last body line")]),
    ]);
    doc.endnotes = Some(notes_part(vec![
        (2, vec![para(vec![text(" End one")])]),
        (3, vec![para(vec![text(" End two")])]),
    ]));
    let d = render(&doc);
    let page = d.test_pages().last().expect("a page");
    assert!(find_y(page, "Texti").is_some(), "{}", page_text(page));
    assert!(find_y(page, "Moreii").is_some());
    let last = find_y(page, "Last body line").expect("the body");
    let one = find_y(page, "iEnd one").expect("endnote i");
    let two = find_y(page, "iiEnd two").expect("endnote ii");
    assert!(last < one && one < two, "{last} {one} {two}");
    assert!(rules(page)
        .iter()
        .any(|(y, w)| *y > last && *y < one && (*w - 144.0).abs() < 1.0));
}

#[test]
fn section_endnotes_are_at_the_end_of_their_section() {
    let end_pr = Some(NoteProps {
        pos: "sectEnd".into(),
        ..NoteProps::default()
    });
    let first_section = SectionProps {
        endnote_pr: end_pr.clone(),
        ..small_section()
    };
    let mut doc = doc_with(vec![
        para(vec![text("One"), run(RunContent::EndnoteRef(1))]),
        Block::Paragraph(Paragraph {
            content: vec![text("End of one")],
            props: omnidoc_docx::ParagraphProps {
                sect_pr: Some(Box::new(first_section)),
                ..Default::default()
            },
            ..Paragraph::default()
        }),
        para(vec![text("Two"), run(RunContent::EndnoteRef(2))]),
    ]);
    doc.section.endnote_pr = end_pr;
    doc.endnotes = Some(notes_part(vec![
        (1, vec![para(vec![text(" Note A")])]),
        (2, vec![para(vec![text(" Note B")])]),
    ]));
    let d = render(&doc);
    let pages = d.test_pages();
    assert_eq!(pages.len(), 2);
    assert!(
        find_y(&pages[0], "iNoteA").is_some(),
        "{}",
        page_text(&pages[0])
    );
    assert!(
        find_y(&pages[1], "Twoii").is_some(),
        "{}",
        page_text(&pages[1])
    );
    assert!(find_y(&pages[1], "iiNoteB").is_some());
}

#[test]
fn a_comment_is_listed_with_its_author_and_marked_in_the_text() {
    let mut doc = doc_with(vec![
        para(vec![
            ParaChild::CommentStart(0),
            text("anchored"),
            ParaChild::CommentEnd(0),
            run(RunContent::CommentRef(0)),
            text(" after"),
        ]),
        para(vec![text("Body end")]),
    ]);
    let comment = Comment {
        id: 0,
        author: "Ann Lee".into(),
        initials: "AL".into(),
        body: vec![para(vec![text("Check this")])],
        ..Comment::default()
    };
    doc.comments = Some(BTreeMap::from([(0, comment)]));
    let d = render(&doc);
    let page = &d.test_pages()[0];
    let mark = find_y(page, "anchored[AL1]after").expect("the mark");
    let entry = find_y(page, "[AL1] Ann Lee: Check this").expect("the comment");
    let end = find_y(page, "Body end").expect("the body");
    assert!(mark < end && end < entry, "{mark} {end} {entry}");
}

/// A 4x4 PNG of one opaque colour.
fn png(rgb: [u8; 3]) -> Vec<u8> {
    let mut buf = Vec::new();
    let mut enc = png::Encoder::new(&mut buf, 4, 4);
    enc.set_color(png::ColorType::Rgb);
    enc.set_depth(png::BitDepth::Eight);
    let mut w = enc.write_header().expect("PNG header");
    w.write_image_data(&rgb.repeat(16)).expect("PNG data");
    w.finish().expect("PNG end");
    buf
}

fn image(rel_id: String) -> ParaChild {
    ParaChild::Drawing(Drawing {
        rel_id,
        width_emu: 254_000,
        height_emu: 254_000,
        ..Drawing::default()
    })
}

// The image of a footnote loads by the relationships of the notes part
// (`media_key`): the body has an image with the same id.
#[test]
fn an_image_in_a_footnote_shows_at_the_foot() {
    let mut doc = doc_with(Vec::new());
    let body_id = doc.add_image("blue.png", png([0, 0, 255]));
    doc.footnotes = Some(notes_part(Vec::new()));
    let note_id = doc
        .add_image_in(&Story::Footnotes, "red.png", png([255, 0, 0]))
        .expect("the notes part is there");
    assert_eq!(note_id, body_id);
    doc.body = vec![para(vec![
        image(body_id),
        text("x"),
        run(RunContent::FootnoteRef(1)),
    ])];
    if let Some(n) = doc.footnotes.as_mut() {
        n.by_id.insert(1, vec![para(vec![image(note_id)])]);
    }
    let d = render(&doc);
    let opts = crate::RasterOptions {
        dpi: Some(72.0),
        bundled_fonts: true,
        workers: std::num::NonZeroUsize::new(1),
        ..Default::default()
    };
    let pix = d.rasterize_page(0, &opts).expect("the page renders");
    let red_rows: Vec<u32> = (0..pix.height)
        .filter(|&y| {
            (0..pix.width).any(|x| {
                let i = ((y * pix.width + x) * 4) as usize;
                pix.data[i] > 240 && pix.data[i + 1] < 16 && pix.data[i + 2] < 16
            })
        })
        .collect();
    assert!(!red_rows.is_empty(), "no note image");
    assert!(red_rows.iter().all(|&y| y > 200 && y < 252), "{red_rows:?}");
}

#[test]
fn a_footnote_in_a_table_cell_is_at_the_foot() {
    let cell = TableCell {
        blocks: vec![para(vec![text("cell"), run(RunContent::FootnoteRef(1))])],
        grid_span: 1,
        ..TableCell::default()
    };
    let table = Table {
        grid: vec![Twips(2880)],
        rows: vec![TableRow {
            cells: vec![cell],
            ..TableRow::default()
        }],
        ..Table::default()
    };
    let mut doc = doc_with(vec![Block::Table(table), para(vec![text("after")])]);
    doc.footnotes = Some(notes_part(vec![(1, vec![para(vec![text(" In cell")])])]));
    let d = render(&doc);
    let page = &d.test_pages()[0];
    assert!(find_y(page, "cell1").is_some(), "{}", page_text(page));
    let note = find_y(page, "1In cell").expect("the note");
    assert!(note > 200.0 && note < 252.0, "{note}");
}

#[test]
fn a_footnote_in_a_hyperlink_is_at_the_foot() {
    let link = omnidoc_docx::Hyperlink {
        target: "https://example.org/".into(),
        runs: vec![
            Run {
                content: RunContent::Text("link".into()),
                ..Run::default()
            },
            Run {
                content: RunContent::FootnoteRef(1),
                ..Run::default()
            },
        ],
        ..omnidoc_docx::Hyperlink::default()
    };
    let mut doc = doc_with(vec![para(vec![ParaChild::Hyperlink(link)])]);
    doc.footnotes = Some(notes_part(vec![(1, vec![para(vec![text(" In link")])])]));
    let d = render(&doc);
    let page = &d.test_pages()[0];
    assert!(find_y(page, "link1").is_some(), "{}", page_text(page));
    let note = find_y(page, "1In link").expect("the note");
    assert!(note > 200.0 && note < 252.0, "{note}");
}

#[test]
fn footnote_numbers_take_the_format_start_and_restart_of_the_section() {
    let pr = NoteProps {
        num_fmt: "lowerLetter".into(),
        num_start: Some(3),
        num_restart: "eachSect".into(),
        ..NoteProps::default()
    };
    let first_section = SectionProps {
        footnote_pr: Some(pr.clone()),
        ..small_section()
    };
    let mut doc = doc_with(vec![
        para(vec![text("A"), run(RunContent::FootnoteRef(1))]),
        Block::Paragraph(Paragraph {
            content: vec![text("B"), run(RunContent::FootnoteRef(2))],
            props: omnidoc_docx::ParagraphProps {
                sect_pr: Some(Box::new(first_section)),
                ..Default::default()
            },
            ..Paragraph::default()
        }),
        para(vec![text("C"), run(RunContent::FootnoteRef(3))]),
    ]);
    doc.section.footnote_pr = Some(NoteProps {
        num_fmt: "chicago".into(),
        num_restart: "eachSect".into(),
        ..NoteProps::default()
    });
    doc.footnotes = Some(notes_part(vec![
        (1, vec![para(vec![text(" One")])]),
        (2, vec![para(vec![text(" Two")])]),
        (3, vec![para(vec![text(" Three")])]),
    ]));
    let d = render(&doc);
    let pages = d.test_pages();
    assert_eq!(pages.len(), 2);
    let (p0, p1) = (page_text(&pages[0]), page_text(&pages[1]));
    assert!(p0.contains("Ac") && p0.contains("Bd"), "{p0}");
    assert!(p0.contains("cOne") && p0.contains("dTwo"), "{p0}");
    // The second section restarts (its own `eachSect`) at the default
    // start 1, in its own format `chicago`.
    // The page text has the mark of the call, then the note. Numbers that
    // continue (5) would show "**" for each.
    assert_eq!(p1, "C**Three");
}

// What the render cannot do logs one line each: a restart on each page
// (numbered continuously), footnotes beneath the text (at the page
// bottom), a number format that is not known (decimal).
#[test]
fn unsupported_note_properties_log_and_degrade() {
    let mut doc = doc_with(vec![para(vec![
        text("A"),
        run(RunContent::FootnoteRef(1)),
        text("B"),
        run(RunContent::FootnoteRef(2)),
    ])]);
    doc.section.footnote_pr = Some(NoteProps {
        pos: "beneathText".into(),
        num_fmt: "hebrew1".into(),
        num_restart: "eachPage".into(),
        ..NoteProps::default()
    });
    doc.footnotes = Some(notes_part(vec![
        (1, vec![para(vec![text(" One")])]),
        (2, vec![para(vec![text(" Two")])]),
    ]));
    let (d, log) = omnidoc_testlog::messages(|| render(&doc));
    let page = &d.test_pages()[0];
    assert!(find_y(page, "A1B2").is_some(), "{}", page_text(page));
    assert!(find_y(page, "2Two").is_some_and(|y| y > 200.0));
    for want in [
        "docx: note numbers restart on each page is not supported; numbered continuously",
        "docx: footnotes beneath the text are placed at the page bottom",
        "docx: note number format \"hebrew1\" is shown as decimal",
    ] {
        assert_eq!(log.iter().filter(|m| *m == want).count(), 1, "{log:?}");
    }
}

/// The text of the text boxes of a tree, in tree order.
fn tree_text(b: &omnidoc_layout_css::BoxNode, out: &mut String) {
    out.push_str(&b.text);
    for c in &b.children {
        tree_text(c, out);
    }
}

// The writers read the structure tree: it has the footnotes after the
// body, then the endnotes and the comments.
#[test]
fn the_structure_has_the_notes_and_comments_after_the_body() {
    let mut doc = doc_with(vec![para(vec![
        text("Body"),
        run(RunContent::FootnoteRef(1)),
        run(RunContent::EndnoteRef(1)),
        run(RunContent::CommentRef(0)),
    ])]);
    doc.footnotes = Some(notes_part(vec![(1, vec![para(vec![text(" Foot")])])]));
    doc.endnotes = Some(notes_part(vec![(1, vec![para(vec![text(" Endnote")])])]));
    let comment = Comment {
        id: 0,
        author: "Bo".into(),
        initials: "B".into(),
        body: vec![para(vec![text("Remark")])],
        ..Comment::default()
    };
    doc.comments = Some(BTreeMap::from([(0, comment)]));
    let d = render(&doc);
    let mut s = String::new();
    tree_text(d.test_root().expect("a structure"), &mut s);
    let at = |needle: &str| {
        s.find(needle)
            .unwrap_or_else(|| panic!("{needle} in {s:?}"))
    };
    assert!(at("Body") < at("Foot") && at("Foot") < at("Endnote") && at("Endnote") < at("Remark"));
}
