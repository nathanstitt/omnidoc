//! The inverse transforms (H.265 §8.6.4). Port of Go `itransform.go`.

use std::sync::OnceLock;

const fn odd_coef(n: usize) -> &'static [i32] {
    match n {
        2 => &[64],
        4 => &[83, 36],
        8 => &[89, 75, 50, 18],
        16 => &[90, 87, 80, 70, 57, 43, 25, 9],
        _ => &[
            90, 90, 88, 85, 82, 78, 73, 67, 61, 54, 46, 38, 31, 22, 13, 4,
        ],
    }
}

/// The DCT matrices of the sizes 2, 4, 8, 16 and 32, row by row.
fn dct_matrices() -> &'static [Vec<Vec<i32>>; 5] {
    static M: OnceLock<[Vec<Vec<i32>>; 5]> = OnceLock::new();
    M.get_or_init(|| {
        fn build(n: usize) -> Vec<Vec<i32>> {
            if n == 1 {
                return vec![vec![64]];
            }
            let half = build(n / 2);
            let odd = odd_coef(n);
            let mut m = vec![vec![0i32; n]; n];
            for k in 0..n / 2 {
                for j in 0..n / 2 {
                    m[2 * k][j] = half[k][j];
                    m[2 * k][n - 1 - j] = half[k][j];
                }
                for j in 0..n / 2 {
                    let mut a = (2 * k + 1) * (2 * j + 1) % (4 * n);
                    if a > 2 * n {
                        a = 4 * n - a;
                    }
                    let v = if a < n {
                        odd[(a - 1) / 2]
                    } else {
                        -odd[(2 * n - a - 1) / 2]
                    };
                    m[2 * k + 1][j] = v;
                    m[2 * k + 1][n - 1 - j] = -v;
                }
            }
            m
        }
        [2, 4, 8, 16, 32].map(build)
    })
}

fn dct_matrix(n: usize) -> &'static [Vec<i32>] {
    &dct_matrices()[n.trailing_zeros() as usize - 1]
}

const DST_MATRIX: [[i32; 4]; 4] = [
    [29, 55, 74, 84],
    [74, 74, 0, -74],
    [84, -29, -74, 55],
    [55, -84, 74, -29],
];

fn clip16(v: i32) -> i32 {
    v.clamp(-32768, 32767)
}

/// The even-odd decomposition of the inverse DCT of `src` into `out`.
fn inv_column(src: &[i32], out: &mut [i32], n: usize) {
    if n == 1 {
        out[0] = src[0].wrapping_mul(64);
        return;
    }
    let half = n / 2;
    let even: Vec<i32> = (0..half).map(|k| src[2 * k]).collect();
    let mut e = vec![0; half];
    inv_column(&even, &mut e, half);
    let m = dct_matrix(n);
    for j in 0..half {
        let mut o: i32 = 0;
        for k in 0..half {
            o = o.wrapping_add(src[2 * k + 1].wrapping_mul(m[2 * k + 1][j]));
        }
        out[j] = e[j].wrapping_add(o);
        out[n - 1 - j] = e[j].wrapping_sub(o);
    }
}

/// One pass over `n` values at `stride` in `block`, from `start`.
fn inverse_dct_1d(block: &mut [i32], start: usize, stride: usize, n: usize, shift: u32) {
    let round = 1i32 << (shift - 1);
    let vec: Vec<i32> = (0..n).map(|k| block[start + k * stride]).collect();
    let mut tmp = vec![0; n];
    inv_column(&vec, &mut tmp, n);
    for (j, t) in tmp.iter().enumerate() {
        block[start + j * stride] = clip16(t.wrapping_add(round) >> shift);
    }
}

fn inverse_dst_1d(block: &mut [i32], start: usize, stride: usize, shift: u32) {
    let round = 1i32 << (shift - 1);
    let vec: [i32; 4] = std::array::from_fn(|k| block[start + k * stride]);
    for j in 0..4 {
        let sum = (0..4).fold(0i32, |s, k| {
            s.wrapping_add(vec[k].wrapping_mul(DST_MATRIX[k][j]))
        });
        block[start + j * stride] = clip16(sum.wrapping_add(round) >> shift);
    }
}

/// The two-stage inverse transform of an `n` by `n` block, in place.
pub(crate) fn inverse_transform(block: &mut [i32], n: usize, bit_depth: u32, use_dst: bool) {
    const SHIFT1: u32 = 7;
    let shift2 = 20 - bit_depth;
    for x in 0..n {
        if use_dst {
            inverse_dst_1d(block, x, n, SHIFT1);
        } else {
            inverse_dct_1d(block, x, n, n, SHIFT1);
        }
    }
    for y in 0..n {
        if use_dst {
            inverse_dst_1d(block, y * n, 1, shift2);
        } else {
            inverse_dct_1d(block, y * n, 1, n, shift2);
        }
    }
}

/// The residual of a transform-skip block (§8.6.4.2).
pub(crate) fn rescale_transform_skip(block: &mut [i32], n: usize, bit_depth: u32) {
    let bd_shift = 20 - bit_depth;
    let round = 1i32 << (bd_shift - 1);
    for v in &mut block[..n * n] {
        *v = (v.wrapping_shl(7)).wrapping_add(round) >> bd_shift;
    }
}
