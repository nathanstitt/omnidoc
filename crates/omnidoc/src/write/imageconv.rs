//! Image formats for the writers whose containers hold only some formats:
//! the format and size of an image, and its conversion to PNG.

use omnidoc_layout_css::{decode_image_bytes, ImageError};

/// The format name and the size of an image.
pub(crate) struct ImageConfig {
    pub(crate) format: &'static str,
    pub(crate) width: u32,
    pub(crate) height: u32,
}

/// An image that cannot be written as a PNG.
#[derive(Debug, thiserror::Error)]
pub(crate) enum TranscodeError {
    #[error("decode image")]
    Decode(#[source] ImageError),
    #[error("encode PNG")]
    Encode(#[source] png::EncodingError),
}

/// The format from the first bytes, and the size
/// from the header.
pub(crate) fn decode_config(data: &[u8]) -> Result<ImageConfig, ImageError> {
    let config = |format, (width, height)| ImageConfig {
        format,
        width,
        height,
    };
    if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        let reader = png::Decoder::new(std::io::Cursor::new(data))
            .read_info()
            .map_err(ImageError::Png)?;
        let info = reader.info();
        Ok(config("png", (info.width, info.height)))
    } else if data.starts_with(b"\xff\xd8") {
        let mut d = zune_jpeg::JpegDecoder::new(std::io::Cursor::new(data));
        d.decode_headers().map_err(ImageError::Jpeg)?;
        let (w, h) = d.dimensions().ok_or(ImageError::JpegSize)?;
        Ok(config("jpeg", (w as u32, h as u32)))
    } else if data.starts_with(b"GIF8") && data.get(5) == Some(&b'a') {
        let screen = data.get(6..10).ok_or(ImageError::Truncated)?;
        let size = (
            u32::from(u16::from_le_bytes([screen[0], screen[1]])),
            u32::from(u16::from_le_bytes([screen[2], screen[3]])),
        );
        Ok(config("gif", size))
    } else if data.starts_with(b"RIFF") && data.get(8..15) == Some(b"WEBPVP8") {
        let d =
            image_webp::WebPDecoder::new(std::io::Cursor::new(data)).map_err(ImageError::Webp)?;
        Ok(config("webp", d.dimensions()))
    } else if data.get(4..8) == Some(b"ftyp") {
        let (w, h) = omnidoc_heif::config(data).map_err(ImageError::Heif)?;
        Ok(config("heif", (w as u32, h as u32)))
    } else {
        Err(ImageError::UnknownFormat)
    }
}

/// The image decoded and written as a PNG,
/// with the size of its header.
pub(crate) fn transcode_to_png(data: &[u8]) -> Result<(Vec<u8>, ImageConfig), TranscodeError> {
    let cfg = decode_config(data).map_err(TranscodeError::Decode)?;
    // The decoders give pixels that are not premultiplied.
    let pix = decode_image_bytes(data, "").map_err(TranscodeError::Decode)?;
    let samples = crate::png_samples::samples(pix.width, pix.height, &pix.data);
    let out = crate::png_samples::encode_png(&samples).map_err(TranscodeError::Encode)?;
    Ok((out, cfg))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_gray_image_is_a_gray_png() {
        // A page image (a WebP of a document) is gray text on white: as
        // RGBA its PNG had 4 times the data.
        let rgba: Vec<u8> = [0u8, 90, 255, 200]
            .iter()
            .flat_map(|&v| [v, v, v, 255])
            .collect();
        let mut src = Vec::new();
        let mut enc = png::Encoder::new(&mut src, 2, 2);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.write_header()
            .and_then(|mut w| w.write_image_data(&rgba))
            .unwrap();
        let (png, cfg) = transcode_to_png(&src).unwrap();
        assert_eq!((cfg.width, cfg.height), (2, 2));
        // IHDR bit depth and colour type, at bytes 24 and 25: 8-bit gray.
        assert_eq!((png[24], png[25]), (8, 0));
        assert_eq!(decode_image_bytes(&png, "image/png").unwrap().data, rgba);
    }
}
