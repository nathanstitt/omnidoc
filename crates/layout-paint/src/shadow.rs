//! `box-shadow`. Port of Go `boxshadow.go`.

use omnidoc_layout::{append_rounded_rect, shadow_sigma, CornerRadii, ShadowItem};
use omnidoc_render::{AlphaKind, BlendMode, Device, FillPaint, FillRule, Matrix, Path, Pixmap};

use crate::cssfilter::{surface_for, FilterSurface};
use crate::{append_rect, clip_rect, clip_rounded_rect};

/// The limit of the pixels of the surface of one shadow.
const MAX_SHADOW_PIXELS: u64 = 4 << 20;
/// The surface is larger than the shape by this many standard deviations.
const SHADOW_BLUR_MARGIN: f64 = 3.0;

pub(crate) fn paint_shadow(dev: &mut dyn Device, s: &ShadowItem, mat: Matrix) {
    let numbers = [
        s.x_pt, s.y_pt, s.w_pt, s.h_pt, s.offset_x, s.offset_y, s.blur, s.spread,
    ];
    if s.color.a == 0 || s.w_pt <= 0.0 || s.h_pt <= 0.0 || numbers.iter().any(|v| !v.is_finite()) {
        return;
    }
    // With no blur, or with no surface for the blur: a sharp shadow.
    if s.blur > 0.0 && paint_blurred_shadow(dev, s, mat) {
        return;
    }
    match s.radii.as_deref() {
        Some(radii) if s.inset => return paint_rounded_inset(dev, s, *radii, mat),
        Some(_) => return paint_rounded_outer(dev, s, mat),
        None => {}
    }
    if let Some(p) = shadow_ring_path(s, mat) {
        dev.fill(
            &p,
            &FillPaint {
                color: s.color,
                rule: FillRule::EvenOdd,
                blend: BlendMode::Normal,
            },
        );
    }
}

/// The rectangle of the shadow shape: the box, moved by the offset and
/// grown by the spread (an inset shadow shrinks by it). `None` if it has
/// no area.
fn shadow_shape(s: &ShadowItem) -> Option<(f64, f64, f64, f64)> {
    let (x0, y0, x1, y1) = raw_shape(s);
    (x1 > x0 && y1 > y0).then_some((x0, y0, x1, y1))
}

fn raw_shape(s: &ShadowItem) -> (f64, f64, f64, f64) {
    let spread = if s.inset { -s.spread } else { s.spread };
    (
        s.x_pt + s.offset_x - spread,
        s.y_pt + s.offset_y - spread,
        s.x_pt + s.w_pt + s.offset_x + spread,
        s.y_pt + s.h_pt + s.offset_y + spread,
    )
}

/// Appends the shadow shape (x0, y0)–(x1, y1) to a path: for a rounded
/// box, with the radii of the box grown by the spread (an inset shadow:
/// less the spread), CSS Backgrounds 3 §7.1.1; else a rectangle.
fn append_shape(p: &mut Path, s: &ShadowItem, mat: Matrix, (x0, y0, x1, y1): (f64, f64, f64, f64)) {
    match s.radii.as_deref() {
        Some(r) => {
            let spread = if s.inset { -s.spread } else { s.spread };
            let (w, h) = (x1 - x0, y1 - y0);
            let r = r.spread(spread).correct(w, h);
            append_rounded_rect(p, x0, y0, w, h, r, |x, y| mat.apply(x, y));
        }
        None => append_rect(p, mat, x0, y0, x1, y1),
    }
}

/// A sharp outer shadow of a rounded box: the shadow shape, outside the
/// rounded border box (rule outer-shadow-rounded).
fn paint_rounded_outer(dev: &mut dyn Device, s: &ShadowItem, mat: Matrix) {
    let Some(shape) = shadow_shape(s) else {
        return;
    };
    let mut p = Path::new();
    append_shape(&mut p, s, mat, shape);
    dev.save();
    shadow_clip(dev, s, mat);
    dev.fill(
        &p,
        &FillPaint {
            color: s.color,
            rule: FillRule::NonZero,
            blend: BlendMode::Normal,
        },
    );
    dev.restore();
}

/// A sharp inset shadow of a rounded box: in the padding box with its
/// radii, all but the shadow shape (rule inset-shadow-rounded).
fn paint_rounded_inset(dev: &mut dyn Device, s: &ShadowItem, radii: CornerRadii, mat: Matrix) {
    let (bx0, by0, bx1, by1) = (s.x_pt, s.y_pt, s.x_pt + s.w_pt, s.y_pt + s.h_pt);
    let mut p = Path::new();
    // A rectangle that holds the box and the shape, less the shape.
    let (sx0, sy0, sx1, sy1) = raw_shape(s);
    append_rect(
        &mut p,
        mat,
        bx0.min(sx0),
        by0.min(sy0),
        bx1.max(sx1),
        by1.max(sy1),
    );
    if let Some(shape) = shadow_shape(s) {
        append_shape(&mut p, s, mat, shape);
    }
    dev.save();
    clip_rounded_rect(dev, mat, s.x_pt, s.y_pt, s.w_pt, s.h_pt, radii);
    dev.fill(
        &p,
        &FillPaint {
            color: s.color,
            rule: FillRule::EvenOdd,
            blend: BlendMode::Normal,
        },
    );
    dev.restore();
}

/// The area of a sharp shadow, for an even-odd fill: an outer shadow is
/// its shape with the box cut out; an inset shadow is the box with its
/// shape cut out.
fn shadow_ring_path(s: &ShadowItem, mat: Matrix) -> Option<Path> {
    let (bx0, by0, bx1, by1) = (s.x_pt, s.y_pt, s.x_pt + s.w_pt, s.y_pt + s.h_pt);
    let shape = shadow_shape(s);
    let mut p = Path::new();
    if s.inset {
        append_rect(&mut p, mat, bx0, by0, bx1, by1);
        if let Some((x0, y0, x1, y1)) = shape {
            let (x0, y0, x1, y1) = (x0.max(bx0), y0.max(by0), x1.min(bx1), y1.min(by1));
            if x1 > x0 && y1 > y0 {
                append_rect(&mut p, mat, x0, y0, x1, y1);
            }
        }
        return Some(p);
    }
    let (x0, y0, x1, y1) = shape?;
    append_rect(&mut p, mat, x0, y0, x1, y1);
    let (cx0, cy0, cx1, cy1) = (bx0.max(x0), by0.max(y0), bx1.min(x1), by1.min(y1));
    if cx1 > cx0 && cy1 > cy0 {
        append_rect(&mut p, mat, cx0, cy0, cx1, cy1);
    }
    Some(p)
}

/// Paints a shadow with blur: the shape on a surface, blurred, then drawn
/// in the area of the shadow. False if the device gives no surface.
fn paint_blurred_shadow(dev: &mut dyn Device, s: &ShadowItem, mat: Matrix) -> bool {
    let (dev_w, dev_h) = dev.size();
    let scale = mat.scale_factor();
    if dev_w == 0 || dev_h == 0 || scale.is_nan() || scale <= 0.0 || scale.is_infinite() {
        return false;
    }
    let sigma = shadow_sigma(s.blur) * scale;
    if sigma.is_nan() || sigma <= 0.0 {
        return false;
    }
    let Some(surface) = shadow_surface(s, mat, sigma, dev_w, dev_h) else {
        return false;
    };
    let shifted = mat.then(Matrix::translate(
        -f64::from(surface.origin.0),
        -f64::from(surface.origin.1),
    ));
    let silhouette = dev.render_offscreen(surface.size, &mut |scratch: &mut dyn Device| {
        if let Some(shape) = shadow_shape(s) {
            let mut p = Path::new();
            append_shape(&mut p, s, shifted, shape);
            scratch.fill(
                &p,
                &FillPaint {
                    color: s.color,
                    rule: FillRule::NonZero,
                    blend: BlendMode::Normal,
                },
            );
        }
    });
    let Some(out) = silhouette.and_then(|img| blur_shadow_surface(&img, sigma, s.inset)) else {
        return false;
    };
    dev.save();
    shadow_clip(dev, s, mat);
    let (w, h) = (f64::from(out.width), f64::from(out.height));
    let place = Matrix::scale(w, -h).then(Matrix::translate(
        f64::from(surface.origin.0),
        f64::from(surface.origin.1) + h,
    ));
    dev.draw_image(&out, place, 1.0, BlendMode::Normal);
    dev.restore();
    true
}

/// The coverage of a premultiplied silhouette, blurred, in the colour of
/// the silhouette. For an inset shadow the coverage is inverted. `None`
/// for an empty silhouette.
fn blur_shadow_surface(silhouette: &Pixmap, sigma: f64, inset: bool) -> Option<Pixmap> {
    let (w, h) = (silhouette.width as usize, silhouette.height as usize);
    if w == 0 || h == 0 {
        return None;
    }
    // The colour is that of the pixel with the most alpha.
    let peak_px = silhouette.data.chunks_exact(4).fold([0u8; 4], |best, px| {
        if px[3] > best[3] {
            [px[0], px[1], px[2], px[3]]
        } else {
            best
        }
    });
    let peak = peak_px[3];
    if peak == 0 {
        return None;
    }
    let straight = |v: u8| {
        if peak == 255 {
            v
        } else {
            (u32::from(v) * 255 / u32::from(peak)).min(255) as u8
        }
    };
    let color = [
        straight(peak_px[0]),
        straight(peak_px[1]),
        straight(peak_px[2]),
    ];
    let coverage: Vec<f32> = silhouette
        .data
        .chunks_exact(4)
        .map(|px| f32::from(px[3]) / 255.0)
        .collect();
    let coverage = omnidoc_svg_filter::blur_alpha(&coverage, w, h, sigma, sigma)?;
    let peak_f = f32::from(peak) / 255.0;
    let mut out = Pixmap::new(
        silhouette.width,
        silhouette.height,
        AlphaKind::Premultiplied,
    );
    for (px, a) in out.data.chunks_exact_mut(4).zip(coverage) {
        let a = if inset { peak_f - a } else { a };
        if a <= 0.0 {
            continue;
        }
        let a = a.min(1.0);
        let a8 = (a * 255.0 + 0.5) as u8;
        if a8 == 0 {
            continue;
        }
        for c in 0..3 {
            px[c] = (f32::from(color[c]) * a + 0.5) as u8;
        }
        px[3] = a8;
    }
    Some(out)
}

/// The clip of a shadow: an inset shadow is in the box; an outer shadow
/// is outside the box. A rounded box has its radii.
fn shadow_clip(dev: &mut dyn Device, s: &ShadowItem, mat: Matrix) {
    let (bx0, by0, bx1, by1) = (s.x_pt, s.y_pt, s.x_pt + s.w_pt, s.y_pt + s.h_pt);
    if s.inset {
        match s.radii.as_deref() {
            Some(r) => clip_rounded_rect(dev, mat, s.x_pt, s.y_pt, s.w_pt, s.h_pt, *r),
            None => clip_rect(dev, mat, bx0, by0, bx1, by1),
        }
        return;
    }
    let Some((x0, y0, x1, y1)) = shadow_shape(s) else {
        return;
    };
    let reach = 3.0 * s.blur + 1.0;
    let mut p = Path::new();
    append_rect(
        &mut p,
        mat,
        x0.min(bx0) - reach,
        y0.min(by0) - reach,
        x1.max(bx1) + reach,
        y1.max(by1) + reach,
    );
    match s.radii.as_deref() {
        Some(r) => {
            append_rounded_rect(&mut p, bx0, by0, s.w_pt, s.h_pt, *r, |x, y| mat.apply(x, y))
        }
        None => append_rect(&mut p, mat, bx0, by0, bx1, by1),
    }
    dev.push_clip(&p, FillRule::EvenOdd);
}

/// The surface for a shadow: its shape (and the box, for an inset shadow)
/// in device pixels, with a margin for the blur, in the device.
fn shadow_surface(
    s: &ShadowItem,
    mat: Matrix,
    sigma: f64,
    dev_w: u32,
    dev_h: u32,
) -> Option<FilterSurface> {
    let mut rects = vec![shadow_shape(s)?];
    if s.inset {
        rects.push((s.x_pt, s.y_pt, s.x_pt + s.w_pt, s.y_pt + s.h_pt));
    }
    let grow = SHADOW_BLUR_MARGIN * sigma;
    surface_for(&rects, mat, (grow, grow), dev_w, dev_h)
        .filter(|f| u64::from(f.size.0) * u64::from(f.size.1) <= MAX_SHADOW_PIXELS)
}

#[cfg(test)]
mod tests {
    use super::*;
    use omnidoc_render::Rgba8;

    fn shadow(inset: bool, spread: f64) -> ShadowItem {
        ShadowItem {
            x_pt: 10.0,
            y_pt: 10.0,
            w_pt: 20.0,
            h_pt: 20.0,
            offset_x: 5.0,
            offset_y: 0.0,
            blur: 0.0,
            spread,
            color: Rgba8::new(0, 0, 0, 255),
            inset,
            radii: None,
        }
    }

    // Go TestShadowRingPath*.
    #[test]
    fn ring_paths() {
        // An outer shadow: its shape and the part of the box in it.
        let p = shadow_ring_path(&shadow(false, 2.0), Matrix::IDENTITY).unwrap();
        assert_eq!(p.segments.len(), 10);
        // A negative spread that removes the shape: no shadow.
        assert!(shadow_ring_path(&shadow(false, -15.0), Matrix::IDENTITY).is_none());
        // An inset shadow with no shape left: the whole box.
        let p = shadow_ring_path(&shadow(true, 15.0), Matrix::IDENTITY).unwrap();
        assert_eq!(p.segments.len(), 5);
    }

    // The colour of a blurred shadow is the colour of the silhouette.
    #[test]
    fn blur_keeps_the_color() {
        let mut img = Pixmap::new(21, 21, AlphaKind::Premultiplied);
        for px in img.data.chunks_exact_mut(4).skip(21 * 4).take(21 * 13) {
            px.copy_from_slice(&[200, 100, 0, 200]);
        }
        let out = blur_shadow_surface(&img, 1.5, false).unwrap();
        // In the middle of the band the coverage is full.
        assert_eq!(out.data[(10 * 21 + 10) * 4..][..4], [200, 100, 0, 200]);
        // At the edge of the band it is partial; far outside there is none.
        let alpha = |row: usize| out.data[(row * 21 + 10) * 4 + 3];
        assert!(alpha(4) < 200 && alpha(4) > alpha(2) && alpha(0) == 0);
        assert!(
            blur_shadow_surface(&Pixmap::new(4, 4, AlphaKind::Premultiplied), 1.0, false).is_none()
        );
    }
}
