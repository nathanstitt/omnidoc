//! PDF image decoding: image XObjects and inline images to RGBA. Port of Go
//! `image.go` and the image functions of `page.go`.

use omnidoc_pdf::{debug, number, Dict, Document, Name, Object, Stream};
use omnidoc_render::{clamp8, cmyk_to_rgba, gray_to_rgba, rgb_to_rgba, AlphaKind, Pixmap, Rgba8};

use crate::page::log;

/// The limit on the pixels of a page and of an image.
pub(crate) const MAX_PIXELS: u64 = 1 << 27;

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

/// The limit on `/Alternate` chains. (Go has no limit; a cycle there
/// overflows its stack.)
const MAX_CS_DEPTH: usize = 16;

pub(crate) fn resolve_image_cs(doc: &Document, cs: Option<&Object>) -> Result<ImageCs, String> {
    resolve_cs_depth(doc, cs, 0)
}

/// The colour space of a shading, as [`resolve_image_cs`]. (Go resolved a
/// shading space with no logger, so its fallbacks to RGB were not logged.)
pub(crate) fn resolve_shading_cs(doc: &Document, cs: Option<&Object>) -> Result<ImageCs, String> {
    resolve_cs_depth(doc, cs, 0)
}

fn resolve_cs_depth(doc: &Document, cs: Option<&Object>, depth: usize) -> Result<ImageCs, String> {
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

fn resolve_cs_array(doc: &Document, arr: &[Object], depth: usize) -> Result<ImageCs, String> {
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

fn resolve_indexed_cs(doc: &Document, arr: &[Object], depth: usize) -> Result<ImageCs, String> {
    if arr.len() < 4 {
        return Err("malformed /Indexed color space".into());
    }
    let base = resolve_cs_depth(doc, Some(&arr[1]), depth + 1)?;
    if base.kind == CsKind::Indexed {
        return Err("/Indexed base may not be Indexed".into());
    }
    let hival = doc.get_int(Some(&arr[2])).unwrap_or(0);
    if !(0..=255).contains(&hival) {
        return Err(format!("/Indexed hival {hival} out of range"));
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
    /// colours under a soft mask are straight (ISO 32000-1 11.6.5.3). (Go
    /// divided them by the alpha as if they were premultiplied, and wrapped
    /// above 255: rule raster-smask-straight.)
    pub fn into_pixmap(mut self) -> Pixmap {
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
            // The full big-endian value. (Go read the high byte only and
            // divided it by 65535, so a 16-bit image was almost black: rule
            // raster-16bit.)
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
) -> Result<RgbaImage, String> {
    if !matches!(bpc, 1 | 2 | 4 | 8 | 16) {
        return Err(format!("unsupported BitsPerComponent {bpc}"));
    }
    if w == 0 || h == 0 {
        return Err(format!("bad image dimensions {w}x{h}"));
    }
    if w as u64 > MAX_PIXELS / h as u64 {
        return Err(format!("image {w}x{h} exceeds the {MAX_PIXELS}-pixel cap"));
    }
    let bpc = bpc as usize;
    let row_bytes = (w * cs.n_comps * bpc).div_ceil(8);
    if data.len() < row_bytes * h {
        return Err(format!(
            "short sample data: {} < {}",
            data.len(),
            row_bytes * h
        ));
    }
    let max_val = f64::from((1u32 << bpc) - 1);
    let mut img = RgbaImage::new(w, h);
    let mut comps = vec![0.0; cs.n_comps];
    for y in 0..h {
        let mut bits = BitReader {
            data: &data[y * row_bytes..(y + 1) * row_bytes],
            bpc,
            byte_pos: 0,
            bit_pos: 0,
        };
        for x in 0..w {
            let color = if cs.kind == CsKind::Indexed {
                cs.palette
                    .get(bits.next() as usize)
                    .copied()
                    .unwrap_or_default()
            } else {
                for (c, slot) in comps.iter_mut().enumerate() {
                    *slot = f64::from(bits.next()) / max_val;
                    if let Some([lo, hi]) = cs.decode.as_ref().and_then(|d| d.get(2 * c..2 * c + 2))
                    {
                        *slot = lo + *slot * (hi - lo);
                    }
                }
                components_to_rgba(cs.kind, &comps)
            };
            img.set(x, y, Rgba8 { a: 0xFF, ..color });
        }
    }
    Ok(img)
}

/// The numbers of a `/Decode` array. `None` if it is absent or the identity.
fn decode_array(doc: &Document, o: Option<&Object>) -> Option<Vec<f64>> {
    let arr = doc.get_array(o).filter(|a| !a.is_empty())?;
    let out: Vec<f64> = arr
        .iter()
        .map(|e| number(&doc.resolve(e)).unwrap_or(0.0))
        .collect();
    let identity = out.iter().enumerate().all(|(i, &v)| v == (i % 2) as f64);
    (!identity).then_some(out)
}

/// Decodes a JPEG to RGBA. `/Decode` remaps the samples before the colour
/// conversion (of a CMYK image) or after it (RGB).
///
/// PORT-NOTE: the decoder is `zune-jpeg`, not Go `image/jpeg`; a sample can
/// differ by 2 (docs/port/PARITY-CONTRACT.md). No fixture has a CMYK JPEG, so that path
/// is not compared with Go.
fn decode_jpeg(data: &[u8], decode: Option<&[f64]>) -> Result<RgbaImage, String> {
    use zune_jpeg::zune_core::bytestream::ZCursor;
    use zune_jpeg::zune_core::colorspace::ColorSpace;
    use zune_jpeg::zune_core::options::DecoderOptions;

    let headers = {
        let mut probe = zune_jpeg::JpegDecoder::new(ZCursor::new(data));
        probe
            .decode_headers()
            .map_err(|e| format!("jpeg decode: {e}"))?;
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
    let samples = decoder.decode().map_err(|e| format!("jpeg decode: {e}"))?;
    let info = decoder.info().ok_or("jpeg decode: no image info")?;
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
            // Go `color.CMYKToRGB`.
            let w = 0xFFFF - u32::from(v[3]) * 0x101;
            let ch = |c: u8| (((0xFFFF - u32::from(c) * 0x101) * w / 0xFFFF) >> 8) as u8;
            px.copy_from_slice(&[ch(v[0]), ch(v[1]), ch(v[2]), 255]);
        }
    } else {
        let step = if gray { 1 } else { 3 };
        let dec = decode.filter(|d| d.len() == 6);
        for (px, s) in img.pix.chunks_exact_mut(4).zip(samples.chunks_exact(step)) {
            let mut v = if gray { [s[0]; 3] } else { [s[0], s[1], s[2]] };
            if let Some(dec) = dec {
                v = std::array::from_fn(|c| remap(v[c], c, dec));
            }
            px.copy_from_slice(&[v[0], v[1], v[2], 255]);
        }
    }
    Ok(img)
}

/// Decodes a JBIG2 image to packed 1-bit rows in the PDF sense (0 is black).
fn decode_jbig2(
    data: &[u8],
    globals: Option<&[u8]>,
    w: usize,
    h: usize,
) -> Result<Vec<u8>, String> {
    use hayro_jbig2::{DecodeSettings, Decoder, File, Globals, Page};

    const FILE_MAGIC: [u8; 8] = [0x97, b'J', b'B', b'2', 0x0D, 0x0A, 0x1A, 0x0A];

    struct Rows {
        row_bytes: usize,
        w: usize,
        h: usize,
        /// 1 is white. A pixel that the page does not have is white.
        out: Vec<u8>,
        x: usize,
        y: usize,
    }
    impl Rows {
        fn black(&mut self, x: usize) {
            if x < self.w && self.y < self.h {
                self.out[self.y * self.row_bytes + x / 8] &= !(0x80 >> (x % 8));
            }
        }
    }
    impl Decoder for Rows {
        fn push_pixel(&mut self, black: bool) {
            if black {
                self.black(self.x);
            }
            self.x += 1;
        }
        fn push_pixel_chunk(&mut self, black: bool, chunk_count: u32) {
            for _ in 0..chunk_count as usize * 8 {
                self.push_pixel(black);
            }
        }
        fn next_line(&mut self) {
            (self.x, self.y) = (0, self.y + 1);
        }
    }

    let settings = DecodeSettings::default();
    let globals = match globals {
        Some(g) => {
            Some(Globals::new(g, &settings).map_err(|e| format!("jbig2: new decoder: {e}"))?)
        }
        None => None,
    };
    // A PDF stream is in the embedded organization. Some producers put a
    // complete JBIG2 file (with the file header) in the stream; the Go decoder
    // reads the two forms. The segments of such a file are read as an
    // embedded stream where that is possible: `hayro-jbig2` sorts the
    // segments of a file by number, and a file whose end-of-page segment has
    // the number 0 (jbig2enc writes that) then decodes as a blank page.
    let file;
    let page = if data.starts_with(&FILE_MAGIC) {
        match jbig2_file_segments(data) {
            Some(segments) => Page::new_embedded(segments, globals.as_ref(), &settings)
                .map_err(|e| format!("jbig2: new decoder: {e}"))?,
            None => {
                file =
                    File::new(data, &settings).map_err(|e| format!("jbig2: new decoder: {e}"))?;
                file.page(0)
                    .ok_or("jbig2: new decoder: the file has no page")?
            }
        }
    } else {
        Page::new_embedded(data, globals.as_ref(), &settings)
            .map_err(|e| format!("jbig2: new decoder: {e}"))?
    };
    let row_bytes = w.div_ceil(8);
    let mut rows = Rows {
        row_bytes,
        w,
        h,
        out: vec![0; row_bytes * h],
        x: 0,
        y: 0,
    };
    // White: each bit of a real pixel is 1; the padding bits stay 0.
    for y in 0..h {
        for x in 0..w {
            rows.out[y * row_bytes + x / 8] |= 0x80 >> (x % 8);
        }
    }
    page.decode(&mut rows)
        .map_err(|e| format!("jbig2: decode: {e}"))?;
    Ok(rows.out)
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
) -> Result<RgbaImage, String> {
    let row_bytes = w.div_ceil(8);
    if data.len() < row_bytes * h {
        return Err(format!(
            "short image-mask data: {} < {}",
            data.len(),
            row_bytes * h
        ));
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
            log(|| format!("raster: image /SMask: {e}"));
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
    let mask = match filter.as_deref() {
        Some("DCTDecode") => decode_jpeg(&data, None),
        None => {
            let bpc = doc
                .get_int(sm.dict.get("BitsPerComponent"))
                .filter(|&b| b != 0)
                .unwrap_or(8);
            decode_raw_image(&data, mw, mh, bpc, &ImageCs::of(CsKind::Gray))
        }
        Some(_) => return,
    };
    let Ok(mask) = mask else { return };
    let matte = matte_colour(doc, s, &sm);
    for y in 0..base.h {
        // Go reads past a mask that is smaller than its dictionary says as 0.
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

pub(crate) fn decode_image_xobject(
    doc: &Document,
    s: &Stream,
    fill: Rgba8,
) -> Result<Pixmap, String> {
    let (data, filter) = doc.decoded_stream(s).map_err(|e| e.to_string())?;
    let dim = |key: &str| doc.get_int(s.dict.get(key)).unwrap_or(0);
    let (w, h) = (dim("Width"), dim("Height"));
    if w <= 0 || h <= 0 {
        return Err(format!("bad dimensions {w}x{h}"));
    }
    let (w, h) = (w as usize, h as usize);
    if w as u64 > MAX_PIXELS / h as u64 {
        return Err(format!("image {w}x{h} exceeds the {MAX_PIXELS}-pixel cap"));
    }
    let mut data = data;
    let mut filter = filter;
    if filter.as_deref() == Some("JBIG2Decode") {
        let globals = jbig2_globals(doc, &s.dict);
        data = decode_jbig2(&data, globals.as_deref(), w, h)?.into();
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
            if cs.kind != CsKind::Indexed {
                cs.decode = decode_array(doc, s.dict.get("Decode"));
            }
            decode_raw_image(&data, w, h, bpc, &cs)?
        }
        Some(other) => return Err(format!("unsupported image filter {other}")),
    };
    apply_soft_mask(doc, s, &mut base);
    Ok(base.into_pixmap())
}

/// Decodes an inline image. The abbreviated keys and colour space names
/// (ISO 32000-1 Tables 92 and 93) become the full names first.
pub(crate) fn decode_inline_image(
    doc: &Document,
    dict: &Dict,
    data: &[u8],
    fill: Rgba8,
) -> Result<Pixmap, String> {
    let full_key = |k: &Name| match k.as_bytes() {
        b"W" => "Width",
        b"H" => "Height",
        b"BPC" => "BitsPerComponent",
        b"CS" => "ColorSpace",
        b"F" => "Filter",
        b"D" => "Decode",
        b"DP" => "DecodeParms",
        b"IM" => "ImageMask",
        b"I" => "Interpolate",
        _ => "",
    };
    // A null value is an absent key (ISO 32000-1 7.3.9), so it does not
    // hide the same key in the other form (`/DecodeParms null /DP << >>`).
    let mut norm: Dict = dict
        .iter()
        .filter(|(_, v)| !matches!(v, Object::Null))
        .map(|(k, v)| match full_key(k) {
            "" => (k.clone(), v.clone()),
            full => (Name::from(full), v.clone()),
        })
        .collect();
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
    decode_image_xobject(doc, &stream, fill)
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn stencil_mask() {
        let fill = Rgba8::new(10, 20, 30, 255);
        let img = decode_image_mask(&[0b0100_0000], 2, 1, false, fill).unwrap();
        assert_eq!(img.pix, [10, 20, 30, 255, 0, 0, 0, 0]);
        let img = decode_image_mask(&[0b0100_0000], 2, 1, true, fill).unwrap();
        assert_eq!(img.pix, [0, 0, 0, 0, 10, 20, 30, 255]);
    }
}
