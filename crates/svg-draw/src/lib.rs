//! Draws an SVG scene on a `Device`. Port of Go `pkg/internal/svg/draw`.

mod clip;
mod filter;
mod marker;
mod mask;
mod text;
mod transform;

use std::cell::Cell;
use std::sync::Arc;

use omnidoc_layout::VectorScene;
use omnidoc_render::{
    BlendMode, Device, FillRule, GroupMask, Matrix, Path, Rgba8, Shader, ShadingDesc,
};
use omnidoc_svg::scene::{ClipPath, GradientPaint, Group, Mask, Node, PatternPaint, Scene, Shape};

/// The largest depth of patterns in the content of patterns.
const MAX_PATTERN_NESTING_DEPTH: usize = 4;
/// The largest depth of transparency groups. A deeper group is drawn with
/// no isolation.
pub(crate) const MAX_GROUP_NESTING_DEPTH: usize = 16;
/// The largest number of shapes and pattern cells of one draw.
pub(crate) const MAX_DRAW_CALLS: usize = 200_000;
/// The largest number of cells of one pattern fill.
const MAX_PATTERN_TILE_CELLS: i64 = 10_000;

/// A function that gets the messages of a draw.
pub type Logf = Arc<dyn Fn(&str) + Send + Sync>;

/// Draws one scene. It has no state that changes, so one renderer can
/// draw on more than one thread.
pub struct Renderer {
    scene: Arc<Scene>,
    logf: Logf,
    /// The fonts of the text, made at the first text.
    faces: std::sync::OnceLock<omnidoc_layout_font::FaceCache>,
}

/// What a paint call passes down: the matrix to device space, the opacity
/// that multiplies the paint, and the state of the draw.
#[derive(Clone, Copy)]
pub(crate) struct PaintCtx<'w> {
    pub m: Matrix,
    pub alpha: f64,
    pub warned: &'w Warn,
}

/// The clip path and the mask that apply to a painted result.
#[derive(Clone, Copy)]
pub(crate) struct ClipAndMask<'a> {
    pub clip: Option<&'a ClipPath>,
    pub mask: Option<&'a Mask>,
}

/// The state of one draw: the messages that were logged (each one time),
/// and the depths and the count for the limits.
#[derive(Default)]
pub(crate) struct Warn {
    stroke_gradient: Cell<bool>,
    pattern_cap: Cell<bool>,
    depth_cap: Cell<bool>,
    budget_cap: Cell<bool>,
    group_depth_cap: Cell<bool>,
    pub(crate) filter_unsupported: Cell<bool>,
    pub(crate) filter_no_raster: Cell<bool>,
    pub(crate) filter_region_cap: Cell<bool>,
    pub(crate) filter_nesting_cap: Cell<bool>,
    pub(crate) filter_bbox_cap: Cell<bool>,
    pub(crate) filter_depth: Cell<usize>,
    pattern_depth: Cell<usize>,
    pub(crate) draw_calls: Cell<usize>,
    pub(crate) group_depth: Cell<usize>,
}

pub(crate) fn clamp01(v: f64) -> f64 {
    v.clamp(0.0, 1.0)
}

pub(crate) fn scale_alpha(a: u8, factor: f64) -> u8 {
    (f64::from(a) * factor).round() as u8
}

impl Renderer {
    pub fn new(scene: Arc<Scene>, logf: Logf) -> Renderer {
        Renderer {
            scene,
            logf,
            faces: std::sync::OnceLock::new(),
        }
    }

    pub fn scene(&self) -> &Scene {
        &self.scene
    }

    pub(crate) fn log(&self, msg: &str) {
        (self.logf)(msg);
    }

    /// Logs a message if its flag is not set, and sets the flag.
    pub(crate) fn log_once(&self, flag: &Cell<bool>, msg: impl FnOnce() -> String) {
        if !flag.replace(true) {
            self.log(&msg());
        }
    }

    pub(crate) fn log_draw_budget_cap_once(&self, warned: &Warn) {
        self.log_once(&warned.budget_cap, || {
            format!("svg: draw call budget of {MAX_DRAW_CALLS} exceeded; remaining content was not painted")
        });
    }

    pub(crate) fn log_stroke_gradient_once(&self, warned: &Warn) {
        self.log_once(&warned.stroke_gradient, || {
            "svg: gradient strokes not yet supported; using the fallback color (or no stroke)"
                .to_string()
        });
    }

    pub(crate) fn log_group_depth_cap_once(&self, warned: &Warn) {
        self.log_once(&warned.group_depth_cap, || {
            format!("svg: transparency group nesting exceeded {MAX_GROUP_NESTING_DEPTH} levels; deeper groups painted without isolation, opacity, clip, or mask")
        });
    }

    pub(crate) fn paint(
        &self,
        dev: &mut dyn Device,
        n: &Node,
        m: Matrix,
        alpha: f64,
        warned: &Warn,
    ) {
        match n {
            Node::Group(g) => self.paint_group(dev, g, m, alpha, warned),
            Node::Shape(s) => self.paint_shape(dev, s, m, alpha, warned),
            Node::Text(t) => self.paint_text(dev, t, m, alpha, warned),
        }
    }

    pub(crate) fn paint_group(
        &self,
        dev: &mut dyn Device,
        node: &Group,
        m: Matrix,
        alpha: f64,
        warned: &Warn,
    ) {
        let gm = node.m.then(m);
        match &node.viewport_clip {
            Some(clip) => {
                dev.save();
                dev.push_clip(&clip.transform(gm), FillRule::NonZero);
                self.paint_group_body(dev, node, gm, alpha, warned);
                dev.restore();
            }
            None => self.paint_group_body(dev, node, gm, alpha, warned),
        }
    }

    fn paint_kids(
        &self,
        dev: &mut dyn Device,
        node: &Group,
        gm: Matrix,
        alpha: f64,
        warned: &Warn,
    ) {
        for kid in &node.kids {
            self.paint(dev, kid, gm, alpha, warned);
        }
    }

    fn paint_group_body(
        &self,
        dev: &mut dyn Device,
        node: &Group,
        gm: Matrix,
        alpha: f64,
        warned: &Warn,
    ) {
        if let Some(filter) = &node.filter {
            // The filter gets the content with no opacity, clip and mask;
            // these apply to the result of the filter.
            let out_alpha = alpha * clamp01(node.opacity);
            let clip_bounds = self.group_user_bounds(node);
            let filter_bounds = self.group_user_bounds(node);
            let clip_target = || clip_bounds.get();
            let filter_target = || filter_bounds.get();
            let clipping = ClipAndMask {
                clip: node.clip_path.as_deref(),
                mask: node.mask.as_deref(),
            };
            self.paint_filtered_then_clip(
                dev,
                clipping,
                gm,
                Some(&clip_target),
                out_alpha,
                &mut |target: &mut dyn Device, a: f64| {
                    let mut source =
                        |inner: &mut dyn Device| self.paint_kids(inner, node, gm, 1.0, warned);
                    filter_bounds.get();
                    if filter_bounds.truncated() {
                        self.log_once(&warned.filter_bbox_cap, filter::bbox_cap_message);
                        filter::paint_unfiltered(target, a, &mut source);
                        return;
                    }
                    let ctx = PaintCtx {
                        m: gm,
                        alpha: a,
                        warned,
                    };
                    self.paint_filtered_alpha(
                        target,
                        filter,
                        Some(&filter_target),
                        ctx,
                        &mut source,
                    );
                },
            );
            return;
        }
        if node.opacity >= 1.0 && node.clip_path.is_none() && node.mask.is_none() {
            self.paint_kids(dev, node, gm, alpha, warned);
            return;
        }
        if node.opacity <= 0.0 {
            return;
        }
        if warned.group_depth.get() >= MAX_GROUP_NESTING_DEPTH {
            self.log_group_depth_cap_once(warned);
            self.paint_kids(dev, node, gm, alpha, warned);
            return;
        }
        dev.save();
        dev.begin_group();
        warned.group_depth.set(warned.group_depth.get() + 1);
        self.paint_kids(dev, node, gm, 1.0, warned);
        warned.group_depth.set(warned.group_depth.get() - 1);
        let clip_mask = node
            .clip_path
            .as_ref()
            .map(|cp| self.build_clip_mask(dev, cp, gm, None));
        let soft_mask = node
            .mask
            .as_ref()
            .and_then(|mk| self.build_mask(dev, mk, gm, None));
        dev.end_group(
            alpha * node.opacity,
            BlendMode::Normal,
            clip_mask.as_ref(),
            soft_mask.as_ref(),
        );
        dev.restore();
    }

    fn paint_shape(&self, dev: &mut dyn Device, s: &Shape, m: Matrix, alpha: f64, warned: &Warn) {
        if !self.count_draw_call(warned) {
            return;
        }
        let opacity = clamp01(s.style.opacity);
        let sm = s.m.then(m);
        let ctx = |alpha| PaintCtx {
            m: sm,
            alpha,
            warned,
        };
        let Some(filter) = &s.filter else {
            self.paint_shape_content(dev, s, ctx(alpha), opacity, true);
            return;
        };
        let bounds = || s.path.bounds();
        let clipping = ClipAndMask {
            clip: s.clip_path.as_deref(),
            mask: s.mask.as_deref(),
        };
        self.paint_filtered_then_clip(
            dev,
            clipping,
            sm,
            Some(&bounds),
            alpha * opacity,
            &mut |target: &mut dyn Device, a: f64| {
                self.paint_filtered_alpha(
                    target,
                    filter,
                    Some(&bounds),
                    ctx(a),
                    // The shape with no filter, opacity, clip and mask. It
                    // is one more draw call, as in Go.
                    &mut |inner: &mut dyn Device| {
                        if self.count_draw_call(warned) {
                            self.paint_shape_content(inner, s, ctx(1.0), 1.0, false);
                        }
                    },
                );
            },
        );
    }

    /// Counts one draw call. False if the budget is used.
    fn count_draw_call(&self, warned: &Warn) -> bool {
        if warned.draw_calls.get() >= MAX_DRAW_CALLS {
            self.log_draw_budget_cap_once(warned);
            return false;
        }
        warned.draw_calls.set(warned.draw_calls.get() + 1);
        true
    }

    /// The fill, the stroke and the markers of a shape. With
    /// `clip_and_mask` false the clip path and the mask of the shape are
    /// not applied (a filter applies them to its result).
    fn paint_shape_content(
        &self,
        dev: &mut dyn Device,
        s: &Shape,
        ctx: PaintCtx<'_>,
        opacity: f64,
        clip_and_mask: bool,
    ) {
        let PaintCtx {
            m: sm,
            alpha,
            warned,
        } = ctx;
        let dp = s.path.transform(sm);
        let has_fill =
            s.fill_gradient.is_some() || s.fill_pattern.is_some() || s.style.fill_paint().is_some();
        let has_stroke = s.style.stroke_paint().is_some();
        let (clip, mask) = if clip_and_mask {
            (s.clip_path.as_ref(), s.mask.as_ref())
        } else {
            (None, None)
        };
        // A fill and a stroke with an opacity are one group: the stroke
        // must not show the fill below it.
        if clip.is_none() && mask.is_none() && !(opacity < 1.0 && has_fill && has_stroke) {
            let alpha = alpha * opacity;
            self.paint_fill(dev, s, &dp, sm, alpha, warned);
            self.paint_stroke(dev, s, &dp, sm, alpha, warned);
            self.paint_markers(dev, s, sm, alpha, warned);
            return;
        }
        if warned.group_depth.get() >= MAX_GROUP_NESTING_DEPTH {
            self.log_group_depth_cap_once(warned);
            self.paint_fill(dev, s, &dp, sm, alpha * opacity, warned);
            self.paint_stroke(dev, s, &dp, sm, alpha * opacity, warned);
        } else {
            dev.save();
            dev.begin_group();
            warned.group_depth.set(warned.group_depth.get() + 1);
            self.paint_fill(dev, s, &dp, sm, alpha, warned);
            self.paint_stroke(dev, s, &dp, sm, alpha, warned);
            warned.group_depth.set(warned.group_depth.get() - 1);
            let bounds = || s.path.bounds();
            let clip_mask: Option<GroupMask> =
                clip.map(|cp| self.build_clip_mask(dev, cp, sm, Some(&bounds)));
            let soft_mask = mask.and_then(|mk| self.build_mask(dev, mk, sm, Some(&bounds)));
            dev.end_group(
                opacity,
                BlendMode::Normal,
                clip_mask.as_ref(),
                soft_mask.as_ref(),
            );
            dev.restore();
        }
        self.paint_markers(dev, s, sm, alpha * opacity, warned);
    }

    fn paint_fill(
        &self,
        dev: &mut dyn Device,
        s: &Shape,
        dp: &Path,
        sm: Matrix,
        alpha: f64,
        warned: &Warn,
    ) {
        let rule = s.style.fill_paint().map_or(FillRule::NonZero, |fp| fp.rule);
        if let Some(g) = &s.fill_gradient {
            fill_gradient(dev, dp, rule, g, sm, alpha);
        } else if let Some(p) = &s.fill_pattern {
            let ctx = PaintCtx {
                m: sm,
                alpha,
                warned,
            };
            self.fill_pattern(dev, dp, rule, p, ctx);
        } else if let Some(mut fp) = s.style.fill_paint() {
            fp.color.a = scale_alpha(fp.color.a, alpha);
            dev.fill(dp, &fp);
        }
    }

    fn paint_stroke(
        &self,
        dev: &mut dyn Device,
        s: &Shape,
        dp: &Path,
        sm: Matrix,
        alpha: f64,
        warned: &Warn,
    ) {
        if s.stroke_gradient.is_some() || s.stroke_pattern.is_some() {
            self.log_stroke_gradient_once(warned);
        }
        let Some(mut sp) = s.style.stroke_paint() else {
            return;
        };
        // The device has device units: the width and the dashes follow
        // the scale of the matrix.
        let sf = sm.scale_factor();
        if sf == 0.0 {
            return;
        }
        sp.color.a = scale_alpha(sp.color.a, alpha);
        sp.width *= sf;
        sp.dash_phase *= sf;
        for d in &mut sp.dash_array {
            *d *= sf;
        }
        dev.stroke(dp, &sp);
    }

    /// Fills a path with the tiles of a pattern.
    pub(crate) fn fill_pattern(
        &self,
        dev: &mut dyn Device,
        dp: &Path,
        rule: FillRule,
        p: &PatternPaint,
        ctx: PaintCtx<'_>,
    ) {
        let PaintCtx {
            m: sm,
            alpha,
            warned,
        } = ctx;
        if warned.pattern_depth.get() >= MAX_PATTERN_NESTING_DEPTH {
            self.log_once(&warned.depth_cap, || {
                format!("svg: <pattern> nesting exceeded {MAX_PATTERN_NESTING_DEPTH} levels; deeper tiles were not painted")
            });
            return;
        }
        if warned.draw_calls.get() >= MAX_DRAW_CALLS {
            self.log_draw_budget_cap_once(warned);
            return;
        }
        let ctm = p.m.then(sm);
        let Some(inv) = ctm.invert() else {
            return;
        };
        let (x0, y0, cw, ch) = (p.x, p.y, p.cell_w, p.cell_h);
        if cw <= 0.0 || ch <= 0.0 {
            return;
        }
        let Some(b) = dp.bounds() else {
            return;
        };
        // The cells that cover the box of the path, in pattern space.
        let (mut t_min_x, mut t_min_y) = (f64::INFINITY, f64::INFINITY);
        let (mut t_max_x, mut t_max_y) = (f64::NEG_INFINITY, f64::NEG_INFINITY);
        for (cx, cy) in [
            (b.min_x, b.min_y),
            (b.max_x, b.min_y),
            (b.min_x, b.max_y),
            (b.max_x, b.max_y),
        ] {
            let (tx, ty) = inv.apply(cx, cy);
            (t_min_x, t_max_x) = (t_min_x.min(tx), t_max_x.max(tx));
            (t_min_y, t_max_y) = (t_min_y.min(ty), t_max_y.max(ty));
        }
        let cell = |v: f64| v as i64;
        let (i_min, mut i_max) = (
            cell(((t_min_x - x0) / cw).floor()),
            cell(((t_max_x - x0) / cw).ceil()),
        );
        let (j_min, mut j_max) = (
            cell(((t_min_y - y0) / ch).floor()),
            cell(((t_max_y - y0) / ch).ceil()),
        );
        if i_max < i_min || j_max < j_min {
            return;
        }
        let (cols, rows) = (
            i_max.saturating_sub(i_min).saturating_add(1),
            j_max.saturating_sub(j_min).saturating_add(1),
        );
        if cols <= 0 || rows <= 0 {
            return;
        }
        if cols.saturating_mul(rows) > MAX_PATTERN_TILE_CELLS {
            self.log_once(&warned.pattern_cap, || {
                format!("svg: <pattern> tile count exceeded {MAX_PATTERN_TILE_CELLS} cells; painting was truncated to a centered window")
            });
            let side = (MAX_PATTERN_TILE_CELLS as f64).sqrt() as i64;
            i_max = i_min + cols.min(side) - 1;
            j_max = j_min + rows.min(side) - 1;
        }

        dev.save();
        dev.push_clip(dp, rule);
        let mut cell_path = Path::new();
        cell_path.move_to(0.0, 0.0);
        cell_path.line_to(cw, 0.0);
        cell_path.line_to(cw, ch);
        cell_path.line_to(0.0, ch);
        cell_path.close();
        warned.pattern_depth.set(warned.pattern_depth.get() + 1);
        'cells: for j in j_min..=j_max {
            for i in i_min..=i_max {
                if warned.draw_calls.get() >= MAX_DRAW_CALLS {
                    self.log_draw_budget_cap_once(warned);
                    break 'cells;
                }
                let cell_m = Matrix::translate(x0 + i as f64 * cw, y0 + j as f64 * ch).then(ctm);
                warned.draw_calls.set(warned.draw_calls.get() + 1);
                dev.save();
                dev.push_clip(&cell_path.transform(cell_m), FillRule::NonZero);
                self.paint_group(dev, &p.tile, p.content_m.then(cell_m), alpha, warned);
                dev.restore();
            }
        }
        warned.pattern_depth.set(warned.pattern_depth.get() - 1);
        dev.restore();
    }
}

/// Fills a path with a gradient: the path is the clip of the shading.
pub(crate) fn fill_gradient(
    dev: &mut dyn Device,
    dp: &Path,
    rule: FillRule,
    g: &GradientPaint,
    sm: Matrix,
    alpha: f64,
) {
    let ctm = g.m.then(sm);
    dev.save();
    dev.push_clip(dp, rule);
    if alpha < 1.0 {
        let shader = AlphaShader {
            inner: g.shader.as_ref(),
            alpha,
        };
        dev.fill_shading(&shader, ctm, BlendMode::Normal);
    } else {
        dev.fill_shading(g.shader.as_ref(), ctm, BlendMode::Normal);
    }
    dev.restore();
}

/// A shader with its alpha multiplied by a factor.
struct AlphaShader<'a> {
    inner: &'a dyn Shader,
    alpha: f64,
}

impl Shader for AlphaShader<'_> {
    fn color_at(&self, x: f64, y: f64) -> Option<Rgba8> {
        let mut c = self.inner.color_at(x, y)?;
        c.a = scale_alpha(c.a, self.alpha);
        Some(c)
    }

    fn describe(&self) -> Option<ShadingDesc> {
        let mut desc = self.inner.describe()?;
        for s in &mut desc.stops {
            s.color.a = scale_alpha(s.color.a, self.alpha);
        }
        Some(desc)
    }
}

impl VectorScene for Renderer {
    fn draw_vector(&self, dev: &mut dyn Device, ctm: Matrix) {
        let warned = Warn::default();
        let m0 = self.scene.root_m.then(ctm);
        self.paint_group(dev, &self.scene.root, m0, 1.0, &warned);
    }
}
