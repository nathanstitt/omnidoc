//! SFNT container helpers: read the table directory and build an SFNT from
//! tables.

use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::Arc;

pub(crate) const SIG_TRUETYPE: u32 = 0x0001_0000;
pub(crate) const SIG_TRUE: u32 = 0x7472_7565; // "true"
pub(crate) const SIG_OTTO: u32 = 0x4F54_544F;
pub(crate) const SIG_TTCF: u32 = 0x7474_6366;
pub(crate) const SIG_WOFF: u32 = 0x774F_4646;
pub(crate) const SIG_WOFF2: u32 = 0x774F_4632;

/// The tables of an SFNT by tag, in tag order.
pub type SfntTables<'a> = BTreeMap<[u8; 4], &'a [u8]>;

pub(crate) fn signature(data: &[u8]) -> Option<u32> {
    data.first_chunk::<4>().map(|b| u32::from_be_bytes(*b))
}

fn be16(data: &[u8], at: usize) -> usize {
    usize::from(u16::from_be_bytes([data[at], data[at + 1]]))
}

fn be32(data: &[u8], at: usize) -> u32 {
    u32::from_be_bytes([data[at], data[at + 1], data[at + 2], data[at + 3]])
}

/// The tables of a single-face SFNT, by tag, and the flavor. `None` if the
/// directory is truncated or a table is out of range.
pub fn parse_sfnt_tables(data: &[u8]) -> Option<(SfntTables<'_>, u32)> {
    if data.len() < 12 {
        return None;
    }
    let mut tables = BTreeMap::new();
    for i in 0..be16(data, 4) {
        let rec = 12 + 16 * i;
        if rec + 16 > data.len() {
            return None;
        }
        let tag = [data[rec], data[rec + 1], data[rec + 2], data[rec + 3]];
        let (off, len) = (be32(data, rec + 8) as usize, be32(data, rec + 12) as usize);
        tables.insert(tag, data.get(off..off.checked_add(len)?)?);
    }
    Some((tables, be32(data, 0)))
}

/// The tables of the first face of an SFNT or a collection. A collection
/// header that cannot be read is treated as a single-face SFNT.
pub(crate) fn first_face_tables(data: &[u8]) -> Option<SfntTables<'_>> {
    first_face_table_ranges(data)?
        .into_iter()
        .map(|(tag, range)| Some((tag, data.get(range)?)))
        .collect()
}

/// The byte range of each table of the first face of an SFNT or a
/// collection, as [`first_face_tables`] reads them.
pub(crate) fn first_face_table_ranges(data: &[u8]) -> Option<BTreeMap<[u8; 4], Range<usize>>> {
    let mut dir = 0;
    if data.len() >= 16 && signature(data) == Some(SIG_TTCF) && be32(data, 8) != 0 {
        // The offsets are 32-bit values of the file: on a 32-bit target a
        // sum with one can pass usize::MAX, so each sum is checked.
        let off = usize::try_from(be32(data, 12)).ok()?;
        let fits = |n: usize| off.checked_add(n).is_some_and(|end| end <= data.len());
        if fits(12) && fits(12 + 16 * be16(data, off + 4)) {
            dir = off;
        }
    }
    if dir.checked_add(6)? > data.len() {
        return None;
    }
    let mut tables = BTreeMap::new();
    for i in 0..be16(data, dir + 4) {
        let rec = dir.checked_add(12 + 16 * i)?;
        if rec.checked_add(16)? > data.len() {
            return None;
        }
        let tag = [data[rec], data[rec + 1], data[rec + 2], data[rec + 3]];
        let off = usize::try_from(be32(data, rec + 8)).ok()?;
        let len = usize::try_from(be32(data, rec + 12)).ok()?;
        let range = off..off.checked_add(len)?;
        if range.end > data.len() {
            return None;
        }
        tables.insert(tag, range);
    }
    Some(tables)
}

/// A table of a font file: a range of the bytes of the file, which it
/// shares. A face that keeps its colour tables thus holds no second copy
/// of them; in an emoji font they are most of the file.
#[derive(Clone)]
pub(crate) struct TableBytes {
    file: Arc<Vec<u8>>,
    range: Range<usize>,
}

impl TableBytes {
    /// The bytes `range` of `file`; `None` if the range is not in it.
    pub(crate) fn new(file: &Arc<Vec<u8>>, range: Range<usize>) -> Option<TableBytes> {
        file.get(range.clone()).map(|_| TableBytes {
            file: Arc::clone(file),
            range,
        })
    }

    /// A table that is not part of a font file.
    #[cfg(test)]
    pub(crate) fn from_slice(b: &[u8]) -> TableBytes {
        TableBytes {
            file: Arc::new(b.to_vec()),
            range: 0..b.len(),
        }
    }
}

impl std::ops::Deref for TableBytes {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        // `new` checked the range, and the file does not change.
        self.file.get(self.range.clone()).unwrap_or_default()
    }
}

impl std::fmt::Debug for TableBytes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TableBytes")
            .field("range", &self.range)
            .finish()
    }
}

/// Reports whether the table directory has the tag.
pub(crate) fn sfnt_has_table(data: &[u8], tag: &[u8; 4]) -> bool {
    if data.len() < 12 {
        return false;
    }
    (0..be16(data, 4))
        .map(|i| 12 + 16 * i)
        .take_while(|&off| off + 4 <= data.len())
        .any(|off| data[off..off + 4] == *tag)
}

/// Builds an SFNT from tables. The tables are in tag order, each padded to 4
/// bytes, with checksums in the directory.
pub fn build_sfnt(flavor: u32, tables: &SfntTables<'_>) -> Vec<u8> {
    let n = tables.len();
    let exp = if n == 0 { 0 } else { n.ilog2() };
    let search_range = if n == 0 { 0 } else { (1usize << exp) * 16 };
    // The header fields are 16 bits; with 4096 tables or more they do not
    // fit, and they are the largest value.
    let field = |v: usize| u16::try_from(v).unwrap_or(u16::MAX).to_be_bytes();
    let mut offset = 12 + 16 * n;
    let mut offsets = Vec::with_capacity(n);
    for data in tables.values() {
        offsets.push(offset);
        offset = (offset + data.len() + 3) & !3;
    }
    let mut buf = vec![0u8; offset];
    buf[0..4].copy_from_slice(&flavor.to_be_bytes());
    buf[4..6].copy_from_slice(&field(n));
    buf[6..8].copy_from_slice(&field(search_range));
    buf[8..10].copy_from_slice(&field(exp as usize));
    // `search_range` is at most `n * 16`.
    buf[10..12].copy_from_slice(&field(n * 16 - search_range));
    // checkSumAdjustment of `head`, at 8: 0 for the checksums, then the
    // value that makes the sum of the file 0xB1B0AFBA (OpenType, "head").
    // A copied `head` has the value of the file that it came from, which
    // is wrong for the new file.
    let mut adjustment = None;
    for (i, ((tag, data), &off)) in tables.iter().zip(&offsets).enumerate() {
        let rec = 12 + 16 * i;
        buf[off..off + data.len()].copy_from_slice(data);
        if tag == b"head" && data.len() >= 12 {
            buf[off + 8..off + 12].fill(0);
            adjustment = Some(off + 8);
        }
        let sum = table_checksum(&buf[off..off + data.len()]);
        buf[rec..rec + 4].copy_from_slice(tag);
        buf[rec + 4..rec + 8].copy_from_slice(&sum.to_be_bytes());
        buf[rec + 8..rec + 12].copy_from_slice(&(off as u32).to_be_bytes());
        buf[rec + 12..rec + 16].copy_from_slice(&(data.len() as u32).to_be_bytes());
    }
    if let Some(at) = adjustment {
        let value = 0xB1B0_AFBAu32.wrapping_sub(table_checksum(&buf));
        buf[at..at + 4].copy_from_slice(&value.to_be_bytes());
    }
    buf
}

fn table_checksum(b: &[u8]) -> u32 {
    b.chunks(4).fold(0u32, |sum, chunk| {
        let mut word = [0u8; 4];
        word[..chunk.len()].copy_from_slice(chunk);
        sum.wrapping_add(u32::from_be_bytes(word))
    })
}

/// A character map that maps no character: version 0, one subtable (3, 1),
/// format 4 with the one end segment.
const EMPTY_CMAP: [u8; 36] = [
    0, 0, 0, 1, 0, 3, 0, 1, 0, 0, 0, 12, 0, 4, 0, 24, 0, 0, 0, 2, 0, 2, 0, 0, 0, 0, 0xFF, 0xFF, 0,
    0, 0xFF, 0xFF, 0, 1, 0, 0,
];

/// An SFNT that has a `cmap` table. A TrueType program in a PDF often has
/// none (PDF does not require it for a CIDFontType2 font, and subsetters
/// drop it), and the font parser rejects such a font. Data that has a
/// `cmap`, or is not a single-face SFNT, comes back unchanged; if not, the
/// SFNT is built again with an empty map, so that each character lookup
/// misses and glyph selection uses names, `CIDToGIDMap` or raw codes.
pub(crate) fn with_cmap(data: &[u8]) -> std::borrow::Cow<'_, [u8]> {
    use std::borrow::Cow;
    if data.len() < 4 || sfnt_has_table(data, b"cmap") {
        return Cow::Borrowed(data);
    }
    if !matches!(signature(data), Some(SIG_TRUETYPE | SIG_TRUE | SIG_OTTO)) {
        return Cow::Borrowed(data);
    }
    let Some((mut tables, flavor)) = parse_sfnt_tables(data) else {
        return Cow::Borrowed(data);
    };
    tables.insert(*b"cmap", &EMPTY_CMAP);
    Cow::Owned(build_sfnt(flavor, &tables))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_and_parse_round_trip() {
        let mut tables: BTreeMap<[u8; 4], &[u8]> = BTreeMap::new();
        tables.insert(*b"head", &[1, 2, 3, 4, 5]);
        tables.insert(*b"abcd", &[9]);
        let sfnt = build_sfnt(SIG_TRUETYPE, &tables);
        assert_eq!(sfnt.len() % 4, 0);
        let (parsed, flavor) = parse_sfnt_tables(&sfnt).unwrap();
        assert_eq!(flavor, SIG_TRUETYPE);
        assert_eq!(parsed, tables);
        assert!(sfnt_has_table(&sfnt, b"head") && !sfnt_has_table(&sfnt, b"cmap"));
        let with = with_cmap(&sfnt);
        assert!(sfnt_has_table(&with, b"cmap") && sfnt_has_table(&with, b"head"));
        assert!(matches!(with_cmap(&with), std::borrow::Cow::Borrowed(_)));
        assert!(parse_sfnt_tables(&sfnt[..20]).is_none());
    }

    // A built font has a valid checksum after a table was dropped: the sum
    // of all its words is 0xB1B0AFBA, and the directory checksum of `head`
    // is the sum of `head` with checkSumAdjustment 0 (OpenType, "head").
    #[test]
    fn checksum_adjustment_after_a_rebuild() {
        let go = include_bytes!("../assets/gofont/Go-Regular.ttf");
        let (mut tables, flavor) = parse_sfnt_tables(go).unwrap();
        tables.remove(b"post");
        let sfnt = build_sfnt(flavor, &tables);
        assert_eq!(table_checksum(&sfnt), 0xB1B0_AFBA);
        let (built, _) = parse_sfnt_tables(&sfnt).unwrap();
        let mut head = built[b"head"].to_vec();
        head[8..12].fill(0);
        let rec = (0..be16(&sfnt, 4))
            .map(|i| 12 + 16 * i)
            .find(|&r| &sfnt[r..r + 4] == b"head")
            .unwrap();
        assert_eq!(be32(&sfnt, rec + 4), table_checksum(&head));
        // The other tables are as they were.
        for (tag, data) in &tables {
            if tag != b"head" {
                assert_eq!(built[tag], *data, "{}", String::from_utf8_lossy(tag));
            }
        }
    }

    // A collection header whose face offset is near the end of the 32-bit
    // range gives no tables (and does not overflow on a 32-bit target).
    #[test]
    fn hostile_collection_offset() {
        let mut ttc = b"ttcf\x00\x01\x00\x00\x00\x00\x00\x01".to_vec();
        ttc.extend_from_slice(&0xFFFF_FFF8u32.to_be_bytes());
        ttc.resize(64, 0);
        // The face directory is out of the data: the header is read as a
        // single-face directory, whose one record is empty.
        let ranges = first_face_table_ranges(&ttc).unwrap();
        assert!(ranges.values().all(|r| r.is_empty()), "{ranges:?}");
        // The face directory at the end of the data, with a table record
        // whose offset and length pass the 32-bit range.
        let mut ttc = b"ttcf\x00\x01\x00\x00\x00\x00\x00\x01\x00\x00\x00\x10".to_vec();
        ttc.extend_from_slice(&[0, 1, 0, 0, 0, 1, 0, 16, 0, 0, 0, 0]);
        ttc.extend_from_slice(b"head");
        ttc.extend_from_slice(&[0, 0, 0, 0, 0xFF, 0xFF, 0xFF, 0xF0, 0, 0, 0, 0x20]);
        assert_eq!(first_face_table_ranges(&ttc), None);
    }

    // Rule `no-go-int-wrap-pdf`: the directory header fields do not wrap.
    #[test]
    fn directory_header() {
        let header = |n: usize| {
            let tags: Vec<[u8; 4]> = (0..n as u32).map(u32::to_be_bytes).collect();
            let tables: SfntTables<'_> = tags.iter().map(|t| (*t, &[][..])).collect();
            let sfnt = build_sfnt(SIG_TRUETYPE, &tables);
            [4, 6, 8, 10].map(|at| be16(&sfnt, at))
        };
        // numTables, searchRange, entrySelector, rangeShift.
        assert_eq!(header(0), [0, 0, 0, 0]);
        assert_eq!(header(5), [5, 64, 2, 16]);
        assert_eq!(header(4096), [4096, 0xFFFF, 12, 0]);
    }
}
