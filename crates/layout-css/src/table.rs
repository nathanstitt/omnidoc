//! Table layout (CSS 2.1 §17). Port of Go `table.go` and `tableborder.go`.

use omnidoc_css::LengthUnit;
use omnidoc_layout::{BorderItem, BorderStyle, EdgeSide};
use omnidoc_render::Rgba8;

use crate::boxtree::{BoxNode, DisplayKind};
use crate::build::{MAX_COL_SPAN, MAX_ROW_SPAN};
use crate::engine::{consume_pending_positioned, Engine, FlowCtx, Interior, PositionedContext};
use crate::floats::FloatContext;
use crate::fragment::{BorderEdge, FragId, Fragment, Frags};
use crate::geom::{horizontal_edges, len_or_zero, specified_fixed_width, Rect};
use crate::inline_layout::effective_direction;

struct GridRow<'a> {
    node: &'a BoxNode,
    /// The cells that start in this row.
    cells: Vec<usize>,
    height: f64,
    y: f64,
}

#[derive(Clone, Copy)]
struct GridCol<'a> {
    has_width: bool,
    width: f64,
    /// A percentage width that is not below 0.
    pct: Option<f64>,
    x: f64,
    min: f64,
    max: f64,
    /// The `<col>` box, for its background.
    node: Option<&'a BoxNode>,
}

impl GridCol<'_> {
    const IMPLICIT: GridCol<'static> = GridCol {
        has_width: false,
        width: 0.0,
        pct: None,
        x: 0.0,
        min: 0.0,
        max: 0.0,
        node: None,
    };
}

/// A row group or a column group: its box and its rows or columns.
struct GridSpan<'a> {
    node: &'a BoxNode,
    start: usize,
    end: usize,
}

struct GridCell<'a> {
    node: &'a BoxNode,
    row: usize,
    col: usize,
    row_span: usize,
    col_span: usize,
    frag: FragId,
}

struct TableGrid<'a> {
    table: &'a BoxNode,
    caption: Option<&'a BoxNode>,
    rows: Vec<GridRow<'a>>,
    cols: Vec<GridCol<'a>>,
    cells: Vec<GridCell<'a>>,
    collapse: bool,
    fixed: bool,
    spacing_h: f64,
    spacing_v: f64,
    /// The cell at each slot.
    cell_map: Vec<Vec<Option<usize>>>,
    col_groups: Vec<GridSpan<'a>>,
    row_groups: Vec<GridSpan<'a>>,
    header_rows: usize,
}

/// The largest grid of a table, in slots (rows × columns): the grid keeps
/// one slot for each column of each row, and a document is user input. A
/// cell that does not fit is dropped, with one log line for the table (rule
/// table-grid-budget-log); a column past `MAX_GRID_COLS` is not made. Go has no limit (docs/port/PORTING.md, the DOCX section).
const MAX_GRID_SLOTS: usize = 1 << 22;
const MAX_GRID_COLS: usize = 1 << 16;

/// The column span of a box. A box tree that a frontend builds without
/// `build` (DOCX) can carry any span, so the limits of HTML apply here too:
/// the grid has a slot for each column of each row.
fn span_of(b: &BoxNode) -> usize {
    b.col_span.clamp(1, MAX_COL_SPAN) as usize
}

fn pct_width_of(b: &BoxNode) -> Option<f64> {
    (b.style.width.unit == LengthUnit::Percent).then_some(b.style.width.value)
}

/// The percentage width of a column or cell; a percentage below 0 is none.
fn col_pct(b: &BoxNode) -> Option<f64> {
    pct_width_of(b).filter(|&p| p >= 0.0)
}

impl<'a> TableGrid<'a> {
    /// Adds `n` columns of a column box; gives the number of columns that
    /// are past `MAX_GRID_COLS`, which are not made.
    fn add_column_hint(&mut self, node: &'a BoxNode, n: usize) -> usize {
        let mut col = GridCol {
            node: Some(node),
            ..GridCol::IMPLICIT
        };
        if let Some(w) = specified_fixed_width(node) {
            (col.has_width, col.width) = (true, w);
        }
        col.pct = col_pct(node);
        let made = n.min(MAX_GRID_COLS.saturating_sub(self.cols.len()));
        self.cols.extend(std::iter::repeat_n(col, made));
        n - made
    }

    /// Reports whether slot (r, c) is in the budget of the grid.
    fn fits(&self, r: usize, c: usize) -> bool {
        let rows = self.cell_map.len().max(r.saturating_add(1));
        let cols = self.cols.len().max(c.saturating_add(1));
        cols <= MAX_GRID_COLS && rows.checked_mul(cols).is_some_and(|n| n <= MAX_GRID_SLOTS)
    }

    /// Makes slot (r, c): rows and columns are added as necessary.
    fn ensure(&mut self, r: usize, c: usize) {
        while self.cell_map.len() <= r {
            self.cell_map.push(vec![None; self.cols.len()]);
        }
        if c >= self.cols.len() {
            self.cols.resize(c + 1, GridCol::IMPLICIT);
            let n = self.cols.len();
            self.cell_map.iter_mut().for_each(|row| row.resize(n, None));
        }
    }

    /// The grid of a table box: the rows in visual order (header groups,
    /// bodies, footer groups), the columns and the cells with their spans.
    fn build(table: &'a BoxNode) -> TableGrid<'a> {
        let s = &*table.style;
        let collapse = s.border_collapse == "collapse";
        let mut g = TableGrid {
            table,
            caption: None,
            rows: Vec::new(),
            cols: Vec::new(),
            cells: Vec::new(),
            collapse,
            fixed: s.table_layout == "fixed",
            spacing_h: if collapse { 0.0 } else { s.border_spacing_h },
            spacing_v: if collapse { 0.0 } else { s.border_spacing_v },
            cell_map: Vec::new(),
            col_groups: Vec::new(),
            row_groups: Vec::new(),
            header_rows: 0,
        };
        // Each row with its group.
        type Rows<'a> = Vec<(&'a BoxNode, Option<&'a BoxNode>)>;
        let (mut head, mut body, mut foot): (Rows, Rows, Rows) = Default::default();
        let rows_of = |group: &'a BoxNode| {
            group
                .children
                .iter()
                .filter(|c| c.display == DisplayKind::TableRow)
                .map(move |c| (c, Some(group)))
        };
        let mut dropped_cols = 0;
        for c in &table.children {
            match c.display {
                DisplayKind::TableCaption => g.caption = g.caption.or(Some(c)),
                DisplayKind::TableColumn => dropped_cols += g.add_column_hint(c, span_of(c)),
                DisplayKind::TableColumnGroup => {
                    let start = g.cols.len();
                    let cols: Vec<&BoxNode> = c
                        .children
                        .iter()
                        .filter(|cc| cc.display == DisplayKind::TableColumn)
                        .collect();
                    for cc in &cols {
                        dropped_cols += g.add_column_hint(cc, span_of(cc));
                    }
                    if cols.is_empty() {
                        dropped_cols += g.add_column_hint(c, span_of(c));
                    }
                    if g.cols.len() > start {
                        g.col_groups.push(GridSpan {
                            node: c,
                            start,
                            end: g.cols.len(),
                        });
                    }
                }
                DisplayKind::TableHeaderGroup => head.extend(rows_of(c)),
                DisplayKind::TableFooterGroup => foot.extend(rows_of(c)),
                DisplayKind::TableRowGroup => body.extend(rows_of(c)),
                DisplayKind::TableRow => body.push((c, None)),
                _ => {}
            }
        }
        if dropped_cols > 0 {
            tracing::warn!(
                "css layout: table: {dropped_cols} columns of column boxes are past the limit of {MAX_GRID_COLS} columns; dropped"
            );
        }
        g.header_rows = head.len();
        let visual: Rows = head.into_iter().chain(body).chain(foot).collect();
        let same_group = |a: Option<&BoxNode>, b: Option<&BoxNode>| match (a, b) {
            (Some(a), Some(b)) => std::ptr::eq(a, b),
            (None, None) => true,
            _ => false,
        };
        let mut i = 0;
        while i < visual.len() {
            let group = visual[i].1;
            let mut j = i + 1;
            while j < visual.len() && same_group(visual[j].1, group) {
                j += 1;
            }
            if let Some(node) = group {
                g.row_groups.push(GridSpan {
                    node,
                    start: i,
                    end: j,
                });
            }
            i = j;
        }

        let mut dropped = 0usize;
        for (ri, (row, _)) in visual.iter().enumerate() {
            let mut grid_row = GridRow {
                node: row,
                cells: Vec::new(),
                height: 0.0,
                y: 0.0,
            };
            let mut col = 0;
            for cell in row
                .children
                .iter()
                .filter(|c| c.display == DisplayKind::TableCell)
            {
                // The first free slot of the row; the grid grows only for a
                // cell that fits.
                while g.cell_at(ri, col).is_some() {
                    col += 1;
                }
                let col_span = span_of(cell);
                let row_span =
                    (cell.row_span.clamp(1, MAX_ROW_SPAN) as usize).min(visual.len() - ri);
                if !g.fits(ri + row_span - 1, col + col_span - 1) {
                    dropped += 1;
                    continue;
                }
                let index = g.cells.len();
                g.cells.push(GridCell {
                    node: cell,
                    row: ri,
                    col,
                    row_span,
                    col_span,
                    frag: 0,
                });
                grid_row.cells.push(index);
                for dr in 0..row_span {
                    for dc in 0..col_span {
                        g.ensure(ri + dr, col + dc);
                        g.cell_map[ri + dr][col + dc] = Some(index);
                    }
                }
                col += col_span;
            }
            g.rows.push(grid_row);
        }
        if dropped > 0 {
            let cells = if dropped == 1 {
                "cell makes"
            } else {
                "cells make"
            };
            tracing::warn!(
                "css layout: table: {dropped} {cells} the grid larger than {MAX_GRID_SLOTS} slots or {MAX_GRID_COLS} columns; dropped"
            );
        }
        let (n_cols, n_rows) = (g.cols.len(), g.rows.len());
        for cell in &mut g.cells {
            if cell.col + cell.col_span > n_cols {
                cell.col_span = n_cols.saturating_sub(cell.col).max(1);
            }
            if cell.row + cell.row_span > n_rows {
                cell.row_span = n_rows.saturating_sub(cell.row).max(1);
            }
        }
        g
    }

    fn cell_at(&self, r: usize, c: usize) -> Option<&GridCell<'a>> {
        self.cell_map
            .get(r)?
            .get(c)
            .copied()
            .flatten()
            .map(|i| &self.cells[i])
    }

    fn cell_width(&self, cell: &GridCell) -> f64 {
        let cols = &self.cols[cell.col..cell.col + cell.col_span];
        cols.iter().fold(0.0, |w, c| w + c.width) + (cell.col_span as f64 - 1.0) * self.spacing_h
    }

    fn row_band_height(&self, cell: &GridCell) -> f64 {
        let rows = &self.rows[cell.row..cell.row + cell.row_span];
        rows.iter().fold(0.0, |h, r| h + r.height) + (cell.row_span as f64 - 1.0) * self.spacing_v
    }

    /// `table-layout: fixed`: the widths come from the columns and the
    /// cells of the first row.
    fn solve_fixed_widths(&mut self, content_w: f64) {
        let spacing = self.spacing_h * (self.cols.len() as f64 + 1.0);
        let used = (content_w - spacing).max(0.0);
        if let Some(first) = self.rows.first() {
            for &ci in &first.cells {
                let cell = &self.cells[ci];
                let cols = &mut self.cols[cell.col..cell.col + cell.col_span];
                if let Some(w) = specified_fixed_width(cell.node) {
                    let per = w / cell.col_span as f64;
                    for col in cols.iter_mut().filter(|c| !c.has_width) {
                        (col.has_width, col.width) = (true, per);
                    }
                }
                if let Some(pct) = col_pct(cell.node) {
                    cols.iter_mut()
                        .filter(|c| c.pct.is_none())
                        .for_each(|c| c.pct = Some(pct));
                }
            }
        }
        for col in self.cols.iter_mut().filter(|c| !c.has_width) {
            if let Some(pct) = col.pct {
                (col.has_width, col.width) = (true, used * pct / 100.0);
            }
        }
        let fixed_sum: f64 = self
            .cols
            .iter()
            .filter(|c| c.has_width)
            .map(|c| c.width)
            .sum();
        let auto_count = self.cols.iter().filter(|c| !c.has_width).count();
        let remain = (used - fixed_sum).max(0.0);
        if auto_count > 0 {
            let per = remain / auto_count as f64;
            self.cols
                .iter_mut()
                .filter(|c| !c.has_width)
                .for_each(|c| c.width = per);
        } else if remain > 0.0 && fixed_sum > 0.0 {
            for col in &mut self.cols {
                col.width += remain * (col.width / fixed_sum);
            }
        }
    }

    /// The borders of a table with collapsed borders: for each cell its
    /// left and top edge, and the right and bottom edge at the table edge.
    fn build_collapsed_borders(&self, frags: &Frags, rtl: bool) -> Vec<BorderItem> {
        let mut out = Vec::new();
        let mut emit = |b: CollapsedBorder, x: f64, y: f64, w: f64, h: f64, side: EdgeSide| {
            let style = crate::geom::map_border_style(b.style);
            if b.style == "hidden" || b.width <= 0.0 || style == BorderStyle::None {
                return;
            }
            let (x_pt, y_pt, w_pt, h_pt) = match side {
                EdgeSide::Left | EdgeSide::Right => (x - b.width / 2.0, y, b.width, h),
                _ => (x, y - b.width / 2.0, w, b.width),
            };
            out.push(BorderItem {
                x_pt,
                y_pt,
                w_pt,
                h_pt,
                color: b.color,
                style,
                side,
                ring: None,
            });
        };
        let table = |side| cell_edge(self.table, side, Owner::Table);
        let own = |cell: &GridCell<'a>, side| cell_edge(cell.node, side, Owner::Cell);
        for cell in &self.cells {
            let f = &frags.0[cell.frag];
            let (x, y, w, h) = (f.x, f.y, f.w, f.h);
            let at_end = cell.col + cell.col_span == self.cols.len();
            // The neighbour on the left, and the table edges; mirrored for
            // right-to-left.
            let (left_neighbour, left_is_outer, right_is_outer) = if rtl {
                (Some(cell.col + cell.col_span), at_end, cell.col == 0)
            } else {
                (cell.col.checked_sub(1), cell.col == 0, at_end)
            };
            let mut left = own(cell, EdgeSide::Left);
            if left_is_outer {
                left = resolve_collapsed_edge(left, table(EdgeSide::Left));
            } else if let Some(nb) = left_neighbour.and_then(|c| self.cell_at(cell.row, c)) {
                left = resolve_collapsed_edge(left, own(nb, EdgeSide::Right));
            }
            emit(left, x, y, w, h, EdgeSide::Left);
            let mut top = own(cell, EdgeSide::Top);
            if cell.row == 0 {
                top = resolve_collapsed_edge(top, table(EdgeSide::Top));
            } else if let Some(nb) = self.cell_at(cell.row - 1, cell.col) {
                top = resolve_collapsed_edge(top, own(nb, EdgeSide::Bottom));
            }
            emit(top, x, y, w, h, EdgeSide::Top);
            if right_is_outer {
                let right =
                    resolve_collapsed_edge(own(cell, EdgeSide::Right), table(EdgeSide::Right));
                emit(right, x + w, y, w, h, EdgeSide::Right);
            }
            if cell.row + cell.row_span == self.rows.len() {
                let bottom =
                    resolve_collapsed_edge(own(cell, EdgeSide::Bottom), table(EdgeSide::Bottom));
                emit(bottom, x, y + h, w, h, EdgeSide::Bottom);
            }
        }
        out
    }

    /// The backgrounds of the column groups, columns, row groups and rows,
    /// in paint order: each is the union of the cells that it has.
    fn background_layers(&self, frags: &Frags<'a>) -> Vec<Fragment<'a>> {
        let union = |cells: &mut dyn Iterator<Item = &GridCell<'a>>| {
            cells.fold(None, |u: Option<Rect>, cell| {
                let f = &frags.0[cell.frag];
                let Some(u) = u else {
                    return Some(Rect {
                        x: f.x,
                        y: f.y,
                        w: f.w,
                        h: f.h,
                    });
                };
                let (x0, y0) = (u.x.min(f.x), u.y.min(f.y));
                let (x1, y1) = ((u.x + u.w).max(f.x + f.w), (u.y + u.h).max(f.y + f.h));
                Some(Rect {
                    x: x0,
                    y: y0,
                    w: x1 - x0,
                    h: y1 - y0,
                })
            })
        };
        let in_cols = |start: usize, end: usize| {
            union(
                &mut self
                    .cells
                    .iter()
                    .filter(|c| c.col < end && c.col + c.col_span > start),
            )
        };
        let in_rows = |start: usize, end: usize| {
            union(
                &mut self
                    .cells
                    .iter()
                    .filter(|c| c.row < end && c.row + c.row_span > start),
            )
        };
        let mut layers = Vec::new();
        let mut add = |node: &'a BoxNode, r: Option<Rect>| {
            let bg = node.style.background_color;
            if let Some(r) = r.filter(|_| bg.a != 0) {
                layers.push(Fragment {
                    x: r.x,
                    y: r.y,
                    w: r.w,
                    h: r.h,
                    background: bg,
                    node: Some(node),
                    ..Default::default()
                });
            }
        };
        for cg in &self.col_groups {
            add(cg.node, in_cols(cg.start, cg.end));
        }
        for (ci, col) in self.cols.iter().enumerate() {
            if let Some(node) = col.node {
                add(node, in_cols(ci, ci + 1));
            }
        }
        for rg in &self.row_groups {
            add(rg.node, in_rows(rg.start, rg.end));
        }
        for row in &self.rows {
            add(
                row.node,
                union(&mut row.cells.iter().map(|&i| &self.cells[i])),
            );
        }
        layers
    }
}

/// Gives the columns `indexes` a budget: each its minimum, and the rest
/// in proportion to the difference of maximum and minimum.
fn distribute_auto(cols: &mut [GridCol], indexes: &[usize], budget: f64) {
    let sum_min: f64 = indexes.iter().map(|&i| cols[i].min).sum();
    let sum_max: f64 = indexes.iter().map(|&i| cols[i].max).sum();
    if budget <= sum_min || sum_max == sum_min {
        let extra = if budget > sum_min && !indexes.is_empty() {
            (budget - sum_min) / indexes.len() as f64
        } else {
            0.0
        };
        for &i in indexes {
            cols[i].width = cols[i].min;
            if extra != 0.0 {
                cols[i].width += extra;
            }
        }
        return;
    }
    let (surplus, flex) = (budget - sum_min, sum_max - sum_min);
    for &i in indexes {
        cols[i].width = cols[i].min + surplus * ((cols[i].max - cols[i].min) / flex);
    }
}

/// Makes the minimum (or the maximum) of spanned columns `target` in
/// total.
fn distribute_excess(cols: &mut [GridCol], target: f64, to_max: bool) {
    let current: f64 = cols
        .iter()
        .map(|c| if to_max { c.max } else { c.min })
        .sum();
    if current >= target {
        return;
    }
    let short = target - current;
    let headroom: f64 = cols.iter().fold(0.0, |h, c| h + (c.max - c.min));
    let span = cols.len() as f64;
    for c in cols {
        let share = if headroom > 0.0 {
            short * ((c.max - c.min) / headroom)
        } else {
            short / span
        };
        if to_max {
            c.max += share;
        } else {
            c.min += share;
            c.max = c.max.max(c.min);
        }
    }
}

/// Who gives a collapsed border; a lower owner wins a tie.
#[derive(Clone, Copy, PartialEq, PartialOrd)]
enum Owner {
    Cell,
    Table,
}

#[derive(Clone, Copy)]
struct CollapsedBorder<'s> {
    width: f64,
    style: &'s str,
    color: Rgba8,
    owner: Owner,
}

fn style_rank(style: &str) -> u8 {
    match style {
        "double" => 8,
        "solid" => 7,
        "dashed" => 6,
        "dotted" => 5,
        "ridge" => 4,
        "outset" => 3,
        "groove" => 2,
        "inset" => 1,
        _ => 0,
    }
}

/// The border that wins where two meet (CSS 2.1 §17.6.2.1).
fn resolve_collapsed_edge<'s>(
    a: CollapsedBorder<'s>,
    b: CollapsedBorder<'s>,
) -> CollapsedBorder<'s> {
    if a.style == "hidden" || b.style == "hidden" {
        return CollapsedBorder {
            width: 0.0,
            style: "hidden",
            color: Rgba8::default(),
            owner: Owner::Cell,
        };
    }
    if a.style == "none" && b.style != "none" {
        return b;
    }
    if b.style == "none" && a.style != "none" {
        return a;
    }
    if a.width != b.width {
        return if a.width > b.width { a } else { b };
    }
    let (ra, rb) = (style_rank(a.style), style_rank(b.style));
    if ra != rb {
        return if ra > rb { a } else { b };
    }
    if a.owner <= b.owner {
        a
    } else {
        b
    }
}

fn cell_edge(b: &BoxNode, side: EdgeSide, owner: Owner) -> CollapsedBorder<'_> {
    let s = &*b.style;
    let (w, style, color) = match side {
        EdgeSide::Top => (s.border_top_width, &s.border_top_style, s.border_top_color),
        EdgeSide::Right => (
            s.border_right_width,
            &s.border_right_style,
            s.border_right_color,
        ),
        EdgeSide::Bottom => (
            s.border_bottom_width,
            &s.border_bottom_style,
            s.border_bottom_color,
        ),
        EdgeSide::Left => (
            s.border_left_width,
            &s.border_left_style,
            s.border_left_color,
        ),
    };
    let style = if style.is_empty() {
        "none"
    } else {
        style.as_str()
    };
    // A side with no style has no width (CSS Backgrounds 3 §3.3); a style
    // that is not from the cascade (DOCX) can keep the initial width.
    let width = if matches!(style, "none" | "hidden") {
        0.0
    } else {
        len_or_zero(w, s.font_size_pt, 0.0)
    };
    CollapsedBorder {
        width,
        style,
        color,
        owner,
    }
}

impl<'a> Engine<'a> {
    /// The min-content and max-content widths of a cell, with its padding
    /// and border.
    fn cell_min_max(&mut self, node: &'a BoxNode) -> (f64, f64) {
        let edges = horizontal_edges(node);
        let (mut min, mut max) = (
            self.measure_min_content(node) + edges,
            self.measure_max_content(node) + edges,
        );
        if let Some(w) = specified_fixed_width(node) {
            min = min.max(w + edges);
            max = (w + edges).max(min);
        }
        (min, max)
    }

    /// `table-layout: auto`: the widths come from the content of the cells.
    fn solve_auto_widths(&mut self, g: &mut TableGrid<'a>, content_w: f64) {
        for i in 0..g.cells.len() {
            let (node, c, span) = (g.cells[i].node, g.cells[i].col, g.cells[i].col_span);
            if span != 1 {
                continue;
            }
            let (min, max) = self.cell_min_max(node);
            let col = &mut g.cols[c];
            col.min = col.min.max(min);
            col.max = col.max.max(max);
            if col.has_width && col.width > col.min {
                col.min = col.width;
                col.max = col.max.max(col.min);
            }
            if let Some(pct) = col_pct(node).filter(|p| col.pct.is_none_or(|c| *p > c)) {
                col.pct = Some(pct);
            }
        }
        // A cell with a column span makes its columns wider.
        for i in 0..g.cells.len() {
            let (node, c, span) = (g.cells[i].node, g.cells[i].col, g.cells[i].col_span);
            if span == 1 {
                continue;
            }
            let (min, max) = self.cell_min_max(node);
            let inner_spacing = (span as f64 - 1.0) * g.spacing_h;
            let min = (min - inner_spacing).max(0.0);
            let max = (max - inner_spacing).max(min);
            distribute_excess(&mut g.cols[c..c + span], min, false);
            distribute_excess(&mut g.cols[c..c + span], max, true);
        }
        // The width of a column box is the least width of its column, also
        // of a column with no cell (CSS Tables 3 §3.9.2: the min-content
        // width of a column is at least its width).
        for col in g.cols.iter_mut().filter(|c| c.has_width) {
            col.min = col.min.max(col.width);
        }
        for col in &mut g.cols {
            col.max = col.max.max(col.min);
        }
        let spacing = g.spacing_h * (g.cols.len() as f64 + 1.0);
        let sum_min: f64 = g.cols.iter().map(|c| c.min).sum();
        let sum_max: f64 = g.cols.iter().map(|c| c.max).sum();
        let avail = (content_w - spacing).max(0.0);
        let used = if let Some(w) = specified_fixed_width(g.table) {
            w - spacing
        } else if pct_width_of(g.table).is_some() {
            avail
        } else {
            sum_max.min(avail)
        };
        let used = used.max(sum_min);
        let mut pct_reserved = 0.0;
        for col in &mut g.cols {
            if let Some(pct) = col.pct {
                col.width = (used * pct / 100.0).max(col.min);
                pct_reserved += col.width;
            }
        }
        let auto: Vec<usize> = (0..g.cols.len())
            .filter(|&i| g.cols[i].pct.is_none())
            .collect();
        if auto.len() < g.cols.len() {
            distribute_auto(&mut g.cols, &auto, (used - pct_reserved).max(0.0));
        } else {
            distribute_auto(&mut g.cols, &auto, used);
        }
    }

    /// Moves the content of a cell down; the cell box stays.
    fn shift_cell_content(&mut self, id: FragId, dy: f64) {
        let f = &mut self.frags.0[id];
        f.lines.iter_mut().for_each(|l| l.baseline_y += dy);
        let moved: Vec<FragId> = f.children.iter().chain(&f.floats).copied().collect();
        self.frags.shift_all(&moved, dy);
    }

    pub(crate) fn layout_table(
        &mut self,
        b: &'a BoxNode,
        content_w: f64,
        content_x: f64,
        _band: f64,
        _fc: &mut FloatContext,
    ) -> Interior {
        let mut g = TableGrid::build(b);
        let rtl = effective_direction(b) == "rtl";
        if g.rows.is_empty() || g.cols.is_empty() {
            return Interior::default();
        }
        if g.fixed {
            g.solve_fixed_widths(content_w);
        } else {
            self.solve_auto_widths(&mut g, content_w);
        }
        let mut x = g.spacing_h;
        for col in &mut g.cols {
            col.x = x;
            x += col.width + g.spacing_h;
        }
        let table_content_w = x;
        if rtl {
            for col in &mut g.cols {
                col.x = table_content_w - col.x - col.width;
            }
        }

        // The caption, at the width of the grid.
        let caption = g.caption.map(|node| {
            let mut pos = PositionedContext::default();
            let mut fc = FloatContext::new(content_x, content_x + table_content_w);
            let flow = FlowCtx::page(&mut fc, &mut pos);
            let res = self.layout_block(node, table_content_w, content_x, 0.0, 0.0, flow);
            // The relatively positioned descendants are painted by the
            // caption, as those of a cell by the cell (rule
            // caption-positioned; Go dropped them).
            let f = &mut self.frags.0[res.frag];
            consume_pending_positioned(f, res.pending_positioned);
            let h = f.h;
            self.resolve_absolute(&mut pos, res.frag, table_content_w, h);
            (res.frag, h, node.style.caption_side == "bottom")
        });
        let grid_dy = caption.filter(|c| !c.2).map_or(0.0, |c| c.1);

        // Each cell at its width; its natural height.
        let mut natural_h = Vec::with_capacity(g.cells.len());
        for i in 0..g.cells.len() {
            let w = g.cell_width(&g.cells[i]);
            let mut pos = PositionedContext::default();
            let mut fc = FloatContext::new(0.0, w);
            let flow = FlowCtx::page(&mut fc, &mut pos);
            let res = self.layout_block(g.cells[i].node, w, 0.0, 0.0, 0.0, flow);
            g.cells[i].frag = res.frag;
            let f = &mut self.frags.0[res.frag];
            natural_h.push(f.h);
            consume_pending_positioned(f, res.pending_positioned);
            let h = f.h;
            self.resolve_absolute(&mut pos, res.frag, w, h);
        }
        if !g.collapse {
            for cell in g
                .cells
                .iter()
                .filter(|c| c.node.style.empty_cells == "hide")
            {
                let f = &mut self.frags.0[cell.frag];
                let empty = f.lines.is_empty()
                    && f.children.is_empty()
                    && f.image.is_none()
                    && f.control.is_none()
                    && f.floats.is_empty()
                    && f.positioned.is_empty();
                if empty {
                    f.background = Rgba8::default();
                    f.border = [BorderEdge::default(); 4];
                }
            }
        }

        // The row heights: the tallest cell with no row span; then a cell
        // with a row span makes its rows taller.
        for row in &mut g.rows {
            let single = row
                .cells
                .iter()
                .map(|&i| &g.cells[i])
                .filter(|c| c.row_span == 1);
            row.height = single.fold(0.0, |h, c| h.max(self.frags.0[c.frag].h));
        }
        for cell in g.cells.iter().filter(|c| c.row_span > 1) {
            let rows = &mut g.rows[cell.row..cell.row + cell.row_span];
            let sum: f64 = rows.iter().fold(0.0, |s, r| s + r.height);
            let need = self.frags.0[cell.frag].h;
            let current = sum + (cell.row_span as f64 - 1.0) * g.spacing_v;
            if need <= current {
                continue;
            }
            let short = need - current;
            let span = rows.len() as f64;
            for row in rows {
                row.height += if sum > 0.0 {
                    short * (row.height / sum)
                } else {
                    short / span
                };
            }
        }
        let mut y = g.spacing_v;
        for row in &mut g.rows {
            row.y = y;
            y += row.height + g.spacing_v;
        }
        let table_content_h = y;

        let mut children: Vec<FragId> = Vec::with_capacity(g.cells.len() + 1);
        for cell in &g.cells {
            let (cx, cy) = (content_x + g.cols[cell.col].x, g.rows[cell.row].y + grid_dy);
            let (fx, fy) = (self.frags.0[cell.frag].x, self.frags.0[cell.frag].y);
            self.frags.translate(cell.frag, cx - fx, cy - fy);
            let f = &mut self.frags.0[cell.frag];
            (f.w, f.h, f.is_bfc) = (g.cell_width(cell), g.row_band_height(cell), true);
            children.push(cell.frag);
        }
        // The vertical alignment of the content of each cell. Baseline
        // alignment can make a row taller; the rows below move down.
        let mut row_shift = 0.0;
        for row in &g.rows {
            let cells: Vec<&GridCell> = row.cells.iter().map(|&i| &g.cells[i]).collect();
            if row_shift > 0.0 {
                for cell in &cells {
                    self.frags.translate(cell.frag, 0.0, row_shift);
                }
            }
            let baseline: Vec<(FragId, Option<f64>)> = cells
                .iter()
                .filter(|c| c.node.style.vertical_align == "baseline")
                .map(|c| (c.frag, self.frags.first_baseline_offset(c.frag)))
                .collect();
            let max_baseline = baseline.iter().filter_map(|b| b.1).fold(0.0f64, f64::max);
            let mut band_extra = 0.0f64;
            for (frag, offset) in &baseline {
                let dy = offset.map_or(0.0, |o| max_baseline - o);
                if dy > 0.0 {
                    self.shift_cell_content(*frag, dy);
                    band_extra = band_extra.max(dy);
                }
            }
            for (cell, &index) in cells.iter().zip(&row.cells) {
                if band_extra > 0.0 {
                    self.frags.0[cell.frag].h += band_extra;
                }
                let band = g.row_band_height(cell) + band_extra;
                let dy = match cell.node.style.vertical_align.as_str() {
                    "bottom" => band - natural_h[index],
                    "middle" => (band - natural_h[index]) / 2.0,
                    _ => 0.0,
                };
                if dy > 0.0 {
                    self.shift_cell_content(cell.frag, dy);
                }
            }
            row_shift += band_extra;
        }
        let mut grid_bottom = table_content_h + grid_dy + row_shift;
        if let Some((frag, h, bottom)) = caption {
            let to_y = if bottom { grid_bottom } else { 0.0 };
            let fy = self.frags.0[frag].y;
            self.frags.translate(frag, 0.0, to_y - fy);
            children.push(frag);
            if bottom {
                grid_bottom += h;
            }
        }
        let mut collapsed_borders = Vec::new();
        if g.collapse {
            collapsed_borders = g.build_collapsed_borders(&self.frags, rtl);
            for cell in &g.cells {
                self.frags.0[cell.frag].border = [BorderEdge::default(); 4];
            }
        }
        let layers = g.background_layers(&self.frags);
        let mut all: Vec<FragId> = layers.into_iter().map(|f| self.frags.push(f)).collect();
        all.append(&mut children);
        let header = g
            .cells
            .iter()
            .filter(|c| c.row < g.header_rows)
            .map(|c| &self.frags.0[c.frag]);
        let header_bottom = header.fold(0.0f64, |m, f| m.max(f.y + f.h));
        Interior {
            children: all,
            content_height: grid_bottom,
            collapsed_borders,
            intrinsic_width: table_content_w,
            header_bottom,
            ..Default::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Go TestResolveCollapsedEdge.
    #[test]
    fn collapsed_edges() {
        let b = |width, style, owner| CollapsedBorder {
            width,
            style,
            color: Rgba8::default(),
            owner,
        };
        let wins = |a, b| {
            let r = resolve_collapsed_edge(a, b);
            (r.width, r.style)
        };
        assert_eq!(
            wins(b(1.0, "solid", Owner::Cell), b(3.0, "dotted", Owner::Table)),
            (3.0, "dotted")
        );
        assert_eq!(
            wins(
                b(2.0, "dashed", Owner::Cell),
                b(2.0, "double", Owner::Table)
            ),
            (2.0, "double")
        );
        assert_eq!(
            wins(b(2.0, "none", Owner::Cell), b(1.0, "solid", Owner::Table)),
            (1.0, "solid")
        );
        assert_eq!(
            wins(b(9.0, "solid", Owner::Cell), b(1.0, "hidden", Owner::Table)),
            (0.0, "hidden")
        );
    }

    fn table(rows: Vec<Vec<i64>>) -> BoxNode {
        let node = |display, children| BoxNode {
            display,
            children,
            ..BoxNode::default()
        };
        let rows = rows
            .into_iter()
            .map(|spans| {
                let cells = spans
                    .into_iter()
                    .map(|col_span| BoxNode {
                        col_span,
                        ..node(DisplayKind::TableCell, Vec::new())
                    })
                    .collect();
                node(DisplayKind::TableRow, cells)
            })
            .collect();
        node(DisplayKind::Table, rows)
    }

    #[test]
    fn small_grid_keeps_each_cell() {
        let t = table(vec![vec![1, 2], vec![1, 1, 1], vec![3]]);
        let g = TableGrid::build(&t);
        assert_eq!(g.cells.len(), 6);
        assert_eq!(g.cols.len(), 3);
    }

    // A first row of 1000 cells that span 1000 columns, and 5000 rows of one
    // cell: 10^9 slots with no limit.
    #[test]
    fn grid_budget_drops_cells() {
        let mut rows = vec![vec![1000; 1000]];
        rows.extend(std::iter::repeat_n(vec![1], 5000));
        let t = table(rows);
        let (g, log) = omnidoc_testlog::messages(|| TableGrid::build(&t));
        let dropped = 1000 - 65 + 5000 - (MAX_GRID_SLOTS / 65_000 - 1);
        assert_eq!(
            log,
            [format!(
                "css layout: table: {dropped} cells make the grid larger than 4194304 slots or 65536 columns; dropped"
            )]
        );
        let cols = g.cols.len();
        assert!(cols <= MAX_GRID_COLS);
        assert!(g.cell_map.len() * cols <= MAX_GRID_SLOTS);
        // The 65 wide cells that fit, then one cell for each row that fits.
        assert_eq!(cols, 65_000);
        assert_eq!(g.cells.len(), 65 + MAX_GRID_SLOTS / 65_000 - 1);
        assert_eq!(g.rows.len(), 5001);
    }

    #[test]
    fn column_hints_stop_at_the_limit() {
        let col = BoxNode {
            display: DisplayKind::TableColumn,
            col_span: 1000,
            ..BoxNode::default()
        };
        let mut t = table(vec![vec![1]]);
        t.children.splice(0..0, std::iter::repeat_n(col, 200));
        let (g, log) = omnidoc_testlog::messages(|| TableGrid::build(&t));
        assert_eq!(
            log,
            [format!(
                "css layout: table: {} columns of column boxes are past the limit of 65536 columns; dropped",
                200_000 - MAX_GRID_COLS
            )]
        );
        assert_eq!(g.cols.len(), MAX_GRID_COLS);
        assert_eq!(g.cells.len(), 1);
    }

    #[test]
    fn auto_distribution() {
        let col = |min, max| GridCol {
            min,
            max,
            ..GridCol::IMPLICIT
        };
        let mut cols = [col(10.0, 30.0), col(20.0, 80.0)];
        distribute_auto(&mut cols, &[0, 1], 70.0);
        assert_eq!((cols[0].width, cols[1].width), (20.0, 50.0));
        distribute_auto(&mut cols, &[0, 1], 20.0);
        assert_eq!((cols[0].width, cols[1].width), (10.0, 20.0));
        distribute_excess(&mut cols, 60.0, false);
        assert_eq!((cols[0].min, cols[1].min), (17.5, 42.5));
    }
}
