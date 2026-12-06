//! Filters: the element is drawn on an offscreen surface in the pixel
//! space of the filter, the primitives run on that image, and the result
//! is drawn in place of the element.

use std::cell::Cell;

use omnidoc_render::{BlendMode, Device, IRect, Matrix, Path, Pixmap, Rect};
use omnidoc_svg::scene::{
    CompositeOperator, Filter, FilterColorSpace, FilterInput, FilterPrimitive, Group, Node,
    PrimitiveKind, Units,
};
use omnidoc_svg_filter as fx;
use omnidoc_svg_filter::{Buffer, ColorSpace};

use crate::clip::{units_matrix, Bounds};
use crate::transform::TransformDevice;
use crate::{ClipAndMask, PaintCtx, Renderer};

/// The largest number of pixels of the surface of one filter.
const MAX_FILTER_PIXELS: i64 = 4 << 20;
/// The largest depth of filters in the content of filtered elements.
const MAX_FILTER_NESTING_DEPTH: usize = 4;
/// The largest depth of groups in the walk for the bounding box of a group.
const MAX_BBOX_WALK_DEPTH: usize = 1024;

pub(crate) fn bbox_cap_message() -> String {
    format!("svg: group nesting exceeded {MAX_BBOX_WALK_DEPTH} levels while measuring an objectBoundingBox filter region; the element was rendered unfiltered")
}

/// The rectangle with corners `(x0, y0)` and `(x1, y1)`, in any order.
fn rect(x0: i32, y0: i32, x1: i32, y1: i32) -> IRect {
    IRect {
        min_x: x0.min(x1),
        min_y: y0.min(y1),
        max_x: x0.max(x1),
        max_y: y0.max(y1),
    }
}

/// The overlap of two rectangles, or the zero rectangle if there is no
/// overlap.
fn intersect(a: IRect, b: IRect) -> IRect {
    let r = IRect {
        min_x: a.min_x.max(b.min_x),
        min_y: a.min_y.max(b.min_y),
        max_x: a.max_x.min(b.max_x),
        max_y: a.max_y.min(b.max_y),
    };
    if r.is_empty() {
        IRect::default()
    } else {
        r
    }
}

fn union_rect(a: IRect, b: IRect) -> IRect {
    if a.is_empty() {
        return b;
    }
    if b.is_empty() {
        return a;
    }
    IRect {
        min_x: a.min_x.min(b.min_x),
        min_y: a.min_y.min(b.min_y),
        max_x: a.max_x.max(b.max_x),
        max_y: a.max_y.max(b.max_y),
    }
}

/// The box of four points, to whole pixels. `None` if a point is not a
/// number.
fn pixel_hull(points: [(f64, f64); 4]) -> Option<IRect> {
    let (mut min_x, mut min_y) = (f64::INFINITY, f64::INFINITY);
    let (mut max_x, mut max_y) = (f64::NEG_INFINITY, f64::NEG_INFINITY);
    for (x, y) in points {
        if x.is_nan() || y.is_nan() {
            return None;
        }
        (min_x, max_x) = (min_x.min(x), max_x.max(x));
        (min_y, max_y) = (min_y.min(y), max_y.max(y));
    }
    Some(rect(
        min_x.floor() as i32,
        min_y.floor() as i32,
        max_x.ceil() as i32,
        max_y.ceil() as i32,
    ))
}

fn corners(m: Matrix, x0: f64, y0: f64, x1: f64, y1: f64) -> [(f64, f64); 4] {
    [(x0, y0), (x1, y0), (x0, y1), (x1, y1)].map(|(x, y)| m.apply(x, y))
}

/// The pixel space of a filter.
struct FilterSpace {
    /// From the user space of the element to the pixels of the filter.
    filter_m: Matrix,
    /// From the pixels of the filter to the device.
    post_m: Matrix,
    device_to_filter: Matrix,
    /// The surface, from (0, 0). Empty: nothing of the filter is on the
    /// device.
    buffer: IRect,
}

/// The pixel space of a filter: the scale of the element matrix with no
/// rotation, so that a blur is along the axes of the element. `None`: the
/// element is not drawn.
fn filter_space(
    f: &Filter,
    m: Matrix,
    target: Bounds<'_>,
    dev: &dyn Device,
) -> Option<FilterSpace> {
    if f.units == Units::ObjectBoundingBox && !f.unbounded {
        target?()?;
    }
    let sf = m.scale_factor();
    if sf <= 0.0 || !sf.is_finite() {
        return None;
    }
    let mut filter_m = Matrix::scale(sf, sf);
    let mut post_m = filter_m.invert()?.then(m);
    let device_to_filter = post_m.invert()?;

    let (dw, dh) = dev.size();
    let mut visible = pixel_hull(corners(
        device_to_filter,
        0.0,
        0.0,
        f64::from(dw),
        f64::from(dh),
    ))
    .unwrap_or_default();
    let mut region = visible;
    if !f.unbounded {
        let region_m = units_matrix(f.units, target).then(filter_m);
        let [x, y, w, h] = f.region;
        let (x0, y0) = region_m.apply(x, y);
        let (x1, y1) = region_m.apply(x + w, y + h);
        if ![x0, y0, x1, y1].iter().all(|v| v.is_finite()) {
            return None;
        }
        region = rect(
            x0.min(x1).floor() as i32,
            y0.min(y1).floor() as i32,
            x0.max(x1).ceil() as i32,
            y0.max(y1).ceil() as i32,
        );
    }
    if region.is_empty() {
        return None;
    }
    // One pixel more than the device: a blur reads its neighbours.
    visible = IRect {
        min_x: visible.min_x - 1,
        min_y: visible.min_y - 1,
        max_x: visible.max_x + 1,
        max_y: visible.max_y + 1,
    };
    let buffer = intersect(region, visible);
    if buffer.is_empty() {
        return Some(FilterSpace {
            filter_m,
            post_m,
            device_to_filter,
            buffer: IRect::default(),
        });
    }
    // The surface starts at (0, 0).
    let (ox, oy) = (f64::from(buffer.min_x), f64::from(buffer.min_y));
    filter_m = filter_m.then(Matrix::translate(-ox, -oy));
    post_m = Matrix::translate(ox, oy).then(post_m);
    Some(FilterSpace {
        filter_m,
        post_m,
        device_to_filter: post_m.invert()?,
        buffer: IRect {
            min_x: 0,
            min_y: 0,
            max_x: buffer.max_x - buffer.min_x,
            max_y: buffer.max_y - buffer.min_y,
        },
    })
}

/// Draws the source in a group with an alpha; with the alpha 1, with no
/// group.
pub(crate) fn paint_unfiltered(
    dev: &mut dyn Device,
    alpha: f64,
    paint_source: &mut dyn FnMut(&mut dyn Device),
) {
    if alpha >= 1.0 {
        paint_source(dev);
        return;
    }
    dev.save();
    dev.begin_group();
    paint_source(dev);
    dev.end_group(alpha, BlendMode::Normal, None, None);
    dev.restore();
}

impl Renderer {
    /// Draws the result of a filter on the source that `paint_source`
    /// draws. A filter that is not valid draws nothing; a filter that
    /// cannot run draws the source with no filter.
    pub(crate) fn paint_filtered_alpha(
        &self,
        dev: &mut dyn Device,
        f: &Filter,
        target: Bounds<'_>,
        ctx: PaintCtx<'_>,
        paint_source: &mut dyn FnMut(&mut dyn Device),
    ) {
        let PaintCtx {
            m,
            alpha: out_alpha,
            warned,
        } = ctx;
        if out_alpha <= 0.0 {
            return;
        }
        if f.region_invalid || f.primitives.iter().any(|p| p.subregion_invalid) {
            return;
        }
        if warned.filter_depth.get() >= MAX_FILTER_NESTING_DEPTH {
            self.log_once(&warned.filter_nesting_cap, || {
                format!("svg: filter nesting exceeded {MAX_FILTER_NESTING_DEPTH} levels; the element was rendered unfiltered")
            });
            return paint_unfiltered(dev, out_alpha, paint_source);
        }
        if !f.unsupported.is_empty() {
            self.log_once(&warned.filter_unsupported, || {
                format!(
                    "svg: <{}> filter primitive is not supported; the element was rendered unfiltered",
                    f.unsupported
                )
            });
            return paint_unfiltered(dev, out_alpha, paint_source);
        }
        let Some(fs) = filter_space(f, m, target, dev) else {
            return;
        };
        if fs.buffer.is_empty() {
            return;
        }
        let size = (fs.buffer.width(), fs.buffer.height());
        if i64::from(size.0) * i64::from(size.1) > MAX_FILTER_PIXELS {
            self.log_once(&warned.filter_region_cap, || {
                format!("svg: filter region exceeded {MAX_FILTER_PIXELS} pixels; the element was rendered unfiltered")
            });
            return paint_unfiltered(dev, out_alpha, paint_source);
        }

        warned.filter_depth.set(warned.filter_depth.get() + 1);
        let src = dev.render_offscreen(size, &mut |scratch: &mut dyn Device| {
            paint_source(&mut TransformDevice {
                inner: scratch,
                m: fs.device_to_filter,
            });
        });
        warned.filter_depth.set(warned.filter_depth.get() - 1);
        let Some(src) = src else {
            self.log_once(&warned.filter_no_raster, || {
                "svg: this backend cannot rasterize offscreen; filtered elements were rendered unfiltered".to_string()
            });
            return paint_unfiltered(dev, out_alpha, paint_source);
        };

        let Some((out, b)) = run_filter_graph(f, &src, fs.buffer, fs.filter_m, target) else {
            return;
        };
        if b.is_empty() {
            return;
        }
        let place = Matrix::scale(f64::from(b.width()), -f64::from(b.height()))
            .then(Matrix::translate(f64::from(b.min_x), f64::from(b.max_y)))
            .then(fs.post_m);
        dev.draw_image(&out, place, out_alpha, BlendMode::Normal);
    }

    /// Draws a filtered element and then applies its clip path and its
    /// mask: these apply to the result of the filter.
    pub(crate) fn paint_filtered_then_clip(
        &self,
        dev: &mut dyn Device,
        clipping: ClipAndMask<'_>,
        m: Matrix,
        target: Bounds<'_>,
        alpha: f64,
        paint_filtered: &mut dyn FnMut(&mut dyn Device, f64),
    ) {
        let ClipAndMask { clip, mask } = clipping;
        if clip.is_none() && mask.is_none() {
            paint_filtered(dev, alpha);
            return;
        }
        if alpha <= 0.0 {
            return;
        }
        dev.save();
        dev.begin_group();
        paint_filtered(dev, 1.0);
        let clip_mask = clip.map(|cp| self.build_clip_mask(dev, cp, m, target));
        let soft_mask = mask.and_then(|mk| self.build_mask(dev, mk, m, target));
        dev.end_group(
            alpha,
            BlendMode::Normal,
            clip_mask.as_ref(),
            soft_mask.as_ref(),
        );
        dev.restore();
    }

    /// The bounding box of the content of a group, in the user space of
    /// the group. Each `get` does the walk again.
    pub(crate) fn group_user_bounds<'a>(&'a self, node: &'a Group) -> GroupBounds<'a> {
        GroupBounds {
            renderer: self,
            node,
            hit_cap: Cell::new(false),
        }
    }
}

pub(crate) struct GroupBounds<'a> {
    renderer: &'a Renderer,
    node: &'a Group,
    hit_cap: Cell<bool>,
}

impl GroupBounds<'_> {
    /// True if a walk stopped at the depth limit: the box is not complete.
    pub(crate) fn truncated(&self) -> bool {
        self.hit_cap.get()
    }

    pub(crate) fn get(&self) -> Option<Rect> {
        let mut acc: Option<Rect> = None;
        for kid in &self.node.kids {
            self.walk(kid, Matrix::IDENTITY, 0, &mut acc);
        }
        acc
    }

    fn walk(&self, n: &Node, m: Matrix, depth: usize, acc: &mut Option<Rect>) {
        if depth > MAX_BBOX_WALK_DEPTH {
            self.hit_cap.set(true);
            return;
        }
        let bounds = match n {
            Node::Group(g) => {
                let gm = g.m.then(m);
                for kid in &g.kids {
                    self.walk(kid, gm, depth + 1, acc);
                }
                return;
            }
            Node::Shape(s) => s.path.transform(s.m.then(m)).bounds(),
            Node::Text(t) => self.renderer.text_user_bounds(t).and_then(|b| {
                let mut p = Path::new();
                p.move_to(b.min_x, b.min_y);
                p.line_to(b.max_x, b.min_y);
                p.line_to(b.max_x, b.max_y);
                p.line_to(b.min_x, b.max_y);
                p.close();
                p.transform(t.m.then(m)).bounds()
            }),
        };
        let Some(b) = bounds else {
            return;
        };
        *acc = Some(match *acc {
            None => b,
            Some(a) => Rect {
                min_x: a.min_x.min(b.min_x),
                min_y: a.min_y.min(b.min_y),
                max_x: a.max_x.max(b.max_x),
                max_y: a.max_y.max(b.max_y),
            },
        });
    }
}

fn color_space(s: FilterColorSpace) -> ColorSpace {
    match s {
        FilterColorSpace::Srgb => ColorSpace::Srgb,
        FilterColorSpace::LinearRgb => ColorSpace::LinearRgb,
    }
}

/// The length of a vector; 0 if it is not finite.
fn vec_len((x, y): (f64, f64)) -> f64 {
    let v = libm::hypot(x, y);
    if v.is_finite() {
        v
    } else {
        0.0
    }
}

/// Runs the primitives on the source image. The result is the image of
/// the last primitive and its rectangle in the pixel space of the filter.
fn run_filter_graph(
    f: &Filter,
    src: &Pixmap,
    region: IRect,
    m: Matrix,
    target: Bounds<'_>,
) -> Option<(Pixmap, IRect)> {
    if f.primitives.is_empty() {
        return None;
    }
    let prim_m = units_matrix(f.primitive_units, target).then(m);
    let mut results: Vec<Buffer> = Vec::with_capacity(f.primitives.len());
    // The source in each colour space, made when it is first read.
    let mut src_cache: [Option<Buffer>; 2] = [None, None];
    for p in &f.primitives {
        let space = color_space(p.space);
        let mut resolve = |fi: FilterInput| -> Buffer {
            let mut source = || {
                let slot = &mut src_cache[usize::from(space == ColorSpace::Srgb)];
                slot.get_or_insert_with(|| Buffer::from_rgba(src, region, space))
                    .clone()
            };
            let mut b = match fi {
                FilterInput::SourceGraphic => source(),
                FilterInput::SourceAlpha => fx::alpha_only(&source()),
                // A result that does not exist: the source.
                FilterInput::Result(i) => results.get(i).cloned().unwrap_or_else(source),
            };
            if b.space != space {
                b.convert_to(space);
            }
            b
        };
        let input = resolve(p.input);
        let mut sub = primitive_subregion(p, region, Some(&input), prim_m);
        let out = match p.kind {
            PrimitiveKind::Flood => fx::flood(sub, flood_channels(p, space), space),
            PrimitiveKind::Offset => {
                let (dx, dy) = prim_m.apply_vector(p.dx, p.dy);
                fx::offset(&input, dx, dy, sub)
            }
            PrimitiveKind::GaussianBlur => {
                let sdx = vec_len(prim_m.apply_vector(p.std_dev_x, 0.0));
                let sdy = vec_len(prim_m.apply_vector(0.0, p.std_dev_y));
                fx::gaussian_blur(&input, sdx, sdy, sub)
            }
            PrimitiveKind::Composite => {
                let input2 = resolve(p.input2);
                sub = two_input_subregion(p, region, &input, &input2, prim_m);
                let op = match p.operator {
                    CompositeOperator::Over => fx::CompositeOperator::Over,
                    CompositeOperator::In => fx::CompositeOperator::In,
                    CompositeOperator::Out => fx::CompositeOperator::Out,
                    CompositeOperator::Atop => fx::CompositeOperator::Atop,
                    CompositeOperator::Xor => fx::CompositeOperator::Xor,
                    CompositeOperator::Arithmetic => fx::CompositeOperator::Arithmetic,
                };
                fx::composite(&input, &input2, op, p.k.map(|k| k as f32), sub)
            }
            PrimitiveKind::Blend => {
                let input2 = resolve(p.input2);
                sub = two_input_subregion(p, region, &input, &input2, prim_m);
                fx::blend(&input, &input2, p.blend_mode.unwrap_or_default(), sub)
            }
            PrimitiveKind::ColorMatrix => {
                fx::apply_color_matrix(&input, &p.matrix.map(|v| v as f32), sub)
            }
            PrimitiveKind::Merge => {
                let nodes: Vec<Buffer> = p
                    .merge_inputs
                    .iter()
                    .flatten()
                    .map(|fi| resolve(*fi))
                    .collect();
                let union = nodes
                    .iter()
                    .fold(IRect::default(), |u, n| union_rect(u, n.rect));
                if !p.has_subregion && !union.is_empty() {
                    sub = intersect(union, region);
                }
                fx::merge(&nodes.iter().collect::<Vec<_>>(), sub, space)
            }
        };
        results.push(out);
    }
    let last = results.last()?;
    Some((last.to_rgba(), last.rect))
}

fn two_input_subregion(
    p: &FilterPrimitive,
    region: IRect,
    input: &Buffer,
    input2: &Buffer,
    prim_m: Matrix,
) -> IRect {
    if p.has_subregion {
        return primitive_subregion(p, region, Some(input), prim_m);
    }
    let union = union_rect(input.rect, input2.rect);
    if union.is_empty() {
        return region;
    }
    intersect(union, region)
}

/// The colour of a flood in the colour space of the primitive.
fn flood_channels(p: &FilterPrimitive, space: ColorSpace) -> [f32; 4] {
    let c = p.flood_color;
    let a = f32::from(c.a) / 255.0;
    match space {
        ColorSpace::LinearRgb => [
            fx::srgb_to_linear8(c.r) as f32,
            fx::srgb_to_linear8(c.g) as f32,
            fx::srgb_to_linear8(c.b) as f32,
            a,
        ],
        ColorSpace::Srgb => [
            f32::from(c.r) / 255.0,
            f32::from(c.g) / 255.0,
            f32::from(c.b) / 255.0,
            a,
        ],
    }
}

/// The rectangle that a primitive writes, in the pixels of the filter.
/// With no `x`, `y`, `width` or `height` it is the rectangle of the input
/// (the filter region for a flood). An attribute replaces that side of
/// the filter region.
fn primitive_subregion(
    p: &FilterPrimitive,
    region: IRect,
    input: Option<&Buffer>,
    prim_m: Matrix,
) -> IRect {
    if !p.has_subregion {
        let base = match input {
            Some(b) if p.kind != PrimitiveKind::Flood && !b.rect.is_empty() => b.rect,
            _ => region,
        };
        return intersect(base, region);
    }
    if !(p.has_x || p.has_y || p.has_w || p.has_h) {
        return intersect(region, region);
    }
    // The filter region in the units of the primitive.
    let (x0, y0) = (f64::from(region.min_x), f64::from(region.min_y));
    let (x1, y1) = (f64::from(region.max_x), f64::from(region.max_y));
    let ((mut ux0, mut uy0), (ux1, uy1)) = match prim_m.invert() {
        Some(inv) => (inv.apply(x0, y0), inv.apply(x1, y1)),
        None => ((0.0, 0.0), (0.0, 0.0)),
    };
    let (mut uw, mut uh) = (ux1 - ux0, uy1 - uy0);
    if p.has_x {
        ux0 = p.x;
    }
    if p.has_y {
        uy0 = p.y;
    }
    if p.has_w {
        uw = p.w;
    }
    if p.has_h {
        uh = p.h;
    }
    match pixel_hull(corners(prim_m, ux0, uy0, ux0 + uw, uy0 + uh)) {
        Some(r) => intersect(r, region),
        None => intersect(region, region),
    }
}
