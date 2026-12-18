//! The analysis of the box tree that the writers share.

use omnidoc_layout_css::{
    BoxKind, BoxNode, ControlKind, DisplayKind, MarkerContent, ReplacedContent,
};

/// The slots of the occupancy grid of one table, at most. A cell that
/// makes the grid larger is dropped, as in the layout of a table
/// (`layout-css/src/table.rs`).
pub(crate) const MAX_GRID_SLOTS: usize = 1 << 22;

/// A block-level box.
pub(crate) fn is_block_container(b: &BoxNode) -> bool {
    b.kind.is_block_level()
}

/// A box that a writer writes as one paragraph: a block container with
/// inline content, or a replaced box (an image) at block level. A replaced
/// box has no children, so without the second test its image is lost (rule
/// writer-block-images).
pub(crate) fn is_paragraph(b: &BoxNode) -> bool {
    b.kind == BoxKind::Replaced || (is_block_container(b) && has_inline_content(b))
}

/// The box has children, and all of them are inline-level. An atomic
/// inline (an inline-block) with no content or with inline content only is
/// a run of the line, so the text around it stays in the paragraph; one
/// with blocks in it stays a block of its own.
pub(crate) fn has_inline_content(b: &BoxNode) -> bool {
    !b.children.is_empty()
        && b.children.iter().all(|c| {
            let atomic = matches!(
                c.display,
                DisplayKind::InlineBlock | DisplayKind::InlineFlex | DisplayKind::InlineGrid
            );
            !c.kind.is_block_level()
                || c.display == DisplayKind::Inline
                || (atomic && (c.children.is_empty() || has_inline_content(c)))
        })
}

/// The rows of a table in document order, with a flag
/// for each header row.
pub(crate) fn collect_rows(table: &BoxNode) -> (Vec<&BoxNode>, Vec<bool>) {
    fn walk<'a>(
        b: &'a BoxNode,
        in_header: bool,
        rows: &mut Vec<&'a BoxNode>,
        header: &mut Vec<bool>,
    ) {
        for c in &b.children {
            match c.display {
                DisplayKind::TableRow => {
                    rows.push(c);
                    header.push(in_header || row_is_all_header(c));
                }
                DisplayKind::TableHeaderGroup => walk(c, true, rows, header),
                DisplayKind::TableRowGroup | DisplayKind::TableFooterGroup => {
                    walk(c, false, rows, header)
                }
                _ => {}
            }
        }
    }
    let (mut rows, mut header) = (Vec::new(), Vec::new());
    walk(table, false, &mut rows, &mut header);
    (rows, header)
}

/// The row has a cell, and all its cells are header cells.
pub(crate) fn row_is_all_header(row: &BoxNode) -> bool {
    let mut cells = cell_boxes_of(row).peekable();
    cells.peek().is_some() && cells.all(is_header_cell)
}

/// A header cell is a bold cell (the `<th>` of the UA sheet).
pub(crate) fn is_header_cell(cell: &BoxNode) -> bool {
    cell.style.bold()
}

/// The cell children of a row.
pub(crate) fn cell_boxes_of(row: &BoxNode) -> impl Iterator<Item = &BoxNode> {
    row.children
        .iter()
        .filter(|c| c.display == DisplayKind::TableCell)
}

/// A span of 1 or more; a smaller span is 1.
pub(crate) fn clamp_span(n: i64) -> usize {
    n.max(1) as usize
}

/// The inline styling in force at a point of the tree.
#[derive(Clone, Default, PartialEq, Eq)]
pub(crate) struct InlineState {
    pub(crate) bold: bool,
    pub(crate) italic: bool,
    pub(crate) strike: bool,
    pub(crate) code: bool,
    pub(crate) href: String,
}

/// A text run and its styling. `literal`, when not empty, is output to
/// write as it is.
#[derive(Default)]
pub(crate) struct StyledRun {
    pub(crate) text: String,
    pub(crate) literal: String,
    pub(crate) state: InlineState,
}

/// A run for each text leaf of the inline subtree, with
/// the styling in force; `image` gives the literal of an `<img>`.
pub(crate) fn collect_runs(
    b: &BoxNode,
    st: InlineState,
    image: &dyn Fn(&ReplacedContent) -> String,
    out: &mut Vec<StyledRun>,
) {
    collect_runs_of(b, st, image, out, &|_| true);
}

/// `collect_runs` over the children of `b` that `keep` accepts; the
/// children of those are all walked. A writer uses it to skip the nested
/// lists of an item.
pub(crate) fn collect_runs_of(
    b: &BoxNode,
    st: InlineState,
    image: &dyn Fn(&ReplacedContent) -> String,
    out: &mut Vec<StyledRun>,
    keep: &dyn Fn(&BoxNode) -> bool,
) {
    let st = inline_state_in(b, st);
    if b.kind == BoxKind::Text {
        if !b.text.is_empty() {
            out.push(StyledRun {
                text: b.text.clone(),
                literal: String::new(),
                state: st,
            });
        }
        return;
    }
    if b.kind == BoxKind::Replaced {
        if let Some(r) = b.replaced.as_deref().filter(|r| r.tag == "img") {
            out.push(StyledRun {
                text: String::new(),
                literal: image(r),
                state: st,
            });
            return;
        }
    }
    for c in b.children.iter().filter(|c| keep(c)) {
        collect_runs(c, st.clone(), image, out);
    }
}

/// The styling in force in `b`, when `st` is in force around it.
pub(crate) fn inline_state_in(b: &BoxNode, mut st: InlineState) -> InlineState {
    st.bold |= b.style.bold();
    st.italic |= b.style.italic;
    st.strike |= b.style.text_decoration_line.as_str() == "line-through";
    match b.sem_tag {
        "strong" => st.bold = true,
        "em" => st.italic = true,
        "s" => st.strike = true,
        "code" => st.code = true,
        "a" if !b.href.is_empty() => st.href = b.href.clone(),
        _ => {}
    }
    st
}

/// Adjacent runs with the same styling as one run.
pub(crate) fn coalesce(runs: Vec<StyledRun>) -> Vec<StyledRun> {
    let mut out: Vec<StyledRun> = Vec::with_capacity(runs.len());
    for r in runs {
        if let Some(last) = out.last_mut() {
            if r.literal.is_empty() && last.literal.is_empty() && last.state == r.state {
                last.text.push_str(&r.text);
                continue;
            }
        }
        out.push(r);
    }
    out
}

/// The text leaves under `b`, as they are.
pub(crate) fn raw_text(b: &BoxNode) -> String {
    fn walk(n: &BoxNode, out: &mut String) {
        if n.kind == BoxKind::Text {
            out.push_str(&n.text);
        } else {
            for c in &n.children {
                walk(c, out);
            }
        }
    }
    let mut out = String::new();
    walk(b, &mut out);
    out
}

/// A list container is a box (not a list item) with a list item child.
pub(crate) fn is_list_container(b: &BoxNode) -> bool {
    b.display != DisplayKind::ListItem
        && b.children
            .iter()
            .any(|c| c.display == DisplayKind::ListItem)
}

/// The text of an item without the marker that box
/// generation put first.
pub(crate) fn strip_marker_prefix(text: String, marker: Option<&MarkerContent>) -> String {
    let m = marker.map_or("", |m| m.text.trim());
    match text.strip_prefix(m) {
        Some(rest) if !m.is_empty() => rest.trim().to_string(),
        _ => text,
    }
}

/// The first replaced box of the item (not in a
/// nested list) is a checkbox; `Some(checked)`.
pub(crate) fn leading_checkbox(item: &BoxNode) -> Option<bool> {
    fn find(b: &BoxNode) -> Option<&ReplacedContent> {
        if is_list_container(b) {
            return None;
        }
        if b.kind == BoxKind::Replaced {
            if let Some(r) = b.replaced.as_deref() {
                return Some(r);
            }
        }
        b.children.iter().find_map(find)
    }
    let found = item.children.iter().find_map(find)?;
    (found.control == ControlKind::Checkbox).then(|| found.attrs.contains_key("checked"))
}

/// An ordered marker is ASCII digits or letters, then `.` or `)`.
pub(crate) fn is_ordered_marker(t: &str) -> bool {
    if !t.ends_with('.') && !t.ends_with(')') {
        return false;
    }
    let body = t.trim_end_matches(['.', ')']);
    !body.is_empty() && body.chars().all(|c| c.is_ascii_alphanumeric())
}

/// Each run of white space to one space, with the
/// ends trimmed.
pub(crate) fn collapse_spaces(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The blocks of a table cell, in order: each box with inline content or
/// with no children (an image), through the wrappers; the cell itself when
/// its content is inline. The blocks in a wrapper stay separate blocks
/// (rule writer-cell-blocks).
pub(crate) fn cell_blocks(cell: &BoxNode) -> Vec<&BoxNode> {
    fn walk<'a>(b: &'a BoxNode, out: &mut Vec<&'a BoxNode>) {
        if b.children.is_empty() || has_inline_content(b) {
            out.push(b);
            return;
        }
        for c in &b.children {
            walk(c, out);
        }
    }
    let mut out = Vec::new();
    walk(cell, &mut out);
    out
}

/// The content of a cell as one plain field, its blocks
/// joined by a space; an image gives its alt text.
pub(crate) fn cell_plain_text(cell: &BoxNode) -> String {
    cell_blocks(cell)
        .into_iter()
        .map(inline_plain)
        .filter(|s| !s.trim().is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn inline_plain(b: &BoxNode) -> String {
    let mut runs = Vec::new();
    let alt = |r: &ReplacedContent| r.attrs.get("alt").cloned().unwrap_or_default();
    collect_runs(b, InlineState::default(), &alt, &mut runs);
    let text: String = runs
        .iter()
        .map(|r| {
            if r.literal.is_empty() {
                &r.text
            } else {
                &r.literal
            }
        })
        .map(String::as_str)
        .collect();
    collapse_spaces(&text)
}

/// The tables of a tree in document order (not the
/// tables inside a table), and the count of the other content blocks.
pub(crate) fn collect_tables(root: &BoxNode) -> (Vec<&BoxNode>, usize) {
    fn walk<'a>(b: &'a BoxNode, tables: &mut Vec<&'a BoxNode>, dropped: &mut usize) {
        if b.display == DisplayKind::Table {
            tables.push(b);
        } else if is_paragraph(b) {
            *dropped += 1;
        } else {
            for c in &b.children {
                walk(c, tables, dropped);
            }
        }
    }
    let (mut tables, mut dropped) = (Vec::new(), 0);
    walk(root, &mut tables, &mut dropped);
    (tables, dropped)
}

/// A cell of the occupancy grid and its position.
pub(crate) struct GridCell<'a> {
    pub(crate) cell: &'a BoxNode,
    /// The first row and column of the cell.
    pub(crate) row: usize,
    pub(crate) col: usize,
    /// The spans, clamped (`clamp_span`).
    pub(crate) col_span: usize,
    pub(crate) row_span: usize,
    /// The cell is in a header row or is a header cell.
    pub(crate) header: bool,
}

/// The occupancy grid of a table: `slots[r][c]` is the index in `cells` of the cell that
/// covers the slot, or `None` for a gap.
pub(crate) struct Grid<'a> {
    pub(crate) cols: usize,
    pub(crate) cells: Vec<GridCell<'a>>,
    pub(crate) slots: Vec<Vec<Option<usize>>>,
    /// For each row of a row box: a header row.
    pub(crate) header_rows: Vec<bool>,
}

impl Grid<'_> {
    /// The cell `idx` still has each slot of its rectangle. A later cell
    /// can take slots of an earlier one. Spans that overlap (merged ranges
    /// in XLSX, merge cells in PPTX) are not accepted by the consumers, so
    /// the writers give a span only to a cell that owns it.
    pub(crate) fn owns_rect(&self, idx: usize) -> bool {
        let cell = &self.cells[idx];
        self.slots[cell.row..cell.row + cell.row_span]
            .iter()
            .all(|line| {
                line[cell.col..cell.col + cell.col_span]
                    .iter()
                    .all(|&s| s == Some(idx))
            })
    }
}

/// The occupancy grid of a table: each cell goes to the next free column of its
/// row and covers the slots of its spans; a later cell wins a slot that
/// two cells cover. A cell that makes the grid larger than
/// `MAX_GRID_SLOTS` is dropped, with a log line for the table (rule
/// writer-grid-budget-log).
pub(crate) fn build_occupancy_grid(table: &BoxNode) -> Grid<'_> {
    let (rows, header_rows) = collect_rows(table);
    let mut slots: Vec<Vec<Option<usize>>> = vec![Vec::new(); rows.len()];
    let mut cells = Vec::new();
    let mut max_col = 0;
    let mut dropped = 0;
    for (r, row) in rows.iter().enumerate() {
        let mut col = 0;
        for cell in cell_boxes_of(row) {
            while slots[r].get(col).is_some_and(Option::is_some) {
                col += 1;
            }
            let (cs, rs) = (clamp_span(cell.col_span), clamp_span(cell.row_span));
            let need_rows = slots.len().max(r + rs);
            let need_cols = max_col.max(col + cs);
            if need_rows.saturating_mul(need_cols) > MAX_GRID_SLOTS {
                dropped += 1;
                continue;
            }
            let idx = cells.len();
            cells.push(GridCell {
                cell,
                row: r,
                col,
                col_span: cs,
                row_span: rs,
                header: header_rows[r] || is_header_cell(cell),
            });
            slots.resize(need_rows, Vec::new());
            for line in &mut slots[r..r + rs] {
                if line.len() < col + cs {
                    line.resize(col + cs, None);
                }
                line[col..col + cs].fill(Some(idx));
            }
            col += cs;
            max_col = need_cols;
        }
    }
    if dropped > 0 {
        let cells = if dropped == 1 {
            "cell makes"
        } else {
            "cells make"
        };
        crate::warn(&format!(
            "table: {dropped} {cells} the grid larger than {MAX_GRID_SLOTS} slots; dropped"
        ));
    }
    for line in &mut slots {
        line.resize(max_col, None);
    }
    Grid {
        cols: max_col,
        cells,
        slots,
        header_rows,
    }
}

/// The runs of a paragraph for the RTF and DOCX writers: the runs of the children of
/// `b` that `keep` accepts, with the styling of `b`, coalesced, with the
/// spaces collapsed, the empty runs removed, and no space at the two ends.
/// A literal (from `image`) is kept as it is.
pub(crate) fn paragraph_runs(
    b: &BoxNode,
    image: &dyn Fn(&ReplacedContent) -> String,
    keep: &dyn Fn(&BoxNode) -> bool,
) -> Vec<StyledRun> {
    paragraph_runs_in(b, InlineState::default(), image, keep)
}

/// `paragraph_runs` with the styling `st` in force around `b`.
pub(crate) fn paragraph_runs_in(
    b: &BoxNode,
    st: InlineState,
    image: &dyn Fn(&ReplacedContent) -> String,
    keep: &dyn Fn(&BoxNode) -> bool,
) -> Vec<StyledRun> {
    let mut raw = Vec::new();
    collect_runs_of(b, st, image, &mut raw, keep);
    let mut runs: Vec<StyledRun> = coalesce(raw)
        .into_iter()
        .filter_map(|mut r| {
            if r.literal.is_empty() {
                r.text = collapse_ws(&r.text);
                if r.text.is_empty() {
                    return None;
                }
            }
            Some(r)
        })
        .collect();
    if let Some(first) = runs.first_mut().filter(|r| r.literal.is_empty()) {
        first.text = first.text.trim_start_matches(' ').to_string();
    }
    if let Some(last) = runs.last_mut().filter(|r| r.literal.is_empty()) {
        last.text = last.text.trim_end_matches(' ').to_string();
    }
    runs
}

/// The list is ordered: the marker of its first item is ordered.
pub(crate) fn container_is_ordered(items: &[BoxNode]) -> bool {
    items
        .iter()
        .find(|i| i.display == DisplayKind::ListItem)
        .and_then(|i| i.marker.as_ref())
        .is_some_and(|m| is_ordered_marker(m.text.trim()))
}

/// The marker that box generation put first is
/// removed, because `\pntext` writes it.
pub(crate) fn strip_marker_runs(runs: &mut Vec<StyledRun>, marker: Option<&MarkerContent>) {
    let m = marker.map_or("", |m| m.text.trim());
    let Some(first) = runs.first_mut() else {
        return;
    };
    if m.is_empty() {
        return;
    }
    let Some(rest) = first.text.trim_start_matches(' ').strip_prefix(m) else {
        return;
    };
    first.text = rest.trim_start_matches(' ').to_string();
    if first.text.is_empty() {
        runs.remove(0);
    }
}

/// Each run of white space (space, tab, line feed, carriage return, form
/// feed) is one space. The ends are kept.
pub(crate) fn collapse_ws(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_space = false;
    for c in s.chars() {
        if matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0c') {
            in_space = true;
            continue;
        }
        if in_space {
            out.push(' ');
            in_space = false;
        }
        out.push(c);
    }
    if in_space {
        out.push(' ');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(display: DisplayKind, children: Vec<BoxNode>) -> BoxNode {
        BoxNode {
            display,
            children,
            ..Default::default()
        }
    }

    /// A cell past the grid budget is dropped, and the drop is logged.
    #[test]
    fn grid_budget_drop_is_logged() {
        let small = node(DisplayKind::TableCell, Vec::new());
        let big = BoxNode {
            col_span: 1 << 12,
            row_span: 1 << 11,
            ..node(DisplayKind::TableCell, Vec::new())
        };
        let row = node(DisplayKind::TableRow, vec![small, big]);
        let table = node(DisplayKind::Table, vec![row]);
        let (grid, log) = omnidoc_testlog::messages(|| {
            let grid = build_occupancy_grid(&table);
            (grid.cells.len(), grid.cols)
        });
        assert_eq!(grid, (1, 1));
        assert_eq!(
            log,
            ["table: 1 cell makes the grid larger than 4194304 slots; dropped"]
        );
    }

    // An inline-block with no content or with text is a run of its line:
    // the paragraph around it keeps its text. One with a block in it stays
    // a block.
    #[test]
    fn an_inline_block_of_text_is_inline_content() {
        let text = BoxNode {
            kind: BoxKind::Text,
            display: DisplayKind::Inline,
            text: "word".into(),
            ..Default::default()
        };
        let atom = |children| node(DisplayKind::InlineBlock, children);
        let p = |c| node(DisplayKind::Block, vec![text.clone(), c]);
        assert!(has_inline_content(&p(atom(Vec::new()))));
        assert!(has_inline_content(&p(atom(vec![text.clone()]))));
        let block = node(DisplayKind::Block, vec![text.clone()]);
        assert!(!has_inline_content(&p(atom(vec![block]))));
    }
}
