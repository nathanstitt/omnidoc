//! The fragment tree (the result of layout) and its paint order.
//!
//! The fragments of one layout are in an arena ([`Frags`]); a fragment
//! names another by its index. So the layout can move a fragment after it
//! is in the list of its parent, of its float context and of its stacking
//! context.

use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::Arc;

use omnidoc_filtereffects::Function;
use omnidoc_font::Face;
use omnidoc_inline::{InlineBoxStyle, InlineEdge};
use omnidoc_layout::{
    BackgroundGradient, BackgroundImageItem, BgSizeKind, BorderItem, BorderRing, BorderStyle,
    CornerRadii, EdgeSide, FilterItem, GlyphItem, Image, ImageItem, Item, NaturalSize, ObjectFit,
    Page, RuleItem, Runes, ShadowItem, TileRepeat, VectorItem, VectorScene,
};
use omnidoc_render::{Matrix, Path, Rgba8};

use crate::boxtree::{BoxNode, PositionKind};
use crate::control::ControlContent;
use crate::geom::Rect;

/// The index of a fragment in its arena.
pub(crate) type FragId = usize;

const SIDES: [EdgeSide; 4] = [
    EdgeSide::Top,
    EdgeSide::Right,
    EdgeSide::Bottom,
    EdgeSide::Left,
];

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct BorderEdge {
    pub width: f64,
    pub color: Rgba8,
    pub style: BorderStyle,
}

impl BorderEdge {
    fn visible(&self) -> bool {
        self.width > 0.0 && self.style != BorderStyle::None
    }
}

/// One `box-shadow`, in points.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ShadowSpec {
    pub offset_x: f64,
    pub offset_y: f64,
    pub blur: f64,
    pub spread: f64,
    pub color: Rgba8,
    pub inset: bool,
}

/// How a positioned fragment is clipped in its stacking context.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PositionedInfo {
    /// The containing block of the fragment is the owner, so the clip of
    /// the owner applies.
    pub cb_owned: bool,
    /// The clips of the ancestors between the fragment and the owner, the
    /// outermost first.
    pub clip_chain: Vec<Rect>,
}

/// The image of a replaced box, in its content box.
#[derive(Debug, Clone)]
pub struct ImageContent {
    pub img: Option<Arc<Image>>,
    pub cx: f64,
    pub cy: f64,
    pub cw: f64,
    pub ch: f64,
    pub fit: ObjectFit,
    /// `object-position`: a fraction of the free space and pixels.
    pub pos_x: f64,
    pub pos_y: f64,
    pub pos_x_px: f64,
    pub pos_y_px: f64,
}

/// The SVG scene of a replaced box, in its content box.
#[derive(Clone)]
pub struct VectorContent {
    pub scene: Option<Arc<dyn VectorScene>>,
    pub cx: f64,
    pub cy: f64,
    pub cw: f64,
    pub ch: f64,
}

/// One background image layer of a box.
#[derive(Clone, Default)]
pub struct BackgroundImageContent {
    pub img: Option<Arc<Image>>,
    pub scene: Option<Arc<dyn VectorScene>>,
    pub scene_w: f64,
    pub scene_h: f64,
    pub gradient: Option<Box<BackgroundGradient>>,
    pub natural: NaturalSize,
    pub origin: Rect,
    pub clip: Rect,
    pub size_kind: BgSizeKind,
    pub pos_x_frac: f64,
    pub pos_y_frac: f64,
    pub pos_x_px: f64,
    pub pos_y_px: f64,
    pub repeat_x: TileRepeat,
    pub repeat_y: TileRepeat,
}

#[derive(Clone, Default)]
pub struct LineFragment {
    /// The page Y of the baseline. For a vertical line: the top of the line.
    pub baseline_y: f64,
    /// A copy of a line shares the glyphs with the line until one of them
    /// moves: the move copies them (`Rc::make_mut`), so a move of one does
    /// not move the other.
    pub glyphs: Rc<Vec<GlyphFragment>>,
    pub vertical: bool,
}

#[derive(Clone, Default)]
pub struct GlyphFragment {
    pub outline: Option<Arc<Path>>,
    pub x: f64,
    /// The offset from the line position (vertical lines).
    pub y: f64,
    pub advance_pt: f64,
    pub size_pt: f64,
    pub color: Rgba8,
    pub underline: bool,
    pub strike: bool,
    pub edge: InlineEdge,
    pub inline_box: Option<Arc<InlineBoxStyle>>,
    pub ascent_pt: f64,
    pub descent_pt: f64,
    /// No outline: a space, or the edge of an inline box.
    pub blank: bool,
    pub baseline_shift_pt: f64,
    pub face: Option<Arc<Face>>,
    pub gid: u16,
    pub runes: Runes,
    pub rotate: f64,
}

/// One box after layout. `x`, `y`, `w`, `h` are the border box in page
/// space.
#[derive(Clone, Default)]
pub struct Fragment<'a> {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub background: Rgba8,
    /// By [`EdgeSide`].
    pub border: [BorderEdge; 4],
    pub lines: Vec<LineFragment>,
    pub children: VecDeque<FragId>,
    pub image: Option<ImageContent>,
    pub vector: Option<VectorContent>,
    pub control: Option<Box<ControlContent>>,
    /// The background image layers, with the origin and the clip of the
    /// whole box. A copy of a fragment (a part of a split block) has its
    /// own layers, so each part moves its layers to its page and paints its
    /// slice of the background (rule fragment-own-background).
    pub bg_images: Vec<BackgroundImageContent>,
    pub debug_tag: &'static str,
    pub radii: CornerRadii,
    pub node: Option<&'a BoxNode>,
    pub is_float: bool,
    pub is_bfc: bool,
    /// The floats of the block formatting context that the fragment makes.
    pub floats: Vec<FragId>,
    pub header_bottom: f64,
    pub is_positioned: bool,
    pub rel_offset_x: f64,
    pub rel_offset_y: f64,
    pub is_stacking_context: bool,
    /// The place of the box in tree order: positioned fragments with the
    /// same z-index paint in this order (CSS 2.1 Appendix E).
    pub tree_order: u64,
    /// The positioned fragments of the stacking context, with one
    /// [`PositionedInfo`] each.
    pub positioned: Vec<FragId>,
    pub positioned_info: Vec<PositionedInfo>,
    /// The borders of a table with collapsed borders. A page split takes
    /// the borders of its head from the front.
    pub collapsed: VecDeque<BorderItem>,
    pub clips: bool,
    pub clip_rect: Rect,
    /// The `clip` of an absolutely positioned box: the top, right, bottom
    /// and left offsets from the top left corner of the border box, `None`
    /// for `auto` (an edge of the border box). It clips the box and all
    /// its content, its own background and borders too (CSS 2.1 §11.1.2).
    pub css_clip: Option<[Option<f64>; 4]>,
    pub filter: Vec<Function>,
    pub filter_shadows: Vec<Rgba8>,
    pub shadows: Vec<ShadowSpec>,
}

impl Fragment<'_> {
    /// The rectangle of `css_clip` on the page. A bottom above the top, or
    /// a right edge left of the left edge, gives an empty rectangle.
    pub(crate) fn css_clip_rect(&self) -> Option<Rect> {
        let [top, right, bottom, left] = self.css_clip?;
        let (x0, y0) = (left.unwrap_or(0.0), top.unwrap_or(0.0));
        let (x1, y1) = (right.unwrap_or(self.w), bottom.unwrap_or(self.h));
        Some(Rect {
            x: self.x + x0,
            y: self.y + y0,
            w: (x1 - x0).max(0.0),
            h: (y1 - y0).max(0.0),
        })
    }

    fn z_key(&self) -> i64 {
        match self.node {
            Some(b) if !b.style.z_index_auto => b.style.z_index,
            _ => 0,
        }
    }

    fn is_relative(&self) -> bool {
        self.node
            .is_some_and(|b| b.position == PositionKind::Relative)
    }

    /// The matrix of the CSS transform of the box, about the centre of the
    /// border box; `None` for the identity (an anonymous box too).
    fn transform_matrix(&self) -> Option<Matrix> {
        let t = self.node?.style.transform;
        if t.is_identity() {
            return None;
        }
        let (ox, oy) = (self.x + self.w / 2.0, self.y + self.h / 2.0);
        let m = Matrix {
            a: t.a,
            b: t.b,
            c: t.c,
            d: t.d,
            e: t.e + t.pct_x * self.w,
            f: t.f + t.pct_y * self.h,
        };
        Some(
            Matrix::translate(-ox, -oy)
                .then(m)
                .then(Matrix::translate(ox, oy)),
        )
    }

    fn rule(&self, color: Rgba8, radii: CornerRadii) -> RuleItem {
        RuleItem {
            x_pt: self.x,
            y_pt: self.y,
            w_pt: self.w,
            h_pt: self.h,
            color,
            radii,
        }
    }

    fn shadow_item(&self, s: &ShadowSpec) -> ShadowItem {
        // An outer shadow is of the border box, an inset shadow of the
        // padding box, each with its radii (CSS Backgrounds 3 §7.1, rules
        // inset-shadow-rounded and outer-shadow-rounded).
        let (mut x, mut y, mut w, mut h) = (self.x, self.y, self.w, self.h);
        let mut box_radii = self.radii.correct(w, h);
        if s.inset {
            let [t, r, b, l] = self.border.map(|e| e.width);
            (x, y, w, h) = (x + l, y + t, w - l - r, h - t - b);
            box_radii = self.radii.inset(t, r, b, l).correct(w, h);
        }
        let radii = (!box_radii.is_zero()).then(|| Box::new(box_radii));
        ShadowItem {
            radii,
            x_pt: x,
            y_pt: y,
            w_pt: w,
            h_pt: h,
            offset_x: s.offset_x,
            offset_y: s.offset_y,
            blur: s.blur,
            spread: s.spread,
            color: s.color,
            inset: s.inset,
        }
    }

    fn append_shadows(&self, dst: &mut Vec<Item>, inset: bool) {
        // The first shadow of the list is on top: paint in reverse.
        dst.extend(
            self.shadows
                .iter()
                .rev()
                .filter(|s| s.inset == inset)
                .map(|s| Item::Shadow(self.shadow_item(s))),
        );
    }

    fn edge_strip(&self, side: EdgeSide, e: &BorderEdge) -> BorderItem {
        let (x, y, w, h) = match side {
            EdgeSide::Top => (self.x, self.y, self.w, e.width),
            EdgeSide::Bottom => (self.x, self.y + self.h - e.width, self.w, e.width),
            EdgeSide::Left => (self.x, self.y, e.width, self.h),
            EdgeSide::Right => (self.x + self.w - e.width, self.y, e.width, self.h),
        };
        BorderItem {
            x_pt: x,
            y_pt: y,
            w_pt: w,
            h_pt: h,
            color: e.color,
            style: e.style,
            side,
            ring: None,
        }
    }

    /// The border of a box with rounded corners: one ring, with the colour
    /// and style of the first visible side.
    fn border_ring(&self) -> Option<Item> {
        let first = self.border.iter().find(|e| e.visible())?;
        let [t, r, b, l] = self.border.map(|e| if e.visible() { e.width } else { 0.0 });
        let inner = self
            .radii
            .inset(t, r, b, l)
            .correct(self.w - l - r, self.h - t - b);
        Some(Item::Border(BorderItem {
            x_pt: self.x,
            y_pt: self.y,
            w_pt: self.w,
            h_pt: self.h,
            color: first.color,
            style: first.style,
            side: EdgeSide::Top,
            ring: Some(Box::new(BorderRing {
                outer: self.radii,
                inner,
                top: t,
                right: r,
                bottom: b,
                left: l,
            })),
        }))
    }

    /// The shadows, the background, the background images and the border.
    fn append_self_decorations(&self, dst: &mut Vec<Item>) {
        self.append_shadows(dst, false);
        if self.background.a > 0 {
            dst.push(Item::Background(self.rule(self.background, self.radii)));
        }
        let rounded = !self.radii.is_zero();
        for bg in &self.bg_images {
            if bg.img.is_none() && bg.scene.is_none() && bg.gradient.is_none() {
                continue;
            }
            // A part of a split box has the clip of the whole box; it
            // paints the slice in its own border box.
            let top = bg.clip.y.max(self.y);
            let bottom = (bg.clip.y + bg.clip.h).min(self.y + self.h);
            let (clip_y, clip_h) = (top, (bottom - top).max(0.0));
            if rounded {
                dst.push(Item::ClipPush(self.rule(Rgba8::default(), self.radii)));
            }
            dst.push(Item::BackgroundImage(Box::new(BackgroundImageItem {
                img: bg.img.clone(),
                scene: bg.scene.clone(),
                scene_w: bg.scene_w,
                scene_h: bg.scene_h,
                gradient: bg.gradient.clone(),
                natural: bg.natural,
                origin_x: bg.origin.x,
                origin_y: bg.origin.y,
                origin_w: bg.origin.w,
                origin_h: bg.origin.h,
                clip_x: bg.clip.x,
                clip_y,
                clip_w: bg.clip.w,
                clip_h,
                size_kind: bg.size_kind,
                pos_x_frac: bg.pos_x_frac,
                pos_y_frac: bg.pos_y_frac,
                pos_x_px: bg.pos_x_px,
                pos_y_px: bg.pos_y_px,
                repeat_x: bg.repeat_x,
                repeat_y: bg.repeat_y,
            })));
            if rounded {
                dst.push(Item::ClipPop);
            }
        }
        self.append_shadows(dst, true);
        if rounded {
            dst.extend(self.border_ring());
            return;
        }
        for side in SIDES {
            let e = &self.border[side as usize];
            if e.visible() {
                dst.push(Item::Border(self.edge_strip(side, e)));
            }
        }
    }

    /// The glyphs and text decorations of the lines, and the replaced
    /// content.
    fn append_self_content(&self, dst: &mut Vec<Item>) {
        for line in &self.lines {
            append_inline_box_decorations(dst, line);
            for g in line.glyphs.iter() {
                if g.outline.is_none() && !has_color_ink(g.face.as_deref(), g.gid) {
                    continue;
                }
                dst.push(Item::Glyph(GlyphItem {
                    outline: g.outline.clone(),
                    x_pt: g.x,
                    y_pt: line.baseline_y + g.y - g.baseline_shift_pt,
                    size_pt: g.size_pt,
                    color: g.color,
                    face: g.face.clone(),
                    gid: g.gid,
                    runes: g.runes.clone(),
                    rotate: g.rotate,
                }));
            }
            append_deco_rules(
                dst,
                line,
                |g| g.underline && g.outline.is_some(),
                0.12,
                0.07,
            );
            append_deco_rules(dst, line, |g| g.strike && g.outline.is_some(), -0.30, 0.06);
        }
        if let Some(ImageContent {
            img: Some(img),
            cx,
            cy,
            cw,
            ch,
            fit,
            pos_x,
            pos_y,
            pos_x_px,
            pos_y_px,
        }) = &self.image
        {
            dst.push(Item::Image(ImageItem {
                img: img.clone(),
                x_pt: *cx,
                y_pt: *cy,
                w_pt: *cw,
                h_pt: *ch,
                fit: *fit,
                pos_x: *pos_x,
                pos_y: *pos_y,
                pos_x_px: *pos_x_px,
                pos_y_px: *pos_y_px,
            }));
        }
        if let Some(VectorContent {
            scene: Some(scene),
            cx,
            cy,
            cw,
            ch,
        }) = &self.vector
        {
            dst.push(Item::Vector(VectorItem {
                scene: scene.clone(),
                x_pt: *cx,
                y_pt: *cy,
                w_pt: *cw,
                h_pt: *ch,
            }));
        }
        if let Some(control) = &self.control {
            control.append(dst);
        }
    }
}

/// Reports whether a glyph of a face has colour layers or a colour bitmap.
pub(crate) fn has_color_ink(face: Option<&Face>, gid: u16) -> bool {
    let Some(face) = face else { return false };
    face.has_color_bitmaps()
        || (face.has_color_glyphs() && face.color_layers(gid).is_some_and(|l| !l.is_empty()))
}

/// One rule for each run of glyphs that `selected` takes (underline,
/// line-through).
fn append_deco_rules(
    dst: &mut Vec<Item>,
    line: &LineFragment,
    selected: impl Fn(&GlyphFragment) -> bool,
    y_factor: f64,
    thickness_factor: f64,
) {
    if line.vertical {
        return;
    }
    let glyphs = &line.glyphs;
    let mut i = 0;
    while i < glyphs.len() {
        let first = &glyphs[i];
        if !selected(first) {
            i += 1;
            continue;
        }
        let (x0, mut x1, mut size) = (first.x, first.x + first.advance_pt, first.size_pt);
        i += 1;
        while i < glyphs.len() && selected(&glyphs[i]) {
            x1 = glyphs[i].x + glyphs[i].advance_pt;
            // A run uses the metrics of its tallest glyph.
            size = size.max(glyphs[i].size_pt);
            i += 1;
        }
        let thickness = (size * thickness_factor).max(1.0);
        let y = line.baseline_y - first.baseline_shift_pt + y_factor * size;
        if x1 > x0 {
            dst.push(Item::Rule(RuleItem {
                x_pt: x0,
                y_pt: y,
                w_pt: x1 - x0,
                h_pt: thickness,
                color: first.color,
                ..Default::default()
            }));
        }
    }
}

fn same_inline_box(a: &Option<Arc<InlineBoxStyle>>, b: &Option<Arc<InlineBoxStyle>>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => Arc::ptr_eq(a, b),
        (None, None) => true,
        _ => false,
    }
}

/// The background and border of each inline box on a line.
fn append_inline_box_decorations(dst: &mut Vec<Item>, line: &LineFragment) {
    if line.vertical {
        return;
    }
    let glyphs = &line.glyphs;
    let mut i = 0;
    while i < glyphs.len() {
        let first = &glyphs[i];
        let Some(style) = first.inline_box.as_ref().filter(|b| b.paints()) else {
            i += 1;
            continue;
        };
        let start = i;
        let (x0, mut x1) = (first.x, first.x + first.advance_pt);
        let (mut asc, mut desc) = (first.ascent_pt, first.descent_pt);
        i += 1;
        while i < glyphs.len() && same_inline_box(&glyphs[i].inline_box, &first.inline_box) {
            x1 = glyphs[i].x + glyphs[i].advance_pt;
            asc = asc.max(glyphs[i].ascent_pt);
            desc = desc.max(glyphs[i].descent_pt);
            i += 1;
        }
        if x1 <= x0 || asc + desc <= 0.0 {
            continue;
        }
        // The spaces at the end of the run are not in the box.
        let mut j = i;
        while j > start && glyphs[j - 1].blank && glyphs[j - 1].edge == InlineEdge::None {
            x1 = glyphs[j - 1].x;
            j -= 1;
        }
        if x1 <= x0 {
            continue;
        }
        let (y, h, w) = (
            line.baseline_y - first.baseline_shift_pt - asc,
            asc + desc,
            x1 - x0,
        );
        let rule = |x: f64, y: f64, w: f64, h: f64, color: Rgba8| RuleItem {
            x_pt: x,
            y_pt: y,
            w_pt: w,
            h_pt: h,
            color,
            ..Default::default()
        };
        if style.background.a > 0 {
            dst.push(Item::Background(rule(x0, y, w, h, style.background)));
        }
        let (bw, color) = (style.border_width_pt, style.border_color);
        if bw > 0.0 && color.a > 0 {
            dst.push(Item::Rule(rule(x0 - bw, y - bw, w + 2.0 * bw, bw, color)));
            dst.push(Item::Rule(rule(x0 - bw, y + h, w + 2.0 * bw, bw, color)));
            dst.push(Item::Rule(rule(x0 - bw, y, bw, h, color)));
            dst.push(Item::Rule(rule(x0 + w, y, bw, h, color)));
        }
    }
}

/// Moves items by (dx, dy): each item, with its rules (underlines, the
/// borders of inline boxes) and the origin of its transforms (rule
/// relative-offset-rules).
pub(crate) fn translate_items(items: &mut [Item], dx: f64, dy: f64) {
    for item in items {
        let (x, y) = match item {
            Item::TransformPush(m) => {
                *m = Matrix::translate(-dx, -dy)
                    .then(*m)
                    .then(Matrix::translate(dx, dy));
                continue;
            }
            Item::Background(r) | Item::ClipPush(r) | Item::Rule(r) => (&mut r.x_pt, &mut r.y_pt),
            Item::Border(b) => (&mut b.x_pt, &mut b.y_pt),
            Item::Glyph(g) => (&mut g.x_pt, &mut g.y_pt),
            Item::Image(i) => (&mut i.x_pt, &mut i.y_pt),
            Item::Vector(v) => (&mut v.x_pt, &mut v.y_pt),
            Item::FilterPush(f) => (&mut f.x_pt, &mut f.y_pt),
            Item::Shadow(s) => (&mut s.x_pt, &mut s.y_pt),
            Item::BackgroundImage(bg) => {
                bg.clip_x += dx;
                bg.clip_y += dy;
                (&mut bg.origin_x, &mut bg.origin_y)
            }
            _ => continue,
        };
        *x += dx;
        *y += dy;
    }
}

/// The positioned fragments of a stacking context in paint order, in three
/// bands: z-index below 0, 0 or `auto`, above 0.
struct Bands {
    entries: Vec<(FragId, PositionedInfo)>,
    negative_end: usize,
    middle_end: usize,
}

/// Which positioned fragments of a band to paint, in a fragment that clips.
#[derive(Clone, Copy, PartialEq)]
enum Owned {
    All,
    /// Those whose containing block is the owner (the owner clips them).
    ByOwner,
    /// Those that are not clipped by the owner.
    Escaped,
}

/// The fragments of one layout.
#[derive(Default)]
pub struct Frags<'a>(pub Vec<Fragment<'a>>);

impl<'a> Frags<'a> {
    pub fn push(&mut self, f: Fragment<'a>) -> FragId {
        self.0.push(f);
        self.0.len() - 1
    }

    /// The items of a fragment and its subtree as one page.
    pub fn page(&self, id: FragId, width_pt: f64, height_pt: f64) -> Page {
        let mut items = Vec::new();
        self.append_items(id, &mut items);
        Page {
            width_pt,
            height_pt,
            items,
        }
    }

    /// Appends the items of a fragment and its subtree, in paint order (CSS
    /// 2.1 appendix E).
    pub fn append_items(&self, id: FragId, dst: &mut Vec<Item>) {
        let f = &self.0[id];
        let transform = f.transform_matrix();
        if let Some(m) = transform {
            dst.push(Item::TransformPush(m));
        }
        // CSS Masking 1 §11: the box is filtered, then clipped.
        let css_clip = f.css_clip_rect();
        if let Some(c) = css_clip {
            dst.push(Item::ClipPush(RuleItem {
                x_pt: c.x,
                y_pt: c.y,
                w_pt: c.w,
                h_pt: c.h,
                ..Default::default()
            }));
        }
        if f.filter.is_empty() {
            self.append_items_unfiltered(id, dst);
        } else {
            dst.push(Item::FilterPush(FilterItem {
                funcs: f.filter.clone(),
                shadow_colors: f.filter_shadows.clone(),
                x_pt: f.x,
                y_pt: f.y,
                w_pt: f.w,
                h_pt: f.h,
            }));
            self.append_items_unfiltered(id, dst);
            dst.push(Item::FilterPop);
        }
        if css_clip.is_some() {
            dst.push(Item::ClipPop);
        }
        if transform.is_some() {
            dst.push(Item::TransformPop);
        }
    }

    fn append_items_unfiltered(&self, id: FragId, dst: &mut Vec<Item>) {
        let f = &self.0[id];
        if !f.is_stacking_context && !f.is_bfc {
            f.append_self_decorations(dst);
            f.append_self_content(dst);
            for &c in &f.children {
                if !self.0[c].is_float && !self.0[c].is_positioned {
                    self.append_items(c, dst);
                }
            }
            return;
        }
        let bands = self.sorted_positioned(f);
        let (negative, middle, positive) = (
            0..bands.negative_end,
            bands.negative_end..bands.middle_end,
            bands.middle_end..bands.entries.len(),
        );
        let flow = |dst: &mut Vec<Item>| {
            self.append_child_decorations(f, dst);
            for &float in &f.floats {
                self.append_moved(float, dst);
            }
            self.append_content(f, dst);
            dst.extend(f.collapsed.iter().cloned().map(Item::Border));
        };
        f.append_self_decorations(dst);
        if !f.clips {
            self.append_band(&bands.entries[negative], Owned::All, dst);
            flow(dst);
            self.append_band(&bands.entries[middle], Owned::All, dst);
            self.append_band(&bands.entries[positive], Owned::All, dst);
            return;
        }
        // A fragment that clips: the positioned fragments that it does not
        // contain are outside its clip.
        self.append_band(&bands.entries[negative.clone()], Owned::Escaped, dst);
        let c = f.clip_rect;
        dst.push(Item::ClipPush(RuleItem {
            x_pt: c.x,
            y_pt: c.y,
            w_pt: c.w,
            h_pt: c.h,
            ..Default::default()
        }));
        self.append_band(&bands.entries[negative], Owned::ByOwner, dst);
        flow(dst);
        self.append_band(&bands.entries[middle.clone()], Owned::ByOwner, dst);
        self.append_band(&bands.entries[positive.clone()], Owned::ByOwner, dst);
        dst.push(Item::ClipPop);
        self.append_band(&bands.entries[middle], Owned::Escaped, dst);
        self.append_band(&bands.entries[positive], Owned::Escaped, dst);
    }

    /// The items of a fragment, moved by its relative offset.
    fn append_moved(&self, id: FragId, dst: &mut Vec<Item>) {
        let start = dst.len();
        self.append_items(id, dst);
        let f = &self.0[id];
        if f.rel_offset_x != 0.0 || f.rel_offset_y != 0.0 {
            translate_items(&mut dst[start..], f.rel_offset_x, f.rel_offset_y);
        }
    }

    fn append_decorations(&self, f: &Fragment, dst: &mut Vec<Item>) {
        f.append_self_decorations(dst);
        self.append_child_decorations(f, dst);
    }

    fn append_child_decorations(&self, f: &Fragment, dst: &mut Vec<Item>) {
        for &c in &f.children {
            let c = &self.0[c];
            if !c.is_float && !c.is_bfc && !c.is_positioned {
                self.append_decorations(c, dst);
            }
        }
    }

    fn append_content(&self, f: &Fragment, dst: &mut Vec<Item>) {
        f.append_self_content(dst);
        for &id in &f.children {
            let c = &self.0[id];
            if c.is_float || c.is_positioned {
                continue;
            }
            if c.is_bfc {
                // A block formatting context paints as one unit.
                self.append_items(id, dst);
            } else {
                self.append_content(c, dst);
            }
        }
    }

    fn sorted_positioned(&self, f: &Fragment) -> Bands {
        let mut entries: Vec<(FragId, PositionedInfo)> = f
            .positioned
            .iter()
            .enumerate()
            .map(|(i, &id)| (id, f.positioned_info.get(i).cloned().unwrap_or_default()))
            .collect();
        entries.sort_by_key(|(id, _)| (self.0[*id].z_key(), self.0[*id].tree_order));
        let negative_end = entries.partition_point(|(id, _)| self.0[*id].z_key() < 0);
        let middle_end = entries.partition_point(|(id, _)| self.0[*id].z_key() <= 0);
        Bands {
            entries,
            negative_end,
            middle_end,
        }
    }

    fn append_band(&self, band: &[(FragId, PositionedInfo)], owned: Owned, dst: &mut Vec<Item>) {
        for (id, info) in band {
            if owned != Owned::All && info.cb_owned != (owned == Owned::ByOwner) {
                continue;
            }
            for r in &info.clip_chain {
                dst.push(Item::ClipPush(RuleItem {
                    x_pt: r.x,
                    y_pt: r.y,
                    w_pt: r.w,
                    h_pt: r.h,
                    ..Default::default()
                }));
            }
            self.append_moved(*id, dst);
            dst.extend(info.clip_chain.iter().map(|_| Item::ClipPop));
        }
    }

    /// Moves a fragment and its subtree.
    pub(crate) fn translate(&mut self, id: FragId, dx: f64, dy: f64) {
        if dx == 0.0 && dy == 0.0 {
            return;
        }
        let f = &mut self.0[id];
        f.x += dx;
        f.y += dy;
        for line in &mut f.lines {
            line.baseline_y += dy;
            if dx != 0.0 {
                for g in Rc::make_mut(&mut line.glyphs) {
                    g.x += dx;
                }
            }
        }
        if let Some(i) = &mut f.image {
            i.cx += dx;
            i.cy += dy;
        }
        if let Some(v) = &mut f.vector {
            v.cx += dx;
            v.cy += dy;
        }
        if let Some(c) = &mut f.control {
            c.cx += dx;
            c.cy += dy;
        }
        if f.clips {
            f.clip_rect.x += dx;
            f.clip_rect.y += dy;
        }
        for bg in &mut f.bg_images {
            bg.origin.x += dx;
            bg.origin.y += dy;
            bg.clip.x += dx;
            bg.clip.y += dy;
        }
        if f.header_bottom != 0.0 {
            f.header_bottom += dy;
        }
        for b in &mut f.collapsed {
            b.x_pt += dx;
            b.y_pt += dy;
        }
        for r in f.positioned_info.iter_mut().flat_map(|i| &mut i.clip_chain) {
            r.x += dx;
            r.y += dy;
        }
        let f = &self.0[id];
        // A relatively positioned fragment is a child too, and moves there.
        let positioned = f
            .positioned
            .iter()
            .copied()
            .filter(|p| !self.0[*p].is_relative());
        let moved: Vec<FragId> = f
            .children
            .iter()
            .chain(&f.floats)
            .copied()
            .chain(positioned)
            .collect();
        for c in moved {
            self.translate(c, dx, dy);
        }
    }

    pub(crate) fn shift_all(&mut self, ids: &[FragId], dy: f64) {
        for &id in ids {
            self.translate(id, 0.0, dy);
        }
    }

    /// Sets the border-box height of a fragment, and the height of its clip.
    pub(crate) fn set_height(&mut self, id: FragId, h: f64) {
        if h < 0.0 {
            return;
        }
        let f = &mut self.0[id];
        f.h = h;
        if f.clips {
            let c = &mut f.clip_rect;
            c.h = (h - (c.y - f.y) - (f.y + h - (c.y + c.h))).max(0.0);
        }
    }

    /// The offset of the first baseline in a fragment from its top.
    pub(crate) fn first_baseline_offset(&self, id: FragId) -> Option<f64> {
        let f = &self.0[id];
        if let Some(line) = f.lines.first() {
            return Some(line.baseline_y - f.y);
        }
        f.children
            .iter()
            .find_map(|&c| Some(self.0[c].y + self.first_baseline_offset(c)? - f.y))
    }

    /// The page Y of the last baseline in the flow of a fragment.
    pub(crate) fn last_in_flow_baseline(&self, id: FragId) -> Option<f64> {
        let f = &self.0[id];
        if let Some(line) = f.lines.last() {
            return Some(line.baseline_y);
        }
        let in_flow = f
            .children
            .iter()
            .rev()
            .filter(|c| !self.0[**c].is_positioned && !self.0[**c].is_float);
        in_flow.copied().find_map(|c| self.last_in_flow_baseline(c))
    }
}

pub(crate) fn shift_lines(lines: &mut [LineFragment], dy: f64) {
    for line in lines {
        line.baseline_y += dy;
    }
}
