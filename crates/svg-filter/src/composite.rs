//! Flood, offset, crop, composite, merge and blend. Port of Go
//! `primitives.go`, `composite.go` and `blend.go`.

use omnidoc_render::{BlendMode, IRect};

use crate::buffer::{Buffer, ColorSpace};
use crate::intersect;

/// A buffer of one colour (`feFlood`).
pub fn flood(subregion: IRect, rgba: [f32; 4], space: ColorSpace) -> Buffer {
    let mut out = Buffer::new(subregion, space);
    if rgba[3] > 0.0 {
        out.pix
            .chunks_exact_mut(4)
            .for_each(|px| px.copy_from_slice(&rgba));
    }
    out
}

fn lerp2(v00: f32, v10: f32, v01: f32, v11: f32, tx: f32, ty: f32) -> f32 {
    let top = v00 + (v10 - v00) * tx;
    let bottom = v01 + (v11 - v01) * tx;
    top + (bottom - top) * ty
}

/// The input moved by (dx, dy) (`feOffset`). A fraction of a pixel is a
/// bilinear sample of the premultiplied input.
pub fn offset(input: &Buffer, dx: f64, dy: f64, subregion: IRect) -> Buffer {
    let mut out = Buffer::new(subregion, input.space);
    let whole = dx == dx.trunc() && dy == dy.trunc();
    for y in subregion.min_y..subregion.max_y {
        for x in subregion.min_x..subregion.max_x {
            if whole {
                let px = input.at(x - dx as i32, y - dy as i32);
                if px != [0.0; 4] {
                    out.set(x, y, px);
                }
                continue;
            }
            let (sx, sy) = (f64::from(x) - dx, f64::from(y) - dy);
            let (fx, fy) = (sx.floor(), sy.floor());
            let (tx, ty) = ((sx - fx) as f32, (sy - fy) as f32);
            let (x0, y0) = (fx as i32, fy as i32);
            let corners = [
                input.premul_at(x0, y0),
                input.premul_at(x0 + 1, y0),
                input.premul_at(x0, y0 + 1),
                input.premul_at(x0 + 1, y0 + 1),
            ];
            let sample = |c: usize| {
                lerp2(
                    corners[0][c],
                    corners[1][c],
                    corners[2][c],
                    corners[3][c],
                    tx,
                    ty,
                )
            };
            let a = sample(3);
            if a > 0.0 {
                out.set(x, y, [sample(0) / a, sample(1) / a, sample(2) / a, a]);
            }
        }
    }
    out
}

/// The part of the input in `subregion`.
pub fn crop(input: &Buffer, subregion: IRect) -> Buffer {
    if input.rect == subregion {
        return input.clone();
    }
    let mut out = Buffer::new(subregion, input.space);
    let clipped = intersect(subregion, input.rect);
    for y in clipped.min_y..clipped.max_y {
        for x in clipped.min_x..clipped.max_x {
            out.set(x, y, input.at(x, y));
        }
    }
    out
}

/// The alpha of the input, with black colour (`SourceAlpha`).
pub fn alpha_only(input: &Buffer) -> Buffer {
    let mut out = Buffer::new(input.rect, input.space);
    for (dst, src) in out.pix.chunks_exact_mut(4).zip(input.pix.chunks_exact(4)) {
        dst[3] = src[3];
    }
    out
}

/// The operator of `feComposite`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CompositeOperator {
    #[default]
    Over,
    In,
    Out,
    Atop,
    Xor,
    Arithmetic,
}

/// A premultiplied channel as a straight channel.
fn clamp_chan(v: f32, a: f32) -> f32 {
    if v <= 0.0 {
        0.0
    } else if v >= a {
        1.0
    } else {
        v / a
    }
}

/// `a` composited on `b` (`feComposite`). `k` is for the arithmetic
/// operator: `k1·a·b + k2·a + k3·b + k4`. The result has the colour space
/// of `a`.
pub fn composite(
    a: &Buffer,
    b: &Buffer,
    op: CompositeOperator,
    k: [f32; 4],
    subregion: IRect,
) -> Buffer {
    let mut out = Buffer::new(subregion, a.space);
    for y in subregion.min_y..subregion.max_y {
        for x in subregion.min_x..subregion.max_x {
            let (pa, pb) = (a.premul_at(x, y), b.premul_at(x, y));
            let (aa, ba) = (pa[3], pb[3]);
            let result: [f32; 4] = if op == CompositeOperator::Arithmetic {
                std::array::from_fn(|c| {
                    let v = k[0] * pa[c] * pb[c] + k[1] * pa[c] + k[2] * pb[c] + k[3];
                    crate::colormatrix::clamp01(v)
                })
            } else {
                let (fa, fb) = match op {
                    CompositeOperator::In => (ba, 0.0),
                    CompositeOperator::Out => (1.0 - ba, 0.0),
                    CompositeOperator::Atop => (ba, 1.0 - aa),
                    CompositeOperator::Xor => (1.0 - ba, 1.0 - aa),
                    _ => (1.0, 1.0 - aa),
                };
                std::array::from_fn(|c| pa[c] * fa + pb[c] * fb)
            };
            let ra = result[3];
            if ra <= 0.0 {
                continue;
            }
            let ra = ra.min(1.0);
            out.set(
                x,
                y,
                [
                    clamp_chan(result[0], ra),
                    clamp_chan(result[1], ra),
                    clamp_chan(result[2], ra),
                    ra,
                ],
            );
        }
    }
    out
}

/// The inputs composited in order, the first at the bottom (`feMerge`).
pub fn merge(inputs: &[&Buffer], subregion: IRect, space: ColorSpace) -> Buffer {
    let mut out = Buffer::new(subregion, space);
    for input in inputs {
        let clip = intersect(input.rect, subregion);
        for y in clip.min_y..clip.max_y {
            for x in clip.min_x..clip.max_x {
                let s = input.premul_at(x, y);
                if s[3] <= 0.0 && s[..3] == [0.0; 3] {
                    continue;
                }
                let d = out.premul_at(x, y);
                let ia = 1.0 - s[3];
                let ra = s[3] + d[3] * ia;
                if ra <= 0.0 {
                    out.set(x, y, [0.0; 4]);
                    continue;
                }
                let ra = ra.min(1.0);
                let chan = |c: usize| clamp_chan(s[c] + d[c] * ia, ra);
                out.set(x, y, [chan(0), chan(1), chan(2), ra]);
            }
        }
    }
    out
}

/// The blend mode of a CSS `mix-blend-mode` or `feBlend` name; `None` for
/// `normal` and for a name that is not known.
pub fn blend_mode_from_css(name: &str) -> Option<BlendMode> {
    Some(match name {
        "multiply" => BlendMode::Multiply,
        "screen" => BlendMode::Screen,
        "overlay" => BlendMode::Overlay,
        "darken" => BlendMode::Darken,
        "lighten" => BlendMode::Lighten,
        "color-dodge" => BlendMode::ColorDodge,
        "color-burn" => BlendMode::ColorBurn,
        "hard-light" => BlendMode::HardLight,
        "soft-light" => BlendMode::SoftLight,
        "difference" => BlendMode::Difference,
        "exclusion" => BlendMode::Exclusion,
        "hue" => BlendMode::Hue,
        "saturation" => BlendMode::Saturation,
        "color" => BlendMode::Color,
        "luminosity" => BlendMode::Luminosity,
        _ => return None,
    })
}

/// `a` (the source) blended on `b` (the backdrop) (`feBlend`). `Normal`
/// is source-over.
pub fn blend(a: &Buffer, b: &Buffer, mode: BlendMode, subregion: IRect) -> Buffer {
    let (separable, non_separable) = (mode.separable(), mode.non_separable());
    if separable.is_none() && non_separable.is_none() {
        return composite(a, b, CompositeOperator::Over, [0.0; 4], subregion);
    }
    let mut out = Buffer::new(subregion, a.space);
    for y in subregion.min_y..subregion.max_y {
        for x in subregion.min_x..subregion.max_x {
            let (s, d) = (a.at(x, y), b.at(x, y));
            let (sa, ba) = (s[3], d[3]);
            if sa <= 0.0 && ba <= 0.0 {
                continue;
            }
            let src = [f64::from(s[0]), f64::from(s[1]), f64::from(s[2])];
            let dst = [f64::from(d[0]), f64::from(d[1]), f64::from(d[2])];
            let blended = match (separable, non_separable) {
                (Some(f), _) => [f(dst[0], src[0]), f(dst[1], src[1]), f(dst[2], src[2])],
                (None, Some(f)) => f(dst, src),
                (None, None) => unreachable!("checked above"),
            };
            let ra = sa + ba - sa * ba;
            if ra <= 0.0 {
                continue;
            }
            let (sa64, ba64) = (f64::from(sa), f64::from(ba));
            let mix = |c: usize| {
                let co = (1.0 - ba64) * sa64 * src[c]
                    + ba64 * sa64 * blended[c]
                    + (1.0 - sa64) * ba64 * dst[c];
                let v = co / f64::from(ra);
                if v <= 0.0 {
                    0.0
                } else if v >= 1.0 {
                    1.0
                } else {
                    v as f32
                }
            };
            out.set(x, y, [mix(0), mix(1), mix(2), ra]);
        }
    }
    out
}
