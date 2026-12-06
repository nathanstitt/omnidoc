//! Helpers that the two backends share, so that neither gets an advantage
//! from them.

use omnidoc_render::{AlphaMask, GroupMask, IRect, Matrix};

/// The mask coverage of a premultiplied pixel: its alpha, or with
/// `alpha_only` false its luminance times its alpha.
pub(crate) fn pixel_mask_value(p: [u8; 4], alpha_only: bool) -> u8 {
    let a = p[3];
    if a == 0 {
        return 0;
    }
    if alpha_only {
        return a;
    }
    // Luminance of the straight color times alpha = luminance of the
    // premultiplied color.
    let un = |c: u8| (u32::from(c) * 255 / u32::from(a)).min(255) as f64;
    let lum = 0.2126 * un(p[0]) + 0.7152 * un(p[1]) + 0.0722 * un(p[2]);
    (lum * f64::from(a) / 255.0).clamp(0.0, 255.0).round() as u8
}

/// Multiplies `masks` into one device-size coverage buffer. `None` if there
/// is no mask.
pub(crate) fn combine_masks(w: u32, h: u32, masks: &[Option<&GroupMask>]) -> Option<Vec<u8>> {
    let mut out: Option<Vec<u8>> = None;
    for m in masks.iter().flatten() {
        let buf = out.get_or_insert_with(|| vec![255; w as usize * h as usize]);
        mul_mask(buf, w, h, m);
    }
    out
}

/// Multiplies each coverage of `data` by `alpha` (in `[0,1]`), rounded to
/// the nearest value.
pub(crate) fn scale_mask(data: &mut [u8], alpha: f64) {
    let table: [u8; 256] = std::array::from_fn(|v| (v as f64 * alpha).round() as u8);
    for v in data {
        *v = table[usize::from(*v)];
    }
}

fn mul_mask(buf: &mut [u8], w: u32, h: u32, m: &AlphaMask) {
    let r = m.rect;
    let mw = r.width() as usize;
    for y in 0..h as i32 {
        let row = &mut buf[y as usize * w as usize..(y as usize + 1) * w as usize];
        if y < r.min_y || y >= r.max_y || mw == 0 {
            row.fill(0);
            continue;
        }
        let src = &m.data[(y - r.min_y) as usize * mw..][..mw];
        for (x, v) in row.iter_mut().enumerate() {
            let x = x as i32;
            let c = if x < r.min_x || x >= r.max_x {
                0
            } else {
                src[(x - r.min_x) as usize]
            };
            *v = (u32::from(*v) * u32::from(c) / 255) as u8;
        }
    }
}

/// The matrix from image pixel space to device space for an image that `ctm`
/// places on the unit square (PDF image space: y up, top row at v = 1).
pub(crate) fn image_matrix(w: u32, h: u32, ctm: Matrix) -> Matrix {
    Matrix::scale(1.0 / f64::from(w), -1.0 / f64::from(h))
        .then(Matrix::translate(0.0, 1.0))
        .then(ctm)
}

pub(crate) fn full_rect(w: u32, h: u32) -> IRect {
    IRect {
        min_x: 0,
        min_y: 0,
        max_x: w as i32,
        max_y: h as i32,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scale_mask_rounds_to_nearest() {
        let mut data = [0, 1, 2, 3, 128, 255];
        scale_mask(&mut data, 0.5);
        assert_eq!(data, [0, 1, 1, 2, 64, 128]);
        let mut data = [7, 255];
        scale_mask(&mut data, 1.0);
        assert_eq!(data, [7, 255]);
    }
}
