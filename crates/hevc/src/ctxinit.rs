//! The context variables of an intra slice and their initial values
//! (H.265 §9.3.2.2). Port of Go `ctxinit.go`.

use crate::cabac::CtxModel;

pub(crate) const CTX_SAO_MERGE_FLAG: usize = 0;
pub(crate) const CTX_SAO_TYPE_IDX: usize = CTX_SAO_MERGE_FLAG + 1;
pub(crate) const CTX_SPLIT_CU_FLAG: usize = CTX_SAO_TYPE_IDX + 1;
pub(crate) const CTX_CU_TRANSQUANT_BYPASS: usize = CTX_SPLIT_CU_FLAG + 3;
pub(crate) const CTX_PART_MODE: usize = CTX_CU_TRANSQUANT_BYPASS + 1;
pub(crate) const CTX_PREV_INTRA_LUMA_PRED: usize = CTX_PART_MODE + 1;
pub(crate) const CTX_INTRA_CHROMA_PRED: usize = CTX_PREV_INTRA_LUMA_PRED + 1;
pub(crate) const CTX_SPLIT_TRANSFORM: usize = CTX_INTRA_CHROMA_PRED + 1;
pub(crate) const CTX_CBF_LUMA: usize = CTX_SPLIT_TRANSFORM + 3;
pub(crate) const CTX_CBF_CHROMA: usize = CTX_CBF_LUMA + 2;
pub(crate) const CTX_CU_QP_DELTA_ABS: usize = CTX_CBF_CHROMA + 4;
pub(crate) const CTX_TRANSFORM_SKIP_LUMA: usize = CTX_CU_QP_DELTA_ABS + 2;
pub(crate) const CTX_TRANSFORM_SKIP_CHROMA: usize = CTX_TRANSFORM_SKIP_LUMA + 1;
pub(crate) const CTX_LAST_SIG_X_PREFIX: usize = CTX_TRANSFORM_SKIP_CHROMA + 1;
pub(crate) const CTX_LAST_SIG_Y_PREFIX: usize = CTX_LAST_SIG_X_PREFIX + 18;
pub(crate) const CTX_CODED_SUB_BLOCK: usize = CTX_LAST_SIG_Y_PREFIX + 18;
pub(crate) const CTX_SIG_COEFF_FLAG: usize = CTX_CODED_SUB_BLOCK + 4;
pub(crate) const CTX_COEFF_ABS_GT1: usize = CTX_SIG_COEFF_FLAG + 42;
pub(crate) const CTX_COEFF_ABS_GT2: usize = CTX_COEFF_ABS_GT1 + 24;
pub(crate) const NUM_CTX_MODELS: usize = CTX_COEFF_ABS_GT2 + 6;

const fn ctx_init_values() -> [u8; NUM_CTX_MODELS] {
    let mut v = [0u8; NUM_CTX_MODELS];
    const LAST: [u8; 18] = [
        110, 110, 124, 125, 140, 153, 125, 127, 140, 109, 111, 143, 127, 111, 79, 108, 123, 63,
    ];
    const SIG: [u8; 42] = [
        111, 111, 125, 110, 110, 94, 124, 108, 124, 107, 125, 141, 179, 153, 125, 107, 125, 141,
        179, 153, 125, 107, 125, 141, 179, 153, 125, 140, 139, 182, 182, 152, 136, 152, 136, 153,
        136, 139, 111, 136, 139, 111,
    ];
    const GT1: [u8; 24] = [
        140, 92, 137, 138, 140, 152, 138, 139, 153, 74, 149, 92, 139, 107, 122, 152, 140, 179, 166,
        182, 140, 227, 122, 197,
    ];
    v[CTX_SAO_MERGE_FLAG] = 153;
    v[CTX_SAO_TYPE_IDX] = 200;
    v[CTX_SPLIT_CU_FLAG] = 139;
    v[CTX_SPLIT_CU_FLAG + 1] = 141;
    v[CTX_SPLIT_CU_FLAG + 2] = 157;
    v[CTX_CU_TRANSQUANT_BYPASS] = 154;
    v[CTX_PART_MODE] = 184;
    v[CTX_PREV_INTRA_LUMA_PRED] = 184;
    v[CTX_INTRA_CHROMA_PRED] = 63;
    v[CTX_SPLIT_TRANSFORM] = 153;
    v[CTX_SPLIT_TRANSFORM + 1] = 138;
    v[CTX_SPLIT_TRANSFORM + 2] = 138;
    v[CTX_CBF_LUMA] = 111;
    v[CTX_CBF_LUMA + 1] = 141;
    v[CTX_CBF_CHROMA] = 94;
    v[CTX_CBF_CHROMA + 1] = 138;
    v[CTX_CBF_CHROMA + 2] = 182;
    v[CTX_CBF_CHROMA + 3] = 154;
    v[CTX_CU_QP_DELTA_ABS] = 154;
    v[CTX_CU_QP_DELTA_ABS + 1] = 154;
    v[CTX_TRANSFORM_SKIP_LUMA] = 139;
    v[CTX_TRANSFORM_SKIP_CHROMA] = 139;
    let mut i = 0;
    while i < 18 {
        v[CTX_LAST_SIG_X_PREFIX + i] = LAST[i];
        v[CTX_LAST_SIG_Y_PREFIX + i] = LAST[i];
        i += 1;
    }
    v[CTX_CODED_SUB_BLOCK] = 91;
    v[CTX_CODED_SUB_BLOCK + 1] = 171;
    v[CTX_CODED_SUB_BLOCK + 2] = 134;
    v[CTX_CODED_SUB_BLOCK + 3] = 141;
    let mut i = 0;
    while i < 42 {
        v[CTX_SIG_COEFF_FLAG + i] = SIG[i];
        i += 1;
    }
    let mut i = 0;
    while i < 24 {
        v[CTX_COEFF_ABS_GT1 + i] = GT1[i];
        i += 1;
    }
    v[CTX_COEFF_ABS_GT2] = 138;
    v[CTX_COEFF_ABS_GT2 + 1] = 153;
    v[CTX_COEFF_ABS_GT2 + 2] = 136;
    v[CTX_COEFF_ABS_GT2 + 3] = 167;
    v[CTX_COEFF_ABS_GT2 + 4] = 152;
    v[CTX_COEFF_ABS_GT2 + 5] = 152;
    v
}

const CTX_INIT_VALUES: [u8; NUM_CTX_MODELS] = ctx_init_values();

pub(crate) fn clip3(lo: i32, hi: i32, x: i32) -> i32 {
    if x < lo {
        lo
    } else if x > hi {
        hi
    } else {
        x
    }
}

fn init_ctx_model(init_value: u8, qp: i32) -> CtxModel {
    let slope = i32::from(init_value >> 4) * 5 - 45;
    let offset = (i32::from(init_value & 15) << 3) - 16;
    let pre = clip3(1, 126, ((slope * clip3(0, 51, qp)) >> 4) + offset);
    if pre <= 63 {
        CtxModel {
            state: (63 - pre) as u8,
            mps: 0,
        }
    } else {
        CtxModel {
            state: (pre - 64) as u8,
            mps: 1,
        }
    }
}

/// The contexts at the start of a slice with this QP.
pub(crate) fn new_ctx_models(slice_qp: i32) -> Vec<CtxModel> {
    CTX_INIT_VALUES
        .iter()
        .map(|&iv| init_ctx_model(iv, slice_qp))
        .collect()
}
