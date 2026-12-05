//! `vello_cpu` is deferred: paint calls are recorded in a `RenderContext` and
//! rasterized one time in [`RasterDevice::finish`].
//!
//! `Device::end_group` gets the opacity, blend mode and masks only when the
//! group closes, so a group cannot be a native vello layer (`push_layer` needs
//! them when the layer opens). Each group is a child context that is rendered
//! to a pixmap and drawn into its parent as an image.

use std::sync::Arc;

use omnidoc_render::{
    AlphaKind, AlphaMask, BlendMode, Device, FillPaint, FillRule, GlyphRef, GroupMask, LineCap,
    LineJoin, MaskPath, Matrix, Path, Pixmap, Rgba8, Segment, Shader, StrokePaint,
};
use vello_cpu::color::{AlphaColor, Srgb};
use vello_cpu::kurbo::{Affine, BezPath, Cap, Join, Rect, Stroke};
use vello_cpu::peniko::{self, Fill, ImageAlphaType, ImageQuality, ImageSampler, Mix};
use vello_cpu::{
    Image, ImageSource, Level, Mask, PixelMetadata, RenderContext, RenderSettings, Resources,
};

use crate::util::{combine_masks, full_rect, image_matrix, pixel_mask_value};

type Bounds = (i32, i32, i32, i32);

/// One `save` level: the number of vello clips pushed in it and a conservative
/// bounding box of the active clip (`None` = no clip).
#[derive(Clone, Copy, Default)]
struct ClipLevel {
    clips: u32,
    bounds: Option<Bounds>,
}

struct Group {
    ctx: RenderContext,
    levels: Vec<ClipLevel>,
}

pub struct RasterDevice {
    w: u16,
    h: u16,
    ctx: RenderContext,
    levels: Vec<ClipLevel>,
    groups: Vec<Group>,
    /// Contexts of closed groups, for reuse.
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
    /// limit; the Go backend had no such limit).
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
    /// A group that is still open is dropped (Go kept such a group out of the
    /// page also: its scratch surface was not composited).
    pub fn finish(mut self) -> Pixmap {
        while let Some(g) = self.groups.pop() {
            self.ctx = g.ctx;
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

    /// Fills the device rectangle with `pix` (device-size, identity placement).
    fn draw_layer(
        &mut self,
        pix: vello_cpu::Pixmap,
        alpha: f32,
        blend: BlendMode,
        mask: Option<Mask>,
    ) {
        self.draw_layer_at(pix, (0.0, 0.0), alpha, blend, mask);
    }

    /// Draws `pix` with its top-left pixel at a whole device pixel, one
    /// image pixel for each device pixel.
    fn draw_layer_at(
        &mut self,
        pix: vello_cpu::Pixmap,
        origin: (f64, f64),
        alpha: f32,
        blend: BlendMode,
        mask: Option<Mask>,
    ) {
        let (pw, ph) = (f64::from(pix.width()), f64::from(pix.height()));
        let img = Image {
            image: ImageSource::Pixmap(Arc::new(pix)),
            sampler: ImageSampler {
                quality: ImageQuality::Low,
                alpha,
                ..Default::default()
            },
        };
        if let Some(m) = mask {
            self.ctx.set_mask(m);
        }
        self.ctx.set_paint(img);
        self.ctx.set_paint_transform(Affine::translate(origin));
        self.ctx.set_blend_mode(blend_mode(blend));
        self.ctx
            .fill_rect(&Rect::new(origin.0, origin.1, origin.0 + pw, origin.1 + ph));
        self.ctx.reset_paint_transform();
        self.ctx.reset_mask();
    }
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

/// Converts a path. A segment with no current point gets one in the way the
/// Go stroker did it: a `LineTo` starts the subpath at its own point, a
/// `CubeTo` starts it at the current point (the origin, or the start of the
/// subpath that was closed last). kurbo panics on such a segment.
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
        if let Some(outline) = g.face.outline(g.gid) {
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
        let mut data = vec![0u8; bw * bh * 4];
        let sample_rows = |first_row: usize, rows: &mut [u8]| {
            for (dy, row) in rows.chunks_exact_mut(bw * 4).enumerate() {
                let y = first_row + dy;
                for (dx, px) in row.chunks_exact_mut(4).enumerate() {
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
        self.draw_layer_at(pix, (x0 as f64, y0 as f64), 1.0, blend, None);
    }

    fn push_clip(&mut self, path: &Path, rule: FillRule) {
        if path.is_empty() {
            return;
        }
        self.ctx.set_fill_rule(fill_rule(rule));
        self.ctx.push_clip_path(&bez(path));
        let pb = path.bounds().map_or((0, 0, 0, 0), |r| {
            (
                r.min_x.floor() as i32,
                r.min_y.floor() as i32,
                r.max_x.ceil() as i32,
                r.max_y.ceil() as i32,
            )
        });
        if let Some(top) = self.levels.last_mut() {
            top.clips += 1;
            top.bounds = Some(intersect(top.bounds, pb));
        }
    }

    fn begin_group(&mut self) {
        let child = self.child_ctx(self.w, self.h);
        let ctx = std::mem::replace(&mut self.ctx, child);
        let levels = std::mem::replace(&mut self.levels, vec![ClipLevel::default()]);
        self.groups.push(Group { ctx, levels });
    }

    fn end_group(
        &mut self,
        alpha: f64,
        blend: BlendMode,
        clip_mask: Option<&GroupMask>,
        soft_mask: Option<&GroupMask>,
    ) {
        let Some(g) = self.groups.pop() else { return };
        let mut child = std::mem::replace(&mut self.ctx, g.ctx);
        self.levels = g.levels;
        if alpha > 0.0 {
            let pix = render(&mut child);
            let mask = combine_masks(
                u32::from(self.w),
                u32::from(self.h),
                &[clip_mask, soft_mask],
            )
            .map(|data| Mask::from_parts(data, self.w, self.h));
            // The clips of the parent are still pushed, so the outer clip applies.
            self.draw_layer(pix, alpha.min(1.0) as f32, blend, mask);
        }
        self.spare.push(child);
    }

    fn save(&mut self) {
        let bounds = self.levels.last().and_then(|l| l.bounds);
        self.levels.push(ClipLevel { clips: 0, bounds });
    }

    fn restore(&mut self) {
        let in_group = !self.groups.is_empty();
        let level = if self.levels.len() > 1 {
            self.levels.pop()
        } else if in_group {
            None // a restore must not pop past the start of the group
        } else {
            // Go: a restore on the base level removes the clip.
            self.levels.last_mut().map(std::mem::take)
        };
        for _ in 0..level.map_or(0, |l| l.clips) {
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
