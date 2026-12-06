//! The start of a gzip stream, as Go `compress/gzip` reads it. Only the
//! format sniff uses it.

use omnidoc_zip::crc32;
use omnidoc_zip::inflate::{inflate, End};

const FLAG_HDR_CRC: u8 = 1 << 1;
const FLAG_EXTRA: u8 = 1 << 2;
const FLAG_NAME: u8 = 1 << 3;
const FLAG_COMMENT: u8 = 1 << 4;

/// Reads the header of one member at `data`; returns the length of the
/// header, or `None` on a Go error.
fn header(data: &[u8]) -> Option<usize> {
    if data.len() < 10 || data[0] != 0x1f || data[1] != 0x8b || data[2] != 8 {
        return None;
    }
    let flags = data[3];
    let mut pos = 10;
    if flags & FLAG_EXTRA != 0 {
        let n = usize::from(u16::from_le_bytes(data.get(pos..pos + 2)?.try_into().ok()?));
        pos += 2;
        data.get(pos..pos + n)?;
        pos += n;
    }
    for flag in [FLAG_NAME, FLAG_COMMENT] {
        if flags & flag != 0 {
            // Go reads a string into a 512-byte buffer, with the NUL.
            let rest = data.get(pos..)?;
            let nul = rest.iter().take(512).position(|&b| b == 0)?;
            pos += nul + 1;
        }
    }
    if flags & FLAG_HDR_CRC != 0 {
        let want = u16::from_le_bytes(data.get(pos..pos + 2)?.try_into().ok()?);
        if want != crc32::checksum(&data[..pos]) as u16 {
            return None;
        }
        pos += 2;
    }
    Some(pos)
}

/// Go `io.ReadAll(io.LimitReader(gzipReader, limit))` after a successful
/// `gzip.NewReader`: the bytes read before the limit, the end, or an error.
/// `None` when `NewReader` fails.
pub(crate) fn prefix(data: &[u8], limit: usize) -> Option<Vec<u8>> {
    let mut pos = header(data)?;
    let mut out = Vec::new();
    loop {
        let want = (limit - out.len()) as u64;
        let (mut got, end) = inflate(&data[pos..], want);
        let fresh = got.len();
        out.append(&mut got);
        let End::Stream { consumed } = end else {
            // The limit, or an error: either ends the read.
            return Some(out);
        };
        pos += consumed;
        let Some((digest, size)) = trailer_at(data, pos) else {
            return Some(out);
        };
        let member = &out[out.len() - fresh..];
        if digest != crc32::checksum(member) || size != member.len() as u32 {
            return Some(out);
        }
        pos += 8;
        // The next member, if any (Go reads streams one after another).
        match header(&data[pos..]) {
            Some(n) => pos += n,
            None => return Some(out),
        }
        if out.len() >= limit {
            return Some(out);
        }
    }
}

/// The CRC-32 and the size of the member trailer at `pos`; `None` if fewer
/// than 8 bytes are left.
fn trailer_at(data: &[u8], pos: usize) -> Option<(u32, u32)> {
    let t = data.get(pos..)?.first_chunk::<8>()?;
    Some((
        u32::from_le_bytes([t[0], t[1], t[2], t[3]]),
        u32::from_le_bytes([t[4], t[5], t[6], t[7]]),
    ))
}

/// A gzip stream that cannot be read: the fault in the header of the first
/// member, or in the data after it.
#[derive(Debug, thiserror::Error)]
pub(crate) enum GzipError {
    #[error("gzip header")]
    Header(#[source] Fault),
    #[error("gzip data")]
    Data(#[source] Fault),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub(crate) enum Fault {
    #[error("no data")]
    Empty,
    #[error("data is cut")]
    Cut,
    #[error("invalid gzip header")]
    BadHeader,
    #[error("corrupt deflate data")]
    Corrupt,
    #[error("checksum mismatch")]
    Checksum,
}

/// Go `readHeader` with its errors. `Ok(None)` is the clean end of the
/// stream (no byte left: Go `io.EOF`).
fn read_header(data: &[u8]) -> Result<Option<usize>, Fault> {
    if data.is_empty() {
        return Ok(None);
    }
    if data.len() < 10 {
        return Err(Fault::Cut);
    }
    if data[0] != 0x1f || data[1] != 0x8b || data[2] != 8 {
        return Err(Fault::BadHeader);
    }
    let flags = data[3];
    let mut pos = 10;
    let take = |pos: usize, n: usize| data.get(pos..pos + n).ok_or(Fault::Cut);
    let u16_at = |pos: usize| {
        data.get(pos..)
            .and_then(|d| d.first_chunk::<2>())
            .map(|b| u16::from_le_bytes(*b))
            .ok_or(Fault::Cut)
    };
    if flags & FLAG_EXTRA != 0 {
        let n = usize::from(u16_at(pos)?);
        pos += 2;
        take(pos, n)?;
        pos += n;
    }
    for flag in [FLAG_NAME, FLAG_COMMENT] {
        if flags & flag != 0 {
            let rest = &data[pos..];
            match rest.iter().take(512).position(|&b| b == 0) {
                Some(nul) => pos += nul + 1,
                None if rest.len() >= 512 => return Err(Fault::BadHeader),
                None => return Err(Fault::Cut),
            }
        }
    }
    if flags & FLAG_HDR_CRC != 0 {
        let want = u16_at(pos)?;
        if want != crc32::checksum(&data[..pos]) as u16 {
            return Err(Fault::BadHeader);
        }
        pos += 2;
    }
    Ok(Some(pos))
}

/// Go `gzip.NewReader` and then `io.ReadAll(io.LimitReader(r, limit))`:
/// every member, one after another. The text of a corrupt deflate stream
/// has no offset (see `omnidoc_zip`).
pub(crate) fn read_all(data: &[u8], limit: usize) -> Result<Vec<u8>, GzipError> {
    let mut pos = match read_header(data) {
        Ok(Some(n)) => n,
        Ok(None) => return Err(GzipError::Header(Fault::Empty)),
        Err(fault) => return Err(GzipError::Header(fault)),
    };
    let mut out = Vec::new();
    loop {
        let want = (limit - out.len()) as u64;
        let (mut got, end) = inflate(&data[pos..], want);
        let fresh = got.len();
        out.append(&mut got);
        let consumed = match end {
            End::Stream { consumed } => consumed,
            End::Full => return Ok(out),
            End::Truncated => return Err(GzipError::Data(Fault::Cut)),
            End::Corrupt => return Err(GzipError::Data(Fault::Corrupt)),
        };
        pos += consumed;
        let Some((digest, size)) = trailer_at(data, pos) else {
            return Err(GzipError::Data(Fault::Cut));
        };
        let member = &out[out.len() - fresh..];
        if digest != crc32::checksum(member) || size != member.len() as u32 {
            return Err(GzipError::Data(Fault::Checksum));
        }
        pos += 8;
        match read_header(&data[pos..]) {
            Ok(Some(n)) => pos += n,
            Ok(None) => return Ok(out),
            Err(fault) => return Err(GzipError::Data(fault)),
        }
        if out.len() >= limit {
            return Ok(out);
        }
    }
}
