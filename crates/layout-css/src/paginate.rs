//! Pagination: the blocks of the body in pages, with the page model, the
//! named strings of each page and the crop marks.

use std::collections::{BTreeMap, HashMap, HashSet};

use omnidoc_css::{Stylesheet, UsedPage};
use omnidoc_layout::{BorderStyle, EdgeSide, Item, Page, Pages, RuleItem};
use omnidoc_render::Rgba8;

use crate::boxtree::{BoxKind, BoxNode, PositionKind};
use crate::engine::Engine;
use crate::fragment::{translate_items, BorderEdge, FragId, Fragment, PositionedInfo};
use crate::geom::{is_auto, len_or_zero, used_edges};
use crate::split::{is_avoid_break, is_forced_break, total_growth, SplitGrowth, SplitResult};

/// The inset of the page in its media box when it has marks and no bleed.
const DEFAULT_MARK_INSET: f64 = 8.0;

/// How to paginate a document.
#[derive(Clone, Default)]
pub struct PagedConfig<'a> {
    /// False: one page of the height of the content.
    pub paged: bool,
    /// The page size if no `@page` rule gives one.
    pub fallback_w: f64,
    pub fallback_h: f64,
    /// The caller gave the size: it wins over the `@page` size of pages
    /// with no name.
    pub explicit_size: bool,
    /// The `@page` rules.
    pub pages: Stylesheet,
    /// The boxes with `position: running(name)`.
    pub running: Option<&'a BTreeMap<String, BoxNode>>,
    /// The separators of the footnote area ([`BoxNode::footnote`]).
    pub footnotes: FootnoteArea<'a>,
}

/// The separators above the footnotes at the foot of a page. A page with
/// no footnotes has no separator.
#[derive(Clone, Copy, Default)]
pub struct FootnoteArea<'a> {
    /// The block above the notes of a page; `None`: no separator.
    pub separator: Option<&'a BoxNode>,
    /// The block above the notes of a page whose first note continues from
    /// the page before; `None`: the separator.
    pub continuation: Option<&'a BoxNode>,
}

/// The geometry of one page.
#[derive(Clone, Default)]
pub(crate) struct PageGeom {
    pub page_w: f64,
    pub page_h: f64,
    pub margin_l: f64,
    pub margin_t: f64,
    pub content_w: f64,
    pub content_h: f64,
    pub used: UsedPage,
    /// The distance from the page to the edge of the media, on each side.
    pub bleed: f64,
}

impl PageGeom {
    fn media_w(&self) -> f64 {
        self.page_w + 2.0 * self.bleed
    }

    fn media_h(&self) -> f64 {
        self.page_h + 2.0 * self.bleed
    }
}

impl PagedConfig<'_> {
    fn resolve_page_geom(&self, i: usize, name: &str) -> PageGeom {
        let up = self.pages.resolve_page(i as i64, name, false);
        let mut g = PageGeom {
            page_w: self.fallback_w,
            page_h: self.fallback_h,
            ..Default::default()
        };
        if up.has_size && (!name.is_empty() || !self.explicit_size) {
            (g.page_w, g.page_h) = (up.width_pt, up.height_pt);
        }
        if up.has_rule {
            (g.margin_l, g.margin_t) = (up.margin_left, up.margin_top);
            g.content_w = g.page_w - up.margin_left - up.margin_right;
            g.content_h = g.page_h - up.margin_top - up.margin_bottom;
        }
        if g.content_w <= 0.0 {
            g.content_w = g.page_w;
        }
        if g.content_h <= 0.0 {
            g.content_h = g.page_h;
        }
        g.bleed = if up.bleed == 0.0 && !up.marks.is_empty() {
            DEFAULT_MARK_INSET
        } else {
            up.bleed
        };
        g.used = up;
        g
    }
}

/// The blocks of one page; `top` is the Y of the page top in the layout.
#[derive(Debug, Clone, Default)]
pub(crate) struct PageBucket {
    pub top: f64,
    pub blocks: Vec<FragId>,
    /// The footnote bodies at the foot of the page, in order; the first can
    /// be the rest of a note of the page before.
    pub notes: Vec<FragId>,
    /// The first note continues from the page before.
    pub continued: bool,
}

/// The positioned fragments of one page, of the root and of the body.
#[derive(Debug, Clone, Default)]
struct PagePositioned {
    frags: Vec<FragId>,
    infos: Vec<PositionedInfo>,
    body_frags: Vec<FragId>,
    body_infos: Vec<PositionedInfo>,
}

impl PagePositioned {
    fn push(&mut self, frag: FragId, (info, on_body): (PositionedInfo, bool)) {
        if on_body {
            self.body_frags.push(frag);
            self.body_infos.push(info);
        } else {
            self.frags.push(frag);
            self.infos.push(info);
        }
    }
}

/// The fragments of the root box and of the body box of the laid-out
/// document, which each page copies.
#[derive(Debug, Clone, Copy)]
struct RootAndBody {
    root: FragId,
    body: FragId,
}

/// The named strings (`string-set`) of one page.
#[derive(Debug, Clone, Default)]
pub(crate) struct PageStrings {
    /// The values at the start of the page.
    start: HashMap<String, String>,
    /// The first value that the page sets, for each name that it sets.
    first: HashMap<String, String>,
    /// The values at the end of the page.
    last: HashMap<String, String>,
}

impl PageStrings {
    /// The value of `string(name, keyword)`.
    pub(crate) fn value(&self, name: &str, keyword: &str) -> &str {
        let found = match keyword {
            "first" => self.first.get(name).or(self.start.get(name)),
            "start" => self.start.get(name),
            "first-except" => self.first.get(name),
            _ => self.last.get(name),
        };
        found.map_or("", String::as_str)
    }

    /// Strings whose value at the end of the page is `last`.
    #[cfg(test)]
    pub(crate) fn with_last(last: &[(&str, &str)]) -> PageStrings {
        PageStrings {
            last: last
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
            ..Default::default()
        }
    }
}

/// The text of a box and its subtree.
fn box_text(b: &BoxNode, out: &mut String) {
    if b.kind == BoxKind::Text {
        out.push_str(&b.text);
    } else {
        b.children.iter().for_each(|c| box_text(c, out));
    }
}

fn page_for_y(y: f64, buckets: &[PageBucket]) -> usize {
    buckets
        .iter()
        .take_while(|b| b.top <= y)
        .count()
        .saturating_sub(1)
}

/// A contiguous run of body blocks with one `page` name.
struct PageRun<'a> {
    name: &'a str,
    start: usize,
    end: usize,
}

/// Removes the bottom border of a root or body copy that is not on the
/// last page, and makes it reach the page bottom.
fn slice_wrapper_for_page(w: &mut Fragment, last_page: bool, content_h: f64) {
    if last_page {
        return;
    }
    w.border[EdgeSide::Bottom as usize] = BorderEdge::default();
    if w.y + w.h < content_h {
        w.h = content_h - w.y;
    }
}

fn has_decoration(f: &Fragment) -> bool {
    f.background.a > 0
        || f.border
            .iter()
            .any(|e| e.width > 0.0 && e.style != BorderStyle::None)
}

const MARK_THICKNESS: f64 = 0.5;
const MARK_LENGTH: f64 = 6.0;
const MARK_GAP: f64 = 2.0;

/// The crop marks and the registration crosses of `marks`, around the
/// page in its media box.
fn append_crop_marks(items: &mut Vec<Item>, g: &PageGeom) {
    let want = |mark: &str| g.used.marks.split_whitespace().any(|m| m == mark);
    let b = g.bleed;
    let (left, top, right, bottom) = (b, b, b + g.page_w, b + g.page_h);
    let mut rule = |x: f64, y: f64, w: f64, h: f64| {
        let color = Rgba8::new(0, 0, 0, 255);
        items.push(Item::Background(RuleItem {
            x_pt: x,
            y_pt: y,
            w_pt: w,
            h_pt: h,
            color,
            ..Default::default()
        }));
    };
    let (t, l, gap) = (MARK_THICKNESS, MARK_LENGTH, MARK_GAP);
    if want("crop") {
        // At each corner: one mark beside it and one above or below it.
        rule(left - gap - l, top, l, t);
        rule(left, top - gap - l, t, l);
        rule(right + gap, top, l, t);
        rule(right - t, top - gap - l, t, l);
        rule(left - gap - l, bottom - t, l, t);
        rule(left, bottom + gap, t, l);
        rule(right + gap, bottom - t, l, t);
        rule(right - t, bottom + gap, t, l);
    }
    if want("cross") {
        // A cross at the middle of each side, in the bleed.
        let (cx, cy, half) = ((left + right) / 2.0, (top + bottom) / 2.0, l / 2.0);
        for mid_y in [top - b / 2.0, bottom + b / 2.0] {
            rule(cx - half, mid_y - t / 2.0, l, t);
            rule(cx - t / 2.0, mid_y - half, t, l);
        }
        for mid_x in [left - b / 2.0, right + b / 2.0] {
            rule(mid_x - half, cy - t / 2.0, l, t);
            rule(mid_x - t / 2.0, cy - half, t, l);
        }
    }
}

impl<'a> Engine<'a> {
    /// Lays out a box tree in pages of one size, with no margins. With
    /// `page_h` 0 or below: one page of the height of the content.
    pub fn layout_paged(&mut self, root: &'a BoxNode, viewport_w: f64, page_h: f64) -> Pages {
        self.set_margin_base(root);
        if page_h <= 0.0 {
            return self.layout(root, viewport_w);
        }
        self.set_icb_height(page_h);
        let frag = self.layout_tree(root, viewport_w);
        let Some(body) = self.body_with_blocks(frag) else {
            return Pages {
                pages: vec![self.frags.page(frag, viewport_w, page_h)],
                ..Default::default()
            };
        };
        let cb_width = self.content_width(body, viewport_w);
        let buckets = self.bucket_document(frag, body, page_h, cb_width);
        let positioned = self.split_positioned_by_page(frag, &buckets, &|_| page_h);
        let floats = self.split_floats_by_page(frag, &buckets);
        let geom = PageGeom {
            page_w: viewport_w,
            page_h,
            content_w: viewport_w,
            content_h: page_h,
            ..Default::default()
        };
        let pages = self.assemble_pages(
            RootAndBody { root: frag, body },
            &buckets,
            positioned,
            floats,
            &|_| geom.clone(),
            None,
        );
        Pages {
            pages,
            ..Default::default()
        }
    }

    /// Lays out a box tree in pages, with the `@page` rules of `cfg`: page
    /// sizes, margins, named pages, margin boxes, marks and bleed.
    pub fn layout_paged_doc(&mut self, root: &'a BoxNode, cfg: &PagedConfig<'a>) -> Pages {
        self.set_margin_base(root);
        self.footnote_area = cfg.footnotes;
        if !cfg.paged {
            return self.layout(root, cfg.fallback_w);
        }
        let g0 = cfg.resolve_page_geom(0, "");
        // The initial containing block is the page area of the first page
        // (CSS Paged Media 3 §3.3).
        self.set_icb_height(g0.content_h);
        let base = self.layout_tree(root, g0.content_w);
        let Some(body) = self.body_with_blocks(base) else {
            let mut page = self.frags.page(base, g0.page_w, g0.page_h);
            self.append_margin_boxes(
                &mut page.items,
                &g0,
                0,
                1,
                &PageStrings::default(),
                cfg.running,
            );
            return Pages {
                pages: vec![page],
                ..Default::default()
            };
        };
        let runs = self.group_runs(&self.fr(body).children);
        if let [PageRun { name: "", .. }] = runs[..] {
            let cb_width = self.content_width(body, g0.content_w);
            let buckets = self.bucket_document(base, body, g0.content_h, cb_width);
            let positioned = self.split_positioned_by_page(base, &buckets, &|i| {
                cfg.resolve_page_geom(i, "").content_h
            });
            let floats = self.split_floats_by_page(base, &buckets);
            let pages = self.assemble_pages(
                RootAndBody { root: base, body },
                &buckets,
                positioned,
                floats,
                &|i| cfg.resolve_page_geom(i, ""),
                cfg.running,
            );
            return Pages {
                pages,
                ..Default::default()
            };
        }
        Pages {
            pages: self.paginate_runs(root, base, cfg, &runs),
            ..Default::default()
        }
    }

    /// The body fragment (the last child of the root), if it has children.
    fn body_with_blocks(&self, root: FragId) -> Option<FragId> {
        self.fr(root)
            .children
            .last()
            .copied()
            .filter(|b| !self.fr(*b).children.is_empty())
    }

    fn content_width(&self, id: FragId, cb_width: f64) -> f64 {
        let f = self.fr(id);
        let Some(node) = f.node else { return f.w };
        (f.w - used_edges(node, cb_width).insets_x()).max(0.0)
    }

    fn used_top_margin(&self, id: FragId, cb_width: f64) -> f64 {
        self.fr(id).node.map_or(0.0, |b| used_edges(b, cb_width).mt)
    }

    /// The Y of the bottom of the wrappers (root, body) that have a bottom
    /// border: the last page keeps room for it.
    fn wrapper_decoration_bottom(&self, wrappers: &[FragId]) -> f64 {
        wrappers.iter().map(|w| self.fr(*w)).fold(0.0, |bottom, f| {
            let e = f.border[EdgeSide::Bottom as usize];
            if e.width > 0.0 && e.style != BorderStyle::None {
                bottom.max(f.y + f.h)
            } else {
                bottom
            }
        })
    }

    /// The buckets of a document that is one run: the first page starts at
    /// the top of a root or body that has a background or a border.
    fn bucket_document(
        &mut self,
        root: FragId,
        body: FragId,
        page_h: f64,
        cb_width: f64,
    ) -> Vec<PageBucket> {
        let blocks = self.fr(body).children.clone();
        let wrapper_bottom = self.wrapper_decoration_bottom(&[root, body]);
        let (mut buckets, grown) =
            self.bucket_blocks_growing(&blocks, page_h, cb_width, wrapper_bottom);
        let floats = self.fr(root).floats.clone();
        self.apply_split_growth(&grown, &floats, &[root, body]);
        self.start_at_wrapper_top(&mut buckets, &[root, body]);
        self.start_at_root_extras(&mut buckets, root);
        buckets
    }

    fn start_at_wrapper_top(&self, buckets: &mut [PageBucket], wrappers: &[FragId]) {
        if let Some(first) = buckets.first_mut() {
            for w in wrappers
                .iter()
                .map(|w| self.fr(*w))
                .filter(|f| has_decoration(f))
            {
                first.top = first.top.min(w.y);
            }
        }
    }

    fn apply_split_growth(
        &mut self,
        grown: &[SplitGrowth],
        floats: &[FragId],
        wrappers: &[FragId],
    ) {
        for g in grown {
            for &float in floats {
                if self.fr(float).y >= g.at - 0.5 {
                    self.frags.translate(float, 0.0, g.dy);
                }
            }
            for &w in wrappers {
                self.frags.0[w].h += g.dy;
            }
        }
    }

    fn widows_orphans(&self, id: FragId) -> (i64, i64) {
        let at_least_one = |v: i64| if v < 1 { 2 } else { v };
        self.fr(id).node.map_or((2, 2), |b| {
            (at_least_one(b.style.widows), at_least_one(b.style.orphans))
        })
    }

    fn break_avoid_between(&self, prev: FragId, b: FragId) -> bool {
        is_avoid_break(self.break_after(prev)) || is_avoid_break(self.break_before(b))
    }

    /// A forced break before or after a block: on the block, or on the
    /// first (last) descendants at its top (bottom) edge.
    fn effective_breaks(&self, b: FragId) -> (bool, bool) {
        let mut before = is_forced_break(self.break_before(b));
        let mut node = b;
        while let Some(first) = self.first_in_flow_child(node).filter(|_| !before) {
            before = is_forced_break(self.break_before(first));
            node = first;
        }
        let mut after = is_forced_break(self.break_after(b));
        let mut node = b;
        while let Some(last) = self.last_in_flow_child(node).filter(|_| !after) {
            after = is_forced_break(self.break_after(last));
            node = last;
        }
        (before, after)
    }

    /// Whether a fragment or its subtree has a spatial filter. A fragment
    /// with none is not searched again, and nor are the parts of its
    /// splits: the split of each page of a long table would walk all of its
    /// rest.
    fn split_has_spatial_filter(&mut self, id: FragId) -> bool {
        if self.no_spatial_filters.contains(&id) {
            return false;
        }
        let found = self.has_spatial_filter(id);
        if !found {
            self.no_spatial_filters.insert(id);
        }
        found
    }

    fn has_spatial_filter(&self, id: FragId) -> bool {
        self.split_visits(1);
        let f = self.fr(id);
        f.filter.iter().any(|func| func.is_spatial())
            || f.children
                .iter()
                .chain(&f.floats)
                .chain(&f.positioned)
                .any(|c| self.has_spatial_filter(*c))
    }

    /// Puts blocks in pages of height `page_h`: a block that does not fit
    /// goes to the next page, or is split. Gives the pages and the growth
    /// of the blocks that grew when they were split.
    fn bucket_blocks_growing(
        &mut self,
        blocks: &[FragId],
        page_h: f64,
        cb_width: f64,
        mut wrapper_bottom: f64,
    ) -> (Vec<PageBucket>, Vec<SplitGrowth>) {
        if blocks.is_empty() {
            return (vec![PageBucket::default()], Vec::new());
        }
        let mut grown: Vec<SplitGrowth> = Vec::new();
        let mut work = blocks.to_vec();
        let mut buckets: Vec<PageBucket> = Vec::new();
        let mut cur = PageBucket::default();
        let mut prev_block: Option<FragId> = None;
        let mut spatial_warned = false;
        let mut i = 0;
        while i < work.len() {
            let b = work[i];
            let (forced_before, forced_after) = self.effective_breaks(b);
            let (by, bh) = (self.fr(b).y, self.fr(b).h);
            // The last block keeps room for the bottom border of the
            // wrappers.
            let is_last = i == work.len() - 1;
            let reserve_at = |cur: &PageBucket, wrapper_bottom: f64| {
                if wrapper_bottom > 0.0 && is_last && (by + bh) - cur.top <= page_h {
                    (wrapper_bottom - (by + bh)).max(0.0)
                } else {
                    0.0
                }
            };
            let reserve = reserve_at(&cur, wrapper_bottom);
            // The footnotes of the page with those of this block.
            let b_notes = self.notes_in(b, cb_width);
            let notes_h = self.notes_need(&cur, &b_notes, cb_width);
            let mut overflow =
                !cur.blocks.is_empty() && (by + bh + reserve) - cur.top > page_h - notes_h;
            // `break-*: avoid`: the blocks of a chain go to the next page
            // together, if they fit there.
            if overflow
                && !forced_before
                && cur.blocks.len() >= 2
                && prev_block.is_some_and(|p| self.break_avoid_between(p, b))
            {
                let mut run_start = cur.blocks.len() - 1;
                while run_start > 0
                    && self.break_avoid_between(cur.blocks[run_start - 1], cur.blocks[run_start])
                {
                    run_start -= 1;
                }
                if run_start >= 1 {
                    let first = cur.blocks[run_start];
                    if (by + bh) - self.fr(first).y <= page_h {
                        let moved = cur.blocks.split_off(run_start);
                        let top = self.fr(first).y - self.used_top_margin(first, cb_width);
                        let mut moved_notes = Vec::new();
                        for &m in &moved {
                            moved_notes.extend(self.notes_in(m, cb_width));
                        }
                        cur.notes.retain(|n| !moved_notes.contains(n));
                        let next = PageBucket {
                            top,
                            blocks: moved,
                            ..PageBucket::default()
                        };
                        self.close_page(&mut buckets, &mut cur, next, page_h);
                        cur.notes.extend(moved_notes);
                        overflow = false;
                    } else {
                        self.log("css pagination: break-*: avoid chain could not be kept together (exceeds a page); breaking");
                    }
                }
            }
            // The split of this block, if there is one: at a forced break
            // in it, or at the page bottom.
            let splittable = self.line_splittable(b);
            let mut split: Option<SplitResult> = None;
            if splittable {
                split = self.split_at_forced_break(b);
                if split.is_some() {
                    if forced_before && !cur.blocks.is_empty() {
                        self.close_page(&mut buckets, &mut cur, PageBucket::default(), page_h);
                    }
                    if cur.blocks.is_empty() {
                        cur.top = by;
                    }
                }
            }
            if split.is_none() && overflow && !forced_before && !cur.blocks.is_empty() && splittable
            {
                let (widows, orphans) = self.widows_orphans(b);
                let limit = self.split_limit(&cur, b, page_h - reserve, cb_width);
                let res = self.split_any_block_for_page(b, limit, widows, orphans);
                split = res.parts().is_some().then_some(res);
            }
            if split.is_none() {
                if (forced_before || overflow) && !cur.blocks.is_empty() {
                    self.close_page(&mut buckets, &mut cur, PageBucket::default(), page_h);
                }
                if cur.blocks.is_empty() {
                    cur.top = if overflow && !forced_before {
                        by - self.used_top_margin(b, cb_width)
                    } else {
                        by
                    };
                }
                let reserve = reserve_at(&cur, wrapper_bottom);
                let notes_h = self.notes_need(&cur, &b_notes, cb_width);
                if cur.blocks.is_empty()
                    && splittable
                    && (by + bh + reserve) - cur.top > page_h - notes_h
                {
                    let (widows, orphans) = self.widows_orphans(b);
                    let limit = self.split_limit(&cur, b, page_h - reserve, cb_width);
                    let res = self.split_any_block_for_page(b, limit, widows, orphans);
                    split = res.parts().is_some().then_some(res);
                }
            }
            if let Some(res) = split {
                let (head, tail) = res.parts().expect("a split has two parts");
                if !spatial_warned
                    && (self.split_has_spatial_filter(head) || self.split_has_spatial_filter(tail))
                {
                    spatial_warned = true;
                    self.log("css pagination: a spatial CSS filter (blur/drop-shadow) was split across a page break; each page's slice is filtered on its own, so the seam differs from an unbroken render");
                }
                cur.blocks.push(head);
                let head_notes = self.notes_in(head, cb_width);
                cur.notes.extend(head_notes);
                // The top edge of the tail is at the page top.
                let top = self.fr(tail).y;
                let next = PageBucket {
                    top,
                    ..PageBucket::default()
                };
                self.close_page(&mut buckets, &mut cur, next, page_h);
                work.insert(i + 1, tail);
                let dy = total_growth(&res.grow);
                if dy > 0.0 {
                    self.frags.shift_all(&work[i + 2..], dy);
                    grown.extend(res.grow);
                    if wrapper_bottom > 0.0 {
                        wrapper_bottom += dy;
                    }
                }
                prev_block = Some(head);
                i += 1;
                continue;
            }
            if cur.blocks.is_empty() && bh > page_h {
                self.log(format!("css pagination: block taller than page ({bh:.0}pt > {page_h:.0}pt); overflowing, not splitting"));
            }
            cur.blocks.push(b);
            cur.notes.extend(b_notes);
            prev_block = Some(b);
            if forced_after {
                self.close_page(&mut buckets, &mut cur, PageBucket::default(), page_h);
            }
            i += 1;
        }
        // The rest of the notes goes on pages of its own.
        while !cur.blocks.is_empty() || !cur.notes.is_empty() {
            let top = cur.top;
            let next = PageBucket {
                top,
                ..PageBucket::default()
            };
            self.close_page(&mut buckets, &mut cur, next, page_h);
        }
        if buckets.is_empty() {
            buckets.push(PageBucket::default());
        }
        (buckets, grown)
    }

    /// The page of each block and of its descendants.
    fn block_pages(&self, buckets: &[PageBucket]) -> HashMap<FragId, usize> {
        let mut pages = HashMap::new();
        for (page, bucket) in buckets.iter().enumerate() {
            let mut stack = bucket.blocks.clone();
            while let Some(f) = stack.pop() {
                pages.insert(f, page);
                stack.extend(&self.fr(f).children);
            }
        }
        pages
    }

    fn is_fixed(&self, id: FragId) -> bool {
        self.fr(id)
            .node
            .is_some_and(|b| b.position == PositionKind::Fixed)
    }

    /// The positioned fragments of the root and of the body (a positioned
    /// body owns those of its containing block), with the parts of each
    /// that a page break split (rule fragment-relative-split). The flag is
    /// true for a fragment of the body.
    fn positioned_leaves(&self, root: FragId) -> Vec<(FragId, (PositionedInfo, bool))> {
        let body = self.fr(root).children.last().copied();
        let owners = std::iter::once((root, false)).chain(body.map(|b| (b, true)));
        let mut out = Vec::new();
        for (owner, on_body) in owners {
            let f = self.fr(owner);
            for (i, &p) in f.positioned.iter().enumerate() {
                // A positioned body is on each page as its copy.
                if Some(p) == body {
                    continue;
                }
                let info = f.positioned_info.get(i).cloned().unwrap_or_default();
                let leaves = self.split_leaves(p).into_iter();
                out.extend(leaves.map(|l| (l, (info.clone(), on_body))));
            }
        }
        out
    }

    /// The positioned fragments of the root, for each page: with the block
    /// that has them; a fixed fragment on each page; the others on the
    /// page of their Y.
    fn split_positioned_by_page(
        &mut self,
        root: FragId,
        buckets: &[PageBucket],
        page_height_of: &dyn Fn(usize) -> f64,
    ) -> Vec<PagePositioned> {
        let mut out = vec![PagePositioned::default(); buckets.len()];
        let block_page = self.block_pages(buckets);
        for (frag, info) in self.positioned_leaves(root) {
            let mut assign = |page: usize, frag: FragId| out[page].push(frag, info.clone());
            if let Some(&page) = block_page.get(&frag) {
                assign(page, frag);
            } else if self.is_fixed(frag) {
                // A fixed fragment with `bottom` and no `top` is at the
                // bottom of each page.
                let s = &self
                    .fr(frag)
                    .node
                    .expect("a fixed fragment has a box")
                    .style;
                let bottom = (is_auto(s.top) && !is_auto(s.bottom))
                    .then(|| len_or_zero(s.bottom, s.font_size_pt, 0.0));
                for page in 0..buckets.len() {
                    let Some(bottom) = bottom else {
                        assign(page, frag);
                        continue;
                    };
                    let clone = self.clone_deep(frag, &mut HashMap::new());
                    let (y, h) = (self.fr(clone).y, self.fr(clone).h);
                    self.frags
                        .translate(clone, 0.0, page_height_of(page) - bottom - h - y);
                    assign(page, clone);
                }
            } else {
                let page = page_for_y(self.fr(frag).y, buckets);
                self.frags.translate(frag, 0.0, -buckets[page].top);
                assign(page, frag);
            }
        }
        out
    }

    fn split_floats_by_page(&mut self, root: FragId, buckets: &[PageBucket]) -> Vec<Vec<FragId>> {
        let mut out = vec![Vec::new(); buckets.len()];
        for float in self.fr(root).floats.clone() {
            let page = page_for_y(self.fr(float).y, buckets);
            self.frags.translate(float, 0.0, -buckets[page].top);
            out[page].push(float);
        }
        out
    }

    /// The named strings of each page.
    fn build_string_snapshots(&self, buckets: &[PageBucket]) -> Vec<PageStrings> {
        let mut running: HashMap<String, String> = HashMap::new();
        let mut out = Vec::with_capacity(buckets.len());
        for bucket in buckets {
            let start = running.clone();
            let mut first = HashMap::new();
            // In document order: a fragment, then its children.
            let mut stack: Vec<FragId> = bucket.blocks.iter().rev().copied().collect();
            while let Some(f) = stack.pop() {
                for e in self.fr(f).node.iter().flat_map(|b| &b.style.string_set) {
                    let mut value = e.prefix.clone();
                    if e.use_content {
                        box_text(self.fr(f).node.expect("the box of the entry"), &mut value);
                    }
                    value.push_str(&e.suffix);
                    first.entry(e.name.clone()).or_insert_with(|| value.clone());
                    running.insert(e.name.clone(), value);
                }
                stack.extend(self.fr(f).children.iter().rev());
            }
            out.push(PageStrings {
                start,
                first,
                last: running.clone(),
            });
        }
        out
    }

    /// The other children of the root than the body: they are before the
    /// body, so on the first page.
    fn root_extras(&self, root: FragId) -> Vec<FragId> {
        let children = &self.fr(root).children;
        children[..children.len().saturating_sub(1)].to_vec()
    }

    /// The first page starts at the top of the other children of the root.
    fn start_at_root_extras(&self, buckets: &mut [PageBucket], root: FragId) {
        if let Some(first) = buckets.first_mut() {
            for c in self.root_extras(root) {
                first.top = first.top.min(self.fr(c).y);
            }
        }
    }

    /// A copy of a wrapper (the root or the body) for one page, with no
    /// lists, moved by `dy` with its own content.
    fn wrapper_copy(&mut self, id: FragId, dy: f64, last_page: bool, content_h: f64) -> FragId {
        let mut copy = self.fr(id).clone();
        (
            copy.children,
            copy.positioned,
            copy.positioned_info,
            copy.floats,
        ) = Default::default();
        let copy = self.frags.push(copy);
        self.frags.translate(copy, 0.0, dy);
        slice_wrapper_for_page(&mut self.frags.0[copy], last_page, content_h);
        copy
    }

    /// The items of one page: a copy of the root with a copy of the body
    /// that has the blocks of the page; then the margin boxes and the
    /// marks. Each fragment of the page is moved one time: the other
    /// children of the root are on the first page only (rule
    /// paginate-root-children-once).
    fn page_items(
        &mut self,
        RootAndBody { root, body }: RootAndBody,
        bucket: &PageBucket,
        positioned: PagePositioned,
        floats: Vec<FragId>,
        g: &PageGeom,
        (first_page, last_page): (bool, bool),
    ) -> Page {
        let page_body = self.wrapper_copy(body, -bucket.top, last_page, g.content_h);
        let page_root = self.wrapper_copy(root, -bucket.top, last_page, g.content_h);
        let mut children = if first_page {
            self.root_extras(root)
        } else {
            Vec::new()
        };
        self.frags.shift_all(&children, -bucket.top);
        self.frags.shift_all(&bucket.blocks, -bucket.top);
        let b = &mut self.frags.0[page_body];
        b.children = bucket.blocks.clone();
        (b.positioned, b.positioned_info) = (positioned.body_frags, positioned.body_infos);
        children.push(page_body);
        let body_x = self.fr(body).x
            + self.fr(body).node.map_or(0.0, |n| {
                let ed = used_edges(n, g.content_w);
                ed.bl + ed.pl
            });
        children.extend(self.place_notes(bucket, g.content_h, body_x));
        // A positioned body is in the positioned list of the root: its copy
        // takes its place there. (With named pages the body can be of
        // another layout than the root; the place is that of the body of
        // the root.)
        let root_f = self.fr(root);
        let root_body = root_f.children.last().copied();
        let body_entry = self.fr(body).is_positioned.then(|| {
            let i = root_f.positioned.iter().position(|&p| Some(p) == root_body);
            let info = i.and_then(|i| root_f.positioned_info.get(i).cloned());
            (i.unwrap_or(0), info.unwrap_or_default())
        });
        let (mut frags, mut infos) = (positioned.frags, positioned.infos);
        if let Some((i, info)) = body_entry {
            let i = i.min(frags.len());
            frags.insert(i, page_body);
            infos.insert(i, info);
        }
        let r = &mut self.frags.0[page_root];
        r.children = children;
        (r.positioned, r.positioned_info, r.floats) = (frags, infos, floats);
        self.frags
            .translate(page_root, g.margin_l + g.bleed, g.margin_t + g.bleed);
        self.frags.page(page_root, g.media_w(), g.media_h())
    }

    fn finish_page(
        &mut self,
        page: &mut Page,
        g: &PageGeom,
        index: usize,
        count: usize,
        strings: &PageStrings,
        running: Option<&'a BTreeMap<String, BoxNode>>,
    ) {
        let before = page.items.len();
        self.append_margin_boxes(&mut page.items, g, index, count, strings, running);
        if g.bleed != 0.0 {
            translate_items(&mut page.items[before..], g.bleed, g.bleed);
        }
        append_crop_marks(&mut page.items, g);
    }

    fn assemble_pages(
        &mut self,
        tree: RootAndBody,
        buckets: &[PageBucket],
        positioned: Vec<PagePositioned>,
        floats: Vec<Vec<FragId>>,
        geom_of: &dyn Fn(usize) -> PageGeom,
        running: Option<&'a BTreeMap<String, BoxNode>>,
    ) -> Vec<Page> {
        let snapshots = self.build_string_snapshots(buckets);
        let count = buckets.len();
        let mut pages = Vec::with_capacity(count);
        for (i, (positioned, floats)) in positioned.into_iter().zip(floats).enumerate() {
            let g = geom_of(i);
            let ends = (i == 0, i == count - 1);
            let mut page = self.page_items(tree, &buckets[i], positioned, floats, &g, ends);
            self.finish_page(&mut page, &g, i, count, &snapshots[i], running);
            pages.push(page);
        }
        pages
    }

    fn group_runs(&self, blocks: &[FragId]) -> Vec<PageRun<'a>> {
        let name = |id: FragId| self.fr(id).node.map_or("", |b| b.style.page.as_str());
        let mut runs: Vec<PageRun<'a>> = Vec::new();
        for (i, &b) in blocks.iter().enumerate() {
            match runs.last_mut().filter(|r| r.name == name(b)) {
                Some(run) => run.end = i + 1,
                None => runs.push(PageRun {
                    name: name(b),
                    start: i,
                    end: i + 1,
                }),
            }
        }
        runs
    }

    /// The boxes of blocks and of their subtrees.
    fn owned_boxes(&self, blocks: &[FragId]) -> HashSet<*const BoxNode> {
        let mut owned = HashSet::new();
        let mut stack: Vec<&BoxNode> = blocks.iter().filter_map(|b| self.fr(*b).node).collect();
        while let Some(b) = stack.pop() {
            if owned.insert(b as *const BoxNode) {
                stack.extend(&b.children);
            }
        }
        owned
    }

    /// Pagination with named pages: each run of blocks with one page name
    /// has its own page geometry, and a layout at the width of that page.
    fn paginate_runs(
        &mut self,
        root: &'a BoxNode,
        base: FragId,
        cfg: &PagedConfig<'a>,
        runs: &[PageRun<'a>],
    ) -> Vec<Page> {
        struct RunBucket {
            bucket: PageBucket,
            geom: PageGeom,
            floats: Vec<FragId>,
            positioned: PagePositioned,
            body: FragId,
        }
        let body_of = |e: &Engine, frag: FragId| e.fr(frag).children.last().copied();
        let base_width = body_of(self, base).map_or(0.0, |b| {
            self.content_width(b, cfg.resolve_page_geom(0, "").content_w)
        });
        // The layouts, by content width.
        let mut layouts: Vec<(f64, FragId)> = Vec::new();
        let mut all: Vec<RunBucket> = Vec::new();
        let mut attributed: HashSet<FragId> = HashSet::new();
        for (ri, run) in runs.iter().enumerate() {
            let geom = cfg.resolve_page_geom(0, run.name);
            let w = geom.content_w;
            let frag = match layouts.iter().find(|l| l.0 == w) {
                Some(found) => found.1,
                None => {
                    let frag = if (w - base_width).abs() < 0.01 {
                        base
                    } else {
                        self.layout_tree(root, w)
                    };
                    layouts.push((w, frag));
                    frag
                }
            };
            let Some(body) = body_of(self, frag) else {
                continue;
            };
            let blocks = self.fr(body).children.clone();
            if run.end > blocks.len() {
                continue;
            }
            let run_blocks = &blocks[run.start..run.end];
            let cb = self.content_width(body, w);
            let wrapper_bottom = if ri == runs.len() - 1 {
                self.wrapper_decoration_bottom(&[frag, body])
            } else {
                0.0
            };
            let (mut buckets, grown) =
                self.bucket_blocks_growing(run_blocks, geom.content_h, cb, wrapper_bottom);
            self.apply_split_growth(&grown, &[], &[body]);
            if all.is_empty() {
                self.start_at_wrapper_top(&mut buckets, &[frag, body]);
                self.start_at_root_extras(&mut buckets, base);
            }
            // The floats and positioned fragments of the boxes of the run.
            let owned = self.owned_boxes(run_blocks);
            let owns = |e: &Engine, f: FragId| {
                e.fr(f)
                    .node
                    .is_some_and(|b| owned.contains(&(b as *const BoxNode)))
            };
            let own_floats: Vec<FragId> = self
                .fr(frag)
                .floats
                .iter()
                .copied()
                .filter(|f| owns(self, *f))
                .collect();
            attributed.extend(&own_floats);
            self.apply_split_growth(&grown, &own_floats, &[]);
            let mut run_floats = vec![Vec::new(); buckets.len()];
            for &float in &own_floats {
                let page = page_for_y(self.fr(float).y, &buckets);
                let clone = self.clone_deep(float, &mut HashMap::new());
                self.frags.translate(clone, 0.0, -buckets[page].top);
                run_floats[page].push(clone);
            }
            let mut run_positioned = vec![PagePositioned::default(); buckets.len()];
            let block_page = self.block_pages(&buckets);
            for (p, info) in self.positioned_leaves(frag) {
                let pages = if let Some(&page) = block_page.get(&p) {
                    run_positioned[page].push(p, info);
                    continue;
                } else if !owns(self, p) {
                    continue;
                } else if self.is_fixed(p) {
                    0..buckets.len()
                } else {
                    let page = page_for_y(self.fr(p).y, &buckets);
                    page..page + 1
                };
                for page in pages {
                    let clone = self.clone_deep(p, &mut HashMap::new());
                    self.frags.translate(clone, 0.0, -buckets[page].top);
                    run_positioned[page].push(clone, info.clone());
                }
            }
            for ((bucket, floats), positioned) in
                buckets.into_iter().zip(run_floats).zip(run_positioned)
            {
                all.push(RunBucket {
                    bucket,
                    geom: geom.clone(),
                    floats,
                    positioned,
                    body,
                });
            }
        }
        for &(w, frag) in &layouts {
            for float in self
                .fr(frag)
                .floats
                .iter()
                .filter(|f| !attributed.contains(f))
            {
                self.log(format!(
                    "css layout: page-root float attributed to no run (body-direct or nil-Box), painted on no page (width={w:.0}, box={:?})",
                    self.fr(*float).node.map(|b| b.sem_tag)
                ));
            }
        }
        if all.is_empty() {
            let g0 = cfg.resolve_page_geom(0, "");
            return vec![Page {
                width_pt: g0.page_w,
                height_pt: g0.page_h,
                items: Vec::new(),
            }];
        }
        let buckets: Vec<PageBucket> = all.iter().map(|r| r.bucket.clone()).collect();
        let snapshots = self.build_string_snapshots(&buckets);
        let count = all.len();
        let mut pages = Vec::with_capacity(count);
        for (i, run) in all.into_iter().enumerate() {
            let tree = RootAndBody {
                root: base,
                body: run.body,
            };
            let mut page = self.page_items(
                tree,
                &run.bucket,
                run.positioned,
                run.floats,
                &run.geom,
                (i == 0, i == count - 1),
            );
            self.finish_page(&mut page, &run.geom, i, count, &snapshots[i], cfg.running);
            pages.push(page);
        }
        pages
    }
}
