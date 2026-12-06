//! The images of a document: load, decode and cache.
//!
//! PNG, JPEG, GIF, WebP and HEIF are decoded.

use crate::decode_errors::{self, ImageError};
use std::collections::HashMap;
use std::sync::Arc;

use omnidoc_render::ErrorChain;

use omnidoc_render::{AlphaKind, Pixmap};
use omnidoc_resource::{load_data_url, ResourceLoader};

pub(crate) struct ImageCache<'a> {
    loader: Option<&'a dyn ResourceLoader>,
    by_ref: HashMap<String, Option<Arc<Pixmap>>>,
}

impl<'a> ImageCache<'a> {
    pub(crate) fn new(loader: Option<&'a dyn ResourceLoader>) -> ImageCache<'a> {
        ImageCache {
            loader,
            by_ref: HashMap::new(),
        }
    }

    /// The image of a reference; `None` if it does not load or decode. The
    /// failure is logged one time.
    pub(crate) fn get(&mut self, reference: &str) -> Option<Arc<Pixmap>> {
        if reference.is_empty() {
            return None;
        }
        if let Some(found) = self.by_ref.get(reference) {
            return found.clone();
        }
        let image = self.decode(reference);
        self.by_ref.insert(reference.to_string(), image.clone());
        image
    }

    /// The bytes and the content type of a reference. `None` is logged.
    pub(crate) fn load(&self, reference: &str) -> Option<omnidoc_resource::Resource> {
        let loaded = if reference.starts_with("data:") {
            load_data_url(reference)
        } else if let Some(loader) = self.loader {
            loader.load(reference)
        } else {
            tracing::warn!("css layout: no resource loader; cannot decode image {reference:?}");
            return None;
        };
        loaded
            .map_err(|e| {
                tracing::warn!(
                    "css layout: load image {reference:?} failed: {}",
                    ErrorChain(&e)
                )
            })
            .ok()
    }

    fn decode(&self, reference: &str) -> Option<Arc<Pixmap>> {
        let resource = self.load(reference)?;
        let content_type = resource
            .content_type
            .split(';')
            .next()
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase();
        match decode_image_bytes(&resource.data, &content_type) {
            Ok(image) => Some(Arc::new(image)),
            Err(e) => {
                tracing::warn!(
                    "css layout: decode image {reference:?} ({}) failed: {}",
                    resource.content_type,
                    ErrorChain(&e)
                );
                None
            }
        }
    }
}

/// Decodes an image by its content type, or by its first bytes for a type
/// that is not known.
pub fn decode_image_bytes(data: &[u8], content_type: &str) -> Result<Pixmap, ImageError> {
    let format = match content_type {
        "image/png" | "image/jpeg" | "image/gif" | "image/heic" | "image/heif" | "image/webp" => {
            content_type
        }
        // With no known content type, the format comes from the magic
        // string at the start of the data.
        _ if data.starts_with(b"\x89PNG\r\n\x1a\n") => "image/png",
        _ if data.starts_with(b"\xff\xd8") => "image/jpeg",
        _ if data.starts_with(b"GIF8") && data.get(5) == Some(&b'a') => "image/gif",
        _ if data.starts_with(b"RIFF") && data.get(8..15) == Some(b"WEBPVP8") => "image/webp",
        _ if data.get(4..8) == Some(b"ftyp") => "image/heif",
        _ => return Err(ImageError::UnknownFormat),
    };
    match format {
        "image/png" => decode_png(data),
        "image/jpeg" => decode_jpeg(data),
        "image/gif" => decode_gif(data),
        "image/heic" | "image/heif" => decode_heif(data),
        "image/webp" => decode_webp(data),
        _ => Err(ImageError::UnknownFormat),
    }
}

/// A `png` error: a short read is [`ImageError::Truncated`].
fn png_error(e: png::DecodingError) -> ImageError {
    match e {
        png::DecodingError::IoError(io) if io.kind() == std::io::ErrorKind::UnexpectedEof => {
            ImageError::Truncated
        }
        e => ImageError::Png(e),
    }
}

fn decode_png(data: &[u8]) -> Result<Pixmap, ImageError> {
    const SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";
    match data.len() {
        n if n < SIGNATURE.len() => return Err(ImageError::Truncated),
        _ if !data.starts_with(SIGNATURE) => return Err(ImageError::PngSignature),
        _ => {}
    }
    let mut decoder = png::Decoder::new(std::io::Cursor::new(data));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().map_err(png_error)?;
    let mut buf = vec![
        0;
        reader
            .output_buffer_size()
            .ok_or(ImageError::TooLarge("PNG"))?
    ];
    let info = reader.next_frame(&mut buf).map_err(png_error)?;
    buf.truncate(info.buffer_size());
    let data: Vec<u8> = match info.color_type {
        png::ColorType::Rgba => buf,
        png::ColorType::Rgb => buf
            .chunks_exact(3)
            .flat_map(|p| [p[0], p[1], p[2], 255])
            .collect(),
        png::ColorType::Grayscale => buf.iter().flat_map(|&g| [g, g, g, 255]).collect(),
        png::ColorType::GrayscaleAlpha => buf
            .chunks_exact(2)
            .flat_map(|p| [p[0], p[0], p[0], p[1]])
            .collect(),
        png::ColorType::Indexed => return Err(ImageError::PngPalette),
    };
    Ok(Pixmap {
        width: info.width,
        height: info.height,
        alpha: AlphaKind::Straight,
        data,
    })
}

fn decode_jpeg(data: &[u8]) -> Result<Pixmap, ImageError> {
    use zune_jpeg::zune_core::bytestream::ZCursor;
    use zune_jpeg::zune_core::colorspace::ColorSpace;
    use zune_jpeg::zune_core::options::DecoderOptions;
    decode_errors::jpeg_header(data)?;
    let options = DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::RGBA);
    let mut decoder = zune_jpeg::JpegDecoder::new_with_options(ZCursor::new(data), options);
    let pixels = decoder.decode().map_err(decode_errors::jpeg_error)?;
    decode_errors::jpeg_has_end(data)?;
    let (width, height) = decoder.dimensions().ok_or(ImageError::JpegSize)?;
    Ok(Pixmap {
        width: width as u32,
        height: height as u32,
        alpha: AlphaKind::Straight,
        data: pixels,
    })
}

/// A HEIF image. A 16-bit image is converted to 8 bits: premultiplied with
/// 16 bits, then divided again, so that the pixels do not change from
/// earlier versions.
fn decode_heif(data: &[u8]) -> Result<Pixmap, ImageError> {
    let (width, height, pixels) = match omnidoc_heif::decode(data).map_err(ImageError::Heif)? {
        omnidoc_heif::Image::Rgba8 {
            width,
            height,
            data,
        } => (width, height, data),
        omnidoc_heif::Image::Rgba16 {
            width,
            height,
            data,
        } => {
            let px = data
                .chunks_exact(4)
                .flat_map(|p| {
                    let a = u32::from(p[3]);
                    if a == 0 {
                        return [0; 4];
                    }
                    let c = |v: u16| (((u32::from(v) * a / 0xffff) * 0xffff / a) >> 8) as u8;
                    [c(p[0]), c(p[1]), c(p[2]), (a >> 8) as u8]
                })
                .collect();
            (width, height, px)
        }
    };
    Ok(Pixmap {
        width: width as u32,
        height: height as u32,
        alpha: AlphaKind::Straight,
        data: pixels,
    })
}

/// The first frame of a GIF, in the rectangle of the frame. A transparent
/// pixel is (0, 0, 0, 0).
fn decode_gif(data: &[u8]) -> Result<Pixmap, ImageError> {
    decode_errors::gif_header(data)?;
    let mut options = gif::DecodeOptions::new();
    options.set_color_output(gif::ColorOutput::RGBA);
    let mut decoder = options
        .read_info(std::io::Cursor::new(data))
        .map_err(ImageError::Gif)?;
    let frame = decoder
        .read_next_frame()
        .map_err(ImageError::Gif)?
        .ok_or(ImageError::GifNoFrame)?;
    let mut pixels = frame.buffer.to_vec();
    for p in pixels.chunks_exact_mut(4) {
        if p[3] == 0 {
            p.fill(0);
        }
    }
    Ok(Pixmap {
        width: u32::from(frame.width),
        height: u32::from(frame.height),
        alpha: AlphaKind::Straight,
        data: pixels,
    })
}

/// A full-range YCbCr colour (JFIF) as 8-bit RGB, in 16.16 fixed point:
/// the high byte of each clipped 16-bit channel.
fn ycbcr_to_rgb(y: u8, cb: u8, cr: u8) -> [u8; 3] {
    let yy1 = i32::from(y) * 0x10101;
    let (cb1, cr1) = (i32::from(cb) - 128, i32::from(cr) - 128);
    let channel = |v: i32| -> u8 {
        let v = if (v as u32) & 0xff00_0000 == 0 {
            v >> 8
        } else {
            !(v >> 31) & 0xffff
        };
        (v >> 8) as u8
    };
    [
        channel(yy1 + 91881 * cr1),
        channel(yy1 - 22554 * cb1 - 46802 * cr1),
        channel(yy1 + 116130 * cb1),
    ]
}

/// The payload of the first chunk with this name in a RIFF file.
fn riff_chunk<'d>(data: &'d [u8], name: &[u8; 4]) -> Option<&'d [u8]> {
    let mut at = 12;
    while at + 8 <= data.len() {
        let len = u32::from_le_bytes(data[at + 4..at + 8].try_into().ok()?) as usize;
        let payload = data.get(at + 8..(at + 8).checked_add(len)?)?;
        if &data[at..at + 4] == name {
            return Some(payload);
        }
        at = at + 8 + len + (len & 1);
    }
    None
}

/// A WebP file of one image chunk. For a lossless chunk with `alpha`, the
/// `alpha_is_used` bit of its header is set, so that the alpha of the data
/// is kept whatever the bit was.
fn simple_webp(id: &[u8; 4], payload: &[u8], alpha: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(payload.len() + 21);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(
        &(4 + 8 + payload.len() as u32 + (payload.len() as u32 & 1)).to_le_bytes(),
    );
    out.extend_from_slice(b"WEBP");
    out.extend_from_slice(id);
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    let header = out.len();
    out.extend_from_slice(payload);
    if alpha && out.len() > header + 4 {
        out[header + 4] |= 0x10;
    }
    if payload.len() & 1 == 1 {
        out.push(0);
    }
    out
}

/// A still WebP image. An animated one is an error.
///
/// The colours of a lossy image are converted from the planes of the VP8
/// decoder with `ycbcr_to_rgb` and the nearest chroma sample, so that the
/// pixels do not change from earlier versions. The alpha plane and a
/// lossless image are exact.
fn decode_webp(data: &[u8]) -> Result<Pixmap, ImageError> {
    const VP8X_ANIMATION: u8 = 1 << 1;
    if data.get(12..16) == Some(b"VP8X") && data.get(20).is_some_and(|f| f & VP8X_ANIMATION != 0) {
        return Err(ImageError::WebpAnimated);
    }
    let image = decode_errors::webp_container(data)?;
    let cut = image.cut;
    let webp_error = |e: image_webp::DecodingError| decode_errors::webp_error(e, cut);
    // The image chunk is decoded also after other chunks, and a lossless
    // image keeps its alpha. The decoder is given a file of that chunk
    // only, with the alpha flag of a lossless header set.
    let simple = match (image.lossless, image.alpha) {
        (true, _) => Some(simple_webp(b"VP8L", image.payload, true)),
        (false, false) => Some(simple_webp(b"VP8 ", image.payload, false)),
        (false, true) => None,
    };
    let source = simple.as_deref().unwrap_or(data);
    let mut decoder =
        image_webp::WebPDecoder::new(std::io::Cursor::new(source)).map_err(webp_error)?;
    let (width, height) = decoder.dimensions();
    let has_alpha = decoder.has_alpha();
    let lossy = decoder.is_lossy();
    decoder.set_lossy_upsampling(image_webp::UpsamplingMethod::Simple);
    let mut buf = vec![
        0;
        decoder
            .output_buffer_size()
            .ok_or(ImageError::TooLarge("WebP"))?
    ];
    decoder.read_image(&mut buf).map_err(webp_error)?;
    let bpp = if has_alpha { 4 } else { 3 };
    let mut pixels: Vec<u8> = buf
        .chunks_exact(bpp)
        .flat_map(|p| [p[0], p[1], p[2], if has_alpha { p[3] } else { 255 }])
        .collect();
    if lossy {
        let chunk = riff_chunk(source, b"VP8 ").ok_or(ImageError::WebpNoVp8)?;
        let frame = image_webp::vp8::Vp8Decoder::decode_frame(std::io::Cursor::new(chunk))
            .map_err(webp_error)?;
        let (w, h) = (usize::from(frame.width), usize::from(frame.height));
        if (w, h) != (width as usize, height as usize) {
            return Err(ImageError::WebpFrameSize);
        }
        let stride = w.div_ceil(16) * 16;
        let chroma_stride = stride / 2;
        for y in 0..h {
            for x in 0..w {
                let c = (y / 2) * chroma_stride + x / 2;
                let rgb = ycbcr_to_rgb(frame.ybuf[y * stride + x], frame.ubuf[c], frame.vbuf[c]);
                pixels[(y * w + x) * 4..][..3].copy_from_slice(&rgb);
            }
        }
    }
    Ok(Pixmap {
        width,
        height,
        alpha: AlphaKind::Straight,
        data: pixels,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    // Known conversions (the high byte of each channel), with values that
    // clip.
    #[test]
    fn ycbcr_known_values() {
        assert_eq!(ycbcr_to_rgb(0, 128, 128), [0, 0, 0]);
        assert_eq!(ycbcr_to_rgb(255, 128, 128), [255, 255, 255]);
        assert_eq!(ycbcr_to_rgb(81, 90, 240), [238, 14, 13]);
        assert_eq!(ycbcr_to_rgb(145, 54, 34), [13, 238, 14]);
        assert_eq!(ycbcr_to_rgb(41, 240, 110), [15, 15, 239]);
        assert_eq!(ycbcr_to_rgb(16, 0, 255), [194, 0, 0]);
        assert_eq!(ycbcr_to_rgb(235, 255, 0), [56, 255, 255]);
        assert_eq!(ycbcr_to_rgb(200, 10, 250), [255, 154, 0]);
    }

    // A cut or wrong PNG file.
    #[test]
    fn png_errors() {
        let png = |d: &[u8]| decode_png(d).err();
        assert!(matches!(png(b""), Some(ImageError::Truncated)));
        assert!(matches!(png(b"\x89PN"), Some(ImageError::Truncated)));
        assert!(matches!(
            png(b"GIF89a-not-png"),
            Some(ImageError::PngSignature)
        ));
        assert!(matches!(
            png(b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHD"),
            Some(ImageError::Truncated)
        ));
    }
}
