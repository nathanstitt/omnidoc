//! BIFF records: the record reader, which joins CONTINUE records, and the
//! cursor that reads fields and strings from one record.

use crate::Error;

pub(crate) const FORMULA: u16 = 0x0006;
pub(crate) const EOF: u16 = 0x000A;
pub(crate) const FONT: u16 = 0x0031;
pub(crate) const FILE_PASS: u16 = 0x002F;
pub(crate) const CONTINUE: u16 = 0x003C;
pub(crate) const PANE: u16 = 0x0041;
pub(crate) const CODE_PAGE: u16 = 0x0042;
pub(crate) const DEF_COL_WIDTH: u16 = 0x0055;
pub(crate) const COL_INFO: u16 = 0x007D;
pub(crate) const BOUND_SHEET: u16 = 0x0085;
pub(crate) const PALETTE: u16 = 0x0092;
pub(crate) const STD_WIDTH: u16 = 0x0099;
pub(crate) const MUL_RK: u16 = 0x00BD;
pub(crate) const MUL_BLANK: u16 = 0x00BE;
pub(crate) const RSTRING: u16 = 0x00D6;
pub(crate) const XF: u16 = 0x00E0;
pub(crate) const MERGED_CELLS: u16 = 0x00E5;
pub(crate) const SST: u16 = 0x00FC;
pub(crate) const LABEL_SST: u16 = 0x00FD;
pub(crate) const BLANK: u16 = 0x0201;
pub(crate) const NUMBER: u16 = 0x0203;
pub(crate) const LABEL: u16 = 0x0204;
pub(crate) const BOOL_ERR: u16 = 0x0205;
pub(crate) const STRING: u16 = 0x0207;
pub(crate) const ROW: u16 = 0x0208;
pub(crate) const DEF_ROW_HEIGHT: u16 = 0x0225;
pub(crate) const WINDOW2: u16 = 0x023E;
pub(crate) const RK: u16 = 0x027E;
pub(crate) const FORMAT: u16 = 0x041E;
/// FORMAT in BIFF4 and earlier; some BIFF5 writers use it too.
pub(crate) const FORMAT4: u16 = 0x001E;
pub(crate) const SHEET_EXT: u16 = 0x0862;
pub(crate) const DATE_MODE: u16 = 0x0022;
pub(crate) const BOF: u16 = 0x0809;
pub(crate) const BOF2: u16 = 0x0009;
pub(crate) const BOF3: u16 = 0x0209;
pub(crate) const BOF4: u16 = 0x0409;

/// The records of one cell. A STRING belongs to the FORMULA before it up to
/// the next of these.
pub(crate) const CELLS: [u16; 10] = [
    FORMULA, NUMBER, RK, MUL_RK, BLANK, MUL_BLANK, LABEL_SST, LABEL, RSTRING, BOOL_ERR,
];

pub(crate) fn le16(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([b[at], b[at + 1]])
}

pub(crate) fn le32(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

pub(crate) fn le64(b: &[u8], at: usize) -> u64 {
    u64::from(le32(b, at)) | u64::from(le32(b, at + 4)) << 32
}

/// One record with the CONTINUE records that follow it joined into `data`.
/// `breaks` holds the offset in `data` where each CONTINUE began: the
/// string decoder reads a new flags byte there.
pub(crate) struct Record<'a> {
    pub(crate) id: u16,
    pub(crate) data: std::borrow::Cow<'a, [u8]>,
    pub(crate) breaks: Vec<usize>,
}

/// The records of a BIFF stream from an offset.
pub(crate) struct RecordReader<'a> {
    b: &'a [u8],
    pos: usize,
}

impl<'a> RecordReader<'a> {
    pub(crate) fn new(b: &'a [u8], pos: usize) -> Self {
        RecordReader { b, pos }
    }

    /// The next record, or `None` at the end of the stream. A record whose
    /// length runs past the end is an error.
    pub(crate) fn next_record(&mut self) -> Result<Option<Record<'a>>, Error> {
        let b = self.b;
        if self.pos + 4 > b.len() {
            return Ok(None);
        }
        let id = le16(b, self.pos);
        let n = le16(b, self.pos + 2) as usize;
        let start = self.pos + 4;
        if start + n > b.len() {
            return Err(Error::Corrupt(format!(
                "record {id:#06x} at offset {} runs past the end of the stream",
                self.pos
            )));
        }
        let mut rec = Record {
            id,
            data: std::borrow::Cow::Borrowed(&b[start..start + n]),
            breaks: Vec::new(),
        };
        self.pos = start + n;
        while self.pos + 4 <= b.len() && le16(b, self.pos) == CONTINUE {
            let m = le16(b, self.pos + 2) as usize;
            let cs = self.pos + 4;
            if cs + m > b.len() {
                return Err(Error::Corrupt(format!(
                    "CONTINUE at offset {} runs past the end of the stream",
                    self.pos
                )));
            }
            let data = rec.data.to_mut();
            rec.breaks.push(data.len());
            data.extend_from_slice(&b[cs..cs + m]);
            self.pos = cs + m;
        }
        Ok(Some(rec))
    }
}

/// Little-endian fields and strings of one record. A read past the end sets
/// `bad` and gives zero; the caller checks `bad` once at the end.
pub(crate) struct Cursor<'r> {
    d: &'r [u8],
    p: usize,
    breaks: &'r [usize],
    pub(crate) bad: bool,
}

impl<'r> Cursor<'r> {
    pub(crate) fn new(r: &'r Record<'_>) -> Self {
        Cursor {
            d: &r.data,
            p: 0,
            breaks: &r.breaks,
            bad: false,
        }
    }

    pub(crate) fn left(&self) -> usize {
        self.d.len() - self.p
    }

    pub(crate) fn skip(&mut self, n: usize) {
        if n > self.left() {
            self.bad = true;
            self.p = self.d.len();
        } else {
            self.p += n;
        }
    }

    pub(crate) fn u8(&mut self) -> u8 {
        if self.left() < 1 {
            self.bad = true;
            return 0;
        }
        self.p += 1;
        self.d[self.p - 1]
    }

    pub(crate) fn u16(&mut self) -> u16 {
        if self.left() < 2 {
            self.bad = true;
            self.p = self.d.len();
            return 0;
        }
        self.p += 2;
        le16(self.d, self.p - 2)
    }

    pub(crate) fn u32(&mut self) -> u32 {
        if self.left() < 4 {
            self.bad = true;
            self.p = self.d.len();
            return 0;
        }
        self.p += 4;
        le32(self.d, self.p - 4)
    }

    pub(crate) fn bytes(&mut self, n: usize) -> &'r [u8] {
        if n > self.left() {
            self.bad = true;
            self.p = self.d.len();
            return &[];
        }
        self.p += n;
        &self.d[self.p - n..self.p]
    }

    /// The first CONTINUE boundary at or after the cursor, or the end.
    fn next_break(&self) -> usize {
        self.breaks
            .iter()
            .copied()
            .find(|&b| b >= self.p)
            .unwrap_or(self.d.len())
    }

    /// `n` characters of a BIFF8 string, UTF-16 when `high` is set and one
    /// byte per character otherwise. Where the characters cross a CONTINUE
    /// boundary, the new record starts with a flags byte that sets the
    /// width of the rest ([MS-XLS] §2.5.293).
    fn chars(&mut self, mut n: usize, mut high: bool) -> String {
        let mut units: Vec<u16> = Vec::with_capacity(n.min(self.left()));
        while n > 0 {
            let brk = self.next_break();
            if brk == self.p {
                if self.p >= self.d.len() {
                    self.bad = true;
                    break;
                }
                high = self.d[self.p] & 0x01 != 0;
                self.p += 1;
                continue;
            }
            let per = if high { 2 } else { 1 };
            let take = n.min((brk - self.p) / per);
            if take == 0 {
                // Half a UTF-16 unit before the boundary: a broken record.
                self.bad = true;
                self.p = brk;
                break;
            }
            for _ in 0..take {
                if high {
                    units.push(le16(self.d, self.p));
                    self.p += 2;
                } else {
                    units.push(u16::from(self.d[self.p]));
                    self.p += 1;
                }
            }
            n -= take;
        }
        char::decode_utf16(units)
            .map(|r| r.unwrap_or(char::REPLACEMENT_CHARACTER))
            .collect()
    }

    /// A BIFF8 XLUnicodeString (16-bit count), or with `short` a
    /// ShortXLUnicodeString (8-bit count).
    pub(crate) fn unicode_string(&mut self, short: bool) -> String {
        let n = if short {
            usize::from(self.u8())
        } else {
            usize::from(self.u16())
        };
        self.string_body(n)
    }

    /// The flags byte and the body of a string whose count `n` is read.
    /// Rich-text runs and phonetic data are skipped.
    pub(crate) fn string_body(&mut self, n: usize) -> String {
        let flags = self.u8();
        let runs = if flags & 0x08 != 0 {
            usize::from(self.u16())
        } else {
            0
        };
        let ext = if flags & 0x04 != 0 {
            self.u32() as usize
        } else {
            0
        };
        if self.bad {
            return String::new();
        }
        let s = self.chars(n, flags & 0x01 != 0);
        self.skip(4 * runs);
        if ext > 0 {
            self.skip(ext);
        }
        s
    }
}
