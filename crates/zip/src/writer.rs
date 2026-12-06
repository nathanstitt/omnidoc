//! A writer of ZIP archives, with the operations that the XLSX editor uses:
//! add a deflated or stored entry, copy an entry from an archive, and write
//! the central directory. There is no ZIP64 and no extra field.

use crate::{crc32, Error, File};

const FILE_HEADER_SIGNATURE: u32 = 0x0403_4b50;
const DIRECTORY_HEADER_SIGNATURE: u32 = 0x0201_4b50;
const DIRECTORY_END_SIGNATURE: u32 = 0x0605_4b50;
const VERSION: u16 = 20;
const FLAG_DATA_DESCRIPTOR: u16 = 0x8;
const FLAG_UTF8: u16 = 0x800;
const METHOD_STORE: u16 = 0;
const METHOD_DEFLATE: u16 = 8;

/// Writes the entries of an archive in order, then the central directory.
#[derive(Default)]
pub struct Writer {
    out: Vec<u8>,
    directory: Vec<u8>,
    entries: usize,
}

struct Entry<'n> {
    name: &'n [u8],
    flags: u16,
    method: u16,
    time: u16,
    date: u16,
    crc32: u32,
    compressed: u64,
    uncompressed: u64,
}

fn put16(b: &mut Vec<u8>, v: u16) {
    b.extend_from_slice(&v.to_le_bytes());
}

fn put32(b: &mut Vec<u8>, v: u32) {
    b.extend_from_slice(&v.to_le_bytes());
}

/// The MS-DOS time and date of a moment. Each field is clamped to the
/// range that its bits hold: a year before 1980 counts as 1980 and one
/// after 2107 as 2107, a month as 1 to 12, a day as 1 to 31, an hour as 0
/// to 23, a minute and a second as 0 to 59.
pub fn dos_time(year: u16, month: u16, day: u16, hour: u16, min: u16, sec: u16) -> (u16, u16) {
    let date =
        day.clamp(1, 31) | (month.clamp(1, 12) << 5) | ((year.clamp(1980, 2107) - 1980) << 9);
    let time = (sec.min(59) / 2) | (min.min(59) << 5) | (hour.min(23) << 11);
    (time, date)
}

impl Writer {
    pub fn new() -> Writer {
        Writer::default()
    }

    /// Adds an entry with `data` deflated. A name that is UTF-8 and not
    /// ASCII sets the UTF-8 flag.
    pub fn add_deflated(
        &mut self,
        name: &[u8],
        data: &[u8],
        time: u16,
        date: u16,
    ) -> Result<(), Error> {
        let packed = miniz_oxide::deflate::compress_to_vec(data, 6);
        let flags = if !name.is_ascii() && std::str::from_utf8(name).is_ok() {
            FLAG_UTF8
        } else {
            0
        };
        self.entry(
            &Entry {
                name,
                flags,
                method: METHOD_DEFLATE,
                time,
                date,
                crc32: crc32::checksum(data),
                compressed: packed.len() as u64,
                uncompressed: data.len() as u64,
            },
            &packed,
        )
    }

    /// Adds an entry with `data` stored as it is (the EPUB `mimetype`
    /// entry).
    pub fn add_stored(
        &mut self,
        name: &[u8],
        data: &[u8],
        time: u16,
        date: u16,
    ) -> Result<(), Error> {
        let flags = if !name.is_ascii() && std::str::from_utf8(name).is_ok() {
            FLAG_UTF8
        } else {
            0
        };
        self.entry(
            &Entry {
                name,
                flags,
                method: METHOD_STORE,
                time,
                date,
                crc32: crc32::checksum(data),
                compressed: data.len() as u64,
                uncompressed: data.len() as u64,
            },
            data,
        )
    }

    /// Adds the entry `f` with its stored bytes (from `Archive::raw` or
    /// `OwnedArchive::raw`), not decompressed. The data descriptor flag is
    /// cleared, because the header holds the sizes and the CRC.
    pub fn copy(&mut self, f: &File, raw: &[u8]) -> Result<(), Error> {
        self.entry(
            &Entry {
                name: &f.name,
                flags: f.flags & !FLAG_DATA_DESCRIPTOR,
                method: f.method,
                time: f.modified_time,
                date: f.modified_date,
                crc32: f.crc32,
                compressed: raw.len() as u64,
                uncompressed: f.uncompressed_size,
            },
            raw,
        )
    }

    fn entry(&mut self, e: &Entry, body: &[u8]) -> Result<(), Error> {
        let offset = self.out.len() as u64;
        let fits = |v: u64| v < u64::from(u32::MAX);
        if !fits(offset) || !fits(e.compressed) || !fits(e.uncompressed) || self.entries >= 0xFFFF {
            return Err(Error::TooLarge);
        }
        let name_len = u16::try_from(e.name.len()).map_err(|_| Error::TooLarge)?;
        let head = |b: &mut Vec<u8>| {
            put16(b, e.flags);
            put16(b, e.method);
            put16(b, e.time);
            put16(b, e.date);
            put32(b, e.crc32);
            put32(b, e.compressed as u32);
            put32(b, e.uncompressed as u32);
            put16(b, name_len);
            put16(b, 0); // extra length
        };
        put32(&mut self.out, FILE_HEADER_SIGNATURE);
        put16(&mut self.out, VERSION);
        head(&mut self.out);
        self.out.extend_from_slice(e.name);
        self.out.extend_from_slice(body);

        let d = &mut self.directory;
        put32(d, DIRECTORY_HEADER_SIGNATURE);
        put16(d, VERSION);
        put16(d, VERSION);
        head(d);
        put16(d, 0); // comment length
        put16(d, 0); // disk number
        put16(d, 0); // internal attributes
        put32(d, 0); // external attributes
        put32(d, offset as u32);
        d.extend_from_slice(e.name);
        self.entries += 1;
        Ok(())
    }

    /// Writes the central directory and its end record, and returns the
    /// archive bytes.
    pub fn finish(mut self) -> Result<Vec<u8>, Error> {
        let offset = self.out.len() as u64;
        let size = self.directory.len() as u64;
        if offset + size >= u64::from(u32::MAX) {
            return Err(Error::TooLarge);
        }
        self.out.extend_from_slice(&self.directory);
        put32(&mut self.out, DIRECTORY_END_SIGNATURE);
        put16(&mut self.out, 0);
        put16(&mut self.out, 0);
        put16(&mut self.out, self.entries as u16);
        put16(&mut self.out, self.entries as u16);
        put32(&mut self.out, size as u32);
        put32(&mut self.out, offset as u32);
        put16(&mut self.out, 0); // comment length
        Ok(self.out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Archive;

    // A field out of its range is clamped; it does not carry into, or wrap
    // over, the bits of the next field.
    #[test]
    fn dos_time_fields_stay_in_their_bits() {
        assert_eq!(dos_time(2000, 1, 1, 0, 0, 0), (0, (20 << 9) | (1 << 5) | 1));
        assert_eq!(
            dos_time(2107, 12, 31, 23, 59, 59),
            ((23 << 11) | (59 << 5) | 29, (127 << 9) | (12 << 5) | 31)
        );
        assert_eq!(
            dos_time(u16::MAX, u16::MAX, u16::MAX, u16::MAX, u16::MAX, u16::MAX),
            dos_time(2107, 12, 31, 23, 59, 59)
        );
        assert_eq!(dos_time(1900, 0, 0, 0, 0, 0), dos_time(1980, 1, 1, 0, 0, 0));
    }

    #[test]
    fn round_trip() {
        let mut w = Writer::new();
        let (t, d) = dos_time(2000, 1, 1, 0, 0, 0);
        w.add_deflated(b"a.xml", b"<a/>", t, d).unwrap();
        w.add_deflated("é.txt".as_bytes(), &[b'x'; 5000], t, d)
            .unwrap();
        let first = w.finish().unwrap();
        let a = Archive::new(&first).unwrap();
        let mut w = Writer::new();
        w.copy(&a.files[1], a.raw(&a.files[1]).unwrap()).unwrap();
        w.add_deflated(b"b", b"", t, d).unwrap();
        let second = w.finish().unwrap();
        let b = Archive::new(&second).unwrap();
        assert_eq!(b.files.len(), 2);
        assert_eq!(b.files[0].name, "é.txt".as_bytes());
        assert_eq!(b.read(&b.files[0], 1 << 20).unwrap(), vec![b'x'; 5000]);
        assert_eq!(b.read(&b.files[1], 1 << 20).unwrap(), b"");
        assert_eq!((b.files[0].modified_time, b.files[0].modified_date), (t, d));
        assert_eq!(a.read(&a.files[0], 1 << 20).unwrap(), b"<a/>");
    }

    #[test]
    fn stored() {
        let mut w = Writer::new();
        let (t, d) = dos_time(2000, 1, 1, 0, 0, 0);
        w.add_stored(b"mimetype", b"application/epub+zip", t, d)
            .unwrap();
        let out = w.finish().unwrap();
        // The bytes follow the 30-byte local header and the name.
        assert_eq!(&out[38..58], b"application/epub+zip");
        let a = Archive::new(&out).unwrap();
        assert_eq!(a.files[0].method, 0);
        assert_eq!(
            a.read(&a.files[0], 1 << 10).unwrap(),
            b"application/epub+zip"
        );
    }
}
