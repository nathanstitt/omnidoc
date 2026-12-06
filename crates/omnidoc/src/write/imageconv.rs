//! Image formats for the writers whose containers hold only some formats.
//! Port of Go `pkg/internal/imageconv` and of the `image.DecodeConfig`
//! calls of the writers.

use omnidoc_layout_css::decode_image_bytes;

/// Go `image.Config` with the name of the format.
pub(crate) struct ImageConfig {
    pub(crate) format: &'static str,
    pub(crate) width: u32,
    pub(crate) height: u32,
}

/// Go `image.DecodeConfig`: the format from the first bytes, and the size
/// from the header.
pub(crate) fn decode_config(data: &[u8]) -> Result<ImageConfig, String> {
    let config = |format, (width, height)| ImageConfig {
        format,
        width,
        height,
    };
    if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        let reader = png::Decoder::new(std::io::Cursor::new(data))
            .read_info()
            .map_err(|e| format!("png: {e}"))?;
        let info = reader.info();
        Ok(config("png", (info.width, info.height)))
    } else if data.starts_with(b"\xff\xd8") {
        let mut d = zune_jpeg::JpegDecoder::new(std::io::Cursor::new(data));
        d.decode_headers().map_err(|e| format!("jpeg: {e}"))?;
        let (w, h) = d.dimensions().ok_or("jpeg: no frame header")?;
        Ok(config("jpeg", (w as u32, h as u32)))
    } else if data.starts_with(b"GIF8") && data.get(5) == Some(&b'a') {
        let screen = data.get(6..10).ok_or("gif: unexpected EOF")?;
        let size = (
            u32::from(u16::from_le_bytes([screen[0], screen[1]])),
            u32::from(u16::from_le_bytes([screen[2], screen[3]])),
        );
        Ok(config("gif", size))
    } else if data.starts_with(b"RIFF") && data.get(8..15) == Some(b"WEBPVP8") {
        let d = image_webp::WebPDecoder::new(std::io::Cursor::new(data))
            .map_err(|e| format!("webp: {e}"))?;
        Ok(config("webp", d.dimensions()))
    } else if data.get(4..8) == Some(b"ftyp") {
        let (w, h) = omnidoc_heif::config(data).map_err(|e| e.to_string())?;
        Ok(config("heif", (w as u32, h as u32)))
    } else {
        Err("image: unknown format".into())
    }
}

/// Go `imageconv.TranscodeToPNG`: the image decoded and written as a PNG,
/// with the size of its header.
pub(crate) fn transcode_to_png(data: &[u8]) -> Result<(Vec<u8>, ImageConfig), String> {
    let cfg = decode_config(data)?;
    // The decoders give pixels that are not premultiplied.
    let pix =
        decode_image_bytes(data, "").map_err(|e| omnidoc_gostd::ErrorChain(&e).to_string())?;
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, pix.width, pix.height);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()
        .and_then(|mut w| w.write_image_data(&pix.data))
        .map_err(|e| format!("imageconv: encode png: {e}"))?;
    Ok((out, cfg))
}
