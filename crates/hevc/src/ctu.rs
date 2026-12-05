//! The coding quadtree, coding units, PCM and the transform tree
//! (H.265 §7.3.8). Port of Go `ctu.go`.

use crate::ctxinit::*;
use crate::decoder::{invalid_stream, SliceDecoder};
use crate::Error;

const INTRA_PLANAR: u32 = 0;
const INTRA_DC: u32 = 1;
const INTRA_ANG_V: u32 = 26;
const INTRA_ANG_H: u32 = 10;

/// A block of the transform tree: its position, the position of its parent
/// (where the chroma of four 4x4 luma blocks goes), its size and its index
/// in the parent.
#[derive(Clone, Copy)]
struct TransformBlock {
    x0: i32,
    y0: i32,
    x_base: i32,
    y_base: i32,
    log2_size: i32,
    blk_idx: i32,
}

impl<'a> SliceDecoder<'a> {
    pub fn coding_quadtree(
        &mut self,
        x0: i32,
        y0: i32,
        log2_cb: i32,
        depth: i32,
    ) -> Result<(), Error> {
        let (s, p) = (self.sps, self.pps);
        let cb_size = 1 << log2_cb;
        let inside = x0 + cb_size <= s.width && y0 + cb_size <= s.height;
        let split = if inside && log2_cb > s.min_cb_log2_size_y {
            let mut ctx_inc = 0;
            if self.available_at(x0 - 1, y0) && self.ct_depth_4x4(x0 - 1, y0) > depth {
                ctx_inc += 1;
            }
            if self.available_at(x0, y0 - 1) && self.ct_depth_4x4(x0, y0 - 1) > depth {
                ctx_inc += 1;
            }
            self.bin(CTX_SPLIT_CU_FLAG + ctx_inc) == 1
        } else {
            log2_cb > s.min_cb_log2_size_y
        };
        // The diff_cu_qp_delta_depth was checked against the SPS.
        let qg_log2 = s.ctb_log2_size_y - p.diff_cu_qp_delta_depth as i32;
        if p.cu_qp_delta_enabled && log2_cb >= qg_log2 {
            let mask = !((1 << qg_log2) - 1);
            let (qg_x, qg_y) = (x0 & mask, y0 & mask);
            if qg_x != self.qg_x || qg_y != self.qg_y {
                (self.qg_x, self.qg_y) = (qg_x, qg_y);
                self.cu_qp_delta_coded = false;
                self.cu_qp_delta_val = 0;
                self.qp_y_prev = self.last_cu_qp_y;
            }
        }
        if split {
            let half = cb_size >> 1;
            for i in 0..4 {
                let x1 = x0 + half * (i & 1);
                let y1 = y0 + half * (i >> 1);
                if x1 >= s.width || y1 >= s.height {
                    continue;
                }
                self.coding_quadtree(x1, y1, log2_cb - 1, depth + 1)?;
            }
            return Ok(());
        }
        self.coding_unit(x0, y0, log2_cb, depth)
    }

    fn coding_unit(&mut self, x0: i32, y0: i32, log2_cb: i32, depth: i32) -> Result<(), Error> {
        let (s, p) = (self.sps, self.pps);
        let cb_size = 1 << log2_cb;
        self.mark_ct_depth(x0, y0, cb_size, depth);
        self.cu_bypass = p.transquant_bypass_enabled && self.bin(CTX_CU_TRANSQUANT_BYPASS) == 1;
        let part_nxn = log2_cb == s.min_cb_log2_size_y && self.bin(CTX_PART_MODE) == 0;
        if s.pcm_enabled
            && !part_nxn
            && log2_cb >= s.pcm_min_cb_log2
            && log2_cb <= s.pcm_max_cb_log2
            && self.cabac.decode_terminate() == 1
        {
            return self.decode_pcm(x0, y0, log2_cb);
        }
        let (n_pb, pb_size) = if part_nxn {
            (4, cb_size >> 1)
        } else {
            (1, cb_size)
        };
        let prev: Vec<bool> = (0..n_pb)
            .map(|_| self.bin(CTX_PREV_INTRA_LUMA_PRED) == 1)
            .collect();
        let mut modes = vec![0u32; n_pb];
        for i in 0..n_pb {
            let x_pb = x0 + pb_size * (i as i32 & 1);
            let y_pb = y0 + pb_size * (i as i32 >> 1);
            let cand = self.mpm_candidates(x_pb, y_pb);
            modes[i] = if prev[i] {
                let idx = if self.cabac.decode_bypass() == 1 {
                    1 + self.cabac.decode_bypass() as usize
                } else {
                    0
                };
                cand[idx]
            } else {
                let mut rem = self.cabac.decode_bypass_bits(5);
                let mut c = cand;
                c.sort_unstable();
                for cm in c {
                    if rem >= cm {
                        rem += 1;
                    }
                }
                rem
            };
            self.mark_intra_mode(x_pb, y_pb, pb_size, modes[i]);
        }
        let luma_for_chroma = modes[0];
        self.pu_modes = modes;
        self.pu_size = pb_size;
        self.chroma_mode = if self.bin(CTX_INTRA_CHROMA_PRED) == 0 {
            luma_for_chroma
        } else {
            const TABLE: [u32; 4] = [INTRA_PLANAR, INTRA_ANG_V, INTRA_ANG_H, INTRA_DC];
            let m = TABLE[self.cabac.decode_bypass_bits(2) as usize];
            if m == luma_for_chroma {
                34
            } else {
                m
            }
        };
        let max_depth = s
            .max_transform_hierarchy_depth_intra
            .saturating_add(i32::from(part_nxn));
        (self.cu_x, self.cu_y, self.cu_log2) = (x0, y0, log2_cb);
        let root = TransformBlock {
            x0,
            y0,
            x_base: x0,
            y_base: y0,
            log2_size: log2_cb,
            blk_idx: 0,
        };
        self.transform_tree(root, 0, max_depth, true, true)
    }

    /// The three most probable modes (§8.4.2).
    fn mpm_candidates(&self, x_pb: i32, y_pb: i32) -> [u32; 3] {
        let ctb_shift = self.sps.ctb_log2_size_y;
        let mut cand_a = INTRA_DC;
        if self.mode_available_at(x_pb - 1, y_pb) {
            cand_a = self.intra_mode_4x4(x_pb - 1, y_pb);
        }
        let mut cand_b = INTRA_DC;
        if self.mode_available_at(x_pb, y_pb - 1) && (y_pb - 1) >> ctb_shift == y_pb >> ctb_shift {
            cand_b = self.intra_mode_4x4(x_pb, y_pb - 1);
        }
        if cand_a == cand_b {
            if cand_a < 2 {
                return [INTRA_PLANAR, INTRA_DC, INTRA_ANG_V];
            }
            return [cand_a, 2 + (cand_a + 29) % 32, 2 + (cand_a - 2 + 1) % 32];
        }
        let third = if cand_a != INTRA_PLANAR && cand_b != INTRA_PLANAR {
            INTRA_PLANAR
        } else if cand_a != INTRA_DC && cand_b != INTRA_DC {
            INTRA_DC
        } else {
            INTRA_ANG_V
        };
        [cand_a, cand_b, third]
    }

    /// The samples of a PCM coding unit, read as raw bits.
    fn decode_pcm(&mut self, x0: i32, y0: i32, log2_cb: i32) -> Result<(), Error> {
        let s = self.sps;
        while !self.cabac.r.byte_aligned() {
            if self.cabac.r.u(1) != 0 {
                return Err(invalid_stream("PCM alignment"));
            }
        }
        let size = 1usize << log2_cb;
        let shift_y = s.bit_depth_luma - s.pcm_bit_depth_luma;
        let (ys, cs) = (self.frame.y_stride, self.frame.c_stride);
        let (x0u, y0u) = (x0 as usize, y0 as usize);
        for y in 0..size {
            for x in 0..size {
                let v = self.cabac.r.u(s.pcm_bit_depth_luma as usize) << shift_y;
                self.frame.y[(y0u + y) * ys + x0u + x] = v as u16;
            }
        }
        let shift_c = s.bit_depth_chroma - s.pcm_bit_depth_chroma;
        let half = size >> 1;
        for plane in 0..2 {
            for y in 0..half {
                for x in 0..half {
                    let v = self.cabac.r.u(s.pcm_bit_depth_chroma as usize) << shift_c;
                    let i = (y0u / 2 + y) * cs + x0u / 2 + x;
                    if plane == 0 {
                        self.frame.cb[i] = v as u16;
                    } else {
                        self.frame.cr[i] = v as u16;
                    }
                }
            }
        }
        self.cabac.r.err()?;
        let size = size as i32;
        self.mark_intra_mode(x0, y0, size, INTRA_DC);
        self.mark_decoded(x0, y0, size, size);
        let qp = self.derive_qp_y();
        self.set_cu_qp(x0, y0, size, qp);
        self.mark_edges(x0, y0, size);
        if s.pcm_loop_filter_disable {
            self.mark_no_filter(x0, y0, size);
        }
        self.cabac.restart()
    }

    /// The left and top edges of a block on the 8x8 grid.
    fn mark_edges(&mut self, x0: i32, y0: i32, n: i32) {
        let (w, h) = (self.sps.width, self.sps.height);
        if x0 % 8 == 0 && x0 > 0 {
            let mut yy = y0;
            while yy < y0 + n && yy < h {
                let i = self.idx4(x0, yy);
                self.vert_edge[i] = true;
                yy += 4;
            }
        }
        if y0 % 8 == 0 && y0 > 0 {
            let mut xx = x0;
            while xx < x0 + n && xx < w {
                let i = self.idx4(xx, y0);
                self.hor_edge[i] = true;
                xx += 4;
            }
        }
    }

    fn transform_tree(
        &mut self,
        blk: TransformBlock,
        depth: i32,
        max_depth: i32,
        parent_cbf_cb: bool,
        parent_cbf_cr: bool,
    ) -> Result<(), Error> {
        let TransformBlock {
            x0, y0, log2_size, ..
        } = blk;
        let s = self.sps;
        let intra_split_here = self.pu_size < 1 << self.cu_log2 && depth == 0;
        let split = if log2_size > s.max_tb_log2_size || intra_split_here {
            true
        } else if log2_size == s.min_tb_log2_size || depth >= max_depth {
            false
        } else {
            self.bin(CTX_SPLIT_TRANSFORM + (5 - log2_size) as usize) == 1
        };
        let (mut cbf_cb, mut cbf_cr) = (parent_cbf_cb, parent_cbf_cr);
        if log2_size > 2 {
            cbf_cb =
                (depth == 0 || parent_cbf_cb) && self.bin(CTX_CBF_CHROMA + depth as usize) == 1;
            cbf_cr =
                (depth == 0 || parent_cbf_cr) && self.bin(CTX_CBF_CHROMA + depth as usize) == 1;
        }
        if split {
            let half = 1 << (log2_size - 1);
            for i in 0..4 {
                let x1 = x0 + half * (i & 1);
                let y1 = y0 + half * (i >> 1);
                let child = TransformBlock {
                    x0: x1,
                    y0: y1,
                    x_base: x0,
                    y_base: y0,
                    log2_size: log2_size - 1,
                    blk_idx: i,
                };
                self.transform_tree(child, depth + 1, max_depth, cbf_cb, cbf_cr)?;
            }
            return Ok(());
        }
        let cbf_luma = self.bin(CTX_CBF_LUMA + usize::from(depth == 0)) == 1;
        self.transform_unit(blk, cbf_luma, cbf_cb, cbf_cr)
    }

    fn transform_unit(
        &mut self,
        blk: TransformBlock,
        cbf_luma: bool,
        cbf_cb: bool,
        cbf_cr: bool,
    ) -> Result<(), Error> {
        let TransformBlock {
            x0,
            y0,
            x_base,
            y_base,
            log2_size,
            blk_idx,
        } = blk;
        let p = self.pps;
        let chroma_here = log2_size > 2;
        let chroma_last = log2_size == 2 && blk_idx == 3;
        if (cbf_luma || cbf_cb || cbf_cr) && p.cu_qp_delta_enabled && !self.cu_qp_delta_coded {
            self.cu_qp_delta_coded = true;
            if self.bin(CTX_CU_QP_DELTA_ABS) == 1 {
                let mut prefix = 1;
                while prefix < 5 && self.bin(CTX_CU_QP_DELTA_ABS + 1) == 1 {
                    prefix += 1;
                }
                let mut val: i32 = prefix;
                if prefix == 5 {
                    let mut k = 0;
                    while self.cabac.decode_bypass() == 1 {
                        k += 1;
                        if k > 30 {
                            return Err(invalid_stream("cu_qp_delta"));
                        }
                    }
                    val =
                        (5i32 + (1 << k) - 1).wrapping_add(self.cabac.decode_bypass_bits(k) as i32);
                }
                if self.cabac.decode_bypass() == 1 {
                    val = val.wrapping_neg();
                }
                let qp_bd_offset_y = 6 * (self.sps.bit_depth_luma - 8);
                if val < -(26 + qp_bd_offset_y / 2) || val > 25 + qp_bd_offset_y / 2 {
                    return Err(invalid_stream("cu_qp_delta value"));
                }
                self.cu_qp_delta_val = val;
            }
        }
        let n = 1 << log2_size;
        self.mark_edges(x0, y0, n);
        if self.cu_bypass {
            self.mark_no_filter(x0, y0, n);
        }
        let qp_y = self.derive_qp_y();
        let (cu_x, cu_y, cu_size) = (self.cu_x, self.cu_y, 1 << self.cu_log2);
        self.set_cu_qp(cu_x, cu_y, cu_size, qp_y);
        let luma_mode = self.pu_mode_at(x0, y0);
        if cbf_luma {
            self.reconstruct_block(x0, y0, log2_size, luma_mode, qp_y)?;
        } else {
            self.predict_only(x0, y0, log2_size, 0, luma_mode);
        }
        self.mark_decoded(x0, y0, n, n);
        if chroma_here {
            self.reconstruct_chroma(x0, y0, log2_size - 1, cbf_cb, cbf_cr, qp_y)?;
        } else if chroma_last {
            self.reconstruct_chroma(x_base, y_base, log2_size, cbf_cb, cbf_cr, qp_y)?;
        }
        Ok(())
    }
}
