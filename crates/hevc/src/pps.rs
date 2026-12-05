//! The picture parameter set (H.265 §7.3.2.3). Port of Go `pps.go`.

use crate::bits::BitReader;
use crate::scalinglist::{parse_scaling_list_data, ScalingListData};
use crate::Error;

#[derive(Debug, Clone, Default)]
pub(crate) struct Pps {
    pub pps_id: u32,
    pub sps_id: u32,
    pub dependent_slice_segments: bool,
    pub output_flag_present: bool,
    pub num_extra_slice_header_bits: usize,
    pub sign_data_hiding: bool,
    pub cabac_init_present: bool,
    /// 26 + init_qp_minus26.
    pub init_qp: i32,
    pub constrained_intra_pred: bool,
    pub transform_skip_enabled: bool,
    pub cu_qp_delta_enabled: bool,
    /// i64 as the Go `int`: the check against the SPS is in `lookup`.
    pub diff_cu_qp_delta_depth: i64,
    pub cb_qp_offset: i32,
    pub cr_qp_offset: i32,
    pub slice_chroma_qp_offsets: bool,
    pub transquant_bypass_enabled: bool,
    pub tiles_enabled: bool,
    /// Wavefront parallel processing.
    pub entropy_coding_sync: bool,
    pub num_tile_columns: usize,
    pub num_tile_rows: usize,
    pub uniform_spacing: bool,
    /// The explicit sizes in CTBs (not uniform); the last entry is 0.
    pub tile_column_widths: Vec<u32>,
    pub tile_row_heights: Vec<u32>,
    pub loop_filter_across_tiles: bool,
    pub loop_filter_across_slices: bool,
    pub deblock_control_present: bool,
    pub deblock_override_enabled: bool,
    pub deblock_disabled: bool,
    pub beta_offset_div2: i32,
    pub tc_offset_div2: i32,
    pub scaling_list: Option<Box<ScalingListData>>,
    pub scaling_list_present: bool,
    pub log2_parallel_merge_level: i64,
    pub slice_header_extension: bool,
}

pub(crate) fn parse_pps(rbsp: &[u8]) -> Result<Pps, Error> {
    let mut r = BitReader::new(rbsp, "PPS");
    let r = &mut r;
    let mut p = Pps {
        pps_id: r.ue(),
        sps_id: r.ue(),
        ..Default::default()
    };
    if p.pps_id > 63 || p.sps_id > 15 {
        return Err(Error::Invalid("parameter set id".into()));
    }
    p.dependent_slice_segments = r.flag();
    p.output_flag_present = r.flag();
    p.num_extra_slice_header_bits = r.u(3) as usize;
    p.sign_data_hiding = r.flag();
    p.cabac_init_present = r.flag();
    r.ue();
    r.ue();
    p.init_qp = 26i32.wrapping_add(r.se());
    p.constrained_intra_pred = r.flag();
    p.transform_skip_enabled = r.flag();
    p.cu_qp_delta_enabled = r.flag();
    if p.cu_qp_delta_enabled {
        p.diff_cu_qp_delta_depth = i64::from(r.ue());
    }
    p.cb_qp_offset = r.se();
    p.cr_qp_offset = r.se();
    if !(-12..=12).contains(&p.cb_qp_offset) || !(-12..=12).contains(&p.cr_qp_offset) {
        return Err(Error::Invalid("chroma QP offset range".into()));
    }
    p.slice_chroma_qp_offsets = r.flag();
    r.flag();
    r.flag();
    p.transquant_bypass_enabled = r.flag();
    p.tiles_enabled = r.flag();
    p.entropy_coding_sync = r.flag();
    (p.num_tile_columns, p.num_tile_rows) = (1, 1);
    if p.tiles_enabled {
        let (cols, rows) = (u64::from(r.ue()) + 1, u64::from(r.ue()) + 1);
        if cols > 64 || rows > 64 {
            return Err(Error::Invalid(format!("tile grid {cols}x{rows}")));
        }
        (p.num_tile_columns, p.num_tile_rows) = (cols as usize, rows as usize);
        p.uniform_spacing = r.flag();
        if !p.uniform_spacing {
            p.tile_column_widths = vec![0; p.num_tile_columns];
            for i in 0..p.num_tile_columns - 1 {
                p.tile_column_widths[i] = r.ue().wrapping_add(1);
            }
            p.tile_row_heights = vec![0; p.num_tile_rows];
            for i in 0..p.num_tile_rows - 1 {
                p.tile_row_heights[i] = r.ue().wrapping_add(1);
            }
        }
        p.loop_filter_across_tiles = r.flag();
    } else {
        p.loop_filter_across_tiles = true;
    }
    p.loop_filter_across_slices = r.flag();
    p.deblock_control_present = r.flag();
    if p.deblock_control_present {
        p.deblock_override_enabled = r.flag();
        p.deblock_disabled = r.flag();
        if !p.deblock_disabled {
            p.beta_offset_div2 = r.se();
            p.tc_offset_div2 = r.se();
            if !(-6..=6).contains(&p.beta_offset_div2) || !(-6..=6).contains(&p.tc_offset_div2) {
                return Err(Error::Invalid("deblocking offset range".into()));
            }
        }
    }
    p.scaling_list_present = r.flag();
    if p.scaling_list_present {
        p.scaling_list = Some(Box::new(parse_scaling_list_data(r)?));
    }
    r.flag();
    p.log2_parallel_merge_level = i64::from(r.ue()) + 2;
    p.slice_header_extension = r.flag();
    if r.flag() {
        let range_ext = r.flag();
        let multilayer = r.flag();
        let three_d = r.flag();
        let scc = r.flag();
        let ext4 = r.u(4);
        if multilayer || three_d || scc || ext4 != 0 {
            return Err(Error::Unsupported("PPS extensions".into()));
        }
        if range_ext {
            parse_pps_range_extension(r, &p)?;
        }
    }
    r.err()?;
    Ok(p)
}

fn parse_pps_range_extension(r: &mut BitReader<'_>, p: &Pps) -> Result<(), Error> {
    if p.transform_skip_enabled && r.ue() != 0 {
        return Err(Error::Unsupported(
            "transform-skip blocks larger than 4x4".into(),
        ));
    }
    if r.flag() {
        return Err(Error::Unsupported("cross-component prediction".into()));
    }
    if r.flag() {
        return Err(Error::Unsupported("chroma QP offset lists".into()));
    }
    let (luma, chroma) = (r.ue(), r.ue());
    if luma != 0 || chroma != 0 {
        return Err(Error::Unsupported("SAO offset scaling".into()));
    }
    Ok(())
}
