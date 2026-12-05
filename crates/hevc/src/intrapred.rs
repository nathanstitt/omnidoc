//! Intra prediction (H.265 §8.4.4.2). Port of Go `intrapred.go`.

use crate::ctxinit::clip3;

const INTRA_PRED_ANGLE: [i32; 33] = [
    32, 26, 21, 17, 13, 9, 5, 2, 0, -2, -5, -9, -13, -17, -21, -26, -32, -26, -21, -17, -13, -9,
    -5, -2, 0, 2, 5, 9, 13, 17, 21, 26, 32,
];

const INV_ANGLE: [i32; 15] = [
    -4096, -1638, -910, -630, -482, -390, -315, -256, -315, -390, -482, -630, -910, -1638, -4096,
];

/// The reference samples of a block of size `n`: `left[i]` is p[-1][i],
/// `top[i]` is p[i][-1], for i in 0..2n.
#[derive(Debug, Clone, Default)]
pub(crate) struct RefSamples {
    pub left: Vec<i32>,
    pub corner: i32,
    pub top: Vec<i32>,
}

/// The reference samples of the block at (x, y), with the substitution of
/// the samples that are not available (§8.4.4.2.2).
pub(crate) fn gather_ref_samples(
    plane: &[u16],
    stride: usize,
    x: i32,
    y: i32,
    n: usize,
    bit_depth: u32,
    available: &dyn Fn(i32, i32) -> bool,
) -> RefSamples {
    let total = 4 * n + 1;
    let mut avail = vec![false; total];
    let mut vals = vec![0i32; total];
    let get = |sx: i32, sy: i32| -> (i32, bool) {
        if !available(sx, sy) {
            return (0, false);
        }
        (i32::from(plane[sy as usize * stride + sx as usize]), true)
    };
    let ni = n as i32;
    // From the bottom of the left column up to the corner, then the top row
    // from left to right.
    for i in 0..2 * n {
        (vals[i], avail[i]) = get(x - 1, y + 2 * ni - 1 - i as i32);
    }
    (vals[2 * n], avail[2 * n]) = get(x - 1, y - 1);
    for i in 0..2 * n {
        (vals[2 * n + 1 + i], avail[2 * n + 1 + i]) = get(x + i as i32, y - 1);
    }
    if !avail.iter().any(|&a| a) {
        vals.fill(1 << (bit_depth - 1));
    } else {
        if !avail[0] {
            if let Some(i) = (1..total).find(|&i| avail[i]) {
                vals[0] = vals[i];
            }
        }
        for i in 1..total {
            if !avail[i] {
                vals[i] = vals[i - 1];
            }
        }
    }
    RefSamples {
        left: (0..2 * n).map(|i| vals[2 * n - 1 - i]).collect(),
        corner: vals[2 * n],
        top: vals[2 * n + 1..].to_vec(),
    }
}

/// The filter of the reference samples (§8.4.4.2.3). `None`: no filter.
pub(crate) fn filter_ref_samples(
    r: &RefSamples,
    mode: u32,
    n: usize,
    bit_depth: u32,
    strong_enabled: bool,
) -> Option<RefSamples> {
    if mode == 1 || n == 4 {
        return None;
    }
    let min_dist = (mode as i32 - 26).abs().min((mode as i32 - 10).abs());
    let thresh = match n {
        8 => 7,
        16 => 1,
        32 => 0,
        _ => return None,
    };
    if min_dist <= thresh {
        return None;
    }
    let mut out = RefSamples {
        left: vec![0; 2 * n],
        corner: 0,
        top: vec![0; 2 * n],
    };
    let last = 2 * n - 1;
    let limit = 1 << (bit_depth - 5);
    if strong_enabled
        && n == 32
        && (r.corner + r.top[last] - 2 * r.top[n - 1]).abs() < limit
        && (r.corner + r.left[last] - 2 * r.left[n - 1]).abs() < limit
    {
        out.corner = r.corner;
        for i in 0..2 * n {
            let (a, b) = (63 - i as i32, i as i32 + 1);
            out.top[i] = (a * r.corner + b * r.top[last] + 32) >> 6;
            out.left[i] = (a * r.corner + b * r.left[last] + 32) >> 6;
        }
        out.top[last] = r.top[last];
        out.left[last] = r.left[last];
        return Some(out);
    }
    out.corner = (r.left[0] + 2 * r.corner + r.top[0] + 2) >> 2;
    for i in 0..2 * n {
        if i == last {
            out.left[i] = r.left[i];
            out.top[i] = r.top[i];
        } else if i == 0 {
            out.left[0] = (r.corner + 2 * r.left[0] + r.left[1] + 2) >> 2;
            out.top[0] = (r.corner + 2 * r.top[0] + r.top[1] + 2) >> 2;
        } else {
            out.left[i] = (r.left[i - 1] + 2 * r.left[i] + r.left[i + 1] + 2) >> 2;
            out.top[i] = (r.top[i - 1] + 2 * r.top[i] + r.top[i + 1] + 2) >> 2;
        }
    }
    Some(out)
}

pub(crate) fn predict_intra(
    dst: &mut [i32],
    r: &RefSamples,
    mode: u32,
    n: usize,
    bit_depth: u32,
    is_luma: bool,
) {
    match mode {
        0 => predict_planar(dst, r, n),
        1 => predict_dc(dst, r, n, is_luma),
        _ => predict_angular(dst, r, mode, n, bit_depth, is_luma),
    }
}

fn log2(n: usize) -> u32 {
    n.trailing_zeros()
}

fn predict_planar(dst: &mut [i32], r: &RefSamples, n: usize) {
    let shift = log2(n) + 1;
    let ni = n as i32;
    for y in 0..n {
        for x in 0..n {
            let (xi, yi) = (x as i32, y as i32);
            dst[y * n + x] = ((ni - 1 - xi) * r.left[y]
                + (xi + 1) * r.top[n]
                + (ni - 1 - yi) * r.top[x]
                + (yi + 1) * r.left[n]
                + ni)
                >> shift;
        }
    }
}

fn predict_dc(dst: &mut [i32], r: &RefSamples, n: usize, is_luma: bool) {
    let sum: i32 = (0..n).map(|i| r.left[i] + r.top[i]).sum();
    let dc = (sum + n as i32) >> (log2(n) + 1);
    dst[..n * n].fill(dc);
    if is_luma && n < 32 {
        dst[0] = (r.left[0] + 2 * dc + r.top[0] + 2) >> 2;
        for x in 1..n {
            dst[x] = (r.top[x] + 3 * dc + 2) >> 2;
        }
        for y in 1..n {
            dst[y * n] = (r.left[y] + 3 * dc + 2) >> 2;
        }
    }
}

fn predict_angular(
    dst: &mut [i32],
    r: &RefSamples,
    mode: u32,
    n: usize,
    bit_depth: u32,
    is_luma: bool,
) {
    let angle = INTRA_PRED_ANGLE[mode as usize - 2];
    let max_val = (1 << bit_depth) - 1;
    let mut reference = vec![0i32; 3 * n + 1];
    let base = n as i32;
    let vertical = mode >= 18;
    let (main, side) = if vertical {
        (&r.top, &r.left)
    } else {
        (&r.left, &r.top)
    };
    let at = |i: i32| (base + i) as usize;
    reference[at(0)] = r.corner;
    for i in 1..=2 * n {
        reference[at(i as i32)] = main[i - 1];
    }
    if angle < 0 {
        let inv = INV_ANGLE[mode as usize - 11];
        let last_idx = (n as i32 * angle) >> 5;
        let mut i = -1;
        while i > last_idx {
            let idx = ((i * inv + 128) >> 8) - 1;
            reference[at(i)] = if idx < 0 {
                r.corner
            } else {
                side[idx as usize]
            };
            i -= 1;
        }
    }
    for y in 0..n {
        for x in 0..n {
            let (row, col) = if vertical { (y, x) } else { (x, y) };
            let p = (row as i32 + 1) * angle;
            let (pos, frac) = (p >> 5, p & 31);
            let i = col as i32 + pos + 1;
            let a = reference[at(i)];
            dst[y * n + x] = if frac == 0 {
                a
            } else {
                ((32 - frac) * a + frac * reference[at(i + 1)] + 16) >> 5
            };
        }
    }
    if is_luma && n < 32 {
        if mode == 26 {
            for y in 0..n {
                dst[y * n] = clip3(0, max_val, r.top[0] + ((r.left[y] - r.corner) >> 1));
            }
        } else if mode == 10 {
            for x in 0..n {
                dst[x] = clip3(0, max_val, r.left[0] + ((r.top[x] - r.corner) >> 1));
            }
        }
    }
}
