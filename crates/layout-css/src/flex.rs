//! Flex layout (CSS Flexbox 1), with the baseline alignment of a group of
//! items.

use omnidoc_css::{Length, LengthUnit};

use crate::boxtree::{BoxNode, PositionKind};
use crate::engine::{
    consume_pending_positioned, DeferredAbs, Engine, FlowCtx, Interior, PosCbOwner,
    PositionedContext,
};
use crate::floats::FloatContext;
use crate::fragment::FragId;
use crate::geom::{len_or_zero, HeightLimits};
use crate::inline_layout::effective_direction;

/// The sizes of one item on the main axis, and its margins.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct FlexItemSizing {
    /// The flex base size, and the base in the min and max limits.
    pub base: f64,
    pub hypothetical: f64,
    pub grow: f64,
    pub shrink: f64,
    pub min_main: f64,
    /// `None` for no maximum; not below 0.
    pub max_main: Option<f64>,
    pub main_start: f64,
    pub main_end: f64,
    pub cross_start: f64,
    pub cross_end: f64,
    pub auto_main_start: bool,
    pub auto_main_end: bool,
}

impl FlexItemSizing {
    fn outer_main(&self, used: f64) -> f64 {
        used + self.main_start + self.main_end
    }

    fn auto_main_count(&self) -> usize {
        usize::from(self.auto_main_start) + usize::from(self.auto_main_end)
    }
}

/// `v` in the limits; `hi` `None` is no upper limit.
fn clamp_f(v: f64, lo: f64, hi: Option<f64>) -> f64 {
    let v = if v < lo { lo } else { v };
    match hi {
        Some(hi) if v > hi => hi,
        _ => v,
    }
}

/// The used main sizes of the items of one line (CSS Flexbox §9.7).
pub(crate) fn resolve_flexible_lengths(
    items: &[FlexItemSizing],
    inner_main: f64,
    total_gap: f64,
) -> Vec<f64> {
    let n = items.len();
    let sum_hypo: f64 = items.iter().fold(total_gap, |s, it| s + it.hypothetical);
    let growing = sum_hypo < inner_main;
    let factor = |it: &FlexItemSizing| if growing { it.grow } else { it.shrink };
    let mut target = vec![0.0; n];
    let mut frozen = vec![false; n];
    for (i, it) in items.iter().enumerate() {
        target[i] = it.hypothetical;
        if factor(it) == 0.0
            || (growing && it.base > it.hypothetical)
            || (!growing && it.base < it.hypothetical)
        {
            frozen[i] = true;
        } else {
            target[i] = it.base;
        }
    }
    let free = |target: &[f64], frozen: &[bool]| {
        let used = items
            .iter()
            .enumerate()
            .map(|(i, it)| if frozen[i] { target[i] } else { it.base });
        used.fold(inner_main - total_gap, |r, u| r - u)
    };
    let initial_free = free(&target, &frozen);
    let mut violation = vec![0i8; n];
    while frozen.iter().any(|f| !f) {
        let mut remaining = free(&target, &frozen);
        let unfrozen = || items.iter().enumerate().filter(|(i, _)| !frozen[*i]);
        let sum_factor: f64 = unfrozen().map(|(_, it)| factor(it)).sum();
        if sum_factor < 1.0 {
            let scaled = initial_free * sum_factor;
            if scaled.abs() < remaining.abs() {
                remaining = scaled;
            }
        }
        if growing {
            if sum_factor > 0.0 {
                for (i, it) in unfrozen() {
                    target[i] = it.base + remaining * (it.grow / sum_factor);
                }
            }
        } else {
            let total_scaled: f64 = unfrozen().map(|(_, it)| it.shrink * it.base).sum();
            if total_scaled > 0.0 {
                for (i, it) in unfrozen() {
                    target[i] = it.base + remaining * (it.shrink * it.base / total_scaled);
                }
            }
        }
        let mut total_violation = 0.0;
        for (i, it) in items.iter().enumerate() {
            violation[i] = 0;
            if frozen[i] {
                continue;
            }
            let clamped = clamp_f(target[i], it.min_main, it.max_main);
            violation[i] = if clamped > target[i] {
                1
            } else if clamped < target[i] {
                -1
            } else {
                0
            };
            total_violation += clamped - target[i];
            target[i] = clamped;
        }
        let freeze = if total_violation == 0.0 {
            None
        } else if total_violation > 0.0 {
            Some(1)
        } else {
            Some(-1)
        };
        for i in 0..n {
            if freeze.is_none_or(|v| violation[i] == v) {
                frozen[i] = true;
            }
        }
    }
    target
}

#[derive(Debug, Clone, Copy, Default)]
struct FlexAxis {
    /// The main axis is vertical (`column`).
    vertical: bool,
    reverse_main: bool,
    reverse_cross: bool,
    reverse_cross_lines: bool,
}

fn axis_for(flex_direction: &str, direction: &str) -> FlexAxis {
    let rtl = direction == "rtl";
    match flex_direction {
        "column" => FlexAxis {
            vertical: true,
            reverse_cross: rtl,
            ..Default::default()
        },
        "column-reverse" => FlexAxis {
            vertical: true,
            reverse_main: true,
            reverse_cross: rtl,
            ..Default::default()
        },
        "row-reverse" => FlexAxis {
            reverse_main: !rtl,
            ..Default::default()
        },
        _ => FlexAxis {
            reverse_main: rtl,
            ..Default::default()
        },
    }
}

/// The space before the first item and the extra space between items for
/// a `justify-content` value.
pub(crate) fn justify_offsets(value: &str, free: f64, n: usize) -> (f64, f64) {
    if n == 0 {
        return (0.0, 0.0);
    }
    match value {
        "flex-end" | "end" => (free, 0.0),
        "center" => (free / 2.0, 0.0),
        "space-between" if n > 1 && free >= 0.0 => (0.0, free / (n - 1) as f64),
        "space-around" if free >= 0.0 => (free / n as f64 / 2.0, free / n as f64),
        "space-evenly" if free >= 0.0 => (free / (n + 1) as f64, free / (n + 1) as f64),
        _ => (0.0, 0.0),
    }
}

/// [`justify_offsets`] for `align-content` and the grid alignment values.
pub(crate) fn content_offsets(value: &str, leftover: f64, n: usize) -> (f64, f64) {
    match value {
        "start" | "normal" => justify_offsets("flex-start", leftover, n),
        "end" => justify_offsets("flex-end", leftover, n),
        "stretch" => (0.0, 0.0),
        _ => justify_offsets(value, leftover, n),
    }
}

fn resolved_align<'b>(container: &'b BoxNode, item: &'b BoxNode) -> &'b str {
    let own = item.style.align_self.as_str();
    let a = if own.is_empty() || own == "auto" {
        container.style.align_items.as_str()
    } else {
        own
    };
    // `normal` is `stretch` for a flex item (CSS Box Alignment 3 §6.1).
    if matches!(a, "" | "normal") {
        "stretch"
    } else {
        a
    }
}

fn cross_offset(align: &str, line_cross: f64, item_cross: f64, ax: FlexAxis) -> f64 {
    let off = match align {
        "flex-end" | "end" | "self-end" => line_cross - item_cross,
        // Last-baseline alignment is not done; its fallback is `safe end`
        // (CSS Box Alignment 3 §9.3).
        "last baseline" => (line_cross - item_cross).max(0.0),
        "center" => (line_cross - item_cross) / 2.0,
        _ => 0.0,
    };
    if ax.reverse_cross {
        line_cross - item_cross - off
    } else {
        off
    }
}

/// A length that is not `auto` and not a percentage.
fn definite(l: Length) -> bool {
    !matches!(l.unit, LengthUnit::Auto | LengthUnit::Percent)
}

fn main_len(it: &BoxNode, ax: FlexAxis) -> Length {
    if ax.vertical {
        it.style.height
    } else {
        it.style.width
    }
}

/// A gap; a percentage is of `basis`, the content box size in the axis of
/// the gap (CSS Box Alignment 3 §8.1).
fn gap(l: Length, fs: f64, basis: f64) -> f64 {
    len_or_zero(l, fs, basis).max(0.0)
}

struct FlexLine {
    start: usize,
    end: usize,
    used_main: Vec<f64>,
    cross: f64,
    cross_pos: f64,
}

impl FlexLine {
    fn new(start: usize, end: usize) -> FlexLine {
        FlexLine {
            start,
            end,
            used_main: Vec::new(),
            cross: 0.0,
            cross_pos: 0.0,
        }
    }

    fn len(&self) -> usize {
        self.end - self.start
    }
}

/// The items in flex lines: one line, or with `wrap`, a line break before
/// an item that would make the line longer than `limit`.
fn collect_lines(
    sizings: &[FlexItemSizing],
    wrap: bool,
    limit: Option<f64>,
    main_gap: f64,
) -> Vec<FlexLine> {
    let n = sizings.len();
    let Some(inner_main) = limit.filter(|_| wrap && n > 0) else {
        return vec![FlexLine::new(0, n)];
    };
    let mut lines = Vec::new();
    let (mut start, mut used) = (0, 0.0);
    for (i, sz) in sizings.iter().enumerate() {
        let h = sz.outer_main(sz.hypothetical);
        let next = used + h + if i > start { main_gap } else { 0.0 };
        if i > start && next > inner_main {
            lines.push(FlexLine::new(start, i));
            (start, used) = (i, h);
        } else {
            used = next;
        }
    }
    lines.push(FlexLine::new(start, n));
    lines
}

fn flex_margins(it: &BoxNode, ax: FlexAxis, inner_main: f64, sz: &mut FlexItemSizing) {
    let s = &*it.style;
    let get = |l: Length| {
        (
            len_or_zero(l, s.font_size_pt, inner_main),
            l.unit == LengthUnit::Auto,
        )
    };
    let ((top, auto_top), (right, auto_right)) = (get(s.margin_top), get(s.margin_right));
    let ((bottom, auto_bottom), (left, auto_left)) = (get(s.margin_bottom), get(s.margin_left));
    if ax.vertical {
        (sz.main_start, sz.main_end, sz.cross_start, sz.cross_end) = (top, bottom, left, right);
        (sz.auto_main_start, sz.auto_main_end) = (auto_top, auto_bottom);
    } else {
        (sz.main_start, sz.main_end, sz.cross_start, sz.cross_end) = (left, right, top, bottom);
        (sz.auto_main_start, sz.auto_main_end) = (auto_left, auto_right);
    }
}

impl<'a> Engine<'a> {
    /// Lays out an item as a block in a containing block of width `w`, in
    /// its own float and positioned contexts. With `set_h`, the fragment
    /// gets that height.
    pub(crate) fn layout_item_block(
        &mut self,
        it: &'a BoxNode,
        w: f64,
        set_h: Option<f64>,
    ) -> FragId {
        let mut pos = PositionedContext::default();
        let mut fc = FloatContext::new(0.0, w);
        let flow = FlowCtx::page(&mut fc, &mut pos);
        let res = self.layout_block(it, w, 0.0, 0.0, 0.0, flow);
        let f = &mut self.frags.0[res.frag];
        if let Some(h) = set_h {
            f.h = h;
        }
        let page_h = f.h;
        consume_pending_positioned(f, res.pending_positioned);
        self.resolve_absolute(&mut pos, res.frag, w, page_h);
        res.frag
    }

    /// The width of an item of a column container.
    fn column_item_cross_width(&mut self, it: &'a BoxNode, avail_cross: f64) -> f64 {
        if definite(it.style.width) {
            let v = len_or_zero(it.style.width, it.style.font_size_pt, 0.0);
            if v > 0.0 {
                return v;
            }
        }
        let w = self.measure_max_content(it);
        if avail_cross >= 0.0 && w > avail_cross {
            avail_cross
        } else {
            w
        }
    }

    /// The height of the content of an item of a column container.
    fn measure_column_main_content(&mut self, it: &'a BoxNode, avail_cross: f64) -> f64 {
        let w = self.column_item_cross_width(it, avail_cross);
        let mut pos = PositionedContext::default();
        let mut fc = FloatContext::new(0.0, w);
        let flow = FlowCtx::page(&mut fc, &mut pos);
        let res = self.layout_block(it, w, 0.0, 0.0, 0.0, flow);
        self.frags.0[res.frag].h
    }

    fn item_sizing(
        &mut self,
        it: &'a BoxNode,
        ax: FlexAxis,
        inner_main: f64,
        avail_cross: f64,
    ) -> FlexItemSizing {
        let s = &*it.style;
        let fs = s.font_size_pt;
        let own_main = Some(main_len(it, ax))
            .filter(|l| definite(*l))
            .map(|l| len_or_zero(l, fs, 0.0));
        let base = match s.flex_basis.unit {
            LengthUnit::Auto | LengthUnit::Content => {
                match own_main.filter(|_| s.flex_basis.unit == LengthUnit::Auto) {
                    Some(v) => v,
                    None if ax.vertical => self.measure_column_main_content(it, avail_cross),
                    None => self.measure_max_content(it),
                }
            }
            LengthUnit::Percent => inner_main * s.flex_basis.value / 100.0,
            _ => len_or_zero(s.flex_basis, fs, 0.0),
        };
        let (min_l, max_l) = if ax.vertical {
            (s.min_height, s.max_height)
        } else {
            (s.min_width, s.max_width)
        };
        // A negative maximum is none.
        let max_main = (max_l.unit != LengthUnit::Auto)
            .then(|| len_or_zero(max_l, fs, 0.0))
            .filter(|&v| v >= 0.0);
        let min_main = if min_l.unit == LengthUnit::Auto {
            // The automatic minimum: the min-content size, not above the
            // size of the item and its maximum.
            let mut auto_min = if ax.vertical {
                self.measure_column_main_content(it, avail_cross)
            } else {
                self.measure_min_content(it)
            };
            if let Some(v) = own_main.filter(|v| *v < auto_min) {
                auto_min = v;
            }
            if let Some(max) = max_main.filter(|&m| m < auto_min) {
                auto_min = max;
            }
            auto_min
        } else {
            len_or_zero(min_l, fs, 0.0)
        };
        let mut sz = FlexItemSizing {
            base,
            hypothetical: clamp_f(base, min_main, max_main),
            grow: s.flex_grow,
            shrink: s.flex_shrink,
            min_main,
            max_main,
            ..Default::default()
        };
        flex_margins(it, ax, inner_main, &mut sz);
        sz
    }

    /// The definite content height of the container: the containing block
    /// height of its items, `cb_height`, which `layout_block` sets from the
    /// `height` after `box-sizing` and `min-height`/`max-height`.
    fn flex_definite_height(&self) -> Option<f64> {
        self.cb_height
    }

    fn flex_cross_size(&self, content_w: f64, ax: FlexAxis) -> Option<f64> {
        if ax.vertical {
            return Some(content_w);
        }
        self.flex_definite_height().filter(|h| *h >= 0.0)
    }

    /// Moves the items with `baseline` alignment so that their first
    /// baselines are on one line. Gives the height that the group grew.
    pub(crate) fn align_baseline_group(&mut self, items: &[(FragId, bool)]) -> f64 {
        let offsets: Vec<Option<f64>> = items
            .iter()
            .map(|(id, baseline)| {
                baseline
                    .then(|| self.frags.first_baseline_offset(*id))
                    .flatten()
            })
            .collect();
        let max_baseline = offsets.iter().flatten().fold(0.0f64, |m, o| m.max(*o));
        let (mut max_initial, mut max_final): (Option<f64>, Option<f64>) = (None, None);
        for ((id, _), off) in items.iter().zip(&offsets) {
            let Some(off) = off else { continue };
            let dy = (max_baseline - off).max(0.0);
            let f = &self.frags.0[*id];
            let initial = f.y + f.h;
            max_initial = Some(max_initial.map_or(initial, |m| m.max(initial)));
            max_final = Some(max_final.map_or(initial + dy, |m| m.max(initial + dy)));
            if dy > 0.0 {
                self.frags.translate(*id, 0.0, dy);
            }
        }
        (max_final.unwrap_or(0.0) - max_initial.unwrap_or(0.0)).max(0.0)
    }

    /// Lays out the items of a flex container. The float context of `flow`
    /// is not used: a flex container makes a new formatting context.
    pub(crate) fn layout_flex(
        &mut self,
        b: &'a BoxNode,
        content_w: f64,
        content_x: f64,
        auto_h: Option<HeightLimits>,
        flow: FlowCtx<'_, 'a>,
    ) -> Interior {
        let FlowCtx {
            pos_ctx, pos_cb, ..
        } = flow;
        let s = &*b.style;
        let fs = s.font_size_pt;
        let mut ax = axis_for(&s.flex_direction, effective_direction(b));
        ax.reverse_cross_lines = ax.reverse_cross != (s.flex_wrap == "wrap-reverse");
        // The items in `order`; the absolutely positioned children are not
        // items.
        let mut items: Vec<&'a BoxNode> = b.children.iter().collect();
        items.sort_by_key(|it| it.style.order);
        items.retain(|it| {
            let cb = match it.position {
                PositionKind::Absolute => pos_cb,
                PositionKind::Fixed => PosCbOwner::PAGE,
                _ => return true,
            };
            let order = self.next_tree_order();
            pos_ctx.deferred.push(DeferredAbs::new(it, cb, order));
            false
        });
        if items.is_empty() {
            return Interior::default();
        }
        let (inner_main, main_definite) = if !ax.vertical {
            (content_w, true)
        } else {
            self.flex_definite_height()
                .map_or((0.0, false), |h| (h, true))
        };
        let avail_cross = if ax.vertical { content_w } else { -1.0 };
        let sizings: Vec<FlexItemSizing> = items
            .iter()
            .map(|it| self.item_sizing(it, ax, inner_main, avail_cross))
            .collect();
        // The basis of a percentage `column-gap` is the width, of a
        // `row-gap` the height if it is definite, else 0.
        let height = self.flex_definite_height().unwrap_or(0.0).max(0.0);
        let (column_gap, row_gap) = (gap(s.column_gap, fs, content_w), gap(s.row_gap, fs, height));
        let main_gap = if ax.vertical { row_gap } else { column_gap };
        let wrap = matches!(s.flex_wrap.as_str(), "wrap" | "wrap-reverse");
        // The lines break at the main size, or, for a column with an `auto`
        // height, at the largest height that `max-height` allows (CSS
        // Flexbox 1 §9.2 step 2: the space available in that dimension).
        let line_limit = if main_definite {
            Some(inner_main)
        } else if ax.vertical {
            auto_h.and_then(|l| l.max).map(|m| m.max(0.0))
        } else {
            None
        };
        let mut lines = collect_lines(&sizings, wrap, line_limit, main_gap);

        let mut line_main = Vec::with_capacity(lines.len());
        for ln in &mut lines {
            let gaps = main_gap * (ln.len() as f64 - 1.0);
            let line_sizings = &sizings[ln.start..ln.end];
            if main_definite {
                ln.used_main = resolve_flexible_lengths(line_sizings, inner_main, gaps);
                line_main.push(inner_main);
            } else {
                ln.used_main = line_sizings.iter().map(|sz| sz.hypothetical).collect();
                line_main.push(
                    line_sizings
                        .iter()
                        .fold(gaps, |sum, sz| sum + sz.outer_main(sz.hypothetical)),
                );
            }
        }
        // A column with an `auto` height is as high as its longest line, in
        // its height limits (CSS Flexbox 1 §9.3 step 4), and each line is
        // aligned in that height (§9.5).
        if ax.vertical && !main_definite {
            let longest = line_main.iter().fold(0.0f64, |m, v| m.max(*v));
            let main = auto_h.map_or(longest, |l| l.clamp(longest));
            line_main.iter_mut().for_each(|v| *v = main);
        }

        // The items at their used main size; the cross size of each line.
        let mut frags = vec![0; items.len()];
        let mut cross_sizes = vec![0.0; items.len()];
        for ln in &mut lines {
            for i in ln.start..ln.end {
                let used = ln.used_main[i - ln.start];
                if ax.vertical {
                    let w = self.column_item_cross_width(items[i], avail_cross);
                    (frags[i], cross_sizes[i]) =
                        (self.layout_item_block(items[i], w, Some(used)), w);
                } else {
                    frags[i] = self.layout_item_block(items[i], used, None);
                    cross_sizes[i] = self.frags.0[frags[i]].h;
                }
                ln.cross = ln
                    .cross
                    .max(cross_sizes[i] + sizings[i].cross_start + sizings[i].cross_end);
            }
        }
        let cross_size = self.flex_cross_size(content_w, ax);
        if let ([only], Some(def)) = (&mut lines[..], cross_size) {
            only.cross = only.cross.max(def);
        }
        let (mut cross_gap, mut cross_lead, mut cross_between) = (0.0, 0.0, 0.0);
        if lines.len() > 1 {
            cross_gap = if ax.vertical { column_gap } else { row_gap };
            // `align-content`: the space that the lines do not use.
            let total = lines
                .iter()
                .fold(cross_gap * (lines.len() as f64 - 1.0), |t, l| t + l.cross);
            let leftover = cross_size.map_or(0.0, |def| def - total);
            if leftover > 0.0 {
                match s.align_content.as_str() {
                    "" | "normal" | "stretch" => {
                        let share = leftover / lines.len() as f64;
                        lines.iter_mut().for_each(|l| l.cross += share);
                    }
                    value => {
                        (cross_lead, cross_between) = content_offsets(value, leftover, lines.len())
                    }
                }
            }
        }
        let (origin_main, origin_cross) = if ax.vertical {
            (0.0, content_x)
        } else {
            (content_x, 0.0)
        };
        let mut cross_pos = cross_lead;
        for li in 0..lines.len() {
            let idx = if ax.reverse_cross_lines {
                lines.len() - 1 - li
            } else {
                li
            };
            lines[idx].cross_pos = cross_pos;
            cross_pos += lines[idx].cross + cross_gap + cross_between;
        }

        for (li, ln) in lines.iter_mut().enumerate() {
            let mut consumed = main_gap * (ln.len() as f64 - 1.0);
            let mut auto_margins = 0;
            for i in ln.start..ln.end {
                consumed += sizings[i].outer_main(ln.used_main[i - ln.start]);
                auto_margins += sizings[i].auto_main_count();
            }
            // The free space goes to the `auto` margins first.
            let mut free = line_main[li] - consumed;
            let mut auto_share = 0.0;
            if auto_margins > 0 && free > 0.0 {
                auto_share = free / auto_margins as f64;
                free = 0.0;
            }
            let (leading, between) = justify_offsets(&s.justify_content, free, ln.len());
            let mut main_pos = leading;
            for i in ln.start..ln.end {
                let used = ln.used_main[i - ln.start];
                let sz = &sizings[i];
                main_pos += if sz.auto_main_start {
                    auto_share
                } else {
                    sz.main_start
                };
                let end_margin = if sz.auto_main_end {
                    auto_share
                } else {
                    sz.main_end
                };
                let align = resolved_align(b, items[i]);
                let mut item_cross = cross_sizes[i];
                let cross_len = if ax.vertical {
                    items[i].style.width
                } else {
                    items[i].style.height
                };
                if align == "stretch" && !definite(cross_len) {
                    // The item fills the line: lay it out again.
                    let line_cross = ln.cross - sz.cross_start - sz.cross_end;
                    let (w, h) = if ax.vertical {
                        (line_cross, used)
                    } else {
                        (used, line_cross)
                    };
                    frags[i] = self.with_definite_height(items[i], h, |e| {
                        e.layout_item_block(items[i], w, Some(h))
                    });
                    item_cross = line_cross;
                }
                let cp = ln.cross_pos
                    + cross_offset(
                        align,
                        ln.cross,
                        item_cross + sz.cross_start + sz.cross_end,
                        ax,
                    )
                    + sz.cross_start;
                let pos = if ax.reverse_main {
                    line_main[li] - main_pos - used
                } else {
                    main_pos
                };
                let (x, y, w, h) = if ax.vertical {
                    (origin_cross + cp, origin_main + pos, item_cross, used)
                } else {
                    (origin_main + pos, origin_cross + cp, used, item_cross)
                };
                let (fx, fy) = (self.frags.0[frags[i]].x, self.frags.0[frags[i]].y);
                self.frags.translate(frags[i], x - fx, y - fy);
                let f = &mut self.frags.0[frags[i]];
                (f.w, f.h, f.is_bfc) = (w, h, true);
                main_pos += used + end_margin + main_gap + between;
            }
            if !ax.vertical {
                let group: Vec<(FragId, bool)> = (ln.start..ln.end)
                    .map(|i| (frags[i], resolved_align(b, items[i]) == "baseline"))
                    .collect();
                ln.cross += self.align_baseline_group(&group);
            }
        }
        if ax.vertical && items.iter().any(|it| resolved_align(b, it) == "baseline") {
            self.log("css layout: align-items/align-self baseline not supported on column flex; using flex-start");
        }
        let content_height = if ax.vertical {
            line_main.iter().fold(0.0f64, |m, v| m.max(*v))
        } else {
            lines.iter().map(|l| l.cross).sum::<f64>()
                + (cross_gap + cross_between) * (lines.len() as f64 - 1.0)
                + cross_lead
        };
        Interior {
            children: frags,
            content_height,
            ..Default::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(base: f64, grow: f64, shrink: f64, min: f64, max: Option<f64>) -> FlexItemSizing {
        FlexItemSizing {
            base,
            hypothetical: clamp_f(base, min, max),
            grow,
            shrink,
            min_main: min,
            max_main: max,
            ..Default::default()
        }
    }

    #[test]
    fn flexible_lengths() {
        let grow = [
            item(100.0, 1.0, 1.0, 0.0, None),
            item(100.0, 3.0, 1.0, 0.0, None),
        ];
        assert_eq!(resolve_flexible_lengths(&grow, 400.0, 0.0), [150.0, 250.0]);
        let capped = [
            item(100.0, 1.0, 1.0, 0.0, Some(120.0)),
            item(100.0, 1.0, 1.0, 0.0, None),
        ];
        assert_eq!(
            resolve_flexible_lengths(&capped, 400.0, 0.0),
            [120.0, 280.0]
        );
        let shrink = [
            item(300.0, 0.0, 1.0, 0.0, None),
            item(100.0, 0.0, 1.0, 0.0, None),
        ];
        assert_eq!(resolve_flexible_lengths(&shrink, 200.0, 0.0), [150.0, 50.0]);
        // A sum of factors below 1 uses that fraction of the free space.
        let part = [item(100.0, 0.5, 1.0, 0.0, None)];
        assert_eq!(resolve_flexible_lengths(&part, 300.0, 0.0), [200.0]);
    }

    #[test]
    fn justify() {
        assert_eq!(justify_offsets("space-between", 30.0, 4), (0.0, 10.0));
        assert_eq!(justify_offsets("space-around", 40.0, 4), (5.0, 10.0));
        assert_eq!(justify_offsets("space-evenly", 50.0, 4), (10.0, 10.0));
        assert_eq!(justify_offsets("space-between", -5.0, 4), (0.0, 0.0));
        assert_eq!(content_offsets("end", 7.0, 2), (7.0, 0.0));
    }
}
