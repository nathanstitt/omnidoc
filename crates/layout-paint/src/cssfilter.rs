//! The CSS `filter` property. Port of Go `cssfilter.go` and of the filter
//! bracket of `paint.go`.

use omnidoc_filtereffects::Function;
use omnidoc_layout::{shadow_sigma, FilterItem, Item};
use omnidoc_render::{BlendMode, Device, IRect, Matrix, Pixmap, Rgba8};
use omnidoc_svg_filter::{self as filter, Buffer, ColorMatrix, ColorSpace, CompositeOperator};

use crate::Painter;

/// The limit of the pixels of the surface of one filter.
const MAX_CSS_FILTER_PIXELS: u64 = 4 << 20;
/// The surface is larger than the content by this many standard
/// deviations of each blur.
const FILTER_MARGIN: f64 = 3.0;

/// A surface in the device: its top-left pixel and its size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FilterSurface {
    pub origin: (i32, i32),
    pub size: (u32, u32),
}

/// The surface that has rectangles (in item space) in device pixels, with
/// a margin, in the device. `None` if a corner is not finite or the
/// surface is not on the device.
pub(crate) fn surface_for(
    rects: &[(f64, f64, f64, f64)],
    mat: Matrix,
    grow: (f64, f64),
    dev_w: u32,
    dev_h: u32,
) -> Option<FilterSurface> {
    let mut bounds = Bounds::default();
    for r in rects {
        if !bounds.add(mat, *r) {
            return None;
        }
    }
    bounds.surface(grow, dev_w, dev_h)
}

/// The bounds of points in device space.
struct Bounds {
    min: (f64, f64),
    max: (f64, f64),
}

impl Default for Bounds {
    fn default() -> Bounds {
        Bounds {
            min: (f64::INFINITY, f64::INFINITY),
            max: (f64::NEG_INFINITY, f64::NEG_INFINITY),
        }
    }
}

impl Bounds {
    /// Adds the corners of a rectangle. At a corner that is not finite it
    /// stops and gives false; the corners before it stay.
    fn add(&mut self, mat: Matrix, (x0, y0, x1, y1): (f64, f64, f64, f64)) -> bool {
        for (cx, cy) in [(x0, y0), (x1, y0), (x0, y1), (x1, y1)] {
            let (x, y) = mat.apply(cx, cy);
            if !x.is_finite() || !y.is_finite() {
                return false;
            }
            self.min = (min_keep_first(self.min.0, x), min_keep_first(self.min.1, y));
            self.max = (max_keep_first(self.max.0, x), max_keep_first(self.max.1, y));
        }
        true
    }

    fn surface(&self, grow: (f64, f64), dev_w: u32, dev_h: u32) -> Option<FilterSurface> {
        let min_x = (self.min.0 - grow.0).floor().max(0.0);
        let min_y = (self.min.1 - grow.1).floor().max(0.0);
        let max_x = (self.max.0 + grow.0).ceil().min(f64::from(dev_w));
        let max_y = (self.max.1 + grow.1).ceil().min(f64::from(dev_h));
        // The comparisons are false for NaN.
        if max_x.is_nan()
            || max_y.is_nan()
            || min_x.is_nan()
            || min_y.is_nan()
            || max_x <= min_x
            || max_y <= min_y
        {
            return None;
        }
        let (x0, y0) = ((min_x as i32).max(0), (min_y as i32).max(0));
        let (x1, y1) = (
            (max_x as i32).min(dev_w as i32),
            (max_y as i32).min(dev_h as i32),
        );
        (x1 > x0 && y1 > y0).then(|| FilterSurface {
            origin: (x0, y0),
            size: ((x1 - x0) as u32, (y1 - y0) as u32),
        })
    }
}

/// `b` if it is less than `a`, else `a`. For equal values (also 0 and -0)
/// and for a NaN `b` it keeps `a`. The values here are not NaN.
fn min_keep_first(a: f64, b: f64) -> f64 {
    if b < a {
        b
    } else {
        a
    }
}

/// `b` if it is more than `a`, else `a`. For equal values (also 0 and -0)
/// and for a NaN `b` it keeps `a`. The values here are not NaN.
fn max_keep_first(a: f64, b: f64) -> f64 {
    if b > a {
        b
    } else {
        a
    }
}

/// Why there is no surface for a filter.
enum NoSurface {
    NoDevice,
    BadScale,
    DegenerateBox,
    OffDevice,
    OverCap,
}

impl NoSurface {
    fn reason(&self) -> String {
        match self {
            NoSurface::NoDevice => "the device has no pixel surface".into(),
            NoSurface::BadScale => "the page matrix has no usable scale factor".into(),
            NoSurface::DegenerateBox => {
                "the filtered box is degenerate or maps to non-finite coordinates".into()
            }
            NoSurface::OffDevice => "the filtered region falls entirely outside the page".into(),
            NoSurface::OverCap => {
                format!("the filtered region exceeds the {MAX_CSS_FILTER_PIXELS}-pixel cap; render at a lower DPI to filter it")
            }
        }
    }
}

/// The extent of each item, for the surface of a filter. A glyph is its
/// em square around its origin; a shadow is its box and its reach.
fn add_item_extents(items: &[Item], bounds: &mut Bounds, mat: Matrix) {
    let mut add = |x: f64, y: f64, w: f64, h: f64| {
        bounds.add(mat, (x, y, x + w, y + h));
    };
    for item in items {
        match item {
            Item::Glyph(g) if g.size_pt > 0.0 => add(
                g.x_pt - g.size_pt,
                g.y_pt - g.size_pt,
                2.0 * g.size_pt,
                2.0 * g.size_pt,
            ),
            Item::Rule(r) | Item::Background(r) | Item::ClipPush(r) => {
                add(r.x_pt, r.y_pt, r.w_pt, r.h_pt)
            }
            Item::Border(b) => add(b.x_pt, b.y_pt, b.w_pt, b.h_pt),
            Item::Image(i) => add(i.x_pt, i.y_pt, i.w_pt, i.h_pt),
            Item::BackgroundImage(b) => add(b.clip_x, b.clip_y, b.clip_w, b.clip_h),
            Item::Vector(v) => add(v.x_pt, v.y_pt, v.w_pt, v.h_pt),
            Item::FilterPush(f) => add(f.x_pt, f.y_pt, f.w_pt, f.h_pt),
            Item::Shadow(s) => {
                add(s.x_pt, s.y_pt, s.w_pt, s.h_pt);
                if !s.inset {
                    let reach = s.spread + FILTER_MARGIN * shadow_sigma(s.blur);
                    add(
                        s.x_pt + s.offset_x - reach,
                        s.y_pt + s.offset_y - reach,
                        s.w_pt + 2.0 * reach,
                        s.h_pt + 2.0 * reach,
                    );
                }
            }
            _ => {}
        }
    }
}

/// The margin that the functions of a filter need around the content, in
/// device pixels.
fn chain_margin(funcs: &[Function], scale: f64) -> (f64, f64) {
    let (mut x, mut y) = (0.0, 0.0);
    for f in funcs {
        match f {
            Function::Blur(sd) => {
                x += FILTER_MARGIN * sd * scale;
                y += FILTER_MARGIN * sd * scale;
            }
            Function::DropShadow {
                dx,
                dy,
                std_deviation,
                ..
            } => {
                let r = FILTER_MARGIN * std_deviation * scale;
                x += r + dx.abs() * scale;
                y += r + dy.abs() * scale;
            }
            _ => {}
        }
    }
    (
        if x.is_finite() { x } else { 0.0 },
        if y.is_finite() { y } else { 0.0 },
    )
}

fn css_filter_surface(
    fi: &FilterItem,
    inner: &[Item],
    mat: Matrix,
    dev_w: u32,
    dev_h: u32,
) -> Result<(FilterSurface, f64), NoSurface> {
    if dev_w == 0 || dev_h == 0 {
        return Err(NoSurface::NoDevice);
    }
    let scale = mat.scale_factor();
    if scale.is_nan() || scale <= 0.0 || scale.is_infinite() {
        return Err(NoSurface::BadScale);
    }
    // The comparisons are false for NaN.
    if fi.w_pt.is_nan() || fi.h_pt.is_nan() || fi.w_pt <= 0.0 || fi.h_pt <= 0.0 {
        return Err(NoSurface::DegenerateBox);
    }
    let mut bounds = Bounds::default();
    if !bounds.add(
        mat,
        (fi.x_pt, fi.y_pt, fi.x_pt + fi.w_pt, fi.y_pt + fi.h_pt),
    ) {
        return Err(NoSurface::DegenerateBox);
    }
    add_item_extents(inner, &mut bounds, mat);
    let surface = bounds
        .surface(chain_margin(&fi.funcs, scale), dev_w, dev_h)
        .ok_or(NoSurface::OffDevice)?;
    if u64::from(surface.size.0) * u64::from(surface.size.1) > MAX_CSS_FILTER_PIXELS {
        return Err(NoSurface::OverCap);
    }
    Ok((surface, scale))
}

#[rustfmt::skip]
fn scale_matrix(f: f32, offset: f32, alpha: f32) -> ColorMatrix {
    [
        f, 0.0, 0.0, 0.0, offset,
        0.0, f, 0.0, 0.0, offset,
        0.0, 0.0, f, 0.0, offset,
        0.0, 0.0, 0.0, alpha, 0.0,
    ]
}

/// The matrix of `sepia(a)`: between the identity and the sepia matrix.
#[rustfmt::skip]
fn sepia_matrix(a: f64) -> ColorMatrix {
    const FULL: [f64; 9] = [0.393, 0.769, 0.189, 0.349, 0.686, 0.168, 0.272, 0.534, 0.131];
    const IDENTITY: [f64; 9] = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];
    let c: [f32; 9] = std::array::from_fn(|i| (IDENTITY[i] + a * (FULL[i] - IDENTITY[i])) as f32);
    [
        c[0], c[1], c[2], 0.0, 0.0,
        c[3], c[4], c[5], 0.0, 0.0,
        c[6], c[7], c[8], 0.0, 0.0,
        0.0, 0.0, 0.0, 1.0, 0.0,
    ]
}

/// One filter function on a buffer. `scale` is device pixels for each
/// CSS pixel.
fn apply_css_filter_function(
    input: Buffer,
    f: &Function,
    shadow: Rgba8,
    region: IRect,
    scale: f64,
) -> Buffer {
    let matrix = |m: ColorMatrix| filter::apply_color_matrix(&input, &m, region);
    match f {
        Function::Url(_) => input,
        Function::Blur(sd) if *sd <= 0.0 => input,
        Function::Blur(sd) => filter::gaussian_blur(&input, sd * scale, sd * scale, region),
        Function::DropShadow {
            dx,
            dy,
            std_deviation,
            ..
        } => {
            // The alpha of the input, blurred and moved, in the shadow
            // colour, below the input.
            let sd = std_deviation * scale;
            let blurred = if sd > 0.0 {
                filter::gaussian_blur(&input, sd, sd, region)
            } else {
                input.clone()
            };
            let moved = filter::offset(&blurred, dx * scale, dy * scale, region);
            let rgba = [shadow.r, shadow.g, shadow.b, shadow.a].map(|v| f32::from(v) / 255.0);
            let flood = filter::flood(region, rgba, ColorSpace::Srgb);
            let tinted = filter::composite(&flood, &moved, CompositeOperator::In, [0.0; 4], region);
            filter::merge(&[&tinted, &input], region, ColorSpace::Srgb)
        }
        Function::HueRotate(angle) => matrix(filter::hue_rotate_matrix(*angle)),
        Function::Saturate(a) => matrix(filter::saturate_matrix(*a as f32)),
        Function::Grayscale(a) => matrix(filter::saturate_matrix((1.0 - a.min(1.0)) as f32)),
        Function::Sepia(a) => matrix(sepia_matrix(a.min(1.0))),
        Function::Invert(a) => {
            let a = a.min(1.0);
            matrix(scale_matrix((1.0 - 2.0 * a) as f32, a as f32, 1.0))
        }
        Function::Brightness(a) => matrix(scale_matrix(*a as f32, 0.0, 1.0)),
        Function::Contrast(a) => matrix(scale_matrix(*a as f32, (0.5 - a / 2.0) as f32, 1.0)),
        Function::Opacity(a) => matrix(scale_matrix(1.0, 0.0, a.min(1.0) as f32)),
    }
}

/// The functions of a filter, in order, on a premultiplied image.
pub(crate) fn apply_css_filter_chain(
    src: Pixmap,
    funcs: &[Function],
    colors: &[Rgba8],
    scale: f64,
) -> Pixmap {
    if funcs.is_empty() || src.width == 0 || src.height == 0 {
        return src;
    }
    let region = IRect {
        min_x: 0,
        min_y: 0,
        max_x: src.width as i32,
        max_y: src.height as i32,
    };
    let mut buf = Buffer::from_rgba(&src, region, ColorSpace::Srgb);
    for (i, f) in funcs.iter().enumerate() {
        let shadow = colors.get(i).copied().unwrap_or(Rgba8::new(0, 0, 0, 255));
        buf = apply_css_filter_function(buf, f, shadow, region, scale);
    }
    buf.to_rgba()
}

impl Painter<'_> {
    /// Paints the items of a filter on a surface, applies the filter and
    /// draws the result. If there is no surface, the items are painted
    /// with no filter, in a group.
    pub(crate) fn paint_filter_bracket(
        &mut self,
        dev: &mut dyn Device,
        fi: &FilterItem,
        inner: &[Item],
        mat: Matrix,
        depth: usize,
    ) {
        let unfiltered = |painter: &mut Self, dev: &mut dyn Device| {
            dev.begin_group();
            painter.paint_items(dev, inner, mat, depth);
            dev.end_group(1.0, BlendMode::Normal, None, None);
        };
        if fi.funcs.is_empty() {
            return unfiltered(self, dev);
        }
        if depth >= crate::MAX_FILTER_NESTING_DEPTH {
            self.log_filter_nesting_once();
            return unfiltered(self, dev);
        }
        let (dev_w, dev_h) = dev.size();
        let (surface, scale) = match css_filter_surface(fi, inner, mat, dev_w, dev_h) {
            Ok(found) => found,
            Err(why) => {
                self.log_filter_region_once(&why.reason());
                return unfiltered(self, dev);
            }
        };
        let shifted = mat.then(Matrix::translate(
            -f64::from(surface.origin.0),
            -f64::from(surface.origin.1),
        ));
        let src = dev.render_offscreen(surface.size, &mut |scratch: &mut dyn Device| {
            self.paint_items(scratch, inner, shifted, depth + 1)
        });
        let Some(src) = src else {
            return unfiltered(self, dev);
        };
        let out = apply_css_filter_chain(src, &fi.funcs, &fi.shadow_colors, scale);
        if out.width == 0 || out.height == 0 {
            return;
        }
        let (w, h) = (f64::from(out.width), f64::from(out.height));
        let place = Matrix::scale(w, -h).then(Matrix::translate(
            f64::from(surface.origin.0),
            f64::from(surface.origin.1) + h,
        ));
        dev.draw_image(&out, place, 1.0, BlendMode::Normal);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use omnidoc_render::AlphaKind;

    // Go TestChainMargin.
    #[test]
    fn margins() {
        let funcs = [
            Function::Blur(2.0),
            Function::DropShadow {
                dx: -4.0,
                dy: 1.0,
                std_deviation: 1.0,
                color: String::new(),
            },
            Function::Sepia(1.0),
        ];
        assert_eq!(chain_margin(&funcs, 2.0), (26.0, 20.0));
        assert_eq!(
            chain_margin(&[Function::Blur(f64::INFINITY)], 1.0),
            (0.0, 0.0)
        );
    }

    // Go TestCSSFilterSurface.
    #[test]
    fn surfaces() {
        let fi = FilterItem {
            funcs: vec![Function::Blur(1.0)],
            shadow_colors: vec![],
            x_pt: 10.0,
            y_pt: 10.0,
            w_pt: 20.0,
            h_pt: 10.0,
        };
        let (s, scale) = css_filter_surface(&fi, &[], Matrix::scale(2.0, 2.0), 100, 100)
            .ok()
            .unwrap();
        assert_eq!((s.origin, s.size, scale), ((14, 14), (52, 32), 2.0));
        assert!(matches!(
            css_filter_surface(&fi, &[], Matrix::scale(2.0, 2.0), 0, 100),
            Err(NoSurface::NoDevice)
        ));
        assert!(matches!(
            css_filter_surface(&fi, &[], Matrix::translate(500.0, 0.0), 100, 100),
            Err(NoSurface::OffDevice)
        ));
        let empty = FilterItem {
            w_pt: 0.0,
            ..fi.clone()
        };
        assert!(matches!(
            css_filter_surface(&empty, &[], Matrix::IDENTITY, 100, 100),
            Err(NoSurface::DegenerateBox)
        ));
    }

    // `opacity(0.5)` halves the alpha; `invert(1)` inverts the colour.
    #[test]
    fn chain() {
        let src = Pixmap {
            width: 1,
            height: 1,
            alpha: AlphaKind::Premultiplied,
            data: vec![255, 0, 0, 255],
        };
        let out = apply_css_filter_chain(src.clone(), &[Function::Opacity(0.5)], &[], 1.0);
        assert_eq!(out.data, [128, 0, 0, 128]);
        let out = apply_css_filter_chain(src, &[Function::Invert(1.0)], &[], 1.0);
        assert_eq!(out.data, [0, 255, 255, 255]);
    }
}
