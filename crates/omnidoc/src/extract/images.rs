//! Pictures: each image a page paints, cropped to its clip
//! and turned upright, as an `<img>` with a `data:` URI, placed in the flow
//! of the blocks.

use std::collections::BTreeMap;
use std::sync::Arc;

use omnidoc_layout_css::{BoxKind, BoxNode, DisplayKind, FormattingContext, ReplacedContent};
use omnidoc_render::{nan_max, nan_min, AlphaKind, Matrix, Path, Pixmap};

use super::blocks::Block;
use super::log;
use super::lower::{block_box, initial_style};

/// A smaller image (in points, on either side) is a mark, not a picture.
pub(crate) const MIN_IMAGE_PT: f64 = 2.0;
/// The most pixels of an image made upright (64 MiB of RGBA pixels).
const MAX_UPRIGHT_PIXELS: f64 = 4096.0 * 4096.0;
/// A wider or taller upright image is cut down to this (`clamp_dim`).
const MAX_UPRIGHT_DIM: f64 = 8192.0;
/// Where the snap distance of the tables puts an image before a block.
const SNAP_TOL: f64 = 3.0;

/// The box of a clip path. An unset box clips nothing.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(crate) struct ClipBox {
    pub set: bool,
    pub x0: f64,
    pub y0: f64,
    pub x1: f64,
    pub y1: f64,
}

impl ClipBox {
    pub(crate) fn new(x0: f64, y0: f64, x1: f64, y1: f64) -> ClipBox {
        ClipBox {
            set: true,
            x0,
            y0,
            x1,
            y1,
        }
    }

    /// The box of the clip path; a path with no area clips all.
    pub(crate) fn of_path(p: &Path) -> ClipBox {
        match p.bounds() {
            Some(r) => ClipBox::new(r.min_x, r.min_y, r.max_x, r.max_y),
            None => ClipBox::new(0.0, 0.0, 0.0, 0.0),
        }
    }

    pub(crate) fn intersect(self, o: ClipBox) -> ClipBox {
        if !self.set {
            return o;
        }
        if !o.set {
            return self;
        }
        ClipBox::new(
            self.x0.max(o.x0),
            self.y0.max(o.y0),
            self.x1.min(o.x1),
            self.y1.min(o.y1),
        )
    }
}

/// A painted image: the pixels (straight alpha), the matrix of the unit
/// square, its box in device space and the clip box when it was painted.
#[derive(Debug, Clone)]
pub(crate) struct ImageRef {
    pub img: Arc<Pixmap>,
    pub ctm: Matrix,
    pub x0: f64,
    pub y0: f64,
    pub x1: f64,
    pub y1: f64,
    pub clip: ClipBox,
}

impl ImageRef {
    /// An image painted with `ctm` under `clip`; `None` if its box is not
    /// finite.
    pub(crate) fn new(img: &Pixmap, ctm: Matrix, clip: ClipBox) -> Option<ImageRef> {
        let (x0, y0, x1, y1) = unit_quad_box(ctm);
        if ![x0, y0, x1, y1].iter().all(|v| v.is_finite()) {
            return None;
        }
        Some(ImageRef {
            img: Arc::new(straight(img)),
            ctm,
            x0,
            y0,
            x1,
            y1,
            clip,
        })
    }

    /// The part of the image that its clip shows, upright.
    /// `None` if the clip hides it all.
    pub(crate) fn cropped(self) -> Option<ImageRef> {
        if !self.clip.set {
            return Some(self);
        }
        let v = self
            .clip
            .intersect(ClipBox::new(self.x0, self.y0, self.x1, self.y1));
        if v.x1 <= v.x0 || v.y1 <= v.y0 {
            return None;
        }
        if v.x0 <= self.x0 && v.y0 <= self.y0 && v.x1 >= self.x1 && v.y1 >= self.y1 {
            return Some(self);
        }
        let up = self.upright();
        let (bw, bh) = (self.x1 - self.x0, self.y1 - self.y0);
        let px = |frac: f64, n: u32| (frac * f64::from(n)).round();
        let (w, h) = (f64::from(up.width), f64::from(up.height));
        let rx0 = px((v.x0 - self.x0) / bw, up.width).clamp(0.0, w);
        let ry0 = px((v.y0 - self.y0) / bh, up.height).clamp(0.0, h);
        let rx1 = px((v.x1 - self.x0) / bw, up.width).clamp(0.0, w);
        let ry1 = px((v.y1 - self.y0) / bh, up.height).clamp(0.0, h);
        if rx1 <= rx0 || ry1 <= ry0 {
            return None;
        }
        let sub = sub_image(&up, rx0 as u32, ry0 as u32, rx1 as u32, ry1 as u32);
        Some(ImageRef {
            img: Arc::new(sub),
            ctm: Matrix {
                a: v.x1 - v.x0,
                b: 0.0,
                c: 0.0,
                d: -(v.y1 - v.y0),
                e: v.x0,
                f: v.y1,
            },
            x0: v.x0,
            y0: v.y0,
            x1: v.x1,
            y1: v.y1,
            clip: ClipBox::default(),
        })
    }

    /// The image is a picture: 2 points or more on each side.
    pub(crate) fn keep(&self) -> bool {
        self.x1 - self.x0 >= MIN_IMAGE_PT && self.y1 - self.y0 >= MIN_IMAGE_PT
    }

    /// The image as it shows on the page, sampled from the
    /// source at its own density. An upright, not flipped image is not
    /// changed.
    pub(crate) fn upright(&self) -> Arc<Pixmap> {
        let m = self.ctm;
        if m.b == 0.0 && m.c == 0.0 && m.a > 0.0 && m.d < 0.0 {
            return self.img.clone();
        }
        let (w, h) = (self.img.width, self.img.height);
        let (bw, bh) = (self.x1 - self.x0, self.y1 - self.y0);
        let (sx, sy) = (m.a.hypot(m.b), m.c.hypot(m.d));
        if !(sx > 0.0 && sy > 0.0) {
            return self.img.clone();
        }
        let density = (f64::from(w) / sx).max(f64::from(h) / sy);
        let (mut fw, mut fh) = (clamp_dim(bw * density), clamp_dim(bh * density));
        if fw * fh > MAX_UPRIGHT_PIXELS {
            let k = (MAX_UPRIGHT_PIXELS / (fw * fh)).sqrt();
            (fw, fh) = ((fw * k).floor().max(1.0), (fh * k).floor().max(1.0));
        }
        let Some(inv) = invert(m) else {
            return self.img.clone();
        };
        let (ow, oh) = (fw as u32, fh as u32);
        let mut out = Pixmap::new(ow, oh, AlphaKind::Straight);
        for y in 0..oh {
            for x in 0..ow {
                let dx = self.x0 + (f64::from(x) + 0.5) * bw / fw;
                let dy = self.y0 + (f64::from(y) + 0.5) * bh / fh;
                let (u, v) = inv.apply(dx, dy);
                if !(0.0..1.0).contains(&u) || !(0.0..1.0).contains(&v) {
                    continue;
                }
                let px = ((u * f64::from(w)) as u32).min(w - 1);
                let py = (((1.0 - v) * f64::from(h)) as u32).min(h - 1);
                let s = (py as usize * w as usize + px as usize) * 4;
                let d = (y as usize * ow as usize + x as usize) * 4;
                out.data[d..d + 4].copy_from_slice(&self.img.data[s..s + 4]);
            }
        }
        Arc::new(out)
    }
}

/// The image with straight alpha.
fn straight(img: &Pixmap) -> Pixmap {
    match img.alpha {
        AlphaKind::Straight => img.clone(),
        AlphaKind::Premultiplied => Pixmap {
            width: img.width,
            height: img.height,
            alpha: AlphaKind::Straight,
            data: img.data.chunks_exact(4).flat_map(unpremultiply).collect(),
        },
    }
}

/// The straight-alpha form of a premultiplied pixel. Each channel is
/// widened to 16 bits, divided by the alpha, and cut back to its high byte.
fn unpremultiply(p: &[u8]) -> [u8; 4] {
    let a = u32::from(p[3]) * 0x101;
    let ch = |c: u8| -> u8 {
        match p[3] {
            255 => c,
            0 => 0,
            _ => ((u32::from(c) * 0x101 * 0xffff / a) >> 8).min(255) as u8,
        }
    };
    [ch(p[0]), ch(p[1]), ch(p[2]), p[3]]
}

fn sub_image(img: &Pixmap, x0: u32, y0: u32, x1: u32, y1: u32) -> Pixmap {
    let (w, h) = (x1 - x0, y1 - y0);
    let mut data = Vec::with_capacity(w as usize * h as usize * 4);
    for y in y0..y1 {
        let row = (y as usize * img.width as usize + x0 as usize) * 4;
        data.extend_from_slice(&img.data[row..row + w as usize * 4]);
    }
    Pixmap {
        width: w,
        height: h,
        alpha: img.alpha,
        data,
    }
}

/// The box of the unit square through `m`.
fn unit_quad_box(m: Matrix) -> (f64, f64, f64, f64) {
    let (mut x0, mut y0, mut x1, mut y1) = (
        f64::INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
    );
    for (u, v) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
        let (x, y) = m.apply(u, v);
        // A NaN makes the result NaN.
        x0 = nan_min(x0, x);
        x1 = nan_max(x1, x);
        y0 = nan_min(y0, y);
        y1 = nan_max(y1, y);
    }
    (x0, y0, x1, y1)
}

/// A size in pixels, rounded, from 1 to `MAX_UPRIGHT_DIM`.
fn clamp_dim(v: f64) -> f64 {
    v.round().clamp(1.0, MAX_UPRIGHT_DIM)
}

/// The inverse of `m`, each term divided by the determinant; `None` when
/// the determinant is 0 or not finite.
fn invert(m: Matrix) -> Option<Matrix> {
    let det = m.a * m.d - m.b * m.c;
    if det == 0.0 || !det.is_finite() {
        return None;
    }
    Some(Matrix {
        a: m.d / det,
        b: -m.b / det,
        c: -m.c / det,
        d: m.a / det,
        e: (m.c * m.f - m.d * m.e) / det,
        f: (m.b * m.e - m.a * m.f) / det,
    })
}

/// The colors of an image, which set the PNG color type of its `data:` URI.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Colors {
    /// Opaque, each pixel black or white (a scan).
    Bilevel,
    /// Opaque, each pixel a gray.
    Gray,
    Rgb,
    Rgba,
}

fn colors(img: &Pixmap) -> Colors {
    const BLACK: u32 = u32::from_ne_bytes([0, 0, 0, 255]);
    const WHITE: u32 = u32::MAX;
    let (pixels, _) = img.data.as_chunks::<4>();
    // A scan is all black and white: one test for each pixel.
    let first_other = pixels.iter().position(|p| {
        let v = u32::from_ne_bytes(*p);
        v != BLACK && v != WHITE
    });
    let Some(first_other) = first_other else {
        return Colors::Bilevel;
    };
    let mut gray = true;
    for &[r, g, b, a] in &pixels[first_other..] {
        if a != 255 {
            return Colors::Rgba;
        }
        gray &= r == g && g == b;
    }
    if gray {
        Colors::Gray
    } else {
        Colors::Rgb
    }
}

/// The rows of a bilevel image, 1 bit for each pixel (1 is white), each
/// row padded to a byte.
fn pack_bits(img: &Pixmap) -> Vec<u8> {
    let w = img.width as usize;
    let row_bytes = w.div_ceil(8);
    let mut out = vec![0u8; row_bytes * img.height as usize];
    if w == 0 {
        return out;
    }
    let (pixels, _) = img.data.as_chunks::<4>();
    for (row, px) in out.chunks_exact_mut(row_bytes).zip(pixels.chunks_exact(w)) {
        for (x, p) in px.iter().enumerate() {
            if p[0] == 255 {
                row[x / 8] |= 0x80 >> (x % 8);
            }
        }
    }
    out
}

/// The `data:` URI of the image: a PNG, or a JPEG of quality 90 for an
/// opaque image if it is less than half the size of the PNG. A gray image is
/// a gray PNG, and a bilevel image (a scan) a PNG of 1 bit for each pixel,
/// with no JPEG trial: JPEG blurs its edges. An RGB encoding of a scan has 24
/// times its data, and made a scanned PDF slow to open.
fn data_uri(img: &Pixmap) -> Option<String> {
    let colors = colors(img);
    let channels = |n: usize| -> Vec<u8> {
        img.data
            .chunks_exact(4)
            .flat_map(|p| p[..n].iter().copied())
            .collect()
    };
    let (color, depth, samples) = match colors {
        Colors::Bilevel => (
            png::ColorType::Grayscale,
            png::BitDepth::One,
            pack_bits(img),
        ),
        Colors::Gray => (png::ColorType::Grayscale, png::BitDepth::Eight, channels(1)),
        Colors::Rgb => (png::ColorType::Rgb, png::BitDepth::Eight, channels(3)),
        Colors::Rgba => (png::ColorType::Rgba, png::BitDepth::Eight, img.data.clone()),
    };
    let mut mime = "image/png";
    let mut data = encode_png(img.width, img.height, color, depth, &samples)?;
    let jpeg_color = match colors {
        Colors::Gray => Some(image::ExtendedColorType::L8),
        Colors::Rgb => Some(image::ExtendedColorType::Rgb8),
        Colors::Bilevel | Colors::Rgba => None,
    };
    if let Some(jpeg) = jpeg_color.and_then(|c| encode_jpeg(img.width, img.height, &samples, c)) {
        if prefers_jpeg(jpeg.len(), data.len()) {
            (mime, data) = ("image/jpeg", jpeg);
        }
    }
    Some(format!(
        "data:{mime};base64,{}",
        crate::frontends::base64(&data)
    ))
}

/// The JPEG is used only when it is less than half the
/// size of the PNG.
fn prefers_jpeg(jpeg: usize, png: usize) -> bool {
    jpeg < png / 2
}

fn encode_png(
    w: u32,
    h: u32,
    color: png::ColorType,
    depth: png::BitDepth,
    samples: &[u8],
) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, w, h);
    enc.set_depth(depth);
    enc.set_color(color);
    let mut writer = enc.write_header().ok()?;
    writer.write_image_data(samples).ok()?;
    writer.finish().ok()?;
    Some(out)
}

fn encode_jpeg(w: u32, h: u32, samples: &[u8], color: image::ExtendedColorType) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 90);
    enc.encode(samples, w, h, color).ok()?;
    Some(out)
}

/// A paragraph that holds an `<img>` of the upright image,
/// at the size it has on the page (96 pixels for each 72 points).
pub(crate) fn lower_image(r: &ImageRef) -> Option<BoxNode> {
    let Some(src) = data_uri(&r.upright()) else {
        log(|| {
            format!(
                "extract: image at ({:.0},{:.0}) could not be encoded; skipped",
                r.x0, r.y0
            )
        });
        return None;
    };
    const PX_PER_PT: f64 = 96.0 / 72.0;
    let px = |v: f64| ((v * PX_PER_PT).round() as i64).to_string();
    let mut st = initial_style();
    st.display = "inline".into();
    let attrs = BTreeMap::from([
        ("src".to_string(), src),
        ("alt".to_string(), String::new()),
        ("width".to_string(), px(r.x1 - r.x0)),
        ("height".to_string(), px(r.y1 - r.y0)),
    ]);
    let img = BoxNode {
        kind: BoxKind::Replaced,
        display: DisplayKind::Inline,
        style: Arc::new(st),
        replaced: Some(Box::new(ReplacedContent {
            tag: "img".into(),
            attrs,
            ..ReplacedContent::default()
        })),
        ..BoxNode::default()
    };
    let mut p = block_box(FormattingContext::Inline);
    p.sem_tag = "p";
    p.children = vec![img];
    Some(p)
}

/// For each image, the index of the block it goes before
/// (`blocks.len()` for after all). In order of the top and then the left of
/// the images, an image goes before the first block at or below its top
/// whose lines it overlaps across; or before the first block at or below
/// its top; or after all blocks.
pub(crate) fn place_images(
    blocks: &[Block],
    imgs: Vec<ImageRef>,
) -> BTreeMap<usize, Vec<ImageRef>> {
    let mut sorted = imgs;
    sorted.sort_by(|a, b| a.y0.total_cmp(&b.y0).then(a.x0.total_cmp(&b.x0)));
    let mut slots: BTreeMap<usize, Vec<ImageRef>> = BTreeMap::new();
    for im in sorted {
        let below: Vec<usize> = (0..blocks.len())
            .filter(|&i| block_top(&blocks[i]) >= im.y0 - SNAP_TOL)
            .collect();
        let at = below
            .iter()
            .copied()
            .find(|&i| overlaps_x(&blocks[i], &im))
            .or_else(|| below.first().copied())
            .unwrap_or(blocks.len());
        slots.entry(at).or_default().push(im);
    }
    slots
}

/// The top of a block: the smallest baseline of the block.
pub(crate) fn block_top(b: &Block) -> f64 {
    b.lines.iter().map(|l| l.y).reduce(f64::min).unwrap_or(0.0)
}

fn overlaps_x(b: &Block, im: &ImageRef) -> bool {
    b.lines.iter().any(|l| l.x1 > im.x0 && l.x0 < im.x1)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two halves: red on the left, blue on the right.
    fn side_by_side() -> Pixmap {
        let mut p = Pixmap::new(4, 2, AlphaKind::Straight);
        for y in 0..2 {
            for x in 0..4 {
                let c = if x < 2 {
                    [255, 0, 0, 255]
                } else {
                    [0, 0, 255, 255]
                };
                let i = (y * 4 + x) * 4;
                p.data[i..i + 4].copy_from_slice(&c);
            }
        }
        p
    }

    fn mat(a: f64, b: f64, c: f64, d: f64, e: f64, f: f64) -> Matrix {
        Matrix { a, b, c, d, e, f }
    }

    fn at(p: &Pixmap, fx: f64, fy: f64) -> [u8; 4] {
        let x = ((fx * f64::from(p.width)) as usize).min(p.width as usize - 1);
        let y = ((fy * f64::from(p.height)) as usize).min(p.height as usize - 1);
        let i = (y * p.width as usize + x) * 4;
        p.data[i..i + 4].try_into().unwrap()
    }

    const RED: [u8; 4] = [255, 0, 0, 255];
    const BLUE: [u8; 4] = [0, 0, 255, 255];

    #[test]
    fn upright_orientation() {
        let img = side_by_side();
        // Flipped left to right.
        let r = ImageRef::new(
            &img,
            mat(-40.0, 0.0, 0.0, -20.0, 40.0, 20.0),
            ClipBox::default(),
        )
        .unwrap();
        let up = r.upright();
        assert_eq!((at(&up, 0.1, 0.5), at(&up, 0.9, 0.5)), (BLUE, RED));
        // Turned 90 degrees: the left half is at the top.
        let r = ImageRef::new(
            &img,
            mat(0.0, 40.0, 20.0, 0.0, 0.0, 0.0),
            ClipBox::default(),
        )
        .unwrap();
        let up = r.upright();
        assert_eq!((up.width, up.height), (2, 4));
        assert_eq!((at(&up, 0.5, 0.1), at(&up, 0.5, 0.9)), (RED, BLUE));
        // Upright: the same pixels.
        let r = ImageRef::new(
            &img,
            mat(40.0, 0.0, 0.0, -20.0, 0.0, 20.0),
            ClipBox::default(),
        )
        .unwrap();
        assert!(Arc::ptr_eq(&r.upright(), &r.img));
        // Singular: the same pixels.
        let r = ImageRef::new(
            &img,
            mat(40.0, 0.0, 40.0, 0.0, 0.0, 0.0),
            ClipBox::default(),
        )
        .unwrap();
        assert!(Arc::ptr_eq(&r.upright(), &r.img));
    }

    #[test]
    fn upright_is_capped() {
        let img = Pixmap::new(4000, 4000, AlphaKind::Straight);
        let r = ImageRef::new(
            &img,
            mat(-4000.0, 0.0, 0.0, -4000.0, 4000.0, 4000.0),
            ClipBox::default(),
        )
        .unwrap();
        let up = r.upright();
        assert!(f64::from(up.width) * f64::from(up.height) <= MAX_UPRIGHT_PIXELS);
        assert_eq!(up.width, up.height);
    }

    #[test]
    fn keep_drops_marks() {
        let img = side_by_side();
        let r = |w: f64, h: f64| {
            ImageRef::new(&img, mat(w, 0.0, 0.0, -h, 0.0, h), ClipBox::default()).unwrap()
        };
        assert!(r(2.0, 2.0).keep());
        assert!(!r(1.9, 40.0).keep());
        assert!(!r(40.0, 1.0).keep());
    }

    #[test]
    fn non_finite_is_not_kept() {
        let img = side_by_side();
        assert!(ImageRef::new(
            &img,
            mat(f64::NAN, 0.0, 0.0, -1.0, 0.0, 0.0),
            ClipBox::default()
        )
        .is_none());
        assert!(ImageRef::new(
            &img,
            mat(f64::INFINITY, 0.0, 0.0, -1.0, 0.0, 0.0),
            ClipBox::default()
        )
        .is_none());
    }

    #[test]
    fn premultiplied_pixels_are_made_straight() {
        let mut img = Pixmap::new(1, 1, AlphaKind::Premultiplied);
        img.data.copy_from_slice(&[64, 0, 0, 128]);
        let r = ImageRef::new(
            &img,
            mat(10.0, 0.0, 0.0, -10.0, 0.0, 10.0),
            ClipBox::default(),
        )
        .unwrap();
        assert_eq!(r.img.data, [127, 0, 0, 128]);
        assert_eq!(r.img.alpha, AlphaKind::Straight);
    }

    #[test]
    fn crop_keeps_the_visible_part() {
        let img = side_by_side();
        let m = mat(40.0, 0.0, 0.0, -20.0, 0.0, 20.0);
        let r = ImageRef::new(&img, m, ClipBox::new(0.0, 0.0, 20.0, 20.0)).unwrap();
        let c = r.cropped().unwrap();
        assert_eq!((c.x0, c.y0, c.x1, c.y1), (0.0, 0.0, 20.0, 20.0));
        assert_eq!((c.img.width, c.img.height), (2, 2));
        assert!(c.img.data.chunks_exact(4).all(|p| p == RED));
        assert_eq!(c.ctm, mat(20.0, 0.0, 0.0, -20.0, 0.0, 20.0));
        // A clip that covers it all changes nothing.
        let r = ImageRef::new(&img, m, ClipBox::new(-5.0, -5.0, 100.0, 100.0)).unwrap();
        assert_eq!(r.clone().cropped().unwrap().img.width, 4);
        // A clip that hides it all.
        let r = ImageRef::new(&img, m, ClipBox::new(50.0, 0.0, 60.0, 20.0)).unwrap();
        assert!(r.cropped().is_none());
        // A clip that shows less than a pixel.
        let r = ImageRef::new(&img, m, ClipBox::new(0.0, 0.0, 1.0, 20.0)).unwrap();
        assert!(r.cropped().is_none());
        // No clip.
        let r = ImageRef::new(&img, m, ClipBox::default()).unwrap();
        assert_eq!(r.cropped().unwrap().img.width, 4);
        // A clip path with no area.
        assert_eq!(
            ClipBox::of_path(&Path::new()),
            ClipBox::new(0.0, 0.0, 0.0, 0.0)
        );
    }

    #[test]
    fn jpeg_must_be_less_than_half_the_png() {
        assert!(prefers_jpeg(49, 100));
        assert!(!prefers_jpeg(50, 100));
        assert!(!prefers_jpeg(80, 100));
    }

    #[test]
    fn an_image_goes_before_a_block_near_its_top() {
        let line = |y: f64| crate::extract::words::Line {
            y,
            x0: 0.0,
            x1: 100.0,
            size: 10.0,
            words: Vec::new(),
        };
        let block = |y: f64| Block {
            kind: crate::extract::blocks::BlockKind::Paragraph,
            lines: vec![line(y)],
            level: 0,
            marker: String::new(),
        };
        let im = ImageRef::new(
            &side_by_side(),
            mat(50.0, 0.0, 0.0, 20.0, 10.0, 100.0),
            ClipBox::default(),
        )
        .unwrap();
        // A block whose top is 2 points above the image (within the snap
        // distance) counts as below it.
        let slots = place_images(&[block(50.0), block(98.0)], vec![im.clone()]);
        assert_eq!(slots.keys().copied().collect::<Vec<_>>(), [1]);
        let slots = place_images(&[block(50.0), block(90.0)], vec![im]);
        assert_eq!(slots.keys().copied().collect::<Vec<_>>(), [2]);
    }

    #[test]
    fn data_uri_picks_the_smaller_encoding() {
        // A photo-like opaque image is a JPEG.
        // A smooth image with a little noise: PNG cannot compress the
        // noise, JPEG drops it.
        let mut photo = Pixmap::new(128, 128, AlphaKind::Straight);
        let mut seed = 1u32;
        for (i, p) in photo.data.chunks_exact_mut(4).enumerate() {
            let (x, y) = ((i % 128) as u32, (i / 128) as u32);
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            let n = (seed >> 16) % 12;
            p.copy_from_slice(&[(x + n) as u8, (y + n) as u8, ((x + y) / 2 + n) as u8, 255]);
        }
        assert!(data_uri(&photo)
            .unwrap()
            .starts_with("data:image/jpeg;base64,"));
        // A flat image is a PNG.
        let flat = Pixmap::new(64, 64, AlphaKind::Straight);
        let mut opaque_flat = flat.clone();
        opaque_flat.data.iter_mut().for_each(|v| *v = 255);
        assert!(data_uri(&opaque_flat)
            .unwrap()
            .starts_with("data:image/png;base64,"));
        // An image with alpha is a PNG.
        let mut alpha = photo.clone();
        alpha.data[3] = 10;
        assert!(data_uri(&alpha)
            .unwrap()
            .starts_with("data:image/png;base64,"));
    }

    /// The PNG of a `data:` URI: its color type, bit depth, and its pixels
    /// as RGBA.
    fn png_of(uri: &str) -> (png::ColorType, png::BitDepth, Vec<u8>) {
        let res = omnidoc_resource::load_data_url(uri).unwrap();
        assert_eq!(res.content_type, "image/png");
        let reader = png::Decoder::new(std::io::Cursor::new(res.data.as_slice()));
        let info = reader.read_info().unwrap().info().clone();
        let pix = omnidoc_layout_css::decode_image_bytes(&res.data, "image/png")
            .unwrap()
            .data;
        (info.color_type, info.bit_depth, pix)
    }

    /// An opaque image of the gray levels `levels`, in turn.
    fn gray(w: u32, h: u32, levels: &[u8]) -> Pixmap {
        let mut img = Pixmap::new(w, h, AlphaKind::Straight);
        for (p, v) in img.data.chunks_exact_mut(4).zip(levels.iter().cycle()) {
            p.copy_from_slice(&[*v, *v, *v, 255]);
        }
        img
    }

    #[test]
    fn a_bilevel_image_is_a_one_bit_png() {
        // A scan (a JBIG2 or CCITT page) is black and white. As RGB its PNG
        // and the JPEG trial took 24 times the data of the 1-bit image.
        let scan = gray(13, 5, &[0, 255, 255, 0, 0, 0, 255]);
        let (ct, depth, pix) = png_of(&data_uri(&scan).unwrap());
        assert_eq!((ct, depth), (png::ColorType::Grayscale, png::BitDepth::One));
        assert_eq!(pix, scan.data);
    }

    #[test]
    fn colors_look_past_the_black_and_white_pixels() {
        let mut img = gray(4, 1, &[0, 255]);
        assert_eq!(colors(&img), Colors::Bilevel);
        img.data[8..12].copy_from_slice(&[7, 7, 7, 255]);
        assert_eq!(colors(&img), Colors::Gray);
        img.data[12..16].copy_from_slice(&[7, 8, 7, 255]);
        assert_eq!(colors(&img), Colors::Rgb);
        img.data[15] = 0;
        assert_eq!(colors(&img), Colors::Rgba);
    }

    #[test]
    fn a_gray_image_is_a_gray_png() {
        let ramp = gray(9, 3, &[0, 40, 80, 120, 160, 200, 255]);
        let (ct, depth, pix) = png_of(&data_uri(&ramp).unwrap());
        assert_eq!(
            (ct, depth),
            (png::ColorType::Grayscale, png::BitDepth::Eight)
        );
        assert_eq!(pix, ramp.data);
    }
}
