//! residual_coding (H.265 §7.3.8.11). Port of Go `residual.go`.

use crate::ctxinit::*;
use crate::decoder::{invalid_stream, SliceDecoder};
use crate::scan::{scan_order, ScanPos};
use crate::Error;

const SIG_CTX_IDX_MAP_4X4: [usize; 16] = [0, 1, 4, 5, 2, 3, 4, 5, 6, 6, 8, 8, 7, 7, 8, 8];

/// The coded flag of the sub-block at (x, y).
fn sb_get(coded: &[bool], scan: &[ScanPos], x: usize, y: usize) -> bool {
    scan.iter()
        .position(|p| usize::from(p.x) == x && usize::from(p.y) == y)
        .is_some_and(|i| coded[i])
}

/// The transform block whose sig_coeff_flag contexts are derived: its
/// size, colour component, scan order and coded sub-blocks.
#[derive(Clone, Copy)]
struct SigBlock<'s> {
    log2_size: usize,
    c_idx: usize,
    scan_idx: u32,
    coded_sb: &'s [bool],
    sb_scan: &'s [ScanPos],
    /// The width of the block in samples.
    n: usize,
}

impl<'a> SliceDecoder<'a> {
    /// The coefficient levels of a transform block, in `block` (row by
    /// row). The result is transform_skip_flag.
    pub fn decode_residual(
        &mut self,
        block: &mut [i32],
        log2_size: i32,
        c_idx: usize,
        scan_idx: u32,
        bypass: bool,
    ) -> Result<bool, Error> {
        let n = 1usize << log2_size;
        let mut transform_skip = false;
        if self.pps.transform_skip_enabled && !bypass && log2_size == 2 {
            let ctx = if c_idx > 0 {
                CTX_TRANSFORM_SKIP_CHROMA
            } else {
                CTX_TRANSFORM_SKIP_LUMA
            };
            transform_skip = self.bin(ctx) == 1;
        }
        let l = log2_size as usize;
        let (ctx_offset, ctx_shift) = if c_idx == 0 {
            (3 * (l - 2) + ((l - 1) >> 2), (l + 1) >> 2)
        } else {
            (15, l - 2)
        };
        let max_prefix = (l << 1) - 1;
        let mut last_x = 0;
        while last_x < max_prefix
            && self.bin(CTX_LAST_SIG_X_PREFIX + ctx_offset + (last_x >> ctx_shift)) == 1
        {
            last_x += 1;
        }
        let mut last_y = 0;
        while last_y < max_prefix
            && self.bin(CTX_LAST_SIG_Y_PREFIX + ctx_offset + (last_y >> ctx_shift)) == 1
        {
            last_y += 1;
        }
        for last in [&mut last_x, &mut last_y] {
            if *last > 3 {
                let suffix_len = (*last >> 1) - 1;
                let base = (2 + (*last & 1)) << suffix_len;
                *last = base + self.cabac.decode_bypass_bits(suffix_len) as usize;
            }
        }
        if scan_idx == 2 {
            std::mem::swap(&mut last_x, &mut last_y);
        }
        let sub_scan = scan_order(scan_idx, 4);
        let sb_scan = scan_order(scan_idx, n >> 2);
        let num_sb = (n >> 2) * (n >> 2);
        let last_sb_idx = sb_scan
            .iter()
            .position(|p| usize::from(p.x) == last_x >> 2 && usize::from(p.y) == last_y >> 2);
        let last_pos_in_sb = sub_scan
            .iter()
            .position(|p| usize::from(p.x) == last_x & 3 && usize::from(p.y) == last_y & 3);
        let (Some(last_sb_idx), Some(last_pos_in_sb)) = (last_sb_idx, last_pos_in_sb) else {
            return Err(invalid_stream("last significant position"));
        };
        let mut coded_sb = vec![false; num_sb];
        coded_sb[0] = true;
        coded_sb[last_sb_idx] = true;
        let mut prev_greater1_ctx: i32 = -1;
        for sb in (0..=last_sb_idx).rev() {
            let (sb_x, sb_y) = (usize::from(sb_scan[sb].x), usize::from(sb_scan[sb].y));
            let mut infer_sb_dc_sig = false;
            if sb != last_sb_idx && sb != 0 {
                let mut csbf_ctx = 0;
                if sb_x + 1 < n >> 2 && sb_get(&coded_sb, sb_scan, sb_x + 1, sb_y) {
                    csbf_ctx = 1;
                }
                if sb_y + 1 < n >> 2 && sb_get(&coded_sb, sb_scan, sb_x, sb_y + 1) {
                    csbf_ctx = 1;
                }
                let ctx = CTX_CODED_SUB_BLOCK + csbf_ctx + if c_idx > 0 { 2 } else { 0 };
                coded_sb[sb] = self.bin(ctx) == 1;
                infer_sb_dc_sig = coded_sb[sb];
            }
            if !coded_sb[sb] {
                continue;
            }
            // The scan positions with a coefficient, from the last.
            let mut sig_pos: Vec<usize> = Vec::new();
            let start_pos: i32 = if sb == last_sb_idx {
                sig_pos.push(last_pos_in_sb);
                last_pos_in_sb as i32 - 1
            } else {
                15
            };
            let mut pos = start_pos;
            while pos >= 0 {
                let pu = pos as usize;
                let (xp, yp) = (usize::from(sub_scan[pu].x), usize::from(sub_scan[pu].y));
                if pu == 0 && infer_sb_dc_sig && sig_pos.is_empty() {
                    sig_pos.push(0);
                    pos -= 1;
                    continue;
                }
                let blk = SigBlock {
                    log2_size: l,
                    c_idx,
                    scan_idx,
                    coded_sb: &coded_sb,
                    sb_scan,
                    n,
                };
                let ctx = self.sig_coeff_ctx(&blk, (xp, yp), (sb_x, sb_y));
                if self.bin(ctx) == 1 {
                    sig_pos.push(pu);
                }
                pos -= 1;
            }
            if sig_pos.is_empty() {
                continue;
            }
            let mut ctx_set = if sb > 0 && c_idx == 0 { 2 } else { 0 };
            if prev_greater1_ctx == 0 {
                ctx_set += 1;
            }
            let mut greater1_ctx: i32 = 1;
            let num_gt1 = sig_pos.len().min(8);
            let mut gt1 = vec![false; sig_pos.len()];
            let mut first_gt1: Option<usize> = None;
            for (i, g) in gt1.iter_mut().enumerate().take(num_gt1) {
                let ctx = CTX_COEFF_ABS_GT1
                    + ctx_set * 4
                    + greater1_ctx.min(3) as usize
                    + if c_idx > 0 { 16 } else { 0 };
                if self.bin(ctx) == 1 {
                    *g = true;
                    greater1_ctx = 0;
                    first_gt1.get_or_insert(i);
                } else if greater1_ctx > 0 {
                    greater1_ctx += 1;
                }
            }
            prev_greater1_ctx = greater1_ctx;
            let gt2 = first_gt1.is_some()
                && self.bin(CTX_COEFF_ABS_GT2 + ctx_set + if c_idx > 0 { 4 } else { 0 }) == 1;
            let first_sig_scan = sig_pos[sig_pos.len() - 1];
            let last_sig_scan = sig_pos[0];
            let sign_hidden =
                self.pps.sign_data_hiding && !bypass && last_sig_scan - first_sig_scan > 3;
            let num_signs = sig_pos.len() - usize::from(sign_hidden);
            let signs = self.cabac.decode_bypass_bits(num_signs);
            let mut levels = vec![0i32; sig_pos.len()];
            let mut c_rice = 0;
            let mut sum_abs: i64 = 0;
            for (i, level_out) in levels.iter_mut().enumerate() {
                let mut base: i32 = 1;
                if i < 8 && gt1[i] {
                    base = 2;
                    if Some(i) == first_gt1 && gt2 {
                        base = 3;
                    }
                }
                let threshold = match (i < 8, Some(i) == first_gt1) {
                    (false, _) => 1,
                    (true, true) => 3,
                    (true, false) => 2,
                };
                let mut level = base;
                if base == threshold {
                    let rem = self
                        .decode_coeff_remaining(c_rice)
                        .ok_or_else(|| invalid_stream("coefficient level"))?;
                    level = level.wrapping_add(rem);
                    if i64::from(level) > 3 * (1i64 << c_rice) && c_rice < 4 {
                        c_rice += 1;
                    }
                }
                *level_out = level;
                sum_abs += i64::from(level);
            }
            // The sign bits are in the order of `sig_pos`, the first in
            // the most significant bit. The sign of the last coefficient
            // can be hidden in the parity of the sum.
            let mut bit = num_signs as i32 - 1;
            for (i, &pu) in sig_pos.iter().enumerate() {
                let xc = (sb_x << 2) + usize::from(sub_scan[pu].x);
                let yc = (sb_y << 2) + usize::from(sub_scan[pu].y);
                let mut v = levels[i];
                if i == sig_pos.len() - 1 && sign_hidden {
                    if sum_abs & 1 == 1 {
                        v = v.wrapping_neg();
                    }
                } else {
                    if (signs >> bit) & 1 == 1 {
                        v = v.wrapping_neg();
                    }
                    bit -= 1;
                }
                block[yc * n + xc] = v;
            }
            if self.cabac.failed() {
                return Err(invalid_stream("residual data"));
            }
        }
        Ok(transform_skip)
    }

    /// The context of sig_coeff_flag (§9.3.4.2.5).
    /// `(xp, yp)` is the position in the sub-block and `(sb_x, sb_y)` the
    /// position of the sub-block.
    fn sig_coeff_ctx(
        &self,
        blk: &SigBlock<'_>,
        (xp, yp): (usize, usize),
        (sb_x, sb_y): (usize, usize),
    ) -> usize {
        let SigBlock {
            log2_size,
            c_idx,
            scan_idx,
            coded_sb,
            sb_scan,
            n,
        } = *blk;
        let (xc, yc) = ((sb_x << 2) + xp, (sb_y << 2) + yp);
        let mut sig_ctx = if log2_size == 2 {
            SIG_CTX_IDX_MAP_4X4[(yp << 2) + xp]
        } else if xc + yc == 0 {
            0
        } else {
            let mut prev_csbf = 0;
            if sb_x + 1 < n >> 2 && sb_get(coded_sb, sb_scan, sb_x + 1, sb_y) {
                prev_csbf |= 1;
            }
            if sb_y + 1 < n >> 2 && sb_get(coded_sb, sb_scan, sb_x, sb_y + 1) {
                prev_csbf |= 2;
            }
            let by_dist = |v: usize| match v {
                0 => 2,
                1 => 1,
                _ => 0,
            };
            let mut ctx = match prev_csbf {
                0 => match xp + yp {
                    0 => 2,
                    1 | 2 => 1,
                    _ => 0,
                },
                1 => by_dist(yp),
                2 => by_dist(xp),
                _ => 2,
            };
            if c_idx == 0 {
                if sb_x + sb_y > 0 {
                    ctx += 3;
                }
                ctx += if log2_size == 3 {
                    if scan_idx == 0 {
                        9
                    } else {
                        15
                    }
                } else {
                    21
                };
            } else {
                ctx += if log2_size == 3 { 9 } else { 12 };
            }
            ctx
        };
        if c_idx > 0 {
            sig_ctx += 27;
        }
        CTX_SIG_COEFF_FLAG + sig_ctx
    }

    /// coeff_abs_level_remaining (§9.3.3.11). `None` for a prefix that is
    /// too long.
    fn decode_coeff_remaining(&mut self, c_rice: u32) -> Option<i32> {
        let mut prefix: u32 = 0;
        while prefix < 32 && self.cabac.decode_bypass() == 1 {
            prefix += 1;
        }
        if prefix >= 32 || self.cabac.failed() {
            return None;
        }
        if prefix <= 3 {
            let bits = self.cabac.decode_bypass_bits(c_rice as usize) as i32;
            return Some(((prefix as i32) << c_rice).wrapping_add(bits));
        }
        let suffix_len = prefix - 3 + c_rice;
        if suffix_len > 30 {
            return None;
        }
        let suffix = self.cabac.decode_bypass_bits(suffix_len as usize) as i32;
        let base = ((1i32 << (prefix - 3)) + 3 - 1).wrapping_shl(c_rice);
        Some(base.wrapping_add(suffix))
    }
}
