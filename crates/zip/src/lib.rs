//! A reader of ZIP archives: the file list, and the content of an entry up
//! to a limit. Stored and deflated entries; ZIP64; data descriptors; a
//! prefix before the archive. Also the slash-separated paths of entry names
//! ([`path`]).

pub mod crc32;
pub mod inflate;
pub mod path;
mod writer;

pub use writer::{dos_time, Writer};

use inflate::End;

/// An error of the ZIP reader or writer.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// The data is not a ZIP archive, or its directory is malformed.
    #[error("not a valid zip archive")]
    Format,
    /// An entry uses a compression method other than stored or deflate.
    #[error("unsupported compression method")]
    Algorithm,
    /// The CRC-32 or the size of an entry does not match its data.
    #[error("checksum mismatch")]
    Checksum,
    /// The data ends inside a header or an entry.
    #[error("unexpected end of data")]
    UnexpectedEof,
    /// A read starts at the end of the data.
    #[error("end of data")]
    Eof,
    /// The comment length of the end record overruns the data.
    #[error("invalid comment length")]
    InvalidComment,
    /// A read at a negative offset.
    #[error("negative offset")]
    NegativeOffset,
    /// A deflate stream is corrupt.
    #[error("corrupt deflate stream")]
    Corrupt,
    /// An archive to write that needs ZIP64 (an offset or a size over 4
    /// GiB, or more than 65535 entries), which the writer does not write.
    #[error("archive needs zip64")]
    TooLarge,
}

const FILE_HEADER_SIGNATURE: u32 = 0x0403_4b50;
const DIRECTORY_HEADER_SIGNATURE: u32 = 0x0201_4b50;
const DIRECTORY64_LOC_SIGNATURE: u32 = 0x0706_4b50;
const DIRECTORY64_END_SIGNATURE: u32 = 0x0606_4b50;
const DATA_DESCRIPTOR_SIGNATURE: u32 = 0x0807_4b50;
const FILE_HEADER_LEN: usize = 30;
const DIRECTORY_HEADER_LEN: usize = 46;
const DIRECTORY_END_LEN: usize = 22;
const DATA_DESCRIPTOR_LEN: usize = 16;
const DIRECTORY64_LOC_LEN: usize = 20;
const DIRECTORY64_END_LEN: usize = 56;
const ZIP64_EXTRA_ID: u16 = 0x0001;

/// One entry of the central directory.
#[derive(Debug, Clone)]
pub struct File {
    /// The name, as bytes, because a name need not be UTF-8.
    pub name: Vec<u8>,
    pub method: u16,
    pub flags: u16,
    pub crc32: u32,
    /// The MS-DOS modification time and date.
    pub modified_time: u16,
    pub modified_date: u16,
    pub compressed_size: u64,
    pub uncompressed_size: u64,
    header_offset: i64,
}

/// An open archive.
pub struct Archive<'a> {
    data: &'a [u8],
    pub files: Vec<File>,
    pub comment: Vec<u8>,
}

/// A little-endian reader of a slice.
struct Buf<'b>(&'b [u8]);

impl<'b> Buf<'b> {
    fn take(&mut self, n: usize) -> &'b [u8] {
        let (head, tail) = self.0.split_at(n);
        self.0 = tail;
        head
    }
    /// The next `N` bytes. The callers check the length of the buffer
    /// first; a short buffer panics, as `take` does.
    fn array<const N: usize>(&mut self) -> [u8; N] {
        let (head, tail) = self
            .0
            .split_first_chunk::<N>()
            .expect("the length of the buffer is checked");
        self.0 = tail;
        *head
    }
    fn u16(&mut self) -> u16 {
        u16::from_le_bytes(self.array())
    }
    fn u32(&mut self) -> u32 {
        u32::from_le_bytes(self.array())
    }
    fn u64(&mut self) -> u64 {
        u64::from_le_bytes(self.array())
    }
}

/// The `n` bytes at `off`: all of them, or `Eof`.
fn read_at(data: &[u8], off: i64, n: usize) -> Result<&[u8], Error> {
    if off < 0 {
        return Err(Error::NegativeOffset);
    }
    let off = usize::try_from(off).unwrap_or(usize::MAX);
    match off.checked_add(n) {
        Some(end) if end <= data.len() => Ok(&data[off..end]),
        _ => Err(Error::Eof),
    }
}

/// A sequential reader of full reads: `Eof` at the end of the data,
/// `UnexpectedEof` when the data ends inside a read.
struct Seq<'b> {
    data: &'b [u8],
    pos: usize,
}

impl<'b> Seq<'b> {
    fn read_full(&mut self, n: usize) -> Result<&'b [u8], Error> {
        let left = self.data.len() - self.pos;
        if left == 0 && n > 0 {
            return Err(Error::Eof);
        }
        if left < n {
            self.pos = self.data.len();
            return Err(Error::UnexpectedEof);
        }
        let b = &self.data[self.pos..self.pos + n];
        self.pos += n;
        Ok(b)
    }
}

struct DirectoryEnd {
    directory_records: u64,
    directory_size: u64,
    directory_offset: u64,
    comment: Vec<u8>,
}

fn read_directory_header(r: &mut Seq) -> Result<File, Error> {
    let mut b = Buf(r.read_full(DIRECTORY_HEADER_LEN)?);
    if b.u32() != DIRECTORY_HEADER_SIGNATURE {
        return Err(Error::Format);
    }
    b.take(4); // creator and reader versions
    let flags = b.u16();
    let method = b.u16();
    let modified_time = b.u16();
    let modified_date = b.u16();
    let crc32 = b.u32();
    let compressed = b.u32();
    let uncompressed = b.u32();
    let name_len = usize::from(b.u16());
    let extra_len = usize::from(b.u16());
    let comment_len = usize::from(b.u16());
    b.take(8); // disk number, internal and external attributes
    let mut header_offset = i64::from(b.u32());
    let d = r.read_full(name_len + extra_len + comment_len)?;
    let mut f = File {
        name: d[..name_len].to_vec(),
        method,
        flags,
        crc32,
        modified_time,
        modified_date,
        compressed_size: u64::from(compressed),
        uncompressed_size: u64::from(uncompressed),
        header_offset: 0,
    };
    let mut extra = Buf(&d[name_len..name_len + extra_len]);
    while extra.0.len() >= 4 {
        let tag = extra.u16();
        let size = usize::from(extra.u16());
        if extra.0.len() < size {
            break;
        }
        let mut field = Buf(extra.take(size));
        if tag != ZIP64_EXTRA_ID {
            // The time fields only change the modification time.
            continue;
        }
        if uncompressed == u32::MAX {
            if field.0.len() < 8 {
                return Err(Error::Format);
            }
            f.uncompressed_size = field.u64();
        }
        if compressed == u32::MAX {
            if field.0.len() < 8 {
                return Err(Error::Format);
            }
            f.compressed_size = field.u64();
        }
        if header_offset == i64::from(u32::MAX) {
            if field.0.len() < 8 {
                return Err(Error::Format);
            }
            header_offset = i64::try_from(field.u64()).map_err(|_| Error::Format)?;
        }
    }
    f.header_offset = header_offset;
    Ok(f)
}

/// The position of the last end-of-central-directory record in `b`.
fn find_signature_in_block(b: &[u8]) -> Option<usize> {
    let last = b.len().checked_sub(DIRECTORY_END_LEN)?;
    (0..=last).rev().find_map(|i| {
        if b[i..i + 4] != [b'P', b'K', 5, 6] {
            return None;
        }
        let n = usize::from(b[i + DIRECTORY_END_LEN - 2])
            | usize::from(b[i + DIRECTORY_END_LEN - 1]) << 8;
        // A comment that runs past the block ends the search with no result.
        Some((n + DIRECTORY_END_LEN + i <= b.len()).then_some(i))
    })?
}

fn read_directory_end(data: &[u8]) -> Result<(DirectoryEnd, i64), Error> {
    let size = i64::try_from(data.len()).map_err(|_| Error::Format)?;
    let mut found = None;
    for (i, block) in [1024usize, 65 * 1024].into_iter().enumerate() {
        let len = block.min(data.len());
        let start = data.len() - len;
        let buf = &data[start..];
        if let Some(p) = find_signature_in_block(buf) {
            found = Some((buf, p, start + p));
            break;
        }
        if i == 1 || len == data.len() {
            return Err(Error::Format);
        }
    }
    let (buf, p, end) = found.ok_or(Error::Format)?;
    let mut end_offset = i64::try_from(end).map_err(|_| Error::Format)?;
    let mut b = Buf(&buf[p + 4..]);
    b.take(4); // disk numbers
    b.u16(); // records on this disk
    let mut d = DirectoryEnd {
        directory_records: u64::from(b.u16()),
        directory_size: u64::from(b.u32()),
        directory_offset: u64::from(b.u32()),
        comment: Vec::new(),
    };
    let comment_len = usize::from(b.u16());
    if comment_len > b.0.len() {
        return Err(Error::InvalidComment);
    }
    d.comment = b.0[..comment_len].to_vec();
    if d.directory_records == 0xffff
        || d.directory_size == 0xffff_ffff
        || d.directory_offset == 0xffff_ffff
    {
        if let Some(p) = find_directory64_end(data, end_offset)? {
            end_offset = p;
            read_directory64_end(data, p, &mut d)?;
        }
    }
    let dir_size = i64::try_from(d.directory_size).map_err(|_| Error::Format)?;
    let dir_offset = i64::try_from(d.directory_offset).map_err(|_| Error::Format)?;
    // The directory ends where the end record starts, so the bytes before
    // the archive are `base`. Offsets that do not fit an `i64` cannot
    // describe the data.
    let mut base = end_offset
        .checked_sub(dir_size)
        .and_then(|b| b.checked_sub(dir_offset))
        .ok_or(Error::Format)?;
    let o = end_offset - dir_size;
    if o < 0 || o >= size {
        return Err(Error::Format);
    }
    if base > 0 {
        // A prefix before the archive, or offsets that already count it.
        if let Some(off) = usize::try_from(dir_offset)
            .ok()
            .filter(|&o| o <= data.len())
        {
            let mut seq = Seq { data, pos: off };
            if read_directory_header(&mut seq).is_ok() {
                base = 0;
            }
        }
    }
    Ok((d, base))
}

fn find_directory64_end(data: &[u8], end_offset: i64) -> Result<Option<i64>, Error> {
    let loc = end_offset - DIRECTORY64_LOC_LEN as i64;
    if loc < 0 {
        return Ok(None);
    }
    let mut b = Buf(read_at(data, loc, DIRECTORY64_LOC_LEN)?);
    if b.u32() != DIRECTORY64_LOC_SIGNATURE || b.u32() != 0 {
        return Ok(None);
    }
    let p = b.u64();
    if b.u32() != 1 {
        return Ok(None);
    }
    Ok(Some(i64::try_from(p).map_err(|_| Error::Format)?))
}

fn read_directory64_end(data: &[u8], offset: i64, d: &mut DirectoryEnd) -> Result<(), Error> {
    let mut b = Buf(read_at(data, offset, DIRECTORY64_END_LEN)?);
    if b.u32() != DIRECTORY64_END_SIGNATURE {
        return Err(Error::Format);
    }
    b.take(12 + 8 + 8); // record size, versions, disk numbers, records on this disk
    d.directory_records = b.u64();
    d.directory_size = b.u64();
    d.directory_offset = b.u64();
    Ok(())
}

impl<'a> Archive<'a> {
    /// Opens an archive: reads the end record and the central directory.
    pub fn new(data: &'a [u8]) -> Result<Archive<'a>, Error> {
        let (end, base) = read_directory_end(data)?;
        // `read_directory_end` checked that the start is in the data.
        let start = i64::try_from(end.directory_offset)
            .ok()
            .and_then(|o| o.checked_add(base))
            .and_then(|s| usize::try_from(s).ok())
            .ok_or(Error::Format)?;
        let mut seq = Seq { data, pos: start };
        let mut files = Vec::new();
        let err = loop {
            match read_directory_header(&mut seq) {
                Ok(mut f) => {
                    f.header_offset = f.header_offset.checked_add(base).ok_or(Error::Format)?;
                    files.push(f);
                }
                Err(e @ (Error::Format | Error::UnexpectedEof)) => break e,
                Err(e) => return Err(e),
            }
        };
        // Only the low 16 bits of the count are compared, so an archive of
        // more than 65535 entries without ZIP64 opens.
        if files.len() as u16 != end.directory_records as u16 {
            return Err(err);
        }
        Ok(Archive {
            data,
            files,
            comment: end.comment,
        })
    }

    /// The content of an entry, at most `limit` bytes. A read that stops
    /// at the limit does not check the CRC.
    pub fn read(&self, f: &File, limit: u64) -> Result<Vec<u8>, Error> {
        read_partial(self.data, f, limit).map_err(|(_, e)| e)
    }

    /// As `read`, and on an error the bytes read before it.
    pub fn read_partial(&self, f: &File, limit: u64) -> Result<Vec<u8>, (Vec<u8>, Error)> {
        read_partial(self.data, f, limit)
    }

    /// The stored bytes of an entry, not decompressed.
    pub fn raw(&self, f: &File) -> Result<&'a [u8], Error> {
        raw(self.data, f)
    }
}

/// An archive that owns its bytes (for an editor that keeps its input).
/// The default is an archive with no entries.
#[derive(Default)]
pub struct OwnedArchive {
    data: Vec<u8>,
    pub files: Vec<File>,
}

impl OwnedArchive {
    /// Opens an archive over bytes that the archive keeps.
    pub fn new(data: Vec<u8>) -> Result<OwnedArchive, Error> {
        let files = Archive::new(&data)?.files;
        Ok(OwnedArchive { data, files })
    }

    pub fn read(&self, f: &File, limit: u64) -> Result<Vec<u8>, Error> {
        read_partial(&self.data, f, limit).map_err(|(_, e)| e)
    }

    pub fn raw(&self, f: &File) -> Result<&[u8], Error> {
        raw(&self.data, f)
    }
}

fn raw<'d>(data: &'d [u8], f: &File) -> Result<&'d [u8], Error> {
    section(data, find_body_offset(data, f)?, f.compressed_size)
}

fn read_partial(data: &[u8], f: &File, limit: u64) -> Result<Vec<u8>, (Vec<u8>, Error)> {
    let start = find_body_offset(data, f).map_err(|e| (Vec::new(), e))?;
    if f.name.ends_with(b"/") {
        return if f.uncompressed_size != 0 {
            Err((Vec::new(), Error::Format))
        } else {
            Ok(Vec::new())
        };
    }
    if f.method != 0 && f.method != 8 {
        return Err((Vec::new(), Error::Algorithm));
    }
    let body_data = section(data, start, f.compressed_size).map_err(|e| (Vec::new(), e))?;
    let u = f.uncompressed_size;
    // Stop at the limit, or one byte past the declared size, so that a body
    // longer than its declared size is found.
    let want = limit.min(u.saturating_add(1));
    let (out, end) = if f.method == 0 {
        let n = (body_data.len() as u64).min(want) as usize;
        (body_data[..n].to_vec(), End::Stream { consumed: n })
    } else {
        inflate::inflate(body_data, want)
    };
    let got = out.len() as u64;
    if got > u {
        return Err((Vec::new(), Error::Format));
    }
    if got == limit {
        return Ok(out);
    }
    match end {
        End::Corrupt => return Err((out, Error::Corrupt)),
        End::Truncated => return Err((out, Error::UnexpectedEof)),
        End::Stream { .. } | End::Full => {}
    }
    if got != u {
        return Err((out, Error::UnexpectedEof));
    }
    let sum = crc32::checksum(&out);
    if f.flags & 0x8 != 0 {
        let desc = section(
            data,
            start.saturating_add_unsigned(f.compressed_size),
            DATA_DESCRIPTOR_LEN as u64,
        );
        match desc.and_then(|d| read_data_descriptor(d, f)) {
            Err(e) => return Err((out, e)),
            Ok(()) if sum != f.crc32 => return Err((out, Error::Checksum)),
            Ok(()) => {}
        }
    } else if f.crc32 != 0 && sum != f.crc32 {
        return Err((out, Error::Checksum));
    }
    Ok(out)
}

/// The offset of the data of an entry: after its local header, name and
/// extra field.
fn find_body_offset(data: &[u8], f: &File) -> Result<i64, Error> {
    let mut b = Buf(read_at(data, f.header_offset, FILE_HEADER_LEN)?);
    if b.u32() != FILE_HEADER_SIGNATURE {
        return Err(Error::Format);
    }
    b.take(22);
    let name_len = i64::from(b.u16());
    let extra_len = i64::from(b.u16());
    // The header is in the data, so the sum is at most the data length
    // plus 30 + 2 × 65535.
    f.header_offset
        .checked_add(FILE_HEADER_LEN as i64 + name_len + extra_len)
        .ok_or(Error::Format)
}

/// The `n` bytes at `off`, cut at the end of the data (also when the end
/// offset is past `i64::MAX`).
fn section(data: &[u8], off: i64, n: u64) -> Result<&[u8], Error> {
    let limit = off.saturating_add_unsigned(n);
    if off >= limit {
        return Ok(&[]);
    }
    if off < 0 {
        return Err(Error::NegativeOffset);
    }
    let clamp = |v: i64| usize::try_from(v).unwrap_or(usize::MAX).min(data.len());
    let start = clamp(off);
    Ok(&data[start..clamp(limit).max(start)])
}

/// Reads a data descriptor, with or without its signature. The CRC of the
/// descriptor must be the CRC of the central directory.
fn read_data_descriptor(desc: &[u8], f: &File) -> Result<(), Error> {
    let mut r = Seq { data: desc, pos: 0 };
    let first = Buf(r.read_full(4).map_err(eof_unexpected)?).u32();
    let crc = if first == DATA_DESCRIPTOR_SIGNATURE {
        Buf(r.read_full(4).map_err(eof_unexpected)?).u32()
    } else {
        // No signature: the first 4 bytes are the CRC.
        r.read_full(8).map_err(eof_unexpected)?;
        first
    };
    if crc != f.crc32 {
        return Err(Error::Checksum);
    }
    Ok(())
}

fn eof_unexpected(e: Error) -> Error {
    match e {
        Error::Eof => Error::UnexpectedEof,
        e => e,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An archive of one stored entry `a` ("hi"). With `zip64_offset`, the
    /// header offset of the directory entry is 0xFFFFFFFF and the ZIP64
    /// extra field holds the value.
    fn one_entry(zip64_offset: Option<u64>) -> Vec<u8> {
        let crc = crc32::checksum(b"hi");
        let mut out = Vec::new();
        out.extend_from_slice(&FILE_HEADER_SIGNATURE.to_le_bytes());
        out.extend_from_slice(&[20, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&2u32.to_le_bytes());
        out.extend_from_slice(&2u32.to_le_bytes());
        out.extend_from_slice(&[1, 0, 0, 0]);
        out.extend_from_slice(b"ahi");
        let dir = out.len();
        let extra: Vec<u8> = match zip64_offset {
            Some(v) => [&[1, 0, 8, 0][..], &v.to_le_bytes()].concat(),
            None => Vec::new(),
        };
        out.extend_from_slice(&DIRECTORY_HEADER_SIGNATURE.to_le_bytes());
        out.extend_from_slice(&[20, 0, 20, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&2u32.to_le_bytes());
        out.extend_from_slice(&2u32.to_le_bytes());
        let extra_len = u8::try_from(extra.len()).unwrap();
        out.extend_from_slice(&[1, 0, extra_len, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        let offset = if zip64_offset.is_some() { u32::MAX } else { 0 };
        out.extend_from_slice(&offset.to_le_bytes());
        out.push(b'a');
        out.extend_from_slice(&extra);
        let dir_len = u32::try_from(out.len() - dir).unwrap();
        out.extend_from_slice(b"PK\x05\x06\0\0\0\0\x01\0\x01\0");
        out.extend_from_slice(&dir_len.to_le_bytes());
        out.extend_from_slice(&u32::try_from(dir).unwrap().to_le_bytes());
        out.extend_from_slice(&[0, 0]);
        out
    }

    // A ZIP64 offset is an unsigned 64-bit value (APPNOTE 4.5.3). One past
    // the largest offset that the reader can hold (`i64::MAX`) is a
    // malformed directory, not an offset that wraps to a negative number.
    #[test]
    fn zip64_offset_past_the_limit_is_a_format_error() {
        for data in [one_entry(None), one_entry(Some(0))] {
            let a = Archive::new(&data).unwrap();
            assert_eq!(a.read(&a.files[0], 10).unwrap(), b"hi");
        }
        for v in [1u64 << 63, u64::MAX] {
            assert_eq!(
                Archive::new(&one_entry(Some(v))).err(),
                Some(Error::Format),
                "{v}"
            );
        }
    }

    #[test]
    fn not_a_zip() {
        assert_eq!(Archive::new(b"").err(), Some(Error::Format));
        assert_eq!(
            Archive::new(b"PK\x03\x04 not really").err(),
            Some(Error::Format)
        );
    }

    #[test]
    fn empty_archive() {
        let mut data = b"PK\x05\x06".to_vec();
        data.extend_from_slice(&[0; 18]);
        let a = Archive::new(&data).unwrap();
        assert!(a.files.is_empty());
    }
}
