//! ISO BMFF boxes and a cursor over their fields. Port of Go `box.go`.

use crate::Error;

#[derive(Debug, Clone, Copy)]
pub(crate) struct BoxSpan<'a> {
    pub typ: [u8; 4],
    pub payload: &'a [u8],
}

/// The boxes of a byte range, in order.
pub(crate) fn scan_boxes(data: &[u8]) -> Result<Vec<BoxSpan<'_>>, Error> {
    let mut out = Vec::new();
    let mut off = 0usize;
    while off < data.len() {
        let rest = data.len() - off;
        if rest < 8 {
            return Err(Error::Invalid(format!(
                "truncated box header at offset {off}"
            )));
        }
        let mut size = u64::from(u32::from_be_bytes(data[off..off + 4].try_into().unwrap()));
        let typ: [u8; 4] = data[off + 4..off + 8].try_into().unwrap();
        let mut hdr = 8u64;
        match size {
            0 => size = rest as u64,
            1 => {
                if rest < 16 {
                    return Err(Error::Invalid(format!(
                        "truncated 64-bit box header at offset {off}"
                    )));
                }
                let large = u64::from_be_bytes(data[off + 8..off + 16].try_into().unwrap());
                if large < 16 || large > rest as u64 {
                    return Err(Error::Invalid(format!(
                        "bad 64-bit box size {large} at offset {off}"
                    )));
                }
                size = large;
                hdr = 16;
            }
            _ if size < 8 => {
                return Err(Error::Invalid(format!(
                    "bad box size {size} at offset {off}"
                )));
            }
            _ => {}
        }
        if size > rest as u64 {
            return Err(Error::Invalid(format!(
                "box {:?} overruns file (size {size} at offset {off})",
                String::from_utf8_lossy(&typ)
            )));
        }
        out.push(BoxSpan {
            typ,
            payload: &data[off + hdr as usize..off + size as usize],
        });
        off += size as usize;
    }
    Ok(out)
}

pub(crate) fn find_box<'a>(boxes: &[BoxSpan<'a>], typ: &[u8; 4]) -> Option<BoxSpan<'a>> {
    boxes.iter().find(|b| &b.typ == typ).copied()
}

/// The version, the flags and the rest of a FullBox.
pub(crate) fn full_box(payload: &[u8]) -> Result<(u8, u32, &[u8]), Error> {
    if payload.len() < 4 {
        return Err(Error::Invalid("truncated FullBox header".into()));
    }
    let v = u32::from_be_bytes(payload[..4].try_into().unwrap());
    Ok(((v >> 24) as u8, v & 0x00ff_ffff, &payload[4..]))
}

/// A reader of big-endian fields. A read past the end fails the cursor;
/// each read after that gives 0.
pub(crate) struct Cursor<'a> {
    b: &'a [u8],
    pub off: usize,
    pub failed: bool,
    context: &'static str,
}

impl<'a> Cursor<'a> {
    pub fn new(b: &'a [u8], context: &'static str) -> Cursor<'a> {
        Cursor {
            b,
            off: 0,
            failed: false,
            context,
        }
    }

    pub fn err(&self) -> Result<(), Error> {
        if self.failed {
            return Err(Error::Invalid(format!("truncated {} box", self.context)));
        }
        Ok(())
    }

    pub fn remaining(&self) -> usize {
        self.b.len() - self.off
    }

    pub fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        if self.failed || self.remaining() < n {
            self.failed = true;
            return None;
        }
        let s = &self.b[self.off..self.off + n];
        self.off += n;
        Some(s)
    }

    pub fn u8(&mut self) -> u8 {
        self.take(1).map_or(0, |s| s[0])
    }

    pub fn u16(&mut self) -> u16 {
        self.take(2)
            .map_or(0, |s| u16::from_be_bytes(s.try_into().unwrap()))
    }

    pub fn u32(&mut self) -> u32 {
        self.take(4)
            .map_or(0, |s| u32::from_be_bytes(s.try_into().unwrap()))
    }

    /// A big-endian number of `size` bytes (0 to 8).
    pub fn uint(&mut self, size: usize) -> u64 {
        if size == 0 {
            return 0;
        }
        if size > 8 {
            self.failed = true;
            return 0;
        }
        self.take(size)
            .map_or(0, |s| s.iter().fold(0u64, |v, &b| v << 8 | u64::from(b)))
    }

    pub fn fourcc(&mut self) -> [u8; 4] {
        self.take(4).map_or([0; 4], |s| s.try_into().unwrap())
    }

    /// A string up to its NUL, or to the end.
    pub fn cstring(&mut self) -> &'a [u8] {
        if self.failed {
            return &[];
        }
        let rest = &self.b[self.off..];
        match rest.iter().position(|&c| c == 0) {
            Some(i) => {
                self.off += i + 1;
                &rest[..i]
            }
            None => {
                self.off = self.b.len();
                rest
            }
        }
    }
}
