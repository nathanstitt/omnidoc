use crate::{malformed, StageError};

const CLEAR: usize = 256;
const EOD: usize = 257;
/// Codes are 12 bits at most, so an entry above this index cannot be read.
const MAX_ENTRIES: usize = 4096;

/// LZWDecode: MSB-first packing, codes of 9 to 12 bits, a clear code (256)
/// and end of data (257). With `early_change` 1 (the PDF default) the code
/// width increases one code earlier.
///
/// Data that ends with no EOD code gives the output so far. `EarlyChange`
/// other than 0 and 1 is an error (ISO 32000-1 Table 8).
pub(crate) fn lzw_decode(data: &[u8], early_change: i64) -> Result<Vec<u8>, StageError> {
    let early_change = match early_change {
        0 => 0,
        1 => 1,
        other => return malformed(format!("lzw: EarlyChange {other} is not 0 or 1")),
    };
    let mut out = Vec::new();
    let mut bits = BitReader { data, bit_pos: 0 };

    // Entries 0..=255 are single bytes; 256 and 257 are control codes.
    let new_table = || {
        let mut t: Vec<Option<Vec<u8>>> = Vec::with_capacity(MAX_ENTRIES);
        t.extend((0..=255u8).map(|b| Some(vec![b])));
        t.extend([None, None]);
        t
    };
    let mut table = new_table();
    // Go lets the table grow without limit. The entries above 4095 are never
    // read, so only their count is kept here.
    let mut table_len = table.len();
    let mut code_width = 9;
    let mut prev: Option<Vec<u8>> = None;

    while let Some(code) = bits.read(code_width) {
        match code {
            EOD => return Ok(out),
            CLEAR => {
                table = new_table();
                table_len = table.len();
                code_width = 9;
                prev = None;
                continue;
            }
            _ => {}
        }

        let entry = match (table.get(code).and_then(Option::as_ref), &prev) {
            (Some(e), _) => e.clone(),
            // KwKwK: the new sequence is prev + prev[0].
            (None, Some(p)) if code == table_len => {
                let mut e = p.clone();
                e.push(p[0]);
                e
            }
            _ => return malformed(format!("lzw: bad code {code} (table size {table_len})")),
        };
        out.extend_from_slice(&entry);

        if let Some(mut new_entry) = prev.take() {
            if table_len < MAX_ENTRIES {
                new_entry.push(entry[0]);
                table.push(Some(new_entry));
            }
            table_len += 1;
        }
        prev = Some(entry);

        // `table_len` is 258 or more, so this does not go below 0.
        match table_len + early_change - 1 {
            511 => code_width = 10,
            1023 => code_width = 11,
            2047 => code_width = 12,
            _ => {}
        }
    }
    Ok(out)
}

/// Reads MSB-first bit groups.
struct BitReader<'a> {
    data: &'a [u8],
    bit_pos: usize,
}

impl BitReader<'_> {
    fn read(&mut self, n: usize) -> Option<usize> {
        if self.bit_pos + n > self.data.len() * 8 {
            return None;
        }
        let mut val = 0;
        for _ in 0..n {
            let bit = (self.data[self.bit_pos / 8] >> (7 - self.bit_pos % 8)) & 1;
            val = (val << 1) | usize::from(bit);
            self.bit_pos += 1;
        }
        Some(val)
    }
}
