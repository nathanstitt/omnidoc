//! The Go error text of an image that cannot be decoded, for the checks
//! that Go does before the compressed data: the signature, the header and
//! the container of each format. An error in the compressed data has the
//! text of the Rust decoder (rule `decoder-detail`, `docs/port/PORTING.md`),
//! except a cut JPEG or WebP file, which has the Go text "unexpected EOF".

use omnidoc_gostd::quote_bytes;

pub(crate) const UNEXPECTED_EOF: &str = "unexpected EOF";

/// Go `jpeg.Decode` up to the SOI marker.
pub(crate) fn jpeg_header(data: &[u8]) -> Result<(), String> {
    match data {
        [] | [_] => Err(UNEXPECTED_EOF.into()),
        [0xff, 0xd8, ..] => Ok(()),
        _ => Err("invalid JPEG format: missing SOI marker".into()),
    }
}

/// Go reads the markers of a JPEG file to its EOI marker: a file with no
/// EOI after its last scan is cut. (The bytes FF D9 cannot occur in the
/// data of a scan, and no other segment follows the last scan.)
pub(crate) fn jpeg_has_end(data: &[u8]) -> Result<(), String> {
    let last_scan = data
        .windows(2)
        .rposition(|w| w == [0xff, 0xda])
        .unwrap_or(0);
    if data[last_scan..].windows(2).any(|w| w == [0xff, 0xd9]) {
        Ok(())
    } else {
        Err(UNEXPECTED_EOF.into())
    }
}

/// The text of a `zune-jpeg` error: a cut file gives the Go text.
pub(crate) fn jpeg_error(e: &zune_jpeg::errors::DecodeErrors) -> String {
    match e {
        zune_jpeg::errors::DecodeErrors::IoErrors(_) => UNEXPECTED_EOF.into(),
        e => e.to_string(),
    }
}

/// Go `gif` `readHeaderAndScreenDescriptor`: the header, the version and
/// the global colour table.
pub(crate) fn gif_header(data: &[u8]) -> Result<(), String> {
    if data.len() < 13 {
        return Err(format!("gif: reading header: {UNEXPECTED_EOF}"));
    }
    let version = &data[..6];
    if version != b"GIF87a" && version != b"GIF89a" {
        return Err(format!(
            "gif: can't recognize format {}",
            quote_bytes(version)
        ));
    }
    let fields = data[10];
    if fields & 0x80 != 0 {
        let size = 3 << (1 + (fields & 7));
        if data.len() < 13 + size {
            return Err(format!("gif: reading color table: {UNEXPECTED_EOF}"));
        }
    }
    Ok(())
}

fn u32_le(b: &[u8]) -> u32 {
    u32::from_le_bytes([b[0], b[1], b[2], b[3]])
}

/// The chunk of the image in a WebP file.
pub(crate) struct WebpImage<'d> {
    /// `VP8L` (lossless) or `VP8 ` (lossy).
    pub(crate) lossless: bool,
    /// The data of the chunk that the file holds (less than its length when
    /// the file is cut).
    pub(crate) payload: &'d [u8],
    /// The file has an `ALPH` chunk.
    pub(crate) alpha: bool,
    /// The data of the chunk is cut.
    pub(crate) cut: bool,
}

/// Go `x/image/webp` `decode` up to the chunk of the image: the RIFF
/// container (Go `x/image/riff`) and the order of the chunks.
pub(crate) fn webp_container(data: &[u8]) -> Result<WebpImage<'_>, String> {
    const INVALID: &str = "webp: invalid format";
    if data.len() < 8 || &data[..4] != b"RIFF" {
        return Err("riff: missing RIFF chunk header".into());
    }
    let riff_len = u32_le(&data[4..8]);
    if riff_len < 4 || data.len() < 12 {
        return Err("riff: short chunk data".into());
    }
    if &data[8..12] != b"WEBP" {
        return Err(INVALID.into());
    }
    let mut total = riff_len - 4;
    let mut at = 12;
    let (mut want_alpha, mut have_alpha, mut seen_vp8x, mut padded) = (false, false, false, false);
    loop {
        if padded {
            if total == 0 {
                return Err("riff: list subchunk too long".into());
            }
            total -= 1;
            if at >= data.len() {
                return Err("riff: missing padding byte".into());
            }
            at += 1;
        }
        // Go: no more chunks (io.EOF) is an invalid file.
        if total == 0 {
            return Err(INVALID.into());
        }
        if total < 8 || data.len() < at + 8 {
            return Err("riff: short chunk header".into());
        }
        total -= 8;
        let id = &data[at..at + 4];
        let len = u32_le(&data[at + 4..at + 8]);
        at += 8;
        if len > total {
            return Err("riff: list subchunk too long".into());
        }
        padded = len & 1 == 1;
        let avail = data.len() - at;
        let cut = len as usize > avail;
        let image = |lossless| WebpImage {
            lossless,
            payload: &data[at..at + avail.min(len as usize)],
            alpha: have_alpha,
            cut,
        };
        match id {
            b"ALPH" => {
                if !want_alpha {
                    return Err(INVALID.into());
                }
                want_alpha = false;
                if len == 0 {
                    return Err(INVALID.into());
                }
                if cut {
                    return Err(UNEXPECTED_EOF.into());
                }
                have_alpha = true;
            }
            b"VP8 " => {
                if want_alpha || (len as i32) < 0 {
                    return Err(INVALID.into());
                }
                return Ok(image(false));
            }
            b"VP8L" => {
                if want_alpha || have_alpha {
                    return Err(INVALID.into());
                }
                return Ok(image(true));
            }
            b"VP8X" => {
                if seen_vp8x || len != 10 {
                    return Err(INVALID.into());
                }
                seen_vp8x = true;
                // Go `io.ReadFull` of the 10 bytes.
                match avail {
                    0 => return Err("EOF".into()),
                    1..10 => return Err(UNEXPECTED_EOF.into()),
                    _ => want_alpha = data[at] & 0x10 != 0,
                }
            }
            _ => {}
        }
        if cut {
            return Err("riff: short chunk data".into());
        }
        at += len as usize;
        total -= len;
    }
}

/// The text of an `image-webp` error: a cut image chunk gives the Go text.
/// (The container is checked before, so the decoder can only find the end
/// of the data in a cut image chunk.)
pub(crate) fn webp_error(e: &image_webp::DecodingError, cut: bool) -> String {
    if cut {
        UNEXPECTED_EOF.into()
    } else {
        format!("webp: {e}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headers() {
        assert_eq!(jpeg_header(b"\xff"), Err(UNEXPECTED_EOF.into()));
        assert_eq!(jpeg_header(b"\xff\xd8"), Ok(()));
        assert!(jpeg_header(b"ab").unwrap_err().contains("SOI"));
        assert_eq!(jpeg_has_end(b"\xff\xd8\xff\xda\x01\xff\xd9"), Ok(()));
        assert_eq!(
            jpeg_has_end(b"\xff\xd8\xff\xd9\xff\xda\x01"),
            Err(UNEXPECTED_EOF.into())
        );
        // A thumbnail (with its own scan and EOI) before the cut main scan.
        assert_eq!(
            jpeg_has_end(b"\xff\xd8\xff\xe1\xff\xda\x01\xff\xd9\xff\xda\x02"),
            Err(UNEXPECTED_EOF.into())
        );
        assert_eq!(gif_header(b"GIF89a\x01\x00\x01\x00\x00\x00\x00"), Ok(()));
        assert_eq!(
            gif_header(b"GIF89a\x01\x00\x01\x00\x80\x00\x00\x00\x00\x00\x00\x00"),
            Err("gif: reading color table: unexpected EOF".into())
        );
        assert_eq!(
            gif_header(b"GIF89b\x01\x00\x01\x00\x00\x00\x00"),
            Err("gif: can't recognize format \"GIF89b\"".into())
        );
        assert_eq!(
            webp_container(b"RIFF\x04\x00\x00\x00WAVE").err(),
            Some("webp: invalid format".into())
        );
        let cut = webp_container(b"RIFF\x0d\x00\x00\x00WEBPVP8L\x01\x00\x00\x00").unwrap();
        assert!(cut.cut && cut.lossless && cut.payload.is_empty() && !cut.alpha);
    }
}
