//! `vello_cpu` is deferred: paint calls are recorded in a `RenderContext` and
//! rasterized one time in [`RasterDevice::finish`].
//!
//! A group is a native vello layer (`push_layer`) with its opacity, blend
//! mode and mask. vello clips each path of the content one at a time with
//! each clip path that is pushed; a clip applied to the content and again to
//! the layer is applied 2 times at its edges. So the clip goes into the
//! layer: when a group starts, the innermost clip path is popped and given
//! as the clip of the layer (vello intersects it with the clip paths that are
//! still pushed), and then the other clip paths are popped. The content is
//! clipped only by the clips that it pushes. When the group ends, the layer
//! is popped and the clip paths are pushed again.
//!
//! With a mask and an opacity below 1, the opacity is multiplied into the
//! mask: one rounding to u8 less than with the two given to vello.

use std::sync::Arc;

use omnidoc_render::{
    AlphaKind, AlphaMask, BlendMode, Device, FillPaint, FillRule, GlyphRef, GroupMask, LineCap,
    LineJoin, MaskPath, Matrix, Path, Pixmap, Rgba8, Segment, Shader, StrokePaint,
};
use vello_cpu::color::{AlphaColor, Srgb};
use vello_cpu::kurbo::{Affine, BezPath, Cap, Join, PathEl, Rect, Stroke};
use vello_cpu::peniko::{self, Fill, ImageAlphaType, ImageQuality, ImageSampler, Mix};
use vello_cpu::{
    Image, ImageSource, Level, Mask, PixelMetadata, RenderContext, RenderSettings, Resources,
};

use crate::util::{combine_masks, full_rect, image_matrix, pixel_mask_value, scale_mask};

type Bounds = (i32, i32, i32, i32);

/// A clip path that is pushed in vello, with its fill rule. `axis_rect` is
/// true for a rectangle with its sides on the pixel axes.
struct Clip {
    path: BezPath,
    rule: Fill,
    axis_rect: bool,
}

/// One `save` level: a conservative bounding box of the active clip
/// (`None` = no clip), and the clip paths pushed in this level, in order.
#[derive(Default)]
struct ClipLevel {
    bounds: Option<Bounds>,
    clips: Vec<Clip>,
}

pub struct RasterDevice {
    w: u16,
    h: u16,
    ctx: RenderContext,
    levels: Vec<ClipLevel>,
    /// The `save` levels of the scope around each open group.
    groups: Vec<Vec<ClipLevel>>,
    /// Contexts of clip masks, for reuse.
    spare: Vec<RenderContext>,
}

fn settings() -> RenderSettings {
    RenderSettings {
        level: Level::new(),
        num_threads: 0,
    }
}

impl RasterDevice {
    /// A device of `w` × `h` pixels, filled with `background`.
    ///
    /// `None` if a dimension is zero or more than `u16::MAX` (the `vello_cpu`
    /// limit).
    ///
    /// Rendering is single-threaded: pages are rendered in parallel, one
    /// device for each page.
    pub fn new(w: u32, h: u32, background: Rgba8) -> Option<Self> {
        let (w, h) = (u16::try_from(w).ok()?, u16::try_from(h).ok()?);
        if w == 0 || h == 0 {
            return None;
        }
        let mut ctx = RenderContext::new_with(w, h, settings());
        if background.a != 0 {
            ctx.set_paint(color(background));
            ctx.fill_rect(&Rect::new(0.0, 0.0, f64::from(w), f64::from(h)));
        }
        Some(Self {
            w,
            h,
            ctx,
            levels: vec![ClipLevel::default()],
            groups: Vec::new(),
            spare: Vec::new(),
        })
    }

    /// Rasterizes the recorded paint calls. The result is premultiplied.
    ///
    /// A group that is still open is closed and composited.
    pub fn finish(mut self) -> Pixmap {
        while !self.groups.is_empty() {
            self.end_group();
        }
        let data = render(&mut self.ctx).data_as_u8_slice().to_vec();
        Pixmap {
            width: u32::from(self.w),
            height: u32::from(self.h),
            alpha: AlphaKind::Premultiplied,
            data,
        }
    }

    fn child_ctx(&mut self, w: u16, h: u16) -> RenderContext {
        match self.spare.pop() {
            Some(mut c) if c.width() == w && c.height() == h => {
                c.reset();
                c
            }
            _ => RenderContext::new_with(w, h, settings()),
        }
    }

    fn fill_solid(&mut self, path: &Path, c: Rgba8, rule: FillRule, blend: BlendMode) {
        if path.is_empty() {
            return;
        }
        self.ctx.set_paint(color(c));
        self.ctx.set_fill_rule(fill_rule(rule));
        self.ctx.set_blend_mode(blend_mode(blend));
        self.ctx.fill_path(&bez(path));
    }

    /// Draws `pix` with its top-left pixel at a whole device pixel, one
    /// image pixel for each device pixel.
    fn draw_layer_at(&mut self, pix: vello_cpu::Pixmap, origin: (f64, f64), blend: BlendMode) {
        let (pw, ph) = (f64::from(pix.width()), f64::from(pix.height()));
        let img = Image {
            image: ImageSource::Pixmap(Arc::new(pix)),
            sampler: ImageSampler {
                quality: ImageQuality::Low,
                ..Default::default()
            },
        };
        self.ctx.set_paint(img);
        self.ctx.set_paint_transform(Affine::translate(origin));
        self.ctx.set_blend_mode(blend_mode(blend));
        self.ctx
            .fill_rect(&Rect::new(origin.0, origin.1, origin.0 + pw, origin.1 + ph));
        self.ctx.reset_paint_transform();
    }

    /// The pixels of the rectangle at `(x0, y0)`, `bw` × `bh`, that the
    /// active clip can cover, row by row; `None` if each pixel of the
    /// rectangle can (the clip paths are rectangles on the pixel axes, so
    /// the rectangle is their bounds). A pixel is in the reach of the clip
    /// if it is in the reach of each clip path ([`path_reach`]).
    fn clip_reach(&self, x0: usize, y0: usize, bw: usize, bh: usize) -> Option<Vec<bool>> {
        let mut shapes = self
            .levels
            .iter()
            .flat_map(|l| &l.clips)
            .filter(|c| !c.axis_rect);
        let first = shapes.next()?;
        let origin = (x0 as f64, y0 as f64);
        let mut reach = path_reach(&first.path, first.rule, origin, bw, bh);
        for c in shapes {
            let more = path_reach(&c.path, c.rule, origin, bw, bh);
            for (r, m) in reach.iter_mut().zip(more) {
                *r &= m;
            }
        }
        Some(reach)
    }
}

/// The flattening tolerance of [`path_reach`], in pixels.
const REACH_TOLERANCE: f64 = 0.05;

/// The pixels of a `bw` × `bh` rectangle at `origin` that the fill of
/// `path` can cover in part, row by row.
///
/// A pixel is in the reach if the centre line of its row is inside the
/// path there (by the fill rule), or if an edge of the path passes within
/// one pixel of it. A pixel that the path covers in part has the edge in
/// it, or is inside; the margin of one pixel holds the difference between
/// this flattening and the one of the rasterizer. A path with a coordinate
/// that is not finite reaches each pixel.
fn path_reach(path: &BezPath, rule: Fill, origin: (f64, f64), bw: usize, bh: usize) -> Vec<bool> {
    // The edges, as (xa, ya, xb, yb) from the origin; each subpath is closed.
    let mut edges: Vec<[f64; 4]> = Vec::new();
    let (mut start, mut cur) = ((0.0, 0.0), (0.0, 0.0));
    let mut finite = true;
    let rel = |p: vello_cpu::kurbo::Point| (p.x - origin.0, p.y - origin.1);
    let close = |edges: &mut Vec<[f64; 4]>, cur: (f64, f64), start: (f64, f64)| {
        if cur != start {
            edges.push([cur.0, cur.1, start.0, start.1]);
        }
    };
    vello_cpu::kurbo::flatten(path.iter(), REACH_TOLERANCE, |el| match el {
        PathEl::MoveTo(p) => {
            close(&mut edges, cur, start);
            (start, cur) = (rel(p), rel(p));
            finite &= p.is_finite();
        }
        PathEl::LineTo(p) => {
            let p = rel(p);
            edges.push([cur.0, cur.1, p.0, p.1]);
            cur = p;
            finite &= p.0.is_finite() && p.1.is_finite();
        }
        PathEl::ClosePath => {
            close(&mut edges, cur, start);
            cur = start;
        }
        // `flatten` gives lines only.
        PathEl::QuadTo(..) | PathEl::CurveTo(..) => finite = false,
    });
    close(&mut edges, cur, start);
    if !finite {
        return vec![true; bw * bh];
    }
    let span = |e: &[f64; 4]| (e[1].min(e[3]), e[1].max(e[3]));
    edges.sort_by(|a, b| span(a).0.total_cmp(&span(b).0));

    let mut reach = vec![false; bw * bh];
    let mark = |row: &mut [bool], from: f64, to: f64| {
        let last = bw as f64 - 1.0;
        let (a, b) = (from.floor().max(0.0), to.floor().min(last));
        if a <= b {
            row[a as usize..=b as usize].fill(true);
        }
    };
    let (mut next, mut active) = (0usize, Vec::<usize>::new());
    let mut crossings: Vec<(f64, i32)> = Vec::new();
    for (r, row) in reach.chunks_exact_mut(bw.max(1)).enumerate() {
        let (top, bottom, centre) = (r as f64 - 1.0, r as f64 + 2.0, r as f64 + 0.5);
        while next < edges.len() && span(&edges[next]).0 <= bottom {
            active.push(next);
            next += 1;
        }
        active.retain(|&i| span(&edges[i]).1 >= top);
        crossings.clear();
        for &i in &active {
            let [xa, ya, xb, yb] = edges[i];
            let (lo, hi) = span(&edges[i]);
            if hi < top || lo > bottom {
                continue;
            }
            if ya == yb {
                mark(row, xa.min(xb) - 1.0, xa.max(xb) + 1.0);
                continue;
            }
            let x_at = |y: f64| xa + (y - ya) / (yb - ya) * (xb - xa);
            let (x1, x2) = (x_at(lo.max(top)), x_at(hi.min(bottom)));
            mark(row, x1.min(x2) - 1.0, x1.max(x2) + 1.0);
            if lo <= centre && centre < hi {
                crossings.push((x_at(centre), if yb > ya { 1 } else { -1 }));
            }
        }
        crossings.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut winding = 0;
        for pair in crossings.windows(2) {
            winding += pair[0].1;
            let inside = match rule {
                Fill::NonZero => winding != 0,
                Fill::EvenOdd => winding % 2 != 0,
            };
            if inside {
                mark(row, pair[0].0, pair[1].0);
            }
        }
    }
    reach
}

/// True if the path is one rectangle with its sides on the pixel axes.
fn is_axis_rect(path: &Path) -> bool {
    let mut pts = Vec::with_capacity(5);
    for (i, s) in path.segments.iter().enumerate() {
        match *s {
            Segment::MoveTo(p) if i == 0 => pts.push(p),
            Segment::LineTo(p) if i > 0 => pts.push(p),
            Segment::Close if i + 1 == path.segments.len() => {}
            _ => return false,
        }
    }
    if pts.len() == 5 && pts[4] == pts[0] {
        pts.pop();
    }
    pts.len() == 4
        && (0..4).all(|i| {
            let (a, b) = (pts[i], pts[(i + 1) % 4]);
            let (c, d) = (pts[(i + 2) % 4], pts[(i + 3) % 4]);
            // Each side is on an axis, and the sides turn: x, y, x, y.
            let horizontal = a.y == b.y && a.x != b.x;
            let vertical = a.x == b.x && a.y != b.y;
            (horizontal && c.y == d.y && b.x == c.x) || (vertical && c.x == d.x && b.y == c.y)
        })
}

fn render(ctx: &mut RenderContext) -> vello_cpu::Pixmap {
    ctx.flush();
    let mut pix = vello_cpu::Pixmap::new(ctx.width(), ctx.height());
    ctx.render(&mut pix, &mut Resources::new());
    pix
}

fn color(c: Rgba8) -> AlphaColor<Srgb> {
    AlphaColor::from_rgba8(c.r, c.g, c.b, c.a)
}

fn fill_rule(r: FillRule) -> Fill {
    match r {
        FillRule::NonZero => Fill::NonZero,
        FillRule::EvenOdd => Fill::EvenOdd,
    }
}

fn blend_mode(b: BlendMode) -> peniko::BlendMode {
    let mix = match b {
        BlendMode::Normal => Mix::Normal,
        BlendMode::Multiply => Mix::Multiply,
        BlendMode::Screen => Mix::Screen,
        BlendMode::Overlay => Mix::Overlay,
        BlendMode::Darken => Mix::Darken,
        BlendMode::Lighten => Mix::Lighten,
        BlendMode::ColorDodge => Mix::ColorDodge,
        BlendMode::ColorBurn => Mix::ColorBurn,
        BlendMode::HardLight => Mix::HardLight,
        BlendMode::SoftLight => Mix::SoftLight,
        BlendMode::Difference => Mix::Difference,
        BlendMode::Exclusion => Mix::Exclusion,
        BlendMode::Hue => Mix::Hue,
        BlendMode::Saturation => Mix::Saturation,
        BlendMode::Color => Mix::Color,
        BlendMode::Luminosity => Mix::Luminosity,
    };
    mix.into()
}

/// Converts a path. A segment with no current point gets one, so that the
/// output of earlier versions does not change: a `LineTo` starts the subpath
/// at its own point, a `CubeTo` starts it at the current point (the origin,
/// or the start of the subpath that was closed last). kurbo panics on such a
/// segment.
fn bez(path: &Path) -> BezPath {
    let mut b = BezPath::with_capacity(path.segments.len());
    let mut open = false;
    let (mut start, mut cur) = ((0.0, 0.0), (0.0, 0.0));
    for s in &path.segments {
        match *s {
            Segment::MoveTo(p) => {
                b.move_to((p.x, p.y));
                (start, cur, open) = ((p.x, p.y), (p.x, p.y), true);
            }
            Segment::LineTo(p) => {
                if open {
                    b.line_to((p.x, p.y));
                } else {
                    b.move_to((p.x, p.y));
                    (start, open) = ((p.x, p.y), true);
                }
                cur = (p.x, p.y);
            }
            Segment::CubeTo { c1, c2, to, .. } => {
                if !open {
                    b.move_to(cur);
                    (start, open) = (cur, true);
                }
                b.curve_to((c1.x, c1.y), (c2.x, c2.y), (to.x, to.y));
                cur = (to.x, to.y);
            }
            Segment::Close => {
                if open {
                    b.close_path();
                    (cur, open) = (start, false);
                }
            }
        }
    }
    b
}

fn affine(m: Matrix) -> Affine {
    Affine::new([m.a, m.b, m.c, m.d, m.e, m.f])
}

fn vello_pixmap(img: &Pixmap) -> Option<vello_cpu::Pixmap> {
    let (w, h) = (
        u16::try_from(img.width).ok()?,
        u16::try_from(img.height).ok()?,
    );
    let alpha_type = match img.alpha {
        AlphaKind::Straight => ImageAlphaType::Alpha,
        AlphaKind::Premultiplied => ImageAlphaType::AlphaPremultiplied,
    };
    Some(vello_cpu::Pixmap::from_parts(
        img.data.clone(),
        w,
        h,
        PixelMetadata {
            may_have_transparency: true,
            alpha_type,
        },
    ))
}

fn intersect(a: Option<Bounds>, b: Bounds) -> Bounds {
    match a {
        None => b,
        Some(a) => (a.0.max(b.0), a.1.max(b.1), a.2.min(b.2), a.3.min(b.3)),
    }
}

/// A shading with this many pixels or more is sampled on each core.
const PARALLEL_SHADING_SAMPLES: usize = 1 << 15;

impl Device for RasterDevice {
    fn size(&self) -> (u32, u32) {
        (u32::from(self.w), u32::from(self.h))
    }

    fn fill(&mut self, path: &Path, p: &FillPaint) {
        self.fill_solid(path, p.color, p.rule, p.blend);
    }

    fn stroke(&mut self, path: &Path, p: &StrokePaint) {
        if path.is_empty() {
            return;
        }
        // PDF: a zero width is the thinnest line; the default miter limit is 10.
        let width = if p.width > 0.0 { p.width } else { 1.0 };
        let miter_limit = if p.miter_limit >= 1.0 {
            p.miter_limit
        } else {
            10.0
        };
        let mut stroke = Stroke::new(width)
            .with_caps(match p.cap {
                LineCap::Butt => Cap::Butt,
                LineCap::Round => Cap::Round,
                LineCap::Square => Cap::Square,
            })
            .with_join(match p.join {
                LineJoin::Miter => Join::Miter,
                LineJoin::Round => Join::Round,
                LineJoin::Bevel => Join::Bevel,
            })
            .with_miter_limit(miter_limit);
        if !p.dash_array.is_empty() {
            stroke = stroke.with_dashes(p.dash_phase, p.dash_array.iter().copied());
        }
        self.ctx.set_stroke(stroke);
        self.ctx.set_paint(color(p.color));
        self.ctx.set_blend_mode(blend_mode(p.blend));
        self.ctx.stroke_path(&bez(path));
    }

    fn draw_image(&mut self, img: &Pixmap, ctm: Matrix, alpha: f64, blend: BlendMode) {
        if alpha <= 0.0 || img.width == 0 || img.height == 0 {
            return;
        }
        let Some(pix) = vello_pixmap(img) else { return };
        let mut quad = Path::new();
        quad.move_to(0.0, 0.0);
        quad.line_to(1.0, 0.0);
        quad.line_to(1.0, 1.0);
        quad.line_to(0.0, 1.0);
        quad.close();
        self.ctx.set_paint(Image {
            image: ImageSource::Pixmap(Arc::new(pix)),
            sampler: ImageSampler {
                quality: ImageQuality::Low,
                alpha: alpha.min(1.0) as f32,
                ..Default::default()
            },
        });
        self.ctx
            .set_paint_transform(affine(image_matrix(img.width, img.height, ctm)));
        self.ctx.set_fill_rule(Fill::NonZero);
        self.ctx.set_blend_mode(blend_mode(blend));
        self.ctx.fill_path(&bez(&quad.transform(ctm)));
        self.ctx.reset_paint_transform();
    }

    fn fill_glyph(&mut self, outline: &Path, c: Rgba8, blend: BlendMode) {
        self.fill_solid(outline, c, FillRule::NonZero, blend);
    }

    fn draw_glyph(&mut self, g: &GlyphRef<'_>) {
        // The shared outline: a face that keeps its outlines does not decode
        // a glyph again for each draw.
        if let Some(outline) = g.face.outline_shared(g.gid) {
            self.fill_solid(
                &outline.transform(g.transform),
                g.color,
                FillRule::NonZero,
                g.blend,
            );
        }
    }

    fn fill_shading(&mut self, shader: &dyn Shader, ctm: Matrix, blend: BlendMode) {
        let Some(inv) = ctm.invert() else { return };
        let (w, h) = (usize::from(self.w), usize::from(self.h));
        let full = (0, 0, w as i32, h as i32);
        let (x0, y0, x1, y1) = intersect(self.levels.last().and_then(|l| l.bounds), full);
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        // The surface is the bounds of the clip, not the page: a gradient
        // in tiles gives many small shadings.
        let (x0, y0, x1, y1) = (x0 as usize, y0 as usize, x1 as usize, y1 as usize);
        let (bw, bh) = (x1 - x0, y1 - y0);
        // The layer is drawn one image pixel for each device pixel, with
        // nearest sampling, under the clip: a pixel that the clip does not
        // cover is not read, and is not sampled.
        let reach = self.clip_reach(x0, y0, bw, bh);
        let mut data = vec![0u8; bw * bh * 4];
        let sample_rows = |first_row: usize, rows: &mut [u8]| {
            for (dy, row) in rows.chunks_exact_mut(bw * 4).enumerate() {
                let y = first_row + dy;
                let in_reach = reach.as_ref().map(|r| &r[(y - y0) * bw..(y - y0 + 1) * bw]);
                for (dx, px) in row.chunks_exact_mut(4).enumerate() {
                    if in_reach.is_some_and(|r| !r[dx]) {
                        continue;
                    }
                    let (ux, uy) = inv.apply((x0 + dx) as f64 + 0.5, y as f64 + 0.5);
                    let Some(c) = shader.color_at(ux, uy) else {
                        continue;
                    };
                    let a = u32::from(c.a);
                    px[0] = ((u32::from(c.r) * a + 127) / 255) as u8;
                    px[1] = ((u32::from(c.g) * a + 127) / 255) as u8;
                    px[2] = ((u32::from(c.b) * a + 127) / 255) as u8;
                    px[3] = c.a;
                }
            }
        };
        // Each pixel is a function of its position only, so the rows of a
        // large shading are sampled on each core. The result is the same.
        let threads = if bw * bh >= PARALLEL_SHADING_SAMPLES {
            std::thread::available_parallelism()
                .map_or(1, usize::from)
                .min(bh)
        } else {
            1
        };
        if threads <= 1 {
            sample_rows(y0, &mut data);
        } else {
            let rows_each = bh.div_ceil(threads);
            let trace = omnidoc_render::TraceContext::capture();
            std::thread::scope(|scope| {
                for (i, part) in data.chunks_mut(rows_each * bw * 4).enumerate() {
                    let (sample_rows, trace) = (&sample_rows, &trace);
                    scope.spawn(move || trace.run(|| sample_rows(y0 + i * rows_each, part)));
                }
            });
        }
        let meta = PixelMetadata {
            may_have_transparency: true,
            alpha_type: ImageAlphaType::AlphaPremultiplied,
        };
        let pix = vello_cpu::Pixmap::from_parts(data, bw as u16, bh as u16, meta);
        self.draw_layer_at(pix, (x0 as f64, y0 as f64), blend);
    }

    fn push_clip(&mut self, path: &Path, rule: FillRule) {
        if path.is_empty() {
            return;
        }
        let Some(top) = self.levels.last_mut() else {
            return;
        };
        let pb = path.bounds().map_or((0, 0, 0, 0), |r| {
            (
                r.min_x.floor() as i32,
                r.min_y.floor() as i32,
                r.max_x.ceil() as i32,
                r.max_y.ceil() as i32,
            )
        });
        top.bounds = Some(intersect(top.bounds, pb));
        let clip = Clip {
            path: bez(path),
            rule: fill_rule(rule),
            axis_rect: is_axis_rect(path),
        };
        self.ctx.set_fill_rule(clip.rule);
        self.ctx.push_clip_path(&clip.path);
        top.clips.push(clip);
    }

    fn begin_group(
        &mut self,
        alpha: f64,
        blend: BlendMode,
        clip_mask: Option<&GroupMask>,
        soft_mask: Option<&GroupMask>,
    ) {
        // Not `clamp`: an alpha that is NaN composites nothing.
        let alpha = if alpha > 0.0 { alpha.min(1.0) } else { 0.0 };
        let mut opacity = alpha as f32;
        let mask = combine_masks(
            u32::from(self.w),
            u32::from(self.h),
            &[clip_mask, soft_mask],
        )
        .map(|mut data| {
            if alpha < 1.0 {
                scale_mask(&mut data, alpha);
                opacity = 1.0;
            }
            Mask::from_parts(data, self.w, self.h)
        });
        let mut clips = self.levels.iter().flat_map(|l| &l.clips).rev();
        let layer_clip = clips.next();
        if let Some(c) = layer_clip {
            self.ctx.pop_clip();
            self.ctx.set_fill_rule(c.rule);
        }
        self.ctx.push_layer(
            layer_clip.map(|c| &c.path),
            Some(blend_mode(blend)),
            Some(opacity),
            mask,
            None,
        );
        for _ in clips {
            self.ctx.pop_clip();
        }
        let levels = std::mem::replace(&mut self.levels, vec![ClipLevel::default()]);
        self.groups.push(levels);
    }

    fn end_group(&mut self) {
        let Some(levels) = self.groups.pop() else {
            return;
        };
        for _ in self.levels.iter().flat_map(|l| &l.clips) {
            self.ctx.pop_clip();
        }
        self.ctx.pop_layer();
        self.levels = levels;
        for c in self.levels.iter().flat_map(|l| &l.clips) {
            self.ctx.set_fill_rule(c.rule);
            self.ctx.push_clip_path(&c.path);
        }
    }

    fn save(&mut self) {
        let bounds = self.levels.last().and_then(|l| l.bounds);
        self.levels.push(ClipLevel {
            bounds,
            clips: Vec::new(),
        });
    }

    fn restore(&mut self) {
        let in_group = !self.groups.is_empty();
        let level = if self.levels.len() > 1 {
            self.levels.pop()
        } else if in_group {
            None // a restore must not pop past the start of the group
        } else {
            // A restore on the base level removes the clip.
            self.levels.last_mut().map(std::mem::take)
        };
        for _ in level.iter().flat_map(|l| &l.clips) {
            self.ctx.pop_clip();
        }
    }

    fn build_clip_mask(&mut self, paths: &[MaskPath<'_>]) -> GroupMask {
        let mut ctx = self.child_ctx(self.w, self.h);
        ctx.set_paint(color(Rgba8::new(255, 255, 255, 255)));
        ctx.set_blend_mode(blend_mode(BlendMode::Normal));
        let mut any = false;
        for mp in paths.iter().filter(|mp| !mp.path.is_empty()) {
            ctx.set_fill_rule(fill_rule(mp.rule));
            ctx.fill_path(&bez(mp.path));
            any = true;
        }
        let mask = if any {
            let data = render(&mut ctx)
                .data_as_u8_slice()
                .chunks_exact(4)
                .map(|p| p[3])
                .collect();
            AlphaMask {
                rect: full_rect(u32::from(self.w), u32::from(self.h)),
                data,
            }
        } else {
            AlphaMask::empty()
        };
        self.spare.push(ctx);
        Arc::new(mask)
    }

    fn build_luminance_mask(
        &mut self,
        size: (u32, u32),
        alpha_only: bool,
        paint: &mut dyn FnMut(&mut dyn Device),
    ) -> Option<GroupMask> {
        let Some(mut scratch) = RasterDevice::new(size.0, size.1, Rgba8::default()) else {
            return Some(Arc::new(AlphaMask::empty()));
        };
        paint(&mut scratch);
        let data = scratch
            .finish()
            .data
            .chunks_exact(4)
            .map(|p| pixel_mask_value([p[0], p[1], p[2], p[3]], alpha_only))
            .collect();
        Some(Arc::new(AlphaMask {
            rect: full_rect(size.0, size.1),
            data,
        }))
    }

    fn render_offscreen(
        &mut self,
        size: (u32, u32),
        paint: &mut dyn FnMut(&mut dyn Device),
    ) -> Option<Pixmap> {
        let mut scratch = RasterDevice::new(size.0, size.1, Rgba8::default())?;
        paint(&mut scratch);
        Some(scratch.finish())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn polygon(pts: &[(f64, f64)]) -> Path {
        let mut p = Path::new();
        p.move_to(pts[0].0, pts[0].1);
        for &(x, y) in &pts[1..] {
            p.line_to(x, y);
        }
        p.close();
        p
    }

    /// A circle of four cubic arcs.
    fn circle(cx: f64, cy: f64, r: f64) -> Path {
        let k = 0.5523 * r;
        let mut p = Path::new();
        p.move_to(cx + r, cy);
        p.cube_to(cx + r, cy + k, cx + k, cy + r, cx, cy + r);
        p.cube_to(cx - k, cy + r, cx - r, cy + k, cx - r, cy);
        p.cube_to(cx - r, cy - k, cx - k, cy - r, cx, cy - r);
        p.cube_to(cx + k, cy - r, cx + r, cy - k, cx + r, cy);
        p.close();
        p
    }

    #[test]
    fn axis_rectangles() {
        let rect = [(1.5, 2.0), (9.0, 2.0), (9.0, 7.25), (1.5, 7.25)];
        assert!(is_axis_rect(&polygon(&rect)));
        let mut closed = rect.to_vec();
        closed.push(rect[0]);
        assert!(is_axis_rect(&polygon(&closed)));
        assert!(!is_axis_rect(&polygon(&[
            (0.0, 0.0),
            (5.0, 1.0),
            (5.0, 6.0),
            (0.0, 5.0)
        ])));
        assert!(!is_axis_rect(&polygon(&[
            (0.0, 0.0),
            (5.0, 0.0),
            (5.0, 5.0)
        ])));
        assert!(!is_axis_rect(&circle(5.0, 5.0, 3.0)));
        assert!(!is_axis_rect(&polygon(&[
            (0.0, 0.0),
            (5.0, 0.0),
            (5.0, 0.0),
            (0.0, 0.0)
        ])));
    }

    /// Each pixel that the rasterizer covers is in the reach; most pixels
    /// far from the path are not.
    #[test]
    fn reach_holds_each_covered_pixel() {
        let star = polygon(&[
            (20.0, 1.3),
            (31.7, 38.6),
            (1.2, 15.4),
            (38.9, 15.1),
            (8.4, 38.8),
        ]);
        let shapes = [
            (circle(20.3, 19.7, 17.6), FillRule::NonZero),
            (star.clone(), FillRule::EvenOdd),
            (star, FillRule::NonZero),
            (
                polygon(&[(3.0, 3.0), (37.0, 3.5), (3.5, 3.9)]),
                FillRule::NonZero,
            ),
        ];
        for (shape, rule) in &shapes {
            for (ox, oy) in [(0.0, 0.0), (0.37, 0.81), (-0.5, 0.25)] {
                let path = shape.transform(Matrix::translate(ox, oy));
                let mut dev = RasterDevice::new(40, 40, Rgba8::default()).unwrap();
                dev.fill(
                    &path,
                    &FillPaint {
                        color: Rgba8::new(0, 0, 0, 255),
                        rule: *rule,
                        blend: BlendMode::Normal,
                    },
                );
                let pix = dev.finish();
                let reach = path_reach(&bez(&path), fill_rule(*rule), (0.0, 0.0), 40, 40);
                for (i, px) in pix.data.chunks_exact(4).enumerate() {
                    assert!(px[3] == 0 || reach[i], "pixel {i} covered, not in reach");
                }
                let outside = pix
                    .data
                    .chunks_exact(4)
                    .zip(&reach)
                    .filter(|(px, r)| px[3] == 0 && !**r)
                    .count();
                assert!(outside > 0, "the reach has each pixel");
            }
        }
    }

    #[test]
    fn reach_of_a_path_that_is_not_finite_is_everything() {
        let path = polygon(&[(0.0, 0.0), (f64::NAN, 3.0), (3.0, 3.0)]);
        let reach = path_reach(&bez(&path), Fill::NonZero, (0.0, 0.0), 4, 4);
        assert!(reach.iter().all(|&r| r));
    }

    /// A shading under a clip that is not a rectangle samples the pixels
    /// that the clip can cover only, and paints as under the bounds.
    #[test]
    fn shading_is_sampled_in_the_clip_only() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        struct Count(AtomicUsize);
        impl Shader for Count {
            fn color_at(&self, x: f64, _: f64) -> Option<Rgba8> {
                self.0.fetch_add(1, Ordering::Relaxed);
                Some(Rgba8::new((x * 6.0) as u8, 90, 200, 255))
            }
        }
        let clip = circle(30.0, 30.0, 25.0);
        let paint = |reach: bool| {
            let shader = Count(AtomicUsize::new(0));
            let mut dev = RasterDevice::new(60, 60, Rgba8::new(255, 255, 255, 255)).unwrap();
            dev.save();
            dev.push_clip(&clip, FillRule::NonZero);
            if !reach {
                // The same clip, as a rectangle: the bounds only.
                if let Some(top) = dev.levels.last_mut() {
                    for c in &mut top.clips {
                        c.axis_rect = true;
                    }
                }
            }
            dev.fill_shading(&shader, Matrix::IDENTITY, BlendMode::Normal);
            dev.restore();
            (dev.finish().data, shader.0.into_inner())
        };
        let (with, sampled) = paint(true);
        let (without, all) = paint(false);
        assert_eq!(with, without);
        assert_eq!(all, 50 * 50);
        // The circle is 79 % of its bounds; the reach adds the pixels near
        // the edge.
        assert!(sampled < all * 90 / 100, "{sampled} of {all}");
    }
}
