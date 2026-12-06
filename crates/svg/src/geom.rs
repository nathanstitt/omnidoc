//! Numbers, lengths, angles, transforms and the viewBox.
//!
//! These are public for the modules of the crate that use them.

use omnidoc_render::{nan_max, nan_min, Matrix};

/// CSS pixels for each inch.
pub(crate) const PX_PER_IN: f64 = 96.0;

fn is_separator(c: char) -> bool {
    matches!(c, ',' | ' ' | '\t' | '\n' | '\r' | '\x0C')
}

/// `s` as a finite number, without the white space at its two ends, or
/// `None`.
pub fn parse_number(s: &str) -> Option<f64> {
    parse_finite(s.trim_matches(is_trim_space))
}

/// `s` as a number (the grammar of [`omnidoc_xml::number::parse_float`],
/// no white space), or `None` if it does not parse or is not finite.
fn parse_finite(s: &str) -> Option<f64> {
    omnidoc_xml::number::parse_float(s).filter(|v| v.is_finite())
}

/// Whether `c` is white space that is trimmed from a value: the white space
/// of Latin-1 (with U+0085 and U+00A0) and the Unicode white space above it.
fn is_trim_space(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n' | '\x0B' | '\x0C' | '\r' | ' ' | '\u{85}' | '\u{A0}'
    ) || (c > '\u{FF}' && c.is_whitespace())
}

/// Numbers with commas or white space between them. `None` for an empty
/// list and for a list with text that is not a number.
pub(crate) fn parse_number_list(s: &str) -> Option<Vec<f64>> {
    let fields: Vec<&str> = split_list(s).collect();
    if fields.is_empty() {
        return None;
    }
    fields.into_iter().map(parse_number).collect()
}

/// The fields of a list with commas or white space between them.
pub(crate) fn split_list(s: &str) -> impl Iterator<Item = &str> {
    s.split(is_separator).filter(|f| !f.is_empty())
}

/// A length in pixels. A percentage is of `reference`; `em` is 16 pixels
/// and `ex` is 8.
pub fn parse_length(s: &str, reference: f64) -> Option<f64> {
    let s = s.trim_matches(is_trim_space);
    if s.is_empty() {
        return None;
    }
    const UNITS: [&str; 9] = ["px", "pt", "pc", "mm", "cm", "in", "em", "ex", "%"];
    let (num, unit) = UNITS
        .iter()
        .find_map(|u| Some((s.strip_suffix(u)?, *u)))
        .unwrap_or((s, ""));
    let v = parse_finite(num)?;
    Some(match unit {
        "pt" => v * PX_PER_IN / 72.0,
        "pc" => v * PX_PER_IN / 6.0,
        "in" => v * PX_PER_IN,
        "cm" => v * PX_PER_IN / 2.54,
        "mm" => v * PX_PER_IN / 25.4,
        "em" => v * 16.0,
        "ex" => v * 8.0,
        "%" => v / 100.0 * reference,
        _ => v,
    })
}

/// An angle in radians; a number with no unit is degrees.
pub(crate) fn parse_angle(s: &str) -> Option<f64> {
    let s = s.trim_matches(is_trim_space);
    if s.is_empty() {
        return None;
    }
    const UNITS: [&str; 4] = ["deg", "grad", "rad", "turn"];
    let (num, unit) = UNITS
        .iter()
        .find_map(|u| Some((s.strip_suffix(u)?, *u)))
        .unwrap_or((s, ""));
    let v = parse_number(num)?;
    let pi = std::f64::consts::PI;
    Some(match unit {
        "grad" => v * pi / 200.0,
        "rad" => v,
        "turn" => v * 2.0 * pi,
        _ => v * pi / 180.0,
    })
}

/// The matrix of a `transform` attribute: the first function is applied
/// last. `None` for a value that is not a list of transform functions.
pub fn parse_transform(s: &str) -> Option<Matrix> {
    let radians = |deg: f64| deg * std::f64::consts::PI / 180.0;
    let mut m = Matrix::IDENTITY;
    let mut rest = s.trim_matches(is_trim_space);
    while !rest.is_empty() {
        let (open, close) = (rest.find('(')?, rest.find(')')?);
        if close < open {
            return None;
        }
        let name = rest[..open].trim_matches(is_trim_space);
        // A list that does not parse is an empty list.
        let args = parse_number_list(&rest[open + 1..close]).unwrap_or_default();
        rest = rest[close + 1..].trim_start_matches([' ', '\t', '\n', '\r', '\x0C', ',']);
        let t = match (name, &args[..]) {
            ("translate", [x]) => Matrix::translate(*x, 0.0),
            ("translate", [x, y]) => Matrix::translate(*x, *y),
            ("scale", [v]) => Matrix::scale(*v, *v),
            ("scale", [x, y]) => Matrix::scale(*x, *y),
            ("rotate", [a]) => Matrix::rotate(radians(*a)),
            ("rotate", [a, cx, cy]) => Matrix::translate(-cx, -cy)
                .then(Matrix::rotate(radians(*a)))
                .then(Matrix::translate(*cx, *cy)),
            ("skewX", [a]) => Matrix::skew(libm::tan(radians(*a)), 0.0),
            ("skewY", [a]) => Matrix::skew(0.0, libm::tan(radians(*a))),
            ("matrix", [a, b, c, d, e, f]) => Matrix {
                a: *a,
                b: *b,
                c: *c,
                d: *d,
                e: *e,
                f: *f,
            },
            _ => return None,
        };
        m = t.then(m);
    }
    Some(m)
}

/// A `viewBox`: the rectangle of user space that maps to the viewport.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(crate) struct ViewBox {
    pub min_x: f64,
    pub min_y: f64,
    pub w: f64,
    pub h: f64,
}

impl ViewBox {
    /// Four numbers, with a width and a height above 0.
    pub(crate) fn parse(s: &str) -> Option<ViewBox> {
        let n = parse_number_list(s)?;
        let [min_x, min_y, w, h] = n[..] else {
            return None;
        };
        (w > 0.0 && h > 0.0).then_some(ViewBox { min_x, min_y, w, h })
    }

    /// Reports whether a `viewBox` has a width or a height of 0 (and no
    /// negative one). Such a viewBox disables the rendering of its element
    /// (SVG 2 §8.6); a negative or unparseable one is ignored.
    pub(crate) fn disables_rendering(s: &str) -> bool {
        let Some(n) = parse_number_list(s) else {
            return false;
        };
        matches!(n[..], [_, _, w, h] if w >= 0.0 && h >= 0.0 && (w == 0.0 || h == 0.0))
    }

    /// The matrix from the viewBox to a viewport of a size, for a
    /// `preserveAspectRatio` value. The identity for a viewBox with no
    /// area.
    pub(crate) fn matrix(&self, vp_w: f64, vp_h: f64, preserve_aspect_ratio: &str) -> Matrix {
        let positive = |v: f64| v.is_finite() && v > 0.0;
        if !positive(self.w) || !positive(self.h) {
            return Matrix::IDENTITY;
        }
        let mut fields = preserve_aspect_ratio.split_ascii_whitespace();
        const ALIGNS: [&str; 10] = [
            "none", "xMinYMin", "xMidYMin", "xMaxYMin", "xMinYMid", "xMidYMid", "xMaxYMid",
            "xMinYMax", "xMidYMax", "xMaxYMax",
        ];
        let align = fields
            .next()
            .filter(|a| ALIGNS.contains(a))
            .unwrap_or("xMidYMid");
        let slice = fields.next() == Some("slice");
        let (mut sx, mut sy) = (vp_w / self.w, vp_h / self.h);
        let (mut tx, mut ty) = (0.0, 0.0);
        if align != "none" {
            let s = if slice {
                nan_max(sx, sy)
            } else {
                nan_min(sx, sy)
            };
            (sx, sy) = (s, s);
            let fx = if align.starts_with("xMin") {
                0.0
            } else if align.starts_with("xMax") {
                1.0
            } else {
                0.5
            };
            let fy = if align.ends_with("YMin") {
                0.0
            } else if align.ends_with("YMax") {
                1.0
            } else {
                0.5
            };
            tx = fx * (vp_w - self.w * sx);
            ty = fy * (vp_h - self.h * sy);
        }
        Matrix::translate(-self.min_x, -self.min_y)
            .then(Matrix::scale(sx, sy))
            .then(Matrix::translate(tx, ty))
    }
}
