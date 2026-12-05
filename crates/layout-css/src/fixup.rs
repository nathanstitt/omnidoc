//! Anonymous table boxes (CSS 2.1 §17.2.1) and flex and grid items (CSS
//! Flexbox §4, CSS Grid §6). Port of Go `tablefix.go` and `itemfix.go`.

use crate::boxtree::{BoxKind, BoxNode, DisplayKind, FormattingContext};

fn anon_part(display: DisplayKind, children: Vec<BoxNode>) -> BoxNode {
    let formatting = if display == DisplayKind::TableCell {
        FormattingContext::Block
    } else {
        FormattingContext::Table
    };
    BoxNode {
        kind: BoxKind::AnonTablePart,
        display,
        formatting,
        children,
        ..Default::default()
    }
}

fn is_row_group(d: DisplayKind) -> bool {
    matches!(
        d,
        DisplayKind::TableRowGroup | DisplayKind::TableHeaderGroup | DisplayKind::TableFooterGroup
    )
}

/// Adds the row groups, rows and cells that the tables of a tree do not
/// have, bottom-up.
pub(crate) fn fixup_tables(b: &mut BoxNode) {
    for c in &mut b.children {
        fixup_tables(c);
    }
    if b.display == DisplayKind::Table {
        fixup_table(b);
    }
}

/// The cell for content that is not in a cell, in a row.
fn row_of_misc(misc: &mut Vec<BoxNode>) -> Option<BoxNode> {
    (!misc.is_empty()).then(|| {
        anon_part(
            DisplayKind::TableRow,
            vec![anon_part(DisplayKind::TableCell, std::mem::take(misc))],
        )
    })
}

fn fixup_table(table: &mut BoxNode) {
    let mut out = Vec::new();
    // Rows that are not in a row group, and content that is in no row.
    let (mut loose_rows, mut loose_misc): (Vec<BoxNode>, Vec<BoxNode>) = (Vec::new(), Vec::new());
    let flush_rows = |rows: &mut Vec<BoxNode>, misc: &mut Vec<BoxNode>, out: &mut Vec<BoxNode>| {
        rows.extend(row_of_misc(misc));
        if !rows.is_empty() {
            out.push(anon_part(DisplayKind::TableRowGroup, std::mem::take(rows)));
        }
    };
    for mut c in std::mem::take(&mut table.children) {
        if c.is_whitespace_text() {
            continue;
        }
        match c.display {
            DisplayKind::TableCaption
            | DisplayKind::TableColumn
            | DisplayKind::TableColumnGroup => {
                flush_rows(&mut loose_rows, &mut loose_misc, &mut out);
                out.push(c);
            }
            d if is_row_group(d) => {
                flush_rows(&mut loose_rows, &mut loose_misc, &mut out);
                fixup_row_group(&mut c);
                out.push(c);
            }
            DisplayKind::TableRow => {
                loose_rows.extend(row_of_misc(&mut loose_misc));
                wrap_stray_in_row(&mut c);
                loose_rows.push(c);
            }
            DisplayKind::TableCell => {
                loose_rows.extend(row_of_misc(&mut loose_misc));
                loose_rows.push(anon_part(DisplayKind::TableRow, vec![c]));
            }
            _ => loose_misc.push(c),
        }
    }
    flush_rows(&mut loose_rows, &mut loose_misc, &mut out);
    table.children = out;
}

fn fixup_row_group(group: &mut BoxNode) {
    let mut out = Vec::new();
    let mut misc = Vec::new();
    for mut c in std::mem::take(&mut group.children) {
        if c.is_whitespace_text() {
            continue;
        }
        match c.display {
            DisplayKind::TableRow => {
                out.extend(row_of_misc(&mut misc));
                wrap_stray_in_row(&mut c);
                out.push(c);
            }
            DisplayKind::TableCell => {
                out.extend(row_of_misc(&mut misc));
                out.push(anon_part(DisplayKind::TableRow, vec![c]));
            }
            _ => misc.push(c),
        }
    }
    out.extend(row_of_misc(&mut misc));
    group.children = out;
}

/// Puts each run of content of a row that is not a cell in a cell.
fn wrap_stray_in_row(row: &mut BoxNode) {
    let mut out = Vec::new();
    let mut run = Vec::new();
    let flush = |run: &mut Vec<BoxNode>, out: &mut Vec<BoxNode>| {
        if !run.is_empty() {
            out.push(anon_part(DisplayKind::TableCell, std::mem::take(run)));
        }
    };
    for c in std::mem::take(&mut row.children) {
        if c.is_whitespace_text() {
            continue;
        }
        if c.display == DisplayKind::TableCell {
            flush(&mut run, &mut out);
            out.push(c);
        } else {
            run.push(c);
        }
    }
    flush(&mut run, &mut out);
    row.children = out;
}

/// Makes each child of a flex or grid container an item, bottom-up: an
/// inline child is a block; a run of text is in an anonymous item;
/// whitespace between items is removed.
pub(crate) fn fixup_flex_grid(b: &mut BoxNode) {
    for c in &mut b.children {
        fixup_flex_grid(c);
    }
    let anon_kind = match b.display {
        DisplayKind::Flex | DisplayKind::InlineFlex => BoxKind::AnonFlexItem,
        DisplayKind::Grid | DisplayKind::InlineGrid => BoxKind::AnonGridItem,
        _ => return,
    };
    let mut out = Vec::new();
    let mut run = Vec::new();
    let flush = |run: &mut Vec<BoxNode>, out: &mut Vec<BoxNode>| {
        if !run.is_empty() {
            out.push(BoxNode {
                kind: anon_kind,
                display: DisplayKind::Block,
                formatting: FormattingContext::Inline,
                children: std::mem::take(run),
                ..Default::default()
            });
        }
    };
    for mut c in std::mem::take(&mut b.children) {
        if c.is_whitespace_text() && run.is_empty() {
            continue;
        }
        if c.kind.is_block_level() || c.kind == BoxKind::Replaced {
            flush(&mut run, &mut out);
            out.push(c);
        } else if c.kind == BoxKind::Inline {
            flush(&mut run, &mut out);
            (c.kind, c.display, c.formatting) = (
                BoxKind::Block,
                DisplayKind::Block,
                FormattingContext::Inline,
            );
            out.push(c);
        } else {
            run.push(c);
        }
    }
    flush(&mut run, &mut out);
    b.children = out;
}
