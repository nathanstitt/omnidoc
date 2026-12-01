//! CCITTFaxDecode (ITU-T T.4 / T.6). Port of Go `ccitt.go` and
//! `ccitt_tables.go`. The decoder is lenient in the same places as the Go
//! decoder; the differential test holds it to the Go result on damaged data.

use crate::{CcittParams, ErrorKind, StageError};

/// Why a row did not decode.
enum RowError {
    /// The data ended at a row boundary, or an EOL/EOFB code was read.
    End,
    Bad(&'static str),
}

fn ccitt_error<T>(message: impl std::fmt::Display) -> Result<T, StageError> {
    Err((ErrorKind::Ccitt, format!("ccittfax: {message}")))
}

/// Decodes to packed 1-bit rows, MSB first, each row padded to a byte.
///
/// `limit` stops the output of a hostile stream (a row can cost one bit of
/// input). Go has no limit in the decoder and checks the size after the stage.
pub(crate) fn ccitt_decode(
    data: &[u8],
    params: Option<&CcittParams>,
    limit: u64,
) -> Result<Vec<u8>, StageError> {
    let default = CcittParams {
        columns: 1728,
        end_of_block: true,
        ..Default::default()
    };
    let p = params.unwrap_or(&default);
    let columns = if p.columns <= 0 { 1728 } else { p.columns };
    if columns > 1 << 20 {
        return ccitt_error(format_args!("implausible /Columns {columns}"));
    }
    let columns = columns as usize;
    let mut d = Decoder {
        bits: BitReader { data, bit_pos: 0 },
        columns,
        k: p.k,
    };

    let row_bytes = columns.div_ceil(8);
    let mut out = Vec::new();
    let mut reference = vec![columns, columns];
    let mut rows_decoded: i64 = 0;
    while p.rows <= 0 || rows_decoded < p.rows {
        if p.encoded_byte_align {
            d.bits.align();
        }
        if p.rows <= 0 && d.at_end() {
            break;
        }
        let cur = match d.decode_row(&reference) {
            Ok(cur) => cur,
            Err(RowError::End) => break,
            Err(RowError::Bad(message)) => return ccitt_error(message),
        };
        pack_row(&mut out, &cur, columns, row_bytes, p.black_is_1);
        if out.len() as u64 > limit {
            return Err((
                ErrorKind::TooLarge,
                format!("decoded stream too large: exceeds the {limit}-byte limit"),
            ));
        }
        reference = cur;
        rows_decoded += 1;
    }
    if rows_decoded == 0 {
        return ccitt_error("no rows decoded");
    }
    Ok(out)
}

#[derive(Clone, Copy)]
struct BitReader<'a> {
    data: &'a [u8],
    bit_pos: usize,
}

impl BitReader<'_> {
    fn bit(&mut self) -> Option<u32> {
        let byte = *self.data.get(self.bit_pos >> 3)?;
        let v = (byte >> (7 - (self.bit_pos & 7))) & 1;
        self.bit_pos += 1;
        Some(u32::from(v))
    }

    fn exhausted(&self) -> bool {
        self.bit_pos >= self.data.len() * 8
    }

    fn align(&mut self) {
        self.bit_pos = self.bit_pos.next_multiple_of(8);
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Pass,
    Horizontal,
    /// Vertical, with the offset of a1 from b1 (-3..=3).
    Vertical(i8),
    Eol,
}

/// `(code, length, mode)`.
const MODE_CODES: [(u32, u32, Mode); 9] = [
    (0b1, 1, Mode::Vertical(0)),
    (0b011, 3, Mode::Vertical(1)),
    (0b010, 3, Mode::Vertical(-1)),
    (0b001, 3, Mode::Horizontal),
    (0b0001, 4, Mode::Pass),
    (0b000011, 6, Mode::Vertical(2)),
    (0b000010, 6, Mode::Vertical(-2)),
    (0b0000011, 7, Mode::Vertical(3)),
    (0b0000010, 7, Mode::Vertical(-3)),
];

struct Decoder<'a> {
    bits: BitReader<'a>,
    columns: usize,
    k: i64,
}

impl Decoder<'_> {
    /// Reports whether the data is at its end: no bits, or only EOL codes
    /// (which it consumes).
    fn at_end(&mut self) -> bool {
        if self.bits.exhausted() {
            return true;
        }
        if !self.peek_eol() {
            return false;
        }
        while self.peek_eol() {
            self.consume_eol();
        }
        true
    }

    /// Reports whether an EOL code (11 or more zeros, then a one) is next.
    /// It does not consume.
    fn peek_eol(&self) -> bool {
        let mut bits = self.bits;
        let mut zeros = 0;
        loop {
            match bits.bit() {
                None => return false,
                Some(0) => {
                    zeros += 1;
                    if zeros > 64 {
                        return false;
                    }
                }
                Some(_) => return zeros >= 11,
            }
        }
    }

    fn consume_eol(&mut self) {
        while let Some(0) = self.bits.bit() {}
    }

    fn skip_eol(&mut self) {
        if self.peek_eol() {
            self.consume_eol();
        }
    }

    /// Decodes one row to its changing elements (the columns where the color
    /// changes, white first), with two sentinels at `columns`.
    fn decode_row(&mut self, reference: &[usize]) -> Result<Vec<usize>, RowError> {
        if self.k == 0 {
            self.skip_eol();
            return self.decode_1d();
        }
        if self.k < 0 {
            return self.decode_2d(reference);
        }
        self.skip_eol();
        match self.bits.bit() {
            None => Err(RowError::End),
            Some(1) => self.decode_1d(),
            Some(_) => self.decode_2d(reference),
        }
    }

    fn decode_1d(&mut self) -> Result<Vec<usize>, RowError> {
        let mut changes = Vec::new();
        let mut a0 = 0;
        let mut white = true;
        while a0 < self.columns {
            a0 = (a0 + self.read_run(white)?).min(self.columns);
            changes.push(a0);
            white = !white;
        }
        changes.extend([self.columns, self.columns]);
        Ok(changes)
    }

    fn decode_2d(&mut self, reference: &[usize]) -> Result<Vec<usize>, RowError> {
        let columns = self.columns;
        let mut changes = Vec::new();
        // `None` is the imaginary element before the first column (Go: -1).
        let mut a0: Option<usize> = None;
        let mut white = true;
        while a0.is_none_or(|a| a < columns) {
            let mode = self.read_mode()?;
            let (b1, b2) = find_b1_b2(reference, a0, white, columns);
            match mode {
                Mode::Pass => a0 = Some(b2),
                Mode::Horizontal => {
                    let r1 = self.read_run(white)?;
                    let r2 = self.read_run(!white)?;
                    let a1 = (a0.unwrap_or(0) + r1).min(columns);
                    let a2 = (a1 + r2).min(columns);
                    changes.extend([a1, a2]);
                    a0 = Some(a2);
                }
                Mode::Vertical(offset) => {
                    let a1 = (b1 as i64 + i64::from(offset)).clamp(0, columns as i64) as usize;
                    changes.push(a1);
                    a0 = Some(a1);
                    white = !white;
                }
                Mode::Eol => return Err(RowError::End),
            }
            if changes.len() > 2 * columns + 4 {
                return Err(RowError::Bad("2D row overflow"));
            }
        }
        changes.extend([columns, columns]);
        Ok(changes)
    }

    fn read_mode(&mut self) -> Result<Mode, RowError> {
        let mut acc = 0u32;
        for n in 1..=14 {
            let Some(bit) = self.bits.bit() else {
                // The end of the data at a mode boundary is a clean end.
                return if n == 1 {
                    Ok(Mode::Eol)
                } else {
                    Err(RowError::Bad("truncated 2D mode"))
                };
            };
            acc = (acc << 1) | bit;
            let found = MODE_CODES
                .iter()
                .find(|&&(code, len, _)| len == n && code == acc);
            if let Some(&(_, _, mode)) = found {
                return Ok(mode);
            }
            if acc == 0 && n >= 11 {
                // EOL or EOFB: 11 zeros, then (in a valid stream) a one.
                self.bits.bit();
                return Ok(Mode::Eol);
            }
        }
        Err(RowError::Bad("invalid 2D mode code"))
    }

    /// Reads one run: make-up codes, then a terminating code.
    fn read_run(&mut self, white: bool) -> Result<usize, RowError> {
        let mut total = 0;
        loop {
            let run = self.read_run_code(white)?;
            total += run;
            if run < 64 {
                return Ok(total);
            }
            if total > 1 << 24 {
                return Err(RowError::Bad("run length overflow"));
            }
        }
    }

    fn read_run_code(&mut self, white: bool) -> Result<usize, RowError> {
        let table = if white { WHITE_CODES } else { BLACK_CODES };
        let mut acc = 0u16;
        for n in 1..=14u8 {
            let Some(bit) = self.bits.bit() else {
                return Err(RowError::Bad("truncated run code"));
            };
            acc = (acc << 1) | bit as u16;
            let found = table
                .iter()
                .find(|&&(code, len, _)| len == n && code == acc);
            if let Some(&(_, _, run)) = found {
                return Ok(usize::from(run));
            }
        }
        Err(RowError::Bad("invalid run code"))
    }
}

/// Finds b1 (the first changing element on the reference row to the right of
/// a0 and of the opposite color) and b2 (the next one).
fn find_b1_b2(
    reference: &[usize],
    a0: Option<usize>,
    a0_white: bool,
    columns: usize,
) -> (usize, usize) {
    let mut i = reference
        .iter()
        .take_while(|&&r| a0.is_some_and(|a| r <= a))
        .count();
    if i.is_multiple_of(2) != a0_white {
        i += 1;
    }
    let at = |i: usize| reference.get(i).map_or(columns, |&r| r.min(columns));
    (at(i), at(i + 1))
}

/// Appends one packed row. The default sense is 0 = black, 1 = white.
fn pack_row(
    out: &mut Vec<u8>,
    changes: &[usize],
    columns: usize,
    row_bytes: usize,
    black_is_1: bool,
) {
    let start = out.len();
    out.resize(start + row_bytes, 0);
    let row = &mut out[start..];
    let mut set = |from: usize, to: usize, white: bool| {
        // A white run sets bits unless black is 1.
        if white != black_is_1 {
            for x in from..to {
                row[x >> 3] |= 0x80 >> (x & 7);
            }
        }
    };
    let mut col = 0;
    let mut white = true;
    for &c in changes {
        let c = c.min(columns);
        set(col, c, white);
        col = c;
        white = !white;
        if col >= columns {
            break;
        }
    }
    if col < columns {
        set(col, columns, white);
    }
}

/// `(code, length, run)`. Go builds a map from the terminating, shared
/// make-up and make-up tables, in that order.
const WHITE_CODES: &[(u16, u8, u16)] = &[
    (0x35, 8, 0),
    (0x7, 6, 1),
    (0x7, 4, 2),
    (0x8, 4, 3),
    (0xB, 4, 4),
    (0xC, 4, 5),
    (0xE, 4, 6),
    (0xF, 4, 7),
    (0x13, 5, 8),
    (0x14, 5, 9),
    (0x7, 5, 10),
    (0x8, 5, 11),
    (0x8, 6, 12),
    (0x3, 6, 13),
    (0x34, 6, 14),
    (0x35, 6, 15),
    (0x2A, 6, 16),
    (0x2B, 6, 17),
    (0x27, 7, 18),
    (0xC, 7, 19),
    (0x8, 7, 20),
    (0x17, 7, 21),
    (0x3, 7, 22),
    (0x4, 7, 23),
    (0x28, 7, 24),
    (0x2B, 7, 25),
    (0x13, 7, 26),
    (0x24, 7, 27),
    (0x18, 7, 28),
    (0x2, 8, 29),
    (0x3, 8, 30),
    (0x1A, 8, 31),
    (0x1B, 8, 32),
    (0x12, 8, 33),
    (0x13, 8, 34),
    (0x14, 8, 35),
    (0x15, 8, 36),
    (0x16, 8, 37),
    (0x17, 8, 38),
    (0x28, 8, 39),
    (0x29, 8, 40),
    (0x2A, 8, 41),
    (0x2B, 8, 42),
    (0x2C, 8, 43),
    (0x2D, 8, 44),
    (0x4, 8, 45),
    (0x5, 8, 46),
    (0xA, 8, 47),
    (0xB, 8, 48),
    (0x52, 8, 49),
    (0x53, 8, 50),
    (0x54, 8, 51),
    (0x55, 8, 52),
    (0x24, 8, 53),
    (0x25, 8, 54),
    (0x58, 8, 55),
    (0x59, 8, 56),
    (0x5A, 8, 57),
    (0x5B, 8, 58),
    (0x4A, 8, 59),
    (0x4B, 8, 60),
    (0x32, 8, 61),
    (0x33, 8, 62),
    (0x34, 8, 63),
    (0x8, 11, 1792),
    (0xC, 11, 1856),
    (0xD, 11, 1920),
    (0x12, 12, 1984),
    (0x13, 12, 2048),
    (0x14, 12, 2112),
    (0x15, 12, 2176),
    (0x16, 12, 2240),
    (0x17, 12, 2304),
    (0x1C, 12, 2368),
    (0x1D, 12, 2432),
    (0x1E, 12, 2496),
    (0x1F, 12, 2560),
    (0x1B, 5, 64),
    (0x12, 5, 128),
    (0x17, 6, 192),
    (0x37, 7, 256),
    (0x36, 8, 320),
    (0x37, 8, 384),
    (0x64, 8, 448),
    (0x65, 8, 512),
    (0x68, 8, 576),
    (0x67, 8, 640),
    (0xCC, 9, 704),
    (0xCD, 9, 768),
    (0xD2, 9, 832),
    (0xD3, 9, 896),
    (0xD4, 9, 960),
    (0xD5, 9, 1024),
    (0xD6, 9, 1088),
    (0xD7, 9, 1152),
    (0xD8, 9, 1216),
    (0xD9, 9, 1280),
    (0xDA, 9, 1344),
    (0xDB, 9, 1408),
    (0x98, 9, 1472),
    (0x99, 9, 1536),
    (0x9A, 9, 1600),
    (0x18, 6, 1664),
    (0x9B, 9, 1728),
];
/// `(code, length, run)`. Go builds a map from the terminating, shared
/// make-up and make-up tables, in that order.
const BLACK_CODES: &[(u16, u8, u16)] = &[
    (0x37, 10, 0),
    (0x2, 3, 1),
    (0x3, 2, 2),
    (0x2, 2, 3),
    (0x3, 3, 4),
    (0x3, 4, 5),
    (0x2, 4, 6),
    (0x3, 5, 7),
    (0x5, 6, 8),
    (0x4, 6, 9),
    (0x4, 7, 10),
    (0x5, 7, 11),
    (0x7, 7, 12),
    (0x4, 8, 13),
    (0x7, 8, 14),
    (0x18, 9, 15),
    (0x17, 10, 16),
    (0x18, 10, 17),
    (0x8, 10, 18),
    (0x67, 11, 19),
    (0x68, 11, 20),
    (0x6C, 11, 21),
    (0x37, 11, 22),
    (0x28, 11, 23),
    (0x17, 11, 24),
    (0x18, 11, 25),
    (0xCA, 12, 26),
    (0xCB, 12, 27),
    (0xCC, 12, 28),
    (0xCD, 12, 29),
    (0x68, 12, 30),
    (0x69, 12, 31),
    (0x6A, 12, 32),
    (0x6B, 12, 33),
    (0xD2, 12, 34),
    (0xD3, 12, 35),
    (0xD4, 12, 36),
    (0xD5, 12, 37),
    (0xD6, 12, 38),
    (0xD7, 12, 39),
    (0x6C, 12, 40),
    (0x6D, 12, 41),
    (0xDA, 12, 42),
    (0xDB, 12, 43),
    (0x54, 12, 44),
    (0x55, 12, 45),
    (0x56, 12, 46),
    (0x57, 12, 47),
    (0x64, 12, 48),
    (0x65, 12, 49),
    (0x52, 12, 50),
    (0x53, 12, 51),
    (0x24, 12, 52),
    (0x37, 12, 53),
    (0x38, 12, 54),
    (0x27, 12, 55),
    (0x28, 12, 56),
    (0x58, 12, 57),
    (0x59, 12, 58),
    (0x2B, 12, 59),
    (0x2C, 12, 60),
    (0x5A, 12, 61),
    (0x66, 12, 62),
    (0x67, 12, 63),
    (0x8, 11, 1792),
    (0xC, 11, 1856),
    (0xD, 11, 1920),
    (0x12, 12, 1984),
    (0x13, 12, 2048),
    (0x14, 12, 2112),
    (0x15, 12, 2176),
    (0x16, 12, 2240),
    (0x17, 12, 2304),
    (0x1C, 12, 2368),
    (0x1D, 12, 2432),
    (0x1E, 12, 2496),
    (0x1F, 12, 2560),
    (0xF, 10, 64),
    (0xC8, 12, 128),
    (0xC9, 12, 192),
    (0x5B, 12, 256),
    (0x33, 12, 320),
    (0x34, 12, 384),
    (0x35, 12, 448),
    (0x6C, 13, 512),
    (0x6D, 13, 576),
    (0x4A, 13, 640),
    (0x4B, 13, 704),
    (0x4C, 13, 768),
    (0x4D, 13, 832),
    (0x72, 13, 896),
    (0x73, 13, 960),
    (0x74, 13, 1024),
    (0x75, 13, 1088),
    (0x76, 13, 1152),
    (0x77, 13, 1216),
    (0x52, 13, 1280),
    (0x53, 13, 1344),
    (0x54, 13, 1408),
    (0x55, 13, 1472),
    (0x5A, 13, 1536),
    (0x5B, 13, 1600),
    (0x64, 13, 1664),
    (0x65, 13, 1728),
];
#[cfg(test)]
mod tests {
    use super::*;

    // The Go tables are maps: a duplicate key would make the order matter.
    #[test]
    fn codes_are_unique_and_prefix_free() {
        for table in [WHITE_CODES, BLACK_CODES] {
            assert_eq!(table.len(), 104);
            for (i, &(code, len, _)) in table.iter().enumerate() {
                assert!(u32::from(code) < 1 << len);
                for &(other, other_len, _) in &table[i + 1..] {
                    let (short, long) = if len <= other_len {
                        ((code, len), (other, other_len))
                    } else {
                        ((other, other_len), (code, len))
                    };
                    assert_ne!(
                        long.0 >> (long.1 - short.1),
                        short.0,
                        "{code:#x}/{len} and {other:#x}/{other_len}"
                    );
                }
            }
        }
    }
}
