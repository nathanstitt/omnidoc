//! WOFF 1.0 and WOFF 2.0 containers to SFNT bytes. Port of Go `woff1.go`,
//! `woff2.go` and `woff2glyf.go`.

use std::collections::BTreeMap;
use std::io::Read;

use crate::sfnt::{build_sfnt, SIG_WOFF, SIG_WOFF2};

/// A WOFF or WOFF2 container is malformed: a bad signature, truncated data,
/// bad compression, or a table transform that cannot be undone.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum InvalidWoff {
    /// A fixed condition: a truncated structure, a bad signature, a number
    /// that overflows.
    #[error("{0}")]
    Malformed(&'static str),
    /// A table whose data is outside the file or the decompressed block.
    #[error("{format} table {tag:?} out of range")]
    TableRange { format: &'static str, tag: String },
    /// A WOFF table that does not inflate.
    #[error("WOFF table {tag:?} does not inflate ({status:?})")]
    Inflate {
        tag: String,
        status: miniz_oxide::inflate::TINFLStatus,
    },
    /// A WOFF table whose inflated length is not the declared length.
    #[error("WOFF table {tag:?} inflates to {len} bytes, not the declared {declared}")]
    TableLength {
        tag: String,
        len: usize,
        declared: usize,
    },
    /// The Brotli block of a WOFF2 file does not decompress.
    #[error("WOFF2 Brotli block")]
    Brotli(#[source] std::io::Error),
    /// A WOFF2 transform other than the one of `glyf` and `loca`.
    #[error("WOFF2 transformed table {0:?} not supported")]
    Transform(String),
    #[error("transformed glyf sub-stream {0} out of range")]
    SubStream(usize),
    #[error("composite glyph {0} has no explicit bbox")]
    CompositeBbox(usize),
}

type Result<T> = std::result::Result<T, InvalidWoff>;

fn bad<T>(why: &'static str) -> Result<T> {
    Err(InvalidWoff::Malformed(why))
}

fn be16(b: &[u8], at: usize) -> u16 {
    u16::from_be_bytes([b[at], b[at + 1]])
}

fn be32(b: &[u8], at: usize) -> u32 {
    u32::from_be_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

fn tag_name(tag: [u8; 4]) -> String {
    String::from_utf8_lossy(&tag).into_owned()
}

/// Builds the SFNT. A tag that occurs again replaces the earlier table.
fn build(flavor: u32, tables: &[([u8; 4], Vec<u8>)]) -> Vec<u8> {
    let map: BTreeMap<[u8; 4], &[u8]> = tables
        .iter()
        .map(|(tag, data)| (*tag, data.as_slice()))
        .collect();
    build_sfnt(flavor, &map)
}

/// Unwraps a WOFF 1.0 container. Each table is stored raw, or zlib-compressed
/// if its compressed length is not its original length.
pub(crate) fn decode_woff1(data: &[u8]) -> Result<Vec<u8>> {
    if data.len() < 44 {
        return bad("WOFF header truncated");
    }
    if be32(data, 0) != SIG_WOFF {
        return bad("bad WOFF signature");
    }
    let flavor = be32(data, 4);
    let num_tables = usize::from(be16(data, 12));
    const DIR_START: usize = 44;
    if data.len() < DIR_START + 20 * num_tables {
        return bad("WOFF table directory truncated");
    }
    let mut tables = Vec::with_capacity(num_tables);
    for i in 0..num_tables {
        let e = DIR_START + 20 * i;
        let tag = [data[e], data[e + 1], data[e + 2], data[e + 3]];
        let (off, comp_len, orig_len) = (
            be32(data, e + 4) as usize,
            be32(data, e + 8) as usize,
            be32(data, e + 12) as usize,
        );
        let Some(raw) = off.checked_add(comp_len).and_then(|end| data.get(off..end)) else {
            return Err(InvalidWoff::TableRange {
                format: "WOFF",
                tag: tag_name(tag),
            });
        };
        let table = if comp_len == orig_len {
            raw.to_vec()
        } else {
            let out = miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(
                raw,
                orig_len.saturating_add(1),
            )
            .map_err(|e| InvalidWoff::Inflate {
                tag: tag_name(tag),
                status: e.status,
            })?;
            if out.len() != orig_len {
                return Err(InvalidWoff::TableLength {
                    tag: tag_name(tag),
                    len: out.len(),
                    declared: orig_len,
                });
            }
            out
        };
        tables.push((tag, table));
    }
    Ok(build(flavor, &tables))
}

/// The known table tags of WOFF2, by index.
const KNOWN_TAGS: [&[u8; 4]; 63] = [
    b"cmap", b"head", b"hhea", b"hmtx", b"maxp", b"name", b"OS/2", b"post", b"cvt ", b"fpgm",
    b"glyf", b"loca", b"prep", b"CFF ", b"VORG", b"EBDT", b"EBLC", b"gasp", b"hdmx", b"kern",
    b"LTSH", b"PCLT", b"VDMX", b"vhea", b"vmtx", b"BASE", b"GDEF", b"GPOS", b"GSUB", b"EBSC",
    b"JSTF", b"MATH", b"CBDT", b"CBLC", b"COLR", b"CPAL", b"SVG ", b"sbix", b"acnt", b"avar",
    b"bdat", b"bloc", b"bsln", b"cvar", b"fdsc", b"feat", b"fmtx", b"fvar", b"gvar", b"hsty",
    b"just", b"lcar", b"mort", b"morx", b"opbd", b"prop", b"trak", b"Zapf", b"Silf", b"Glat",
    b"Gloc", b"Feat", b"Sill",
];

struct Entry {
    tag: [u8; 4],
    transformed: bool,
    orig_length: u32,
    /// Valid only if `transformed`.
    trans_length: u32,
}

/// Unwraps a WOFF 2.0 container: a variable-length directory, then one
/// Brotli stream with all the tables. The `glyf`/`loca` transform is undone;
/// another transformed table is an error. A collection is not supported.
pub(crate) fn decode_woff2(data: &[u8]) -> Result<Vec<u8>> {
    if data.len() < 48 {
        return bad("WOFF2 header truncated");
    }
    if be32(data, 0) != SIG_WOFF2 {
        return bad("bad WOFF2 signature");
    }
    let flavor = be32(data, 4);
    let num_tables = usize::from(be16(data, 12));
    let total_compressed = be32(data, 20) as usize;

    let mut pos = 48;
    let mut entries = Vec::with_capacity(num_tables);
    for _ in 0..num_tables {
        let Some(&flags) = data.get(pos) else {
            return bad("WOFF2 directory truncated");
        };
        pos += 1;
        let tag_idx = usize::from(flags & 0x3F);
        let tag = if tag_idx == 0x3F {
            let Some(tag) = data.get(pos..pos + 4) else {
                return bad("WOFF2 custom tag truncated");
            };
            pos += 4;
            [tag[0], tag[1], tag[2], tag[3]]
        } else {
            *KNOWN_TAGS[tag_idx]
        };
        let transform_version = (flags >> 6) & 3;
        let (orig_length, n) = read_uint_base128(&data[pos..])?;
        pos += n;
        // For glyf and loca, version 0 is the transform; for each other
        // table, version 0 is no transform.
        let transformed = if &tag == b"glyf" || &tag == b"loca" {
            transform_version == 0
        } else {
            transform_version != 0
        };
        let mut trans_length = 0;
        if transformed {
            let (v, n) = read_uint_base128(&data[pos..])?;
            pos += n;
            trans_length = v;
        }
        entries.push(Entry {
            tag,
            transformed,
            orig_length,
            trans_length,
        });
    }

    let Some(compressed) = pos
        .checked_add(total_compressed)
        .and_then(|end| data.get(pos..end))
    else {
        return bad("WOFF2 compressed block out of range");
    };
    let mut block = Vec::new();
    brotli_decompressor::Decompressor::new(compressed, 4096)
        .read_to_end(&mut block)
        .map_err(InvalidWoff::Brotli)?;

    Ok(build(flavor, &reconstruct_tables(&entries, &block)?))
}

/// Reads a UIntBase128: big-endian groups of 7 bits, 5 bytes at most, with
/// no leading zero group and no overflow of 32 bits.
fn read_uint_base128(b: &[u8]) -> Result<(u32, usize)> {
    let mut v: u32 = 0;
    for i in 0..5 {
        let Some(&c) = b.get(i) else {
            return bad("UIntBase128 truncated");
        };
        if i == 0 && c == 0x80 {
            return bad("UIntBase128 leading zero");
        }
        if v > (u32::MAX >> 7) {
            return bad("UIntBase128 overflow");
        }
        v = (v << 7) | u32::from(c & 0x7F);
        if c & 0x80 == 0 {
            return Ok((v, i + 1));
        }
    }
    bad("UIntBase128 too long")
}

fn reconstruct_tables(entries: &[Entry], block: &[u8]) -> Result<Vec<([u8; 4], Vec<u8>)>> {
    let mut tables: Vec<([u8; 4], Vec<u8>)> = Vec::with_capacity(entries.len());
    let mut rebuilt_loca: Option<Vec<u8>> = None;
    let mut loca_idx = None;
    let mut off = 0usize;
    for e in entries {
        let size = if e.transformed {
            e.trans_length
        } else {
            e.orig_length
        } as usize;
        let Some(raw) = off.checked_add(size).and_then(|end| block.get(off..end)) else {
            return Err(InvalidWoff::TableRange {
                format: "WOFF2",
                tag: tag_name(e.tag),
            });
        };
        off += size;
        match (e.transformed, &e.tag) {
            (true, b"glyf") => {
                let (glyf, loca) = reconstruct_glyf(raw)?;
                rebuilt_loca = Some(loca);
                tables.push((e.tag, glyf));
            }
            (true, b"loca") => {
                // The data comes from the glyf transform, after the loop.
                loca_idx = Some(tables.len());
                tables.push((e.tag, Vec::new()));
            }
            (true, _) => return Err(InvalidWoff::Transform(tag_name(e.tag))),
            (false, _) => tables.push((e.tag, raw.to_vec())),
        }
    }
    if let Some(i) = loca_idx {
        let Some(loca) = rebuilt_loca else {
            return bad("WOFF2 transformed loca without transformed glyf");
        };
        tables[i].1 = loca;
    }
    Ok(tables)
}

// Composite glyph flags of the glyf table.
const ARG_1_AND_2_ARE_WORDS: u16 = 0x0001;
const WE_HAVE_A_SCALE: u16 = 0x0008;
const MORE_COMPONENTS: u16 = 0x0020;
const WE_HAVE_AN_X_AND_Y_SCALE: u16 = 0x0040;
const WE_HAVE_A_TWO_BY_TWO: u16 = 0x0080;
const WE_HAVE_INSTRUCTIONS: u16 = 0x0100;

// Simple glyph flags of the glyf table.
const ON_CURVE: u8 = 0x01;
const X_SHORT: u8 = 0x02;
const Y_SHORT: u8 = 0x04;
const X_SAME_OR_POS: u8 = 0x10;
const Y_SAME_OR_POS: u8 = 0x20;

/// Reads a 255UInt16; gives the value and the byte count.
fn read_255_uint16(b: &[u8]) -> Result<(u16, usize)> {
    let Some(&code) = b.first() else {
        return bad("255UInt16 truncated");
    };
    let second = |why: &'static str| b.get(1).copied().ok_or(InvalidWoff::Malformed(why));
    match code {
        253 => match b.get(1..3) {
            Some(w) => Ok((u16::from_be_bytes([w[0], w[1]]), 3)),
            None => bad("255UInt16 word truncated"),
        },
        254 => Ok((u16::from(second("255UInt16 +506 truncated")?) + 506, 2)),
        255 => Ok((u16::from(second("255UInt16 +253 truncated")?) + 253, 2)),
        _ => Ok((u16::from(code), 1)),
    }
}

/// Decodes one point of the glyph stream: the low 7 bits of the flag select
/// one of the triplet encodings. Gives (dx, dy, bytes used).
fn decode_triplet(flag: u8, p: &[u8]) -> Result<(i32, i32, usize)> {
    let f = i32::from(flag & 0x7F);
    let n = match f {
        0..84 => 1,
        84..120 => 2,
        120..124 => 3,
        _ => 4,
    };
    if p.len() < n {
        return bad("glyphStream truncated decoding point");
    }
    let sign = |positive: bool, mag: i32| if positive { mag } else { -mag };
    let (x_pos, y_pos) = (f & 1 != 0, f & 2 != 0);
    let b = |i: usize| i32::from(p[i]);
    let (dx, dy) = match f {
        0..10 => (0, sign(x_pos, ((f & 14) << 7) + b(0))),
        10..20 => (sign(x_pos, (((f - 10) & 14) << 7) + b(0)), 0),
        20..84 => {
            let b0 = f - 20;
            (
                sign(x_pos, 1 + (b0 & 0x30) + (b(0) >> 4)),
                sign(y_pos, 1 + ((b0 & 0x0C) << 2) + (b(0) & 0x0F)),
            )
        }
        84..120 => {
            let b0 = f - 84;
            (
                sign(x_pos, 1 + ((b0 / 12) << 8) + b(0)),
                sign(y_pos, 1 + (((b0 % 12) >> 2) << 8) + b(1)),
            )
        }
        120..124 => (
            sign(x_pos, (b(0) << 4) + (b(1) >> 4)),
            sign(y_pos, ((b(1) & 0x0F) << 8) + b(2)),
        ),
        _ => (
            sign(x_pos, (b(0) << 8) + b(1)),
            sign(y_pos, (b(2) << 8) + b(3)),
        ),
    };
    Ok((dx, dy, n))
}

/// The sub-streams of a transformed glyf table. Each is consumed from the
/// front while the glyphs are rebuilt in order.
struct GlyfStreams<'a> {
    n_points: &'a [u8],
    flags: &'a [u8],
    glyph: &'a [u8],
    composite: &'a [u8],
    bbox_bitmap: &'a [u8],
    bbox_values: &'a [u8],
    instruction: &'a [u8],
}

/// Undoes the glyf transform: gives the `glyf` table and the `loca` table
/// (short or long offsets, as the transformed header says).
fn reconstruct_glyf(transformed: &[u8]) -> Result<(Vec<u8>, Vec<u8>)> {
    const HEADER_LEN: usize = 36;
    if transformed.len() < HEADER_LEN {
        return bad("transformed glyf header truncated");
    }
    let option_flags = be16(transformed, 2);
    let num_glyphs = usize::from(be16(transformed, 4));
    let index_format = be16(transformed, 6);

    let mut off = HEADER_LEN;
    let mut subs: [&[u8]; 7] = [&[]; 7];
    for (i, sub) in subs.iter_mut().enumerate() {
        let size = be32(transformed, 8 + 4 * i) as usize;
        let Some(s) = off
            .checked_add(size)
            .and_then(|end| transformed.get(off..end))
        else {
            return Err(InvalidWoff::SubStream(i));
        };
        *sub = s;
        off += size;
    }
    let [n_contour, n_points, flags, glyph, composite, bbox, instruction] = subs;
    if n_contour.len() < num_glyphs * 2 {
        return bad("nContourStream too short");
    }
    // The bbox stream starts with one bit for each glyph.
    let bitmap_len = 4 * num_glyphs.div_ceil(32);
    if bbox.len() < bitmap_len {
        return bad("bboxStream bitmap truncated");
    }
    let (bbox_bitmap, bbox_values) = bbox.split_at(bitmap_len);
    // The optional overlap bitmap is checked and not used.
    if option_flags & 1 != 0 && off + bitmap_len > transformed.len() {
        return bad("overlapSimpleBitmap truncated");
    }
    let mut s = GlyfStreams {
        n_points,
        flags,
        glyph,
        composite,
        bbox_bitmap,
        bbox_values,
        instruction,
    };

    let mut glyf: Vec<u8> = Vec::new();
    let mut offsets = Vec::with_capacity(num_glyphs + 1);
    for gid in 0..num_glyphs {
        let nc = be16(n_contour, gid * 2) as i16;
        let record = match nc {
            0 => Vec::new(),
            1.. => s.simple_glyph(gid, nc as usize)?,
            _ => s.composite_glyph(gid)?,
        };
        offsets.push(glyf.len() as u32);
        glyf.extend_from_slice(&record);
        if !glyf.len().is_multiple_of(2) {
            glyf.push(0);
        }
    }
    offsets.push(glyf.len() as u32);

    let loca = if index_format == 0 {
        offsets
            .iter()
            .flat_map(|&o| ((o / 2) as u16).to_be_bytes())
            .collect()
    } else {
        offsets.iter().flat_map(|&o| o.to_be_bytes()).collect()
    };
    Ok((glyf, loca))
}

impl<'a> GlyfStreams<'a> {
    fn bbox_bit(&self, gid: usize) -> bool {
        self.bbox_bitmap
            .get(gid / 8)
            .is_some_and(|b| b & (0x80 >> (gid % 8)) != 0)
    }

    fn explicit_bbox(&mut self) -> Result<[u8; 8]> {
        let Some((bbox, rest)) = self.bbox_values.split_first_chunk::<8>() else {
            return bad("bboxStream values truncated");
        };
        self.bbox_values = rest;
        Ok(*bbox)
    }

    /// The instruction length (in the glyph stream) and the instructions.
    fn instructions(&mut self, truncated: &'static str) -> Result<&'a [u8]> {
        let (len, n) = read_255_uint16(self.glyph)?;
        self.glyph = &self.glyph[n..];
        let Some((instructions, rest)) = self.instruction.split_at_checked(usize::from(len)) else {
            return bad(truncated);
        };
        self.instruction = rest;
        Ok(instructions)
    }

    fn simple_glyph(&mut self, gid: usize, nc: usize) -> Result<Vec<u8>> {
        let mut end_pts = Vec::with_capacity(nc);
        let mut total = 0usize;
        for _ in 0..nc {
            let (v, n) = read_255_uint16(self.n_points)?;
            self.n_points = &self.n_points[n..];
            total += usize::from(v);
            if total > 0xFFFF {
                return bad("simple glyph point count overflow");
            }
            // The end point of the first contour is its point count - 1, so a
            // first contour with no point has no end point (Go wraps it to
            // 65535, which is not a valid glyph).
            let Some(end) = total.checked_sub(1) else {
                return bad("simple glyph: first contour has no point");
            };
            end_pts.push(end as u16);
        }
        let Some((point_flags, rest)) = self.flags.split_at_checked(total) else {
            return bad("flagStream truncated");
        };
        self.flags = rest;

        let (mut xs, mut ys) = (Vec::with_capacity(total), Vec::with_capacity(total));
        let (mut x, mut y) = (0i32, 0i32);
        for &flag in point_flags {
            let (dx, dy, n) = decode_triplet(flag, self.glyph)?;
            self.glyph = &self.glyph[n..];
            // 65535 points of a large delta can pass the 32-bit range.
            let (Some(nx), Some(ny)) = (x.checked_add(dx), y.checked_add(dy)) else {
                return bad("simple glyph coordinate overflow");
            };
            (x, y) = (nx, ny);
            xs.push(x);
            ys.push(y);
        }
        let instructions = self.instructions("instructionStream truncated")?;

        // The bounding box is explicit, or it is computed from the points.
        let bbox: [u8; 8] = if self.bbox_bit(gid) {
            self.explicit_bbox()?
        } else {
            let clamp = |v: Option<i32>| v.unwrap_or(0).clamp(-32768, 32767) as i16;
            let corners = [
                clamp(xs.iter().copied().min()),
                clamp(ys.iter().copied().min()),
                clamp(xs.iter().copied().max()),
                clamp(ys.iter().copied().max()),
            ];
            let mut out = [0u8; 8];
            for (slot, v) in out.chunks_exact_mut(2).zip(corners) {
                slot.copy_from_slice(&v.to_be_bytes());
            }
            out
        };

        // The record in glyf format: header, contour ends, instructions,
        // flags (one for each point, no repeat packing), x and y deltas.
        let mut buf = Vec::with_capacity(12 + nc * 2 + instructions.len() + total * 5);
        buf.extend_from_slice(&(nc as i16).to_be_bytes());
        buf.extend_from_slice(&bbox);
        for e in end_pts {
            buf.extend_from_slice(&e.to_be_bytes());
        }
        buf.extend_from_slice(&(instructions.len() as u16).to_be_bytes());
        buf.extend_from_slice(instructions);

        let (mut x_coords, mut y_coords) = (Vec::new(), Vec::new());
        let (mut prev_x, mut prev_y) = (0, 0);
        for i in 0..total {
            let mut flag = if point_flags[i] & 0x80 == 0 {
                ON_CURVE
            } else {
                0
            };
            flag |= pack_delta(xs[i] - prev_x, X_SHORT, X_SAME_OR_POS, &mut x_coords);
            flag |= pack_delta(ys[i] - prev_y, Y_SHORT, Y_SAME_OR_POS, &mut y_coords);
            (prev_x, prev_y) = (xs[i], ys[i]);
            buf.push(flag);
        }
        buf.extend_from_slice(&x_coords);
        buf.extend_from_slice(&y_coords);
        Ok(buf)
    }

    /// A composite glyph: the component records are in glyf format already.
    /// Its bounding box must be explicit.
    fn composite_glyph(&mut self, gid: usize) -> Result<Vec<u8>> {
        let start = self.composite;
        let mut have_instructions = false;
        let mut consumed = 0;
        loop {
            if self.composite.len() < 4 {
                return bad("compositeStream truncated");
            }
            let flags = be16(self.composite, 0);
            let mut len = 4 + if flags & ARG_1_AND_2_ARE_WORDS != 0 {
                4
            } else {
                2
            };
            if flags & WE_HAVE_A_SCALE != 0 {
                len += 2;
            } else if flags & WE_HAVE_AN_X_AND_Y_SCALE != 0 {
                len += 4;
            } else if flags & WE_HAVE_A_TWO_BY_TWO != 0 {
                len += 8;
            }
            if self.composite.len() < len {
                return bad("compositeStream component truncated");
            }
            have_instructions |= flags & WE_HAVE_INSTRUCTIONS != 0;
            self.composite = &self.composite[len..];
            consumed += len;
            if flags & MORE_COMPONENTS == 0 {
                break;
            }
        }
        if !self.bbox_bit(gid) {
            return Err(InvalidWoff::CompositeBbox(gid));
        }
        let bbox = self.explicit_bbox()?;

        let mut rec = Vec::with_capacity(12 + consumed);
        rec.extend_from_slice(&(-1i16).to_be_bytes());
        rec.extend_from_slice(&bbox);
        rec.extend_from_slice(&start[..consumed]);
        if have_instructions {
            let instructions =
                self.instructions("instructionStream truncated in a composite glyph")?;
            rec.extend_from_slice(&(instructions.len() as u16).to_be_bytes());
            rec.extend_from_slice(instructions);
        }
        Ok(rec)
    }
}

/// Appends one coordinate delta in glyf form; gives its flag bits.
fn pack_delta(d: i32, short: u8, same_or_pos: u8, out: &mut Vec<u8>) -> u8 {
    match d {
        0 => same_or_pos,
        1..=255 => {
            out.push(d as u8);
            short | same_or_pos
        }
        -255..=-1 => {
            out.push((-d) as u8);
            short
        }
        _ => {
            out.extend_from_slice(&(d as i16).to_be_bytes());
            0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Go TestUIntBase128.
    #[test]
    fn uint_base128() {
        assert_eq!(read_uint_base128(&[0x3F]).ok(), Some((63, 1)));
        assert_eq!(read_uint_base128(&[0x81, 0x00]).ok(), Some((128, 2)));
        assert_eq!(
            read_uint_base128(&[0x8F, 0xFF, 0xFF, 0xFF, 0x7F]).ok(),
            Some((u32::MAX, 5))
        );
        assert!(matches!(
            read_uint_base128(&[0x80, 0x01]),
            Err(InvalidWoff::Malformed("UIntBase128 leading zero"))
        ));
        assert!(read_uint_base128(&[0x80, 0x01]).is_err()); // leading zero
        assert!(read_uint_base128(&[0x81]).is_err()); // truncated
        assert!(read_uint_base128(&[0x90, 0x80, 0x80, 0x80, 0x00]).is_err()); // overflow
        assert!(read_uint_base128(&[0x81, 0x80, 0x80, 0x80, 0x80]).is_err()); // too long
    }

    #[test]
    fn uint16_255() {
        assert_eq!(read_255_uint16(&[7]).ok(), Some((7, 1)));
        assert_eq!(read_255_uint16(&[253, 1, 2]).ok(), Some((258, 3)));
        assert_eq!(read_255_uint16(&[254, 4]).ok(), Some((510, 2)));
        assert_eq!(read_255_uint16(&[255, 4]).ok(), Some((257, 2)));
        assert!(read_255_uint16(&[]).is_err() && read_255_uint16(&[253, 1]).is_err());
    }

    // Go TestDecodeWOFF2RejectsBadSignature and TestDecodeWOFF1RejectsTruncated.
    #[test]
    fn rejects_bad_containers() {
        assert!(decode_woff2(&[0; 48]).is_err());
        assert!(decode_woff1(b"wOFF").is_err());
        assert!(decode_woff1(&[0; 44]).is_err());
    }

    #[test]
    fn deltas() {
        let mut out = Vec::new();
        assert_eq!(
            pack_delta(0, X_SHORT, X_SAME_OR_POS, &mut out),
            X_SAME_OR_POS
        );
        assert_eq!(
            pack_delta(200, X_SHORT, X_SAME_OR_POS, &mut out),
            X_SHORT | X_SAME_OR_POS
        );
        assert_eq!(pack_delta(-200, X_SHORT, X_SAME_OR_POS, &mut out), X_SHORT);
        assert_eq!(pack_delta(-300, X_SHORT, X_SAME_OR_POS, &mut out), 0);
        assert_eq!(out, [200, 200, 0xFE, 0xD4]);
    }

    /// Streams for one simple glyph with these contour point counts, each
    /// point at (+1, +1) (flag 10: one byte of dx and dy), no instructions.
    fn one_glyph(points: &[u8]) -> GlyfStreams<'static> {
        let total: usize = points.iter().map(|&p| usize::from(p)).sum();
        GlyfStreams {
            n_points: Box::leak(points.to_vec().into_boxed_slice()),
            flags: Box::leak(vec![10u8; total].into_boxed_slice()),
            glyph: Box::leak([vec![0x11u8; total], vec![0]].concat().into_boxed_slice()),
            composite: &[],
            bbox_bitmap: &[0],
            bbox_values: &[],
            instruction: &[],
        }
    }

    // Rule `no-go-int-wrap-pdf`: a first contour with no point is an error;
    // Go wraps its end point to 65535.
    #[test]
    fn first_contour_with_no_point() {
        assert!(one_glyph(&[2]).simple_glyph(0, 1).is_ok());
        assert!(one_glyph(&[0, 2]).simple_glyph(0, 2).is_err());
    }
}
