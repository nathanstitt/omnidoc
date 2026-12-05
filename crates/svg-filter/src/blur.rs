//! Gaussian blur as three box blurs for each axis (`feGaussianBlur`, as
//! the SVG specification gives it). Port of Go `blur.go`.

use omnidoc_render::IRect;

use crate::buffer::Buffer;
use crate::composite::crop;
use crate::{intersect, union};

/// The largest standard deviation, in pixels.
pub const MAX_BLUR_STD_DEVIATION: f64 = 500.0;

/// One box blur: the size of the box and the pixels of it before the
/// centre.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct BoxPass {
    size: usize,
    left: usize,
}

/// 3·√(2π)/4: the box size for a standard deviation of 1.
fn box_factor() -> f64 {
    3.0 * (2.0 * std::f64::consts::PI).sqrt() / 4.0
}

/// A standard deviation in the limits: not above the maximum, and not
/// above what an extent of pixels can show.
fn clamp_to_extent(s: f64, extent: usize) -> f64 {
    if s.is_nan() || s <= 0.0 || extent == 0 {
        return 0.0;
    }
    let max = extent as f64 / 2.0 * 4.0 / (3.0 * (2.0 * std::f64::consts::PI).sqrt());
    s.min(MAX_BLUR_STD_DEVIATION).min(max)
}

/// The three box blurs that approximate a Gaussian blur; none for a
/// deviation that gives a box of less than one pixel.
fn box_sizes(s: f64) -> Vec<BoxPass> {
    if s.is_nan() || s <= 0.0 || s.is_infinite() {
        return Vec::new();
    }
    let d = (s.min(MAX_BLUR_STD_DEVIATION) * box_factor() + 0.5).floor() as usize;
    if d < 1 {
        return Vec::new();
    }
    let half = d / 2;
    if d % 2 == 1 {
        return vec![
            BoxPass {
                size: d,
                left: half
            };
            3
        ];
    }
    vec![
        BoxPass {
            size: d,
            left: half,
        },
        BoxPass {
            size: d,
            left: half - 1,
        },
        BoxPass {
            size: d + 1,
            left: half,
        },
    ]
}

/// One box blur along lines of `n` pixels with `channels` values each:
/// line `l`, pixel `p` is at `index(l, p)`.
fn box_blur(
    src: &[f32],
    dst: &mut [f32],
    lines: usize,
    n: usize,
    channels: usize,
    p: BoxPass,
    index: impl Fn(usize, usize) -> usize,
) {
    if p.size <= 1 {
        dst.copy_from_slice(src);
        return;
    }
    let inv = 1.0f32 / p.size as f32;
    let mut sum = [0.0f32; 4];
    for line in 0..lines {
        sum = [0.0; 4];
        // The pixels of the first box that are in the line.
        for k in 0..(p.size - p.left).min(n) {
            let i = index(line, k);
            for c in 0..channels {
                sum[c] += src[i + c];
            }
        }
        for x in 0..n {
            let o = index(line, x);
            for c in 0..channels {
                dst[o + c] = sum[c] * inv;
            }
            if x >= p.left {
                let i = index(line, x - p.left);
                for c in 0..channels {
                    sum[c] -= src[i + c];
                }
            }
            if x + p.size - p.left < n {
                let i = index(line, x + p.size - p.left);
                for c in 0..channels {
                    sum[c] += src[i + c];
                }
            }
        }
    }
    let _ = sum;
}

/// Runs the passes for X then for Y on `w`×`h` pixels.
fn run_passes(
    mut buf: Vec<f32>,
    w: usize,
    h: usize,
    channels: usize,
    bx: &[BoxPass],
    by: &[BoxPass],
) -> Vec<f32> {
    let mut tmp = vec![0.0f32; buf.len()];
    for p in bx {
        box_blur(&buf, &mut tmp, h, w, channels, *p, |y, x| {
            (y * w + x) * channels
        });
        std::mem::swap(&mut buf, &mut tmp);
    }
    for p in by {
        box_blur(&buf, &mut tmp, w, h, channels, *p, |x, y| {
            (y * w + x) * channels
        });
        std::mem::swap(&mut buf, &mut tmp);
    }
    buf
}

/// The input blurred with standard deviations `sdx` and `sdy` in pixels.
/// The blur works on premultiplied colour, on the union of the input and
/// `subregion`.
pub fn gaussian_blur(input: &Buffer, sdx: f64, sdy: f64, subregion: IRect) -> Buffer {
    let work = union(input.rect, subregion);
    let (w, h) = (work.width() as usize, work.height() as usize);
    let bx = box_sizes(clamp_to_extent(sdx, w));
    let by = box_sizes(clamp_to_extent(sdy, h));
    if bx.is_empty() && by.is_empty() {
        return crop(input, subregion);
    }
    if work.is_empty() {
        return Buffer::new(subregion, input.space);
    }
    let mut buf = vec![0.0f32; 4 * w * h];
    for (i, px) in buf.chunks_exact_mut(4).enumerate() {
        px.copy_from_slice(
            &input.premul_at(work.min_x + (i % w) as i32, work.min_y + (i / w) as i32),
        );
    }
    let buf = run_passes(buf, w, h, 4, &bx, &by);
    let mut out = Buffer::new(subregion, input.space);
    let clip = intersect(work, subregion);
    for y in clip.min_y..clip.max_y {
        for x in clip.min_x..clip.max_x {
            let i = 4 * ((y - work.min_y) as usize * w + (x - work.min_x) as usize);
            let a = buf[i + 3];
            if a > 0.0 {
                out.set(x, y, [buf[i] / a, buf[i + 1] / a, buf[i + 2] / a, a]);
            }
        }
    }
    out
}

/// One channel of `w`×`h` values blurred. `None` if `src` is too short or
/// a size is 0.
pub fn blur_alpha(src: &[f32], w: usize, h: usize, sdx: f64, sdy: f64) -> Option<Vec<f32>> {
    if w == 0 || h == 0 || src.len() < w * h {
        return None;
    }
    let bx = box_sizes(clamp_to_extent(sdx, w));
    let by = box_sizes(clamp_to_extent(sdy, h));
    Some(run_passes(src[..w * h].to_vec(), w, h, 1, &bx, &by))
}

#[cfg(test)]
mod tests {
    use super::*;

    // Go TestBoxSizes.
    #[test]
    fn boxes() {
        assert!(
            box_sizes(0.0).is_empty()
                && box_sizes(f64::NAN).is_empty()
                && box_sizes(0.2).is_empty()
        );
        let pass = |size, left| BoxPass { size, left };
        assert_eq!(box_sizes(1.0), [pass(2, 1), pass(2, 0), pass(3, 1)]);
        assert_eq!(box_sizes(1.6), [pass(3, 1); 3]);
        assert_eq!(clamp_to_extent(900.0, 100_000), 500.0);
        assert_eq!(clamp_to_extent(-1.0, 10), 0.0);
    }

    // A blur keeps the sum of an impulse that is far from the edges.
    #[test]
    fn impulse_keeps_its_sum() {
        let (w, h) = (41, 41);
        let mut src = vec![0.0f32; w * h];
        src[20 * w + 20] = 1.0;
        let out = blur_alpha(&src, w, h, 2.0, 3.0).unwrap();
        let sum: f32 = out.iter().sum();
        assert!((sum - 1.0).abs() < 1e-4, "{sum}");
        assert!(out[20 * w + 20] < 0.1 && out[20 * w + 20] > out[20 * w + 26]);
    }
}
