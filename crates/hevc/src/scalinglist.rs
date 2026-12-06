//! scaling_list_data (H.265 §7.3.4). Port of Go `scalinglist.go`.

use crate::bits::BitReader;
use crate::Error;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ScalingListData {
    /// The coefficients are coded explicitly.
    pub pred_mode: [[bool; 6]; 4],
    /// For a predicted matrix: 0 is the default matrix; otherwise a copy of
    /// the matrix `matrix_id - delta`.
    pub ref_delta: [[u32; 6]; 4],
    /// The DC coefficient of the size ids 2 and 3.
    pub dc_coef: [[i32; 6]; 2],
    pub coeffs: [[[i32; 64]; 6]; 4],
}

pub(crate) fn parse_scaling_list_data(r: &mut BitReader<'_>) -> Result<ScalingListData, Error> {
    let mut sl = ScalingListData {
        pred_mode: [[false; 6]; 4],
        ref_delta: [[0; 6]; 4],
        dc_coef: [[0; 6]; 2],
        coeffs: [[[0; 64]; 6]; 4],
    };
    for size_id in 0..4 {
        let step = if size_id == 3 { 3 } else { 1 };
        for matrix_id in (0..6).step_by(step) {
            sl.pred_mode[size_id][matrix_id] = r.flag();
            if !sl.pred_mode[size_id][matrix_id] {
                let delta = r.ue();
                if delta > (matrix_id / step) as u32 {
                    return Err(Error::InvalidValue {
                        element: "scaling list matrix reference",
                        value: i64::from(delta),
                    });
                }
                sl.ref_delta[size_id][matrix_id] = delta * step as u32;
                continue;
            }
            let coef_num = if size_id == 0 { 16 } else { 64 };
            let mut next_coef: i32 = 8;
            if size_id > 1 {
                let dc = r.se();
                if !(-7..=247).contains(&dc) {
                    return Err(Error::InvalidValue {
                        element: "scaling list DC coefficient",
                        value: i64::from(dc),
                    });
                }
                sl.dc_coef[size_id - 2][matrix_id] = dc + 8;
                next_coef = dc + 8;
            }
            for coef in sl.coeffs[size_id][matrix_id].iter_mut().take(coef_num) {
                let delta = r.se();
                if !(-128..=127).contains(&delta) {
                    return Err(Error::InvalidValue {
                        element: "scaling list delta coefficient",
                        value: i64::from(delta),
                    });
                }
                next_coef = (next_coef + delta + 256) % 256;
                *coef = next_coef;
            }
        }
    }
    r.err()?;
    Ok(sl)
}
