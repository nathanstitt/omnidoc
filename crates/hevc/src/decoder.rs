//! The decoder of the slice segments of one picture. It decodes the
//! substreams in order, on one thread.

use crate::bits::BitReader;
use crate::cabac::{Cabac, CtxModel};
use crate::ctxinit::{clip3, new_ctx_models};
use crate::frame::Frame;
use crate::intrapred::{filter_ref_samples, gather_ref_samples, predict_intra};
use crate::itransform::{inverse_transform, rescale_transform_skip};
use crate::nal::{escaped_to_rbsp, rbsp_to_escaped};
use crate::pps::Pps;
use crate::quant::{chroma_qp_mapping, dequant, materialize_scaling_lists, ScalingMatrices};
use crate::sao::SaoCtbParams;
use crate::sliceheader::SliceHeader;
use crate::sps::Sps;
use crate::tiles::{build_tile_info, TileInfo};
use crate::Error;

/// A malformed part of the slice data.
pub(crate) fn invalid_stream(what: &'static str) -> Error {
    Error::Malformed(what)
}

/// A colour component.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Plane {
    Y,
    Cb,
    Cr,
}

impl Plane {
    pub(crate) fn of(c_idx: usize) -> Plane {
        match c_idx {
            0 => Plane::Y,
            1 => Plane::Cb,
            _ => Plane::Cr,
        }
    }
}

/// A block of one colour component that is predicted with an intra mode:
/// its position and size in the samples of its plane.
#[derive(Clone, Copy)]
struct PredictedBlock {
    x: i32,
    y: i32,
    log2_size: i32,
    c_idx: usize,
    mode: u32,
}

pub(crate) struct SliceDecoder<'a> {
    pub sps: &'a Sps,
    pub pps: &'a Pps,
    pub hdr: SliceHeader,
    pub frame: Frame,
    pub cabac: Cabac<'a>,
    pub ctx: Vec<CtxModel>,
    pub width4: usize,
    /// For each 4x4 block: reconstructed (the samples are available).
    pub decoded: Vec<bool>,
    /// IntraPredModeY of each 4x4 block, for the most probable modes.
    pub intra_modes: Vec<u8>,
    pub mode_set: Vec<bool>,
    /// The coding quadtree depth, for the context of split_cu_flag.
    pub ct_depths: Vec<u8>,
    /// QpY of each 4x4 block, for QP prediction and deblocking.
    pub qp_map: Vec<i8>,
    /// The slice of each CTB; -1 before it is decoded.
    pub ctb_slice: Vec<i32>,
    pub tiles: TileInfo,
    /// The transform and coding unit edges on the 8x8 grid, by 4x4 block.
    pub vert_edge: Vec<bool>,
    pub hor_edge: Vec<bool>,
    /// PCM samples with the loop filter disabled, and bypass samples.
    pub no_filter: Vec<bool>,
    pub ctb_sao: Vec<SaoCtbParams>,
    pub ctb_deblock_disabled: Vec<bool>,
    pub ctb_beta_off: Vec<i32>,
    pub ctb_tc_off: Vec<i32>,
    pub ctb_lf_across_slice: Vec<bool>,
    /// `None`: flat scaling.
    pub scaling: Option<ScalingMatrices>,
    pub cu_x: i32,
    pub cu_y: i32,
    pub cu_log2: i32,
    pub cu_bypass: bool,
    pub pu_modes: Vec<u32>,
    pub pu_size: i32,
    pub chroma_mode: u32,
    pub qg_x: i32,
    pub qg_y: i32,
    pub cu_qp_delta_coded: bool,
    pub cu_qp_delta_val: i32,
    pub qp_y_prev: i32,
    pub last_cu_qp_y: i32,
    pub slice_qp: i32,
    /// The contexts after the second CTB of the row above (WPP).
    pub wpp_saved: Option<Vec<CtxModel>>,
    pub slice_id: i32,
    pub cur_tile: usize,
    pub cur_ctb_addr: usize,
}

impl<'a> SliceDecoder<'a> {
    pub(crate) fn new(s: &'a Sps, p: &'a Pps) -> SliceDecoder<'a> {
        let width4 = (s.width as usize).div_ceil(4);
        let n4 = width4 * (s.height as usize).div_ceil(4);
        let ctbs = s.pic_size_ctbs as usize;
        let scaling = if s.scaling_list_enabled {
            let sl = if p.scaling_list_present {
                p.scaling_list.as_deref()
            } else {
                s.scaling_list.as_deref()
            };
            // A reference chain that does not resolve gives flat scaling.
            materialize_scaling_lists(sl).ok()
        } else {
            None
        };
        SliceDecoder {
            sps: s,
            pps: p,
            hdr: SliceHeader::default(),
            frame: Frame::new(s),
            cabac: Cabac::empty(),
            ctx: Vec::new(),
            width4,
            decoded: vec![false; n4],
            intra_modes: vec![0; n4],
            mode_set: vec![false; n4],
            ct_depths: vec![0; n4],
            qp_map: vec![0; n4],
            ctb_slice: vec![-1; ctbs],
            tiles: build_tile_info(s, p),
            vert_edge: vec![false; n4],
            hor_edge: vec![false; n4],
            no_filter: vec![false; n4],
            ctb_sao: vec![SaoCtbParams::default(); ctbs],
            ctb_deblock_disabled: vec![false; ctbs],
            ctb_beta_off: vec![0; ctbs],
            ctb_tc_off: vec![0; ctbs],
            ctb_lf_across_slice: vec![false; ctbs],
            scaling,
            cu_x: 0,
            cu_y: 0,
            cu_log2: 0,
            cu_bypass: false,
            pu_modes: Vec::new(),
            pu_size: 0,
            chroma_mode: 0,
            qg_x: -1,
            qg_y: -1,
            cu_qp_delta_coded: false,
            cu_qp_delta_val: 0,
            qp_y_prev: 0,
            last_cu_qp_y: 0,
            slice_qp: 0,
            wpp_saved: None,
            slice_id: 0,
            cur_tile: 0,
            cur_ctb_addr: 0,
        }
    }

    /// A bin with the context `ctx_idx`.
    pub(crate) fn bin(&mut self, ctx_idx: usize) -> u32 {
        self.cabac.decode_bin(&mut self.ctx, ctx_idx)
    }

    pub(crate) fn tile_id(&self, ctb_rs: usize) -> usize {
        self.tiles.tile_of[ctb_rs]
    }

    /// Starts the CABAC decoder on a substream.
    fn start_substream(&mut self, data: &'a [u8], context: &'static str) -> Result<(), Error> {
        self.cabac = Cabac::new(BitReader::new(data, context))?;
        Ok(())
    }

    pub(crate) fn decode_slice_segment(
        &mut self,
        hdr: SliceHeader,
        rbsp: &'a [u8],
        removed: &[usize],
    ) -> Result<(), Error> {
        let (s, p) = (self.sps, self.pps);
        if !hdr.dependent {
            self.slice_id += 1;
            self.slice_qp = hdr.slice_qp;
            self.qp_y_prev = hdr.slice_qp;
            self.last_cu_qp_y = hdr.slice_qp;
            self.wpp_saved = None;
        }
        // The substreams: the slice data divided at the entry points (the
        // offsets count the emulation prevention bytes).
        let mut bounds = vec![hdr.data_offset];
        let mut off = rbsp_to_escaped(hdr.data_offset, removed);
        for &size in &hdr.entry_point_offsets {
            off += size as usize;
            let b = escaped_to_rbsp(off, removed);
            if b > rbsp.len() {
                return Err(invalid_stream("entry point offsets"));
            }
            bounds.push(b);
        }
        bounds.push(rbsp.len());
        // A bound before the one before it gives an empty substream, and the
        // reader of that substream fails.
        let substream = |k: usize| -> &'a [u8] {
            match (bounds.get(k), bounds.get(k + 1)) {
                (Some(&a), Some(&b)) if a <= b => &rbsp[a..b],
                _ => &[],
            }
        };
        if !hdr.dependent {
            self.ctx = new_ctx_models(hdr.slice_qp);
        } else if self.ctx.is_empty() {
            return Err(invalid_stream(
                "dependent slice segment without predecessor",
            ));
        }
        if p.entropy_coding_sync && p.tiles_enabled {
            return Err(invalid_stream("WPP combined with tiles"));
        }
        let pw = s.pic_width_ctbs as usize;
        let segment = hdr.segment_address;
        let mut ctb_ts = self.tiles.rs_to_ts[segment];
        let first_row = segment / pw;
        let mut sub = 0;
        self.hdr = hdr;
        self.start_substream(substream(sub), "slice data")?;
        loop {
            let ctb_addr = self.tiles.ts_to_rs[ctb_ts];
            let (col, row) = (ctb_addr % pw, ctb_addr / pw);
            if row >= s.pic_height_ctbs as usize {
                return Err(invalid_stream("CTU address beyond picture"));
            }
            if p.tiles_enabled
                && ctb_ts > self.tiles.rs_to_ts[segment]
                && self.tile_id(ctb_addr) != self.tile_id(self.tiles.ts_to_rs[ctb_ts - 1])
            {
                sub += 1;
                let data = substream(sub);
                if sub + 1 >= bounds.len() {
                    return Err(invalid_stream("missing tile substream"));
                }
                self.start_substream(data, "tile substream")?;
                self.ctx = new_ctx_models(self.slice_qp);
                self.qp_y_prev = self.slice_qp;
                self.last_cu_qp_y = self.slice_qp;
            }
            if p.entropy_coding_sync && col == 0 && ctb_addr != segment {
                sub += 1;
                let data = substream(sub);
                if sub + 1 >= bounds.len() {
                    return Err(invalid_stream("missing WPP substream"));
                }
                self.start_substream(data, "WPP substream")?;
                self.ctx = match &self.wpp_saved {
                    Some(saved) if pw > 1 && row > first_row => saved.clone(),
                    _ => new_ctx_models(self.slice_qp),
                };
                self.qp_y_prev = self.slice_qp;
                self.last_cu_qp_y = self.slice_qp;
            }
            self.ctb_slice[ctb_addr] = self.slice_id;
            self.cur_tile = self.tile_id(ctb_addr);
            self.cur_ctb_addr = ctb_addr;
            self.ctb_deblock_disabled[ctb_addr] = self.hdr.deblock_disabled;
            self.ctb_beta_off[ctb_addr] = self.hdr.beta_offset_div2;
            self.ctb_tc_off[ctb_addr] = self.hdr.tc_offset_div2;
            self.ctb_lf_across_slice[ctb_addr] = self.hdr.loop_filter_across_slices;
            if s.sao_enabled && (self.hdr.sao_luma || self.hdr.sao_chroma) {
                self.parse_sao(ctb_addr, col, row);
            }
            let (x0, y0) = (
                (col as i32) << s.ctb_log2_size_y,
                (row as i32) << s.ctb_log2_size_y,
            );
            self.qg_x = -1;
            self.qg_y = -1;
            self.coding_quadtree(x0, y0, s.ctb_log2_size_y, 0)?;
            if p.entropy_coding_sync && col == 1 {
                self.wpp_saved = Some(self.ctx.clone());
            }
            let end = self.cabac.decode_terminate();
            if self.cabac.failed() {
                return Err(invalid_stream("slice data"));
            }
            if end == 1 {
                return Ok(());
            }
            if ctb_ts == s.pic_size_ctbs as usize - 1 {
                return Err(invalid_stream("missing end_of_slice flag"));
            }
            if p.entropy_coding_sync && col == pw - 1 && self.cabac.decode_terminate() != 1 {
                return Err(invalid_stream("end of WPP substream"));
            }
            if p.tiles_enabled
                && self.tile_id(ctb_addr) != self.tile_id(self.tiles.ts_to_rs[ctb_ts + 1])
                && self.cabac.decode_terminate() != 1
            {
                return Err(invalid_stream("end of tile substream"));
            }
            ctb_ts += 1;
        }
    }

    /// Each CTB of the picture is decoded.
    pub(crate) fn complete(&self) -> bool {
        self.ctb_slice.iter().all(|&s| s >= 0)
    }

    pub(crate) fn idx4(&self, x: i32, y: i32) -> usize {
        (y >> 2) as usize * self.width4 + (x >> 2) as usize
    }

    fn inside(&self, x: i32, y: i32) -> bool {
        x >= 0 && y >= 0 && x < self.sps.width && y < self.sps.height
    }

    fn ctb_at(&self, x: i32, y: i32) -> usize {
        let s = self.sps;
        (y >> s.ctb_log2_size_y) as usize * s.pic_width_ctbs as usize
            + (x >> s.ctb_log2_size_y) as usize
    }

    /// A sample of the current slice and tile that is reconstructed
    /// (§6.4.1).
    pub(crate) fn available_at(&self, x: i32, y: i32) -> bool {
        self.in_current_region(x, y) && self.decoded[self.idx4(x, y)]
    }

    fn in_current_region(&self, x: i32, y: i32) -> bool {
        if !self.inside(x, y) {
            return false;
        }
        let ctb = self.ctb_at(x, y);
        ctb <= self.cur_ctb_addr
            && self.tile_id(ctb) == self.cur_tile
            && self.ctb_slice[ctb] == self.slice_id
    }

    /// Sets a flag for each 4x4 block of the square or rectangle in the
    /// picture.
    fn mark(&mut self, x: i32, y: i32, w: i32, h: i32, mut set: impl FnMut(&mut Self, usize)) {
        let (pw, ph) = (self.sps.width, self.sps.height);
        let mut yy = y;
        while yy < y + h {
            let mut xx = x;
            while xx < x + w {
                if xx < pw && yy < ph {
                    let i = self.idx4(xx, yy);
                    set(self, i);
                }
                xx += 4;
            }
            yy += 4;
        }
    }

    pub(crate) fn mark_no_filter(&mut self, x: i32, y: i32, size: i32) {
        self.mark(x, y, size, size, |d, i| d.no_filter[i] = true);
    }

    pub(crate) fn mark_decoded(&mut self, x: i32, y: i32, w: i32, h: i32) {
        self.mark(x, y, w, h, |d, i| d.decoded[i] = true);
    }

    pub(crate) fn mark_intra_mode(&mut self, x: i32, y: i32, size: i32, mode: u32) {
        self.mark(x, y, size, size, |d, i| {
            d.intra_modes[i] = mode as u8;
            d.mode_set[i] = true;
        });
    }

    pub(crate) fn mode_available_at(&self, x: i32, y: i32) -> bool {
        self.in_current_region(x, y) && self.mode_set[self.idx4(x, y)]
    }

    pub(crate) fn intra_mode_4x4(&self, x: i32, y: i32) -> u32 {
        u32::from(self.intra_modes[self.idx4(x, y)])
    }

    pub(crate) fn mark_ct_depth(&mut self, x: i32, y: i32, size: i32, depth: i32) {
        self.mark(x, y, size, size, |d, i| d.ct_depths[i] = depth as u8);
    }

    pub(crate) fn ct_depth_4x4(&self, x: i32, y: i32) -> i32 {
        i32::from(self.ct_depths[self.idx4(x, y)])
    }

    /// The luma mode of the prediction block at (x, y) of the current CU.
    pub(crate) fn pu_mode_at(&self, x: i32, y: i32) -> u32 {
        if self.pu_modes.len() == 1 {
            return self.pu_modes[0];
        }
        let mut i = 0;
        if x - self.cu_x >= self.pu_size {
            i |= 1;
        }
        if y - self.cu_y >= self.pu_size {
            i |= 2;
        }
        self.pu_modes[i]
    }

    /// qPY_PRED (§8.6.1).
    fn predict_qp(&self) -> i32 {
        let shift = self.sps.ctb_log2_size_y;
        let (qg_x, qg_y) = (self.qg_x, self.qg_y);
        let same_ctb = |x: i32, y: i32| x >> shift == qg_x >> shift && y >> shift == qg_y >> shift;
        let mut qp_a = self.qp_y_prev;
        if qg_x > 0 && self.available_at(qg_x - 1, qg_y) && same_ctb(qg_x - 1, qg_y) {
            qp_a = i32::from(self.qp_map[self.idx4(qg_x - 1, qg_y)]);
        }
        let mut qp_b = self.qp_y_prev;
        if qg_y > 0 && self.available_at(qg_x, qg_y - 1) && same_ctb(qg_x, qg_y - 1) {
            qp_b = i32::from(self.qp_map[self.idx4(qg_x, qg_y - 1)]);
        }
        (qp_a + qp_b + 1) >> 1
    }

    /// QpY of the current coding unit.
    pub(crate) fn derive_qp_y(&self) -> i32 {
        if !self.pps.cu_qp_delta_enabled {
            return self.slice_qp;
        }
        let qp_bd_offset = 6 * (self.sps.bit_depth_luma - 8);
        let pred = self.predict_qp();
        let m = 52 + qp_bd_offset;
        let mut v = (pred + self.cu_qp_delta_val + 52 + 2 * qp_bd_offset) % m;
        if v < 0 {
            v += m;
        }
        v - qp_bd_offset
    }

    pub(crate) fn set_cu_qp(&mut self, x: i32, y: i32, size: i32, qp: i32) {
        self.mark(x, y, size, size, |d, i| d.qp_map[i] = qp as i8);
        self.last_cu_qp_y = qp;
    }

    pub(crate) fn plane(&self, p: Plane) -> (&[u16], usize) {
        match p {
            Plane::Y => (&self.frame.y, self.frame.y_stride),
            Plane::Cb => (&self.frame.cb, self.frame.c_stride),
            Plane::Cr => (&self.frame.cr, self.frame.c_stride),
        }
    }

    pub(crate) fn plane_mut(&mut self, p: Plane) -> (&mut [u16], usize) {
        match p {
            Plane::Y => (&mut self.frame.y, self.frame.y_stride),
            Plane::Cb => (&mut self.frame.cb, self.frame.c_stride),
            Plane::Cr => (&mut self.frame.cr, self.frame.c_stride),
        }
    }

    fn bit_depth(&self, c_idx: usize) -> u32 {
        if c_idx == 0 {
            self.sps.bit_depth_luma as u32
        } else {
            self.sps.bit_depth_chroma as u32
        }
    }

    /// The intra prediction of a block (in the units of its plane).
    fn predict_into(&self, dst: &mut [i32], x: i32, y: i32, n: usize, mode: u32, c_idx: usize) {
        let scale = if c_idx > 0 { 2 } else { 1 };
        let avail = |sx: i32, sy: i32| self.available_at(sx * scale, sy * scale);
        let bd = self.bit_depth(c_idx);
        let (plane, stride) = self.plane(Plane::of(c_idx));
        let refs = gather_ref_samples(plane, stride, x, y, n, bd, &avail);
        let filtered = if c_idx == 0 {
            filter_ref_samples(&refs, mode, n, bd, self.sps.strong_intra_smoothing)
        } else {
            None
        };
        predict_intra(
            dst,
            filtered.as_ref().unwrap_or(&refs),
            mode,
            n,
            bd,
            c_idx == 0,
        );
    }

    /// Decodes the residual of a luma block and reconstructs it.
    pub(crate) fn reconstruct_block(
        &mut self,
        x: i32,
        y: i32,
        log2_size: i32,
        mode: u32,
        qp_y: i32,
    ) -> Result<(), Error> {
        let n = 1usize << log2_size;
        let scan_idx = scan_for_mode(mode, log2_size, 0);
        let mut block = vec![0i32; n * n];
        let bypass = self.cu_bypass;
        let tskip = self.decode_residual(&mut block, log2_size, 0, scan_idx, bypass)?;
        let qp = qp_y + 6 * (self.sps.bit_depth_luma - 8);
        let at = PredictedBlock {
            x,
            y,
            log2_size,
            c_idx: 0,
            mode,
        };
        self.finish_block(at, qp, &mut block, tskip);
        Ok(())
    }

    /// Scales and transforms a residual, adds the prediction, and writes
    /// the samples.
    fn finish_block(&mut self, at: PredictedBlock, qp: i32, block: &mut [i32], tskip: bool) {
        let PredictedBlock {
            x,
            y,
            log2_size,
            c_idx,
            mode,
        } = at;
        let n = 1usize << log2_size;
        let bd = self.bit_depth(c_idx);
        if !self.cu_bypass {
            let scaling = self.scaling.as_ref().map(|sm| {
                let size_id = (log2_size - 2) as usize;
                let m = &sm.m[size_id][c_idx];
                if size_id == 3 && m.is_empty() {
                    sm.m[3][0].as_slice()
                } else {
                    m.as_slice()
                }
            });
            dequant(block, scaling, qp, log2_size as u32, bd);
            if tskip {
                rescale_transform_skip(block, n, bd);
            } else {
                inverse_transform(block, n, bd, c_idx == 0 && log2_size == 2);
            }
        }
        let mut pred = vec![0i32; n * n];
        self.predict_into(&mut pred, x, y, n, mode, c_idx);
        let max_val = (1 << bd) - 1;
        let (plane, stride) = self.plane_mut(Plane::of(c_idx));
        for yy in 0..n {
            let row = (y as usize + yy) * stride + x as usize;
            for xx in 0..n {
                let v = clip3(
                    0,
                    max_val,
                    pred[yy * n + xx].wrapping_add(block[yy * n + xx]),
                );
                plane[row + xx] = v as u16;
            }
        }
    }

    /// A block with no residual: the prediction only.
    pub(crate) fn predict_only(&mut self, x: i32, y: i32, log2_size: i32, c_idx: usize, mode: u32) {
        let n = 1usize << log2_size;
        let mut pred = vec![0i32; n * n];
        self.predict_into(&mut pred, x, y, n, mode, c_idx);
        let (plane, stride) = self.plane_mut(Plane::of(c_idx));
        for yy in 0..n {
            let row = (y as usize + yy) * stride + x as usize;
            for xx in 0..n {
                plane[row + xx] = pred[yy * n + xx] as u16;
            }
        }
    }

    /// The two chroma blocks of a transform unit.
    pub(crate) fn reconstruct_chroma(
        &mut self,
        luma_x: i32,
        luma_y: i32,
        log2_chroma: i32,
        cbf_cb: bool,
        cbf_cr: bool,
        qp_y: i32,
    ) -> Result<(), Error> {
        let (s, p) = (self.sps, self.pps);
        let (cx, cy) = (luma_x >> 1, luma_y >> 1);
        let qp_bd_offset_c = 6 * (s.bit_depth_chroma - 8);
        let qp_for = |pps_off: i32, slice_off: i32| {
            let qpi = clip3(-qp_bd_offset_c, 57, qp_y + pps_off + slice_off);
            let qpc = if qpi < 0 { qpi } else { chroma_qp_mapping(qpi) };
            qpc + qp_bd_offset_c
        };
        let qp_cb = qp_for(p.cb_qp_offset, self.hdr.cb_qp_offset);
        let qp_cr = qp_for(p.cr_qp_offset, self.hdr.cr_qp_offset);
        let mode = self.chroma_mode;
        let scan_idx = if log2_chroma == 2 {
            scan_for_mode(mode, 2, 1)
        } else {
            0
        };
        for (c_idx, cbf, qp) in [(1, cbf_cb, qp_cb), (2, cbf_cr, qp_cr)] {
            if !cbf {
                self.predict_only(cx, cy, log2_chroma, c_idx, mode);
                continue;
            }
            let n = 1usize << log2_chroma;
            let mut block = vec![0i32; n * n];
            let bypass = self.cu_bypass;
            let tskip = self.decode_residual(&mut block, log2_chroma, c_idx, scan_idx, bypass)?;
            let at = PredictedBlock {
                x: cx,
                y: cy,
                log2_size: log2_chroma,
                c_idx,
                mode,
            };
            self.finish_block(at, qp, &mut block, tskip);
        }
        Ok(())
    }
}

/// scanIdx of a block (§7.4.9.11): vertical, horizontal or diagonal.
pub(crate) fn scan_for_mode(mode: u32, log2_size: i32, c_idx: usize) -> u32 {
    if log2_size == 2 || (log2_size == 3 && c_idx == 0) {
        if (6..=14).contains(&mode) {
            return 2;
        }
        if (22..=30).contains(&mode) {
            return 1;
        }
    }
    0
}
