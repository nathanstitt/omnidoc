//! Sample adaptive offset (H.265 §7.3.8.3, §8.7.3). Port of Go `sao.go`
//! (the serial path).

use crate::ctxinit::*;
use crate::decoder::SliceDecoder;

pub(crate) const SAO_OFF: u8 = 0;
pub(crate) const SAO_BAND: u8 = 1;
pub(crate) const SAO_EDGE: u8 = 2;

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct SaoCtbParams {
    pub type_idx: [u8; 3],
    pub offsets: [[i32; 4]; 3],
    pub band_pos: [u32; 3],
    pub eo_class: [u32; 3],
}

/// The neighbours of each edge offset class.
const EO_DELTA: [[[i32; 2]; 2]; 4] = [
    [[-1, 0], [1, 0]],
    [[0, -1], [0, 1]],
    [[-1, -1], [1, 1]],
    [[1, -1], [-1, 1]],
];

impl<'a> SliceDecoder<'a> {
    pub fn parse_sao(&mut self, ctb_addr: usize, col: usize, row: usize) {
        let s = self.sps;
        let pw = s.pic_width_ctbs as usize;
        let merge_ok = |d: &Self, other: usize| {
            d.tile_id(other) == d.tile_id(ctb_addr) && d.ctb_slice[other] == d.slice_id
        };
        if col > 0 && merge_ok(self, ctb_addr - 1) && self.bin(CTX_SAO_MERGE_FLAG) == 1 {
            self.ctb_sao[ctb_addr] = self.ctb_sao[ctb_addr - 1];
            return;
        }
        if row > 0 && merge_ok(self, ctb_addr - pw) && self.bin(CTX_SAO_MERGE_FLAG) == 1 {
            self.ctb_sao[ctb_addr] = self.ctb_sao[ctb_addr - pw];
            return;
        }
        let max_offset = (1i32 << (s.bit_depth_luma.min(10) - 5)) - 1;
        let mut p = self.ctb_sao[ctb_addr];
        for c_idx in 0..3 {
            if (c_idx == 0 && !self.hdr.sao_luma) || (c_idx > 0 && !self.hdr.sao_chroma) {
                continue;
            }
            p.type_idx[c_idx] = if c_idx == 2 {
                p.type_idx[1]
            } else if self.bin(CTX_SAO_TYPE_IDX) == 0 {
                SAO_OFF
            } else if self.cabac.decode_bypass() == 0 {
                SAO_BAND
            } else {
                SAO_EDGE
            };
            if p.type_idx[c_idx] == SAO_OFF {
                continue;
            }
            let mut abs = [0i32; 4];
            for a in &mut abs {
                while *a < max_offset && self.cabac.decode_bypass() == 1 {
                    *a += 1;
                }
            }
            if p.type_idx[c_idx] == SAO_BAND {
                for a in &mut abs {
                    if *a != 0 && self.cabac.decode_bypass() == 1 {
                        *a = -*a;
                    }
                }
                p.offsets[c_idx] = abs;
                p.band_pos[c_idx] = self.cabac.decode_bypass_bits(5);
                continue;
            }
            p.offsets[c_idx] = [abs[0], abs[1], -abs[2], -abs[3]];
            p.eo_class[c_idx] = if c_idx == 2 {
                p.eo_class[1]
            } else {
                self.cabac.decode_bypass_bits(2)
            };
        }
        self.ctb_sao[ctb_addr] = p;
    }

    /// Applies the offsets of each CTB, reading the samples before SAO.
    pub fn apply_sao(&mut self) {
        let s = self.sps;
        let src = (
            self.frame.y.clone(),
            self.frame.cb.clone(),
            self.frame.cr.clone(),
        );
        let pw = s.pic_width_ctbs as usize;
        for ctb in 0..s.pic_size_ctbs as usize {
            let p = self.ctb_sao[ctb];
            let (col, row) = ((ctb % pw) as i32, (ctb / pw) as i32);
            let (x0, y0) = (col << s.ctb_log2_size_y, row << s.ctb_log2_size_y);
            let w = s.ctb_size_y.min(s.width - x0);
            let h = s.ctb_size_y.min(s.height - y0);
            if p.type_idx[0] != SAO_OFF {
                self.sao_component(
                    0,
                    &src.0,
                    (x0, y0, w, h),
                    (s.width, s.height),
                    s.bit_depth_luma as u32,
                    &p,
                );
            }
            for ci in 1..=2 {
                if p.type_idx[ci] == SAO_OFF {
                    continue;
                }
                let plane_src = if ci == 1 { &src.1 } else { &src.2 };
                self.sao_component(
                    ci,
                    plane_src,
                    (x0 / 2, y0 / 2, (w + 1) / 2, (h + 1) / 2),
                    (s.width / 2, s.height / 2),
                    s.bit_depth_chroma as u32,
                    &p,
                );
            }
        }
    }

    fn sao_component(
        &mut self,
        c_idx: usize,
        src: &[u16],
        (x0, y0, w, h): (i32, i32, i32, i32),
        (plane_w, plane_h): (i32, i32),
        bd: u32,
        p: &SaoCtbParams,
    ) {
        let max_val = (1 << bd) - 1;
        let typ = p.type_idx[c_idx];
        let offsets = p.offsets[c_idx];
        let stride = if c_idx == 0 {
            self.frame.y_stride
        } else {
            self.frame.c_stride
        } as i32;
        let at = |x: i32, y: i32| (y * stride + x) as usize;
        let mut writes: Vec<(usize, u16)> = Vec::new();
        if typ == SAO_BAND {
            let shift = bd - 5;
            let mut table = [0i32; 32];
            for (i, off) in offsets.iter().enumerate() {
                table[(p.band_pos[c_idx] as usize + i) & 31] = *off;
            }
            for y in y0..y0 + h {
                for x in x0..x0 + w {
                    if self.sao_skip(x, y, plane_w) {
                        continue;
                    }
                    let v = i32::from(src[at(x, y)]);
                    let out = clip3(0, max_val, v + table[(v >> shift & 31) as usize]);
                    writes.push((at(x, y), out as u16));
                }
            }
        } else {
            let [da, db] = EO_DELTA[p.eo_class[c_idx] as usize];
            let sgn = |v: i32| v.signum();
            for y in y0..y0 + h {
                for x in x0..x0 + w {
                    let (ax, ay, bx, by) = (x + da[0], y + da[1], x + db[0], y + db[1]);
                    if ax < 0
                        || ay < 0
                        || bx < 0
                        || by < 0
                        || ax >= plane_w
                        || ay >= plane_h
                        || bx >= plane_w
                        || by >= plane_h
                    {
                        continue;
                    }
                    if self.sao_skip(x, y, plane_w)
                        || !self.sao_neighbor_usable(x, y, ax, ay, plane_w)
                        || !self.sao_neighbor_usable(x, y, bx, by, plane_w)
                    {
                        continue;
                    }
                    let c = i32::from(src[at(x, y)]);
                    let idx = 2
                        + sgn(c - i32::from(src[at(ax, ay)]))
                        + sgn(c - i32::from(src[at(bx, by)]));
                    let off = match idx {
                        0 => offsets[0],
                        1 => offsets[1],
                        3 => offsets[2],
                        4 => offsets[3],
                        _ => 0,
                    };
                    if off != 0 {
                        writes.push((at(x, y), clip3(0, max_val, c + off) as u16));
                    }
                }
            }
        }
        let (plane, _) = self.plane_mut(crate::decoder::Plane::of(c_idx));
        for (i, v) in writes {
            plane[i] = v;
        }
    }

    /// The neighbour is in the same CTB, or the loop filter may cross the
    /// tile and slice boundary between them.
    fn sao_neighbor_usable(&self, x: i32, y: i32, nx: i32, ny: i32, plane_w: i32) -> bool {
        let s = self.sps;
        let scale = if plane_w < s.width { 2 } else { 1 };
        let ctb_of = |x: i32, y: i32| {
            ((y * scale) >> s.ctb_log2_size_y) as usize * s.pic_width_ctbs as usize
                + ((x * scale) >> s.ctb_log2_size_y) as usize
        };
        let (ctb, nctb) = (ctb_of(x, y), ctb_of(nx, ny));
        if ctb == nctb {
            return true;
        }
        if self.tiles.tile_of[ctb] != self.tiles.tile_of[nctb] && !self.pps.loop_filter_across_tiles
        {
            return false;
        }
        !(self.ctb_slice[ctb] != self.ctb_slice[nctb] && !self.ctb_lf_across_slice[ctb])
    }

    fn sao_skip(&self, x: i32, y: i32, plane_w: i32) -> bool {
        let scale = if plane_w < self.sps.width { 2 } else { 1 };
        self.no_filter[self.idx4(x * scale, y * scale)]
    }
}
