//! A decoded picture. Port of Go `frame.go`.

use crate::sps::Sps;

/// A decoded 4:2:0 picture. The samples have `bit_depth` bits.
#[derive(Debug, Clone, Default)]
pub struct Frame {
    pub width: usize,
    pub height: usize,
    pub bit_depth: u32,
    pub y: Vec<u16>,
    pub cb: Vec<u16>,
    pub cr: Vec<u16>,
    /// The offset of the first visible sample in each plane (the
    /// conformance window). Go slices the planes instead.
    pub y_offset: usize,
    pub c_offset: usize,
    pub y_stride: usize,
    pub c_stride: usize,
    pub full_range: bool,
    pub colour_primaries: u8,
    pub transfer_characteristics: u8,
    pub matrix_coefficients: u8,
    pub has_colour_description: bool,
}

impl Frame {
    pub(crate) fn new(s: &Sps) -> Frame {
        let (w, h) = (s.width as usize, s.height as usize);
        Frame {
            width: w,
            height: h,
            bit_depth: s.bit_depth_luma as u32,
            y_stride: w,
            c_stride: w / 2,
            y: vec![0; w * h],
            cb: vec![0; w / 2 * (h / 2)],
            cr: vec![0; w / 2 * (h / 2)],
            full_range: s.full_range,
            colour_primaries: s.colour_primaries,
            transfer_characteristics: s.transfer_char,
            matrix_coefficients: s.matrix_coeffs,
            has_colour_description: s.vui_colour_desc,
            ..Default::default()
        }
    }

    pub(crate) fn apply_conformance_window(&mut self, s: &Sps) {
        let (left, top) = (s.conf_win[0] as usize, s.conf_win[2] as usize);
        self.y_offset = top * 2 * self.y_stride + left * 2;
        self.c_offset = top * self.c_stride + left;
        self.width = s.cropped_width() as usize;
        self.height = s.cropped_height() as usize;
    }

    /// The luma sample at (x, y) of the visible picture.
    pub fn y_at(&self, x: usize, y: usize) -> u16 {
        self.y[self.y_offset + y * self.y_stride + x]
    }

    /// The chroma samples at (x, y) of the chroma planes of the visible
    /// picture.
    pub fn c_at(&self, x: usize, y: usize) -> (u16, u16) {
        let i = self.c_offset + y * self.c_stride + x;
        (self.cb[i], self.cr[i])
    }
}
