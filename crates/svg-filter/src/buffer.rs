//! The pixel buffer and the colour spaces. Port of Go `buffer.go` and
//! `colorspace.go`.

use std::sync::OnceLock;

use omnidoc_render::{AlphaKind, IRect, Pixmap};

use crate::intersect;

/// The colour space of the colour channels of a buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ColorSpace {
    /// The default of SVG filters.
    #[default]
    LinearRgb,
    Srgb,
}

const SRGB_LINEAR_CUTOFF: f64 = 0.04045;
const LINEAR_CUTOFF: f64 = SRGB_LINEAR_CUTOFF / 12.92;

fn srgb_to_linear(v: f64) -> f64 {
    if v <= SRGB_LINEAR_CUTOFF {
        v / 12.92
    } else {
        libm::pow((v + 0.055) / 1.055, 2.4)
    }
}

fn linear_to_srgb(v: f64) -> f64 {
    if v <= LINEAR_CUTOFF {
        v * 12.92
    } else {
        1.055 * libm::pow(v, 1.0 / 2.4) - 0.055
    }
}

/// The linear value of an 8-bit sRGB channel.
pub fn srgb_to_linear8(v: u8) -> f64 {
    static TABLE: OnceLock<[f64; 256]> = OnceLock::new();
    TABLE.get_or_init(|| std::array::from_fn(|i| srgb_to_linear(i as f64 / 255.0)))[usize::from(v)]
}

/// A value in 0 to 255, rounded to the nearest; out of range is clamped.
pub(crate) fn clamp8(v: f64) -> u8 {
    if v <= 0.0 {
        0
    } else if v >= 255.0 {
        255
    } else {
        (v + 0.5) as u8
    }
}

/// Straight RGBA as `f32` for a rectangle of pixels.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Buffer {
    /// 4 values for each pixel, row by row.
    pub pix: Vec<f32>,
    /// The values in one row.
    pub stride: usize,
    pub rect: IRect,
    pub space: ColorSpace,
}

impl Buffer {
    /// A transparent buffer. A rectangle with a negative size is empty.
    pub fn new(rect: IRect, space: ColorSpace) -> Buffer {
        let (w, h) = (rect.width() as usize, rect.height() as usize);
        let rect = IRect {
            max_x: rect.min_x + w as i32,
            max_y: rect.min_y + h as i32,
            ..rect
        };
        Buffer {
            pix: vec![0.0; 4 * w * h],
            stride: 4 * w,
            rect,
            space,
        }
    }

    fn index(&self, x: i32, y: i32) -> Option<usize> {
        let r = self.rect;
        (x >= r.min_x && x < r.max_x && y >= r.min_y && y < r.max_y)
            .then(|| (y - r.min_y) as usize * self.stride + (x - r.min_x) as usize * 4)
    }

    /// The pixel at (x, y): `[r, g, b, a]`; transparent black outside the
    /// rectangle.
    pub fn at(&self, x: i32, y: i32) -> [f32; 4] {
        match self.index(x, y) {
            Some(i) => [
                self.pix[i],
                self.pix[i + 1],
                self.pix[i + 2],
                self.pix[i + 3],
            ],
            None => [0.0; 4],
        }
    }

    /// The pixel with its colour multiplied by its alpha.
    pub(crate) fn premul_at(&self, x: i32, y: i32) -> [f32; 4] {
        let [r, g, b, a] = self.at(x, y);
        [r * a, g * a, b * a, a]
    }

    /// Sets the pixel at (x, y). Outside the rectangle nothing changes.
    pub fn set(&mut self, x: i32, y: i32, rgba: [f32; 4]) {
        if let Some(i) = self.index(x, y) {
            self.pix[i..i + 4].copy_from_slice(&rgba);
        }
    }

    /// The pixels of a premultiplied image (its top-left pixel is at the
    /// origin) in `region`.
    pub fn from_rgba(src: &Pixmap, region: IRect, space: ColorSpace) -> Buffer {
        debug_assert_eq!(src.alpha, AlphaKind::Premultiplied);
        let mut out = Buffer::new(region, space);
        let bounds = IRect {
            min_x: 0,
            min_y: 0,
            max_x: src.width as i32,
            max_y: src.height as i32,
        };
        let clipped = intersect(region, bounds);
        for y in clipped.min_y..clipped.max_y {
            for x in clipped.min_x..clipped.max_x {
                let i = (y as usize * src.width as usize + x as usize) * 4;
                let [r, g, b, a] = [
                    src.data[i],
                    src.data[i + 1],
                    src.data[i + 2],
                    src.data[i + 3],
                ];
                if a == 0 {
                    continue;
                }
                // To straight alpha, rounded to the nearest.
                let straight = |v: u8| {
                    if a == 255 {
                        v
                    } else {
                        ((u32::from(v) * 255 + u32::from(a) / 2) / u32::from(a)).min(255) as u8
                    }
                };
                let channel = |v: u8| match space {
                    ColorSpace::LinearRgb => srgb_to_linear8(straight(v)) as f32,
                    ColorSpace::Srgb => f32::from(straight(v)) / 255.0,
                };
                out.set(
                    x,
                    y,
                    [channel(r), channel(g), channel(b), f32::from(a) / 255.0],
                );
            }
        }
        out
    }

    /// The buffer as a premultiplied 8-bit sRGB image of the rectangle of
    /// the buffer.
    pub fn to_rgba(&self) -> Pixmap {
        let (w, h) = (self.rect.width(), self.rect.height());
        let mut out = Pixmap::new(w, h, AlphaKind::Premultiplied);
        for (src, dst) in self.pix.chunks_exact(4).zip(out.data.chunks_exact_mut(4)) {
            let a = src[3];
            if a <= 0.0 {
                continue;
            }
            let a8 = clamp8(f64::from(a.min(1.0)) * 255.0);
            for c in 0..3 {
                let v = f64::from(src[c]);
                let v8 = match self.space {
                    ColorSpace::LinearRgb if v <= 0.0 => 0,
                    ColorSpace::LinearRgb if v >= 1.0 => 255,
                    ColorSpace::LinearRgb => clamp8(linear_to_srgb(v) * 255.0),
                    ColorSpace::Srgb => clamp8(v * 255.0),
                };
                dst[c] = ((u32::from(v8) * u32::from(a8) + 127) / 255) as u8;
            }
            dst[3] = a8;
        }
        out
    }

    /// Changes the colour space of the buffer.
    pub fn convert_to(&mut self, space: ColorSpace) {
        if self.space == space {
            return;
        }
        let convert = if space == ColorSpace::LinearRgb {
            srgb_to_linear
        } else {
            linear_to_srgb
        };
        for px in self.pix.chunks_exact_mut(4) {
            for c in &mut px[..3] {
                *c = convert(f64::from(*c)) as f32;
            }
        }
        self.space = space;
    }
}
