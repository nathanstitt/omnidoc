//! The smallest exact PNG form of an RGBA image: 1-bit gray for black and
//! white, 8-bit gray, RGB, or RGBA. An RGB encoding of a scan has 24 times
//! the data of its 1-bit form, and made the scanned pages of a PDF slow to
//! write.

/// The colors of an image, which set its PNG color type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Colors {
    /// Opaque, each pixel black or white (a scan).
    Bilevel,
    /// Opaque, each pixel a gray.
    Gray,
    Rgb,
    Rgba,
}

/// The colors of straight RGBA pixels.
pub(crate) fn colors(rgba: &[u8]) -> Colors {
    const BLACK: u32 = u32::from_ne_bytes([0, 0, 0, 255]);
    const WHITE: u32 = u32::MAX;
    let (pixels, _) = rgba.as_chunks::<4>();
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

/// The samples of an image in the PNG form that its colors allow.
pub(crate) struct Samples {
    pub colors: Colors,
    pub width: u32,
    pub height: u32,
    /// For `Bilevel`, rows of 1 bit for each pixel (1 is white), each padded
    /// to a byte; else 1, 3 or 4 bytes for each pixel.
    pub data: Vec<u8>,
}

/// The samples of `width` x `height` straight RGBA pixels.
pub(crate) fn samples(width: u32, height: u32, rgba: &[u8]) -> Samples {
    let colors = colors(rgba);
    let channels = |n: usize| -> Vec<u8> {
        rgba.chunks_exact(4)
            .flat_map(|p| p[..n].iter().copied())
            .collect()
    };
    let data = match colors {
        Colors::Bilevel => pack_bits(width as usize, height as usize, rgba),
        Colors::Gray => channels(1),
        Colors::Rgb => channels(3),
        Colors::Rgba => rgba.to_vec(),
    };
    Samples {
        colors,
        width,
        height,
        data,
    }
}

/// The rows of a bilevel image, 1 bit for each pixel (1 is white), each
/// row padded to a byte.
fn pack_bits(w: usize, h: usize, rgba: &[u8]) -> Vec<u8> {
    let row_bytes = w.div_ceil(8);
    let mut out = vec![0u8; row_bytes * h];
    if w == 0 {
        return out;
    }
    let (pixels, _) = rgba.as_chunks::<4>();
    for (row, px) in out.chunks_exact_mut(row_bytes).zip(pixels.chunks_exact(w)) {
        for (x, p) in px.iter().enumerate() {
            if p[0] == 255 {
                row[x / 8] |= 0x80 >> (x % 8);
            }
        }
    }
    out
}

/// The PNG file of the samples.
pub(crate) fn encode_png(s: &Samples) -> Result<Vec<u8>, png::EncodingError> {
    let (color, depth) = match s.colors {
        Colors::Bilevel => (png::ColorType::Grayscale, png::BitDepth::One),
        Colors::Gray => (png::ColorType::Grayscale, png::BitDepth::Eight),
        Colors::Rgb => (png::ColorType::Rgb, png::BitDepth::Eight),
        Colors::Rgba => (png::ColorType::Rgba, png::BitDepth::Eight),
    };
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, s.width, s.height);
    enc.set_depth(depth);
    enc.set_color(color);
    let mut writer = enc.write_header()?;
    writer.write_image_data(&s.data)?;
    writer.finish()?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Opaque pixels of the gray levels `levels`.
    fn gray(levels: &[u8]) -> Vec<u8> {
        levels.iter().flat_map(|&v| [v, v, v, 255]).collect()
    }

    #[test]
    fn colors_look_past_the_black_and_white_pixels() {
        let mut img = gray(&[0, 255, 0, 255]);
        assert_eq!(colors(&img), Colors::Bilevel);
        img[8..12].copy_from_slice(&[7, 7, 7, 255]);
        assert_eq!(colors(&img), Colors::Gray);
        img[12..16].copy_from_slice(&[7, 8, 7, 255]);
        assert_eq!(colors(&img), Colors::Rgb);
        img[15] = 0;
        assert_eq!(colors(&img), Colors::Rgba);
    }

    #[test]
    fn bilevel_rows_are_padded_bits() {
        let img = gray(&[
            255, 0, 0, 255, 255, 255, 255, 255, 0, 0, 0, 0, 0, 0, 0, 0, 255, 0,
        ]);
        let s = samples(9, 2, &img);
        assert_eq!(s.colors, Colors::Bilevel);
        assert_eq!(s.data, [0b1001_1111, 0, 0b0000_0001, 0]);
    }
}
