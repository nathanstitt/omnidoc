//! The images of a document: load, decode and cache. Port of Go
//! `image.go`.
//!
//! PNG and JPEG are decoded. GIF, WebP and HEIF are not ported yet: such
//! an image does not load, with a log message.

use std::collections::HashMap;
use std::sync::Arc;

use omnidoc_render::{AlphaKind, Pixmap};
use omnidoc_resource::{load_data_url, ResourceLoader};

pub(crate) struct ImageCache<'a> {
    loader: Option<&'a dyn ResourceLoader>,
    by_ref: HashMap<String, Option<Arc<Pixmap>>>,
    /// An image had a format that is not ported (GIF, WebP, HEIF).
    pub unported_format: std::cell::Cell<bool>,
}

impl<'a> ImageCache<'a> {
    pub fn new(loader: Option<&'a dyn ResourceLoader>) -> ImageCache<'a> {
        ImageCache {
            loader,
            by_ref: HashMap::new(),
            unported_format: std::cell::Cell::new(false),
        }
    }

    /// The image of a reference; `None` if it does not load or decode. The
    /// failure is logged one time.
    pub fn get(&mut self, reference: &str, log: &dyn Fn(String)) -> Option<Arc<Pixmap>> {
        if reference.is_empty() {
            return None;
        }
        if let Some(found) = self.by_ref.get(reference) {
            return found.clone();
        }
        let image = self.decode(reference, log);
        self.by_ref.insert(reference.to_string(), image.clone());
        image
    }

    /// The bytes and the content type of a reference. `None` is logged.
    pub fn load(
        &self,
        reference: &str,
        log: &dyn Fn(String),
    ) -> Option<omnidoc_resource::Resource> {
        let loaded = if reference.starts_with("data:") {
            load_data_url(reference)
        } else if let Some(loader) = self.loader {
            loader.load(reference)
        } else {
            log(format!(
                "css layout: no resource loader; cannot decode image {reference:?}"
            ));
            return None;
        };
        loaded
            .map_err(|e| log(format!("css layout: load image {reference:?} failed: {e}")))
            .ok()
    }

    fn decode(&self, reference: &str, log: &dyn Fn(String)) -> Option<Arc<Pixmap>> {
        let resource = self.load(reference, log)?;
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
                if e.ends_with(NOT_PORTED) {
                    self.unported_format.set(true);
                }
                log(format!(
                    "css layout: decode image {reference:?} ({}) failed: {e}",
                    resource.content_type
                ));
                None
            }
        }
    }
}

const NOT_PORTED: &str = "is not ported yet";

/// Decodes an image by its content type, or by its first bytes for a type
/// that is not known.
pub(crate) fn decode_image_bytes(data: &[u8], content_type: &str) -> Result<Pixmap, String> {
    let format = match content_type {
        "image/png" | "image/jpeg" | "image/gif" | "image/heic" | "image/heif" | "image/webp" => {
            content_type
        }
        _ if data.starts_with(b"\x89PNG\r\n\x1a\n") => "image/png",
        _ if data.starts_with(b"\xff\xd8") => "image/jpeg",
        _ if data.starts_with(b"GIF8") => "image/gif",
        _ if data.starts_with(b"RIFF") && data.get(8..12) == Some(b"WEBP") => "image/webp",
        _ if data.get(4..8) == Some(b"ftyp") => "image/heif",
        _ => return Err("image: unknown format".into()),
    };
    match format {
        "image/png" => decode_png(data),
        "image/jpeg" => decode_jpeg(data),
        other => Err(format!("{other} {NOT_PORTED}")),
    }
}

fn decode_png(data: &[u8]) -> Result<Pixmap, String> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(data));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().map_err(|e| e.to_string())?;
    let mut buf = vec![0; reader.output_buffer_size().ok_or("png: too large")?];
    let info = reader.next_frame(&mut buf).map_err(|e| e.to_string())?;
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
        png::ColorType::Indexed => return Err("png: palette was not expanded".into()),
    };
    Ok(Pixmap {
        width: info.width,
        height: info.height,
        alpha: AlphaKind::Straight,
        data,
    })
}

fn decode_jpeg(data: &[u8]) -> Result<Pixmap, String> {
    use zune_jpeg::zune_core::bytestream::ZCursor;
    use zune_jpeg::zune_core::colorspace::ColorSpace;
    use zune_jpeg::zune_core::options::DecoderOptions;
    let options = DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::RGBA);
    let mut decoder = zune_jpeg::JpegDecoder::new_with_options(ZCursor::new(data), options);
    let pixels = decoder.decode().map_err(|e| e.to_string())?;
    let (width, height) = decoder.dimensions().ok_or("jpeg: no size")?;
    Ok(Pixmap {
        width: width as u32,
        height: height as u32,
        alpha: AlphaKind::Straight,
        data: pixels,
    })
}
