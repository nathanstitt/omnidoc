//! Image output: a page as a PNG, a JPEG or a
//! WebP image, with an optional crop to an exact size.

use std::io::Write;

use omnidoc_render::{AlphaKind, Pixmap, Rgba8};

use crate::crop::{self, Rect};
use crate::error::{Op, Repr};
use crate::{Document, Error, Format, PageResult, RasterOptions};

/// The options of image output ([`Document::write_image`], [`encode_image`],
/// and a conversion to [`Format::Png`], [`Format::Jpeg`] or
/// [`Format::WebP`]).
#[derive(Clone, Default)]
pub struct ImageOptions {
    /// The encoding: [`Format::Png`] (the default for
    /// [`Format::Unknown`]), [`Format::Jpeg`] or [`Format::WebP`].
    pub format: Format,
    /// The JPEG quality, 1 to 100 (a value outside is clamped); 90 if
    /// `None`. PNG and WebP are lossless (WebP output is always VP8L).
    pub quality: Option<u8>,
    /// The page that a conversion writes (an output holds one image).
    /// [`Document::write_image`] takes its page as a parameter.
    pub page: usize,
    /// The rasterization of the page. For a document that is one raster
    /// image (a PNG, JPEG, WebP or HEIC input), an unset `dpi` (none, or not
    /// above 0) and an unset largest raster give an output of the pixel size
    /// of the source, and a PNG or WebP output of an unset `background`
    /// keeps the alpha of the source (a JPEG output gets the white page). A
    /// `dpi`, a largest raster or a `background` of the caller wins. Any other
    /// input is rasterized at 150 dpi on opaque white. See
    /// [`Document::image_pixels`].
    pub raster: RasterOptions,
    /// When set, the image is cropped and resized to exactly
    /// `width` × `height` before it is encoded.
    pub crop: Option<crop::Options>,
}

impl ImageOptions {
    fn format(&self) -> Format {
        match self.format {
            Format::Unknown => Format::Png,
            f => f,
        }
    }

    fn quality(&self) -> u8 {
        self.quality.map_or(90, |q| q.clamp(1, 100))
    }
}

impl Document {
    /// Rasterizes page `index` and encodes it to `out`.
    /// It works on each format of document.
    pub fn write_image(
        &self,
        out: &mut dyn Write,
        index: usize,
        opts: &ImageOptions,
    ) -> Result<(), Error> {
        self.write_image_rect(out, index, opts).map(|_| ())
    }

    /// Does [`Document::write_image`] and returns the rectangle of
    /// the rasterized page that was cropped (all the page with no crop).
    pub fn write_image_rect(
        &self,
        out: &mut dyn Write,
        index: usize,
        opts: &ImageOptions,
    ) -> Result<Rect, Error> {
        let img = self.image_pixels(index, opts)?;
        encode_image_rect(out, &img, opts)
    }

    /// The pixels that [`Document::write_image`] encodes for page `index`,
    /// before the crop. For an image document written to PNG or WebP at its
    /// own size (no `dpi`, no largest raster, no background), these are the
    /// decoded pixels of the source, so each one is exact. Otherwise the page
    /// is rasterized; a source with alpha is then rasterized on a transparent
    /// background (a JPEG output, an opaque source or any other input gets the
    /// white page).
    pub fn image_pixels(&self, index: usize, opts: &ImageOptions) -> Result<Pixmap, Error> {
        match self.image_pixels_pages(&[index], opts).pop() {
            Some(r) => r.image,
            None => Err(Repr::NotRun(index).into()),
        }
    }

    /// Does [`Document::image_pixels`] for many pages, on
    /// `opts.raster.workers` threads like [`Document::rasterize_pages`].
    pub fn image_pixels_pages(&self, indices: &[usize], opts: &ImageOptions) -> Vec<PageResult> {
        let r = &opts.raster;
        let lossless = opts.format() != Format::Jpeg;
        let own_size = r.dpi_unset() && r.max_width_px.is_none() && r.max_height_px.is_none();
        if lossless && own_size && r.background.is_none() {
            let direct: Option<Vec<PageResult>> = indices
                .iter()
                .map(|&index| {
                    let src = self.source_pixels(index)?;
                    Some(PageResult {
                        index,
                        image: Ok(Pixmap::clone(&src)),
                    })
                })
                .collect();
            if let Some(direct) = direct {
                return direct;
            }
        }
        let mut raster = r.clone();
        let translucent = |i: &usize| self.source_pixels(*i).is_some_and(|p| !is_opaque(&p));
        if lossless && raster.background.is_none() && indices.iter().any(translucent) {
            raster.background = Some(Rgba8::new(0, 0, 0, 0));
        }
        self.rasterize_pages(indices, &raster)
    }
}

/// Encodes an image that is already rasterized.
pub fn encode_image(out: &mut dyn Write, img: &Pixmap, opts: &ImageOptions) -> Result<(), Error> {
    encode_image_rect(out, img, opts).map(|_| ())
}

/// Does [`encode_image`] and returns the rectangle of `img` that
/// it cropped (all of `img` with no crop).
pub fn encode_image_rect(
    out: &mut dyn Write,
    img: &Pixmap,
    opts: &ImageOptions,
) -> Result<Rect, Error> {
    let Some(c) = &opts.crop else {
        encode(out, img, opts)?;
        return Ok(Rect::new(0, 0, img.width as i32, img.height as i32));
    };
    let (cropped, r) = crop::scale_rect(img, c).map_err(|e| e.context(Op::CropImage))?;
    encode(out, &cropped, opts)?;
    Ok(r)
}

/// An image that cannot be encoded.
#[derive(Debug, thiserror::Error)]
pub(crate) enum EncodeError {
    #[error(transparent)]
    Png(png::EncodingError),
    #[error(transparent)]
    Jpeg(image::ImageError),
    #[error("{width}x{height} image is larger than the format allows")]
    TooLarge { width: u32, height: u32 },
    #[error("image size {width}x{height} is not positive")]
    Empty { width: u32, height: u32 },
    #[error(transparent)]
    Webp(image_webp::EncodingError),
}

/// Encodes `img` in the format of `opts` and writes it to `out`.
fn encode(out: &mut dyn Write, img: &Pixmap, opts: &ImageOptions) -> Result<(), Error> {
    let format = opts.format();
    let encoded = match format {
        Format::Png => encode_png(img),
        Format::Jpeg => encode_jpeg(img, opts.quality()),
        Format::WebP => encode_webp(img),
        f => return Err(Repr::NotImageFormat(f).into()),
    };
    let data = encoded.map_err(|source| Repr::Encode { format, source })?;
    out.write_all(&data)
        .map_err(|source| Repr::Output { format, source }.into())
}

fn is_opaque(img: &Pixmap) -> bool {
    img.data.chunks_exact(4).all(|p| p[3] == 255)
}

/// The RGBA pixels with straight alpha.
fn straight(img: &Pixmap) -> Vec<u8> {
    match img.alpha {
        AlphaKind::Straight => img.data.clone(),
        AlphaKind::Premultiplied => img
            .data
            .chunks_exact(4)
            .flat_map(|p| {
                let a = u32::from(p[3]) * 0x101;
                let c = |v: u8| match a {
                    0 => 0,
                    0xffff => v,
                    _ => ((u32::from(v) * 0x101 * 0xffff / a) >> 8) as u8,
                };
                [c(p[0]), c(p[1]), c(p[2]), p[3]]
            })
            .collect(),
    }
}

/// The colour bytes with premultiplied alpha, without the alpha. A JPEG has
/// no alpha, so a transparent pixel becomes black.
fn premultiplied_rgb(img: &Pixmap) -> Vec<u8> {
    img.data
        .chunks_exact(4)
        .flat_map(|p| {
            let c = |v: u8| match img.alpha {
                AlphaKind::Premultiplied => v,
                AlphaKind::Straight => ((u32::from(v) * 0x101 * u32::from(p[3]) / 0xff) >> 8) as u8,
            };
            [c(p[0]), c(p[1]), c(p[2])]
        })
        .collect()
}

/// An 8-bit PNG: RGB for an opaque image, else RGBA with straight alpha.
fn encode_png(img: &Pixmap) -> Result<Vec<u8>, EncodeError> {
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, img.width, img.height);
    enc.set_depth(png::BitDepth::Eight);
    let data = if is_opaque(img) {
        enc.set_color(png::ColorType::Rgb);
        img.data
            .chunks_exact(4)
            .flat_map(|p| [p[0], p[1], p[2]])
            .collect()
    } else {
        enc.set_color(png::ColorType::Rgba);
        straight(img)
    };
    let mut w = enc.write_header().map_err(EncodeError::Png)?;
    w.write_image_data(&data).map_err(EncodeError::Png)?;
    w.finish().map_err(EncodeError::Png)?;
    Ok(out)
}

/// A baseline JPEG with 4:2:0 chroma subsampling, at `quality`.
fn encode_jpeg(img: &Pixmap, quality: u8) -> Result<Vec<u8>, EncodeError> {
    if img.width > 65535 || img.height > 65535 {
        return Err(EncodeError::TooLarge {
            width: img.width,
            height: img.height,
        });
    }
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality)
        .encode(
            &premultiplied_rgb(img),
            img.width,
            img.height,
            image::ExtendedColorType::Rgb8,
        )
        .map_err(EncodeError::Jpeg)?;
    Ok(out)
}

/// The largest side of a WebP image.
const WEBP_MAX_DIMENSION: u32 = 16383;

/// A lossless (VP8L) WebP with straight alpha.
fn encode_webp(img: &Pixmap) -> Result<Vec<u8>, EncodeError> {
    let (width, height) = (img.width, img.height);
    if width == 0 || height == 0 {
        return Err(EncodeError::Empty { width, height });
    }
    if width > WEBP_MAX_DIMENSION || height > WEBP_MAX_DIMENSION {
        return Err(EncodeError::TooLarge { width, height });
    }
    let mut out = Vec::new();
    image_webp::WebPEncoder::new(&mut out)
        .encode(
            &straight(img),
            img.width,
            img.height,
            image_webp::ColorType::Rgba8,
        )
        .map_err(EncodeError::Webp)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ErrorKind;

    fn decode_png(data: &[u8]) -> (png::ColorType, Vec<u8>) {
        let mut r = png::Decoder::new(std::io::Cursor::new(data))
            .read_info()
            .unwrap();
        let mut buf = vec![0; r.output_buffer_size().unwrap()];
        let info = r.next_frame(&mut buf).unwrap();
        buf.truncate(info.buffer_size());
        (info.color_type, buf)
    }

    #[test]
    fn png_colour_types() {
        let mut p = Pixmap::new(2, 1, AlphaKind::Premultiplied);
        p.data = vec![10, 20, 30, 255, 50, 0, 0, 128];
        let opts = ImageOptions::default();
        let mut out = Vec::new();
        encode_image(&mut out, &p, &opts).unwrap();
        let (ct, data) = decode_png(&out);
        assert_eq!(ct, png::ColorType::Rgba);
        // 50 premultiplied at alpha 128: 50 × 0x101 × 0xffff / 0x8080 >> 8.
        assert_eq!(data, [10, 20, 30, 255, 99, 0, 0, 128]);
        p.data[7] = 255;
        out.clear();
        encode_image(&mut out, &p, &opts).unwrap();
        assert_eq!(
            decode_png(&out),
            (png::ColorType::Rgb, vec![10, 20, 30, 50, 0, 0])
        );
    }

    #[test]
    fn formats_and_errors() {
        let p = Pixmap::new(4, 4, AlphaKind::Premultiplied);
        let mut out = Vec::new();
        let e = encode_image(
            &mut out,
            &p,
            &ImageOptions {
                format: Format::Pdf,
                ..Default::default()
            },
        )
        .unwrap_err();
        assert_eq!(e.kind(), ErrorKind::UnsupportedFormat);
        assert_eq!(e.to_string(), "pdf is not an image format");
        for f in [Format::Jpeg, Format::WebP] {
            out.clear();
            encode_image(
                &mut out,
                &p,
                &ImageOptions {
                    format: f,
                    ..Default::default()
                },
            )
            .unwrap();
            assert!(!out.is_empty());
        }
        let r = encode_image_rect(
            &mut out,
            &p,
            &ImageOptions {
                crop: Some(crop::Options {
                    width: 2,
                    height: 1,
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(r, Rect::new(0, 1, 4, 3));
        let e = encode_image_rect(
            &mut out,
            &p,
            &ImageOptions {
                crop: Some(crop::Options::default()),
                ..Default::default()
            },
        )
        .unwrap_err();
        assert_eq!(e.kind(), ErrorKind::InvalidSize);
        assert_eq!(e.to_string(), "crop image");
        let cause = std::error::Error::source(&e).map(|c| c.to_string());
        assert_eq!(cause.as_deref(), Some("crop size 0x0 is not positive"));
    }

    #[test]
    fn quality_defaults_and_clamps() {
        let q = |quality| {
            ImageOptions {
                quality,
                ..Default::default()
            }
            .quality()
        };
        assert_eq!(
            (q(None), q(Some(0)), q(Some(1)), q(Some(100)), q(Some(200))),
            (90, 1, 1, 100, 100)
        );
    }
}
