//! The CABAC arithmetic decoder (H.265 §9.3.4.3).
use crate::bits::BitReader;
use crate::Error;

const RANGE_TAB_LPS: [[u32; 4]; 64] = [
    [128, 176, 208, 240],
    [128, 167, 197, 227],
    [128, 158, 187, 216],
    [123, 150, 178, 205],
    [116, 142, 169, 195],
    [111, 135, 160, 185],
    [105, 128, 152, 175],
    [100, 122, 144, 166],
    [95, 116, 137, 158],
    [90, 110, 130, 150],
    [85, 104, 123, 142],
    [81, 99, 117, 135],
    [77, 94, 111, 128],
    [73, 89, 105, 122],
    [69, 85, 100, 116],
    [66, 80, 95, 110],
    [62, 76, 90, 104],
    [59, 72, 86, 99],
    [56, 69, 81, 94],
    [53, 65, 77, 89],
    [51, 62, 73, 85],
    [48, 59, 69, 80],
    [46, 56, 66, 76],
    [43, 53, 63, 72],
    [41, 50, 59, 69],
    [39, 48, 56, 65],
    [37, 45, 54, 62],
    [35, 43, 51, 59],
    [33, 41, 48, 56],
    [32, 39, 46, 53],
    [30, 37, 43, 50],
    [29, 35, 41, 48],
    [27, 33, 39, 45],
    [26, 31, 37, 43],
    [24, 30, 35, 41],
    [23, 28, 33, 39],
    [22, 27, 32, 37],
    [21, 26, 30, 35],
    [20, 24, 29, 33],
    [19, 23, 27, 31],
    [18, 22, 26, 30],
    [17, 21, 25, 28],
    [16, 20, 23, 27],
    [15, 19, 22, 25],
    [14, 18, 21, 24],
    [14, 17, 20, 23],
    [13, 16, 19, 22],
    [12, 15, 18, 21],
    [12, 14, 17, 20],
    [11, 14, 16, 19],
    [11, 13, 15, 18],
    [10, 12, 15, 17],
    [10, 12, 14, 16],
    [9, 11, 13, 15],
    [9, 11, 12, 14],
    [8, 10, 12, 14],
    [8, 9, 11, 13],
    [7, 9, 11, 12],
    [7, 9, 10, 12],
    [7, 8, 10, 11],
    [6, 8, 9, 11],
    [6, 7, 9, 10],
    [6, 7, 8, 9],
    [2, 2, 2, 2],
];

const TRANS_IDX_LPS: [u8; 64] = [
    0, 0, 1, 2, 2, 4, 4, 5, 6, 7, 8, 9, 9, 11, 11, 12, 13, 13, 15, 15, 16, 16, 18, 18, 19, 19, 21,
    21, 22, 22, 23, 24, 24, 25, 26, 26, 27, 27, 28, 29, 29, 30, 30, 30, 31, 32, 32, 33, 33, 33, 34,
    34, 35, 35, 35, 36, 36, 36, 37, 37, 37, 38, 38, 63,
];

/// The probability state of one context.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct CtxModel {
    pub state: u8,
    pub mps: u8,
}

pub(crate) struct Cabac<'a> {
    pub r: BitReader<'a>,
    range: u32,
    offset: u32,
}

impl<'a> Cabac<'a> {
    /// Starts the decoder at the current position of `r`, which must be on
    /// a byte boundary.
    pub(crate) fn new(mut r: BitReader<'a>) -> Result<Cabac<'a>, Error> {
        if !r.byte_aligned() {
            return Err(Error::Invalid("CABAC init off a byte boundary"));
        }
        let offset = r.u(9);
        if r.failed || offset >= 510 {
            return Err(Error::Invalid("CABAC init offset"));
        }
        Ok(Cabac {
            r,
            range: 510,
            offset,
        })
    }

    /// A decoder with no data: each read fails.
    pub(crate) fn empty() -> Cabac<'a> {
        Cabac {
            r: BitReader::new(&[], "slice data"),
            range: 510,
            offset: 0,
        }
    }

    /// Starts the decoder again at the current position of its reader
    /// (after PCM samples).
    pub(crate) fn restart(&mut self) -> Result<(), Error> {
        let r = std::mem::replace(&mut self.r, BitReader::new(&[], "slice data"));
        *self = Cabac::new(r)?;
        Ok(())
    }

    pub(crate) fn decode_bin(&mut self, ctxs: &mut [CtxModel], ctx_idx: usize) -> u32 {
        let ctx = &mut ctxs[ctx_idx];
        let q = (self.range >> 6 & 3) as usize;
        let lps_range = RANGE_TAB_LPS[usize::from(ctx.state)][q];
        self.range -= lps_range;
        let bin;
        if self.offset >= self.range {
            bin = u32::from(1 - ctx.mps);
            self.offset -= self.range;
            self.range = lps_range;
            if ctx.state == 0 {
                ctx.mps = 1 - ctx.mps;
            }
            ctx.state = TRANS_IDX_LPS[usize::from(ctx.state)];
        } else {
            bin = u32::from(ctx.mps);
            if ctx.state < 62 {
                ctx.state += 1;
            }
        }
        while self.range < 256 {
            self.range <<= 1;
            self.offset = self.offset << 1 | self.r.u(1);
        }
        bin
    }

    pub(crate) fn decode_bypass(&mut self) -> u32 {
        self.offset = self.offset << 1 | self.r.u(1);
        if self.offset >= self.range {
            self.offset -= self.range;
            1
        } else {
            0
        }
    }

    pub(crate) fn decode_bypass_bits(&mut self, n: usize) -> u32 {
        let mut v: u32 = 0;
        for _ in 0..n {
            v = v.wrapping_shl(1) | self.decode_bypass();
        }
        v
    }

    pub(crate) fn decode_terminate(&mut self) -> u32 {
        self.range -= 2;
        if self.offset >= self.range {
            return 1;
        }
        while self.range < 256 {
            self.range <<= 1;
            self.offset = self.offset << 1 | self.r.u(1);
        }
        0
    }

    pub(crate) fn failed(&self) -> bool {
        self.r.failed
    }
}
