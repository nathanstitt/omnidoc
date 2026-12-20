//! Splitting a fragment at a page break: blocks, tables, and flex and grid
//! containers.
//!
//! A part of a split fragment is a copy that shares the children of the
//! fragment (by index). Its own content
//! (lines, background layers) is its own.

use std::collections::{HashMap, HashSet, VecDeque};

use omnidoc_layout::{BorderItem, EdgeSide};

use crate::boxtree::{DisplayKind, FormattingContext};
use crate::engine::Engine;
use crate::fragment::{BorderEdge, FragId, Fragment, PositionedInfo};
use crate::geom::{used_edges, Edges};

/// The border facts of a table whose split visits only the rows of the
/// page (see `Engine::sorted_table`).
#[derive(Debug, Clone, Copy)]
pub(crate) struct SortedTable {
    /// The slack of its borders (see `border_slack`), without the copies
    /// of the header borders.
    slack: f64,
    /// The count of the copies of the header borders at the end of its
    /// borders: a repeated header puts them there.
    header_borders: usize,
}

/// The header of a table that a split repeats on its tail.
struct TableHeader {
    table_y: f64,
    /// The bottom of the header rows (`Fragment::header_bottom`).
    bottom: f64,
    /// The children of the table, or the first of them.
    children: VecDeque<FragId>,
    /// The borders of the table, or those of the first of its children.
    borders: Vec<BorderItem>,
    /// The children are in the order of their tops.
    sorted: bool,
}

/// Two vertical spans (top, bottom) overlap by more than half a pixel.
fn overlaps_on_y(band: (f64, f64), span: (f64, f64)) -> bool {
    span.0 < band.1 - 0.5 && span.1 > band.0 + 0.5
}

/// The bands of vertical spans, sorted by top: spans that `overlaps`
/// joins, also through other spans, are in one band.
///
/// The spans are sorted by top first, so a span can overlap only the band
/// that reaches lowest: one test for each span. (A search of all bands for
/// each span made a page split of a big table quadratic in its cells.) That
/// band is not always the last one: an empty span (a flex item of no
/// height) makes a band of its own that overlaps nothing.
fn y_bands(
    mut spans: Vec<(f64, f64)>,
    mut overlaps: impl FnMut((f64, f64), (f64, f64)) -> bool,
) -> Vec<(f64, f64)> {
    spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut bands = Bands::default();
    for span in spans {
        bands.add(span, &mut overlaps);
    }
    bands.bands
}

/// Bands of spans added in the order of their tops (see `y_bands`).
#[derive(Default)]
struct Bands {
    bands: Vec<(f64, f64)>,
    /// The index of the band with the largest bottom (none while `bands` is
    /// empty). A span that joins it keeps it the lowest.
    lowest: usize,
}

impl Bands {
    fn add(&mut self, span: (f64, f64), overlaps: impl FnOnce((f64, f64), (f64, f64)) -> bool) {
        match self.bands.get_mut(self.lowest) {
            Some(band) if overlaps(*band, span) => {
                *band = (band.0.min(span.0), band.1.max(span.1));
            }
            _ => {
                if self
                    .bands
                    .get(self.lowest)
                    .is_none_or(|band| span.1 > band.1)
                {
                    self.lowest = self.bands.len();
                }
                self.bands.push(span);
            }
        }
    }
}

/// The bands of the first spans, sorted by top, up to the first band that
/// ends below `page_bottom`, and the count of the spans that make them. The
/// spans after them start below all of these bands, so they do not change
/// them: the bands are those of `y_bands` with `overlaps_on_y`.
fn leading_y_bands(
    spans: impl Iterator<Item = (f64, f64)>,
    page_bottom: f64,
) -> (Vec<(f64, f64)>, usize) {
    let mut bands = Bands::default();
    let mut bottom = f64::NEG_INFINITY;
    let mut scanned = 0;
    for span in spans {
        if bottom > page_bottom + 0.5 && span.0 >= bottom - 0.5 {
            return (bands.bands, scanned);
        }
        scanned += 1;
        bands.add(span, overlaps_on_y);
        bottom = bottom.max(span.1);
    }
    (bands.bands, scanned)
}

/// The result of a split: `head` stays on the page, `tail` goes to the
/// next. With no `tail` the block fits; with no `head` it moves whole.
#[derive(Debug, Default)]
pub(crate) struct SplitResult {
    pub head: Option<FragId>,
    pub tail: Option<FragId>,
    /// How far the top of the tail is above the split line: the height of
    /// the copy of a repeated table header (see `repeat_header`), or 0.
    pub lifted: f64,
}

impl SplitResult {
    fn fits(id: FragId) -> SplitResult {
        SplitResult {
            head: Some(id),
            ..Default::default()
        }
    }

    fn moves(id: FragId) -> SplitResult {
        SplitResult {
            tail: Some(id),
            ..Default::default()
        }
    }

    pub(crate) fn parts(&self) -> Option<(FragId, FragId)> {
        self.head.zip(self.tail)
    }
}

pub(crate) fn is_forced_break(v: &str) -> bool {
    matches!(v, "page" | "always" | "left" | "right" | "recto" | "verso")
}

pub(crate) fn is_avoid_break(v: &str) -> bool {
    matches!(v, "avoid" | "avoid-page")
}

fn is_horizontal_strip(b: &BorderItem) -> bool {
    matches!(b.side, EdgeSide::Top | EdgeSide::Bottom)
}

/// The collapsed borders above and below a split.
fn split_collapsed_borders<'b>(
    strips: impl IntoIterator<Item = &'b BorderItem>,
    split_y: f64,
) -> (VecDeque<BorderItem>, VecDeque<BorderItem>) {
    let (mut head, mut tail) = (VecDeque::new(), VecDeque::new());
    for b in strips {
        if is_horizontal_strip(b) {
            let mid = b.y_pt + b.h_pt / 2.0;
            if mid <= split_y + 0.5 {
                head.push_back(b.clone());
            }
            if mid >= split_y - 0.5 {
                tail.push_back(b.clone());
            }
            continue;
        }
        if b.y_pt < split_y {
            head.push_back(BorderItem {
                h_pt: (b.y_pt + b.h_pt).min(split_y) - b.y_pt,
                ..b.clone()
            });
        }
        if b.y_pt + b.h_pt > split_y {
            let y = b.y_pt.max(split_y);
            tail.push_back(BorderItem {
                y_pt: y,
                h_pt: b.y_pt + b.h_pt - y,
                ..b.clone()
            });
        }
    }
    (head, tail)
}

/// The slack of a list of collapsed borders: the most that the top of a
/// border is above the top of a border before it. A table lists its
/// borders cell by cell, so the slack is about the width of a border; a
/// cell that spans to the last row puts a border of the table bottom early
/// in the list, and makes the slack large.
fn border_slack<'b>(strips: impl IntoIterator<Item = &'b BorderItem>) -> f64 {
    let (mut top, mut slack) = (f64::NEG_INFINITY, 0.0f64);
    for b in strips {
        slack = slack.max(top - b.y_pt);
        top = top.max(b.y_pt);
    }
    slack
}

/// Keeps the clip of a part in the part.
fn clamp_clip_to_fragment(f: &mut Fragment) {
    if !f.clips {
        return;
    }
    let (top, bottom) = (f.y, f.y + f.h);
    let c = &mut f.clip_rect;
    if c.y < top {
        c.h -= top - c.y;
        c.y = top;
    }
    if c.y + c.h > bottom {
        c.h -= c.y + c.h - bottom;
    }
    c.h = c.h.max(0.0);
}

impl<'a> Engine<'a> {
    pub(crate) fn fr(&self, id: FragId) -> &Fragment<'a> {
        &self.frags.0[id]
    }

    /// Counts `n` fragments or borders that a page split visits.
    pub(crate) fn split_visits(&self, n: usize) {
        self.split_work.set(self.split_work.get() + n);
    }

    fn in_flow(&self, id: FragId) -> bool {
        !self.fr(id).is_float && !self.fr(id).is_positioned
    }

    pub(crate) fn in_flow_children(&self, id: FragId) -> Vec<FragId> {
        self.fr(id)
            .children
            .iter()
            .copied()
            .filter(|c| self.in_flow(*c))
            .collect()
    }

    pub(crate) fn first_in_flow_child(&self, id: FragId) -> Option<FragId> {
        self.fr(id)
            .children
            .iter()
            .copied()
            .find(|c| self.in_flow(*c))
    }

    pub(crate) fn last_in_flow_child(&self, id: FragId) -> Option<FragId> {
        self.fr(id)
            .children
            .iter()
            .rev()
            .copied()
            .find(|c| self.in_flow(*c))
    }

    pub(crate) fn break_before(&self, id: FragId) -> &'a str {
        self.fr(id)
            .node
            .map_or("", |b| b.style.break_before.as_str())
    }

    pub(crate) fn break_after(&self, id: FragId) -> &'a str {
        self.fr(id)
            .node
            .map_or("", |b| b.style.break_after.as_str())
    }

    fn display_is(&self, id: FragId, displays: &[DisplayKind]) -> bool {
        self.fr(id)
            .node
            .is_some_and(|b| displays.contains(&b.display))
    }

    /// Reports whether the fragment holds lines (an inline formatting
    /// context): its children are the atomic inlines of its lines, and it
    /// splits between its lines.
    fn is_line_box_container(&self, id: FragId) -> bool {
        self.fr(id)
            .node
            .is_some_and(|b| b.formatting == FormattingContext::Inline)
    }

    fn is_table(&self, id: FragId) -> bool {
        self.display_is(id, &[DisplayKind::Table])
    }

    fn is_flex_or_grid(&self, id: FragId) -> bool {
        self.display_is(id, &[DisplayKind::Flex, DisplayKind::Grid])
    }

    fn block_edges(&self, id: FragId) -> Edges {
        let f = self.fr(id);
        f.node.map_or(Edges::default(), |b| used_edges(b, f.w))
    }

    /// Reports whether a fragment can be split at a page break.
    pub(crate) fn line_splittable(&self, id: FragId) -> bool {
        let f = self.fr(id);
        if f.node
            .is_some_and(|b| is_avoid_break(&b.style.break_inside))
        {
            return false;
        }
        if self.is_line_box_container(id) {
            return f.lines.len() >= 2;
        }
        f.lines.len() >= 2
            || self.first_in_flow_child(id).is_some()
            || self.is_table(id)
            || self.is_flex_or_grid(id)
    }

    fn last_child_bottom<'l>(&self, list: impl IntoIterator<Item = &'l FragId>) -> f64 {
        list.into_iter()
            .filter(|c| self.in_flow(**c))
            .fold(0.0, |b, c| b.max(self.fr(*c).y + self.fr(*c).h))
    }

    fn first_child_top<'l>(&self, list: impl IntoIterator<Item = &'l FragId>) -> f64 {
        let tops = list
            .into_iter()
            .filter(|c| self.in_flow(**c))
            .map(|c| self.fr(*c).y);
        tops.fold(None, |top: Option<f64>, y| {
            Some(top.map_or(y, |t| t.min(y)))
        })
        .unwrap_or(0.0)
    }

    /// Gives the floats and positioned children of a split fragment to the
    /// part that they are in.
    fn distribute_out_of_flow(
        &self,
        parent: FragId,
        head: &mut Fragment<'a>,
        tail: &mut Fragment<'a>,
        split_y: f64,
    ) {
        for &c in self
            .fr(parent)
            .children
            .iter()
            .filter(|c| !self.in_flow(**c))
        {
            if self.fr(c).y + self.fr(c).h <= split_y + 0.5 {
                head.children.push_back(c);
            } else {
                tail.children.push_back(c);
            }
        }
    }

    /// Gives the floats of a split block formatting context root to the
    /// part that they are in: a float that ends at `page_bottom` or above
    /// to the head, the others to the tail. Each part grows to contain its
    /// floats (CSS 2.1 §10.6.7).
    fn distribute_floats(&mut self, parent: FragId, head: FragId, tail: FragId, page_bottom: f64) {
        let floats = self.fr(parent).floats.clone();
        if floats.is_empty() {
            return;
        }
        let (in_head, in_tail): (Vec<FragId>, Vec<FragId>) = floats
            .into_iter()
            .partition(|&f| self.fr(f).y + self.fr(f).h <= page_bottom + 0.5);
        let bottom = in_head
            .iter()
            .map(|&f| self.fr(f).y + self.fr(f).h)
            .fold(f64::NEG_INFINITY, f64::max);
        let top = in_tail
            .iter()
            .map(|&f| self.fr(f).y)
            .fold(f64::INFINITY, f64::min);
        let h = &mut self.frags.0[head];
        h.h = h.h.max(bottom - h.y);
        h.floats = in_head;
        let t = &mut self.frags.0[tail];
        if top < t.y {
            t.h += t.y - top;
            t.y = top;
        }
        t.floats = in_tail;
    }

    /// Splits a fragment so that its head ends at `page_bottom` or above.
    pub(crate) fn split_any_block_for_page(
        &mut self,
        b: FragId,
        page_bottom: f64,
        widows: i64,
        orphans: i64,
    ) -> SplitResult {
        let res = if self.is_table(b) {
            self.split_table_for_page(b, page_bottom)
        } else if self.is_flex_or_grid(b) {
            self.split_bands_for_page(b, page_bottom)
        } else if !self.is_line_box_container(b) && self.first_in_flow_child(b).is_some() {
            self.split_mixed_block(b, page_bottom, widows, orphans)
        } else {
            self.split_block_for_page(b, page_bottom, widows, orphans)
        };
        if let Some((head, tail)) = res.parts() {
            // A part has some of the subtree of the fragment.
            if self.no_forced_breaks.contains(&b) {
                self.no_forced_breaks.extend([head, tail]);
            }
            if self.no_spatial_filters.contains(&b) {
                self.no_spatial_filters.extend([head, tail]);
            }
            self.distribute_floats(b, head, tail, page_bottom);
            clamp_clip_to_fragment(&mut self.frags.0[head]);
            clamp_clip_to_fragment(&mut self.frags.0[tail]);
            self.split_parts.insert(b, (head, tail));
            self.distribute_positioned(b, head, tail);
        }
        res
    }

    /// The parts of a fragment after the page breaks split it, in order;
    /// the fragment itself if no break split it.
    pub(crate) fn split_leaves(&self, id: FragId) -> Vec<FragId> {
        match self.split_parts.get(&id) {
            Some(&(head, tail)) => {
                let mut leaves = self.split_leaves(head);
                leaves.extend(self.split_leaves(tail));
                leaves
            }
            None => vec![id],
        }
    }

    /// The fragments of the subtree of a fragment (by its children).
    fn subtree(&self, id: FragId) -> HashSet<FragId> {
        let mut seen = HashSet::new();
        let mut stack = vec![id];
        while let Some(f) = stack.pop() {
            if seen.insert(f) {
                stack.extend(&self.fr(f).children);
            }
        }
        seen
    }

    /// Gives the positioned fragments of a split stacking context to the
    /// part that has them: a fragment in the subtree of a part (a
    /// relatively positioned one, or a part of one that was split too), or
    /// else the part at its Y. Both parts start with the list of the whole
    /// fragment.
    fn distribute_positioned(&mut self, parent: FragId, head: FragId, tail: FragId) {
        let f = self.fr(parent);
        if f.positioned.is_empty() {
            return;
        }
        let entries: Vec<(FragId, PositionedInfo)> = f
            .positioned
            .iter()
            .enumerate()
            .map(|(i, &p)| (p, f.positioned_info.get(i).cloned().unwrap_or_default()))
            .collect();
        let (in_head, in_tail) = (self.subtree(head), self.subtree(tail));
        let tail_y = self.fr(tail).y;
        let (mut to_head, mut to_tail) = (Vec::new(), Vec::new());
        for (p, info) in entries {
            for leaf in self.split_leaves(p) {
                let head_has = in_head.contains(&leaf)
                    || (!in_tail.contains(&leaf) && self.fr(leaf).y < tail_y);
                let part = if head_has { &mut to_head } else { &mut to_tail };
                part.push((leaf, info.clone()));
            }
        }
        for (part, entries) in [(head, to_head), (tail, to_tail)] {
            let f = &mut self.frags.0[part];
            (f.positioned, f.positioned_info) = entries.into_iter().unzip();
        }
    }

    /// Splits a fragment at a forced break in it (`break-before: page` on
    /// a descendant), if there is one.
    pub(crate) fn split_at_forced_break(&mut self, b: FragId) -> Option<SplitResult> {
        if self.no_forced_breaks.contains(&b) {
            return None;
        }
        let (y, any) = self.mid_block_forced_break_y(b);
        if !any {
            // The parts of its splits are not searched again: the split of
            // each page of a long table would walk all of its rest.
            self.no_forced_breaks.insert(b);
        }
        let res = self.split_any_block_for_page(b, y? - 0.5, 0, 0);
        res.parts().is_some().then_some(res)
    }

    /// The Y of the first forced break in a fragment that is not at its
    /// top or bottom edge, and whether there is a forced break anywhere in
    /// its subtree.
    fn mid_block_forced_break_y(&self, b: FragId) -> (Option<f64>, bool) {
        let on_edge = |c: FragId, next: &dyn Fn(FragId) -> Option<FragId>| {
            let mut node = Some(b);
            while let Some(n) = node {
                if n == c {
                    return true;
                }
                node = next(n);
            }
            false
        };
        let mut best: Option<f64> = None;
        let mut any = false;
        let mut stack = vec![b];
        while let Some(f) = stack.pop() {
            for c in self.in_flow_children(f) {
                self.split_visits(1);
                let (y, h) = (self.fr(c).y, self.fr(c).h);
                let (before, after) = (
                    is_forced_break(self.break_before(c)),
                    is_forced_break(self.break_after(c)),
                );
                any |= before || after;
                let mut consider = |v: f64| best = Some(best.map_or(v, |b| b.min(v)));
                if before && !on_edge(c, &|n| self.first_in_flow_child(n)) {
                    consider(y);
                }
                if after && !on_edge(c, &|n| self.last_in_flow_child(n)) {
                    consider(y + h);
                }
                stack.push(c);
            }
        }
        let (top, bottom) = (self.fr(b).y, self.fr(b).y + self.fr(b).h);
        (best.filter(|y| *y > top + 0.5 && *y < bottom - 0.5), any)
    }

    /// The two copies of a split fragment, with the border at the split
    /// removed.
    fn head_and_tail(&self, parent: FragId) -> (Fragment<'a>, Fragment<'a>) {
        let f = self.fr(parent);
        self.split_visits(2 * (f.children.len() + f.collapsed.len()));
        let (mut head, mut tail) = (self.fr(parent).clone(), self.fr(parent).clone());
        head.border[EdgeSide::Bottom as usize] = BorderEdge::default();
        tail.border[EdgeSide::Top as usize] = BorderEdge::default();
        (head, tail)
    }

    /// Splits a block with block children: the children that fit stay; the
    /// child at the break is split too, if that is possible.
    fn split_mixed_block(
        &mut self,
        parent: FragId,
        page_bottom: f64,
        widows: i64,
        orphans: i64,
    ) -> SplitResult {
        let inflow = self.in_flow_children(parent);
        let k = inflow
            .iter()
            .take_while(|c| self.fr(**c).y + self.fr(**c).h <= page_bottom + 0.5)
            .count();
        if k >= inflow.len() {
            return SplitResult::fits(parent);
        }
        let (mut child, mut lifted) = (None, 0.0);
        if self.line_splittable(inflow[k]) {
            let sub = self.split_any_block_for_page(inflow[k], page_bottom, widows, orphans);
            child = sub.parts();
            lifted = sub.lifted;
        }
        if k == 0 && child.is_none() {
            return SplitResult::moves(parent);
        }
        let (py, ph) = (self.fr(parent).y, self.fr(parent).h);
        let (mut head, mut tail) = self.head_and_tail(parent);
        head.children = inflow[..k].iter().copied().collect();
        tail.children = inflow[k..].iter().copied().collect();
        if let Some((child_head, child_tail)) = child {
            head.children.push_back(child_head);
            tail.children[0] = child_tail;
        }
        head.h = self.last_child_bottom(&head.children) - py;
        // The first child is the highest: the tail starts with it, lifted
        // as it is.
        tail.y = self.first_child_top(&tail.children);
        tail.h = py + ph - tail.y;
        self.distribute_out_of_flow(parent, &mut head, &mut tail, page_bottom);
        self.push_parts(head, tail, lifted)
    }

    /// Splits a block of lines, with the `widows` and `orphans` limits.
    fn split_block_for_page(
        &mut self,
        b: FragId,
        page_bottom: f64,
        widows: i64,
        orphans: i64,
    ) -> SplitResult {
        let ed = self.block_edges(b);
        let f = self.fr(b);
        let n = f.lines.len() as i64;
        let content_top = f.y + ed.bt + ed.pt;
        // The height of one line: the distance of the first two baselines.
        let lh = match &f.lines[..] {
            [first, second, ..] if second.baseline_y - first.baseline_y > 0.0 => {
                second.baseline_y - first.baseline_y
            }
            _ if f.h - ed.insets_y() > 0.0 => f.h - ed.insets_y(),
            _ => f.h,
        };
        let mut k = (0..n)
            .take_while(|i| content_top + (i + 1) as f64 * lh <= page_bottom + 0.5)
            .count() as i64;
        if k >= n {
            return SplitResult::fits(b);
        }
        let (widows, orphans) = (widows.max(1), orphans.max(1));
        if n - k < widows {
            k = n - widows;
        }
        if k < orphans {
            return SplitResult::moves(b);
        }
        let (mut head, mut tail) = self.head_and_tail(b);
        let at = k as usize;
        tail.lines = head.lines.split_off(at);
        head.h = ed.bt + ed.pt + k as f64 * lh;
        tail.y = content_top + k as f64 * lh - ed.pt;
        // The children are the atomic inlines of the lines: each goes with
        // its line.
        let split_y = content_top + k as f64 * lh;
        (head.children, tail.children) = self
            .fr(b)
            .children
            .iter()
            .partition(|&&c| self.fr(c).y < split_y);
        tail.h = ed.pt + (n - k) as f64 * lh + ed.pb + ed.bb;
        self.push_parts(head, tail, 0.0)
    }

    /// The bands of the in-flow children of a fragment (the rows of a
    /// table, the lines of a flex container): children that overlap on Y
    /// are in one band.
    fn child_bands(&self, id: FragId) -> Vec<(f64, f64)> {
        let spans = self
            .in_flow_children(id)
            .into_iter()
            .map(|c| (self.fr(c).y, self.fr(c).y + self.fr(c).h))
            .collect::<Vec<_>>();
        self.split_visits(spans.len());
        y_bands(spans, overlaps_on_y)
    }

    /// The parts of a fragment at a band boundary: the children above
    /// `split_y` and the others.
    fn split_at_band(
        &mut self,
        id: FragId,
        split_y: f64,
        head_bottom: f64,
    ) -> (Fragment<'a>, Fragment<'a>) {
        let (y, h) = (self.fr(id).y, self.fr(id).h);
        let (mut head, mut tail) = self.head_and_tail(id);
        head.children.retain(|c| self.frags.0[*c].y < split_y - 0.5);
        tail.children
            .retain(|c| self.frags.0[*c].y >= split_y - 0.5);
        head.h = head_bottom - y;
        tail.y = split_y;
        tail.h = y + h - split_y;
        (head, tail)
    }

    /// Splits a flex or grid container between two bands of items.
    fn split_bands_for_page(&mut self, id: FragId, page_bottom: f64) -> SplitResult {
        let bands = self.child_bands(id);
        let k = bands
            .iter()
            .take_while(|b| b.1 <= page_bottom + 0.5)
            .count();
        if bands.len() <= 1 {
            let fits = self.fr(id).y + self.fr(id).h <= page_bottom + 0.5;
            return if fits {
                SplitResult::fits(id)
            } else {
                SplitResult::moves(id)
            };
        }
        if k >= bands.len() {
            return SplitResult::fits(id);
        }
        if k == 0 {
            return SplitResult::moves(id);
        }
        let (head, tail) = self.split_at_band(id, bands[k].0, bands[k - 1].1);
        self.push_parts(head, tail, 0.0)
    }

    /// Splits a table between two rows, or through the cells of the row at
    /// the break. The header rows repeat on the tail.
    fn split_table_for_page(&mut self, table: FragId, page_bottom: f64) -> SplitResult {
        if let Some(sorted) = self.sorted_table(table) {
            return self.split_sorted_table_for_page(table, sorted, page_bottom);
        }
        let rows = self.child_bands(table);
        let (y, h) = (self.fr(table).y, self.fr(table).h);
        if rows.is_empty() {
            return if y + h <= page_bottom + 0.5 {
                SplitResult::fits(table)
            } else {
                SplitResult::moves(table)
            };
        }
        let k = rows.iter().take_while(|r| r.1 <= page_bottom + 0.5).count();
        if k >= rows.len() {
            return SplitResult::fits(table);
        }
        if let Some(res) = self.split_table_row_through_cells(table, rows[k], page_bottom) {
            return res;
        }
        if k == 0 {
            return SplitResult::moves(table);
        }
        let split_y = rows[k].0;
        let (mut head, mut tail) = self.split_at_band(table, split_y, rows[k - 1].1);
        (head.collapsed, tail.collapsed) =
            split_collapsed_borders(&self.fr(table).collapsed, split_y);
        let lifted = self.repeat_header_on_tail(table, &mut tail, split_y);
        self.push_parts(head, tail, lifted)
    }

    /// The border facts of a table if its split can visit only the rows of
    /// the page: all its children are in flow and in the order of their
    /// tops, it has no floats and no positioned fragments, and its borders
    /// have finite tops. Each split of a long table into pages took the
    /// time of all its rest (quadratic in the rows); the parts of a split
    /// table are known to be sorted, so the check runs one time for each
    /// table.
    fn sorted_table(&mut self, table: FragId) -> Option<SortedTable> {
        if let Some(found) = self.sorted_tables.get(&table) {
            return *found;
        }
        let f = self.fr(table);
        self.split_visits(f.children.len() + f.collapsed.len());
        let sorted = f.floats.is_empty()
            && f.positioned.is_empty()
            && f.children.iter().all(|c| self.in_flow(*c))
            && f.children
                .iter()
                .zip(f.children.iter().skip(1))
                .all(|(a, b)| self.fr(*a).y <= self.fr(*b).y)
            && f.collapsed.iter().all(|b| b.y_pt.is_finite());
        let found = sorted.then(|| SortedTable {
            slack: border_slack(&f.collapsed),
            header_borders: 0,
        });
        self.sorted_tables.insert(table, found);
        found
    }

    /// The bands of the first children of a sorted table, up to the first
    /// band that ends below `page_bottom`, and the count of the children
    /// that make them. The children after them start below all of these
    /// bands, so they do not change them (the same bands as
    /// `child_bands`).
    fn leading_bands(&self, table: FragId, page_bottom: f64) -> (Vec<(f64, f64)>, usize) {
        let spans = self.fr(table).children.iter().map(|&c| {
            let f = self.fr(c);
            (f.y, f.y + f.h)
        });
        let (bands, scanned) = leading_y_bands(spans, page_bottom);
        self.split_visits(scanned);
        (bands, scanned)
    }

    /// `split_table_for_page` for a sorted table (see `sorted_table`): it
    /// visits the children of the rows of the page and of the row after
    /// them, and the borders above the split; the rest of the children and
    /// of the borders moves to the tail whole.
    fn split_sorted_table_for_page(
        &mut self,
        table: FragId,
        sorted: SortedTable,
        page_bottom: f64,
    ) -> SplitResult {
        let (y, h) = (self.fr(table).y, self.fr(table).h);
        let (rows, scanned) = self.leading_bands(table, page_bottom);
        if rows.is_empty() {
            return if y + h <= page_bottom + 0.5 {
                SplitResult::fits(table)
            } else {
                SplitResult::moves(table)
            };
        }
        let k = rows.iter().take_while(|r| r.1 <= page_bottom + 0.5).count();
        if k >= rows.len() {
            return SplitResult::fits(table);
        }
        if let Some(res) =
            self.split_sorted_row_through_cells(table, sorted, rows[k], scanned, page_bottom)
        {
            return res;
        }
        if k == 0 {
            return SplitResult::moves(table);
        }
        let split_y = rows[k].0;
        let children = &self.fr(table).children;
        let at = children
            .range(..scanned)
            .take_while(|c| self.fr(**c).y < split_y - 0.5)
            .count();
        self.split_visits(at);
        let (mut head, mut tail) = self.head_and_tail_without_rows(table);
        // A drain from the front of the deque moves the children of the
        // head only, not the rest of the table.
        let mut rest = std::mem::take(&mut self.frags.0[table].children);
        head.children = rest.drain(..at).collect();
        tail.children = rest;
        head.h = rows[k - 1].1 - y;
        tail.y = split_y;
        tail.h = y + h - split_y;
        let mut parts = self.split_sorted_borders(table, sorted, split_y, &mut head, &mut tail);
        let (header, lifted) =
            self.repeat_sorted_header(table, &head, &mut tail, split_y, &mut parts.1);
        self.sorted_parts(head, tail, parts, (0, header), lifted)
    }

    /// `repeat_header` for a sorted table: the header rows and their
    /// borders are at the top of the head. Gives the count of the rows put
    /// on the tail and their height, and counts the border copies in
    /// `tail_sorted`.
    fn repeat_sorted_header(
        &mut self,
        table: FragId,
        head: &Fragment<'a>,
        tail: &mut Fragment<'a>,
        split_y: f64,
        tail_sorted: &mut SortedTable,
    ) -> (usize, f64) {
        let (table_y, bottom) = (self.fr(table).y, self.fr(table).header_bottom);
        if bottom <= table_y || split_y <= bottom + 0.5 {
            return (0, 0.0);
        }
        let header = TableHeader {
            table_y,
            bottom,
            children: head.children.clone(),
            borders: head.collapsed.iter().cloned().collect(),
            sorted: true,
        };
        let borders = tail.collapsed.len();
        let repeated = self.repeat_header(&header, tail, split_y);
        tail_sorted.header_borders += tail.collapsed.len() - borders;
        repeated
    }

    /// `split_table_row_through_cells` for a sorted table: the children
    /// from `scanned` on start below the row, so they are in the tail.
    fn split_sorted_row_through_cells(
        &mut self,
        table: FragId,
        sorted: SortedTable,
        row: (f64, f64),
        scanned: usize,
        page_bottom: f64,
    ) -> Option<SplitResult> {
        let (mut head_cells, mut tail_cells) = (Vec::new(), Vec::new());
        let mut split = false;
        for i in 0..scanned {
            self.split_visits(1);
            let c = self.fr(table).children[i];
            let (cy, ch) = (self.fr(c).y, self.fr(c).h);
            if cy + ch <= row.0 + 0.5 {
                head_cells.push(c);
            } else if cy >= row.1 - 0.5 || !self.line_splittable(c) {
                tail_cells.push(c);
            } else {
                match self.split_any_block_for_page(c, page_bottom, 0, 0).parts() {
                    Some((h, t)) => {
                        head_cells.push(h);
                        tail_cells.push(t);
                        split = true;
                    }
                    None => tail_cells.push(c),
                }
            }
        }
        if !split || head_cells.is_empty() {
            return None;
        }
        let (y, h) = (self.fr(table).y, self.fr(table).h);
        let (mut head, mut tail) = self.head_and_tail_without_rows(table);
        let mut rest = std::mem::take(&mut self.frags.0[table].children);
        // The rest is sorted: its first child has the top of the rest.
        let rest_top = rest.get(scanned).map(|c| self.fr(*c).y);
        let top = self.first_child_top(&tail_cells);
        tail.y = match (tail_cells.is_empty(), rest_top) {
            (true, Some(r)) => r,
            (false, Some(r)) => top.min(r),
            (_, None) => top,
        };
        let (head_new, tail_new) = (head_cells.len(), tail_cells.len());
        // The scanned children leave the front of the deque, and the parts
        // of the cut cells go in their place: the rest does not move.
        rest.drain(..scanned);
        for c in tail_cells.into_iter().rev() {
            rest.push_front(c);
        }
        head.h = self.last_child_bottom(&head_cells) - y;
        tail.h = y + h - tail.y;
        (head.children, tail.children) = (head_cells.into(), rest);
        let mut parts = self.split_sorted_borders(table, sorted, page_bottom, &mut head, &mut tail);
        let (header, lifted) =
            self.repeat_sorted_header(table, &head, &mut tail, page_bottom, &mut parts.1);
        let new = (head_new, tail_new + header);
        Some(self.sorted_parts(head, tail, parts, new, lifted))
    }

    /// The two copies of a split table with no children and no borders:
    /// the split gives each part its own.
    fn head_and_tail_without_rows(&mut self, table: FragId) -> (Fragment<'a>, Fragment<'a>) {
        let f = &mut self.frags.0[table];
        let children = std::mem::take(&mut f.children);
        let collapsed = std::mem::take(&mut f.collapsed);
        let parts = self.head_and_tail(table);
        let f = &mut self.frags.0[table];
        (f.children, f.collapsed) = (children, collapsed);
        parts
    }

    /// Splits the borders of a sorted table at `split_y` into its parts,
    /// and gives the border facts of each part. Only the borders whose top
    /// is at most `split_y + 0.5 + slack` are visited, and the copies of
    /// the header borders at the end: the tops of the other borders are
    /// below `split_y + 0.5`, so they are in the tail as they are. The
    /// order is that of `split_collapsed_borders` over all the borders. The
    /// table gives up its borders.
    fn split_sorted_borders(
        &mut self,
        table: FragId,
        sorted: SortedTable,
        split_y: f64,
        head: &mut Fragment<'a>,
        tail: &mut Fragment<'a>,
    ) -> (SortedTable, SortedTable) {
        let mut rest = std::mem::take(&mut self.frags.0[table].collapsed);
        let copies = rest.split_off(rest.len() - sorted.header_borders.min(rest.len()));
        let limit = split_y + 0.5 + sorted.slack;
        let cut = rest
            .iter()
            .position(|b| b.y_pt > limit)
            .unwrap_or(rest.len());
        self.split_visits(cut + copies.len());
        let front: Vec<BorderItem> = rest.drain(..cut).collect();
        let (mut head_borders, tail_front) = split_collapsed_borders(&front, split_y);
        let (head_copies, tail_copies) = split_collapsed_borders(&copies, split_y);
        let parts = (
            SortedTable {
                slack: border_slack(&head_borders),
                header_borders: head_copies.len(),
            },
            SortedTable {
                slack: sorted.slack.max(border_slack(&tail_front)),
                header_borders: tail_copies.len(),
            },
        );
        for b in tail_front.into_iter().rev() {
            rest.push_front(b);
        }
        head_borders.extend(head_copies);
        rest.extend(tail_copies);
        (head.collapsed, tail.collapsed) = (head_borders, rest);
        parts
    }

    /// The parts of a sorted table. The first `new` children of a part
    /// (`(head, tail)`) are the parts of the cells that the split cut, or
    /// the copies of the header rows; the others keep the order of the
    /// table. A part is sorted if its first `new` children and the child
    /// after them are in the order of their tops.
    fn sorted_parts(
        &mut self,
        head: Fragment<'a>,
        tail: Fragment<'a>,
        (head_sorted, tail_sorted): (SortedTable, SortedTable),
        (head_new, tail_new): (usize, usize),
        lifted: f64,
    ) -> SplitResult {
        let in_order = |e: &Self, f: &Fragment<'a>, new: usize| {
            let first = f.children.range(..(new + 1).min(f.children.len()));
            e.split_visits(first.len());
            first
                .clone()
                .zip(first.skip(1))
                .all(|(a, b)| e.fr(*a).y <= e.fr(*b).y)
        };
        let head_sorted = in_order(self, &head, head_new).then_some(head_sorted);
        let tail_sorted = in_order(self, &tail, tail_new).then_some(tail_sorted);
        let res = self.push_parts(head, tail, lifted);
        if let Some((head, tail)) = res.parts() {
            self.sorted_tables.insert(head, head_sorted);
            self.sorted_tables.insert(tail, tail_sorted);
        }
        res
    }

    /// The result of a split into `head` and `tail` (see
    /// `SplitResult::lifted`).
    fn push_parts(&mut self, head: Fragment<'a>, tail: Fragment<'a>, lifted: f64) -> SplitResult {
        SplitResult {
            head: Some(self.frags.push(head)),
            tail: Some(self.frags.push(tail)),
            lifted,
        }
    }

    /// Splits the row at the break through its cells, if a cell can be
    /// split.
    fn split_table_row_through_cells(
        &mut self,
        table: FragId,
        row: (f64, f64),
        page_bottom: f64,
    ) -> Option<SplitResult> {
        let (mut head_cells, mut tail_cells) = (Vec::new(), Vec::new());
        let mut split = false;
        for c in self.in_flow_children(table) {
            let (cy, ch) = (self.fr(c).y, self.fr(c).h);
            if cy + ch <= row.0 + 0.5 {
                head_cells.push(c);
            } else if cy >= row.1 - 0.5 || !self.line_splittable(c) {
                tail_cells.push(c);
            } else {
                match self.split_any_block_for_page(c, page_bottom, 0, 0).parts() {
                    Some((h, t)) => {
                        head_cells.push(h);
                        tail_cells.push(t);
                        split = true;
                    }
                    None => tail_cells.push(c),
                }
            }
        }
        if !split || head_cells.is_empty() {
            return None;
        }
        let (y, h) = (self.fr(table).y, self.fr(table).h);
        let (mut head, mut tail) = self.head_and_tail(table);
        head.h = self.last_child_bottom(&head_cells) - y;
        tail.y = self.first_child_top(&tail_cells);
        tail.h = y + h - tail.y;
        (head.children, tail.children) = (head_cells.into(), tail_cells.into());
        (head.collapsed, tail.collapsed) =
            split_collapsed_borders(&self.fr(table).collapsed, page_bottom);
        self.distribute_out_of_flow(table, &mut head, &mut tail, page_bottom);
        let lifted = self.repeat_header_on_tail(table, &mut tail, page_bottom);
        Some(self.push_parts(head, tail, lifted))
    }

    /// Puts a copy of the header rows of a table at the top of its tail
    /// (see `repeat_header`), from the children and borders of the table.
    /// Gives the height of the copy.
    fn repeat_header_on_tail(
        &mut self,
        table: FragId,
        tail: &mut Fragment<'a>,
        split_y: f64,
    ) -> f64 {
        let f = self.fr(table);
        let header = TableHeader {
            table_y: f.y,
            bottom: f.header_bottom,
            children: f.children.clone(),
            borders: f.collapsed.iter().cloned().collect(),
            sorted: false,
        };
        self.repeat_header(&header, tail, split_y).1
    }

    /// Puts a copy of the header rows of a table at the top of its tail,
    /// and gives the count of the rows put there and their height (the
    /// `lifted` of the split). The copy goes above the
    /// top of the tail, and the top of the tail moves up by the height of
    /// the header: the rows of the tail do not move, so a split of a long
    /// table does not move all of its rest. The page of the tail starts at
    /// the top of the tail, so the page is the same as when the rows move
    /// down. The copies of the header borders go after the borders of the
    /// tail, so they are painted on top of them.
    fn repeat_header(
        &mut self,
        header: &TableHeader,
        tail: &mut Fragment<'a>,
        split_y: f64,
    ) -> (usize, f64) {
        let header_bottom = header.bottom;
        if header_bottom <= header.table_y || split_y <= header_bottom + 0.5 {
            return (0, 0.0);
        }
        let is_caption = |e: &Engine, c: FragId| e.display_is(c, &[DisplayKind::TableCaption]);
        // The children of the header, and the caption on top. In a sorted
        // table they are before the first child below the header.
        let head_rows: Vec<FragId> = header
            .children
            .iter()
            .copied()
            .take_while(|c| !header.sorted || self.fr(*c).y <= header_bottom + 0.5)
            .collect();
        self.split_visits(2 * head_rows.len() + header.borders.len());
        // The header starts below a caption on top.
        let mut header_top = header.table_y;
        for &c in &head_rows {
            let bottom = self.fr(c).y + self.fr(c).h;
            if is_caption(self, c) && bottom <= header_bottom + 0.5 && bottom > header_top {
                header_top = bottom;
            }
        }
        let header_h = header_bottom - header_top;
        let copy_top = tail.y - header_h;
        let mut repeated = Vec::new();
        for &c in &head_rows {
            if !self.in_flow(c)
                || is_caption(self, c)
                || self.fr(c).y + self.fr(c).h > header_bottom + 0.5
            {
                continue;
            }
            let clone = self.clone_deep(c, &mut HashMap::new());
            self.frags.translate(clone, 0.0, copy_top - header_top);
            repeated.push(clone);
        }
        if repeated.is_empty() {
            return (0, 0.0);
        }
        let count = repeated.len();
        for c in repeated.into_iter().rev() {
            tail.children.push_front(c);
        }
        let mut copies = Vec::new();
        for b in &header.borders {
            let (mut top, mut bottom) = (b.y_pt, b.y_pt + b.h_pt);
            if is_horizontal_strip(b) {
                let mid = b.y_pt + b.h_pt / 2.0;
                (top, bottom) = (mid, mid);
                // The rule at the bottom of the header is in the tail.
                if mid > header_bottom - 0.5 {
                    continue;
                }
            }
            if top < header_top - 0.5 || bottom > header_bottom + 0.5 {
                continue;
            }
            copies.push(BorderItem {
                y_pt: b.y_pt + (copy_top - header_top),
                ..b.clone()
            });
        }
        tail.collapsed.extend(copies);
        tail.y = copy_top;
        tail.h += header_h;
        tail.header_bottom = copy_top + header_h;
        (count, header_h)
    }

    /// A copy of a fragment and of its subtree. A fragment that is in more
    /// than one list is copied one time.
    pub(crate) fn clone_deep(&mut self, id: FragId, seen: &mut HashMap<FragId, FragId>) -> FragId {
        if let Some(existing) = seen.get(&id) {
            return *existing;
        }
        let copy = self.frags.push(self.fr(id).clone());
        seen.insert(id, copy);
        let (children, floats, positioned) = {
            let f = self.fr(id);
            (f.children.clone(), f.floats.clone(), f.positioned.clone())
        };
        let children: VecDeque<FragId> = children
            .into_iter()
            .map(|c| self.clone_deep(c, seen))
            .collect();
        let floats: Vec<FragId> = floats
            .into_iter()
            .map(|c| self.clone_deep(c, seen))
            .collect();
        let positioned: Vec<FragId> = positioned
            .into_iter()
            .map(|c| self.clone_deep(c, seen))
            .collect();
        let f = &mut self.frags.0[copy];
        (f.children, f.floats, f.positioned) = (children, floats, positioned);
        copy
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The cells of a table, row by row: `rows` rows of `cols` cells, 20 px
    /// high each.
    fn grid_spans(rows: usize, cols: usize) -> Vec<(f64, f64)> {
        (0..rows)
            .flat_map(|r| {
                let top = r as f64 * 20.0;
                std::iter::repeat_n((top, top + 20.0), cols)
            })
            .collect()
    }

    #[test]
    fn bands_take_one_overlap_test_for_each_span() {
        // A page split of a table takes the bands of all its cells, for each
        // page. A test against each band for each cell made a sheet of 1025
        // rows of 77 cells too slow to open.
        let spans = grid_spans(1000, 80);
        let count = spans.len();
        let mut tests = 0usize;
        let bands = y_bands(spans, |band, span| {
            tests += 1;
            overlaps_on_y(band, span)
        });
        assert_eq!(bands.len(), 1000);
        assert_eq!(bands[999], (19980.0, 20000.0));
        assert!(tests < count, "{tests} overlap tests for {count} spans");
    }

    #[test]
    fn an_empty_span_does_not_split_a_band() {
        // A flex line with `align-items: flex-start` and an empty item: the
        // item after it is inside the line, not a new band at y=20.
        let spans = vec![(0.0, 40.0), (0.0, 0.0), (0.0, 20.0)];
        assert_eq!(y_bands(spans, overlaps_on_y), vec![(0.0, 40.0), (0.0, 0.0)]);
    }

    #[test]
    fn the_leading_bands_are_the_bands_of_all_spans() {
        // The bands of a sorted table up to the page bottom are those of
        // `y_bands`, also with an empty span inside a taller band.
        let spans = vec![(0.0, 40.0), (0.0, 0.0), (0.0, 20.0), (40.0, 60.0)];
        let all = y_bands(spans.clone(), overlaps_on_y);
        assert_eq!(leading_y_bands(spans.iter().copied(), 1000.0), (all, 4));

        // The spans after the first band below the page bottom are not
        // visited; the bands before them are the same.
        let spans = [
            (0.0, 40.0),
            (0.0, 0.0),
            (0.0, 20.0),
            (40.0, 60.0),
            (60.0, 80.0),
        ];
        let (bands, scanned) = leading_y_bands(spans.iter().copied(), 50.0);
        assert_eq!(scanned, 4);
        assert_eq!(bands, y_bands(spans[..4].to_vec(), overlaps_on_y));
    }

    /// The pages of a table of `rows` rows of 12 empty cells with collapsed
    /// borders (the table of a spreadsheet), and the work of their split.
    /// `head` is put before the rows.
    fn table_split_work(head: &str, rows: usize) -> (usize, usize) {
        let row = format!("<tr>{}</tr>", "<td></td>".repeat(12));
        let html = format!(
            "<html><head><style>table {{ border-collapse: collapse }} \
             td, th {{ border: 1px solid #d0d7de; padding: 6px 13px }}</style></head>\
             <body style='margin:0'><table>{head}<tbody>{}</tbody></table></body></html>",
            row.repeat(rows)
        );
        let doc = omnidoc_html::Document::parse(html.as_bytes()).expect("the HTML parses");
        let mut tree = crate::build(&doc, None, omnidoc_css::Media::Screen);
        crate::propagate_canvas_background(&mut tree.root);
        let mut engine = Engine::new(
            std::sync::Arc::new(omnidoc_layout_font::FaceCache::new()),
            None,
        );
        engine.set_author_sheets(tree.author_sheets.clone());
        let pages = engine.layout_paged(&tree.root, 800.0, 300.0).pages;
        (pages.len(), engine.split_work.get())
    }

    #[test]
    fn page_split_of_a_long_table_is_linear_in_its_rows() {
        // Each page split of a long table walked all of its rest: the
        // fragments for a forced break and for a spatial filter, the bands
        // and the cells of the rest, and its borders. A sheet of 16000
        // rows took 3.3 s to open, 25 times the time of 2000 rows.
        let (pages_a, work_a) = table_split_work("", 300);
        let (pages_b, work_b) = table_split_work("", 1200);
        assert!(pages_b > 3 * pages_a, "{pages_a} and {pages_b} pages");
        assert!(
            work_b < 5 * work_a,
            "{work_a} visits for 300 rows, {work_b} for 1200"
        );
    }

    #[test]
    fn page_split_of_a_long_table_with_a_header_is_linear_in_its_rows() {
        // The header of the table repeats on each page. Each split moved
        // all of the rest of the table down by the height of the header,
        // and looked for the header in all of the rows.
        let head = format!("<thead><tr>{}</tr></thead>", "<th>h</th>".repeat(12));
        let (pages_a, work_a) = table_split_work(&head, 300);
        let (pages_b, work_b) = table_split_work(&head, 1200);
        assert!(pages_b > 3 * pages_a, "{pages_a} and {pages_b} pages");
        assert!(
            work_b < 5 * work_a,
            "{work_a} visits for 300 rows, {work_b} for 1200"
        );
    }

    #[test]
    fn a_span_across_two_bands_joins_them() {
        // Out of order, and the last span joins the first two bands.
        let spans = vec![(40.0, 60.0), (0.0, 20.0), (20.0, 40.0), (10.0, 30.0)];
        assert_eq!(
            y_bands(spans, overlaps_on_y),
            vec![(0.0, 40.0), (40.0, 60.0)]
        );
    }
}
