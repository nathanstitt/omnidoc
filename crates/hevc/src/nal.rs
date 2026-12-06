//! NAL units: the header, the length-prefixed and Annex-B framings, and the
//! removal of emulation prevention bytes. Port of Go `nal.go`.

use crate::Error;

pub(crate) const NAL_BLA_W_LP: u8 = 16;
pub(crate) const NAL_IDR_W_RADL: u8 = 19;
pub(crate) const NAL_IDR_N_LP: u8 = 20;
pub(crate) const NAL_RSV_IRAP_23: u8 = 23;
pub(crate) const NAL_SPS: u8 = 33;
pub(crate) const NAL_PPS: u8 = 34;

#[derive(Debug, Clone, Copy)]
pub(crate) struct NalUnit<'a> {
    pub typ: u8,
    pub payload: &'a [u8],
}

pub(crate) fn parse_nal(nal: &[u8]) -> Result<NalUnit<'_>, Error> {
    if nal.len() < 2 {
        return Err(Error::Invalid("NAL unit shorter than its header"));
    }
    if nal[0] >> 7 != 0 {
        return Err(Error::Invalid("forbidden_zero_bit set"));
    }
    let h = u16::from_be_bytes([nal[0], nal[1]]);
    let tid_plus1 = (h & 7) as u8;
    if tid_plus1 == 0 {
        return Err(Error::Invalid("nuh_temporal_id_plus1 is zero"));
    }
    Ok(NalUnit {
        typ: (h >> 9 & 0x3f) as u8,
        payload: &nal[2..],
    })
}

impl NalUnit<'_> {
    pub fn is_slice(&self) -> bool {
        self.typ < 32
    }
    pub fn is_irap(&self) -> bool {
        (NAL_BLA_W_LP..=NAL_RSV_IRAP_23).contains(&self.typ)
    }
    pub fn is_idr(&self) -> bool {
        self.typ == NAL_IDR_W_RADL || self.typ == NAL_IDR_N_LP
    }
}

/// Divides a sample into NAL units with a big-endian length of
/// `length_size` bytes before each (the `hvcC` framing).
pub fn split_nals(data: &[u8], length_size: usize) -> Result<Vec<&[u8]>, Error> {
    if !matches!(length_size, 1 | 2 | 4) {
        return Err(Error::InvalidValue {
            element: "NAL length size",
            value: length_size as i64,
        });
    }
    let mut out = Vec::new();
    let mut off = 0;
    while off < data.len() {
        if data.len() - off < length_size {
            return Err(Error::Truncated("NAL length prefix"));
        }
        let n = data[off..off + length_size]
            .iter()
            .fold(0usize, |n, &b| n << 8 | usize::from(b));
        off += length_size;
        if n == 0 || n > data.len() - off {
            return Err(Error::InvalidValue {
                element: "NAL length",
                value: n as i64,
            });
        }
        out.push(&data[off..off + n]);
        off += n;
    }
    Ok(out)
}

/// Divides an Annex-B stream at its start codes. The zero bytes before a
/// start code are not part of a unit.
pub fn split_annex_b(data: &[u8]) -> Vec<&[u8]> {
    let mut out = Vec::new();
    let mut start: Option<usize> = None;
    let trimmed = |start: usize, mut end: usize| {
        while end > start && data[end - 1] == 0 {
            end -= 1;
        }
        (end > start).then(|| &data[start..end])
    };
    let mut i = 0;
    while i + 2 < data.len() {
        if data[i] == 0 && data[i + 1] == 0 && data[i + 2] == 1 {
            if let Some(unit) = start.and_then(|s| trimmed(s, i)) {
                out.push(unit);
            }
            start = Some(i + 3);
            i += 3;
            continue;
        }
        i += 1;
    }
    if let Some(unit) = start
        .filter(|&s| s < data.len())
        .and_then(|s| trimmed(s, data.len()))
    {
        out.push(unit);
    }
    out
}

/// Removes the emulation prevention bytes, and gives the offsets (in `p`)
/// of the bytes that were removed.
pub(crate) fn unescape_with_map(p: &[u8]) -> (Vec<u8>, Vec<usize>) {
    let mut out = Vec::with_capacity(p.len());
    let mut removed = Vec::new();
    let mut zeros = 0;
    for (i, &b) in p.iter().enumerate() {
        if zeros >= 2 && b == 3 {
            zeros = 0;
            removed.push(i);
            continue;
        }
        if b == 0 {
            zeros += 1;
        } else {
            zeros = 0;
        }
        out.push(b);
    }
    (out, removed)
}

/// An offset in the escaped bytes as an offset in the unescaped bytes.
pub(crate) fn escaped_to_rbsp(off: usize, removed: &[usize]) -> usize {
    off - removed.iter().filter(|&&r| r < off).count()
}

/// An offset in the unescaped bytes as an offset in the escaped bytes.
pub(crate) fn rbsp_to_escaped(mut off: usize, removed: &[usize]) -> usize {
    for &r in removed {
        if r <= off {
            off += 1;
        }
    }
    off
}

/// Removes the emulation prevention bytes.
pub(crate) fn unescape_rbsp(p: &[u8]) -> std::borrow::Cow<'_, [u8]> {
    let has_ep = (2..p.len()).any(|i| p[i] == 3 && p[i - 1] == 0 && p[i - 2] == 0);
    if !has_ep {
        return std::borrow::Cow::Borrowed(p);
    }
    std::borrow::Cow::Owned(unescape_with_map(p).0)
}
