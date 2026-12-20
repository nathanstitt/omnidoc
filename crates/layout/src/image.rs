//! A raster image of a page: its size, read from the header of its file,
//! and its pixels, decoded when a painter first asks for them. A layout
//! needs only the size, so a document that is opened and not painted (for
//! example, written as text) does not decode its images.

use std::fmt;
use std::sync::{Arc, OnceLock};

use omnidoc_render::Pixmap;

/// Decodes the pixels of an image; `None` if they do not decode.
pub type DecodeImage = Box<dyn Fn() -> Option<Pixmap> + Send + Sync>;

pub struct Image {
    /// The width in pixels, from the header of the file.
    pub width: u32,
    /// The height in pixels, from the header of the file.
    pub height: u32,
    decode: DecodeImage,
    pixels: OnceLock<Option<Arc<Pixmap>>>,
}

impl Image {
    /// An image of `width`×`height` pixels that `decode` decodes on the
    /// first call of [`Image::pixels`].
    pub fn new(width: u32, height: u32, decode: DecodeImage) -> Image {
        Image {
            width,
            height,
            decode,
            pixels: OnceLock::new(),
        }
    }

    /// The pixels; decoded on the first call. `None` if they do not decode.
    pub fn pixels(&self) -> Option<&Arc<Pixmap>> {
        self.pixels
            .get_or_init(|| (self.decode)().map(Arc::new))
            .as_ref()
    }

    /// Whether the pixels were decoded.
    pub fn is_decoded(&self) -> bool {
        self.pixels.get().is_some()
    }
}

impl fmt::Debug for Image {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Image")
            .field("width", &self.width)
            .field("height", &self.height)
            .field("is_decoded", &self.is_decoded())
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use omnidoc_render::AlphaKind;
    use std::sync::atomic::{AtomicUsize, Ordering};

    // The decode runs on the first call of `pixels` only, and not before.
    #[test]
    fn pixels_decode_once_on_first_use() {
        let calls = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&calls);
        let image = Image::new(
            2,
            1,
            Box::new(move || {
                counted.fetch_add(1, Ordering::Relaxed);
                Some(Pixmap::new(2, 1, AlphaKind::Straight))
            }),
        );
        assert_eq!(calls.load(Ordering::Relaxed), 0);
        assert!(!image.is_decoded());
        assert_eq!(image.pixels().map(|p| p.width), Some(2));
        assert_eq!(image.pixels().map(|p| p.width), Some(2));
        assert_eq!(calls.load(Ordering::Relaxed), 1);
        assert!(image.is_decoded());
    }
}
