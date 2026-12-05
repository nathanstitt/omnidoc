/// An 8-bit RGBA color. Unless a field says otherwise, the alpha is STRAIGHT
/// (not premultiplied): this is how every Go backend reads `FillPaint.Color`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub struct Rgba8 {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Rgba8 {
    pub const fn new(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }
}

/// Maps a component in `[0,1]` to 8 bits and clamps values out of range.
/// NaN maps to 0. (In Go a NaN reaches `uint8(NaN)`, which is
/// implementation-defined.)
pub fn clamp8(v: f64) -> u8 {
    if v <= 0.0 {
        0
    } else if v >= 1.0 {
        255
    } else {
        // `as` saturates and maps NaN to 0.
        (v * 255.0 + 0.5) as u8
    }
}

pub fn gray_to_rgba(g: f64) -> Rgba8 {
    let v = clamp8(g);
    Rgba8::new(v, v, v, 0xFF)
}

pub fn rgb_to_rgba(r: f64, g: f64, b: f64) -> Rgba8 {
    Rgba8::new(clamp8(r), clamp8(g), clamp8(b), 0xFF)
}

/// DeviceCMYK to RGBA with the naive `(1-c)(1-k)` conversion (no ICC).
pub fn cmyk_to_rgba(c: f64, m: f64, y: f64, k: f64) -> Rgba8 {
    Rgba8::new(
        clamp8((1.0 - c) * (1.0 - k)),
        clamp8((1.0 - m) * (1.0 - k)),
        clamp8((1.0 - y) * (1.0 - k)),
        0xFF,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamp8_edges() {
        assert_eq!(clamp8(-1.0), 0);
        assert_eq!(clamp8(0.0), 0);
        assert_eq!(clamp8(0.5), 128);
        assert_eq!(clamp8(1.0), 255);
        assert_eq!(clamp8(2.0), 255);
    }

    #[test]
    fn cmyk() {
        assert_eq!(
            cmyk_to_rgba(0.0, 0.0, 0.0, 0.0),
            Rgba8::new(255, 255, 255, 255)
        );
        assert_eq!(cmyk_to_rgba(0.0, 0.0, 0.0, 1.0), Rgba8::new(0, 0, 0, 255));
        assert_eq!(
            cmyk_to_rgba(1.0, 0.0, 0.0, 0.0),
            Rgba8::new(0, 255, 255, 255)
        );
    }
}
