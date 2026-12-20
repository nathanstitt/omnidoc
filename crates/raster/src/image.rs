//! PDF image decoding: image XObjects and inline images to RGBA.

use omnidoc_pdf::{debug, number, Dict, Document, Name, Object, Stream};
use omnidoc_render::{clamp8, cmyk_to_rgba, gray_to_rgba, rgb_to_rgba, AlphaKind, Pixmap, Rgba8};

use omnidoc_render::ErrorChain;

use crate::page::log;

/// The limit on the pixels of a page and of an image.
pub(crate) const MAX_PIXELS: u64 = 1 << 27;

/// An image or a colour space that cannot be decoded.
#[derive(Debug, thiserror::Error)]
pub(crate) enum ImageError {
    #[error("malformed /Indexed color space")]
    IndexedArray,
    #[error("/Indexed base is itself Indexed")]
    IndexedBase,
    #[error("/Indexed hival {0} out of range")]
    Hival(i64),
    #[error("unsupported BitsPerComponent {0}")]
    BitsPerComponent(i64),
    #[error("bad image dimensions {width}x{height}")]
    Dimensions { width: i64, height: i64 },
    #[error(
        "image of {width}x{height} pixels is larger than the limit of {} pixels",
        MAX_PIXELS
    )]
    TooLarge { width: usize, height: usize },
    /// The samples are fewer than the dimensions need.
    #[error("{what} data of {len} bytes, want {want}")]
    Short {
        what: &'static str,
        len: usize,
        want: usize,
    },
    #[error("JPEG")]
    Jpeg(#[source] zune_jpeg::errors::DecodeErrors),
    #[error("JPEG has no image info")]
    JpegInfo,
    /// The JBIG2 decoder failed: the stage (new decoder, decode) and the
    /// cause.
    #[error("JBIG2 {stage}")]
    Jbig2 {
        stage: &'static str,
        #[source]
        source: hayro_jbig2::DecodeError,
    },
    #[error("JBIG2 file has no page")]
    Jbig2NoPage,
    /// The JBIG2 decode passed its work budget (in checks of the decoder).
    #[error("JBIG2 decode over its work budget of {max_checks} checks")]
    Jbig2WorkBudget { max_checks: u64 },
    /// The JBIG2 decode passed its memory limit (in bytes that the decoder
    /// holds at once).
    #[error("JBIG2 decode over its memory limit of {max_bytes} bytes")]
    Jbig2MemoryLimit { max_bytes: usize },
    #[error("unsupported image filter {0}")]
    Filter(String),
    #[error("image stream")]
    Stream(#[source] omnidoc_pdf::Error),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CsKind {
    Gray,
    Rgb,
    Cmyk,
    Indexed,
}

/// The colour space of an image, reduced to what the decoder needs.
#[derive(Debug, Clone)]
pub(crate) struct ImageCs {
    pub kind: CsKind,
    /// Samples for each pixel in the stream.
    pub n_comps: usize,
    /// Indexed only: one colour for each index.
    pub palette: Vec<Rgba8>,
    /// `/Decode`, if it is not the identity.
    pub decode: Option<Vec<f64>>,
}

impl ImageCs {
    fn of(kind: CsKind) -> ImageCs {
        let n_comps = match kind {
            CsKind::Gray | CsKind::Indexed => 1,
            CsKind::Rgb => 3,
            CsKind::Cmyk => 4,
        };
        ImageCs {
            kind,
            n_comps,
            palette: Vec::new(),
            decode: None,
        }
    }
}

/// The limit on `/Alternate` chains, so that a cycle does not overflow the
/// stack.
const MAX_CS_DEPTH: usize = 16;

pub(crate) fn resolve_image_cs(doc: &Document, cs: Option<&Object>) -> Result<ImageCs, ImageError> {
    resolve_cs_depth(doc, cs, 0)
}

/// The colour space of a shading, as [`resolve_image_cs`].
pub(crate) fn resolve_shading_cs(
    doc: &Document,
    cs: Option<&Object>,
) -> Result<ImageCs, ImageError> {
    resolve_cs_depth(doc, cs, 0)
}

fn resolve_cs_depth(
    doc: &Document,
    cs: Option<&Object>,
    depth: usize,
) -> Result<ImageCs, ImageError> {
    match doc.resolve_opt(cs) {
        Some(Object::Name(name)) => Ok(image_cs_by_name(name.as_bytes())),
        Some(Object::Array(arr)) => resolve_cs_array(doc, &arr, depth),
        _ => {
            log(|| {
                format!(
                    "raster: image color space {} unhandled; assuming RGB",
                    debug(cs)
                )
            });
            Ok(ImageCs::of(CsKind::Rgb))
        }
    }
}

fn image_cs_by_name(name: &[u8]) -> ImageCs {
    ImageCs::of(match name {
        b"DeviceGray" | b"CalGray" | b"G" => CsKind::Gray,
        b"DeviceCMYK" | b"CMYK" => CsKind::Cmyk,
        _ => CsKind::Rgb,
    })
}

fn kind_for_comps(n: usize) -> CsKind {
    match n {
        1 => CsKind::Gray,
        4 => CsKind::Cmyk,
        _ => CsKind::Rgb,
    }
}

fn resolve_cs_array(doc: &Document, arr: &[Object], depth: usize) -> Result<ImageCs, ImageError> {
    let rgb = || Ok(ImageCs::of(CsKind::Rgb));
    let Some(first) = arr.first() else {
        return rgb();
    };
    let family = doc.get_name(Some(first)).unwrap_or_default();
    if arr.len() < 2 {
        log(|| {
            format!("raster: image color-space /{family} array missing its operand; assuming RGB")
        });
        return rgb();
    }
    match family.as_bytes() {
        b"ICCBased" => {
            let Some(s) = doc.get_stream(Some(&arr[1])) else {
                return rgb();
            };
            if let Some(n) = doc.get_int(s.dict.get("N")) {
                return Ok(ImageCs::of(kind_for_comps(usize::try_from(n).unwrap_or(0))));
            }
            match s.dict.get("Alternate") {
                Some(alt) if depth < MAX_CS_DEPTH => resolve_cs_depth(doc, Some(alt), depth + 1),
                _ => rgb(),
            }
        }
        b"Indexed" | b"I" => resolve_indexed_cs(doc, arr, depth),
        b"CalRGB" | b"Lab" => rgb(),
        b"CalGray" | b"Separation" => Ok(ImageCs::of(CsKind::Gray)),
        b"DeviceN" => match doc.get_array(Some(&arr[1])).filter(|n| !n.is_empty()) {
            Some(names) => Ok(ImageCs {
                n_comps: names.len(),
                ..ImageCs::of(kind_for_comps(names.len()))
            }),
            None => Ok(ImageCs::of(CsKind::Gray)),
        },
        _ => {
            log(|| format!("raster: image color-space family /{family} unhandled; assuming RGB"));
            rgb()
        }
    }
}

fn resolve_indexed_cs(doc: &Document, arr: &[Object], depth: usize) -> Result<ImageCs, ImageError> {
    if arr.len() < 4 {
        return Err(ImageError::IndexedArray);
    }
    let base = resolve_cs_depth(doc, Some(&arr[1]), depth + 1)?;
    if base.kind == CsKind::Indexed {
        return Err(ImageError::IndexedBase);
    }
    let hival = doc.get_int(Some(&arr[2])).unwrap_or(0);
    if !(0..=255).contains(&hival) {
        return Err(ImageError::Hival(hival));
    }
    let lookup: Vec<u8> = match doc.resolve(&arr[3]) {
        Object::String(s) => s,
        Object::Stream(s) => doc
            .decoded_stream(&s)
            .map(|(d, _)| d.into_owned())
            .unwrap_or_default(),
        _ => Vec::new(),
    };
    let palette = (0..=hival as usize)
        .map(|i| {
            let comps: Vec<f64> = (0..base.n_comps)
                .map(|c| {
                    lookup
                        .get(i * base.n_comps + c)
                        .map_or(0.0, |&b| f64::from(b) / 255.0)
                })
                .collect();
            components_to_rgba(base.kind, &comps)
        })
        .collect();
    Ok(ImageCs {
        palette,
        ..ImageCs::of(CsKind::Indexed)
    })
}

/// Components to an opaque colour. A missing component is 0.
pub(crate) fn components_to_rgba(kind: CsKind, comps: &[f64]) -> Rgba8 {
    let get = |i: usize| comps.get(i).copied().unwrap_or(0.0);
    match kind {
        CsKind::Gray => gray_to_rgba(get(0)),
        CsKind::Cmyk => cmyk_to_rgba(get(0), get(1), get(2), get(3)),
        CsKind::Rgb | CsKind::Indexed => rgb_to_rgba(get(0), get(1), get(2)),
    }
}

/// A decoded image: four straight RGBA bytes for each pixel, row by row,
/// with no padding.
pub(crate) struct RgbaImage {
    pub w: usize,
    pub h: usize,
    pub pix: Vec<u8>,
}

impl RgbaImage {
    fn new(w: usize, h: usize) -> RgbaImage {
        RgbaImage {
            w,
            h,
            pix: vec![0; w * h * 4],
        }
    }

    fn set(&mut self, x: usize, y: usize, c: Rgba8) {
        let i = (y * self.w + x) * 4;
        self.pix[i..i + 4].copy_from_slice(&[c.r, c.g, c.b, c.a]);
    }

    /// The straight pixels, with a fully transparent pixel set to 0. The
    /// colours under a soft mask are straight (ISO 32000-1 11.6.5.3; rule
    /// raster-smask-straight).
    pub(crate) fn into_pixmap(mut self) -> Pixmap {
        for p in self.pix.chunks_exact_mut(4) {
            if p[3] == 0 {
                p.fill(0);
            }
        }
        Pixmap {
            width: self.w as u32,
            height: self.h as u32,
            alpha: AlphaKind::Straight,
            data: self.pix,
        }
    }
}

/// Reads samples of 1, 2, 4, 8 or 16 bits, MSB first. Past the end of the
/// data a sample is 0.
struct BitReader<'a> {
    data: &'a [u8],
    bpc: usize,
    byte_pos: usize,
    bit_pos: usize,
}

impl BitReader<'_> {
    fn next(&mut self) -> u32 {
        let byte = |pos: usize| self.data.get(pos).copied().map_or(0, u32::from);
        match self.bpc {
            8 => {
                self.byte_pos += 1;
                byte(self.byte_pos - 1)
            }
            // The full big-endian value (rule raster-16bit).
            16 => {
                self.byte_pos += 2;
                byte(self.byte_pos - 2) << 8 | byte(self.byte_pos - 1)
            }
            _ => {
                let mut v = 0;
                for _ in 0..self.bpc {
                    v = v << 1 | (byte(self.byte_pos) >> (7 - self.bit_pos)) & 1;
                    self.bit_pos += 1;
                    if self.bit_pos == 8 {
                        (self.bit_pos, self.byte_pos) = (0, self.byte_pos + 1);
                    }
                }
                v
            }
        }
    }
}

pub(crate) fn decode_raw_image(
    data: &[u8],
    w: usize,
    h: usize,
    bpc: i64,
    cs: &ImageCs,
) -> Result<RgbaImage, ImageError> {
    decode_raw_counted(data, w, h, bpc, cs, &mut 0)
}

/// [`decode_raw_image`], which adds the colour conversions that it does
/// (calls of `pixel_color`) to `conversions`.
fn decode_raw_counted(
    data: &[u8],
    w: usize,
    h: usize,
    bpc: i64,
    cs: &ImageCs,
    conversions: &mut usize,
) -> Result<RgbaImage, ImageError> {
    if !matches!(bpc, 1 | 2 | 4 | 8 | 16) {
        return Err(ImageError::BitsPerComponent(bpc));
    }
    if w == 0 || h == 0 {
        return Err(ImageError::Dimensions {
            width: w as i64,
            height: h as i64,
        });
    }
    if w as u64 > MAX_PIXELS / h as u64 {
        return Err(ImageError::TooLarge {
            width: w,
            height: h,
        });
    }
    let bpc = bpc as usize;
    let row_bytes = (w * cs.n_comps * bpc).div_ceil(8);
    if data.len() < row_bytes * h {
        return Err(ImageError::Short {
            what: "sample",
            len: data.len(),
            want: row_bytes * h,
        });
    }
    let max_val = (1u32 << bpc) - 1;
    let mut img = RgbaImage::new(w, h);
    let mut comps = vec![0.0; cs.n_comps];
    // With one sample of at most 8 bits for each pixel, the colour of each
    // sample value is found once: a per-pixel colour conversion made a
    // large scan slow.
    let one_sample = cs.kind == CsKind::Indexed || cs.n_comps == 1;
    if one_sample && bpc <= 8 {
        // Indexed by a sample of up to 8 bits; past `max_val` it is unused.
        let mut table = [[0, 0, 0, 0xFF]; 256];
        for (s, slot) in (0..=max_val).zip(table.iter_mut()) {
            *conversions += 1;
            let c = pixel_color(cs, max_val, &mut comps, || s);
            *slot = [c.r, c.g, c.b, 0xFF];
        }
        let per_byte = 8 / bpc;
        let mask = max_val as u8;
        let (pixels, _) = img.pix.as_chunks_mut::<4>();
        for (row, out) in data.chunks_exact(row_bytes).zip(pixels.chunks_exact_mut(w)) {
            for (byte, &b) in out.chunks_mut(per_byte).zip(row) {
                for (k, px) in byte.iter_mut().enumerate() {
                    *px = table[usize::from((b >> (8 - bpc * (k + 1))) & mask)];
                }
            }
        }
        return Ok(img);
    }
    for y in 0..h {
        let mut bits = BitReader {
            data: &data[y * row_bytes..(y + 1) * row_bytes],
            bpc,
            byte_pos: 0,
            bit_pos: 0,
        };
        for x in 0..w {
            *conversions += 1;
            let color = pixel_color(cs, max_val, &mut comps, || bits.next());
            img.set(x, y, Rgba8 { a: 0xFF, ..color });
        }
    }
    Ok(img)
}

/// The colour of one pixel, whose samples `next` reads; `max_val` is the
/// largest sample and `comps` a buffer of `cs.n_comps` values.
fn pixel_color(
    cs: &ImageCs,
    max_val: u32,
    comps: &mut [f64],
    mut next: impl FnMut() -> u32,
) -> Rgba8 {
    let max_val = f64::from(max_val);
    if cs.kind == CsKind::Indexed {
        let sample = next();
        // ISO 32000-1 8.9.5.2: `/Decode` maps the sample range to
        // [Dmin, Dmax], whose default is [0, 2^bpc - 1]; the index is
        // the nearest integer.
        let index = match cs.decode.as_ref().and_then(|d| d.get(..2)) {
            Some(&[lo, hi]) => {
                let v = (lo + f64::from(sample) * (hi - lo) / max_val).round();
                // A negative or NaN value is past the palette also.
                if v >= 0.0 {
                    v as usize
                } else {
                    usize::MAX
                }
            }
            _ => sample as usize,
        };
        return cs.palette.get(index).copied().unwrap_or_default();
    }
    for (c, slot) in comps.iter_mut().enumerate() {
        *slot = f64::from(next()) / max_val;
        if let Some([lo, hi]) = cs.decode.as_ref().and_then(|d| d.get(2 * c..2 * c + 2)) {
            *slot = lo + *slot * (hi - lo);
        }
    }
    components_to_rgba(cs.kind, comps)
}

/// The numbers of a `/Decode` array of a colour image. `None` if it is
/// absent or the identity ([0 1 0 1 ...]).
fn decode_array(doc: &Document, o: Option<&Object>) -> Option<Vec<f64>> {
    let out = decode_numbers(doc, o)?;
    let identity = out.iter().enumerate().all(|(i, &v)| v == (i % 2) as f64);
    (!identity).then_some(out)
}

/// The numbers of a `/Decode` array. `None` if it is absent or empty.
fn decode_numbers(doc: &Document, o: Option<&Object>) -> Option<Vec<f64>> {
    let arr = doc.get_array(o).filter(|a| !a.is_empty())?;
    Some(
        arr.iter()
            .map(|e| number(&doc.resolve(e)).unwrap_or(0.0))
            .collect(),
    )
}

/// Decodes a JPEG to RGBA. `/Decode` remaps the samples before the colour
/// conversion (of a CMYK image) or after it (RGB).
///
/// The decoder is `zune-jpeg`. Its output can differ from earlier versions
/// within the tolerance of docs/port/PARITY-CONTRACT.md. No fixture has a
/// CMYK JPEG, so that path has no reference output.
fn decode_jpeg(data: &[u8], decode: Option<&[f64]>) -> Result<RgbaImage, ImageError> {
    use zune_jpeg::zune_core::bytestream::ZCursor;
    use zune_jpeg::zune_core::colorspace::ColorSpace;
    use zune_jpeg::zune_core::options::DecoderOptions;

    let headers = {
        let mut probe = zune_jpeg::JpegDecoder::new(ZCursor::new(data));
        probe.decode_headers().map_err(ImageError::Jpeg)?;
        probe.input_colorspace()
    };
    let cmyk = matches!(headers, Some(ColorSpace::CMYK | ColorSpace::YCCK));
    let gray = matches!(headers, Some(ColorSpace::Luma));
    let out_space = if cmyk {
        ColorSpace::CMYK
    } else if gray {
        ColorSpace::Luma
    } else {
        ColorSpace::RGB
    };
    let options = DecoderOptions::default().jpeg_set_out_colorspace(out_space);
    let mut decoder = zune_jpeg::JpegDecoder::new_with_options(ZCursor::new(data), options);
    let samples = decoder.decode().map_err(ImageError::Jpeg)?;
    let info = decoder.info().ok_or(ImageError::JpegInfo)?;
    let (w, h) = (usize::from(info.width), usize::from(info.height));
    let remap = |s: u8, c: usize, dec: &[f64]| {
        clamp8(dec[2 * c] + f64::from(s) / 255.0 * (dec[2 * c + 1] - dec[2 * c]))
    };

    let mut img = RgbaImage::new(w, h);
    if cmyk {
        let dec = decode.filter(|d| d.len() == 8);
        for (px, s) in img.pix.chunks_exact_mut(4).zip(samples.chunks_exact(4)) {
            let mut v = [s[0], s[1], s[2], s[3]];
            if let Some(dec) = dec {
                v = std::array::from_fn(|c| remap(v[c], c, dec));
            }
            // The naive CMYK conversion in 16 bits: each channel is
            // `(1 - c)(1 - k)`, then the high byte.
            let w = 0xFFFF - u32::from(v[3]) * 0x101;
            let ch = |c: u8| (((0xFFFF - u32::from(c) * 0x101) * w / 0xFFFF) >> 8) as u8;
            px.copy_from_slice(&[ch(v[0]), ch(v[1]), ch(v[2]), 255]);
        }
    } else {
        // A gray image has one Dmin, Dmax pair (ISO 32000-1 Table 90).
        let (step, pairs) = if gray { (1, 1) } else { (3, 3) };
        let dec = decode.filter(|d| d.len() == 2 * pairs);
        for (px, s) in img.pix.chunks_exact_mut(4).zip(samples.chunks_exact(step)) {
            let mut v = if gray { [s[0]; 3] } else { [s[0], s[1], s[2]] };
            if let Some(dec) = dec {
                v = std::array::from_fn(|c| remap(v[c], c % pairs, dec));
            }
            px.copy_from_slice(&[v[0], v[1], v[2], 255]);
        }
    }
    Ok(img)
}

/// The decode work that a JBIG2 image may cost, in units of about one
/// decoded pixel, for each pixel of the image. A generic region costs one
/// unit for each pixel, and the symbols and the placements of a text region
/// cost about as much as the pixels they make, so a valid image needs a few
/// units for each pixel. Damaged data can make the decoder work with no
/// end: the arithmetic decoder gives the same values again past the end of
/// its data, and a symbol dictionary can then decode 2^32 empty height
/// classes.
const JBIG2_WORK_PER_PIXEL: u64 = 64;

/// The least decode work of a JBIG2 image, for a small image with large
/// symbol dictionaries.
const JBIG2_MIN_WORK: u64 = 1 << 26;

/// The decoder checks its work budget each time it has done about this
/// much work (`CHECK_INTERVAL` of `hayro-jbig2`). It also checks at points
/// that are not counted in work: each row of an MMR region (the Group 4
/// decoder of `hayro-ccitt`), each segment, each bitplane of a gray-scale
/// image, and each group of rows of some regions.
const JBIG2_WORK_PER_CHECK: u64 = 1 << 16;

/// The checks that the budget allows at most for each row of the image:
/// the rows of an MMR region. The allowance does not cover the collective
/// bitmaps of a Huffman symbol dictionary: their height is not bounded by
/// `h`.
const JBIG2_CHECKS_PER_ROW: u64 = 16;

/// The pixels of the image for each check of the row allowance, above one
/// check for each row. The decoder frees the memory of a segment at its
/// end, so a row allowance of 16 checks for each row let 16 MMR regions
/// over all of the page decode (each makes a check at each row), and its
/// checks also count for arithmetic work: about 7 times the 64 units a
/// pixel of a wide page.
const JBIG2_PIXELS_PER_ROW_CHECK: u64 = 1024;

/// The checks that the budget allows for the segments and the bitplanes.
const JBIG2_FIXED_CHECKS: u64 = 4096;

/// The work budget of a JBIG2 image of `w` by `h` pixels, in checks of the
/// decoder: the checks of the work, and those for the rows (one for each
/// row, or one for each `JBIG2_PIXELS_PER_ROW_CHECK` pixels if more, at
/// most `JBIG2_CHECKS_PER_ROW` for each row) and the segments.
fn jbig2_work_checks(w: usize, h: usize) -> u64 {
    let (w, h) = (w as u64, h as u64);
    let pixels = w.saturating_mul(h);
    let work = pixels
        .saturating_mul(JBIG2_WORK_PER_PIXEL)
        .max(JBIG2_MIN_WORK)
        / JBIG2_WORK_PER_CHECK;
    let rows = (pixels / JBIG2_PIXELS_PER_ROW_CHECK)
        .max(h)
        .min(h.saturating_mul(JBIG2_CHECKS_PER_ROW));
    work.saturating_add(rows).saturating_add(JBIG2_FIXED_CHECKS)
}

/// The bitmaps of the image that a JBIG2 decode may hold at once: the page,
/// a region as large as the page, and the reference bitmaps of refinement.
const JBIG2_PAGE_BITMAPS: usize = 4;

/// The memory that a JBIG2 decode may hold past its page bitmaps: the
/// symbols of its dictionaries and the patterns of a halftone region. The
/// symbols of a valid dictionary are the shapes of glyphs, small next to
/// the page (those of jbig2-scan.pdf hold 45 000 pixels for a page of 8.4
/// million). A global dictionary of a whole book (jbig2enc `-s -p`) holds
/// about 140 to 200 bytes for each symbol for Latin text at 300 dpi, and
/// about 900 bytes for CJK at 600 dpi, so 32 MiB keeps about 35 000 CJK
/// symbols. This is the default; a caller sets its own with
/// [`PageResources::with_jbig2_dictionary_bytes`](crate::PageResources::with_jbig2_dictionary_bytes)
/// or [`Options::jbig2_dictionary_bytes`](crate::Options::jbig2_dictionary_bytes).
pub const JBIG2_DICTIONARY_BYTES: usize = 32 << 20;

/// The bounds of one JBIG2 decode.
#[derive(Debug, Clone, Copy)]
struct Jbig2Budget {
    /// The checks of the decoder that the decode may make.
    max_checks: u64,
    /// The bytes that the decoder may hold at once in one decode
    /// (`memory_limit` of `hayro-jbig2`). The `/JBIG2Globals` stream is a
    /// decode of its own with the same limit, so the globals and the page
    /// together may hold up to twice this.
    max_bytes: usize,
}

impl Jbig2Budget {
    /// The budget of a JBIG2 image of `w` by `h` pixels, with the default
    /// dictionary allowance.
    #[cfg(test)]
    fn of(w: usize, h: usize) -> Jbig2Budget {
        Jbig2Budget::with_dictionary_bytes(w, h, JBIG2_DICTIONARY_BYTES)
    }

    /// The budget of a JBIG2 image of `w` by `h` pixels, with
    /// `dictionary_bytes` for the dictionaries and patterns past the page
    /// bitmaps.
    fn with_dictionary_bytes(w: usize, h: usize, dictionary_bytes: usize) -> Jbig2Budget {
        // A bitmap of the decoder has rows of 32-bit words. A narrow image
        // pads each row to a word; its page bytes are capped at those of the
        // largest image (MAX_PIXELS at one bit), so a declared size cannot
        // take the limit past that.
        let page_bytes = w
            .div_ceil(32)
            .saturating_mul(4)
            .saturating_mul(h)
            .min(MAX_PIXELS as usize / 8);
        Jbig2Budget {
            max_checks: jbig2_work_checks(w, h),
            max_bytes: page_bytes
                .saturating_mul(JBIG2_PAGE_BITMAPS)
                .saturating_add(dictionary_bytes),
        }
    }
}

/// Decodes a JBIG2 image to packed 1-bit rows in the PDF sense (0 is black),
/// with the default dictionary allowance.
#[cfg(test)]
fn decode_jbig2(
    data: &[u8],
    globals: Option<&[u8]>,
    w: usize,
    h: usize,
) -> Result<Vec<u8>, ImageError> {
    decode_jbig2_within(data, globals, w, h, Jbig2Budget::of(w, h))
}

/// [`decode_jbig2`] within `budget`. Over its checks the decode stops with
/// [`ImageError::Jbig2WorkBudget`], over its bytes with
/// [`ImageError::Jbig2MemoryLimit`], each with a warning.
fn decode_jbig2_within(
    data: &[u8],
    globals: Option<&[u8]>,
    w: usize,
    h: usize,
    budget: Jbig2Budget,
) -> Result<Vec<u8>, ImageError> {
    use hayro_jbig2::{CancelHandle, DecodeError, DecodeSettings, File, Globals, Page};
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::Arc;

    const FILE_MAGIC: [u8; 8] = [0x97, b'J', b'B', b'2', 0x0D, 0x0A, 0x1A, 0x0A];

    // An image with no pixels has no rows to write (the caller refuses
    // such an image before).
    if w == 0 || h == 0 {
        return Err(ImageError::Dimensions {
            width: i64::try_from(w).unwrap_or(i64::MAX),
            height: i64::try_from(h).unwrap_or(i64::MAX),
        });
    }

    let Jbig2Budget {
        max_checks,
        max_bytes,
    } = budget;
    let counter = Arc::new(AtomicU64::new(0));
    let settings = DecodeSettings {
        cancel: Some(CancelHandle::new(move || {
            counter.fetch_add(1, Ordering::Relaxed) >= max_checks
        })),
        memory_limit: Some(max_bytes),
        ..DecodeSettings::default()
    };
    let error = |stage, source| match source {
        DecodeError::Cancelled => {
            log(|| {
                format!(
                    "raster: JBIG2 image of {w} x {h} pixels stopped: its decode passed the \
                     work budget of {max_checks} checks"
                )
            });
            ImageError::Jbig2WorkBudget { max_checks }
        }
        DecodeError::MemoryLimitExceeded => {
            log(|| {
                format!(
                    "raster: JBIG2 image of {w} x {h} pixels stopped: its decode passed the \
                     memory limit of {max_bytes} bytes"
                )
            });
            ImageError::Jbig2MemoryLimit { max_bytes }
        }
        source => ImageError::Jbig2 { stage, source },
    };
    let new_decoder = |source| error("new decoder", source);
    let globals = match globals {
        Some(g) => Some(Globals::new(g, &settings).map_err(new_decoder)?),
        None => None,
    };
    // A PDF stream is in the embedded organization. Some producers put a
    // complete JBIG2 file (with the file header) in the stream; this decoder
    // reads the two forms. The segments of such a file are read as an
    // embedded stream where that is possible: `hayro-jbig2` sorts the
    // segments of a file by number, and a file whose end-of-page segment has
    // the number 0 (jbig2enc writes that) then decodes as a blank page.
    let file;
    let page = if data.starts_with(&FILE_MAGIC) {
        match jbig2_file_segments(data) {
            Some(segments) => {
                Page::new_embedded(segments, globals.as_ref(), &settings).map_err(new_decoder)?
            }
            None => {
                file = File::new(data, &settings).map_err(new_decoder)?;
                file.page(0).ok_or(ImageError::Jbig2NoPage)?
            }
        }
    } else {
        Page::new_embedded(data, globals.as_ref(), &settings).map_err(new_decoder)?
    };
    let bitmap = page.decode().map_err(|source| error("decode", source))?;
    let row_bytes = w.div_ceil(8);
    // White: each bit of a real pixel is 1; the padding bits stay 0. A
    // pixel that the page does not have is white.
    let mut out = vec![0xFF; row_bytes * h];
    if !w.is_multiple_of(8) {
        let pad = 0xFFu8 << (8 - w % 8);
        for row in out.chunks_exact_mut(row_bytes) {
            if let Some(last) = row.last_mut() {
                *last = pad;
            }
        }
    }
    // The rows of the page are words of 32 pixels, the first pixel in the
    // most significant bit, 1 for black; the bits past the page width are
    // not defined.
    let page_w = bitmap.width() as usize;
    for (src, dst) in bitmap.rows().zip(out.chunks_exact_mut(row_bytes)) {
        for (bx, byte) in dst.iter_mut().enumerate() {
            let x = bx * 8;
            if x >= page_w {
                break;
            }
            let word = src.get(bx / 4).copied().unwrap_or(0);
            let mut black = (word >> (24 - 8 * (bx % 4))) as u8;
            if page_w - x < 8 {
                black &= 0xFFu8 << (8 - (page_w - x));
            }
            *byte &= !black;
        }
    }
    Ok(out)
}

/// The segments of the first page of a JBIG2 file in the sequential
/// organization: the bytes after the file header, up to the first
/// end-of-page or end-of-file segment. `None` for the random-access
/// organization and for a file that does not parse.
fn jbig2_file_segments(data: &[u8]) -> Option<&[u8]> {
    let flags = *data.get(8)?;
    if flags & 1 == 0 {
        return None; // random access
    }
    // The page count is present unless bit 1 says that it is not known.
    let start = if flags & 2 == 0 { 13 } else { 9 };
    let mut pos = start;
    loop {
        let header = data.get(pos..)?;
        if header.is_empty() {
            return Some(&data[start..pos]);
        }
        let number = u32::from_be_bytes(header.get(..4)?.try_into().ok()?);
        let seg_flags = *header.get(4)?;
        if matches!(seg_flags & 0x3F, 49 | 51) {
            return Some(&data[start..pos]);
        }
        // Referred-to segments: a count in 3 bits, or the long form.
        let count_byte = *header.get(5)?;
        let (count, mut at) = if count_byte >> 5 == 7 {
            let count = u32::from_be_bytes(header.get(5..9)?.try_into().ok()?) & 0x1FFF_FFFF;
            (count as usize, 9 + (count as usize + 1).div_ceil(8))
        } else {
            (usize::from(count_byte >> 5), 6)
        };
        let ref_size = if number <= 256 {
            1
        } else if number <= 65536 {
            2
        } else {
            4
        };
        at = at.checked_add(count.checked_mul(ref_size)?)?;
        at += if seg_flags & 0x40 != 0 { 4 } else { 1 }; // page association
        let len = u32::from_be_bytes(header.get(at..at + 4)?.try_into().ok()?);
        if len == u32::MAX {
            return None; // a length that is not known
        }
        pos = pos.checked_add(at + 4)?.checked_add(len as usize)?;
    }
}

/// The `/JBIG2Globals` stream of the decode parameters.
fn jbig2_globals(doc: &Document, dict: &Dict) -> Option<Vec<u8>> {
    let parms_dict = |parms: Option<&Object>| {
        if let Some(d) = doc.get_dict(parms) {
            return d.contains_key("JBIG2Globals").then_some(d);
        }
        let arr = doc.get_array(parms)?;
        arr.iter()
            .filter_map(|e| doc.get_dict(Some(e)))
            .find(|d| d.contains_key("JBIG2Globals"))
    };
    // An inline image has its `/DP` written out as `/DecodeParms` already.
    let pd = parms_dict(dict.get("DecodeParms"))?;
    let stream = doc.get_stream(pd.get("JBIG2Globals"))?;
    doc.decoded_stream(&stream)
        .ok()
        .map(|(d, _)| d.into_owned())
}

/// A stencil mask: the fill colour where a sample paints, transparent where
/// it does not.
fn decode_image_mask(
    data: &[u8],
    w: usize,
    h: usize,
    inverted: bool,
    fill: Rgba8,
) -> Result<RgbaImage, ImageError> {
    let row_bytes = w.div_ceil(8);
    if data.len() < row_bytes * h {
        return Err(ImageError::Short {
            what: "image-mask",
            len: data.len(),
            want: row_bytes * h,
        });
    }
    // With the default `/Decode [0 1]` a 0 sample paints.
    let paint_bit = u8::from(inverted);
    let mut img = RgbaImage::new(w, h);
    for y in 0..h {
        let row = &data[y * row_bytes..];
        for x in 0..w {
            if (row[x >> 3] >> (7 - (x & 7))) & 1 == paint_bit {
                img.set(x, y, fill);
            }
        }
    }
    Ok(img)
}

/// Sets the alpha of `base` from the `/SMask` image (nearest sample). A mask
/// that cannot be decoded leaves the image opaque.
fn apply_soft_mask(doc: &Document, s: &Stream, base: &mut RgbaImage) {
    let Some(sm) = doc.get_stream(s.dict.get("SMask")) else {
        return;
    };
    let (data, filter) = match doc.decoded_stream(&sm) {
        Ok(decoded) => decoded,
        Err(e) => {
            log(|| format!("raster: image /SMask: {}", ErrorChain(&e)));
            return;
        }
    };
    let dim = |key: &str| {
        doc.get_int(sm.dict.get(key))
            .and_then(|v| usize::try_from(v).ok())
            .unwrap_or(0)
    };
    let (mw, mh) = (dim("Width"), dim("Height"));
    if mw == 0 || mh == 0 {
        return;
    }
    // The soft mask is a DeviceGray image; its `/Decode` maps the samples as
    // for any image (ISO 32000-1 8.9.5.2, 11.6.5.2).
    let decode = decode_array(doc, sm.dict.get("Decode"));
    let mask = match filter.as_deref() {
        Some("DCTDecode") => decode_jpeg(&data, decode.as_deref()),
        None => {
            let bpc = doc
                .get_int(sm.dict.get("BitsPerComponent"))
                .filter(|&b| b != 0)
                .unwrap_or(8);
            let cs = ImageCs {
                decode,
                ..ImageCs::of(CsKind::Gray)
            };
            decode_raw_image(&data, mw, mh, bpc, &cs)
        }
        Some(_) => return,
    };
    let Ok(mask) = mask else { return };
    let matte = matte_colour(doc, s, &sm);
    for y in 0..base.h {
        // A mask that is smaller than its dictionary says is 0 past its end.
        let my = y * mh / base.h;
        for x in 0..base.w {
            let mx = x * mw / base.w;
            let a = if mx < mask.w && my < mask.h {
                mask.pix[(my * mask.w + mx) * 4]
            } else {
                0
            };
            let p = &mut base.pix[(y * base.w + x) * 4..][..4];
            p[3] = a;
            if let (Some(m), 1..) = (matte, a) {
                unmatte(p, m);
            }
        }
    }
}

/// The `/Matte` colour of a soft mask, as RGB. Its components are in the
/// colour space of the base image (ISO 32000-1 11.6.5.3).
fn matte_colour(doc: &Document, base: &Stream, sm: &Stream) -> Option<Rgba8> {
    let arr = doc.get_array(sm.dict.get("Matte"))?;
    let comps: Vec<f64> = arr
        .iter()
        .map(|e| number(&doc.resolve(e)).unwrap_or(0.0))
        .collect();
    let cs = resolve_image_cs(doc, base.dict.get("ColorSpace")).ok()?;
    if cs.kind == CsKind::Indexed {
        log(|| "raster: /Matte on an /Indexed image unhandled; colours kept".to_string());
        return None;
    }
    Some(components_to_rgba(cs.kind, &comps))
}

/// Removes the matte from a pixel with alpha `p[3] > 0`: the stored colour is
/// `c' = m + a(c - m)`, so `c = m + (c' - m) / a`. In RGB this is exact for a
/// gray or RGB image (the conversion is linear) and near for CMYK.
fn unmatte(p: &mut [u8], m: Rgba8) {
    let a = f64::from(p[3]) / 255.0;
    for (c, m) in p[..3].iter_mut().zip([m.r, m.g, m.b]) {
        let (c1, m) = (f64::from(*c) / 255.0, f64::from(m) / 255.0);
        *c = clamp8(m + (c1 - m) / a);
    }
}

#[cfg(test)]
pub(crate) fn decode_image_xobject(
    doc: &Document,
    s: &Stream,
    fill: Rgba8,
) -> Result<Pixmap, ImageError> {
    decode_image_xobject_with(doc, s, fill, JBIG2_DICTIONARY_BYTES)
}

/// Decodes an image XObject; a JBIG2 image has `jbig2_dictionary_bytes` for
/// its dictionaries (see [`JBIG2_DICTIONARY_BYTES`]).
pub(crate) fn decode_image_xobject_with(
    doc: &Document,
    s: &Stream,
    fill: Rgba8,
    jbig2_dictionary_bytes: usize,
) -> Result<Pixmap, ImageError> {
    let (data, filter) = doc.decoded_stream(s).map_err(ImageError::Stream)?;
    let dim = |key: &str| doc.get_int(s.dict.get(key)).unwrap_or(0);
    let (w, h) = (dim("Width"), dim("Height"));
    if w <= 0 || h <= 0 {
        return Err(ImageError::Dimensions {
            width: w,
            height: h,
        });
    }
    let (w, h) = (w as usize, h as usize);
    if w as u64 > MAX_PIXELS / h as u64 {
        return Err(ImageError::TooLarge {
            width: w,
            height: h,
        });
    }
    let mut data = data;
    let mut filter = filter;
    if filter.as_deref() == Some("JBIG2Decode") {
        let globals = jbig2_globals(doc, &s.dict);
        let budget = Jbig2Budget::with_dictionary_bytes(w, h, jbig2_dictionary_bytes);
        data = decode_jbig2_within(&data, globals.as_deref(), w, h, budget)?.into();
        filter = None; // now a raw 1-bit image
    }
    if matches!(
        doc.resolve_opt(s.dict.get("ImageMask")),
        Some(Object::Boolean(true))
    ) {
        let decode = doc.get_array(s.dict.get("Decode")).filter(|a| a.len() >= 2);
        let inverted = decode.is_some_and(|a| number(&doc.resolve(&a[0])) == Some(1.0));
        return decode_image_mask(&data, w, h, inverted, fill).map(RgbaImage::into_pixmap);
    }
    let mut base = match filter.as_deref() {
        Some("DCTDecode") => {
            decode_jpeg(&data, decode_array(doc, s.dict.get("Decode")).as_deref())?
        }
        None => {
            let bpc = doc
                .get_int(s.dict.get("BitsPerComponent"))
                .filter(|&b| b != 0)
                .unwrap_or(8);
            let mut cs = resolve_image_cs(doc, s.dict.get("ColorSpace"))?;
            cs.decode = if cs.kind == CsKind::Indexed {
                // The identity of an Indexed image is [0 2^bpc-1], so [0 1]
                // is not the identity here.
                decode_numbers(doc, s.dict.get("Decode"))
            } else {
                decode_array(doc, s.dict.get("Decode"))
            };
            decode_raw_image(&data, w, h, bpc, &cs)?
        }
        Some(other) => return Err(ImageError::Filter(other.to_string())),
    };
    apply_soft_mask(doc, s, &mut base);
    Ok(base.into_pixmap())
}

/// The full name of an abbreviated key of an inline image (ISO 32000-1
/// Table 92).
fn inline_full_key(key: &Name) -> Option<&'static str> {
    Some(match key.as_bytes() {
        b"W" => "Width",
        b"H" => "Height",
        b"BPC" => "BitsPerComponent",
        b"CS" => "ColorSpace",
        b"F" => "Filter",
        b"D" => "Decode",
        b"DP" => "DecodeParms",
        b"IM" => "ImageMask",
        b"I" => "Interpolate",
        _ => return None,
    })
}

/// A filter name of an inline image with the abbreviation (ISO 32000-1
/// Table 93) written out in full. Only an inline image may use the
/// abbreviations, so the filter decoder knows only the full names.
fn inline_full_filter(o: &Object) -> Object {
    let full = |name: &Name| match name.as_bytes() {
        b"AHx" => Name::from("ASCIIHexDecode"),
        b"A85" => Name::from("ASCII85Decode"),
        b"LZW" => Name::from("LZWDecode"),
        b"Fl" => Name::from("FlateDecode"),
        b"RL" => Name::from("RunLengthDecode"),
        b"CCF" => Name::from("CCITTFaxDecode"),
        b"DCT" => Name::from("DCTDecode"),
        _ => name.clone(),
    };
    match o {
        Object::Name(n) => Object::Name(full(n)),
        Object::Array(a) => Object::Array(std::sync::Arc::new(
            a.iter()
                .map(|e| match e {
                    Object::Name(n) => Object::Name(full(n)),
                    other => other.clone(),
                })
                .collect(),
        )),
        other => other.clone(),
    }
}

/// Decodes an inline image. The abbreviated keys, colour space names and
/// filter names (ISO 32000-1 Tables 92 and 93) become the full names first.
#[cfg(test)]
pub(crate) fn decode_inline_image(
    doc: &Document,
    dict: &Dict,
    data: &[u8],
    fill: Rgba8,
) -> Result<Pixmap, ImageError> {
    decode_inline_image_with(doc, dict, data, fill, JBIG2_DICTIONARY_BYTES)
}

/// [`decode_inline_image`] with `jbig2_dictionary_bytes` for a JBIG2 image.
pub(crate) fn decode_inline_image_with(
    doc: &Document,
    dict: &Dict,
    data: &[u8],
    fill: Rgba8,
    jbig2_dictionary_bytes: usize,
) -> Result<Pixmap, ImageError> {
    // A null value is an absent key (ISO 32000-1 7.3.9), so it does not
    // hide the same key in the other form (`/DecodeParms null /DP << >>`).
    let present = || dict.iter().filter(|(_, v)| !matches!(v, Object::Null));
    // The abbreviated keys go in first and the other keys after them, so
    // that a full key wins over its abbreviation (`/Width 2 /W 3` is 2 wide),
    // whatever the order of the keys.
    let mut norm = Dict::new();
    for (k, v) in present() {
        if let Some(full) = inline_full_key(k) {
            norm.insert(Name::from(full), v.clone());
        }
    }
    for (k, v) in present() {
        if inline_full_key(k).is_none() {
            norm.insert(k.clone(), v.clone());
        }
    }
    if let Some(filter) = norm.get("Filter") {
        let filter = inline_full_filter(filter);
        norm.insert(Name::from("Filter"), filter);
    }
    if let Some(Object::Name(name)) = norm.get("ColorSpace") {
        let full = match name.as_bytes() {
            b"G" => "DeviceGray",
            b"RGB" => "DeviceRGB",
            b"CMYK" => "DeviceCMYK",
            b"I" => "Indexed",
            _ => "",
        };
        if !full.is_empty() {
            norm.insert(Name::from("ColorSpace"), Object::Name(Name::from(full)));
        }
    }
    let stream = Stream {
        dict: std::sync::Arc::new(norm),
        raw: data.to_vec(),
    };
    decode_image_xobject_with(doc, &stream, fill, jbig2_dictionary_bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_one_bit_image_converts_each_sample_value_once() {
        // A scan page is millions of 1-bit pixels: a colour conversion for
        // each pixel made it slow. Two values, two conversions.
        let (w, h) = (1000, 300);
        let data: Vec<u8> = (0..w / 8 * h).map(|i| (i * 37) as u8).collect();
        let mut conversions = 0;
        let img = decode_raw_counted(&data, w, h, 1, &ImageCs::of(CsKind::Gray), &mut conversions)
            .unwrap();
        assert_eq!(conversions, 2);
        // The first byte, 0, is 8 black pixels; the second, 37, is 00100101.
        let grays: Vec<u8> = img.pix.chunks_exact(4).take(16).map(|p| p[0]).collect();
        assert_eq!(
            grays,
            [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 255, 0, 0, 255, 0, 255]
        );
    }

    /// An embedded JBIG2 stream of one page of `w` x `h` pixels with no
    /// region: each pixel is the default pixel, black or white.
    fn jbig2_blank_page(w: u32, h: u32, black: bool) -> Vec<u8> {
        let mut page_info = Vec::new();
        page_info.extend_from_slice(&w.to_be_bytes());
        page_info.extend_from_slice(&h.to_be_bytes());
        page_info.extend_from_slice(&[0; 8]); // resolution
        page_info.push(if black { 0b101 } else { 0b001 }); // default pixel, lossless
        page_info.extend_from_slice(&[0, 0]); // no striping
        let mut data = vec![0, 0, 0, 0, 48, 0, 1];
        data.extend_from_slice(&(page_info.len() as u32).to_be_bytes());
        data.extend_from_slice(&page_info);
        data.extend_from_slice(&[0, 0, 0, 1, 49, 0, 1, 0, 0, 0, 0]); // end of page
        data
    }

    /// An embedded JBIG2 stream of one white page of `w` x `h` pixels with
    /// one immediate generic region over all of it, MMR coded: each row is
    /// one V0 code (bit 1), a white row like the white reference row.
    fn jbig2_mmr_white_page(w: u32, h: u32) -> Vec<u8> {
        jbig2_mmr_white_regions(w, h, 1)
    }

    /// [`jbig2_mmr_white_page`] with `n` such regions, each over all of the
    /// page.
    fn jbig2_mmr_white_regions(w: u32, h: u32, n: u32) -> Vec<u8> {
        let mut data = jbig2_blank_page(w, h, false);
        // Take off the end-of-page segment; it goes after the regions.
        data.truncate(data.len() - 11);
        let mut region = Vec::new();
        region.extend_from_slice(&w.to_be_bytes());
        region.extend_from_slice(&h.to_be_bytes());
        region.extend_from_slice(&[0; 8]); // x, y
        region.push(0); // combination operator OR
        region.push(1); // MMR
        region.extend(std::iter::repeat_n(0xFF, h.div_ceil(8) as usize));
        for i in 1..=n {
            data.extend_from_slice(&i.to_be_bytes());
            data.extend_from_slice(&[38, 0, 1]); // immediate lossless generic region
            data.extend_from_slice(&(region.len() as u32).to_be_bytes());
            data.extend_from_slice(&region);
        }
        data.extend_from_slice(&(n + 1).to_be_bytes());
        data.extend_from_slice(&[49, 0, 1, 0, 0, 0, 0]); // end of page
        data
    }

    // An MMR region makes a check at each row, and the decoder frees the
    // memory of a segment at its end, so regions over all of the page can
    // follow one another within the memory limit. The row allowance of 16
    // checks for each row let 16 such regions decode (about 3330 checks
    // each for 2550 x 3305); the allowance now follows the pixels too, so
    // a page holds about one.
    #[test]
    fn many_mmr_regions_over_a_page_pass_the_work_budget() {
        let (w, h) = (2550, 3305);
        let one = decode_jbig2(
            &jbig2_mmr_white_regions(w, h, 1),
            None,
            w as usize,
            h as usize,
        );
        assert!(one.is_ok(), "{:?}", one.err());
        let eight = decode_jbig2(
            &jbig2_mmr_white_regions(w, h, 8),
            None,
            w as usize,
            h as usize,
        );
        assert!(
            matches!(eight, Err(ImageError::Jbig2WorkBudget { .. })),
            "{:?}",
            eight.err()
        );
    }

    #[test]
    fn a_jbig2_image_with_no_pixels_is_an_error() {
        let data = jbig2_blank_page(1, 1, false);
        for (w, h) in [(0, 5), (5, 0)] {
            assert!(matches!(
                decode_jbig2(&data, None, w, h),
                Err(ImageError::Dimensions { .. })
            ));
        }
    }

    // The decoder also checks its budget at each row of an MMR region, at
    // each segment and at each bitplane, not only every 2^16 units of
    // work. A tall, narrow MMR image makes about one check for each row.
    #[test]
    fn a_valid_mmr_image_decodes_within_its_work_budget() {
        for (w, h) in [(850, 1100), (600, 3000)] {
            let res = decode_jbig2(&jbig2_mmr_white_page(w, h), None, w as usize, h as usize);
            let page = res.unwrap_or_else(|e| panic!("{w} x {h}: {e:?}"));
            assert_eq!(page.len(), (w as usize).div_ceil(8) * h as usize);
        }
    }

    #[test]
    fn jbig2_rows_keep_their_padding_bits_zero() {
        // 13 pixels: two bytes a row, the last 3 bits of each row padding.
        let white = decode_jbig2(&jbig2_blank_page(13, 2, false), None, 13, 2).unwrap();
        assert_eq!(white, [0xFF, 0b1111_1000, 0xFF, 0b1111_1000]);
        let black = decode_jbig2(&jbig2_blank_page(13, 2, true), None, 13, 2).unwrap();
        assert_eq!(black, [0; 4]);
        // A page smaller than the image: the pixels it does not have are
        // white.
        let small = decode_jbig2(&jbig2_blank_page(9, 1, true), None, 13, 2).unwrap();
        assert_eq!(small, [0x00, 0b0111_1000, 0xFF, 0b1111_1000]);
    }

    /// The bytes of a PDF file of the repository, by its path from this crate.
    fn jbig2_pdf(rel: &str) -> Vec<u8> {
        std::fs::read(format!("{}{rel}", env!("CARGO_MANIFEST_DIR"))).unwrap()
    }

    /// The JBIG2 file in the first stream of `pdf`.
    fn jbig2_stream(pdf: &[u8]) -> &[u8] {
        let start = pdf.windows(4).position(|w| w == b"\x97JB2").unwrap();
        let len = pdf[start..]
            .windows(9)
            .position(|w| w == b"endstream")
            .unwrap();
        &pdf[start..start + len]
    }

    // The symbol dictionary of this fuzz input has empty height classes with
    // no end past the end of its data. hayro-jbig2 0.5 allows as many empty
    // height classes as new symbols (0.4 read 2^32 of them), so the decode
    // fails at once, within its budget.
    #[test]
    fn jbig2_empty_height_classes_end_the_decode() {
        let pdf = jbig2_pdf("/../omnidoc/tests/fuzz_regressions/open_pdf-4.bin");
        let res = decode_jbig2(jbig2_stream(&pdf), None, 2550, 3305);
        assert!(
            matches!(
                res,
                Err(ImageError::Jbig2 {
                    stage: "decode",
                    source: hayro_jbig2::DecodeError::Symbol(hayro_jbig2::SymbolError::Invalid),
                })
            ),
            "{:?}",
            res.as_ref().err()
        );
    }

    // A fuzz input (open_pdf: jbig2-scan.pdf with damaged symbol data) made
    // the decoder read 2^32 empty height classes of a symbol dictionary
    // past the end of its data: 28 s natively, over 30 s in the fuzz build.
    // The budget stops such a decode; a valid scan decodes within it.
    #[test]
    fn jbig2_decode_stops_at_its_work_budget() {
        let pdf = jbig2_pdf("/../../testdata/external/pdf/jbig2-scan.pdf");
        let data = jbig2_stream(&pdf);
        let (w, h) = (2550, 3305);
        let page = decode_jbig2(data, None, w, h).unwrap();
        assert!(page.iter().any(|&b| b != 0xFF), "a blank page");
        let budget = Jbig2Budget {
            max_checks: 2,
            ..Jbig2Budget::of(w, h)
        };
        let (res, logs) =
            omnidoc_testlog::messages(|| decode_jbig2_within(data, None, w, h, budget));
        assert!(
            matches!(res, Err(ImageError::Jbig2WorkBudget { max_checks: 2 })),
            "{:?}",
            res.as_ref().err()
        );
        assert!(
            logs.iter().any(|m| m.contains("work budget of 2 checks")),
            "{logs:?}"
        );
    }

    // A fuzz input (open_pdf: jbig2-scan.pdf cut short in its symbol data)
    // has a symbol dictionary of 1620 symbols past the end of its data, up
    // to 11 035 x 323 pixels each: 2.8 billion pixels for a page of 8.4
    // million. Within the work budget that took 37 s in the fuzz build; the
    // memory limit stops it after a small part of those symbols.
    // The page bitmap of the decoder has rows of 32-bit words, so a one
    // pixel wide image of 2^27 rows (within MAX_PIXELS) took 512 MiB a page
    // bitmap: a limit of 2 GiB, over the 1 GiB default of hayro-jbig2.
    #[test]
    fn the_jbig2_memory_limit_has_a_cap() {
        let cap = JBIG2_PAGE_BITMAPS * (MAX_PIXELS as usize / 8) + JBIG2_DICTIONARY_BYTES;
        for (w, h) in [(1, 1 << 27), (1 << 27, 1), (1 << 13, 1 << 14)] {
            let max_bytes = Jbig2Budget::of(w, h).max_bytes;
            assert!(max_bytes <= cap, "{w} x {h}: {max_bytes} > {cap}");
        }
    }

    #[test]
    fn jbig2_symbols_past_the_memory_limit_stop_the_decode() {
        let pdf = jbig2_pdf("/../omnidoc/tests/fuzz_regressions/open_pdf-5.bin");
        let (w, h) = (2550, 3305);
        let max_bytes = Jbig2Budget::of(w, h).max_bytes;
        assert_eq!(max_bytes, 4 * 80 * 4 * 3305 + (32 << 20));
        let (res, logs) =
            omnidoc_testlog::messages(|| decode_jbig2(jbig2_stream(&pdf), None, w, h));
        assert!(
            matches!(res, Err(ImageError::Jbig2MemoryLimit { max_bytes: m }) if m == max_bytes),
            "{:?}",
            res.as_ref().err()
        );
        let want = format!("memory limit of {max_bytes} bytes");
        assert!(logs.iter().any(|m| m.contains(&want)), "{logs:?}");
    }

    #[test]
    fn raw_samples_of_two_and_four_bits() {
        // Rows of 5 pixels: the last byte of each row has padding bits.
        let cs = ImageCs::of(CsKind::Gray);
        let img = decode_raw_image(&[0b00_01_10_11, 0b11_00_00_00, 0, 0], 5, 2, 2, &cs).unwrap();
        let grays: Vec<u8> = img.pix.chunks_exact(4).map(|p| p[0]).collect();
        assert_eq!(grays, [0, 85, 170, 255, 255, 0, 0, 0, 0, 0]);
        let img = decode_raw_image(&[0x0F, 0x80, 0x10], 3, 1, 4, &cs).unwrap();
        let grays: Vec<u8> = img.pix.chunks_exact(4).map(|p| p[0]).collect();
        assert_eq!(grays, [0, 255, 136]);
        assert!(img.pix.chunks_exact(4).all(|p| p[3] == 255));
    }

    #[test]
    fn raw_gray_and_indexed() {
        let cs = ImageCs::of(CsKind::Gray);
        let img = decode_raw_image(&[0b1010_0000], 3, 1, 1, &cs).unwrap();
        assert_eq!(
            img.pix,
            [255, 255, 255, 255, 0, 0, 0, 255, 255, 255, 255, 255]
        );
        assert!(decode_raw_image(&[0], 9, 1, 1, &cs).is_err(), "short data");
        assert!(decode_raw_image(&[0], 1, 1, 3, &cs).is_err(), "bad depth");

        let palette = vec![Rgba8::new(1, 2, 3, 255), Rgba8::new(9, 8, 7, 255)];
        let cs = ImageCs {
            palette,
            ..ImageCs::of(CsKind::Indexed)
        };
        let img = decode_raw_image(&[1, 0, 7], 3, 1, 8, &cs).unwrap();
        assert_eq!(
            img.pix,
            [9, 8, 7, 255, 1, 2, 3, 255, 0, 0, 0, 255],
            "an index past the palette is black"
        );
    }

    #[test]
    fn sixteen_bit_samples() {
        // A sample is the full big-endian value over 65535 (ISO 32000-1 8.9.5.2).
        let data = [0xFF, 0xFF, 0x80, 0x00, 0x7F, 0x7F];
        let img = decode_raw_image(&data, 1, 1, 16, &ImageCs::of(CsKind::Rgb)).unwrap();
        assert_eq!(img.pix, [255, 128, 127, 255]);
        let img = decode_raw_image(&data, 3, 1, 16, &ImageCs::of(CsKind::Gray)).unwrap();
        assert_eq!(
            img.pix,
            [255, 255, 255, 255, 128, 128, 128, 255, 127, 127, 127, 255]
        );
        // /Decode maps 0..65535 to Dmin..Dmax.
        let cs = ImageCs {
            decode: Some(vec![1.0, 0.0]),
            ..ImageCs::of(CsKind::Gray)
        };
        let img = decode_raw_image(&[0xFF, 0xFF, 0x00, 0x00, 0x40, 0x00], 3, 1, 16, &cs).unwrap();
        assert_eq!(
            img.pix,
            [0, 0, 0, 255, 255, 255, 255, 255, 191, 191, 191, 255]
        );
    }

    /// An unfiltered image stream with these entries.
    fn image_stream(entries: Vec<(&str, Object)>, raw: Vec<u8>) -> std::sync::Arc<Stream> {
        let dict: Dict = entries
            .into_iter()
            .map(|(k, v)| (Name::from(k), v))
            .collect();
        std::sync::Arc::new(Stream {
            dict: std::sync::Arc::new(dict),
            raw,
        })
    }

    fn name(n: &str) -> Object {
        Object::Name(Name::from(n))
    }

    /// A 1x1 RGB image with a 1x1 gray soft mask.
    fn smask_image(rgb: [u8; 3], alpha: u8, matte: Option<[f64; 3]>) -> Pixmap {
        let mut mask = vec![
            ("Width", Object::Integer(1)),
            ("Height", Object::Integer(1)),
            ("ColorSpace", name("DeviceGray")),
            ("BitsPerComponent", Object::Integer(8)),
        ];
        if let Some(m) = matte {
            let arr = m.iter().map(|&x| Object::Real(x)).collect();
            mask.push(("Matte", Object::Array(std::sync::Arc::new(arr))));
        }
        let base = image_stream(
            vec![
                ("Width", Object::Integer(1)),
                ("Height", Object::Integer(1)),
                ("ColorSpace", name("DeviceRGB")),
                ("BitsPerComponent", Object::Integer(8)),
                ("SMask", Object::Stream(image_stream(mask, vec![alpha]))),
            ],
            rgb.to_vec(),
        );
        decode_image_xobject(&Document::empty(), &base, Rgba8::default()).unwrap()
    }

    #[test]
    fn smask_colours_are_straight() {
        // ISO 32000-1 11.6.5.3: with no /Matte the colours under a soft mask
        // are not premultiplied, so they stay as they are.
        let pix = smask_image([0, 255, 0], 128, None);
        assert_eq!(pix.alpha, AlphaKind::Straight);
        assert_eq!(pix.data, [0, 255, 0, 128]);
        let pix = smask_image([100, 50, 200], 1, None);
        assert_eq!(pix.data, [100, 50, 200, 1]);
    }

    #[test]
    fn smask_matte_is_removed() {
        // c' = m + a(c - m): green at a = 128/255 is (0, 128, 0) on black
        // and (127, 255, 127) on white.
        let pix = smask_image([0, 128, 0], 128, Some([0.0; 3]));
        assert_eq!(pix.data, [0, 255, 0, 128]);
        let pix = smask_image([127, 255, 127], 128, Some([1.0; 3]));
        assert_eq!(pix.data, [0, 255, 0, 128]);
        // A colour past the range that the matte permits is cut to 0..255.
        let pix = smask_image([200, 0, 0], 64, Some([0.0; 3]));
        assert_eq!(pix.data, [255, 0, 0, 64]);
    }

    // Rule `raster-decode-smask-indexed` (ISO 32000-1 8.9.5.2).
    #[test]
    fn smask_decode_is_read() {
        let mask = image_stream(
            vec![
                ("Width", Object::Integer(2)),
                ("Height", Object::Integer(1)),
                ("ColorSpace", name("DeviceGray")),
                ("BitsPerComponent", Object::Integer(8)),
                (
                    "Decode",
                    Object::Array(std::sync::Arc::new(vec![
                        Object::Integer(1),
                        Object::Integer(0),
                    ])),
                ),
            ],
            vec![0, 64],
        );
        let base = image_stream(
            vec![
                ("Width", Object::Integer(2)),
                ("Height", Object::Integer(1)),
                ("ColorSpace", name("DeviceGray")),
                ("BitsPerComponent", Object::Integer(8)),
                ("SMask", Object::Stream(mask)),
            ],
            vec![100, 100],
        );
        let pix = decode_image_xobject(&Document::empty(), &base, Rgba8::default()).unwrap();
        assert_eq!(pix.data, [100, 100, 100, 255, 100, 100, 100, 191]);
    }

    /// A 1x1 gray JPEG of the value 64 (quality 100).
    const GRAY_64_JPEG: &[u8] = &[
        0xff, 0xd8, 0xff, 0xe0, 0x00, 0x10, 0x4a, 0x46, 0x49, 0x46, 0x00, 0x01, 0x01, 0x00, 0x00,
        0x01, 0x00, 0x01, 0x00, 0x00, 0xff, 0xdb, 0x00, 0x43, 0x00, 0x01, 0x01, 0x01, 0x01, 0x01,
        0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01,
        0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01,
        0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01,
        0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0xff,
        0xc0, 0x00, 0x0b, 0x08, 0x00, 0x01, 0x00, 0x01, 0x01, 0x01, 0x11, 0x00, 0xff, 0xc4, 0x00,
        0x1f, 0x00, 0x00, 0x01, 0x05, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0a, 0x0b,
        0xff, 0xc4, 0x00, 0xb5, 0x10, 0x00, 0x02, 0x01, 0x03, 0x03, 0x02, 0x04, 0x03, 0x05, 0x05,
        0x04, 0x04, 0x00, 0x00, 0x01, 0x7d, 0x01, 0x02, 0x03, 0x00, 0x04, 0x11, 0x05, 0x12, 0x21,
        0x31, 0x41, 0x06, 0x13, 0x51, 0x61, 0x07, 0x22, 0x71, 0x14, 0x32, 0x81, 0x91, 0xa1, 0x08,
        0x23, 0x42, 0xb1, 0xc1, 0x15, 0x52, 0xd1, 0xf0, 0x24, 0x33, 0x62, 0x72, 0x82, 0x09, 0x0a,
        0x16, 0x17, 0x18, 0x19, 0x1a, 0x25, 0x26, 0x27, 0x28, 0x29, 0x2a, 0x34, 0x35, 0x36, 0x37,
        0x38, 0x39, 0x3a, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48, 0x49, 0x4a, 0x53, 0x54, 0x55, 0x56,
        0x57, 0x58, 0x59, 0x5a, 0x63, 0x64, 0x65, 0x66, 0x67, 0x68, 0x69, 0x6a, 0x73, 0x74, 0x75,
        0x76, 0x77, 0x78, 0x79, 0x7a, 0x83, 0x84, 0x85, 0x86, 0x87, 0x88, 0x89, 0x8a, 0x92, 0x93,
        0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9a, 0xa2, 0xa3, 0xa4, 0xa5, 0xa6, 0xa7, 0xa8, 0xa9,
        0xaa, 0xb2, 0xb3, 0xb4, 0xb5, 0xb6, 0xb7, 0xb8, 0xb9, 0xba, 0xc2, 0xc3, 0xc4, 0xc5, 0xc6,
        0xc7, 0xc8, 0xc9, 0xca, 0xd2, 0xd3, 0xd4, 0xd5, 0xd6, 0xd7, 0xd8, 0xd9, 0xda, 0xe1, 0xe2,
        0xe3, 0xe4, 0xe5, 0xe6, 0xe7, 0xe8, 0xe9, 0xea, 0xf1, 0xf2, 0xf3, 0xf4, 0xf5, 0xf6, 0xf7,
        0xf8, 0xf9, 0xfa, 0xff, 0xda, 0x00, 0x08, 0x01, 0x01, 0x00, 0x00, 0x3f, 0x00, 0xfe, 0x7f,
        0xeb, 0xff, 0xd9,
    ];

    #[test]
    fn gray_jpeg_smask_decode_is_read() {
        let decode = |d: [i64; 2]| {
            Object::Array(std::sync::Arc::new(
                d.iter().map(|&v| Object::Integer(v)).collect(),
            ))
        };
        let alpha = |mask_decode: Option<[i64; 2]>| {
            let mut entries = vec![
                ("Width", Object::Integer(1)),
                ("Height", Object::Integer(1)),
                ("ColorSpace", name("DeviceGray")),
                ("BitsPerComponent", Object::Integer(8)),
                ("Filter", name("DCTDecode")),
            ];
            if let Some(d) = mask_decode {
                entries.push(("Decode", decode(d)));
            }
            let mask = image_stream(entries, GRAY_64_JPEG.to_vec());
            let base = image_stream(
                vec![
                    ("Width", Object::Integer(1)),
                    ("Height", Object::Integer(1)),
                    ("ColorSpace", name("DeviceGray")),
                    ("BitsPerComponent", Object::Integer(8)),
                    ("SMask", Object::Stream(mask)),
                ],
                vec![100],
            );
            decode_image_xobject(&Document::empty(), &base, Rgba8::default())
                .unwrap()
                .data[3]
        };
        let plain = alpha(None);
        assert!(plain.abs_diff(64) <= 1, "{plain}");
        assert_eq!(alpha(Some([1, 0])), 255 - plain);
    }

    #[test]
    fn indexed_decode_is_read() {
        let indexed = |decode: Vec<Object>| {
            let cs = Object::Array(std::sync::Arc::new(vec![
                name("Indexed"),
                name("DeviceRGB"),
                Object::Integer(2),
                Object::String(vec![255, 0, 0, 0, 255, 0, 0, 0, 255]),
            ]));
            let s = image_stream(
                vec![
                    ("Width", Object::Integer(3)),
                    ("Height", Object::Integer(1)),
                    ("ColorSpace", cs),
                    ("BitsPerComponent", Object::Integer(2)),
                    ("Decode", Object::Array(std::sync::Arc::new(decode))),
                ],
                vec![0b0001_1000],
            );
            decode_image_xobject(&Document::empty(), &s, Rgba8::default())
                .unwrap()
                .data
        };
        let (red, green, blue) = ([255, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255]);
        // The samples are 0, 1 and 2. The default Decode is [0 3].
        let int = Object::Integer;
        assert_eq!(indexed(vec![int(0), int(3)]), [red, green, blue].concat());
        // [3 0] maps a sample s to the index 3 - s; 3 is past the palette,
        // which is black.
        let black = [0, 0, 0, 255];
        assert_eq!(indexed(vec![int(3), int(0)]), [black, blue, green].concat());
        // [0 1] maps 0, 1 and 2 to 0, 1/3 and 2/3, which round to 0, 0, 1.
        assert_eq!(indexed(vec![int(0), int(1)]), [red, red, green].concat());
    }

    // Rule `pdf-null-decodeparms`: a null value is an absent key (ISO
    // 32000-1 7.3.9), so a null `/DecodeParms` does not hide `/DP`.
    #[test]
    fn inline_image_null_decode_parms() {
        // zlib of the PNG predictor rows `[0, 10]` and `[2, 5]` (one column).
        let rows_zlib = [
            0x78, 0x01, 0x01, 0x04, 0x00, 0xfb, 0xff, 0x00, 0x0a, 0x02, 0x05, 0x00, 0x2b, 0x00,
            0x12,
        ];
        let parms: Dict = [(Name::from("Predictor"), Object::Integer(12))]
            .into_iter()
            .collect();
        let dict: Dict = [
            ("W", Object::Integer(1)),
            ("H", Object::Integer(2)),
            ("BPC", Object::Integer(8)),
            ("CS", name("G")),
            ("F", name("Fl")),
            ("DecodeParms", Object::Null),
            ("DP", Object::Dict(std::sync::Arc::new(parms))),
        ]
        .into_iter()
        .map(|(k, v)| (Name::from(k), v))
        .collect();
        let pix =
            decode_inline_image(&Document::empty(), &dict, &rows_zlib, Rgba8::default()).unwrap();
        assert_eq!(pix.data, [10, 10, 10, 255, 15, 15, 15, 255]);
    }

    fn inline(entries: &[(&str, Object)], data: &[u8]) -> Result<Pixmap, ImageError> {
        let dict: Dict = entries
            .iter()
            .map(|(k, v)| (Name::from(*k), v.clone()))
            .collect();
        decode_inline_image(&Document::empty(), &dict, data, Rgba8::default())
    }

    // Rule `filter-abbreviations-inline-only`: an inline image writes its
    // abbreviated filter names out in full (ISO 32000-1 Table 93), the only
    // place where they are allowed; a full key wins over its abbreviation.
    #[test]
    fn inline_image_abbreviations() {
        let filters = Object::Array(std::sync::Arc::new(vec![name("AHx"), name("RL")]));
        let pix = inline(
            &[
                ("W", Object::Integer(2)),
                ("H", Object::Integer(1)),
                ("BPC", Object::Integer(8)),
                ("CS", name("G")),
                ("F", filters),
            ],
            // Run-length: copy the 2 bytes 0x10 0x20, then the end.
            b"01 10 20 80>",
        )
        .unwrap();
        assert_eq!(pix.data, [0x10, 0x10, 0x10, 255, 0x20, 0x20, 0x20, 255]);

        // The full keys say 1 x 1 gray; the abbreviations say 2 x 1 RGB, for
        // which the one byte is short.
        let pix = inline(
            &[
                ("W", Object::Integer(2)),
                ("Width", Object::Integer(1)),
                ("H", Object::Integer(1)),
                ("Height", Object::Integer(1)),
                ("BPC", Object::Integer(4)),
                ("BitsPerComponent", Object::Integer(8)),
                ("CS", name("RGB")),
                ("ColorSpace", name("G")),
                ("F", name("AHx")),
                ("Filter", Object::Null),
            ],
            b"80>",
        )
        .unwrap();
        assert_eq!(pix.data, [0x80, 0x80, 0x80, 255]);
    }

    #[test]
    fn stencil_mask() {
        let fill = Rgba8::new(10, 20, 30, 255);
        let img = decode_image_mask(&[0b0100_0000], 2, 1, false, fill).unwrap();
        assert_eq!(img.pix, [10, 20, 30, 255, 0, 0, 0, 0]);
        let img = decode_image_mask(&[0b0100_0000], 2, 1, true, fill).unwrap();
        assert_eq!(img.pix, [0, 0, 0, 0, 10, 20, 30, 255]);
    }
}
