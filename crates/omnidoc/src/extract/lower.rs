//! The box tree of the structure. The writers walk it as
//! they walk the tree of an HTML document: a heading is a block with a
//! semantic tag and a level, a list item has a marker, a table has rows and
//! cells with spans, and a picture is an `<img>` in a paragraph.

use std::sync::Arc;

use omnidoc_content::FontStyle;
use omnidoc_css::ComputedStyle;
use omnidoc_layout_css::{BoxKind, BoxNode, DisplayKind, FormattingContext, MarkerContent};
use omnidoc_pdf::Document;

use super::blocks::{order_blocks, style_runs, Block, BlockKind};
use super::collect::{collect, ImageBudget, PageContent};
use super::images::{block_top, lower_image, place_images, ImageRef, MIN_IMAGE_PT};
use super::log;
use super::tables::{detect, Table};
use super::words::{body_font_size, build_lines, Line};

/// Where a line is part of a table.
const SNAP_TOL: f64 = 3.0;

/// The box tree of the document. A root block holds a body
/// block, which holds the blocks of each page in order. An image of more
/// than `image_pixel_limit` pixels (as its dictionary declares) is dropped
/// with a warning.
pub(crate) fn lower(doc: &Arc<Document>, image_pixel_limit: u64) -> BoxNode {
    let mut body = block_box(FormattingContext::Block);
    let mut budget = ImageBudget::default();
    for i in 0..doc.page_count() {
        let pc = collect(doc, i, &mut budget, image_pixel_limit);
        body.children.extend(lower_page(pc));
    }
    let mut root = block_box(FormattingContext::Block);
    root.children = vec![body];
    root
}

pub(crate) fn initial_style() -> ComputedStyle {
    ComputedStyle::initial()
}

/// The blocks of a page, with its table and pictures in
/// reading order.
fn lower_page(pc: PageContent) -> Vec<BoxNode> {
    let mut lines = build_lines(&pc.glyphs);
    let mut imgs: Vec<ImageRef> = Vec::new();
    for im in pc.images {
        let Some(im) = im.cropped() else {
            log(|| "extract: dropping an image its clip path hides entirely".into());
            continue;
        };
        if im.keep() {
            imgs.push(im);
        } else {
            log(|| {
                format!(
                    "extract: dropping {:.1}x{:.1}pt image below the {MIN_IMAGE_PT:.0}pt content floor",
                    im.x1 - im.x0,
                    im.y1 - im.y0
                )
            });
        }
    }
    if lines.is_empty() {
        let mut slots = place_images(&[], imgs);
        return image_boxes(slots.remove(&0).unwrap_or_default());
    }
    let body_size = body_font_size(&lines);

    let table = detect(&lines, &pc.rules);
    if let Some(t) = &table {
        lines = remove_table_lines(lines, t);
    }
    let mut table = table.map(|t| (t.y_top, lower_table(&t)));

    let blocks = order_blocks(&lines, pc.width, body_size);
    let mut slots = place_images(&blocks, imgs);
    let mut out = Vec::new();
    for (i, b) in blocks.iter().enumerate() {
        out.extend(image_boxes(slots.remove(&i).unwrap_or_default()));
        if table.as_ref().is_some_and(|(top, _)| block_top(b) >= *top) {
            out.extend(table.take().map(|(_, t)| t));
        }
        out.push(lower_block(b));
    }
    // A table below all the blocks.
    out.extend(table.map(|(_, t)| t));
    out.extend(image_boxes(slots.remove(&blocks.len()).unwrap_or_default()));
    group_list_items(out)
}

/// Puts each run of list items of one kind in an `ol` or a
/// `ul` block. An item of the other kind starts a new list.
fn group_list_items(boxes: Vec<BoxNode>) -> Vec<BoxNode> {
    let mut out = Vec::new();
    let mut run: Option<BoxNode> = None;
    for b in boxes {
        if b.display == DisplayKind::ListItem {
            let tag = list_tag(&b);
            if run.as_ref().is_some_and(|list| list.sem_tag != tag) {
                out.extend(run.take());
            }
            let list = run.get_or_insert_with(|| {
                let mut c = block_box(FormattingContext::Block);
                c.sem_tag = tag;
                c
            });
            list.children.push(b);
        } else {
            out.extend(run.take());
            out.push(b);
        }
    }
    out.extend(run);
    out
}

/// The list tag of an item: "ol" for a marker that ends in "." or ")",
/// else "ul".
fn list_tag(item: &BoxNode) -> &'static str {
    let ordered = item.marker.as_ref().is_some_and(|m| {
        let t = m.text.trim();
        !t.is_empty() && (t.ends_with('.') || t.ends_with(')'))
    });
    if ordered {
        "ol"
    } else {
        "ul"
    }
}

/// The lines outside the table (with the snap
/// distance).
fn remove_table_lines(lines: Vec<Line>, t: &Table) -> Vec<Line> {
    lines
        .into_iter()
        .filter(|l| !(l.y >= t.y_top - SNAP_TOL && l.y <= t.y_bottom + SNAP_TOL))
        .collect()
}

fn lower_block(b: &Block) -> BoxNode {
    let mut bx = block_box(FormattingContext::Inline);
    let size = b.lines[0].size;
    let mut st = (*bx.style).clone();
    match b.kind {
        BlockKind::Heading => {
            bx.sem_tag = HEADING_TAGS[usize::from(b.level.clamp(1, 6)) - 1];
            bx.heading_lvl = Some(b.level).filter(|l| (1..=6).contains(l));
            st.font_size_pt = size;
            // A heading is bold: the writers read the bold of the style.
            // Its italic runs are kept.
            st.set_bold(true);
            bx.children = run_boxes(b.runs(), &st);
        }
        BlockKind::ListItem => {
            bx.display = DisplayKind::ListItem;
            st.display = "list-item".into();
            bx.marker = Some(MarkerContent {
                text: b.marker.clone(),
                outside: true,
            });
            if size > 0.0 {
                st.font_size_pt = size;
            }
            bx.children = vec![text_box(&b.marker, &st)];
            bx.children.extend(run_boxes(b.runs(), &st));
        }
        BlockKind::Paragraph => {
            bx.sem_tag = "p";
            if size > 0.0 {
                st.font_size_pt = size;
            }
            bx.children = run_boxes(b.runs(), &st);
        }
    }
    bx.style = Arc::new(st);
    bx
}

/// One text box for each run of one font style (bold and italic from the
/// fonts of the glyphs). No runs give one empty text box.
fn run_boxes(runs: Vec<(String, FontStyle)>, parent: &ComputedStyle) -> Vec<BoxNode> {
    if runs.is_empty() {
        return vec![text_box("", parent)];
    }
    runs.iter()
        .map(|(text, style)| {
            let mut st = parent.clone();
            if style.bold {
                st.set_bold(true);
            }
            st.italic |= style.italic;
            text_box(text, &st)
        })
        .collect()
}

const HEADING_TAGS: [&str; 6] = ["h1", "h2", "h3", "h4", "h5", "h6"];

/// The box of a table: a table of rows; a cell that a span covers has no box.
fn lower_table(t: &Table) -> BoxNode {
    let mut table_style = initial_style();
    table_style.display = "table".into();
    let mut cell_style = initial_style();
    cell_style.display = "table-cell".into();
    let cell_style = Arc::new(cell_style);
    let row_style = Arc::new(initial_style());
    let rows = t
        .rows
        .iter()
        .map(|row| BoxNode {
            kind: BoxKind::Block,
            display: DisplayKind::TableRow,
            formatting: FormattingContext::Table,
            style: row_style.clone(),
            children: row
                .iter()
                .filter(|c| c.occupied)
                .map(|c| BoxNode {
                    kind: BoxKind::Block,
                    display: DisplayKind::TableCell,
                    formatting: FormattingContext::Inline,
                    style: cell_style.clone(),
                    col_span: i64::from(c.col_span),
                    row_span: i64::from(c.row_span),
                    children: run_boxes(
                        style_runs(c.words.iter().map(|(t, s)| (t.as_str(), *s))),
                        &cell_style,
                    ),
                    ..BoxNode::default()
                })
                .collect(),
            ..BoxNode::default()
        })
        .collect();
    BoxNode {
        kind: BoxKind::Block,
        display: DisplayKind::Table,
        formatting: FormattingContext::Table,
        style: Arc::new(table_style),
        children: rows,
        ..BoxNode::default()
    }
}

/// A block with the initial style and `display: block`.
pub(crate) fn block_box(formatting: FormattingContext) -> BoxNode {
    let mut st = initial_style();
    st.display = "block".into();
    BoxNode {
        kind: BoxKind::Block,
        display: DisplayKind::Block,
        formatting,
        style: Arc::new(st),
        ..BoxNode::default()
    }
}

/// Text with the style of its parent, inline.
fn text_box(text: &str, parent: &ComputedStyle) -> BoxNode {
    let mut st = parent.clone();
    st.display = "inline".into();
    BoxNode {
        kind: BoxKind::Text,
        display: DisplayKind::Inline,
        text: text.to_string(),
        style: Arc::new(st),
        ..BoxNode::default()
    }
}

fn image_boxes(imgs: Vec<ImageRef>) -> Vec<BoxNode> {
    imgs.iter().map(lower_image).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extract::words::tests::glyph_string;
    use crate::extract::Rule;

    fn page(glyphs: Vec<crate::extract::Glyph>, rules: Vec<Rule>) -> PageContent {
        PageContent {
            glyphs,
            rules,
            images: Vec::new(),
            width: 612.0,
        }
    }

    fn sized(s: &str, x0: f64, y: f64, size: f64) -> Vec<crate::extract::Glyph> {
        let mut gs = glyph_string(s, x0, y, size * 0.5, 0.0);
        for g in &mut gs {
            g.size = size;
        }
        gs
    }

    fn shape(b: &BoxNode, depth: usize, out: &mut Vec<String>) {
        let mut s = format!("{}{:?} {}", "  ".repeat(depth), b.display, b.sem_tag);
        if b.kind == BoxKind::Text {
            s += &format!(" {:?}", b.text);
        }
        if let Some(m) = &b.marker {
            s += &format!(" marker={:?}", m.text);
        }
        if b.col_span > 0 {
            s += &format!(" span={},{}", b.col_span, b.row_span);
        }
        out.push(s);
        for c in &b.children {
            shape(c, depth + 1, out);
        }
    }

    fn shapes(bs: &[BoxNode]) -> Vec<String> {
        let mut out = Vec::new();
        for b in bs {
            shape(b, 0, &mut out);
        }
        out
    }

    #[test]
    fn page_shape() {
        let mut gs = sized("Title", 50.0, 80.0, 20.0);
        gs.extend(sized("Body", 50.0, 120.0, 10.0));
        gs.extend(sized("-", 50.0, 150.0, 10.0));
        gs.extend(sized("item", 60.0, 150.0, 10.0));
        gs.extend(sized("1.", 50.0, 162.0, 10.0));
        gs.extend(sized("first", 65.0, 162.0, 10.0));
        let out = lower_page(page(gs, Vec::new()));
        assert_eq!(
            shapes(&out),
            [
                "Block h1",
                "  Inline  \"Title\"",
                "Block p",
                "  Inline  \"Body\"",
                "Block ul",
                "  ListItem  marker=\"- \"",
                "    Inline  \"- \"",
                "    Inline  \"item\"",
                "Block ol",
                "  ListItem  marker=\"1. \"",
                "    Inline  \"1. \"",
                "    Inline  \"first\"",
            ]
        );
        assert!(out[0].style.bold());
        assert_eq!(out[0].heading_lvl, Some(1));
        assert_eq!(out[0].style.font_size_pt, 20.0);
    }

    #[test]
    fn table_goes_in_reading_order() {
        let mut gs = sized("Before", 50.0, 50.0, 10.0);
        gs.extend(sized("a", 70.0, 115.0, 10.0));
        gs.extend(sized("b", 170.0, 115.0, 10.0));
        gs.extend(sized("c", 70.0, 135.0, 10.0));
        gs.extend(sized("d", 170.0, 135.0, 10.0));
        gs.extend(sized("After", 50.0, 200.0, 10.0));
        let mut rules = Vec::new();
        for y in [100.0, 120.0, 140.0] {
            rules.push(Rule {
                horizontal: true,
                a: y,
                b0: 50.0,
                b1: 250.0,
            });
        }
        for x in [50.0, 150.0, 250.0] {
            rules.push(Rule {
                horizontal: false,
                a: x,
                b0: 100.0,
                b1: 140.0,
            });
        }
        let out = lower_page(page(gs, rules));
        assert_eq!(
            shapes(&out),
            [
                "Block p",
                "  Inline  \"Before\"",
                "Table ",
                "  TableRow ",
                "    TableCell  span=1,1",
                "      Inline  \"a\"",
                "    TableCell  span=1,1",
                "      Inline  \"b\"",
                "  TableRow ",
                "    TableCell  span=1,1",
                "      Inline  \"c\"",
                "    TableCell  span=1,1",
                "      Inline  \"d\"",
                "Block p",
                "  Inline  \"After\"",
            ]
        );
        // A table below all the blocks goes last.
        let mut gs = sized("Before", 50.0, 50.0, 10.0);
        gs.extend(sized("a", 70.0, 115.0, 10.0));
        gs.extend(sized("b", 170.0, 115.0, 10.0));
        gs.extend(sized("c", 70.0, 135.0, 10.0));
        gs.extend(sized("d", 170.0, 135.0, 10.0));
        let mut rules = Vec::new();
        for y in [100.0, 120.0, 140.0] {
            rules.push(Rule {
                horizontal: true,
                a: y,
                b0: 50.0,
                b1: 250.0,
            });
        }
        for x in [50.0, 150.0, 250.0] {
            rules.push(Rule {
                horizontal: false,
                a: x,
                b0: 100.0,
                b1: 140.0,
            });
        }
        let out = lower_page(page(gs, rules));
        assert_eq!(out.len(), 2);
        assert_eq!(out[1].display, DisplayKind::Table);
    }

    #[test]
    fn list_runs_are_split_by_other_blocks_and_by_list_kind() {
        let item = |m: &str| {
            let mut b = block_box(FormattingContext::Inline);
            b.display = DisplayKind::ListItem;
            b.marker = Some(MarkerContent {
                text: m.into(),
                outside: true,
            });
            b
        };
        let para = block_box(FormattingContext::Inline);
        let out = group_list_items(vec![
            item("- "),
            item("- "),
            para.clone(),
            item("a) "),
            item("2. "),
            item("- "),
            item("• "),
        ]);
        let tags: Vec<(&str, usize)> = out.iter().map(|b| (b.sem_tag, b.children.len())).collect();
        // A bullet after an ordered item starts a new list.
        assert_eq!(tags, [("ul", 2), ("", 0), ("ol", 2), ("ul", 2)]);
        assert_eq!(list_tag(&item(" ")), "ul");
        assert_eq!(list_tag(&para), "ul");
    }

    #[test]
    fn empty_page_has_no_boxes() {
        assert!(lower_page(page(Vec::new(), Vec::new())).is_empty());
    }
}
