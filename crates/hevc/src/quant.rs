//! Scaling matrices, dequantization and the chroma QP table (H.265 §8.6).
//! Port of Go `quant.go`.

use crate::scalinglist::ScalingListData;
use crate::scan::scan_order;
use crate::Error;

const LEVEL_SCALE: [i64; 6] = [40, 45, 51, 57, 64, 72];

const DEFAULT_SCALING_8X8_INTRA: [i32; 64] = [
    16, 16, 16, 16, 17, 18, 21, 24, 16, 16, 16, 16, 17, 19, 22, 25, 16, 16, 17, 18, 20, 22, 25, 29,
    16, 16, 18, 21, 24, 27, 31, 36, 17, 17, 20, 24, 30, 35, 41, 47, 18, 19, 22, 27, 35, 44, 54, 65,
    21, 22, 25, 31, 41, 54, 70, 88, 24, 25, 29, 36, 47, 65, 88, 115,
];

const DEFAULT_SCALING_8X8_INTER: [i32; 64] = [
    16, 16, 16, 16, 17, 18, 20, 24, 16, 16, 16, 17, 18, 20, 24, 25, 16, 16, 17, 18, 20, 24, 25, 28,
    16, 17, 18, 20, 24, 25, 28, 33, 17, 18, 20, 24, 25, 28, 33, 41, 18, 20, 24, 25, 28, 33, 41, 54,
    20, 24, 25, 28, 33, 41, 54, 71, 24, 25, 28, 33, 41, 54, 71, 91,
];

/// The scaling factors of each size id (0..4) and matrix id (0..6), row
/// by row. Size id 3 has the matrix ids 0 and 3 only.
#[derive(Debug, Clone, Default)]
pub(crate) struct ScalingMatrices {
    pub m: [[Vec<i32>; 6]; 4],
}

fn size_for_size_id(size_id: usize) -> usize {
    4 << size_id
}

pub(crate) fn materialize_scaling_lists(
    sl: Option<&ScalingListData>,
) -> Result<ScalingMatrices, Error> {
    let mut out = ScalingMatrices::default();
    for (size_id, matrices) in out.m.iter_mut().enumerate() {
        let step = if size_id == 3 { 3 } else { 1 };
        for matrix_id in (0..6).step_by(step) {
            matrices[matrix_id] = resolve_matrix(sl, size_id, matrix_id)?;
        }
    }
    Ok(out)
}

fn resolve_matrix(
    sl: Option<&ScalingListData>,
    size_id: usize,
    mut matrix_id: usize,
) -> Result<Vec<i32>, Error> {
    for _ in 0..6 {
        match sl {
            Some(sl) if sl.pred_mode[size_id][matrix_id] => {
                return Ok(explicit_matrix(sl, size_id, matrix_id))
            }
            Some(sl) if sl.ref_delta[size_id][matrix_id] != 0 => {
                let delta = sl.ref_delta[size_id][matrix_id] as usize;
                matrix_id = matrix_id
                    .checked_sub(delta)
                    .ok_or_else(|| Error::Invalid("scaling list reference chain".into()))?;
            }
            _ => return Ok(default_matrix(size_id, matrix_id)),
        }
    }
    Err(Error::Invalid("scaling list reference cycle".into()))
}

/// An 8x8 grid upsampled to `size`.
fn upsample(grid: &[i32; 64], size: usize) -> Vec<i32> {
    let factor = size / 8;
    let mut m = vec![0; size * size];
    for y in 0..size {
        for x in 0..size {
            m[y * size + x] = grid[(y / factor) * 8 + x / factor];
        }
    }
    m
}

fn default_matrix(size_id: usize, matrix_id: usize) -> Vec<i32> {
    if size_id == 0 {
        return vec![16; 16];
    }
    let base = if matrix_id >= 3 {
        &DEFAULT_SCALING_8X8_INTER
    } else {
        &DEFAULT_SCALING_8X8_INTRA
    };
    if size_id == 1 {
        return base.to_vec();
    }
    let mut m = upsample(base, size_for_size_id(size_id));
    m[0] = 16;
    m
}

fn explicit_matrix(sl: &ScalingListData, size_id: usize, matrix_id: usize) -> Vec<i32> {
    let coefs = &sl.coeffs[size_id][matrix_id];
    if size_id == 0 {
        let mut m = vec![0; 16];
        for (i, pos) in scan_order(0, 4).iter().enumerate() {
            m[usize::from(pos.y) * 4 + usize::from(pos.x)] = coefs[i];
        }
        return m;
    }
    let mut grid = [0i32; 64];
    for (i, pos) in scan_order(0, 8).iter().enumerate() {
        grid[usize::from(pos.y) * 8 + usize::from(pos.x)] = coefs[i];
    }
    if size_id == 1 {
        return grid.to_vec();
    }
    let mut m = upsample(&grid, size_for_size_id(size_id));
    m[0] = sl.dc_coef[size_id - 2][matrix_id];
    m
}

const FLAT_SCALING: i64 = 16;

/// Scales the coefficient levels of a block (§8.6.3).
pub(crate) fn dequant(
    block: &mut [i32],
    scaling: Option<&[i32]>,
    qp: i32,
    log2_size: u32,
    bit_depth: u32,
) {
    let n = 1usize << log2_size;
    let bd_shift = bit_depth + log2_size - 5;
    let round = 1i64 << (bd_shift - 1);
    let scale = LEVEL_SCALE[(qp % 6) as usize] << (qp / 6);
    for (i, v) in block[..n * n].iter_mut().enumerate() {
        if *v == 0 {
            continue;
        }
        let m = scaling.map_or(FLAT_SCALING, |s| i64::from(s[i]));
        let d = (i64::from(*v) * m * scale + round) >> bd_shift;
        *v = d.clamp(-32768, 32767) as i32;
    }
}

/// QpC of a qPi (Table 8-10).
pub(crate) fn chroma_qp_mapping(qpi: i32) -> i32 {
    const TABLE: [i32; 14] = [29, 30, 31, 32, 33, 33, 34, 34, 35, 35, 36, 36, 37, 37];
    match qpi {
        _ if qpi < 30 => qpi,
        _ if qpi > 43 => qpi - 6,
        _ => TABLE[(qpi - 30) as usize],
    }
}
