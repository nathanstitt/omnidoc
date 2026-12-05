//! An elliptical arc as cubic curves (SVG implementation notes, F.6).
//! Port of Go `arc.go`.

use omnidoc_render::Path;

/// The parameters of an SVG elliptical arc command (`A`): the radii, the
/// rotation of the x axis in degrees, the two flags and the end point.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ArcTo {
    pub rx: f64,
    pub ry: f64,
    pub phi_deg: f64,
    pub large_arc: bool,
    pub sweep: bool,
    pub x: f64,
    pub y: f64,
}

/// Appends the arc from (x1, y1), the current point of the path, to the
/// end point of `arc`: one cubic for each quarter turn or less. Each cubic
/// but the last is a continuation, so that a marker is at the end of the
/// arc only.
pub(crate) fn arc_segments(p: &mut Path, (x1, y1): (f64, f64), arc: ArcTo) {
    let ArcTo {
        rx,
        ry,
        phi_deg,
        large_arc,
        sweep,
        x: x2,
        y: y2,
    } = arc;
    if x1 == x2 && y1 == y2 {
        return;
    }
    let (mut rx, mut ry) = (rx.abs(), ry.abs());
    if rx == 0.0 || ry == 0.0 {
        p.line_to(x2, y2);
        return;
    }
    let pi = std::f64::consts::PI;
    let phi = phi_deg * pi / 180.0;
    let (sin_p, cos_p) = (libm::sin(phi), libm::cos(phi));
    let (dx, dy) = ((x1 - x2) / 2.0, (y1 - y2) / 2.0);
    let x1p = cos_p * dx + sin_p * dy;
    let y1p = -sin_p * dx + cos_p * dy;
    // Radii that are too small are made larger.
    let lambda = x1p * x1p / (rx * rx) + y1p * y1p / (ry * ry);
    if lambda > 1.0 {
        let s = lambda.sqrt();
        rx *= s;
        ry *= s;
    }
    let num = rx * rx * ry * ry - rx * rx * y1p * y1p - ry * ry * x1p * x1p;
    let den = rx * rx * y1p * y1p + ry * ry * x1p * x1p;
    // `math.Max(0, NaN)` is NaN.
    let ratio = num / den;
    let mut co = if ratio.is_nan() {
        f64::NAN
    } else {
        ratio.max(0.0).sqrt()
    };
    if large_arc == sweep {
        co = -co;
    }
    let cxp = co * rx * y1p / ry;
    let cyp = -co * ry * x1p / rx;
    let cx = cos_p * cxp - sin_p * cyp + (x1 + x2) / 2.0;
    let cy = sin_p * cxp + cos_p * cyp + (y1 + y2) / 2.0;
    let angle = |ux: f64, uy: f64, vx: f64, vy: f64| {
        let dot = ux * vx + uy * vy;
        let len = ((ux * ux + uy * uy) * (vx * vx + vy * vy)).sqrt();
        let cos = dot / len;
        let a = if cos.is_nan() {
            f64::NAN
        } else {
            libm::acos(cos.clamp(-1.0, 1.0))
        };
        if ux * vy - uy * vx < 0.0 {
            -a
        } else {
            a
        }
    };
    let (ux, uy) = ((x1p - cxp) / rx, (y1p - cyp) / ry);
    let (vx, vy) = ((-x1p - cxp) / rx, (-y1p - cyp) / ry);
    let theta1 = angle(1.0, 0.0, ux, uy);
    let mut d_theta = angle(ux, uy, vx, vy) % (2.0 * pi);
    if !sweep && d_theta > 0.0 {
        d_theta -= 2.0 * pi;
    }
    if sweep && d_theta < 0.0 {
        d_theta += 2.0 * pi;
    }
    let point = |t: f64| {
        let (ex, ey) = (rx * libm::cos(t), ry * libm::sin(t));
        (cos_p * ex - sin_p * ey + cx, sin_p * ex + cos_p * ey + cy)
    };
    let derivative = |t: f64| {
        let (ex, ey) = (-rx * libm::sin(t), ry * libm::cos(t));
        (cos_p * ex - sin_p * ey, sin_p * ex + cos_p * ey)
    };
    // `as` gives 0 for NaN; Go gives a large negative number. The two are
    // below 1.
    let n = ((d_theta.abs() / (pi / 2.0)).ceil() as i64).max(1);
    let step = d_theta / n as f64;
    let k = 4.0 / 3.0 * libm::tan(step / 4.0);
    let mut t = theta1;
    for i in 0..n {
        let t2 = t + step;
        let ((p0x, p0y), (p3x, p3y)) = (point(t), point(t2));
        let ((d0x, d0y), (d3x, d3y)) = (derivative(t), derivative(t2));
        let (c1, c2) = (
            (p0x + k * d0x, p0y + k * d0y),
            (p3x - k * d3x, p3y - k * d3y),
        );
        if i == n - 1 {
            p.cube_to(c1.0, c1.1, c2.0, c2.1, p3x, p3y);
        } else {
            p.cube_to_continuation(c1.0, c1.1, c2.0, c2.1, p3x, p3y);
        }
        t = t2;
    }
}
