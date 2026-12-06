//! `transform`. Port of Go `transform.go`.

use crate::color::parse_color_number;
use crate::util::split_top_level_commas;
use crate::value::{first_length, LengthUnit};
use crate::varsubst::match_paren;

/// A 2D transform: the matrix (a, b, c, d, e, f) and a translation in
/// fractions of the box (`pct_x` of the width, `pct_y` of the height), which
/// the layout resolves. While the cascade of an element runs, a translation
/// in `em` is in `em_x` and `em_y`; [`Transform::resolve_em`] moves it to
/// `e` and `f` with the computed font size of the element.
///
/// The default value is the identity, so an anonymous box, which has the
/// default style, has no transform (rule anon-fragment-identity; the Go zero
/// value was all zeros).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Transform {
    pub a: f64,
    pub b: f64,
    pub c: f64,
    pub d: f64,
    pub e: f64,
    pub f: f64,
    pub pct_x: f64,
    pub pct_y: f64,
    pub em_x: f64,
    pub em_y: f64,
}

impl Default for Transform {
    fn default() -> Transform {
        Transform::IDENTITY
    }
}

impl Transform {
    pub const IDENTITY: Transform = Transform {
        a: 1.0,
        b: 0.0,
        c: 0.0,
        d: 1.0,
        e: 0.0,
        f: 0.0,
        pct_x: 0.0,
        pct_y: 0.0,
        em_x: 0.0,
        em_y: 0.0,
    };

    pub fn is_identity(&self) -> bool {
        *self == Transform::IDENTITY
    }

    /// The transform with its `em` translation in `e` and `f`, for the
    /// font size `font_size_pt` (CSS Values 4 §6.1.1: `em` is of the
    /// computed font size of the element).
    pub(crate) fn resolve_em(self, font_size_pt: f64) -> Transform {
        Transform {
            e: self.e + self.em_x * font_size_pt,
            f: self.f + self.em_y * font_size_pt,
            em_x: 0.0,
            em_y: 0.0,
            ..self
        }
    }

    /// `self` after `inner`: the inner transform applies to the point first.
    fn mul(self, i: Transform) -> Transform {
        Transform {
            a: i.a * self.a + i.b * self.c,
            b: i.a * self.b + i.b * self.d,
            c: i.c * self.a + i.d * self.c,
            d: i.c * self.b + i.d * self.d,
            e: i.e * self.a + i.f * self.c + self.e,
            f: i.e * self.b + i.f * self.d + self.f,
            pct_x: i.pct_x * self.a + i.pct_y * self.c + self.pct_x,
            pct_y: i.pct_x * self.b + i.pct_y * self.d + self.pct_y,
            em_x: i.em_x * self.a + i.em_y * self.c + self.em_x,
            em_y: i.em_x * self.b + i.em_y * self.d + self.em_y,
        }
    }
}

/// A list of 2D transform functions. `None` for `none`, for empty text, and
/// for a list with a function that is not supported (the 3D functions) or
/// not valid. A translation in `em` is in `em_x` and `em_y`.
pub(crate) fn parse_transform(value: &str) -> Option<Transform> {
    let v = value.trim();
    if v.is_empty() || v.eq_ignore_ascii_case("none") {
        return None;
    }
    let mut out = Transform::IDENTITY;
    let mut rest = v;
    loop {
        rest = rest.trim();
        if rest.is_empty() {
            return Some(out);
        }
        let open = rest.find('(')?;
        let name = rest[..open].trim().to_ascii_lowercase();
        let close = match_paren(rest, open + 1)?;
        out = out.mul(parse_function(&name, &rest[open + 1..close])?);
        rest = &rest[close + 1..];
    }
}

fn parse_function(name: &str, args: &str) -> Option<Transform> {
    let parts: Vec<&str> = split_top_level_commas(args)
        .into_iter()
        .map(str::trim)
        .collect();
    let num = |i: usize| parse_color_number(parts.get(i)?);
    // A length as (absolute, fraction of the box, em).
    let length = |i: usize| {
        let l = first_length(parts.get(i)?)?;
        match l.unit {
            LengthUnit::Percent => Some((0.0, l.value / 100.0, 0.0)),
            LengthUnit::Em => Some((0.0, 0.0, l.value)),
            LengthUnit::Px | LengthUnit::Pt => Some((l.value, 0.0, 0.0)),
            _ => None,
        }
    };
    let angle = |i: usize| parse_angle_rad(parts.get(i)?);
    let mut t = Transform::IDENTITY;
    match name {
        "translate" | "translatex" | "translatey" => {
            let first = length(0)?;
            if name == "translatey" {
                (t.f, t.pct_y, t.em_y) = first;
            } else {
                (t.e, t.pct_x, t.em_x) = first;
                if name == "translate" && parts.len() > 1 {
                    (t.f, t.pct_y, t.em_y) = length(1)?;
                }
            }
        }
        "scale" | "scalex" | "scaley" => {
            let sx = num(0)?;
            match name {
                "scalex" => t.a = sx,
                "scaley" => t.d = sx,
                // One argument scales the two axes.
                _ => (t.a, t.d) = (sx, if parts.len() > 1 { num(1)? } else { sx }),
            }
        }
        "rotate" => {
            let r = angle(0)?;
            let (cos, sin) = (libm::cos(r), libm::sin(r));
            (t.a, t.b, t.c, t.d) = (cos, sin, -sin, cos);
        }
        "skew" | "skewx" | "skewy" => {
            let tan = libm::tan(angle(0)?);
            if name == "skewy" {
                t.b = tan;
            } else {
                t.c = tan;
                if name == "skew" && parts.len() > 1 {
                    t.b = libm::tan(angle(1)?);
                }
            }
        }
        "matrix" => {
            if parts.len() != 6 {
                return None;
            }
            (t.a, t.b, t.c, t.d, t.e, t.f) = (num(0)?, num(1)?, num(2)?, num(3)?, num(4)?, num(5)?);
        }
        _ => return None,
    }
    Some(t)
}

/// An angle in radians: `deg`, `grad`, `rad` or `turn`, or a zero with no
/// unit.
fn parse_angle_rad(s: &str) -> Option<f64> {
    use std::f64::consts::PI;
    let t = s.trim().to_ascii_lowercase();
    // `grad` is before `rad`: it ends with `rad` too.
    if let Some(n) = t.strip_suffix("grad") {
        return Some(parse_color_number(n)? * PI / 200.0);
    }
    if let Some(n) = t.strip_suffix("deg") {
        return Some(parse_color_number(n)? * PI / 180.0);
    }
    if let Some(n) = t.strip_suffix("rad") {
        return parse_color_number(n);
    }
    if let Some(n) = t.strip_suffix("turn") {
        return Some(parse_color_number(n)? * 2.0 * PI);
    }
    parse_color_number(&t).filter(|&v| v == 0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Go TestParseTransform*.
    #[test]
    fn transforms() {
        let t = parse_transform("translate(10px, 50%) scale(2)").unwrap();
        assert_eq!(
            (t.a, t.d, t.e, t.f, t.pct_x, t.pct_y),
            (2.0, 2.0, 10.0, 0.0, 0.0, 0.5)
        );
        // The scale is outside the translation here. The `em` is resolved
        // with the font size of the element after its cascade.
        let t = parse_transform("scale(2) translateX(1em)").unwrap();
        assert_eq!((t.a, t.e, t.em_x), (2.0, 0.0, 2.0));
        let t = t.resolve_em(10.0);
        assert_eq!((t.a, t.e, t.em_x), (2.0, 20.0, 0.0));
        let t = parse_transform("ROTATE(90deg)").unwrap();
        assert!(t.a.abs() < 1e-15 && (t.b - 1.0).abs() < 1e-15 && (t.c + 1.0).abs() < 1e-15);
        let t = parse_transform("matrix(1, 2, 3, 4, 5, 6)").unwrap();
        assert_eq!(
            (t.a, t.b, t.c, t.d, t.e, t.f),
            (1.0, 2.0, 3.0, 4.0, 5.0, 6.0)
        );
        assert!((parse_transform("skew(45deg, 0)").unwrap().c - 1.0).abs() < 1e-15);
        let (half, grad) = (
            parse_transform("rotate(0.5turn)").unwrap(),
            parse_transform("rotate(200grad)").unwrap(),
        );
        assert!(
            (half.a + 1.0).abs() < 1e-15
                && (half.a - grad.a).abs() < 1e-15
                && (half.b - grad.b).abs() < 1e-15
        );
        assert_eq!(parse_transform("rotate(0)"), Some(Transform::IDENTITY));
        for bad in [
            "",
            "none",
            "translateX(60)",
            "bogus(1)",
            "matrix3d(1,0,0,0,0,1,0,0,0,0,1,0,0,0,0,1)",
            "rotateX(45deg)",
            "translate3d(60px,0,0)",
            "scale()",
            "rotate(45)",
            "translate(1px",
            "scale(2) x",
            "matrix(1,2,3)",
            "translate(auto)",
        ] {
            assert!(parse_transform(bad).is_none(), "{bad}");
        }
        assert!(Transform::IDENTITY.is_identity() && Transform::default().is_identity());
    }
}
