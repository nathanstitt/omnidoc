//! The format and the size of an image, from its header only: PNG, JPEG,
//! GIF, WebP and HEIF. No pixel data is decoded.

use omnidoc_zip::crc32;

/// The registered format name and the size of an image.
pub(crate) struct Config {
    pub kind: &'static str,
    pub width: i64,
    pub height: i64,
}

/// The header of an image that cannot be read. The texts of the malformed
/// and unsupported variants tell what is wrong.
#[derive(Debug, thiserror::Error)]
pub(crate) enum ConfigError {
    #[error("unknown image format")]
    UnknownFormat,
    #[error("image data is cut")]
    Truncated,
    #[error("HEIF")]
    Heif(#[source] omnidoc_heif::Error),
    #[error("malformed PNG: {0}")]
    Png(&'static str),
    #[error("malformed PNG: chunk length {0}")]
    PngChunkLength(u32),
    #[error("unsupported PNG feature: {0}")]
    PngUnsupported(&'static str),
    #[error("unsupported PNG bit depth {depth} with color type {color}")]
    PngDepth { depth: u8, color: u8 },
    #[error("malformed JPEG: {0}")]
    Jpeg(&'static str),
    #[error("unsupported JPEG feature: {0}")]
    JpegUnsupported(&'static str),
    /// The GIF signature is not GIF87a or GIF89a. The text is the
    /// signature.
    #[error("unknown GIF version {0:?}")]
    GifVersion(String),
    #[error("malformed RIFF container: {0}")]
    Riff(&'static str),
    #[error("malformed WebP file")]
    Webp,
    #[error("malformed WebP file: {0}")]
    WebpHeader(&'static str),
}

const UNEXPECTED_EOF: ConfigError = ConfigError::Truncated;

/// The format of an image by its magic bytes, then its size from its header.
pub(crate) fn decode_config(data: &[u8]) -> Result<Config, ConfigError> {
    let matches = |magic: &[u8]| {
        data.len() >= magic.len() && magic.iter().zip(data).all(|(&m, &b)| m == b'?' || m == b)
    };
    let (kind, size) = if matches(b"\x89PNG\r\n\x1a\n") {
        ("png", png(data))
    } else if matches(b"\xff\xd8") {
        ("jpeg", jpeg(data))
    } else if matches(b"GIF8?a") {
        ("gif", gif(data))
    } else if matches(b"RIFF") {
        // Each RIFF file is read as WebP; the reader refuses a RIFF file
        // that is not WebP.
        ("webp", webp(data))
    } else if HEIF_BRANDS
        .iter()
        .any(|brand| matches(&[b"????ftyp".as_slice(), brand.as_slice()].concat()))
    {
        let size = omnidoc_heif::config(data)
            .map(|(w, h)| (w as i64, h as i64))
            .map_err(ConfigError::Heif);
        ("heif", size)
    } else {
        return Err(ConfigError::UnknownFormat);
    };
    let (width, height) = size?;
    Ok(Config {
        kind,
        width,
        height,
    })
}

const HEIF_BRANDS: [&[u8; 4]; 9] = [
    b"heic", b"heix", b"heim", b"heis", b"hevc", b"hevx", b"hevm", b"hevs", b"mif1",
];

/// A reader over a byte slice. A read of more bytes than are left is an
/// error.
struct Bytes<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Bytes<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], ConfigError> {
        let b = self
            .data
            .get(self.pos..self.pos + n)
            .ok_or(UNEXPECTED_EOF)?;
        self.pos += n;
        Ok(b)
    }
    /// The next `N` bytes, as `take` reads them.
    fn array<const N: usize>(&mut self) -> Result<[u8; N], ConfigError> {
        let b = self
            .data
            .get(self.pos..)
            .and_then(|d| d.first_chunk::<N>())
            .ok_or(UNEXPECTED_EOF)?;
        self.pos += N;
        Ok(*b)
    }
    fn byte(&mut self) -> Result<u8, ConfigError> {
        Ok(self.take(1)?[0])
    }
}

fn png(data: &[u8]) -> Result<(i64, i64), ConfigError> {
    let format = ConfigError::Png;
    let unsupported = ConfigError::PngUnsupported;
    const ORDER: ConfigError = ConfigError::Png("chunk out of order");
    #[derive(PartialEq, PartialOrd)]
    enum Stage {
        Start,
        SeenIhdr,
        SeenPlte,
        SeenTrns,
        SeenIdat,
    }
    let mut r = Bytes { data, pos: 8 };
    let mut stage = Stage::Start;
    let (mut width, mut height, mut depth, mut color) = (0, 0, 0u8, 0u8);
    let checksum = |r: &mut Bytes<'_>, start: usize| -> Result<(), ConfigError> {
        let covered = crc32::checksum(&r.data[start..r.pos]);
        let want = u32::from_be_bytes(r.array()?);
        if want != covered {
            return Err(format("invalid checksum"));
        }
        Ok(())
    };
    loop {
        let head: [u8; 8] = r.array()?;
        let length = u32::from_be_bytes([head[0], head[1], head[2], head[3]]);
        let start = r.pos - 4;
        let paletted = color == 3;
        match &head[4..] {
            b"IHDR" => {
                if stage != Stage::Start {
                    return Err(ORDER);
                }
                stage = Stage::SeenIhdr;
                if length != 13 {
                    return Err(format("bad IHDR length"));
                }
                let h: [u8; 13] = r.array()?;
                if h[10] != 0 {
                    return Err(unsupported("compression method"));
                }
                if h[11] != 0 {
                    return Err(unsupported("filter method"));
                }
                if h[12] > 1 {
                    return Err(format("invalid interlace method"));
                }
                let w = i32::from_be_bytes([h[0], h[1], h[2], h[3]]);
                let hh = i32::from_be_bytes([h[4], h[5], h[6], h[7]]);
                if w <= 0 || hh <= 0 {
                    return Err(format("non-positive dimension"));
                }
                depth = h[8];
                color = h[9];
                let valid = matches!(
                    (depth, color),
                    (1 | 2 | 4, 0 | 3) | (8, 0 | 2 | 3 | 4 | 6) | (16, 0 | 2 | 4 | 6)
                );
                if !valid {
                    return Err(ConfigError::PngDepth { depth, color });
                }
                (width, height) = (i64::from(w), i64::from(hh));
                checksum(&mut r, start)?;
            }
            b"PLTE" => {
                if stage != Stage::SeenIhdr {
                    return Err(ORDER);
                }
                stage = Stage::SeenPlte;
                let n = (length / 3) as usize;
                if !length.is_multiple_of(3) || n == 0 || n > 256 || n > 1 << depth {
                    return Err(format("bad PLTE length"));
                }
                r.take(3 * n)?;
                if !matches!(color, 3 | 2 | 6) {
                    return Err(format("PLTE, color type mismatch"));
                }
                checksum(&mut r, start)?;
            }
            b"tRNS" => {
                let order_ok = if paletted {
                    stage == Stage::SeenPlte
                } else if matches!(color, 2 | 6) {
                    stage == Stage::SeenIhdr || stage == Stage::SeenPlte
                } else {
                    stage == Stage::SeenIhdr
                };
                if !order_ok {
                    return Err(ORDER);
                }
                stage = Stage::SeenTrns;
                let want = match color {
                    0 => Some(2),
                    2 => Some(6),
                    3 => None,
                    _ => return Err(format("tRNS, color type mismatch")),
                };
                match want {
                    Some(n) if length != n => return Err(format("bad tRNS length")),
                    None if length > 256 => return Err(format("bad tRNS length")),
                    _ => {}
                }
                r.take(length as usize)?;
                checksum(&mut r, start)?;
            }
            b"IDAT" => {
                if stage < Stage::SeenIhdr || (stage == Stage::SeenIhdr && paletted) {
                    return Err(ORDER);
                }
                stage = Stage::SeenIdat;
            }
            b"IEND" => return Err(ORDER),
            _ => {
                if length > 0x7fff_ffff {
                    return Err(ConfigError::PngChunkLength(length));
                }
                r.take(length as usize)?;
                checksum(&mut r, start)?;
            }
        }
        let done = if color == 3 {
            stage >= Stage::SeenTrns
        } else {
            stage >= Stage::SeenIhdr
        };
        if done {
            return Ok((width, height));
        }
    }
}

fn jpeg(data: &[u8]) -> Result<(i64, i64), ConfigError> {
    let format = ConfigError::Jpeg;
    let unsupported = ConfigError::JpegUnsupported;
    let ratio = || unsupported("luma/chroma subsampling ratio");
    let mut r = Bytes { data, pos: 0 };
    let soi = r.take(2)?;
    if soi != [0xff, 0xd8] {
        return Err(format("missing SOI marker"));
    }
    let (mut n_comp, mut width, mut height) = (0usize, 0i64, 0i64);
    let mut jfif = false;
    loop {
        let mut tmp = [0u8; 2];
        tmp.copy_from_slice(r.take(2)?);
        while tmp[0] != 0xff {
            tmp[0] = tmp[1];
            tmp[1] = r.byte()?;
        }
        let mut marker = tmp[1];
        if marker == 0 {
            continue;
        }
        while marker == 0xff {
            marker = r.byte()?;
        }
        if marker == 0xd9 {
            // EOI before SOS: the file has no image.
            return Err(format("missing SOS marker"));
        }
        if (0xd0..=0xd7).contains(&marker) {
            continue;
        }
        let len = r.take(2)?;
        let n = (usize::from(len[0]) << 8) + usize::from(len[1]);
        let Some(n) = n.checked_sub(2) else {
            return Err(format("short segment length"));
        };
        match marker {
            0xc0..=0xc2 => {
                if n_comp != 0 {
                    return Err(format("multiple SOF markers"));
                }
                n_comp = match n {
                    9 => 1,
                    15 => 3,
                    18 => 4,
                    _ => return Err(unsupported("number of components")),
                };
                let t = r.take(n)?;
                if t[0] != 8 {
                    return Err(unsupported("precision"));
                }
                height = (i64::from(t[1]) << 8) + i64::from(t[2]);
                width = (i64::from(t[3]) << 8) + i64::from(t[4]);
                if usize::from(t[5]) != n_comp {
                    return Err(format("SOF has wrong length"));
                }
                let (mut max_h, mut max_v) = (0, 0);
                let mut hv_of = [(0u8, 0u8); 4];
                for i in 0..n_comp {
                    let c = t[6 + 3 * i];
                    if (0..i).any(|j| t[6 + 3 * j] == c) {
                        return Err(format("repeated component identifier"));
                    }
                    if t[8 + 3 * i] > 3 {
                        return Err(format("bad Tq value"));
                    }
                    let hv = t[7 + 3 * i];
                    let (mut h, mut v) = (hv >> 4, hv & 0x0f);
                    if !(1..=4).contains(&h) || !(1..=4).contains(&v) {
                        return Err(format("luma/chroma subsampling ratio"));
                    }
                    if h == 3 || v == 3 {
                        return Err(ratio());
                    }
                    match n_comp {
                        1 => (h, v) = (1, 1),
                        4 => match i {
                            0 if hv != 0x11 && hv != 0x22 => return Err(ratio()),
                            1 | 2 if hv != 0x11 => return Err(ratio()),
                            3 if hv_of[0] != (h, v) => return Err(ratio()),
                            _ => {}
                        },
                        _ => {}
                    }
                    max_h = max_h.max(h);
                    max_v = max_v.max(v);
                    hv_of[i] = (h, v);
                }
                if n_comp == 3
                    && hv_of[..3]
                        .iter()
                        .any(|&(h, v)| max_h % h != 0 || max_v % v != 0)
                {
                    return Err(ratio());
                }
                if jfif {
                    return Ok((width, height));
                }
            }
            0xda => break,
            0xe0 => {
                if n >= 5 {
                    jfif = r.take(5)? == b"JFIF\0";
                    r.take(n - 5)?;
                } else {
                    r.take(n)?;
                }
            }
            0xc4 | 0xdb | 0xdd | 0xe1..=0xef | 0xfe => {
                r.take(n)?;
            }
            m if m < 0xc0 => return Err(format("unknown marker")),
            _ => return Err(unsupported("unknown marker")),
        }
    }
    if n_comp == 0 {
        return Err(format("missing SOF marker"));
    }
    Ok((width, height))
}

fn gif(data: &[u8]) -> Result<(i64, i64), ConfigError> {
    let mut r = Bytes { data, pos: 0 };
    let h = r.take(13)?;
    if &h[..6] != b"GIF87a" && &h[..6] != b"GIF89a" {
        return Err(ConfigError::GifVersion(
            String::from_utf8_lossy(&h[..6]).into_owned(),
        ));
    }
    let width = i64::from(h[6]) + (i64::from(h[7]) << 8);
    let height = i64::from(h[8]) + (i64::from(h[9]) << 8);
    if h[10] & 0x80 != 0 {
        let n = 1usize << (1 + (h[10] & 7));
        r.take(3 * n)?;
    }
    Ok((width, height))
}

fn webp(data: &[u8]) -> Result<(i64, i64), ConfigError> {
    const INVALID: ConfigError = ConfigError::Webp;
    // The RIFF header: "RIFF", the length, and the form type.
    let Some(&[_, _, _, _, l0, l1, l2, l3]) = data.first_chunk::<8>() else {
        return Err(ConfigError::Riff("no RIFF chunk header"));
    };
    let riff_len = u32::from_le_bytes([l0, l1, l2, l3]);
    if riff_len < 4 || data.len() < 12 {
        return Err(ConfigError::Riff("short chunk data"));
    }
    if &data[8..12] != b"WEBP" {
        return Err(INVALID);
    }
    // The chunks after the header. The end of the file can cut a chunk.
    let mut pos = 12;
    let mut total = riff_len - 4;
    loop {
        if total == 0 {
            return Err(INVALID);
        }
        if total < 8 {
            return Err(ConfigError::Riff("short chunk header"));
        }
        total -= 8;
        let Some(&[i0, i1, i2, i3, l0, l1, l2, l3]) =
            data.get(pos..).and_then(|d| d.first_chunk::<8>())
        else {
            return Err(ConfigError::Riff("short chunk header"));
        };
        pos += 8;
        let id = &[i0, i1, i2, i3];
        let len = u32::from_le_bytes([l0, l1, l2, l3]);
        if len > total {
            return Err(ConfigError::Riff("list subchunk too long"));
        }
        // The chunk data that the file holds.
        let have = data.len().saturating_sub(pos).min(len as usize);
        let chunk = &data[pos..pos + have];
        match id {
            b"ALPH" => return Err(INVALID),
            b"VP8 " => {
                if (len as i32) < 0 {
                    return Err(INVALID);
                }
                // Reads `n` bytes at `from` in the chunk; a read past the
                // chunk length or past the end of the file is an error.
                let read = |from: usize, n: usize| -> Result<&[u8], ConfigError> {
                    if from + n > len as usize {
                        return Err(UNEXPECTED_EOF);
                    }
                    match chunk.get(from..from + n) {
                        Some(b) => Ok(b),
                        // The file ends before the bytes.
                        None if chunk.len() <= from => Err(ConfigError::Truncated),
                        None => Err(UNEXPECTED_EOF),
                    }
                };
                let b = read(0, 3)?;
                if b[0] & 1 != 0 {
                    // The frame of a lossy WebP is a key frame (RFC 9649
                    // 2.5); only a key frame has a size.
                    return Err(ConfigError::WebpHeader("VP8 frame is not a key frame"));
                }
                let b = read(3, 7)?;
                if b[..3] != [0x9d, 0x01, 0x2a] {
                    return Err(ConfigError::WebpHeader("VP8 frame header"));
                }
                let width = (i64::from(b[4] & 0x3f) << 8) | i64::from(b[3]);
                let height = (i64::from(b[6] & 0x3f) << 8) | i64::from(b[5]);
                return Ok((width, height));
            }
            b"VP8L" => {
                let mut bits = 0u64;
                let mut n_bits = 0;
                let mut next = 0;
                let mut read = |n: u32| -> Result<u64, ConfigError> {
                    while n_bits < n {
                        let c = *chunk.get(next).ok_or(UNEXPECTED_EOF)?;
                        next += 1;
                        bits |= u64::from(c) << n_bits;
                        n_bits += 8;
                    }
                    let u = bits & ((1 << n) - 1);
                    bits >>= n;
                    n_bits -= n;
                    Ok(u)
                };
                if read(8)? != 0x2f {
                    return Err(ConfigError::WebpHeader("VP8L signature"));
                }
                let width = read(14)? as i64 + 1;
                let height = read(14)? as i64 + 1;
                read(1)?;
                if read(3)? != 0 {
                    return Err(ConfigError::WebpHeader("VP8L version"));
                }
                return Ok((width, height));
            }
            b"VP8X" => {
                if len != 10 {
                    return Err(INVALID);
                }
                let b = match chunk.len() {
                    10 => chunk,
                    0 => return Err(ConfigError::Truncated),
                    _ => return Err(UNEXPECTED_EOF),
                };
                let w = u64::from(b[4]) | u64::from(b[5]) << 8 | u64::from(b[6]) << 16;
                let h = u64::from(b[7]) | u64::from(b[8]) << 8 | u64::from(b[9]) << 16;
                if (w + 1) * (h + 1) > (1 << 31) - 1 {
                    return Err(INVALID);
                }
                return Ok((w as i64 + 1, h as i64 + 1));
            }
            _ => {
                // Skips the chunk, then its padding byte.
                if have < len as usize {
                    return Err(ConfigError::Riff("short chunk data"));
                }
                pos += have;
                total -= len;
                if len & 1 == 1 {
                    if total == 0 {
                        return Err(ConfigError::Riff("list subchunk too long"));
                    }
                    total -= 1;
                    if pos >= data.len() {
                        return Err(ConfigError::Riff("no padding byte"));
                    }
                    pos += 1;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A PNG signature and an IHDR chunk of the size, 8-bit RGBA.
    fn png_header(width: u32, height: u32) -> Vec<u8> {
        let mut ihdr = b"IHDR".to_vec();
        ihdr.extend_from_slice(&width.to_be_bytes());
        ihdr.extend_from_slice(&height.to_be_bytes());
        ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
        let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
        out.extend_from_slice(&13u32.to_be_bytes());
        out.extend_from_slice(&ihdr);
        out.extend_from_slice(&crc32::checksum(&ihdr).to_be_bytes());
        out
    }

    fn size(data: &[u8]) -> Result<(&'static str, i64, i64), ConfigError> {
        decode_config(data).map(|c| (c.kind, c.width, c.height))
    }

    #[test]
    fn sizes_from_headers() {
        assert_eq!(size(&png_header(64, 32)).unwrap(), ("png", 64, 32));
        let jpeg = b"\xff\xd8\xff\xc0\x00\x0b\x08\x00\x10\x00\x20\x01\x01\x11\x00\
                     \xff\xda\x00\x08\x01\x01\x00\x00\x3f\x00";
        assert_eq!(size(jpeg).unwrap(), ("jpeg", 32, 16));
        let gif = b"GIF89a\x10\x00\x20\x00\x00\x00\x00";
        assert_eq!(size(gif).unwrap(), ("gif", 16, 32));
        let vp8 =
            b"RIFF\x1e\x00\x00\x00WEBPVP8 \x0a\x00\x00\x00\x00\x00\x00\x9d\x01\x2a\x10\x00\x20\x00";
        assert_eq!(size(vp8).unwrap(), ("webp", 16, 32));
    }

    #[test]
    fn bad_headers_are_errors() {
        let mut bad_crc = png_header(64, 64);
        bad_crc[29] ^= 1;
        assert!(matches!(size(&bad_crc), Err(ConfigError::Png(_))));
        assert!(matches!(
            size(&png_header(64, 64)[..20]),
            Err(ConfigError::Truncated)
        ));
        assert!(matches!(size(&png_header(0, 64)), Err(ConfigError::Png(_))));
        let lossless = b"\xff\xd8\xff\xc3\x00\x0b\x08\x00\x10\x00\x20\x01\x01\x11\x00\xff\xda";
        assert!(matches!(
            size(lossless),
            Err(ConfigError::JpegUnsupported(_))
        ));
        let twelve_bit = b"\xff\xd8\xff\xc1\x00\x0b\x0c\x00\x10\x00\x20\x01\x01\x11\x00\xff\xda";
        assert!(matches!(
            size(twelve_bit),
            Err(ConfigError::JpegUnsupported(_))
        ));
        assert!(matches!(
            size(b"GIF89b\x10\x00\x20\x00\x00\x00\x00"),
            Err(ConfigError::UnknownFormat | ConfigError::GifVersion(_))
        ));
        assert!(matches!(
            size(b"GIF89a\x10\x00\x20\x00\x80\x00\x00"),
            Err(ConfigError::Truncated)
        ));
        assert!(matches!(
            size(b"RIFF\x04\x00\x00\x00WAVE"),
            Err(ConfigError::Webp | ConfigError::Riff(_))
        ));
        let vp8l = b"RIFF\x1a\x00\x00\x00WEBPVP8L\x05\x00\x00\x00\x00\x0f\x00\x00\x00";
        assert!(size(vp8l).is_err());
    }

    // Rule `webp-key-frame`: the frame of a lossy WebP must be a key frame
    // (RFC 9649 2.5; RFC 6386 9.1: bit 0 of the frame tag is 0 for a key
    // frame), so a frame that is not one is an error, not a size of 0 x 0.
    #[test]
    fn webp_frame_that_is_not_a_key_frame_is_an_error() {
        let inter =
            b"RIFF\x1e\x00\x00\x00WEBPVP8 \x0a\x00\x00\x00\x01\x00\x00\x9d\x01\x2a\x10\x00\x20\x00";
        assert!(matches!(size(inter), Err(ConfigError::WebpHeader(_))));
    }
}
