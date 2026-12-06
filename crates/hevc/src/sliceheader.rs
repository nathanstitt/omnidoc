//! The slice segment header of an intra slice (H.265 §7.3.6).

use crate::bits::BitReader;
use crate::nal::NalUnit;
use crate::pps::Pps;
use crate::sps::{parse_short_term_rps, Sps};
use crate::Error;

#[derive(Debug, Clone, Default)]
pub(crate) struct SliceHeader {
    pub first_slice: bool,
    pub dependent: bool,
    /// The CTB address in raster scan.
    pub segment_address: usize,
    pub pps_id: u32,
    pub sao_luma: bool,
    pub sao_chroma: bool,
    pub slice_qp: i32,
    pub cb_qp_offset: i32,
    pub cr_qp_offset: i32,
    pub deblock_disabled: bool,
    pub beta_offset_div2: i32,
    pub tc_offset_div2: i32,
    pub loop_filter_across_slices: bool,
    /// The sizes in bytes of the substreams before the last (each value + 1).
    pub entry_point_offsets: Vec<u32>,
    /// The offset of the slice data (where CABAC starts) in the RBSP.
    pub data_offset: usize,
}

const SLICE_TYPE_I: u32 = 2;

pub(crate) fn ceil_log2(n: usize) -> usize {
    if n <= 1 {
        0
    } else {
        (usize::BITS - (n - 1).leading_zeros()) as usize
    }
}

/// The `slice_pic_parameter_set_id` of a slice segment header: the PPS that
/// the rest of the header needs. The elements before it do not depend on a
/// parameter set (H.265 7.3.6.1).
pub(crate) fn slice_pps_id(rbsp: &[u8], nal: &NalUnit<'_>) -> Result<u32, Error> {
    let mut r = BitReader::new(rbsp, "slice header");
    r.flag();
    if nal.is_irap() {
        r.flag();
    }
    let id = r.ue();
    r.err()?;
    Ok(id)
}

pub(crate) fn parse_slice_header(
    rbsp: &[u8],
    nal: &NalUnit<'_>,
    s: &Sps,
    p: &Pps,
) -> Result<SliceHeader, Error> {
    let mut r = BitReader::new(rbsp, "slice header");
    let r = &mut r;
    let mut h = SliceHeader {
        loop_filter_across_slices: p.loop_filter_across_slices,
        ..Default::default()
    };
    h.first_slice = r.flag();
    if nal.is_irap() {
        r.flag();
    }
    h.pps_id = r.ue();
    if !h.first_slice {
        if p.dependent_slice_segments {
            h.dependent = r.flag();
        }
        let addr_bits = ceil_log2(s.pic_size_ctbs as usize);
        h.segment_address = r.u(addr_bits) as usize;
        if h.segment_address >= s.pic_size_ctbs as usize {
            return Err(Error::InvalidValue {
                element: "slice segment address",
                value: h.segment_address as i64,
            });
        }
    }
    h.deblock_disabled = p.deblock_disabled;
    h.beta_offset_div2 = p.beta_offset_div2;
    h.tc_offset_div2 = p.tc_offset_div2;
    if !h.dependent {
        for _ in 0..p.num_extra_slice_header_bits {
            r.flag();
        }
        let slice_type = r.ue();
        if slice_type != SLICE_TYPE_I {
            return Err(Error::UnsupportedValue {
                feature: "slice type (intra-only decoder)",
                value: i64::from(slice_type),
            });
        }
        if p.output_flag_present {
            r.flag();
        }
        if !nal.is_idr() {
            r.u(s.max_poc_lsb_bits as usize);
            let n = s.num_short_term_rps as usize;
            if !r.flag() {
                let mut delta_pocs = vec![0; n + 1];
                delta_pocs[..n].copy_from_slice(&s.st_rps_delta_pocs);
                parse_short_term_rps(r, n, n, &mut delta_pocs)?;
            } else if n > 1 {
                r.u(ceil_log2(n));
            }
            if s.long_term_present {
                let num_sps = if s.num_long_term_sps > 0 { r.ue() } else { 0 };
                let num_pics = r.ue();
                if u64::from(num_sps) + u64::from(num_pics) > 64 {
                    return Err(Error::InvalidValue {
                        element: "long-term picture count",
                        value: i64::from(num_sps) + i64::from(num_pics),
                    });
                }
                for i in 0..num_sps + num_pics {
                    if i < num_sps {
                        if s.num_long_term_sps > 1 {
                            r.u(ceil_log2(s.num_long_term_sps as usize));
                        }
                    } else {
                        r.u(s.max_poc_lsb_bits as usize);
                        r.flag();
                    }
                    if r.flag() {
                        r.ue();
                    }
                }
            }
            if s.temporal_mvp_enabled {
                r.flag();
            }
        }
        if s.sao_enabled {
            h.sao_luma = r.flag();
            h.sao_chroma = r.flag();
        }
        h.slice_qp = p.init_qp.wrapping_add(r.se());
        if h.slice_qp < -(6 * (s.bit_depth_luma - 8)) || h.slice_qp > 51 {
            return Err(Error::InvalidValue {
                element: "slice QP",
                value: i64::from(h.slice_qp),
            });
        }
        if p.slice_chroma_qp_offsets {
            h.cb_qp_offset = r.se();
            h.cr_qp_offset = r.se();
        }
        if p.deblock_control_present {
            let overridden = p.deblock_override_enabled && r.flag();
            if overridden {
                h.deblock_disabled = r.flag();
                if !h.deblock_disabled {
                    h.beta_offset_div2 = r.se();
                    h.tc_offset_div2 = r.se();
                }
            }
        }
        if p.loop_filter_across_slices && (h.sao_luma || h.sao_chroma || !h.deblock_disabled) {
            h.loop_filter_across_slices = r.flag();
        }
    }
    if p.tiles_enabled || p.entropy_coding_sync {
        let n = r.ue();
        if i64::from(n) > i64::from(s.pic_size_ctbs) {
            return Err(Error::InvalidValue {
                element: "entry point count",
                value: i64::from(n),
            });
        }
        if n > 0 {
            let len_bits = u64::from(r.ue()) + 1;
            if len_bits > 32 {
                return Err(Error::InvalidValue {
                    element: "entry point offset length",
                    value: len_bits as i64,
                });
            }
            h.entry_point_offsets = (0..n)
                .map(|_| r.u(len_bits as usize).wrapping_add(1))
                .collect();
        }
    }
    if p.slice_header_extension {
        let n = r.ue();
        if n > 256 {
            return Err(Error::InvalidValue {
                element: "slice header extension length",
                value: i64::from(n),
            });
        }
        for _ in 0..n {
            r.u(8);
        }
    }
    if !r.flag() {
        return Err(Error::Invalid("missing slice header alignment bit"));
    }
    while !r.byte_aligned() {
        if r.u(1) != 0 {
            return Err(Error::Invalid("nonzero slice header alignment bit"));
        }
    }
    r.err()?;
    h.data_offset = r.byte_offset();
    Ok(h)
}
