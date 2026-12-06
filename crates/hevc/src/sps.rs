//! The sequence parameter set (H.265 §7.3.2.2). Port of Go `sps.go`.

use crate::bits::BitReader;
use crate::ptl::{parse_ptl, ProfileTierLevel};
use crate::scalinglist::{parse_scaling_list_data, ScalingListData};
use crate::Error;

#[derive(Debug, Clone, Default)]
pub(crate) struct Sps {
    pub sps_id: u32,
    pub ptl: ProfileTierLevel,
    /// 1: 4:2:0, the only value that is supported.
    pub chroma_format: u32,
    /// The size before the conformance window.
    pub width: i32,
    pub height: i32,
    /// Left, right, top, bottom, in chroma units.
    pub conf_win: [u32; 4],
    pub bit_depth_luma: i32,
    pub bit_depth_chroma: i32,
    pub max_poc_lsb_bits: i32,
    pub ctb_log2_size_y: i32,
    pub min_cb_log2_size_y: i32,
    pub min_tb_log2_size: i32,
    pub max_tb_log2_size: i32,
    pub max_transform_hierarchy_depth_intra: i32,
    pub max_transform_hierarchy_depth_inter: i32,
    pub scaling_list_enabled: bool,
    /// `None`: the default matrices.
    pub scaling_list: Option<Box<ScalingListData>>,
    pub amp_enabled: bool,
    pub sao_enabled: bool,
    pub pcm_enabled: bool,
    pub pcm_bit_depth_luma: i32,
    pub pcm_bit_depth_chroma: i32,
    pub pcm_min_cb_log2: i32,
    pub pcm_max_cb_log2: i32,
    pub pcm_loop_filter_disable: bool,
    pub num_short_term_rps: u32,
    /// NumDeltaPocs of each short-term RPS (a slice header needs them).
    pub st_rps_delta_pocs: Vec<i32>,
    pub long_term_present: bool,
    pub num_long_term_sps: u32,
    pub temporal_mvp_enabled: bool,
    pub strong_intra_smoothing: bool,
    pub full_range: bool,
    pub colour_primaries: u8,
    pub transfer_char: u8,
    pub matrix_coeffs: u8,
    pub vui_colour_desc: bool,
    pub ctb_size_y: i32,
    pub pic_width_ctbs: i32,
    pub pic_height_ctbs: i32,
    pub pic_size_ctbs: i32,
}

impl Sps {
    pub fn cropped_width(&self) -> i32 {
        self.width - (self.conf_win[0] as i32 + self.conf_win[1] as i32) * 2
    }
    pub fn cropped_height(&self) -> i32 {
        self.height - (self.conf_win[2] as i32 + self.conf_win[3] as i32) * 2
    }
}

/// `ue(v)` as `i64`: Go converts it to `int`, which is 64 bits wide on the
/// targets of the recordings, so a sum of two values does not wrap.
fn ue_i(r: &mut BitReader<'_>) -> i64 {
    i64::from(r.ue())
}

/// A value that the checks after it have limited.
fn small(v: i64) -> i32 {
    v.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
}

pub(crate) fn parse_sps(rbsp: &[u8]) -> Result<Sps, Error> {
    let mut r = BitReader::new(rbsp, "SPS");
    let r = &mut r;
    let mut s = Sps::default();
    r.u(4);
    let max_sub_layers_minus1 = r.u(3) as usize;
    if max_sub_layers_minus1 > 6 {
        return Err(Error::InvalidValue {
            element: "sps_max_sub_layers_minus1",
            value: max_sub_layers_minus1 as i64,
        });
    }
    r.flag();
    s.ptl = parse_ptl(r, max_sub_layers_minus1);
    s.ptl.check()?;
    s.sps_id = r.ue();
    s.chroma_format = r.ue();
    if s.chroma_format == 3 && r.flag() {
        return Err(Error::Unsupported("separate colour planes"));
    }
    if s.chroma_format != 1 {
        return Err(Error::UnsupportedValue {
            feature: "chroma format idc (only 4:2:0)",
            value: i64::from(s.chroma_format),
        });
    }
    let (w, h) = (r.ue(), r.ue());
    if w == 0 || h == 0 || w > 16384 || h > 16384 || u64::from(w) * u64::from(h) > 1 << 26 {
        return Err(Error::UnsupportedSize {
            width: i64::from(w),
            height: i64::from(h),
        });
    }
    (s.width, s.height) = (w as i32, h as i32);
    if r.flag() {
        for c in &mut s.conf_win {
            *c = r.ue();
        }
    }
    s.bit_depth_luma = small(ue_i(r) + 8);
    s.bit_depth_chroma = small(ue_i(r) + 8);
    if s.bit_depth_luma > 10 || s.bit_depth_chroma > 10 {
        return Err(Error::BitDepth {
            luma: i64::from(s.bit_depth_luma),
            chroma: i64::from(s.bit_depth_chroma),
        });
    }
    s.max_poc_lsb_bits = small(ue_i(r) + 4);
    if s.max_poc_lsb_bits > 16 {
        return Err(Error::InvalidValue {
            element: "log2_max_pic_order_cnt_lsb",
            value: i64::from(s.max_poc_lsb_bits),
        });
    }
    let sub_layer_ordering = r.flag();
    let start = if sub_layer_ordering {
        0
    } else {
        max_sub_layers_minus1
    };
    for _ in start..=max_sub_layers_minus1 {
        r.ue();
        r.ue();
        r.ue();
    }
    let min_cb = ue_i(r) + 3;
    let ctb = min_cb + ue_i(r);
    let min_tb = ue_i(r) + 2;
    let max_tb = min_tb + ue_i(r);
    s.min_cb_log2_size_y = small(min_cb);
    s.ctb_log2_size_y = small(ctb);
    s.min_tb_log2_size = small(min_tb);
    s.max_tb_log2_size = small(max_tb);
    s.max_transform_hierarchy_depth_inter = small(ue_i(r));
    s.max_transform_hierarchy_depth_intra = small(ue_i(r));
    if s.ctb_log2_size_y < 4
        || s.ctb_log2_size_y > 6
        || s.min_cb_log2_size_y < 3
        || s.min_tb_log2_size < 2
        || s.min_tb_log2_size >= s.min_cb_log2_size_y
        || s.max_tb_log2_size > 5
        || s.max_tb_log2_size > s.ctb_log2_size_y
    {
        return Err(Error::Invalid(
            "coding or transform block size out of bounds",
        ));
    }
    s.scaling_list_enabled = r.flag();
    if s.scaling_list_enabled && r.flag() {
        s.scaling_list = Some(Box::new(parse_scaling_list_data(r)?));
    }
    s.amp_enabled = r.flag();
    s.sao_enabled = r.flag();
    s.pcm_enabled = r.flag();
    if s.pcm_enabled {
        s.pcm_bit_depth_luma = r.u(4) as i32 + 1;
        s.pcm_bit_depth_chroma = r.u(4) as i32 + 1;
        let pcm_min = ue_i(r) + 3;
        s.pcm_min_cb_log2 = small(pcm_min);
        s.pcm_max_cb_log2 = small(pcm_min + ue_i(r));
        s.pcm_loop_filter_disable = r.flag();
        if s.pcm_bit_depth_luma > s.bit_depth_luma
            || s.pcm_bit_depth_chroma > s.bit_depth_chroma
            || s.pcm_max_cb_log2 > s.ctb_log2_size_y
        {
            return Err(Error::Invalid("PCM parameters"));
        }
    }
    s.num_short_term_rps = r.ue();
    if s.num_short_term_rps > 64 {
        return Err(Error::InvalidValue {
            element: "short-term RPS count",
            value: i64::from(s.num_short_term_rps),
        });
    }
    let total = s.num_short_term_rps as usize;
    s.st_rps_delta_pocs = vec![0; total];
    for i in 0..total {
        parse_short_term_rps(r, i, total, &mut s.st_rps_delta_pocs)?;
    }
    s.long_term_present = r.flag();
    if s.long_term_present {
        s.num_long_term_sps = r.ue();
        if s.num_long_term_sps > 32 {
            return Err(Error::InvalidValue {
                element: "long-term reference picture count",
                value: i64::from(s.num_long_term_sps),
            });
        }
        for _ in 0..s.num_long_term_sps {
            r.u(s.max_poc_lsb_bits as usize);
            r.flag();
        }
    }
    s.temporal_mvp_enabled = r.flag();
    s.strong_intra_smoothing = r.flag();
    (s.colour_primaries, s.transfer_char, s.matrix_coeffs) = (2, 2, 2);
    if r.flag() {
        parse_vui(r, &mut s, max_sub_layers_minus1);
    }
    if r.flag() {
        let range_ext = r.flag();
        let multilayer = r.flag();
        let three_d = r.flag();
        let scc = r.flag();
        let ext4 = r.u(4);
        if multilayer || three_d || scc || ext4 != 0 {
            return Err(Error::Unsupported("SPS extensions"));
        }
        if range_ext {
            // Each of the 9 flags is read (Go reads them with `||`, which
            // stops at the first set flag; the result is an error then).
            let mut any = false;
            for _ in 0..9 {
                any = any || r.flag();
            }
            if any {
                return Err(Error::Unsupported("range-extension coding tools"));
            }
        }
    }
    r.err()?;
    s.ctb_size_y = 1 << s.ctb_log2_size_y;
    s.pic_width_ctbs = (s.width + s.ctb_size_y - 1) >> s.ctb_log2_size_y;
    s.pic_height_ctbs = (s.height + s.ctb_size_y - 1) >> s.ctb_log2_size_y;
    s.pic_size_ctbs = s.pic_width_ctbs * s.pic_height_ctbs;
    let min_cb = 1 << s.min_cb_log2_size_y;
    if s.width % min_cb != 0 || s.height % min_cb != 0 {
        return Err(Error::PictureSize {
            width: i64::from(s.width),
            height: i64::from(s.height),
        });
    }
    if s.cropped_width() <= 0 || s.cropped_height() <= 0 {
        return Err(Error::Invalid("conformance window empty"));
    }
    Ok(s)
}

pub(crate) fn parse_short_term_rps(
    r: &mut BitReader<'_>,
    idx: usize,
    total: usize,
    num_delta_pocs: &mut [i32],
) -> Result<(), Error> {
    let inter_pred = idx != 0 && r.flag();
    if inter_pred {
        let mut ref_idx = idx as i64 - 1;
        if idx == total {
            let delta = i64::from(r.ue()) + 1;
            ref_idx = idx as i64 - delta;
        }
        if ref_idx < 0 || ref_idx >= num_delta_pocs.len() as i64 {
            return Err(Error::InvalidValue {
                element: "short-term RPS prediction index",
                value: ref_idx,
            });
        }
        r.flag();
        r.ue();
        let mut n = 0;
        for _ in 0..=num_delta_pocs[ref_idx as usize] {
            let used_by_curr = r.flag();
            let use_delta = used_by_curr || r.flag();
            if used_by_curr || use_delta {
                n += 1;
            }
        }
        if idx < num_delta_pocs.len() {
            num_delta_pocs[idx] = n;
        }
        return Ok(());
    }
    let negatives = r.ue();
    let positives = r.ue();
    if negatives > 16 || positives > 16 {
        return Err(Error::Invalid("short-term RPS picture counts"));
    }
    for _ in 0..negatives + positives {
        r.ue();
        r.flag();
    }
    if idx < num_delta_pocs.len() {
        num_delta_pocs[idx] = (negatives + positives) as i32;
    }
    Ok(())
}

fn parse_vui(r: &mut BitReader<'_>, s: &mut Sps, max_sub_layers_minus1: usize) {
    if r.flag() && r.u(8) == 255 {
        r.u(16);
        r.u(16);
    }
    if r.flag() {
        r.flag();
    }
    if r.flag() {
        r.u(3);
        s.full_range = r.flag();
        if r.flag() {
            s.vui_colour_desc = true;
            s.colour_primaries = r.u(8) as u8;
            s.transfer_char = r.u(8) as u8;
            s.matrix_coeffs = r.u(8) as u8;
        }
    }
    if r.flag() {
        r.ue();
        r.ue();
    }
    r.flag();
    r.flag();
    r.flag();
    if r.flag() {
        for _ in 0..4 {
            r.ue();
        }
    }
    if r.flag() {
        r.u(32);
        r.u(32);
        if r.flag() {
            r.ue();
        }
        if r.flag() {
            parse_hrd(r, max_sub_layers_minus1);
        }
    }
    if r.flag() {
        r.flag();
        r.flag();
        r.flag();
        for _ in 0..5 {
            r.ue();
        }
    }
}

fn parse_hrd(r: &mut BitReader<'_>, max_sub_layers_minus1: usize) {
    let nal = r.flag();
    let vcl = r.flag();
    let mut sub_pic_present = false;
    if nal || vcl {
        sub_pic_present = r.flag();
        if sub_pic_present {
            r.u(8);
            r.u(5);
            r.flag();
            r.u(5);
        }
        r.u(4);
        r.u(4);
        if sub_pic_present {
            r.u(4);
        }
        r.u(5);
        r.u(5);
        r.u(5);
    }
    for _ in 0..=max_sub_layers_minus1 {
        let mut fixed_rate = r.flag();
        if !fixed_rate {
            fixed_rate = r.flag();
        }
        let mut low_delay = false;
        if fixed_rate {
            r.ue();
        } else {
            low_delay = r.flag();
        }
        let cpb_cnt = if low_delay { 0 } else { r.ue() };
        if cpb_cnt > 31 {
            r.failed = true;
            return;
        }
        for present in [nal, vcl] {
            if !present {
                continue;
            }
            for _ in 0..=cpb_cnt {
                r.ue();
                r.ue();
                if sub_pic_present {
                    r.ue();
                    r.ue();
                }
                r.flag();
            }
        }
    }
}
