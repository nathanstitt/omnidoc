//! Gradients: `linear-gradient()`, `radial-gradient()` and the repeating
//! forms, and their geometry. Port of Go `gradient.go`.

use omnidoc_render::Rgba8;

use crate::background::{parse_position, BackgroundPos};
use crate::color::parse_color;
use crate::token::{TokenKind, Tokenizer};
use crate::util::{has_fold_prefix, split_components, split_top_level, take_func};
use crate::value::{first_length, Length, LengthUnit};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum GradientKind {
    #[default]
    Linear,
    Radial,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum RadialShape {
    #[default]
    Ellipse,
    Circle,
}

/// The size of a radial gradient.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum RadialExtent {
    #[default]
    FarthestCorner,
    ClosestSide,
    FarthestSide,
    ClosestCorner,
    /// `explicit_r1` and `explicit_r2` are set.
    Explicit,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct GradientStop {
    pub color: Rgba8,
    pub pos: Length,
    /// The stop has a position; if not, it is placed between its
    /// neighbours.
    pub has_pos: bool,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Gradient {
    pub kind: GradientKind,
    pub repeating: bool,
    /// Linear: the direction in degrees, clockwise from "to top".
    pub angle_deg: f64,
    /// Linear, to a corner (`to top left`): the signs of the corner.
    /// The angle then depends on the box.
    pub corner_x: f64,
    pub corner_y: f64,
    pub has_corner: bool,
    pub shape: RadialShape,
    pub extent: RadialExtent,
    pub explicit_r1: Length,
    pub explicit_r2: Length,
    /// Radial: the centre.
    pub center: BackgroundPos,
    pub stops: Vec<GradientStop>,
}

/// Parses a gradient function. `None` for other text and for a gradient
/// that is not valid.
pub(crate) fn parse_gradient(value: &str) -> Option<Gradient> {
    let v = value.trim();
    for (name, kind, repeating) in [
        ("repeating-linear-gradient", GradientKind::Linear, true),
        ("repeating-radial-gradient", GradientKind::Radial, true),
        ("linear-gradient", GradientKind::Linear, false),
        ("radial-gradient", GradientKind::Radial, false),
    ] {
        if !has_fold_prefix(v, name) || v.as_bytes().get(name.len()) != Some(&b'(') {
            continue;
        }
        // The name in its canonical case, so that `take_func` accepts it.
        let canonical = format!("{name}{}", &v[name.len()..]);
        let (arg, rest) = take_func(&canonical, name)?;
        if !rest.trim().is_empty() {
            return None;
        }
        return match kind {
            GradientKind::Linear => parse_linear_gradient(arg, repeating),
            GradientKind::Radial => parse_radial_gradient(arg, repeating),
        };
    }
    None
}

fn parse_linear_gradient(arg: &str, repeating: bool) -> Option<Gradient> {
    let parts = split_top_level(arg);
    if parts.len() < 2 {
        return None;
    }
    let mut g = Gradient {
        kind: GradientKind::Linear,
        repeating,
        ..Default::default()
    };
    let mut stop_parts = parts.as_slice();
    match parse_linear_direction(parts[0]) {
        Some(Direction::Angle(deg)) => {
            g.angle_deg = deg;
            stop_parts = &parts[1..];
        }
        Some(Direction::Corner(x, y)) => {
            (g.corner_x, g.corner_y, g.has_corner) = (x, y, true);
            stop_parts = &parts[1..];
        }
        // The initial direction is `to bottom`.
        None => g.angle_deg = 180.0,
    }
    // With a direction, two parts or more must be stops.
    if stop_parts.len() < 2 {
        return None;
    }
    g.stops = parse_color_stop_list(stop_parts)?;
    Some(g)
}

enum Direction {
    Angle(f64),
    Corner(f64, f64),
}

/// `to <side>`, `to <corner>` or an angle.
fn parse_linear_direction(s: &str) -> Option<Direction> {
    let comps = split_components(s.trim());
    let first = comps.first()?;
    if !first.eq_ignore_ascii_case("to") {
        let [angle] = comps.as_slice() else {
            return None;
        };
        return parse_angle_deg(angle).map(Direction::Angle);
    }
    if comps.len() < 2 || comps.len() > 3 {
        return None;
    }
    let (mut x, mut y) = (None, None);
    for c in &comps[1..] {
        let (axis, sign) = match c.to_ascii_lowercase().as_str() {
            "left" => (&mut x, -1.0),
            "right" => (&mut x, 1.0),
            "top" => (&mut y, -1.0),
            "bottom" => (&mut y, 1.0),
            _ => return None,
        };
        if axis.replace(sign).is_some() {
            return None; // the axis two times
        }
    }
    Some(match (x, y) {
        (Some(x), Some(y)) => Direction::Corner(x, y),
        (Some(x), None) => Direction::Angle(if x > 0.0 { 90.0 } else { 270.0 }),
        (None, Some(y)) if y < 0.0 => Direction::Angle(0.0),
        _ => Direction::Angle(180.0),
    })
}

/// An angle in degrees: `deg`, `grad`, `rad` or `turn`.
pub(crate) fn parse_angle_deg(s: &str) -> Option<f64> {
    let tok = Tokenizer::new(s.trim()).next();
    if tok.kind != TokenKind::Dimension {
        return None;
    }
    match tok.unit.to_ascii_lowercase().as_str() {
        "deg" => Some(tok.num),
        "grad" => Some(tok.num * 360.0 / 400.0),
        "rad" => Some(tok.num * 180.0 / std::f64::consts::PI),
        "turn" => Some(tok.num * 360.0),
        _ => None,
    }
}

/// The colour stops: a colour with no, one or two positions each (two
/// positions give two stops). A colour hint is not supported. Two stops at
/// least.
fn parse_color_stop_list(parts: &[&str]) -> Option<Vec<GradientStop>> {
    let mut stops = Vec::new();
    for p in parts {
        let comps = split_components(p.trim());
        if comps.is_empty() || comps.len() > 3 {
            return None;
        }
        let color = parse_color(&comps[0])?;
        if comps.len() == 1 {
            stops.push(GradientStop {
                color,
                ..Default::default()
            });
        }
        for pos in &comps[1..] {
            let pos = first_length(pos)
                .filter(|l| !matches!(l.unit, LengthUnit::Auto | LengthUnit::Content))?;
            stops.push(GradientStop {
                color,
                pos,
                has_pos: true,
            });
        }
    }
    (stops.len() >= 2).then_some(stops)
}

fn parse_radial_gradient(arg: &str, repeating: bool) -> Option<Gradient> {
    let parts = split_top_level(arg);
    if parts.len() < 2 {
        return None;
    }
    let mut g = Gradient {
        kind: GradientKind::Radial,
        repeating,
        center: BackgroundPos {
            x: Length::percent(50.0),
            y: Length::percent(50.0),
            ..Default::default()
        },
        ..Default::default()
    };
    // The first part is the shape, size and position, or it is a stop. Go
    // keeps the fields that a prelude set before it was found invalid; that
    // is reproduced.
    let stop_parts = if parse_radial_prelude(parts[0], &mut g) {
        &parts[1..]
    } else {
        &parts[..]
    };
    if stop_parts.len() < 2 {
        return None;
    }
    g.stops = parse_color_stop_list(stop_parts)?;
    Some(g)
}

/// `[<shape> || <size>]? [at <position>]?`. `false` if the text is not a
/// prelude.
fn parse_radial_prelude(s: &str, g: &mut Gradient) -> bool {
    let comps = split_components(s.trim());
    if comps.is_empty() {
        return false;
    }
    let (geom, pos_comps) = match comps.iter().position(|c| c.eq_ignore_ascii_case("at")) {
        Some(i) if i + 1 == comps.len() => return false, // `at` with no position
        Some(i) => (&comps[..i], &comps[i + 1..]),
        None => (&comps[..], &comps[..0]),
    };
    let (mut shape_set, mut extent_set) = (false, false);
    let mut sizes: Vec<Length> = Vec::new();
    for c in geom {
        let lower = c.to_ascii_lowercase();
        let shape = match lower.as_str() {
            "circle" => Some(RadialShape::Circle),
            "ellipse" => Some(RadialShape::Ellipse),
            _ => None,
        };
        let extent = match lower.as_str() {
            "closest-side" => Some(RadialExtent::ClosestSide),
            "closest-corner" => Some(RadialExtent::ClosestCorner),
            "farthest-side" => Some(RadialExtent::FarthestSide),
            "farthest-corner" => Some(RadialExtent::FarthestCorner),
            _ => None,
        };
        if let Some(shape) = shape {
            if shape_set {
                return false;
            }
            (g.shape, shape_set) = (shape, true);
        } else if let Some(extent) = extent {
            if extent_set {
                return false;
            }
            (g.extent, extent_set) = (extent, true);
        } else {
            match first_length(c) {
                Some(l)
                    if !matches!(l.unit, LengthUnit::Auto | LengthUnit::Content)
                        && l.value >= 0.0 =>
                {
                    sizes.push(l)
                }
                _ => return false,
            }
        }
    }
    match sizes.as_slice() {
        [] => {}
        _ if extent_set => return false, // a size and an extent keyword
        // One length is the radius of a circle.
        [r] => {
            if (g.shape == RadialShape::Ellipse && shape_set) || r.unit == LengthUnit::Percent {
                return false;
            }
            (g.extent, g.shape) = (RadialExtent::Explicit, RadialShape::Circle);
            (g.explicit_r1, g.explicit_r2) = (*r, *r);
        }
        // Two lengths are the radii of an ellipse.
        [rx, ry] => {
            g.extent = RadialExtent::Explicit;
            if g.shape == RadialShape::Circle {
                return false;
            }
            (g.explicit_r1, g.explicit_r2) = (*rx, *ry);
        }
        _ => return false,
    }
    if !pos_comps.is_empty() {
        match parse_position(&pos_comps.join(" ")) {
            Some(p) => g.center = p,
            None => return false,
        }
    }
    shape_set || extent_set || !sizes.is_empty() || !pos_comps.is_empty()
}

/// A stop with its position as a fraction of the gradient line.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ResolvedStop {
    pub pos: f64,
    pub color: Rgba8,
}

/// The stops with positions as fractions of a gradient line of length
/// `line_len`: the first stop defaults to 0 and the last to 1; a position
/// is not below the positions before it; stops with no position are spaced
/// equally between their neighbours.
pub fn normalize_stops(
    stops: &[GradientStop],
    line_len: f64,
    font_size_pt: f64,
) -> Vec<ResolvedStop> {
    let mut out: Vec<ResolvedStop> = stops
        .iter()
        .map(|s| ResolvedStop {
            pos: 0.0,
            color: s.color,
        })
        .collect();
    let Some(last) = out.len().checked_sub(1) else {
        return out;
    };
    let mut has: Vec<bool> = stops.iter().map(|s| s.has_pos).collect();
    for (o, s) in out.iter_mut().zip(stops).filter(|(_, s)| s.has_pos) {
        o.pos = stop_fraction(s.pos, line_len, font_size_pt);
    }
    has[0] = true;
    if !has[last] {
        (out[last].pos, has[last]) = (1.0, true);
    }
    let mut max_so_far = out[0].pos;
    for (o, _) in out.iter_mut().zip(&has).filter(|(_, h)| **h) {
        if o.pos < max_so_far {
            o.pos = max_so_far;
        }
        max_so_far = o.pos;
    }
    let mut i = 0;
    while i < out.len() {
        if has[i] {
            i += 1;
            continue;
        }
        // A run of stops with no position: `i` to `j - 1`.
        let j = (i..out.len()).find(|&j| has[j]).unwrap_or(out.len());
        let (lo, hi) = (out[i - 1].pos, out[j].pos);
        let steps = (j - i + 1) as f64;
        for (step, stop) in out[i..j].iter_mut().enumerate() {
            stop.pos = lo + (hi - lo) * (step + 1) as f64 / steps;
        }
        i = j;
    }
    out
}

fn stop_fraction(l: Length, line_len: f64, font_size_pt: f64) -> f64 {
    if l.unit == LengthUnit::Percent {
        return l.value / 100.0;
    }
    if line_len <= 0.0 {
        return 0.0;
    }
    let abs = if l.unit == LengthUnit::Em {
        l.value * font_size_pt
    } else {
        l.value
    };
    abs / line_len
}

impl Gradient {
    /// The gradient line of a linear gradient in a box: its start, its end
    /// and its length. The line goes through the centre of the box, and its
    /// ends are where the perpendiculars through the corners meet it.
    pub fn gradient_line(&self, box_w: f64, box_h: f64) -> (f64, f64, f64, f64, f64) {
        let (dx, dy) = self.line_direction(box_w, box_h);
        let (cx, cy) = (box_w / 2.0, box_h / 2.0);
        let half = (box_w / 2.0 * dx).abs() + (box_h / 2.0 * dy).abs();
        (
            cx - dx * half,
            cy - dy * half,
            cx + dx * half,
            cy + dy * half,
            2.0 * half,
        )
    }

    fn line_direction(&self, box_w: f64, box_h: f64) -> (f64, f64) {
        if self.has_corner {
            // To a corner: perpendicular to the diagonal between the two
            // other corners.
            let (vx, vy) = (self.corner_x * box_h, self.corner_y * box_w);
            let n = libm::hypot(vx, vy);
            return if n == 0.0 {
                (0.0, 1.0)
            } else {
                (vx / n, vy / n)
            };
        }
        let rad = self.angle_deg * std::f64::consts::PI / 180.0;
        (libm::sin(rad), -libm::cos(rad))
    }

    /// The radii of a radial gradient with its centre at (cx, cy) in a box.
    pub fn radial_radii(
        &self,
        box_w: f64,
        box_h: f64,
        cx: f64,
        cy: f64,
        font_size_pt: f64,
    ) -> (f64, f64) {
        let (left, right, top, bottom) =
            (cx.abs(), (box_w - cx).abs(), cy.abs(), (box_h - cy).abs());
        let (near_x, far_x) = (left.min(right), left.max(right));
        let (near_y, far_y) = (top.min(bottom), top.max(bottom));
        let circle = self.shape == RadialShape::Circle;
        let both = |r: f64| (r, r);
        match self.extent {
            RadialExtent::Explicit => (
                resolve_radius(self.explicit_r1, box_w, font_size_pt),
                resolve_radius(self.explicit_r2, box_h, font_size_pt),
            ),
            RadialExtent::ClosestSide if circle => both(near_x.min(near_y)),
            RadialExtent::ClosestSide => (near_x, near_y),
            RadialExtent::FarthestSide if circle => both(far_x.max(far_y)),
            RadialExtent::FarthestSide => (far_x, far_y),
            RadialExtent::ClosestCorner if circle => both(libm::hypot(near_x, near_y)),
            RadialExtent::ClosestCorner => corner_ellipse(near_x, near_y),
            RadialExtent::FarthestCorner if circle => both(libm::hypot(far_x, far_y)),
            RadialExtent::FarthestCorner => corner_ellipse(far_x, far_y),
        }
    }
}

/// The ellipse through a corner with the aspect ratio of the side ellipse.
fn corner_ellipse(side_x: f64, side_y: f64) -> (f64, f64) {
    if side_x == 0.0 || side_y == 0.0 {
        return (side_x, side_y);
    }
    (
        side_x * std::f64::consts::SQRT_2,
        side_y * std::f64::consts::SQRT_2,
    )
}

fn resolve_radius(l: Length, axis: f64, font_size_pt: f64) -> f64 {
    match l.unit {
        LengthUnit::Percent => l.value / 100.0 * axis,
        LengthUnit::Em => l.value * font_size_pt,
        _ => l.value,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Go TestParseLinearGradient*.
    #[test]
    fn linear() {
        let g = parse_gradient("Linear-Gradient(to right, red, blue 50%, #0f0)").unwrap();
        assert_eq!(
            (g.kind, g.repeating, g.angle_deg, g.has_corner),
            (GradientKind::Linear, false, 90.0, false)
        );
        assert_eq!(g.stops.len(), 3);
        assert_eq!(
            (g.stops[1].pos, g.stops[1].has_pos),
            (Length::percent(50.0), true)
        );
        let g = parse_gradient("repeating-linear-gradient(to top left, red 0 10px, blue)").unwrap();
        assert!(g.repeating && g.has_corner);
        assert_eq!((g.corner_x, g.corner_y, g.stops.len()), (-1.0, -1.0, 3));
        assert_eq!(
            parse_gradient("linear-gradient(0.25turn, red, blue)")
                .unwrap()
                .angle_deg,
            90.0
        );
        assert_eq!(
            parse_gradient("linear-gradient(red, blue)")
                .unwrap()
                .angle_deg,
            180.0
        );
        for bad in [
            "linear-gradient()",
            "linear-gradient(red)",
            "linear-gradient(to right, red)",
            "linear-gradient(to left right, red, blue)",
            "linear-gradient(to up, red, blue)",
            "linear-gradient(45, red, blue)",
            "linear-gradient(red, 30%, blue)",
            "linear-gradient(red, blue) extra",
            "linear-gradient(red, notacolour)",
            "conic-gradient(red, blue)",
        ] {
            assert!(parse_gradient(bad).is_none(), "{bad}");
        }
    }

    // Go TestParseRadialGradient*.
    #[test]
    fn radial() {
        let g = parse_gradient("radial-gradient(circle 10px at left top, red, blue)").unwrap();
        assert_eq!(
            (g.shape, g.extent, g.explicit_r1.value),
            (RadialShape::Circle, RadialExtent::Explicit, 10.0)
        );
        assert_eq!(g.center.x, Length::percent(0.0));
        // CSS Values 4 §9.1: four components are edges with offsets; three
        // are not a `<position>`.
        let g = parse_gradient("radial-gradient(at right 10px bottom 20%, red, blue)").unwrap();
        assert_eq!(
            (g.center.x, g.center.x_from_end, g.center.y),
            (
                Length::new(10.0, LengthUnit::Px),
                true,
                Length::percent(80.0)
            )
        );
        assert!(parse_gradient("radial-gradient(at left 10px top, red, blue)").is_none());
        let g = parse_gradient("radial-gradient(closest-side, red, blue)").unwrap();
        assert_eq!(
            (g.shape, g.extent),
            (RadialShape::Ellipse, RadialExtent::ClosestSide)
        );
        let g = parse_gradient("radial-gradient(10px 20%, red, blue)").unwrap();
        assert_eq!(
            (g.shape, g.explicit_r2),
            (RadialShape::Ellipse, Length::percent(20.0))
        );
        assert_eq!(
            parse_gradient("radial-gradient(red, blue)").unwrap().extent,
            RadialExtent::FarthestCorner
        );
        for bad in [
            "radial-gradient(red)",
            "radial-gradient(circle at, red, blue)",
            "radial-gradient(circle ellipse, red, blue)",
            "radial-gradient(closest-side farthest-side, red, blue)",
            "radial-gradient(ellipse 10px, red, blue)",
            "radial-gradient(circle 10px 20px, red, blue)",
            "radial-gradient(50%, red, blue)",
            "radial-gradient(-10px, red, blue)",
        ] {
            assert!(parse_gradient(bad).is_none(), "{bad}");
        }
    }

    // Go TestNormalizeStops*, TestGradientLine*, TestRadialRadii*.
    #[test]
    fn geometry() {
        let g = parse_gradient("linear-gradient(red, lime 30%, green 20%, blue, white, black)")
            .unwrap();
        let pos: Vec<f64> = normalize_stops(&g.stops, 100.0, 16.0)
            .iter()
            .map(|s| s.pos)
            .collect();
        assert_eq!(pos[..3], [0.0, 0.3, 0.3]);
        assert!((pos[3] - (0.3 + 0.7 / 3.0)).abs() < 1e-12 && pos[5] == 1.0);
        assert!(normalize_stops(&[], 100.0, 16.0).is_empty());

        let (x0, y0, x1, y1, len) = g.gradient_line(200.0, 100.0);
        assert!((x0 - 100.0).abs() < 1e-9 && (y0 - 0.0).abs() < 1e-9 && (x1 - 100.0).abs() < 1e-9);
        assert!((y1 - 100.0).abs() < 1e-9 && (len - 100.0).abs() < 1e-9);

        let r = parse_gradient("radial-gradient(circle closest-side, red, blue)").unwrap();
        assert_eq!(r.radial_radii(200.0, 100.0, 50.0, 50.0, 16.0), (50.0, 50.0));
        let r = parse_gradient("radial-gradient(farthest-side, red, blue)").unwrap();
        assert_eq!(
            r.radial_radii(200.0, 100.0, 50.0, 20.0, 16.0),
            (150.0, 80.0)
        );
        let r = parse_gradient("radial-gradient(2em 50%, red, blue)").unwrap();
        assert_eq!(r.radial_radii(200.0, 100.0, 0.0, 0.0, 10.0), (20.0, 50.0));
    }
}
