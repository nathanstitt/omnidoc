//! A reader of bits, most significant first.

use crate::Error;

pub(crate) struct BitReader<'a> {
    b: &'a [u8],
    /// The position in bits from the start of `b`.
    pub pos: usize,
    /// A read went past the end. Each read after that gives 0.
    pub failed: bool,
    context: &'static str,
}

impl<'a> BitReader<'a> {
    pub(crate) fn new(b: &'a [u8], context: &'static str) -> BitReader<'a> {
        BitReader {
            b,
            pos: 0,
            failed: false,
            context,
        }
    }

    pub(crate) fn err(&self) -> Result<(), Error> {
        if self.failed {
            return Err(Error::Truncated(self.context));
        }
        Ok(())
    }

    /// `n` bits, 32 at most.
    pub(crate) fn u(&mut self, n: usize) -> u32 {
        if self.failed || n > 32 || self.pos + n > self.b.len() * 8 {
            self.failed = true;
            return 0;
        }
        let mut v: u32 = 0;
        for _ in 0..n {
            let bit = self.b[self.pos >> 3] >> (7 - (self.pos & 7)) & 1;
            v = v.wrapping_shl(1) | u32::from(bit);
            self.pos += 1;
        }
        v
    }

    pub(crate) fn flag(&mut self) -> bool {
        self.u(1) == 1
    }

    /// An unsigned Exp-Golomb value (ue(v)).
    pub(crate) fn ue(&mut self) -> u32 {
        let mut zeros = 0;
        loop {
            if self.failed {
                return 0;
            }
            if self.pos >= self.b.len() * 8 {
                self.failed = true;
                return 0;
            }
            if self.b[self.pos >> 3] >> (7 - (self.pos & 7)) & 1 == 1 {
                break;
            }
            self.pos += 1;
            zeros += 1;
            if zeros > 31 {
                self.failed = true;
                return 0;
            }
        }
        self.pos += 1;
        if zeros == 0 {
            return 0;
        }
        let suffix = self.u(zeros);
        ((1u32 << zeros) - 1).wrapping_add(suffix)
    }

    /// A signed Exp-Golomb value (se(v)).
    pub(crate) fn se(&mut self) -> i32 {
        let k = self.ue();
        if k.is_multiple_of(2) {
            -((k / 2) as i32)
        } else {
            (k / 2 + 1) as i32
        }
    }

    pub(crate) fn byte_aligned(&self) -> bool {
        self.pos & 7 == 0
    }

    pub(crate) fn byte_offset(&self) -> usize {
        self.pos >> 3
    }
}
