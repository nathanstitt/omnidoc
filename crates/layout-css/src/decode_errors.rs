//! The errors of the image decoders, and the checks that the reader does
//! before the compressed data: the signature, the header and the container
//! of each format. A cut file is [`ImageError::Truncated`] in each format.

/// An image that cannot be decoded.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ImageError {
    /// The data is not in a format that the decoders read.
    #[error("unknown image format")]
    UnknownFormat,
    /// The file ends before the image data does.
    #[error("image data is cut")]
    Truncated,
    /// The image has more pixels than the decoder can hold. The text names
    /// the format.
    #[error("{0} image too large")]
    TooLarge(&'static str),
    /// The data does not start with the PNG signature.
    #[error("not a PNG file")]
    PngSignature,
    #[error("PNG")]
    Png(#[source] png::DecodingError),
    /// The decoder gave indexed pixels that it was told to expand.
    #[error("PNG palette was not expanded")]
    PngPalette,
    /// The data does not start with a JPEG SOI marker.
    #[error("JPEG has no SOI marker")]
    JpegSoi,
    #[error("JPEG")]
    Jpeg(#[source] zune_jpeg::errors::DecodeErrors),
    #[error("JPEG has no size")]
    JpegSize,
    #[error("HEIF")]
    Heif(#[source] omnidoc_heif::Error),
    /// The GIF signature is not GIF87a or GIF89a. The text is the
    /// signature.
    #[error("unknown GIF version {0:?}")]
    GifVersion(String),
    #[error("GIF")]
    Gif(#[source] gif::DecodingError),
    #[error("GIF has no frame")]
    GifNoFrame,
    #[error("animated WebP images are not supported")]
    WebpAnimated,
    /// The RIFF container of a WebP file is malformed. The text tells how.
    #[error("malformed RIFF container: {0}")]
    Riff(&'static str),
    /// The chunks of a WebP file are not in a valid order.
    #[error("malformed WebP file")]
    WebpFormat,
    #[error("WebP")]
    Webp(#[source] image_webp::DecodingError),
    #[error("WebP file has no VP8 chunk")]
    WebpNoVp8,
    #[error("WebP frame size differs from the image size")]
    WebpFrameSize,
}

/// The data up to the SOI marker of a JPEG file.
pub(crate) fn jpeg_header(data: &[u8]) -> Result<(), ImageError> {
    match data {
        [] | [_] => Err(ImageError::Truncated),
        [0xff, 0xd8, ..] => Ok(()),
        _ => Err(ImageError::JpegSoi),
    }
}

/// A JPEG file with no EOI marker after its last scan is cut. (The bytes
/// FF D9 cannot occur in the data of a scan, and no other segment follows
/// the last scan.)
pub(crate) fn jpeg_has_end(data: &[u8]) -> Result<(), ImageError> {
    let last_scan = data
        .windows(2)
        .rposition(|w| w == [0xff, 0xda])
        .unwrap_or(0);
    if data[last_scan..].windows(2).any(|w| w == [0xff, 0xd9]) {
        Ok(())
    } else {
        Err(ImageError::Truncated)
    }
}

/// A `zune-jpeg` error: a cut file is [`ImageError::Truncated`].
pub(crate) fn jpeg_error(e: zune_jpeg::errors::DecodeErrors) -> ImageError {
    match e {
        zune_jpeg::errors::DecodeErrors::IoErrors(_) => ImageError::Truncated,
        e => ImageError::Jpeg(e),
    }
}

/// The header, the version and the global colour table of a GIF file.
pub(crate) fn gif_header(data: &[u8]) -> Result<(), ImageError> {
    if data.len() < 13 {
        return Err(ImageError::Truncated);
    }
    let version = &data[..6];
    if version != b"GIF87a" && version != b"GIF89a" {
        return Err(ImageError::GifVersion(
            String::from_utf8_lossy(version).into_owned(),
        ));
    }
    let fields = data[10];
    if fields & 0x80 != 0 {
        let size = 3 << (1 + (fields & 7));
        if data.len() < 13 + size {
            return Err(ImageError::Truncated);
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

/// The RIFF container of a WebP file up to the chunk of the image, and the
/// order of the chunks.
pub(crate) fn webp_container(data: &[u8]) -> Result<WebpImage<'_>, ImageError> {
    if data.len() < 8 || &data[..4] != b"RIFF" {
        return Err(ImageError::Riff("no RIFF chunk header"));
    }
    let riff_len = u32_le(&data[4..8]);
    if riff_len < 4 || data.len() < 12 {
        return Err(ImageError::Riff("short chunk data"));
    }
    if &data[8..12] != b"WEBP" {
        return Err(ImageError::WebpFormat);
    }
    let mut total = riff_len - 4;
    let mut at = 12;
    let (mut want_alpha, mut have_alpha, mut seen_vp8x, mut padded) = (false, false, false, false);
    loop {
        if padded {
            if total == 0 {
                return Err(ImageError::Riff("list subchunk too long"));
            }
            total -= 1;
            if at >= data.len() {
                return Err(ImageError::Riff("no padding byte"));
            }
            at += 1;
        }
        // No more chunks is an invalid file.
        if total == 0 {
            return Err(ImageError::WebpFormat);
        }
        if total < 8 || data.len() < at + 8 {
            return Err(ImageError::Riff("short chunk header"));
        }
        total -= 8;
        let id = &data[at..at + 4];
        let len = u32_le(&data[at + 4..at + 8]);
        at += 8;
        if len > total {
            return Err(ImageError::Riff("list subchunk too long"));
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
                    return Err(ImageError::WebpFormat);
                }
                want_alpha = false;
                if len == 0 {
                    return Err(ImageError::WebpFormat);
                }
                if cut {
                    return Err(ImageError::Truncated);
                }
                have_alpha = true;
            }
            b"VP8 " => {
                if want_alpha || (len as i32) < 0 {
                    return Err(ImageError::WebpFormat);
                }
                return Ok(image(false));
            }
            b"VP8L" => {
                if want_alpha || have_alpha {
                    return Err(ImageError::WebpFormat);
                }
                return Ok(image(true));
            }
            b"VP8X" => {
                if seen_vp8x || len != 10 {
                    return Err(ImageError::WebpFormat);
                }
                seen_vp8x = true;
                if avail < 10 {
                    return Err(ImageError::Truncated);
                }
                want_alpha = data[at] & 0x10 != 0;
            }
            _ => {}
        }
        if cut {
            return Err(ImageError::Riff("short chunk data"));
        }
        at += len as usize;
        total -= len;
    }
}

/// An `image-webp` error: a cut image chunk is [`ImageError::Truncated`].
/// (The container is checked before, so the decoder can only find the end
/// of the data in a cut image chunk.)
pub(crate) fn webp_error(e: image_webp::DecodingError, cut: bool) -> ImageError {
    if cut {
        ImageError::Truncated
    } else {
        ImageError::Webp(e)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headers() {
        assert!(matches!(jpeg_header(b"\xff"), Err(ImageError::Truncated)));
        assert!(jpeg_header(b"\xff\xd8").is_ok());
        assert!(matches!(jpeg_header(b"ab"), Err(ImageError::JpegSoi)));
        assert!(jpeg_has_end(b"\xff\xd8\xff\xda\x01\xff\xd9").is_ok());
        assert!(matches!(
            jpeg_has_end(b"\xff\xd8\xff\xd9\xff\xda\x01"),
            Err(ImageError::Truncated)
        ));
        // A thumbnail (with its own scan and EOI) before the cut main scan.
        assert!(matches!(
            jpeg_has_end(b"\xff\xd8\xff\xe1\xff\xda\x01\xff\xd9\xff\xda\x02"),
            Err(ImageError::Truncated)
        ));
        assert!(gif_header(b"GIF89a\x01\x00\x01\x00\x00\x00\x00").is_ok());
        assert!(matches!(
            gif_header(b"GIF89a\x01\x00\x01\x00\x80\x00\x00\x00\x00\x00\x00\x00"),
            Err(ImageError::Truncated)
        ));
        let e = gif_header(b"GIF89b\x01\x00\x01\x00\x00\x00\x00").unwrap_err();
        assert!(matches!(&e, ImageError::GifVersion(v) if v == "GIF89b"));
        assert_eq!(e.to_string(), "unknown GIF version \"GIF89b\"");
        assert!(matches!(
            webp_container(b"RIFF\x04\x00\x00\x00WAVE"),
            Err(ImageError::WebpFormat)
        ));
        let cut = webp_container(b"RIFF\x0d\x00\x00\x00WEBPVP8L\x01\x00\x00\x00").unwrap();
        assert!(cut.cut && cut.lossless && cut.payload.is_empty() && !cut.alpha);
    }
}
