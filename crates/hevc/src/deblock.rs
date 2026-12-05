//! The deblocking filter of an intra picture (H.265 §8.7.2): each edge has
//! the boundary strength 2. Port of Go `deblock.go` (the serial path).

use crate::ctxinit::clip3;
use crate::decoder::SliceDecoder;
use crate::quant::chroma_qp_mapping;

const BETA_TABLE: [i32; 52] = [
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18,
    20, 22, 24, 26, 28, 30, 32, 34, 36, 38, 40, 42, 44, 46, 48, 50, 52, 54, 56, 58, 60, 62, 64,
];

const TC_TABLE: [i32; 54] = [
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 1, 1, 1, 1, 1, 2, 2, 2, 2, 3,
    3, 3, 3, 4, 4, 4, 5, 5, 6, 6, 7, 8, 9, 10, 11, 13, 14, 16, 18, 20, 22, 24,
];

impl<'a> SliceDecoder<'a> {
    pub fn deblock_picture(&mut self) {
        self.deblock_pass(true);
        self.deblock_pass(false);
    }

    fn deblock_pass(&mut self, vertical: bool) {
        let (w, h) = (self.sps.width, self.sps.height);
        for y in (0..h).step_by(4) {
            for x in (0..w).step_by(4) {
                let edge = if vertical {
                    x != 0 && x % 8 == 0 && self.vert_edge[self.idx4(x, y)]
                } else {
                    y != 0 && y % 8 == 0 && self.hor_edge[self.idx4(x, y)]
                };
                if !edge || !self.edge_filterable(x, y, vertical) {
                    continue;
                }
                self.filter_luma_segment(x, y, vertical);
                let chroma = if vertical {
                    x % 16 == 0 && y % 8 == 0
                } else {
                    y % 16 == 0 && x % 8 == 0
                };
                if chroma {
                    self.filter_chroma_segment(x, y, vertical);
                }
            }
        }
    }

    fn ctb_of(&self, x: i32, y: i32) -> usize {
        let s = self.sps;
        (y >> s.ctb_log2_size_y) as usize * s.pic_width_ctbs as usize
            + (x >> s.ctb_log2_size_y) as usize
    }

    /// The sample on the P side of an edge.
    fn p_side(x: i32, y: i32, vertical: bool) -> (i32, i32) {
        if vertical {
            (x - 1, y)
        } else {
            (x, y - 1)
        }
    }

    fn edge_filterable(&self, x: i32, y: i32, vertical: bool) -> bool {
        let ctb_q = self.ctb_of(x, y);
        if self.ctb_deblock_disabled[ctb_q] {
            return false;
        }
        let (px, py) = Self::p_side(x, y, vertical);
        let ctb_p = self.ctb_of(px, py);
        if ctb_p == ctb_q {
            return true;
        }
        if self.ctb_slice[ctb_p] != self.ctb_slice[ctb_q] && !self.ctb_lf_across_slice[ctb_q] {
            return false;
        }
        if self.tile_id(ctb_p) != self.tile_id(ctb_q) && !self.pps.loop_filter_across_tiles {
            return false;
        }
        !self.ctb_deblock_disabled[ctb_p]
    }

    fn deblock_qp(&self, x: i32, y: i32, vertical: bool) -> i32 {
        let (px, py) = Self::p_side(x, y, vertical);
        let qp_p = i32::from(self.qp_map[self.idx4(px, py)]);
        let qp_q = i32::from(self.qp_map[self.idx4(x, y)]);
        (qp_p + qp_q + 1) >> 1
    }

    fn no_filter_at(&self, x: i32, y: i32, vertical: bool, p_side: bool) -> bool {
        let (px, py) = if p_side {
            Self::p_side(x, y, vertical)
        } else {
            (x, y)
        };
        self.no_filter[self.idx4(px, py)]
    }

    fn filter_luma_segment(&mut self, x: i32, y: i32, vertical: bool) {
        let s = self.sps;
        let bd = s.bit_depth_luma;
        let max_val = (1 << bd) - 1;
        let stride = self.frame.y_stride as i32;
        let at = |i: i32, k: i32| -> usize {
            if vertical {
                ((y + k) * stride + x + i) as usize
            } else {
                ((y + i) * stride + x + k) as usize
            }
        };
        let qp_l = self.deblock_qp(x, y, vertical);
        let ctb = self.ctb_of(x, y);
        let (beta_off, tc_off) = (self.ctb_beta_off[ctb], self.ctb_tc_off[ctb]);
        let beta = BETA_TABLE[clip3(0, 51, qp_l + beta_off * 2) as usize] * (1 << (bd - 8));
        let tc = TC_TABLE[clip3(0, 53, qp_l + 2 + tc_off * 2) as usize] * (1 << (bd - 8));
        if beta == 0 && tc == 0 {
            return;
        }
        let no_p = self.no_filter_at(x, y, vertical, true);
        let no_q = self.no_filter_at(x, y, vertical, false);
        let plane = &mut self.frame.y;
        let get = |plane: &[u16], i: i32, k: i32| i32::from(plane[at(i, k)]);
        let dp0 = (get(plane, -3, 0) - 2 * get(plane, -2, 0) + get(plane, -1, 0)).abs();
        let dp3 = (get(plane, -3, 3) - 2 * get(plane, -2, 3) + get(plane, -1, 3)).abs();
        let dq0 = (get(plane, 2, 0) - 2 * get(plane, 1, 0) + get(plane, 0, 0)).abs();
        let dq3 = (get(plane, 2, 3) - 2 * get(plane, 1, 3) + get(plane, 0, 3)).abs();
        let (dpq0, dpq3) = (dp0 + dq0, dp3 + dq3);
        if dpq0 + dpq3 >= beta {
            return;
        }
        let strong = [(0, dpq0), (3, dpq3)].iter().all(|&(k, dpq)| {
            2 * dpq < beta >> 2
                && (get(plane, -4, k) - get(plane, -1, k)).abs()
                    + (get(plane, 0, k) - get(plane, 3, k)).abs()
                    < beta >> 3
                && (get(plane, -1, k) - get(plane, 0, k)).abs() < (5 * tc + 1) >> 1
        });
        let set = |plane: &mut [u16], i: i32, k: i32, v: i32| {
            plane[at(i, k)] = clip3(0, max_val, v) as u16;
        };
        for k in 0..4 {
            let [p0, p1, p2, p3] = [-1, -2, -3, -4].map(|i| get(plane, i, k));
            let [q0, q1, q2, q3] = [0, 1, 2, 3].map(|i| get(plane, i, k));
            if strong {
                if !no_p {
                    set(
                        plane,
                        -1,
                        k,
                        clip3(
                            p0 - 2 * tc,
                            p0 + 2 * tc,
                            (p2 + 2 * p1 + 2 * p0 + 2 * q0 + q1 + 4) >> 3,
                        ),
                    );
                    set(
                        plane,
                        -2,
                        k,
                        clip3(p1 - 2 * tc, p1 + 2 * tc, (p2 + p1 + p0 + q0 + 2) >> 2),
                    );
                    set(
                        plane,
                        -3,
                        k,
                        clip3(
                            p2 - 2 * tc,
                            p2 + 2 * tc,
                            (2 * p3 + 3 * p2 + p1 + p0 + q0 + 4) >> 3,
                        ),
                    );
                }
                if !no_q {
                    set(
                        plane,
                        0,
                        k,
                        clip3(
                            q0 - 2 * tc,
                            q0 + 2 * tc,
                            (p1 + 2 * p0 + 2 * q0 + 2 * q1 + q2 + 4) >> 3,
                        ),
                    );
                    set(
                        plane,
                        1,
                        k,
                        clip3(q1 - 2 * tc, q1 + 2 * tc, (p0 + q0 + q1 + q2 + 2) >> 2),
                    );
                    set(
                        plane,
                        2,
                        k,
                        clip3(
                            q2 - 2 * tc,
                            q2 + 2 * tc,
                            (p0 + q0 + q1 + 3 * q2 + 2 * q3 + 4) >> 3,
                        ),
                    );
                }
                continue;
            }
            let mut delta = (9 * (q0 - p0) - 3 * (q1 - p1) + 8) >> 4;
            if delta.abs() >= tc * 10 {
                continue;
            }
            delta = clip3(-tc, tc, delta);
            if !no_p {
                set(plane, -1, k, p0 + delta);
            }
            if !no_q {
                set(plane, 0, k, q0 - delta);
            }
            let side_thresh = (beta + (beta >> 1)) >> 3;
            if dp0 + dp3 < side_thresh && !no_p {
                let dp = clip3(
                    -(tc >> 1),
                    tc >> 1,
                    (((p2 + p0 + 1) >> 1) - p1 + delta) >> 1,
                );
                set(plane, -2, k, p1 + dp);
            }
            if dq0 + dq3 < side_thresh && !no_q {
                let dq = clip3(
                    -(tc >> 1),
                    tc >> 1,
                    (((q2 + q0 + 1) >> 1) - q1 - delta) >> 1,
                );
                set(plane, 1, k, q1 + dq);
            }
        }
    }

    fn filter_chroma_segment(&mut self, x: i32, y: i32, vertical: bool) {
        let s = self.sps;
        let bd = s.bit_depth_chroma;
        let max_val = (1 << bd) - 1;
        let (cx, cy) = (x / 2, y / 2);
        let qp_l = self.deblock_qp(x, y, vertical);
        let tc_off = self.ctb_tc_off[self.ctb_of(x, y)];
        let no_p = self.no_filter_at(x, y, vertical, true);
        let no_q = self.no_filter_at(x, y, vertical, false);
        let stride = self.frame.c_stride as i32;
        let at = |i: i32, k: i32| -> usize {
            if vertical {
                ((cy + k) * stride + cx + i) as usize
            } else {
                ((cy + i) * stride + cx + k) as usize
            }
        };
        for ci in 0..2 {
            let c_qp_off = if ci == 0 {
                self.pps.cb_qp_offset
            } else {
                self.pps.cr_qp_offset
            };
            let qpc = chroma_qp_mapping(clip3(0, 57, qp_l + c_qp_off));
            let tc = TC_TABLE[clip3(0, 53, qpc + 2 + tc_off * 2) as usize] * (1 << (bd - 8));
            if tc == 0 {
                continue;
            }
            let plane = if ci == 0 {
                &mut self.frame.cb
            } else {
                &mut self.frame.cr
            };
            for k in 0..4 {
                let p0 = i32::from(plane[at(-1, k)]);
                let p1 = i32::from(plane[at(-2, k)]);
                let q0 = i32::from(plane[at(0, k)]);
                let q1 = i32::from(plane[at(1, k)]);
                let delta = clip3(-tc, tc, (((q0 - p0) << 2) + p1 - q1 + 4) >> 3);
                if !no_p {
                    plane[at(-1, k)] = clip3(0, max_val, p0 + delta) as u16;
                }
                if !no_q {
                    plane[at(0, k)] = clip3(0, max_val, q0 - delta) as u16;
                }
            }
        }
    }
}
