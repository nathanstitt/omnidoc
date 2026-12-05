//! YCbCr to RGB, the clean aperture and the orientation. Port of Go
//! `color.go`.

use omnidoc_hevc::Frame;

use crate::decode::Planes;
use crate::meta::Item;
use crate::Image;

#[derive(Debug, Clone, Copy)]
struct MatrixCoeffs {
    cr_to_r: i32,
    cb_to_g: i32,
    cr_to_g: i32,
    cb_to_b: i32,
}

const COEFFS_601: MatrixCoeffs = MatrixCoeffs {
    cr_to_r: 91881,
    cb_to_g: -22554,
    cr_to_g: -46802,
    cb_to_b: 116130,
};
const COEFFS_709: MatrixCoeffs = MatrixCoeffs {
    cr_to_r: 103206,
    cb_to_g: -12276,
    cr_to_g: -30679,
    cb_to_b: 121608,
};
const COEFFS_2020: MatrixCoeffs = MatrixCoeffs {
    cr_to_r: 96639,
    cb_to_g: -10790,
    cr_to_g: -37444,
    cb_to_b: 123305,
};

/// The matrix and the range: the `nclx` colour of the item, then the VUI
/// of the bitstream.
fn pick_coeffs(it: &Item, f: Option<&Frame>) -> (MatrixCoeffs, bool) {
    let nclx = it.colr.as_ref().filter(|c| &c.colour_type == b"nclx");
    let described = f.filter(|f| f.has_colour_description);
    let (matrix, full_range) = match (nclx, described, f) {
        (Some(c), _, _) => (c.matrix as u8, c.full_range),
        (None, Some(f), _) => (f.matrix_coefficients, f.full_range),
        (None, None, Some(f)) => (2, f.full_range),
        _ => (2, false),
    };
    let coeffs = match matrix {
        1 => COEFFS_709,
        9 | 10 => COEFFS_2020,
        2 => {
            let primaries = match (nclx, described) {
                (Some(c), _) => c.primaries as u8,
                (None, Some(f)) => f.colour_primaries,
                _ => 2,
            };
            if primaries == 1 {
                COEFFS_709
            } else {
                COEFFS_601
            }
        }
        _ => COEFFS_601,
    };
    (coeffs, full_range)
}

pub(crate) fn to_image(p: &Planes, alpha: Option<(Vec<u16>, u32)>, it: &Item) -> Image {
    let (mut co, full_range) = pick_coeffs(it, p.frame.as_ref());
    let (w, h) = (p.width, p.height);
    let bd = p.bit_depth;
    let max_val: i32 = (1 << bd) - 1;
    let (y_scale, c_scale, y_off): (i32, i32, i32) = if full_range {
        (65536, 65536, 0)
    } else {
        (65536 * 255 / 219, 65536 * 255 / 224, 16 << (bd - 8))
    };
    let half: i32 = 1 << (bd - 1);
    let scale = |v: i32| ((i64::from(v) * i64::from(c_scale)) >> 16) as i32;
    co = MatrixCoeffs {
        cr_to_r: scale(co.cr_to_r),
        cb_to_g: scale(co.cb_to_g),
        cr_to_g: scale(co.cr_to_g),
        cb_to_b: scale(co.cb_to_b),
    };
    let alpha_depth = alpha.as_ref().map_or(0, |a| a.1);
    let deep = bd > 8 || alpha_depth > 8;
    let clamp = |v: i32| v.clamp(0, max_val);
    let mut px = vec![[0i32; 4]; w * h];
    for y in 0..h {
        let cy = y / 2;
        for x in 0..w {
            let yv = i32::from(p.y[y * p.y_stride + x]);
            let cb = i32::from(p.cb[cy * p.c_stride + x / 2]) - half;
            let cr = i32::from(p.cr[cy * p.c_stride + x / 2]) - half;
            let yl = (yv - y_off).wrapping_mul(y_scale);
            let r = clamp((yl + cr * co.cr_to_r + 32768) >> 16);
            let g = clamp((yl + cb * co.cb_to_g + cr * co.cr_to_g + 32768) >> 16);
            let b = clamp((yl + cb * co.cb_to_b + 32768) >> 16);
            let a = match &alpha {
                Some((plane, depth)) => {
                    let a = i32::from(plane[y * w + x]);
                    if *depth != bd {
                        a * max_val / ((1 << depth) - 1)
                    } else {
                        a
                    }
                }
                None => max_val,
            };
            px[y * w + x] = [r, g, b, a];
        }
    }
    let px = orient(px, w, h, it);
    let (w, h, px) = px;
    if deep {
        let shift = 16 - bd;
        let data = px
            .iter()
            .flat_map(|c| {
                c.map(|v| {
                    let vv = (v << shift) as u16;
                    vv | vv >> bd
                })
            })
            .collect();
        Image::Rgba16 {
            width: w,
            height: h,
            data,
        }
    } else {
        Image::Rgba8 {
            width: w,
            height: h,
            data: px.iter().flat_map(|c| c.map(|v| v as u8)).collect(),
        }
    }
}

fn whole_fraction(n: u32, d: u32) -> Option<u32> {
    (d != 0 && n.is_multiple_of(d)).then(|| n / d)
}

/// The clean aperture in the image, or the whole image.
fn crop_rect(it: &Item, w: usize, h: usize) -> (usize, usize, usize, usize) {
    let whole = (0, 0, w, h);
    let Some(cl) = it.clap else {
        return whole;
    };
    let (Some(cw), Some(ch)) = (
        whole_fraction(cl.width_n, cl.width_d),
        whole_fraction(cl.height_n, cl.height_d),
    ) else {
        return whole;
    };
    let (cw, ch) = (cw as i64, ch as i64);
    if cw == 0 || ch == 0 || cw > w as i64 || ch > h as i64 {
        return whole;
    }
    // Go: `horizN % int32(horizD)`: a denominator above i32::MAX is
    // negative there, and -1 panics on i32::MIN; both give no offset here.
    let offset = |n: i32, d: u32| -> i64 {
        let d = d as i32;
        if d == 0 || (n == i32::MIN && d == -1) || n % d != 0 {
            0
        } else {
            i64::from(n / d)
        }
    };
    let x0 = (w as i64 - cw) / 2 + offset(cl.horiz_n, cl.horiz_d);
    let y0 = (h as i64 - ch) / 2 + offset(cl.vert_n, cl.vert_d);
    if x0 >= 0 && y0 >= 0 && x0 + cw <= w as i64 && y0 + ch <= h as i64 {
        (x0 as usize, y0 as usize, cw as usize, ch as usize)
    } else {
        whole
    }
}

/// The crop, the mirror and the rotation of an image.
fn orient(px: Vec<[i32; 4]>, w: usize, h: usize, it: &Item) -> (usize, usize, Vec<[i32; 4]>) {
    let (x0, y0, sw, sh) = crop_rect(it, w, h);
    let rot = it.irot;
    let src = |x: usize, y: usize| px[(y0 + y) * w + x0 + x];
    if it.imir.is_none() && rot == 0 {
        if (x0, y0, sw, sh) == (0, 0, w, h) {
            return (w, h, px);
        }
        let out = (0..sh)
            .flat_map(|y| (0..sw).map(move |x| (x, y)))
            .map(|(x, y)| src(x, y))
            .collect();
        return (sw, sh, out);
    }
    let (dw, dh) = if rot == 1 || rot == 3 {
        (sh, sw)
    } else {
        (sw, sh)
    };
    let mut dst = vec![[0i32; 4]; dw * dh];
    for y in 0..sh {
        for x in 0..sw {
            let (mut sx, mut sy) = (x, y);
            match it.imir {
                Some(0) => sx = sw - 1 - x,
                Some(_) => sy = sh - 1 - y,
                None => {}
            }
            let (dx, dy) = match rot {
                1 => (y, sw - 1 - x),
                2 => (sw - 1 - x, sh - 1 - y),
                3 => (sh - 1 - y, x),
                _ => (x, y),
            };
            dst[dy * dw + dx] = src(sx, sy);
        }
    }
    (dw, dh, dst)
}
