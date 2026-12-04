//! The analysis of the box tree that the writers share. Port of Go
//! `pkg/internal/boxwalk`.

use omnidoc_layout_css::{BoxKind, BoxNode, DisplayKind, ReplacedContent};

/// The slots of the occupancy grid of one table, at most. A cell that
/// makes the grid larger is dropped, as in the layout of a table
/// (`layout-css/src/table.rs`). Go has no limit.
pub(crate) const MAX_GRID_SLOTS: usize = 1 << 22;

/// Go `IsBlockContainer`.
pub(crate) fn is_block_container(b: &BoxNode) -> bool {
    b.kind.is_block_level()
}

/// Go `HasInlineContent`: the children of the box are inline-level.
pub(crate) fn has_inline_content(b: &BoxNode) -> bool {
    !b.children.is_empty()
        && b.children
            .iter()
            .all(|c| !c.kind.is_block_level() || c.display == DisplayKind::Inline)
}

/// Go `CollectRows`: the rows of a table in document order, with a flag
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

/// Go `RowIsAllHeader`.
pub(crate) fn row_is_all_header(row: &BoxNode) -> bool {
    let mut cells = cell_boxes_of(row).peekable();
    cells.peek().is_some() && cells.all(is_header_cell)
}

/// Go `IsHeaderCell`: a bold cell (the `<th>` of the UA sheet).
pub(crate) fn is_header_cell(cell: &BoxNode) -> bool {
    cell.style.bold
}

/// Go `CellBoxesOf`: the cell children of a row.
pub(crate) fn cell_boxes_of(row: &BoxNode) -> impl Iterator<Item = &BoxNode> {
    row.children
        .iter()
        .filter(|c| c.display == DisplayKind::TableCell)
}

/// Go `ClampSpan`.
pub(crate) fn clamp_span(n: i64) -> usize {
    n.max(1) as usize
}

/// Go `InlineState`.
#[derive(Clone, Default, PartialEq, Eq)]
pub(crate) struct InlineState {
    pub(crate) bold: bool,
    pub(crate) italic: bool,
    pub(crate) strike: bool,
    pub(crate) code: bool,
    pub(crate) href: String,
}

/// Go `StyledRun`. `literal`, when not empty, is output to write as it is.
pub(crate) struct StyledRun {
    pub(crate) text: String,
    pub(crate) literal: String,
    // Read by the writers of styled text (Markdown, HTML).
    #[allow(dead_code)]
    pub(crate) state: InlineState,
}

/// Go `CollectRuns`: a run for each text leaf of the inline subtree, with
/// the styling in force; `image` gives the literal of an `<img>`.
pub(crate) fn collect_runs(
    b: &BoxNode,
    mut st: InlineState,
    image: &dyn Fn(&ReplacedContent) -> String,
    out: &mut Vec<StyledRun>,
) {
    st.bold |= b.style.bold;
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
    for c in &b.children {
        collect_runs(c, st.clone(), image, out);
    }
}

/// Go `CollapseSpaces`: each run of white space to one space, with the
/// ends trimmed.
pub(crate) fn collapse_spaces(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Go `CellPlainText`: the content of a cell as one plain field; an image
/// gives its alt text.
pub(crate) fn cell_plain_text(cell: &BoxNode) -> String {
    let parts: Vec<String> = if has_inline_content(cell) {
        vec![inline_plain(cell)]
    } else {
        cell.children.iter().map(inline_plain).collect()
    };
    parts
        .into_iter()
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

/// Go `CollectTables`: the tables of a tree in document order (not the
/// tables inside a table), and the count of the other content blocks.
pub(crate) fn collect_tables(root: &BoxNode) -> (Vec<&BoxNode>, usize) {
    fn walk<'a>(b: &'a BoxNode, tables: &mut Vec<&'a BoxNode>, dropped: &mut usize) {
        if b.display == DisplayKind::Table {
            tables.push(b);
        } else if is_block_container(b) && has_inline_content(b) {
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

/// Go `GridCell`; the writers of spans (DOCX, HTML) will add the origin
/// and the spans.
pub(crate) struct GridCell<'a> {
    pub(crate) cell: &'a BoxNode,
}

/// Go `Grid`: `slots[r][c]` is the index in `cells` of the cell that
/// covers the slot, or `None` for a gap.
pub(crate) struct Grid<'a> {
    pub(crate) cols: usize,
    pub(crate) cells: Vec<GridCell<'a>>,
    pub(crate) slots: Vec<Vec<Option<usize>>>,
}

/// Go `BuildOccupancyGrid`: each cell goes to the next free column of its
/// row and covers the slots of its spans; a later cell wins a slot that
/// two cells cover. A cell that makes the grid larger than
/// `MAX_GRID_SLOTS` is dropped.
pub(crate) fn build_occupancy_grid(table: &BoxNode) -> Grid<'_> {
    let (rows, _) = collect_rows(table);
    let mut slots: Vec<Vec<Option<usize>>> = vec![Vec::new(); rows.len()];
    let mut cells = Vec::new();
    let mut max_col = 0;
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
                continue;
            }
            let idx = cells.len();
            cells.push(GridCell { cell });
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
    for line in &mut slots {
        line.resize(max_col, None);
    }
    Grid {
        cols: max_col,
        cells,
        slots,
    }
}
