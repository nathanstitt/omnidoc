//! Grid layout (CSS Grid 1): track sizing, item placement and layout.

use std::collections::HashSet;

use omnidoc_css::{
    GridAreas, GridLine, GridPlacement, Length, LengthUnit, LineKind, SizingFn, TrackKind,
    TrackSize,
};

use crate::boxtree::{BoxKind, BoxNode, DisplayKind, PositionKind};
use crate::engine::{
    self_align_offset, DeferredAbs, Engine, FlowCtx, GridAreaCb, GridSelfAlign, Interior,
    PosCbOwner,
};
use crate::flex::content_offsets;
use crate::fragment::FragId;
use crate::geom::{is_auto, len_or_zero, used_edges, HeightLimits};
use crate::inline_layout::effective_direction;

/// A growth limit that is not set yet.
const INF: f64 = f64::MAX;

// ---- Track sizing ----

/// The sizing of one track, from its min and max sizing functions.
#[derive(Debug, Clone, Copy, Default)]
struct TrackSpec {
    /// The min, if it is a length; 0 if not.
    base_floor: f64,
    /// The max, if it is a length that is not below 0.
    max_fixed: Option<f64>,
    is_flex: bool,
    fr: f64,
    /// The min, or the max, is `auto`, `min-content` or `max-content`.
    min_is_content: bool,
    max_is_content: bool,
    /// The max is `auto`: only such a track stretches (CSS Grid 2 §12.8).
    max_is_auto: bool,
}

/// What an item gives to the tracks that it spans.
#[derive(Debug, Clone, Copy)]
struct TrackItem {
    start: i64,
    span: i64,
    min_content: f64,
    max_content: f64,
}

fn sizing_len(fn_: SizingFn, available: f64, fs: f64) -> Option<f64> {
    (fn_.kind == TrackKind::Length).then(|| match fn_.len.unit {
        LengthUnit::Em => fn_.len.value * fs,
        LengthUnit::Percent if available <= 0.0 => 0.0,
        LengthUnit::Percent => fn_.len.value / 100.0 * available,
        _ => fn_.len.value,
    })
}

fn is_content_sizing(fn_: SizingFn) -> bool {
    matches!(
        fn_.kind,
        TrackKind::Auto | TrackKind::MinContent | TrackKind::MaxContent
    )
}

fn track_specs(tracks: &[TrackSize], available: f64, fs: f64) -> Vec<TrackSpec> {
    let spec = |t: &TrackSize| TrackSpec {
        base_floor: sizing_len(t.min, available, fs).unwrap_or(0.0),
        // A NaN max stays fixed, with no limit.
        max_fixed: sizing_len(t.max, available, fs).filter(|&v| v >= 0.0 || v.is_nan()),
        is_flex: t.max.kind == TrackKind::Flex,
        fr: t.max.fr,
        min_is_content: is_content_sizing(t.min),
        max_is_content: is_content_sizing(t.max),
        max_is_auto: t.max.kind == TrackKind::Auto,
    };
    tracks.iter().map(spec).collect()
}

/// Gives `extra` to the tracks of a span, in equal parts: to the tracks
/// with a content sizing function, or, if there is none, to the tracks
/// with no fixed size.
fn distribute_extra(
    specs: &[TrackSpec],
    dst: &mut [f64],
    start: usize,
    span: usize,
    extra: f64,
    to_limit: bool,
) {
    let range = start..start + span;
    let intrinsic = |i: &usize| {
        if to_limit {
            specs[*i].max_is_content
        } else {
            specs[*i].min_is_content
        }
    };
    let not_fixed = |i: &usize| {
        if to_limit {
            specs[*i].max_fixed.is_none()
        } else {
            specs[*i].min_is_content
        }
    };
    let mut receivers: Vec<usize> = range.clone().filter(intrinsic).collect();
    if receivers.is_empty() {
        receivers = range.filter(not_fixed).collect();
    }
    if receivers.is_empty() {
        return;
    }
    let share = extra / receivers.len() as f64;
    for i in receivers {
        if dst[i] == INF {
            dst[i] = 0.0;
        }
        dst[i] += share;
    }
}

fn resolve_intrinsic_for_span(
    specs: &[TrackSpec],
    base: &mut [f64],
    lim: &mut [f64],
    items: &[TrackItem],
    target_span: i64,
) {
    for it in items.iter().filter(|it| it.span == target_span) {
        if it.start < 0 || it.span < 1 || (it.start + it.span) as usize > base.len() {
            continue;
        }
        let (start, span) = (it.start as usize, it.span as usize);
        let span_base: f64 = base[start..start + span].iter().fold(0.0, |s, v| s + v);
        if it.min_content > span_base {
            distribute_extra(specs, base, start, span, it.min_content - span_base, false);
        }
        for k in start..start + span {
            if lim[k] == INF {
                lim[k] = base[k];
            }
        }
        let span_lim: f64 = lim[start..start + span].iter().fold(0.0, |s, v| s + v);
        if it.max_content > span_lim {
            distribute_extra(specs, lim, start, span, it.max_content - span_lim, true);
        }
    }
}

fn sum(xs: &[f64]) -> f64 {
    xs.iter().fold(0.0, |s, x| s + x)
}

/// The track sizes of one axis (CSS Grid §11, simplified): the intrinsic
/// sizes span by span, then the free space in equal parts, then the flex
/// tracks. `gap` is the total of the gaps.
fn resolve_track_sizes(
    specs: &[TrackSpec],
    items: &[TrackItem],
    available: f64,
    gap: f64,
) -> Vec<f64> {
    let mut base: Vec<f64> = specs.iter().map(|s| s.base_floor).collect();
    let mut lim: Vec<f64> = specs
        .iter()
        .map(|s| {
            s.max_fixed
                .filter(|&v| v >= 0.0)
                .map_or(INF, |v| v.max(s.base_floor))
        })
        .collect();
    let max_span = items.iter().fold(1, |m, it| m.max(it.span));
    for span in 1..=max_span {
        resolve_intrinsic_for_span(specs, &mut base, &mut lim, items, span);
    }
    for (l, b) in lim.iter_mut().zip(&base) {
        if *l < *b || *l == INF {
            *l = *b;
        }
    }
    // The free space goes to the tracks below their limit, in equal parts.
    let mut free = available - gap - sum(&base);
    while free > 0.0001 {
        let receivers: Vec<usize> = (0..specs.len())
            .filter(|&i| !specs[i].is_flex && base[i] < lim[i])
            .collect();
        if receivers.is_empty() {
            break;
        }
        let share = free / receivers.len() as f64;
        let mut distributed = 0.0;
        for i in receivers {
            let grow = if base[i] + share > lim[i] {
                lim[i] - base[i]
            } else {
                share
            };
            base[i] += grow;
            distributed += grow;
        }
        if distributed <= 0.0001 {
            break;
        }
        free -= distributed;
    }
    if specs.iter().any(|s| s.is_flex) {
        // The size of 1fr: the space that the other tracks leave, by the
        // sum of the factors (each 1 at least); not below what a flex
        // track has.
        let mut leftover = available - gap;
        let mut sum_fr = 0.0;
        for (s, b) in specs.iter().zip(&base) {
            if s.is_flex {
                sum_fr += s.fr.max(1.0);
            } else {
                leftover -= b;
            }
        }
        let mut fr_unit = leftover.max(0.0) / sum_fr.max(1.0);
        for (s, b) in specs.iter().zip(&base) {
            if s.is_flex && s.fr > 0.0 {
                fr_unit = fr_unit.max(b / s.fr);
            }
        }
        for (s, b) in specs.iter().zip(&mut base) {
            if s.is_flex && fr_unit * s.fr > *b {
                *b = fr_unit * s.fr;
            }
        }
    }
    base
}

// ---- Placement ----

/// The tracks of an item: start inclusive, end exclusive, from 0.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct GridArea {
    col_start: i64,
    col_end: i64,
    row_start: i64,
    row_end: i64,
}

impl GridArea {
    fn col_span(&self) -> i64 {
        self.col_end - self.col_start
    }

    fn row_span(&self) -> i64 {
        self.row_end - self.row_start
    }

    fn normalize(&mut self) {
        self.col_start = self.col_start.max(0);
        self.row_start = self.row_start.max(0);
        self.col_end = self.col_end.max(self.col_start + 1);
        self.row_end = self.row_end.max(self.row_start + 1);
    }

    /// An area from positions on the flow axis and the cross axis.
    fn band(
        column_flow: bool,
        flow_pos: i64,
        flow_span: i64,
        cross_pos: i64,
        cross_span: i64,
    ) -> GridArea {
        if column_flow {
            GridArea {
                col_start: cross_pos,
                col_end: cross_pos + cross_span,
                row_start: flow_pos,
                row_end: flow_pos + flow_span,
            }
        } else {
            GridArea {
                col_start: flow_pos,
                col_end: flow_pos + flow_span,
                row_start: cross_pos,
                row_end: cross_pos + cross_span,
            }
        }
    }
}

#[derive(Default)]
struct Occupancy {
    cells: HashSet<(i64, i64)>,
    max_row: i64,
    max_col: i64,
}

impl Occupancy {
    fn fill(&mut self, a: GridArea) {
        for r in a.row_start..a.row_end {
            for c in a.col_start..a.col_end {
                self.cells.insert((r, c));
            }
        }
        self.max_row = self.max_row.max(a.row_end);
        self.max_col = self.max_col.max(a.col_end);
    }

    fn free(&self, a: GridArea) -> bool {
        (a.row_start..a.row_end)
            .all(|r| (a.col_start..a.col_end).all(|c| !self.cells.contains(&(r, c))))
    }
}

/// The track index of a line number from the first line of the explicit
/// grid; a negative number counts from the end of the explicit grid. An
/// index below 0 is a line of an implicit track before the explicit grid.
fn line_index(n: i64, explicit: i64) -> i64 {
    if n > 0 {
        n - 1
    } else {
        explicit + 1 + n
    }
}

/// The tracks of one axis, if a line number gives them.
fn resolve_axis(start: &GridLine, end: &GridLine, explicit: i64) -> Option<(i64, i64)> {
    use LineKind::{Num, Span};
    Some(match (start.kind, end.kind) {
        (Num, Num) => {
            let (a, b) = (line_index(start.n, explicit), line_index(end.n, explicit));
            let (lo, hi) = (a.min(b), a.max(b));
            (lo, hi.max(lo + 1))
        }
        (Num, Span) => {
            let lo = line_index(start.n, explicit);
            (lo, lo + end.n.max(1))
        }
        (Span, Num) => {
            let (hi, n) = (line_index(end.n, explicit), start.n.max(1));
            (hi - n, hi)
        }
        (Num, _) => {
            let lo = line_index(start.n, explicit);
            (lo, lo + 1)
        }
        (_, Num) => {
            let hi = line_index(end.n, explicit);
            (hi - 1, hi)
        }
        _ => return None,
    })
}

fn axis_span(start: &GridLine, end: &GridLine) -> i64 {
    if start.kind == LineKind::Span && start.n > 0 {
        return start.n;
    }
    if end.kind == LineKind::Span && end.n > 0 {
        return end.n;
    }
    if start.kind == LineKind::Num && end.kind == LineKind::Num {
        return (end.n - start.n).abs().max(1);
    }
    1
}

/// The start track that a line number fixes on one axis, from the first
/// line of the explicit grid; `None` for none.
fn locked_line(start: &GridLine, end: &GridLine, explicit: i64) -> Option<i64> {
    if start.kind == LineKind::Num {
        return Some(line_index(start.n, explicit));
    }
    if end.kind == LineKind::Num {
        return Some(line_index(end.n, explicit) - axis_span(start, end));
    }
    None
}

/// The lines (start, end) of one axis of an absolutely positioned child
/// whose containing block is the grid (CSS Grid 2 §9.1); `None` is `auto`,
/// the padding edge. A line that is not in the grid of `total` tracks,
/// also by a span, is `auto`, and so is a span from an `auto` line. As
/// for an item (§8.3.1), lines in the wrong order change places, and an
/// end line equal to the start line is removed. `origin` is the index of
/// the first line of the explicit grid.
fn abs_lines(
    start: &GridLine,
    end: &GridLine,
    (explicit, origin): (i64, i64),
    total: i64,
) -> (Option<i64>, Option<i64>) {
    let num = |l: &GridLine| (l.kind == LineKind::Num).then(|| origin + line_index(l.n, explicit));
    let span = |l: &GridLine| (l.kind == LineKind::Span).then(|| l.n.max(1));
    let (mut s, mut e) = (num(start), num(end));
    match (s, e, span(start), span(end)) {
        (Some(a), Some(b), ..) if a == b => e = None,
        (Some(a), Some(b), ..) if a > b => (s, e) = (e, s),
        (Some(a), None, _, Some(n)) => e = Some(a + n),
        (None, Some(b), Some(n), _) => s = Some(b - n),
        _ => {}
    }
    let exists = |v: &i64| (0..=total).contains(v);
    (s.filter(exists), e.filter(exists))
}

/// The edges of the lines (start, end) of an axis whose tracks are at
/// `pos` with the sizes `sizes`, from the content edge. A line between two
/// tracks is the edge of the track in the area, not of the gap.
fn area_edges(
    pos: &[f64],
    sizes: &[f64],
    lines: (Option<i64>, Option<i64>),
) -> (Option<f64>, Option<f64>) {
    let n = sizes.len();
    let end_of = |i: usize| pos[i] + sizes[i];
    let start = lines.0.filter(|_| n > 0).map(|l| {
        let l = l as usize;
        if l < n {
            pos[l]
        } else {
            end_of(n - 1)
        }
    });
    let end = lines.1.filter(|_| n > 0).map(|l| {
        let l = l as usize;
        if l > 0 {
            end_of(l - 1)
        } else {
            pos[0]
        }
    });
    (start, end)
}

/// The placement with each named line that names an area of
/// `grid-template-areas` as its line number (CSS Grid 2 §8.3: an area
/// `main` gives the implicit lines `main-start` and `main-end`, and a start
/// line `main` is `main-start`, an end line `main-end`). A name of no area
/// is `auto`: the explicit lines have no names here.
fn area_lines(p: &GridPlacement, areas: &GridAreas) -> GridPlacement {
    let line = |l: &GridLine, edge: fn(&omnidoc_css::GridRect) -> i64| {
        if l.kind != LineKind::Name {
            return l.clone();
        }
        match areas.named.get(&l.name) {
            Some(r) => GridLine {
                kind: LineKind::Num,
                n: edge(r),
                name: String::new(),
            },
            None => GridLine::default(),
        }
    };
    GridPlacement {
        col_start: line(&p.col_start, |r| r.col_start),
        col_end: line(&p.col_end, |r| r.col_end + 1),
        row_start: line(&p.row_start, |r| r.row_start),
        row_end: line(&p.row_end, |r| r.row_end + 1),
    }
}

struct Placer {
    explicit_cols: i64,
    explicit_rows: i64,
    /// The index of the first line of the explicit grid, (col, row): the
    /// number of implicit tracks before it.
    origin: (i64, i64),
    column_flow: bool,
    dense: bool,
    cols: i64,
    rows: i64,
    /// The cursor of the auto placement: (col, row).
    cursor: (i64, i64),
    occupancy: Occupancy,
}

impl Placer {
    fn grow(&mut self, a: GridArea) {
        self.cols = self.cols.max(a.col_end);
        self.rows = self.rows.max(a.row_end);
    }

    /// The area of an item that line numbers on both axes place.
    fn resolve_definite(&self, p: &GridPlacement) -> Option<GridArea> {
        let (col_start, col_end) = resolve_axis(&p.col_start, &p.col_end, self.explicit_cols)?;
        let (row_start, row_end) = resolve_axis(&p.row_start, &p.row_end, self.explicit_rows)?;
        let (oc, or) = self.origin;
        let mut a = GridArea {
            col_start: col_start + oc,
            col_end: col_end + oc,
            row_start: row_start + or,
            row_end: row_end + or,
        };
        a.normalize();
        Some(a)
    }

    /// Finds the first free area for an item, from the cursor, in the flow
    /// direction (CSS Grid §8.5).
    fn auto_place(&mut self, p: &GridPlacement) -> GridArea {
        let (col_span, row_span) = (
            axis_span(&p.col_start, &p.col_end),
            axis_span(&p.row_start, &p.row_end),
        );
        let (oc, or) = self.origin;
        let col_locked = locked_line(&p.col_start, &p.col_end, self.explicit_cols).map(|l| l + oc);
        let row_locked = locked_line(&p.row_start, &p.row_end, self.explicit_rows).map(|l| l + or);
        let column_flow = self.column_flow;
        let (flow_span, cross_span, mut flow_extent, cross_locked, flow_locked) = if column_flow {
            (
                row_span.max(1),
                col_span.max(1),
                self.rows,
                col_locked,
                row_locked,
            )
        } else {
            (
                col_span.max(1),
                row_span.max(1),
                self.cols,
                row_locked,
                col_locked,
            )
        };
        flow_extent = flow_extent.max(flow_span);
        let (mut flow_pos, mut cross_pos) = if column_flow {
            (self.cursor.1, self.cursor.0)
        } else {
            self.cursor
        };
        if self.dense {
            (flow_pos, cross_pos) = (0, 0);
        }
        if let Some(locked) = cross_locked {
            (cross_pos, flow_pos) = (locked, 0);
        }
        let flow_axis_locked = cross_locked.is_none() && flow_locked.is_some();
        if let Some(locked) = flow_locked.filter(|_| flow_axis_locked) {
            flow_pos = locked;
            flow_extent = flow_extent.max(flow_pos + flow_span);
        }
        let max_occupied = if column_flow {
            self.occupancy.max_col
        } else {
            self.occupancy.max_row
        };
        let cross_bound = max_occupied + cross_span + flow_extent + 2;
        while cross_pos <= cross_bound {
            if !flow_axis_locked && flow_pos + flow_span > flow_extent {
                if cross_locked.is_some() {
                    flow_extent = flow_pos + flow_span;
                } else {
                    flow_pos = 0;
                    cross_pos += 1;
                    continue;
                }
            }
            let area = GridArea::band(column_flow, flow_pos, flow_span, cross_pos, cross_span);
            if self.occupancy.free(area) {
                self.grow(area);
                if !self.dense {
                    let (flow_end, cross) = (flow_pos + flow_span, cross_pos);
                    self.cursor = if column_flow {
                        (cross, flow_end)
                    } else {
                        (flow_end, cross)
                    };
                }
                return area;
            }
            if flow_axis_locked {
                cross_pos += 1;
            } else {
                flow_pos += 1;
            }
        }
        let mut area = GridArea::band(column_flow, flow_pos, flow_span, cross_pos, cross_span);
        area.normalize();
        self.grow(area);
        area
    }
}

/// The placement of the items of a grid.
struct Placement {
    areas: Vec<GridArea>,
    /// The number of tracks of the grid, (col, row).
    size: (i64, i64),
    /// The number of implicit tracks before the explicit grid, (col, row).
    origin: (i64, i64),
}

/// Places each item: first the items with a definite position, then the
/// others in order. A line before the explicit grid makes implicit tracks
/// before it (CSS Grid 2 §7.5).
fn place_items(
    placements: &[&GridPlacement],
    explicit_cols: i64,
    explicit_rows: i64,
    areas: &GridAreas,
    flow: &str,
) -> Placement {
    let placements: Vec<GridPlacement> = placements.iter().map(|p| area_lines(p, areas)).collect();
    let before = |lines: &dyn Fn(&GridPlacement) -> Option<(i64, i64)>| {
        placements
            .iter()
            .filter_map(lines)
            .map(|(start, _)| -start)
            .fold(0, i64::max)
    };
    let origin = (
        before(&|p| resolve_axis(&p.col_start, &p.col_end, explicit_cols)),
        before(&|p| resolve_axis(&p.row_start, &p.row_end, explicit_rows)),
    );
    let mut placer = Placer {
        explicit_cols,
        explicit_rows,
        origin,
        column_flow: matches!(flow, "column" | "column dense"),
        dense: matches!(flow, "row dense" | "column dense"),
        cols: explicit_cols.max(0) + origin.0,
        rows: explicit_rows.max(0) + origin.1,
        cursor: (0, 0),
        occupancy: Occupancy::default(),
    };
    let mut out: Vec<Option<GridArea>> = placements
        .iter()
        .map(|p| placer.resolve_definite(p))
        .collect();
    for a in out.iter().flatten() {
        placer.grow(*a);
        placer.occupancy.fill(*a);
    }
    for (slot, p) in out.iter_mut().zip(&placements) {
        if slot.is_none() {
            let a = placer.auto_place(p);
            placer.occupancy.fill(a);
            *slot = Some(a);
        }
    }
    Placement {
        areas: out.into_iter().flatten().collect(),
        size: (placer.cols, placer.rows),
        origin,
    }
}

// ---- Layout ----

/// The explicit tracks, and the implicit tracks up to `n`: the implicit
/// tracks take the sizes of the `grid-auto-*` list in turn, from its first
/// size (CSS Grid 2 §7.6), or `auto` for an empty list (rule
/// grid-auto-tracks-cycle). The `before` implicit tracks before the
/// explicit grid take the sizes of the list backwards, from its last size.
fn extend_implicit(
    explicit: Vec<TrackSize>,
    n: i64,
    before: i64,
    auto: &[TrackSize],
) -> Vec<TrackSize> {
    let auto_fn = SizingFn {
        kind: TrackKind::Auto,
        ..Default::default()
    };
    let default = [TrackSize {
        min: auto_fn,
        max: auto_fn,
    }];
    let list = if auto.is_empty() { &default[..] } else { auto };
    let before = before.max(0) as usize;
    let n = (n.max(0) as usize).max(before + explicit.len());
    let after = n - before - explicit.len();
    // The track `k` places before the explicit grid takes the size `k`
    // places from the end of the list.
    let mut tracks: Vec<TrackSize> = (1..=before)
        .rev()
        .map(|k| list[list.len() - 1 - (k - 1) % list.len()])
        .collect();
    tracks.extend(explicit);
    tracks.extend((0..after).map(|i| list[i % list.len()]));
    tracks
}

/// The size of the tracks from `start`, with the gaps between them.
fn span_size(sizes: &[f64], start: i64, span: i64, gap: f64) -> f64 {
    let range = (start.max(0) as usize).min(sizes.len())
        ..((start + span.max(1)).max(0) as usize).min(sizes.len());
    let count = range.len();
    sum(&sizes[range])
        + if count > 1 {
            gap * (count as f64 - 1.0)
        } else {
            0.0
        }
}

fn track_positions(sizes: &[f64], gap: f64, lead: f64, between: f64) -> Vec<f64> {
    let mut acc = lead;
    let position = |size: &f64| {
        let at = acc;
        acc += size + gap + between;
        at
    };
    sizes.iter().map(position).collect()
}

/// `align-content` or `justify-content: stretch`: the leftover goes to
/// the tracks with a content max, in equal parts.
fn stretch_tracks(sizes: &mut [f64], specs: &[TrackSpec], leftover: f64) {
    let grows = |s: &TrackSpec| s.max_is_auto;
    let n = specs.iter().take(sizes.len()).filter(|s| grows(s)).count();
    if leftover <= 0.0 || n == 0 {
        return;
    }
    for (size, _) in sizes.iter_mut().zip(specs).filter(|(_, s)| grows(s)) {
        *size += leftover / n as f64;
    }
}

/// The self-alignment of a grid item: its own value, or with `auto` the
/// `*-items` of the container. `normal` is `stretch`, and `start` for a
/// replaced box (an image or a form control: CSS Grid 2 §6.2, CSS Box
/// Alignment 3 §6.1).
fn resolve_grid_align<'s>(container: &'s str, own: &'s str, item: &BoxNode) -> &'s str {
    let unset = |a: &str| matches!(a, "" | "auto" | "normal");
    let a = if unset(own) { container } else { own };
    match a {
        _ if unset(a) && item.kind == BoxKind::Replaced => "start",
        _ if unset(a) => "stretch",
        "flex-start" => "start",
        "flex-end" => "end",
        _ => a,
    }
}

fn auto_or_percent(l: Length) -> bool {
    matches!(l.unit, LengthUnit::Auto | LengthUnit::Percent)
}

impl<'a> Engine<'a> {
    pub(crate) fn layout_grid(
        &mut self,
        b: &'a BoxNode,
        content_w: f64,
        content_x: f64,
        auto_h: Option<HeightLimits>,
        flow: FlowCtx<'_, 'a>,
    ) -> Interior {
        let s = &*b.style;
        let fs = s.font_size_pt;
        let rtl = effective_direction(b) == "rtl";
        // The absolutely positioned children are not items (CSS Grid 2 §9,
        // rule grid-abspos-not-items): they are laid out after the flow in
        // their containing block.
        let FlowCtx {
            pos_ctx, pos_cb, ..
        } = flow;
        let mut items: Vec<&'a BoxNode> = b.children.iter().collect();
        // The children whose containing block is a grid area of this
        // container: (the index in the deferred list, the child).
        let mut in_areas: Vec<(usize, &'a BoxNode)> = Vec::new();
        items.retain(|it| {
            let cb = match it.position {
                PositionKind::Absolute => pos_cb,
                PositionKind::Fixed => PosCbOwner::PAGE,
                _ => return true,
            };
            let order = self.next_tree_order();
            if it.position == PositionKind::Absolute && cb.is_node(b) {
                in_areas.push((pos_ctx.deferred.len(), it));
            }
            let own_or_items = |own: &'a str, items: &'a str| {
                if matches!(own, "" | "auto") {
                    items
                } else {
                    own
                }
            };
            let mut d = DeferredAbs::new(it, cb, order);
            d.grid_align = Some(GridSelfAlign {
                justify: own_or_items(&it.style.justify_self, &s.justify_items),
                align: own_or_items(&it.style.align_self, &s.align_items),
                rtl,
                self_rtl: effective_direction(it) == "rtl",
                grid: b,
                grid_frag: None,
            });
            pos_ctx.deferred.push(d);
            false
        });
        // The content height of the container, if it is definite; 0 if not:
        // the containing block height of the items, `cb_height`, which
        // `layout_block` sets from the `height` after `box-sizing` and
        // `min-height`/`max-height`.
        let row_avail = self.cb_height.unwrap_or(0.0).max(0.0);
        // A percentage gap is of the content box (CSS Box Alignment 3
        // §8.1); of 0 if its height is not definite.
        let col_gap = len_or_zero(s.column_gap, fs, content_w).max(0.0);
        let row_gap = len_or_zero(s.row_gap, fs, row_avail).max(0.0);
        let col_tracks = s.grid_template_columns.expand_gap(content_w, col_gap);
        let row_tracks = s.grid_template_rows.expand_gap(row_avail, row_gap);
        let placements: Vec<&GridPlacement> =
            items.iter().map(|it| &it.style.grid_placement).collect();
        let (explicit_cols, explicit_rows) = (col_tracks.len() as i64, row_tracks.len() as i64);
        let Placement {
            areas,
            size: (n_cols, n_rows),
            origin: (col_origin, row_origin),
        } = place_items(
            &placements,
            explicit_cols,
            explicit_rows,
            &s.grid_template_areas,
            &s.grid_auto_flow,
        );
        let col_tracks = extend_implicit(col_tracks, n_cols, col_origin, &s.grid_auto_columns);
        let row_tracks = extend_implicit(row_tracks, n_rows, row_origin, &s.grid_auto_rows);
        let col_total_gap = col_gap * (n_cols - 1).max(0) as f64;
        let row_total_gap = row_gap * (n_rows - 1).max(0) as f64;

        // The columns, from the widths of the margin boxes of the items at
        // their content widths (CSS Grid 2 §12.3); a percentage margin or
        // padding is 0 here.
        let col_specs = track_specs(&col_tracks, content_w, fs);
        let col_items: Vec<TrackItem> = items
            .iter()
            .zip(&areas)
            .map(|(it, a)| {
                let ed = used_edges(it, 0.0);
                let outer = |content: f64| content + ed.insets_x() + ed.ml + ed.mr;
                TrackItem {
                    start: a.col_start,
                    span: a.col_span(),
                    min_content: outer(self.measure_min_content(it)),
                    max_content: outer(self.measure_max_content(it)),
                }
            })
            .collect();
        let mut col_sizes = resolve_track_sizes(&col_specs, &col_items, content_w, col_total_gap);
        // An inline grid with an `auto` width shrinks to its columns (CSS
        // Grid 2 §5.2), so there is no free space for them to stretch into.
        let content_w = if b.display == DisplayKind::InlineGrid && is_auto(s.width) {
            content_w.min(sum(&col_sizes) + col_total_gap)
        } else {
            content_w
        };
        // The space that the tracks do not use, for the content alignment.
        let col_left = |sizes: &[f64]| (content_w - sum(sizes) - col_total_gap).max(0.0);
        // `normal` is `stretch` in a grid (CSS Box Alignment 3 §5.1). The
        // `auto` columns stretch at the end of the column sizing, before
        // the rows are sized from the items at their widths (CSS Grid 2
        // §12.1, §12.8).
        let stretches = |v: &str| matches!(v, "normal" | "stretch");
        if stretches(&s.justify_content) {
            let leftover = col_left(&col_sizes);
            stretch_tracks(&mut col_sizes, &col_specs, leftover);
        }
        let item_w: Vec<f64> = areas
            .iter()
            .map(|a| span_size(&col_sizes, a.col_start, a.col_span(), col_gap))
            .collect();

        // The rows, from the heights of the items at their widths. The
        // containing block of an item is its grid area, whose height is not
        // known yet: a percentage height is `auto` here.
        let mut frags: Vec<FragId> = self.with_cb_height(None, |e| {
            items
                .iter()
                .zip(&item_w)
                .map(|(it, w)| e.layout_item_block(it, *w, None))
                .collect()
        });
        let row_specs = track_specs(&row_tracks, row_avail, fs);
        let row_items: Vec<TrackItem> = areas
            .iter()
            .zip(&frags)
            .zip(items.iter().zip(&item_w))
            .map(|((a, f), (it, w))| {
                let ed = used_edges(it, *w);
                let h = self.frags.0[*f].h + ed.mt + ed.mb;
                TrackItem {
                    start: a.row_start,
                    span: a.row_span(),
                    min_content: h,
                    max_content: h,
                }
            })
            .collect();
        let row_avail_for_size = if row_avail > 0.0 {
            row_avail
        } else {
            // The content of the rows: the tallest item with no span in
            // each row.
            let mut per = vec![0.0f64; n_rows.max(0) as usize];
            for it in row_items
                .iter()
                .filter(|it| it.span == 1 && it.start >= 0 && it.start < n_rows)
            {
                per[it.start as usize] = per[it.start as usize].max(it.max_content);
            }
            if n_rows < 1 {
                0.0
            } else {
                sum(&per)
                    + if n_rows > 1 {
                        row_gap * (n_rows - 1) as f64
                    } else {
                        0.0
                    }
            }
        };
        let mut row_sizes =
            resolve_track_sizes(&row_specs, &row_items, row_avail_for_size, row_total_gap);

        let row_left = |sizes: &[f64]| {
            if row_avail > 0.0 {
                (row_avail - sum(sizes) - row_total_gap).max(0.0)
            } else {
                0.0
            }
        };
        if stretches(&s.align_content) && row_avail > 0.0 {
            let leftover = row_left(&row_sizes);
            stretch_tracks(&mut row_sizes, &row_specs, leftover);
        }
        let (col_lead, col_between) = content_offsets(
            &s.justify_content,
            col_left(&col_sizes),
            n_cols.max(0) as usize,
        );
        let (row_lead, row_between) = content_offsets(
            &s.align_content,
            row_left(&row_sizes),
            n_rows.max(0) as usize,
        );
        // CSS Box Alignment 3 §8.1: a percentage gap against a height that
        // is not definite is 0 for the size of the grid, then is of the
        // height that the grid gets.
        let zero_gap_height = (self.cb_height.is_none() && s.row_gap.unit == LengthUnit::Percent)
            .then(|| sum(&row_sizes));
        let row_gap = match zero_gap_height {
            Some(h) => {
                let used = auto_h.map_or(h, |l| l.clamp(h));
                len_or_zero(s.row_gap, fs, used).max(0.0)
            }
            None => row_gap,
        };
        let mut col_pos = track_positions(&col_sizes, col_gap, col_lead, col_between);
        let row_pos = track_positions(&row_sizes, row_gap, row_lead, row_between);
        for &(d, it) in &in_areas {
            let p = area_lines(&it.style.grid_placement, &s.grid_template_areas);
            let cols = abs_lines(
                &p.col_start,
                &p.col_end,
                (explicit_cols, col_origin),
                n_cols,
            );
            let rows = abs_lines(
                &p.row_start,
                &p.row_end,
                (explicit_rows, row_origin),
                n_rows,
            );
            let (mut left, mut right) = area_edges(&col_pos, &col_sizes, cols);
            if rtl {
                let mirror = |v: Option<f64>| v.map(|v| content_w - v);
                (left, right) = (mirror(right), mirror(left));
            }
            let (top, bottom) = area_edges(&row_pos, &row_sizes, rows);
            pos_ctx.deferred[d].area = GridAreaCb([left, top, right, bottom]);
        }
        if rtl {
            for (pos, size) in col_pos.iter_mut().zip(&col_sizes) {
                *pos = content_w - *pos - size;
            }
        }

        for (i, it) in items.iter().enumerate() {
            let a = areas[i];
            let (cs, rs) = (a.col_start as usize, a.row_start as usize);
            let area_top = row_pos[rs];
            let aw = span_size(&col_sizes, a.col_start, a.col_span(), col_gap);
            let ah = span_size(&row_sizes, a.row_start, a.row_span(), row_gap);
            let area_left = if rtl {
                col_pos[cs] + col_sizes[cs] - aw + content_x
            } else {
                col_pos[cs] + content_x
            };
            let ji = resolve_grid_align(&s.justify_items, &it.style.justify_self, it);
            let ai = resolve_grid_align(&s.align_items, &it.style.align_self, it);
            let auto_width = auto_or_percent(it.style.width);
            // The grid area is the containing block of the item: a
            // percentage height is of its height.
            let in_area = |e: &mut Self, w: f64| {
                e.with_cb_height(Some(ah), |e| e.layout_item_block(it, w, None))
            };
            let percent_height = it.style.height.unit == LengthUnit::Percent;
            // The margins are in the grid area (CSS Grid 2 §6.2); a
            // percentage margin is of the width of the area. An `auto`
            // margin takes the free space, and the item does not stretch on
            // its axis (§11.2).
            let ed = used_edges(it, aw);
            let st = &it.style;
            let (auto_l, auto_r) = (is_auto(st.margin_left), is_auto(st.margin_right));
            let (auto_t, auto_b) = (is_auto(st.margin_top), is_auto(st.margin_bottom));
            let ji = if (auto_l || auto_r) && ji == "stretch" {
                "start"
            } else {
                ji
            };
            let ai = if (auto_t || auto_b) && ai == "stretch" {
                "start"
            } else {
                ai
            };
            let (avail_w, avail_h) = (aw - ed.ml - ed.mr, ah - ed.mt - ed.mb);
            let mut laid_out_again = false;
            if ji != "stretch" && auto_width {
                // An item that is not stretched has its fit-content width;
                // its block layout gets a containing block of that width
                // with its margins.
                let insets = ed.insets_x();
                let (min_c, max_c) = (self.measure_min_content(it), self.measure_max_content(it));
                let fit = max_c.min((avail_w - insets).max(min_c)) + insets;
                frags[i] = in_area(self, fit + ed.ml + ed.mr);
                laid_out_again = true;
            }
            // The block layout of the item at the width of its area gives
            // the stretched width, in the limits of min-width and max-width.
            let used_w = self.frags.0[frags[i]].w;
            let free_w = avail_w - used_w;
            let item_rtl = effective_direction(it) == "rtl";
            let x = area_left
                + ed.ml
                + match (auto_l, auto_r) {
                    (true, true) => free_w.max(0.0) / 2.0,
                    (true, false) => free_w.max(0.0),
                    (false, true) => 0.0,
                    _ => self_align_offset(ji, free_w, rtl, item_rtl),
                };
            if percent_height && !laid_out_again {
                frags[i] = in_area(self, aw);
                laid_out_again = true;
            }
            let mut used_h = self.frags.0[frags[i]].h;
            if ai == "stretch" && is_auto(it.style.height) {
                if !laid_out_again {
                    frags[i] = in_area(self, aw);
                }
                let limits = HeightLimits::of(it, Some(ah), &ed);
                used_h = limits.clamp(avail_h - ed.insets_y()) + ed.insets_y();
            }
            let free_h = avail_h - used_h;
            let y = area_top
                + ed.mt
                + match (auto_t, auto_b) {
                    (true, true) => free_h.max(0.0) / 2.0,
                    (true, false) => free_h.max(0.0),
                    (false, true) => 0.0,
                    _ => self_align_offset(ai, free_h, false, false),
                };
            let (fx, fy) = (self.frags.0[frags[i]].x, self.frags.0[frags[i]].y);
            self.frags.translate(frags[i], x - fx, y - fy);
            let f = &mut self.frags.0[frags[i]];
            (f.w, f.h, f.is_bfc) = (used_w, used_h, true);
        }

        // Baseline alignment for each row; a row that grows moves the rows
        // below it.
        let mut row_order: Vec<i64> = areas.iter().map(|a| a.row_start).collect();
        row_order.sort_unstable();
        row_order.dedup();
        let mut row_shift = 0.0;
        for row in row_order {
            let in_row = || (0..items.len()).filter(|&i| areas[i].row_start == row);
            if row_shift > 0.0 {
                for i in in_row() {
                    self.frags.translate(frags[i], 0.0, row_shift);
                }
            }
            let group: Vec<(FragId, bool)> = in_row()
                .map(|i| {
                    (
                        frags[i],
                        resolve_grid_align(&s.align_items, &items[i].style.align_self, items[i])
                            == "baseline",
                    )
                })
                .collect();
            row_shift += self.align_baseline_group(&group);
        }
        // The gaps of the second pass overflow the grid.
        let content_height = match zero_gap_height {
            Some(h) => h + row_shift,
            None => row_pos.last().map_or(0.0, |last| {
                last + row_sizes[row_sizes.len() - 1] + row_shift
            }),
        };
        let intrinsic_width = if b.display == DisplayKind::InlineGrid {
            sum(&col_sizes) + col_total_gap
        } else {
            0.0
        };
        Interior {
            children: frags,
            content_height,
            intrinsic_width,
            ..Default::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(kind: LineKind, n: i64) -> GridLine {
        GridLine {
            kind,
            n,
            ..Default::default()
        }
    }

    #[test]
    fn axes() {
        let (num, span, auto) = (LineKind::Num, LineKind::Span, LineKind::Auto);
        assert_eq!(resolve_axis(&line(num, 2), &line(num, 4), 3), Some((1, 3)));
        assert_eq!(resolve_axis(&line(num, 4), &line(num, 2), 3), Some((1, 3)));
        assert_eq!(resolve_axis(&line(num, 2), &line(span, 3), 3), Some((1, 4)));
        // Rule `css-grid-implicit-before`: a span back from line 2 goes
        // into an implicit track before the explicit grid.
        assert_eq!(
            resolve_axis(&line(span, 2), &line(num, 2), 3),
            Some((-1, 1))
        );
        assert_eq!(
            resolve_axis(&line(num, -1), &line(auto, 0), 3),
            Some((3, 4))
        );
        assert_eq!(resolve_axis(&line(auto, 0), &line(span, 2), 3), None);
        assert_eq!(line_index(-4, 3), 0);
        assert_eq!(line_index(-6, 3), -2);
    }

    // Rule `css-grid-implicit-before`: CSS Grid 2 §7.5, §8.3: a line before
    // the explicit grid makes implicit tracks before it, and the other
    // items move with the explicit grid.
    #[test]
    fn lines_before_the_explicit_grid_make_tracks() {
        let (num, span) = (LineKind::Num, LineKind::Span);
        let before = GridPlacement {
            col_start: line(num, -3),
            col_end: line(span, 4),
            ..Default::default()
        };
        let first = GridPlacement {
            col_start: line(num, 1),
            row_start: line(num, 1),
            ..Default::default()
        };
        let auto = GridPlacement::default();
        let areas = GridAreas::default();
        let placed = place_items(&[&before, &first, &auto], 0, 0, &areas, "row");
        let at = |a: &GridArea| (a.col_start, a.col_end, a.row_start);
        assert_eq!(
            placed.areas.iter().map(at).collect::<Vec<_>>(),
            [(0, 4, 1), (2, 3, 0), (0, 1, 2)]
        );
        assert_eq!((placed.size, placed.origin), ((4, 3), (2, 0)));
        assert_eq!(
            abs_lines(&line(num, -2), &line(span, 2), (0, 2), 4),
            (Some(1), Some(3))
        );
    }

    #[test]
    fn auto_placement() {
        let auto = GridPlacement::default();
        let wide = GridPlacement {
            col_end: line(LineKind::Span, 2),
            ..Default::default()
        };
        let areas = GridAreas::default();
        let placed = place_items(&[&auto, &wide, &wide, &auto], 3, 0, &areas, "row");
        let at = |a: &GridArea| (a.col_start, a.col_end, a.row_start);
        assert_eq!(
            placed.areas.iter().map(at).collect::<Vec<_>>(),
            [(0, 1, 0), (1, 3, 0), (0, 2, 1), (2, 3, 1)]
        );
        assert_eq!(placed.size, (3, 2));
    }

    #[test]
    fn track_sizes() {
        let px = |v: f64| TrackSpec {
            base_floor: v,
            max_fixed: Some(v),
            ..Default::default()
        };
        let fr = |v: f64| TrackSpec {
            max_fixed: None,
            is_flex: true,
            fr: v,
            min_is_content: true,
            ..Default::default()
        };
        assert_eq!(
            resolve_track_sizes(&[px(100.0), fr(1.0), fr(3.0)], &[], 500.0, 0.0),
            [100.0, 100.0, 300.0]
        );
        let auto = TrackSpec {
            max_fixed: None,
            min_is_content: true,
            max_is_content: true,
            ..Default::default()
        };
        let item = TrackItem {
            start: 0,
            span: 1,
            min_content: 40.0,
            max_content: 90.0,
        };
        assert_eq!(
            resolve_track_sizes(&[auto, px(50.0)], &[item], 120.0, 0.0),
            [70.0, 50.0]
        );
    }

    // CSS Grid 2 §7.6: the implicit tracks after the explicit grid take the
    // sizes of the `grid-auto-*` list in turn, from its first size.
    #[test]
    fn implicit_tracks_cycle_through_the_auto_list() {
        let px = |v: f64| {
            let f = SizingFn {
                kind: TrackKind::Length,
                len: Length {
                    value: v,
                    unit: LengthUnit::Px,
                },
                fr: 0.0,
            };
            TrackSize { min: f, max: f }
        };
        let sizes = |tracks: Vec<TrackSize>| -> Vec<f64> {
            tracks.iter().map(|t| t.min.len.value).collect()
        };
        let list = [px(10.0), px(20.0), px(30.0)];
        assert_eq!(
            sizes(extend_implicit(vec![px(1.0)], 6, 0, &list[..2])),
            [1.0, 10.0, 20.0, 10.0, 20.0, 10.0]
        );
        // The tracks before the explicit grid take the list backwards.
        assert_eq!(
            sizes(extend_implicit(vec![px(1.0)], 6, 4, &list)),
            [30.0, 10.0, 20.0, 30.0, 1.0, 10.0]
        );
        let auto = extend_implicit(Vec::new(), 2, 0, &[]);
        assert!(auto.iter().all(|t| t.min.kind == TrackKind::Auto));
    }
}
