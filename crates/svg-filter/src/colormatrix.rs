//! Colour matrices (`feColorMatrix`). Port of Go `colormatrix.go`.

use omnidoc_render::IRect;

use crate::buffer::Buffer;

/// A 4×5 matrix, row by row: each row gives one of R, G, B, A of the
/// result from `r g b a 1` of the input.
pub type ColorMatrix = [f32; 20];

#[rustfmt::skip]
pub const IDENTITY_COLOR_MATRIX: ColorMatrix = [
    1.0, 0.0, 0.0, 0.0, 0.0,
    0.0, 1.0, 0.0, 0.0, 0.0,
    0.0, 0.0, 1.0, 0.0, 0.0,
    0.0, 0.0, 0.0, 1.0, 0.0,
];

#[rustfmt::skip]
pub const LUMINANCE_TO_ALPHA_MATRIX: ColorMatrix = [
    0.0, 0.0, 0.0, 0.0, 0.0,
    0.0, 0.0, 0.0, 0.0, 0.0,
    0.0, 0.0, 0.0, 0.0, 0.0,
    0.2125, 0.7154, 0.0721, 0.0, 0.0,
];

/// The matrix of `saturate`: 0 is gray, 1 is the identity.
#[rustfmt::skip]
pub fn saturate_matrix(s: f32) -> ColorMatrix {
    [
        0.213 + 0.787 * s, 0.715 - 0.715 * s, 0.072 - 0.072 * s, 0.0, 0.0,
        0.213 - 0.213 * s, 0.715 + 0.285 * s, 0.072 - 0.072 * s, 0.0, 0.0,
        0.213 - 0.213 * s, 0.715 - 0.715 * s, 0.072 + 0.928 * s, 0.0, 0.0,
        0.0, 0.0, 0.0, 1.0, 0.0,
    ]
}

/// The matrix of `hueRotate`.
#[rustfmt::skip]
pub fn hue_rotate_matrix(degrees: f64) -> ColorMatrix {
    let rad = degrees * std::f64::consts::PI / 180.0;
    let (c, s) = (libm::cos(rad) as f32, libm::sin(rad) as f32);
    [
        0.213 + c * 0.787 - s * 0.213, 0.715 - c * 0.715 - s * 0.715, 0.072 - c * 0.072 + s * 0.928, 0.0, 0.0,
        0.213 - c * 0.213 + s * 0.143, 0.715 + c * 0.285 + s * 0.140, 0.072 - c * 0.072 - s * 0.283, 0.0, 0.0,
        0.213 - c * 0.213 - s * 0.787, 0.715 - c * 0.715 + s * 0.715, 0.072 + c * 0.928 + s * 0.072, 0.0, 0.0,
        0.0, 0.0, 0.0, 1.0, 0.0,
    ]
}

pub(crate) fn clamp01(v: f32) -> f32 {
    v.clamp(0.0, 1.0)
}

/// Applies a matrix to the straight RGBA of each pixel of `subregion`.
pub fn apply_color_matrix(input: &Buffer, m: &ColorMatrix, subregion: IRect) -> Buffer {
    let mut out = Buffer::new(subregion, input.space);
    for y in subregion.min_y..subregion.max_y {
        for x in subregion.min_x..subregion.max_x {
            let [r, g, b, a] = input.at(x, y);
            let row = |i: usize| {
                clamp01(m[i] * r + m[i + 1] * g + m[i + 2] * b + m[i + 3] * a + m[i + 4])
            };
            let px = [row(0), row(5), row(10), row(15)];
            if px != [0.0; 4] {
                out.set(x, y, px);
            }
        }
    }
    out
}
