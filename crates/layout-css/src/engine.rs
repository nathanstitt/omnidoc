//! The layout engine: block layout, floats and positioning, with the
//! filters and box shadows of a box.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use omnidoc_filtereffects::Function;
use omnidoc_layout::{BorderItem, BorderStyle, Pages};
use omnidoc_layout_font::FaceCache;
use omnidoc_render::Rgba8;
use omnidoc_resource::ResourceLoader;

use crate::boxtree::{BoxKind, BoxNode, DisplayKind, FloatKind, FormattingContext, PositionKind};
use crate::floats::FloatContext;
use crate::fragment::{
    shift_lines, BorderEdge, FragId, Fragment, Frags, LineFragment, PositionedInfo, ShadowSpec,
};
use crate::geom::*;
use crate::images::ImageCache;
use crate::inline_layout::LineArea;

/// The min-content and max-content widths of a box, when they are known.
#[derive(Default, Clone, Copy)]
pub(crate) struct MinMaxContent {
    pub min: Option<f64>,
    pub max: Option<f64>,
}

/// The layout of one box tree. The fragments are in [`Engine::frags`].
pub struct Engine<'a> {
    pub(crate) faces: Arc<FaceCache>,
    pub(crate) images: ImageCache<'a>,
    pub(crate) svgs: crate::svg::SvgCache<'a>,
    /// The author stylesheets of the document: they reach the content of
    /// an inline `<svg>`.
    pub(crate) author_sheets: Vec<omnidoc_css::Stylesheet>,
    pub(crate) measures: HashMap<*const BoxNode, MinMaxContent>,
    warned: HashSet<&'static str>,
    /// A definite height that a flex or grid container gives to an item
    /// for one layout. The style of the box does not change.
    height_overrides: HashMap<*const BoxNode, f64>,
    /// The style that page margin boxes start from: the font and colour of
    /// the root box. `None` before a paged layout.
    pub(crate) margin_base: Option<omnidoc_css::ComputedStyle>,
    /// The font size of the root box, for `rem`.
    pub(crate) root_font_size_pt: f64,
    /// The content height of the containing block of the boxes in the flow
    /// that is laid out, if it is definite: the basis of a percentage
    /// height (CSS 2.1 §10.5).
    pub(crate) cb_height: Option<f64>,
    /// The height of the initial containing block: the page area in a
    /// paged layout; `None` in one page of the height of the content.
    pub(crate) icb_height: Option<f64>,
    /// The head and the tail of each fragment that a page break split.
    pub(crate) split_parts: HashMap<FragId, (FragId, FragId)>,
    /// The fragments and collapsed borders that the page splits visited
    /// one by one. A test checks that the split of a long table into pages
    /// is linear in its rows.
    pub(crate) split_work: Cell<usize>,
    /// Fragments with no forced break in their subtree, and the parts of
    /// their splits: the page split does not search them again.
    pub(crate) no_forced_breaks: HashSet<FragId>,
    /// Fragments with no spatial filter in their subtree, and the parts of
    /// their splits.
    pub(crate) no_spatial_filters: HashSet<FragId>,
    /// For a table: its border facts, if its rows split in time that
    /// follows the rows of the page (see `Engine::sorted_table`); `None` if
    /// not.
    pub(crate) sorted_tables: HashMap<FragId, Option<crate::split::SortedTable>>,
    /// The count of the boxes that the layout started, in tree order: the
    /// tree order of a positioned fragment (`Fragment::tree_order`).
    tree_seq: u64,
    /// The separators of the footnotes of a paged layout.
    pub(crate) footnote_area: crate::paginate::FootnoteArea<'a>,
    /// The fragment of each footnote body, by its box and the width.
    pub(crate) note_frags: HashMap<(*const BoxNode, u64), FragId>,
    pub frags: Frags<'a>,
}

/// The owner of the containing block of absolutely positioned boxes: the
/// page, or a positioned box (its fragment is known after its layout).
#[derive(Clone, Copy, Default)]
pub(crate) struct PosCbOwner<'a> {
    pub frag: Option<FragId>,
    pub node: Option<&'a BoxNode>,
    pub is_page: bool,
}

impl<'a> PosCbOwner<'a> {
    pub(crate) const PAGE: PosCbOwner<'static> = PosCbOwner {
        frag: None,
        node: None,
        is_page: true,
    };

    fn of(node: &'a BoxNode) -> PosCbOwner<'a> {
        PosCbOwner {
            frag: None,
            node: Some(node),
            is_page: false,
        }
    }

    pub(crate) fn is_node(&self, b: &BoxNode) -> bool {
        self.node.is_some_and(|n| std::ptr::eq(n, b))
    }
}

/// An absolutely positioned box, which is laid out after the flow.
pub(crate) struct DeferredAbs<'a> {
    pub node: &'a BoxNode,
    pub cb: PosCbOwner<'a>,
    /// The grid area that is the containing block, if the owner of `cb`
    /// is a grid container (CSS Grid 2 §9.1).
    pub area: GridAreaCb,
    /// The place of the box in tree order (`Fragment::tree_order`): its
    /// layout comes after the flow that it is in.
    pub tree_order: u64,
    /// The self-alignment of a child of a grid container that is its
    /// containing block: in an axis whose two insets are `auto`, it aligns
    /// the box in its grid area.
    pub grid_align: Option<GridSelfAlign<'a>>,
}

/// The `justify-self` and `align-self` of an absolutely positioned child
/// of a grid container (`auto` is the `*-items` of the container), and the
/// directions that `start` and `self-start` follow.
#[derive(Clone, Copy)]
pub(crate) struct GridSelfAlign<'a> {
    pub justify: &'a str,
    pub align: &'a str,
    pub rtl: bool,
    pub self_rtl: bool,
    /// The grid container, and its fragment after its layout.
    pub grid: &'a BoxNode,
    pub grid_frag: Option<FragId>,
}

impl GridSelfAlign<'_> {
    /// The offsets of the margin box in its area, for the free space in
    /// each axis (CSS Box Alignment 3 §6.1). There is no `safe`
    /// alignment: a box larger than its area overflows at both sides for
    /// `center`.
    pub(crate) fn offsets(&self, free_x: f64, free_y: f64) -> (f64, f64) {
        (
            self_align_offset(self.justify, free_x, self.rtl, self.self_rtl),
            self_align_offset(self.align, free_y, false, false),
        )
    }
}

/// The offset of a box with the self-alignment `value` in an axis with
/// `free` space; `rtl` is the direction of the container and `self_rtl` of
/// the box (for `self-start`). `left` and `right` are for the inline axis.
pub(crate) fn self_align_offset(value: &str, free: f64, rtl: bool, self_rtl: bool) -> f64 {
    let at_end = match value {
        "center" => return free / 2.0,
        "end" | "flex-end" => !rtl,
        "self-start" => self_rtl,
        "self-end" => !self_rtl,
        "left" => false,
        "right" => true,
        // The fallback of `last baseline` is `safe end`: a box that is
        // larger than the space is at the start.
        "last baseline" => (!rtl && free > 0.0) || (rtl && free < 0.0),
        // `start`, `normal`, `stretch` (the size is not stretched) and
        // `baseline`.
        _ => rtl,
    };
    if at_end {
        free
    } else {
        0.0
    }
}

impl<'a> DeferredAbs<'a> {
    pub(crate) fn new(node: &'a BoxNode, cb: PosCbOwner<'a>, tree_order: u64) -> DeferredAbs<'a> {
        DeferredAbs {
            node,
            cb,
            area: GridAreaCb::default(),
            tree_order,
            grid_align: None,
        }
    }
}

/// The edges (left, top, right, bottom) of the grid area of an absolutely
/// positioned child of a grid container, from the content box of the
/// container. `None` is the padding edge of the container: the edge of an
/// `auto` line (CSS Grid 2 §9.1).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct GridAreaCb(pub [Option<f64>; 4]);

/// A relatively positioned fragment on its way to the nearest stacking
/// context, with the clips of the ancestors that it passed.
#[derive(Clone)]
pub(crate) struct PendingPos {
    pub frag: FragId,
    pub clip_chain: Vec<Rect>,
}

#[derive(Default)]
pub(crate) struct PositionedContext<'a> {
    pub deferred: Vec<DeferredAbs<'a>>,
}

/// The contexts that a block passes down to the boxes in its flow: the
/// float context, the list that collects the absolutely positioned boxes,
/// and the owner of their containing block.
pub(crate) struct FlowCtx<'f, 'a> {
    pub fc: &'f mut FloatContext,
    pub pos_ctx: &'f mut PositionedContext<'a>,
    pub pos_cb: PosCbOwner<'a>,
}

impl<'f, 'a> FlowCtx<'f, 'a> {
    /// Contexts in which the page is the containing block of the absolutely
    /// positioned boxes.
    pub(crate) fn page(fc: &'f mut FloatContext, pos_ctx: &'f mut PositionedContext<'a>) -> Self {
        FlowCtx {
            fc,
            pos_ctx,
            pos_cb: PosCbOwner::PAGE,
        }
    }

    /// A shorter borrow of the same contexts, for one call.
    pub(crate) fn reborrow(&mut self) -> FlowCtx<'_, 'a> {
        FlowCtx {
            fc: &mut *self.fc,
            pos_ctx: &mut *self.pos_ctx,
            pos_cb: self.pos_cb,
        }
    }
}

pub(crate) struct BlockResult {
    pub frag: FragId,
    /// The used margins, after the collapse with the first and last child.
    pub margin_top: f64,
    pub margin_bottom: f64,
    pub pending_positioned: Vec<PendingPos>,
}

/// The content of a box, with Y from the top of its content box.
#[derive(Default)]
pub(crate) struct Interior {
    pub children: Vec<FragId>,
    pub lines: Vec<LineFragment>,
    pub content_height: f64,
    /// The top margin of the first child and the bottom margin of the last
    /// child in the flow (block flow only).
    pub leading_margin: f64,
    pub trailing_margin: f64,
    /// The floats of the block formatting context of the box, if it makes
    /// one, and their lowest bottom.
    pub bfc_floats: Vec<FragId>,
    pub floats_bottom: f64,
    pub pending_positioned: Vec<PendingPos>,
    pub collapsed_borders: Vec<BorderItem>,
    pub header_bottom: f64,
    /// The width that the content wants (tables, inline grids); 0 for none.
    pub intrinsic_width: f64,
}

impl<'a> Engine<'a> {
    pub fn new(faces: Arc<FaceCache>, loader: Option<&'a dyn ResourceLoader>) -> Engine<'a> {
        Engine {
            faces,
            images: ImageCache::new(loader),
            svgs: crate::svg::SvgCache::new(loader),
            author_sheets: Vec::new(),
            measures: HashMap::new(),
            warned: HashSet::new(),
            height_overrides: HashMap::new(),
            margin_base: None,
            root_font_size_pt: 0.0,
            cb_height: None,
            icb_height: None,
            split_parts: HashMap::new(),
            split_work: Cell::new(0),
            no_forced_breaks: HashSet::new(),
            no_spatial_filters: HashSet::new(),
            sorted_tables: HashMap::new(),
            tree_seq: 0,
            footnote_area: Default::default(),
            note_frags: HashMap::new(),
            frags: Frags::default(),
        }
    }

    /// Gives the author stylesheets of the document (`BoxTree::author_sheets`).
    pub fn set_author_sheets(&mut self, sheets: Vec<omnidoc_css::Stylesheet>) {
        self.author_sheets = sheets;
    }

    /// The rectangle that an absolutely positioned child of a grid
    /// container is aligned in when its insets are `auto`: its containing
    /// block if the grid is that block (its grid area), else the content
    /// box of the grid (CSS Grid 2 §10.2). `None` if the grid has no
    /// fragment.
    fn static_rect(&self, ga: GridSelfAlign, owner: PosCbOwner, cb: Rect) -> Option<Rect> {
        if owner.is_node(ga.grid) {
            return Some(cb);
        }
        let f = &self.frags.0[ga.grid_frag?];
        let ed = used_edges(ga.grid, f.w);
        Some(Rect {
            x: f.x + ed.bl + ed.pl,
            y: f.y + ed.bt + ed.pt,
            w: (f.w - ed.insets_x()).max(0.0),
            h: (f.h - ed.insets_y()).max(0.0),
        })
    }

    /// The next number in tree order (`Fragment::tree_order`).
    pub(crate) fn next_tree_order(&mut self) -> u64 {
        self.tree_seq += 1;
        self.tree_seq
    }

    pub(crate) fn log(&self, message: impl AsRef<str>) {
        tracing::warn!("{}", message.as_ref());
    }

    /// Logs a message one time for a key.
    pub(crate) fn warn_once(&mut self, key: &'static str, message: impl FnOnce() -> String) {
        if self.warned.insert(key) {
            self.log(message());
        }
    }

    /// The `height` of a box: its style, or the height that its flex or
    /// grid container gave it.
    pub(crate) fn height_of(&self, b: &BoxNode) -> omnidoc_css::Length {
        match self.height_overrides.get(&(b as *const BoxNode)) {
            Some(h) => omnidoc_css::Length {
                value: *h,
                unit: omnidoc_css::LengthUnit::Px,
            },
            None => b.style.height,
        }
    }

    /// Sets the height of the initial containing block for the next layout
    /// of a tree: the page area of a paged layout.
    pub(crate) fn set_icb_height(&mut self, h: f64) {
        self.icb_height = (h > 0.0).then_some(h);
    }

    /// Runs a layout with `h` as the height of the containing block of the
    /// boxes that it lays out.
    pub(crate) fn with_cb_height<T>(
        &mut self,
        h: Option<f64>,
        f: impl FnOnce(&mut Self) -> T,
    ) -> T {
        let saved = std::mem::replace(&mut self.cb_height, h);
        let out = f(self);
        self.cb_height = saved;
        out
    }

    /// Runs a layout with the height of a box set to `h` points.
    pub(crate) fn with_definite_height<T>(
        &mut self,
        b: &BoxNode,
        h: f64,
        f: impl FnOnce(&mut Self) -> T,
    ) -> T {
        if h < 0.0 {
            return f(self);
        }
        let key = b as *const BoxNode;
        let prev = self.height_overrides.insert(key, h);
        let out = f(self);
        match prev {
            Some(p) => self.height_overrides.insert(key, p),
            None => self.height_overrides.remove(&key),
        };
        out
    }

    /// Lays out a box tree as one page of the width of the viewport and
    /// the height of the content.
    pub fn layout(&mut self, root: &'a BoxNode, viewport_w: f64) -> Pages {
        self.icb_height = None;
        let frag = self.layout_tree(root, viewport_w);
        let f = &self.frags.0[frag];
        let page = self.frags.page(frag, viewport_w, f.y + f.h);
        Pages {
            pages: vec![page],
            canvas_background: Rgba8::default(),
        }
    }

    /// Lays out a box tree; gives the fragment of the root.
    pub(crate) fn layout_tree(&mut self, root: &'a BoxNode, viewport_w: f64) -> FragId {
        self.root_font_size_pt = root.style.font_size_pt;
        self.cb_height = self.icb_height;
        let mut fc = FloatContext::new(0.0, viewport_w);
        let mut pos_ctx = PositionedContext::default();
        let flow = FlowCtx::page(&mut fc, &mut pos_ctx);
        let res = self.layout_block(root, viewport_w, 0.0, 0.0, 0.0, flow);
        let f = &mut self.frags.0[res.frag];
        // The root makes the first stacking context.
        f.is_bfc = true;
        f.is_stacking_context = true;
        if f.floats.is_empty() {
            f.floats = fc.fragments();
        }
        consume_pending_positioned(f, res.pending_positioned);
        let page_h = f.y + f.h;
        self.resolve_absolute(&mut pos_ctx, res.frag, viewport_w, page_h);
        res.frag
    }

    /// Lays out a block-level box. `origin_x` is the left of its containing
    /// block, `margin_top_edge_y` the Y of its top margin edge, and
    /// `band_origin_y` that Y in the coordinates of the float context.
    pub(crate) fn layout_block(
        &mut self,
        b: &'a BoxNode,
        cb_width: f64,
        origin_x: f64,
        margin_top_edge_y: f64,
        band_origin_y: f64,
        flow: FlowCtx<'_, 'a>,
    ) -> BlockResult {
        let FlowCtx {
            fc,
            pos_ctx,
            pos_cb,
        } = flow;
        // The number is taken before the descendants take theirs.
        let tree_order = self.next_tree_order();
        if b.kind == BoxKind::Replaced {
            let res = self.layout_block_replaced(b, cb_width, origin_x, margin_top_edge_y);
            self.frags.0[res.frag].tree_order = tree_order;
            return res;
        }
        let s = &*b.style;
        let mut ed = used_edges(b, cb_width);
        let mut content_w = resolve_content_width(b, cb_width, &ed);
        let mut border_w = content_w + ed.insets_x();
        resolve_auto_margins_x(b, cb_width, border_w, &mut ed);
        let content_x = origin_x + ed.ml + ed.bl + ed.pl;
        let child_band_origin = band_origin_y + ed.mt + ed.bt + ed.pt;
        let stacking = establishes_stacking_context(b);
        let child_pos_cb = if stacking { PosCbOwner::of(b) } else { pos_cb };
        let deferred_before = pos_ctx.deferred.len();
        let child_flow = FlowCtx {
            fc,
            pos_ctx: &mut *pos_ctx,
            pos_cb: child_pos_cb,
        };
        // The content height that `height` gives, if it is definite: the
        // containing block height of the children. An anonymous box is not
        // a basis of its own; its children use the basis of its parent.
        let height = self.height_of(b);
        let fixed_h = if is_anonymous(b) {
            None
        } else {
            resolve_fixed_height(b, height, self.cb_height, &ed)
        };
        let child_cb_h = if is_anonymous(b) {
            self.cb_height
        } else {
            fixed_h
        };
        let own_cb_h = self.cb_height;
        // The limits of an `auto` height.
        let auto_h =
            (fixed_h.is_none() && !is_anonymous(b)).then(|| HeightLimits::of(b, own_cb_h, &ed));
        let mut inner = self.with_cb_height(child_cb_h, |e| {
            e.layout_interior(
                b,
                content_w,
                content_x,
                child_band_origin,
                auto_h,
                child_flow,
            )
        });
        // A table and an inline grid shrink to their content.
        let shrinks =
            b.formatting == FormattingContext::Table || b.display == DisplayKind::InlineGrid;
        if inner.intrinsic_width > 0.0
            && shrinks
            && is_auto(s.width)
            && inner.intrinsic_width < content_w
        {
            content_w = inner.intrinsic_width;
            border_w = content_w + ed.insets_x();
        }

        // Margin collapse with the first and the last child (CSS 2.1 §8.3.1).
        let new_bfc = establishes_new_bfc(b);
        let mut margin_top = ed.mt;
        let mut leading_gap = inner.leading_margin;
        if !new_bfc && ed.bt == 0.0 && ed.pt == 0.0 {
            margin_top = collapse_margins(ed.mt, inner.leading_margin);
            leading_gap = 0.0;
        }
        let mut content_h = inner.content_height + leading_gap;
        let height_auto = fixed_h.is_none();
        let mut margin_bottom = ed.mb;
        if let Some(h) = fixed_h {
            content_h = h;
        } else if !new_bfc && ed.bb == 0.0 && ed.pb == 0.0 {
            margin_bottom = collapse_margins(ed.mb, inner.trailing_margin);
        } else {
            content_h += inner.trailing_margin;
        }
        content_h = content_h.max(0.0);
        if new_bfc && height_auto && inner.floats_bottom > content_h {
            content_h = inner.floats_bottom;
        }
        if height_auto && !is_anonymous(b) {
            content_h = clamp_auto_height(b, content_h, own_cb_h, &ed);
        }

        let border_h = content_h + ed.insets_y();
        let border_x = origin_x + ed.ml;
        let border_y = margin_top_edge_y + margin_top;
        let content_top_y = border_y + ed.bt + ed.pt;
        self.frags
            .shift_all(&inner.children, content_top_y + leading_gap);
        shift_lines(&mut inner.lines, content_top_y + leading_gap);

        let mut frag = Fragment {
            x: border_x,
            y: border_y,
            w: border_w,
            h: border_h,
            background: s.background_color,
            children: inner.children.into(),
            lines: inner.lines,
            debug_tag: debug_tag(b),
            node: Some(b),
            tree_order,
            ..Default::default()
        };
        (frag.filter, frag.filter_shadows) = self.filter_chain(b);
        frag.shadows = box_shadows(b);
        let layers = self.resolve_background_images(
            b,
            Rect {
                x: border_x,
                y: border_y,
                w: border_w,
                h: border_h,
            },
            &ed,
        );
        frag.bg_images = layers;
        frag.collapsed = inner.collapsed_borders.into();
        for border in &mut frag.collapsed {
            border.y_pt += content_top_y + leading_gap;
        }
        if inner.header_bottom > 0.0 {
            frag.header_bottom = inner.header_bottom + content_top_y + leading_gap;
        }
        frag.border = border_edges(b, &ed);
        frag.radii = used_radii(s, border_w, border_h);
        self.log_rounded_border_degradation(&frag);
        if clips(b) {
            frag.clips = true;
            frag.clip_rect = Rect {
                x: border_x + ed.bl,
                y: border_y + ed.bt,
                w: (border_w - ed.bl - ed.br).max(0.0),
                h: (border_h - ed.bt - ed.bb).max(0.0),
            };
            if s.overflow == "scroll" || s.overflow == "auto" {
                self.log(format!(
                    "css layout: overflow:{} clips like hidden (no scroll affordance in the single-tall-page model)",
                    s.overflow
                ));
            }
        }
        // CSS 2.1 §11.1.2: `clip` applies to absolutely positioned boxes only.
        if matches!(b.position, PositionKind::Absolute | PositionKind::Fixed) {
            frag.css_clip = s
                .clip
                .map(|sides| sides.map(|l| resolve_len(l, s.font_size_pt, 0.0)));
        }
        if new_bfc {
            frag.is_bfc = true;
            self.frags.shift_all(&inner.bfc_floats, content_top_y);
            frag.floats = inner.bfc_floats;
        }

        // The relatively positioned descendants stop at a stacking context;
        // through a box that clips, they take its clip with them.
        let mut bubble = inner.pending_positioned;
        if stacking {
            frag.is_stacking_context = true;
            for pp in bubble.drain(..) {
                frag.positioned_info.push(PositionedInfo {
                    cb_owned: frag.clips,
                    clip_chain: pp.clip_chain,
                });
                frag.positioned.push(pp.frag);
            }
        } else if frag.clips {
            for pp in &mut bubble {
                pp.clip_chain.insert(0, frag.clip_rect);
            }
        }
        let id = self.frags.push(frag);
        for ga in pos_ctx.deferred[deferred_before..]
            .iter_mut()
            .filter_map(|d| d.grid_align.as_mut())
        {
            if std::ptr::eq(ga.grid, b) && ga.grid_frag.is_none() {
                ga.grid_frag = Some(id);
            }
        }
        if stacking {
            for d in &mut pos_ctx.deferred[deferred_before..] {
                if d.cb.is_node(b) && d.cb.frag.is_none() {
                    d.cb.frag = Some(id);
                }
            }
        }
        BlockResult {
            frag: id,
            margin_top,
            margin_bottom,
            pending_positioned: bubble,
        }
    }

    /// Lays out the content of a box in its formatting context.
    /// `auto_h` is the limits of the content height when the height is
    /// `auto`.
    fn layout_interior(
        &mut self,
        b: &'a BoxNode,
        content_w: f64,
        content_x: f64,
        band_origin_y: f64,
        auto_h: Option<HeightLimits>,
        flow: FlowCtx<'_, 'a>,
    ) -> Interior {
        let FlowCtx {
            fc,
            pos_ctx,
            pos_cb,
        } = flow;
        let new_bfc = establishes_new_bfc(b);
        let mut own_fc = FloatContext::new(content_x, content_x + content_w);
        let (child_fc, child_band) = if new_bfc {
            (&mut own_fc, 0.0)
        } else {
            (fc, band_origin_y)
        };
        if b.style.writing_mode == "vertical-lr" {
            self.warn_once("css-writing-mode-vertical-lr-stacking", || {
                "css layout: writing-mode=vertical-lr lays out as vertical-rl; multi-line stacking direction is not implemented".into()
            });
        }
        let mut inner = match b.formatting {
            FormattingContext::Inline => {
                let area = LineArea {
                    content_w,
                    content_top_y: 0.0,
                    content_x,
                    band_origin_y: child_band,
                    fc: child_fc,
                };
                let (lines, content_height, children) = self.layout_inline(b, area);
                Interior {
                    lines,
                    children,
                    content_height,
                    ..Default::default()
                }
            }
            FormattingContext::Block => {
                let flow = FlowCtx {
                    fc: child_fc,
                    pos_ctx,
                    pos_cb,
                };
                self.layout_block_children(b, content_w, content_x, child_band, flow)
            }
            FormattingContext::Table => {
                self.layout_table(b, content_w, content_x, child_band, child_fc)
            }
            FormattingContext::Flex => {
                let flow = FlowCtx {
                    fc: child_fc,
                    pos_ctx,
                    pos_cb,
                };
                self.layout_flex(b, content_w, content_x, auto_h, flow)
            }
            FormattingContext::Grid => {
                let flow = FlowCtx {
                    fc: child_fc,
                    pos_ctx,
                    pos_cb,
                };
                self.layout_grid(b, content_w, content_x, auto_h, flow)
            }
        };
        if new_bfc {
            inner.bfc_floats = own_fc.fragments();
            inner.floats_bottom = own_fc.max_bottom();
        }
        inner
    }

    /// Lays out the block-level children of a box, top to bottom, with
    /// margin collapse between siblings.
    pub(crate) fn layout_block_children(
        &mut self,
        b: &'a BoxNode,
        content_w: f64,
        content_x: f64,
        band_origin_y: f64,
        mut flow: FlowCtx<'_, 'a>,
    ) -> Interior {
        let mut out = Interior::default();
        // The bottom margin and the border-box bottom of the last sibling.
        let (mut prev_bottom, mut prev_border) = (0.0f64, 0.0f64);
        let mut first = true;
        let mut cursor_y = 0.0f64;
        for child in &b.children {
            if !child.kind.is_block_level()
                && !(child.kind == BoxKind::Replaced && child.display.is_block_level_outer())
            {
                self.log("css layout: unexpected inline-level child in block formatting context; skipping");
                continue;
            }
            match child.position {
                PositionKind::Absolute => {
                    let d = DeferredAbs::new(child, flow.pos_cb, self.next_tree_order());
                    flow.pos_ctx.deferred.push(d);
                    continue;
                }
                PositionKind::Fixed => {
                    let d = DeferredAbs::new(child, PosCbOwner::PAGE, self.next_tree_order());
                    flow.pos_ctx.deferred.push(d);
                    continue;
                }
                _ => {}
            }
            if child.float != FloatKind::None {
                let mut float_top = cursor_y;
                if !first {
                    float_top = float_top.max(prev_border + prev_bottom);
                }
                self.place_float(
                    child,
                    content_w,
                    content_x,
                    band_origin_y + float_top,
                    flow.reborrow(),
                );
                continue;
            }
            let fc = &mut *flow.fc;
            let mut start_y = cursor_y;
            let clear = child.style.clear.as_str();
            if !clear.is_empty() && clear != "none" {
                start_y = start_y.max(fc.clear_y(clear, band_origin_y + cursor_y) - band_origin_y);
            }
            // A new block formatting context does not overlap a float: it
            // is narrower beside the float, or it goes below.
            let (mut child_origin_x, mut child_width) = (content_x, content_w);
            if establishes_new_bfc(child) {
                let h = bfc_child_band_height(child, content_w, self.cb_height);
                loop {
                    let left = fc.left_edge(band_origin_y + start_y, h);
                    let right = fc.right_edge(band_origin_y + start_y, h);
                    let avail = right - left;
                    if left <= content_x + 1e-6 && right >= content_x + content_w - 1e-6 {
                        break;
                    }
                    if avail >= child_width_for(child, content_w) + 1e-6
                        || avail >= content_w - 1e-6
                    {
                        (child_origin_x, child_width) = (left, avail);
                        break;
                    }
                    let next = fc.next_drop_y(band_origin_y + start_y, h) - band_origin_y;
                    if next <= start_y {
                        (child_origin_x, child_width) = (left, avail);
                        self.log("css layout: overflow\u{2260}visible box cannot fit beside a float; placed at the narrowed band");
                        break;
                    }
                    start_y = next;
                }
            }
            let floats_before = fc.floats.len();
            let res = self.layout_block(
                child,
                child_width,
                child_origin_x,
                0.0,
                band_origin_y + start_y,
                flow.reborrow(),
            );
            let fc = &mut *flow.fc;
            let border_top = if first {
                first = false;
                out.leading_margin = res.margin_top;
                start_y
            } else {
                // Clearance can put the box below the collapsed margin.
                (prev_border + collapse_margins(prev_bottom, res.margin_top)).max(start_y)
            };
            self.warn_collapse_through(child, &res);
            self.frags
                .translate(res.frag, 0.0, border_top - res.margin_top);
            if fc.floats.len() > floats_before {
                // The floats in the child were placed before its position
                // was final.
                let adjust = border_top - start_y - used_edges(child, child_width).mt;
                if adjust != 0.0 {
                    for float in &mut fc.floats[floats_before..] {
                        float.y += adjust;
                        if let Some(id) = float.frag {
                            self.frags.translate(id, 0.0, adjust);
                        }
                    }
                }
            }
            out.children.push(res.frag);
            if child.position == PositionKind::Relative {
                let (dx, dy) = relative_offset(child, content_w, self.cb_height);
                let f = &mut self.frags.0[res.frag];
                f.is_positioned = true;
                f.is_stacking_context = true;
                (f.rel_offset_x, f.rel_offset_y) = (dx, dy);
                out.pending_positioned.push(PendingPos {
                    frag: res.frag,
                    clip_chain: Vec::new(),
                });
            }
            out.pending_positioned.extend(res.pending_positioned);
            let f = &self.frags.0[res.frag];
            prev_border = f.y + f.h;
            prev_bottom = res.margin_bottom;
            cursor_y = prev_border;
        }
        out.content_height = prev_border;
        out.trailing_margin = prev_bottom;
        out
    }

    /// Lays out a float and places it in the float context.
    pub(crate) fn place_float(
        &mut self,
        child: &'a BoxNode,
        cb_width: f64,
        content_x: f64,
        place_y: f64,
        mut flow: FlowCtx<'_, 'a>,
    ) {
        let res = self.layout_block(child, cb_width, content_x, 0.0, place_y, flow.reborrow());
        let fc = flow.fc;
        let ed = used_edges(child, cb_width);
        let f = &self.frags.0[res.frag];
        let (margin_w, margin_h) = (
            ed.ml + f.w + ed.mr,
            res.margin_top + f.h + res.margin_bottom,
        );
        let (fx, fy) = (f.x, f.y);
        let fb = fc.place(
            child.float,
            margin_w,
            margin_h,
            place_y,
            content_x,
            content_x + cb_width,
        );
        let (dx, dy) = (fb.x + ed.ml - fx, fb.y + res.margin_top - fy);
        self.frags.translate(res.frag, dx, dy);
        let f = &mut self.frags.0[res.frag];
        f.is_float = true;
        for mut pp in res.pending_positioned {
            for r in &mut pp.clip_chain {
                r.x += dx;
                r.y += dy;
            }
            f.positioned_info.push(PositionedInfo {
                cb_owned: false,
                clip_chain: pp.clip_chain,
            });
            f.positioned.push(pp.frag);
        }
        if child.position == PositionKind::Relative {
            f.is_positioned = true;
            (f.rel_offset_x, f.rel_offset_y) = relative_offset(child, cb_width, self.cb_height);
        }
        fc.floats.last_mut().expect("the float was placed").frag = Some(res.frag);
    }

    /// Lays out the absolutely positioned boxes of a positioned context,
    /// each in its containing block. A box can add boxes to the list.
    pub(crate) fn resolve_absolute(
        &mut self,
        pos_ctx: &mut PositionedContext<'a>,
        root: FragId,
        viewport_w: f64,
        page_h: f64,
    ) {
        let page_rect = Rect {
            x: 0.0,
            y: 0.0,
            w: viewport_w,
            h: page_h,
        };
        let mut i = 0;
        while i < pos_ctx.deferred.len() {
            let d = &pos_ctx.deferred[i];
            let (node, owner, area, tree_order) = (d.node, d.cb, d.area, d.tree_order);
            let grid_align = d.grid_align;
            i += 1;
            let cb_frag = owner.frag.filter(|_| !owner.is_page);
            // The padding box of the positioned ancestor (CSS 2.1 §10.1),
            // or the grid area in it.
            let cb = match (cb_frag, owner.node) {
                (Some(id), Some(owner_node)) => {
                    let f = &self.frags.0[id];
                    let ed = used_edges(owner_node, f.w);
                    let (x0, y0) = (f.x + ed.bl, f.y + ed.bt);
                    let (x1, y1) = (f.x + f.w - ed.br, f.y + f.h - ed.bb);
                    let (cx, cy) = (x0 + ed.pl, y0 + ed.pt);
                    let [l, t, r, b] = area.0;
                    let (x0, y0) = (l.map_or(x0, |v| cx + v), t.map_or(y0, |v| cy + v));
                    let (x1, y1) = (r.map_or(x1, |v| cx + v), b.map_or(y1, |v| cy + v));
                    Rect {
                        x: x0,
                        y: y0,
                        w: (x1 - x0).max(0.0),
                        h: (y1 - y0).max(0.0),
                    }
                }
                _ => page_rect,
            };
            let ed = used_edges(node, cb.w);
            let chrome = ed.ml + ed.mr + ed.insets_x();
            let mut auto_fill_w = (cb.w - chrome).max(0.0);
            let shrinks = abs_width_shrinks_to_fit(node);
            if shrinks {
                let (max_c, min_c) = (
                    self.measure_max_content(node),
                    self.measure_min_content(node),
                );
                auto_fill_w = auto_fill_w.min(max_c).max(min_c).max(0.0);
            }
            let (border, content_w) = abs_rect(node, &ed, cb, auto_fill_w);
            let layout_cb_width = if abs_width_is_offset_constrained(node) || shrinks {
                content_w + chrome
            } else {
                cb.w
            };
            let mut child_fc = FloatContext::new(cb.x, cb.x + layout_cb_width);
            let before = pos_ctx.deferred.len();
            let flow = FlowCtx {
                fc: &mut child_fc,
                pos_ctx: &mut *pos_ctx,
                pos_cb: PosCbOwner::of(node),
            };
            let s = &*node.style;
            let (top_auto, bottom_auto) = (is_auto(s.top), is_auto(s.bottom));
            let height_auto = is_height_auto(node, Some(cb.h));
            let stretched = height_auto && !top_auto && !bottom_auto;
            // With `top` and `bottom` and an auto height, the height comes
            // from the offsets (CSS 2.1 §10.6.4); it is definite, so it is
            // the containing block height of the children (CSS Sizing 3
            // §4). The override is a `height`, so it follows `box-sizing`.
            let stretched_h = stretched.then(|| {
                let insets = if s.box_sizing == "border-box" {
                    0.0
                } else {
                    ed.insets_y()
                };
                (border.h - insets).max(0.0)
            });
            // The containing block of an absolutely positioned box is a
            // padding box, whose height is known (CSS 2.1 §10.5).
            let res = self.with_cb_height(Some(cb.h), |e| match stretched_h {
                Some(h) => e.with_definite_height(node, h, |e| {
                    e.layout_block(node, layout_cb_width, cb.x, cb.y, 0.0, flow)
                }),
                None => e.layout_block(node, layout_cb_width, cb.x, cb.y, 0.0, flow),
            });
            for d in &mut pos_ctx.deferred[before..] {
                if d.cb.is_node(node) && d.cb.frag.is_none() {
                    d.cb.frag = Some(res.frag);
                }
            }
            let (fx, fy) = (self.frags.0[res.frag].x, self.frags.0[res.frag].y);
            self.frags.translate(res.frag, border.x - fx, border.y - fy);
            if stretched {
                self.frags.set_height(res.frag, border.h);
            }
            // CSS Grid 2 §10.1, CSS Box Alignment 3 §6.1: in an axis whose
            // two insets are `auto`, a child of a grid container is aligned
            // in its grid area by its self-alignment.
            if let Some((ga, rect)) =
                grid_align.and_then(|ga| Some((ga, self.static_rect(ga, owner, cb)?)))
            {
                let f = &self.frags.0[res.frag];
                let (fx, fy, fw, fh) = (f.x, f.y, f.w, f.h);
                let (dx, dy) = ga.offsets(rect.w - fw - ed.ml - ed.mr, rect.h - fh - ed.mt - ed.mb);
                let x_auto = is_auto(s.left) && is_auto(s.right);
                let new_x = if x_auto { rect.x + ed.ml + dx } else { fx };
                let new_y = if top_auto && bottom_auto {
                    rect.y + ed.mt + dy
                } else {
                    fy
                };
                self.frags.translate(res.frag, new_x - fx, new_y - fy);
            }
            if height_auto && top_auto && !bottom_auto {
                self.log("css layout: abs-pos bottom-only auto-height box positioned against a provisional height (approximate)");
            }
            if is_auto(s.left) && is_auto(s.right) && grid_align.is_none() {
                self.log("css layout: abs-pos box with no horizontal offset placed at its containing block's left (static-position approximation)");
            }
            let f = &mut self.frags.0[res.frag];
            f.is_positioned = true;
            f.is_stacking_context = true;
            f.tree_order = tree_order;
            (f.rel_offset_x, f.rel_offset_y) = (0.0, 0.0);
            let owner_frag = &mut self.frags.0[cb_frag.unwrap_or(root)];
            owner_frag.positioned_info.push(PositionedInfo {
                cb_owned: cb_frag.is_some(),
                clip_chain: Vec::new(),
            });
            owner_frag.positioned.push(res.frag);
        }
    }

    fn warn_collapse_through(&mut self, b: &BoxNode, res: &BlockResult) {
        let f = &self.frags.0[res.frag];
        if f.h != 0.0
            || !f.children.is_empty()
            || res.margin_top == 0.0
            || res.margin_bottom == 0.0
            || establishes_new_bfc(b)
        {
            return;
        }
        let (top, bottom) = (res.margin_top, res.margin_bottom);
        self.warn_once("margin-collapse-through", || {
            format!(
                "css layout: an empty block's top and bottom margins do not collapse through it (CSS 2.1 8.3.1); the {top}pt/{bottom}pt margins each collapse with a sibling instead, so the gap is up to twice what a browser gives"
            )
        });
    }

    /// A rounded border is one ring of one colour and style: logs what is
    /// lost.
    pub(crate) fn log_rounded_border_degradation(&self, f: &Fragment) {
        if f.radii.is_zero() {
            return;
        }
        let mut visible = f
            .border
            .iter()
            .filter(|e| e.width > 0.0 && e.style != BorderStyle::None);
        let Some(first) = visible.next() else { return };
        if first.style != BorderStyle::Solid {
            self.log(format!(
                "css layout: rounded border painted solid; {:?} style is not followed around a corner",
                first.style
            ));
        }
        if visible.any(|e| e.color != first.color) {
            self.log("css layout: rounded border painted in one colour; per-side border colours are not followed around a corner");
        }
    }

    /// The filter functions of a box and the colour of each drop shadow.
    fn filter_chain(&mut self, b: &BoxNode) -> (Vec<Function>, Vec<Rgba8>) {
        let s = &*b.style;
        if s.filter.is_empty() {
            return Default::default();
        }
        let resolve = |token: &str| filter_length(token, s.font_size_pt, self.root_font_size_pt);
        let Some(parsed) = omnidoc_filtereffects::parse(&s.filter, &resolve) else {
            return Default::default();
        };
        let (mut funcs, mut shadows) = (Vec::new(), Vec::new());
        for f in parsed {
            if let Function::Url(reference) = &f {
                self.warn_once("css-filter-url", || {
                    format!(
                        "css: filter: {reference} references an SVG <filter> element, which an HTML box cannot resolve; that entry was dropped and the rest of the list still applies"
                    )
                });
                continue;
            }
            shadows.push(drop_shadow_color(&f, s.color));
            funcs.push(f);
        }
        (funcs, shadows)
    }
}

/// Gives the pending positioned fragments to a fragment that is not their
/// containing block.
pub(crate) fn consume_pending_positioned(f: &mut Fragment, pending: Vec<PendingPos>) {
    for pp in pending {
        f.positioned_info.push(PositionedInfo {
            cb_owned: false,
            clip_chain: pp.clip_chain,
        });
        f.positioned.push(pp.frag);
    }
}

pub(crate) fn border_edges(b: &BoxNode, ed: &Edges) -> [BorderEdge; 4] {
    let s = &*b.style;
    let edge = |width: f64, color: Rgba8, style: &str| BorderEdge {
        width,
        color,
        style: map_border_style(style),
    };
    [
        edge(ed.bt, s.border_top_color, &s.border_top_style),
        edge(ed.br, s.border_right_color, &s.border_right_style),
        edge(ed.bb, s.border_bottom_color, &s.border_bottom_style),
        edge(ed.bl, s.border_left_color, &s.border_left_style),
    ]
}

/// The text colour, or black for a style with no colour.
fn current_color(color: Rgba8) -> Rgba8 {
    if color == Rgba8::default() {
        Rgba8::new(0, 0, 0, 255)
    } else {
        color
    }
}

fn drop_shadow_color(f: &Function, text_color: Rgba8) -> Rgba8 {
    let Function::DropShadow { color, .. } = f else {
        return Rgba8::new(0, 0, 0, 255);
    };
    let raw = color.trim();
    if raw.is_empty() || raw.eq_ignore_ascii_case("currentcolor") {
        return current_color(text_color);
    }
    omnidoc_css::parse_color_value(raw).unwrap_or(current_color(text_color))
}

/// The `box-shadow` list of a box, in points. A transparent shadow is
/// dropped.
fn box_shadows(b: &BoxNode) -> Vec<ShadowSpec> {
    let s = &*b.style;
    let len = |l| {
        Some(len_or_zero(l, s.font_size_pt, 0.0))
            .filter(|v| v.is_finite())
            .unwrap_or(0.0)
    };
    let specs = s.box_shadow.iter().map(|sh| ShadowSpec {
        offset_x: len(sh.offset_x),
        offset_y: len(sh.offset_y),
        blur: len(sh.blur).max(0.0),
        spread: len(sh.spread),
        color: if sh.has_color {
            sh.color
        } else {
            current_color(s.color)
        },
        inset: sh.inset,
    });
    specs.filter(|sh| sh.color.a != 0).collect()
}

/// A length of the filter grammar in points; `None` for a percentage, for
/// a number that is not 0 with no unit, and for text that is no length.
fn filter_length(token: &str, font_size_pt: f64, root_font_size_pt: f64) -> Option<f64> {
    let token = token.trim();
    if token.is_empty() || token.ends_with('%') {
        return None;
    }
    let rem = if root_font_size_pt > 0.0 {
        root_font_size_pt
    } else {
        font_size_pt
    };
    let lower = token.to_ascii_lowercase();
    let number = |s: &str| omnidoc_css::parse_number(s.trim());
    let split = lower
        .trim_end_matches(|c: char| c.is_ascii_alphabetic())
        .len();
    let (n, unit) = lower.split_at(split);
    let scale = match unit {
        "" => return number(n).filter(|n| *n == 0.0),
        "rem" => rem,
        "em" => font_size_pt,
        "ex" => font_size_pt / 2.0,
        unit => omnidoc_css::absolute_unit_px(unit)?,
    };
    number(n).map(|n| n * scale)
}

/// Reports whether a box has a filter that applies (a function that is
/// not a `url()`).
pub(crate) fn has_filter(b: &BoxNode) -> bool {
    let s = &*b.style;
    if s.filter.is_empty() {
        return false;
    }
    let resolve = |token: &str| filter_length(token, s.font_size_pt, 0.0);
    omnidoc_filtereffects::parse(&s.filter, &resolve)
        .is_some_and(|fs| fs.iter().any(|f| !matches!(f, Function::Url(_))))
}

/// Takes the background colour of the root box, or of the first `body`
/// child of the root if the root has none, for the canvas (CSS 2.1 §14.2,
/// CSS Backgrounds 3 §2.11.2). The box no longer has the colour.
pub fn propagate_canvas_background(root: &mut BoxNode) -> Rgba8 {
    let source = if root.style.background_color.a == 0 {
        match root.children.iter_mut().find(|c| c.is_body) {
            Some(body) => body,
            None => root,
        }
    } else {
        root
    };
    let bg = source.style.background_color;
    if bg.a == 0 {
        return Rgba8::default();
    }
    Arc::make_mut(&mut source.style).background_color = Rgba8::default();
    bg
}

#[cfg(test)]
mod tests {
    use super::filter_length;

    // A filter length is a CSS number and a unit (CSS Syntax 3 §4.3.12).
    // Other float forms are not valid.
    #[test]
    fn filter_lengths_use_the_css_number_grammar() {
        assert_eq!(filter_length("1e1PX", 16.0, 0.0), Some(10.0));
        assert_eq!(filter_length("2rem", 16.0, 10.0), Some(20.0));
        for bad in ["1_0px", "0x1p3px", "infpx", "nanpx", "1.px"] {
            assert_eq!(filter_length(bad, 16.0, 0.0), None, "{bad}");
        }
    }

    // The layout unit is the CSS px (CSS Values 4 §6.2: 1in = 96px = 72pt).
    #[test]
    fn filter_lengths_have_the_css_absolute_units() {
        assert_eq!(filter_length("1in", 16.0, 0.0), Some(96.0));
        assert_eq!(filter_length("3pt", 16.0, 0.0), Some(4.0));
        assert_eq!(filter_length("1pc", 16.0, 0.0), Some(16.0));
        assert_eq!(filter_length("2em", 16.0, 0.0), Some(32.0));
        assert_eq!(filter_length("0", 16.0, 0.0), Some(0.0));
        assert_eq!(filter_length("3", 16.0, 0.0), None);
    }
}
