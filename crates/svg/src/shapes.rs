//! The outlines of the basic shapes. Port of Go `shapes.go`.

use omnidoc_render::Path;

use crate::arc::{arc_segments, ArcTo};
use crate::geom::{parse_length, parse_number};
use crate::pathdata::parse_path_data;

/// A quarter of an ellipse with radii `rx` and `ry` from `from` to `to`,
/// clockwise in SVG coordinates.
fn quarter_arc(p: &mut Path, from: (f64, f64), to: (f64, f64), rx: f64, ry: f64) {
    let arc = ArcTo {
        rx,
        ry,
        phi_deg: 0.0,
        large_arc: false,
        sweep: true,
        x: to.0,
        y: to.1,
    };
    arc_segments(p, from, arc);
}

fn positive(v: f64) -> bool {
    v.is_finite() && v > 0.0
}

/// The outline of a shape element (`rect`, `circle`, `ellipse`, `line`,
/// `polyline`, `polygon`, `path`) from its attributes. `None` for a shape
/// with no area that the specification does not draw, for a value that is
/// not finite, and for another element. A percentage is of the `viewport`
/// (width, height): SVG 2 §8.9.
pub fn shape_path<'a>(
    local: &str,
    attr: &dyn Fn(&str) -> Option<&'a str>,
    viewport: (f64, f64),
) -> Option<Path> {
    let (vw, vh) = viewport;
    let diag = libm::sqrt(vw * vw + vh * vh) / std::f64::consts::SQRT_2;
    // The reference of a percentage: the width for a horizontal length, the
    // height for a vertical one, the normalized diagonal for `r`.
    let reference = |name: &str| match name {
        "x" | "width" | "rx" | "cx" | "x1" | "x2" => vw,
        "y" | "height" | "ry" | "cy" | "y1" | "y2" => vh,
        _ => diag,
    };
    // An attribute that is absent is 0; one that does not parse is NaN.
    let length = |name: &str| -> f64 {
        let Some(v) = attr(name) else { return 0.0 };
        parse_length(v, reference(name)).unwrap_or(f64::NAN)
    };
    // One radius that is absent is the other.
    let radii = || {
        let (rx, ry) = (length("rx"), length("ry"));
        match (attr("rx").is_some(), attr("ry").is_some()) {
            (true, false) => (rx, rx),
            (false, true) => (ry, ry),
            _ => (rx, ry),
        }
    };
    match local {
        "rect" => {
            let (x, y, w, h) = (length("x"), length("y"), length("width"), length("height"));
            if !positive(w) || !positive(h) {
                return None;
            }
            if !x.is_finite() || !y.is_finite() {
                tracing::warn!("svg: non-finite x/y on <rect>, dropping shape");
                return None;
            }
            let (rx, ry) = match (attr("rx").is_some(), attr("ry").is_some()) {
                (false, false) => (0.0, 0.0),
                _ => radii(),
            };
            let (rx, ry) = if rx.is_finite() && ry.is_finite() {
                (rx, ry)
            } else {
                (0.0, 0.0)
            };
            let (rx, ry) = (rx.max(0.0).min(w / 2.0), ry.max(0.0).min(h / 2.0));
            let mut p = Path::new();
            if rx == 0.0 && ry == 0.0 {
                p.move_to(x, y);
                p.line_to(x + w, y);
                p.line_to(x + w, y + h);
                p.line_to(x, y + h);
                p.close();
                return Some(p);
            }
            let corner =
                |p: &mut Path, from: (f64, f64), to: (f64, f64)| quarter_arc(p, from, to, rx, ry);
            p.move_to(x + rx, y);
            p.line_to(x + w - rx, y);
            corner(&mut p, (x + w - rx, y), (x + w, y + ry));
            p.line_to(x + w, y + h - ry);
            corner(&mut p, (x + w, y + h - ry), (x + w - rx, y + h));
            p.line_to(x + rx, y + h);
            corner(&mut p, (x + rx, y + h), (x, y + h - ry));
            p.line_to(x, y + ry);
            corner(&mut p, (x, y + ry), (x + rx, y));
            p.close();
            Some(p)
        }
        "circle" | "ellipse" => {
            let (rx, ry) = if local == "circle" {
                let r = length("r");
                (r, r)
            } else {
                radii()
            };
            if !positive(rx) || !positive(ry) {
                return None;
            }
            let (cx, cy) = (length("cx"), length("cy"));
            if !cx.is_finite() || !cy.is_finite() {
                tracing::warn!("svg: non-finite cx/cy on <{local}>, dropping shape");
                return None;
            }
            // Four quarter arcs, clockwise from the right.
            let mut p = Path::new();
            p.move_to(cx + rx, cy);
            let points = [
                (cx + rx, cy),
                (cx, cy + ry),
                (cx - rx, cy),
                (cx, cy - ry),
                (cx + rx, cy),
            ];
            for pair in points.windows(2) {
                quarter_arc(&mut p, pair[0], pair[1], rx, ry);
            }
            p.close();
            Some(p)
        }
        "line" => {
            let (x1, y1, x2, y2) = (length("x1"), length("y1"), length("x2"), length("y2"));
            if ![x1, y1, x2, y2].iter().all(|v| v.is_finite()) {
                tracing::warn!("svg: non-finite coordinate on <line>, dropping shape");
                return None;
            }
            let mut p = Path::new();
            p.move_to(x1, y1);
            p.line_to(x2, y2);
            Some(p)
        }
        "polyline" | "polygon" => {
            // The numbers up to the first that does not parse, in pairs.
            let fields = attr("points")
                .unwrap_or_default()
                .split([',', ' ', '\t', '\n', '\r', '\x0C'])
                .filter(|f| !f.is_empty());
            let mut nums = Vec::new();
            for f in fields {
                match parse_number(f) {
                    Some(v) => nums.push(v),
                    None => {
                        tracing::warn!(
                            "svg: bad coordinate {f:?} in points list, rendering valid prefix"
                        );
                        break;
                    }
                }
            }
            let mut pairs = nums.chunks_exact(2);
            let first = pairs.next()?;
            let mut p = Path::new();
            p.move_to(first[0], first[1]);
            pairs.for_each(|pt| p.line_to(pt[0], pt[1]));
            if local == "polygon" {
                p.close();
            }
            Some(p)
        }
        "path" => Some(parse_path_data(attr("d").unwrap_or_default())),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The bounds of a shape in a viewport of 200 by 100.
    fn bounds(local: &str, attrs: &[(&str, &str)]) -> [f64; 4] {
        let attr = |name: &str| attrs.iter().find(|(k, _)| *k == name).map(|(_, v)| *v);
        let b = shape_path(local, &attr, (200.0, 100.0))
            .and_then(|p| p.bounds())
            .expect("a shape");
        [b.min_x, b.min_y, b.max_x, b.max_y]
    }

    fn close(got: [f64; 4], want: [f64; 4]) -> bool {
        got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-9)
    }

    // Rule `svg-percent-lengths`: a percentage is of the viewport width for
    // a horizontal length, of its height for a vertical one, and of the
    // normalized diagonal sqrt((w² + h²) / 2) for `r` (SVG 2 §8.9).
    #[test]
    fn percentages_resolve_against_the_viewport() {
        let rect = [
            ("x", "10%"),
            ("y", "10%"),
            ("width", "50%"),
            ("height", "50%"),
        ];
        assert!(close(bounds("rect", &rect), [20.0, 10.0, 120.0, 60.0]));

        let line = [("x1", "0%"), ("y1", "100%"), ("x2", "100%"), ("y2", "0")];
        assert!(close(bounds("line", &line), [0.0, 0.0, 200.0, 100.0]));

        let r = ((200.0f64 * 200.0 + 100.0 * 100.0) / 2.0).sqrt() * 0.1;
        let circle = [("cx", "50%"), ("cy", "50%"), ("r", "10%")];
        let got = bounds("circle", &circle);
        assert!(
            close(got, [100.0 - r, 50.0 - r, 100.0 + r, 50.0 + r]),
            "{got:?}"
        );

        // An absent `rx` is `ry`, after `ry` is resolved.
        let ellipse = [("cx", "100"), ("cy", "50"), ("ry", "10%")];
        assert!(close(
            bounds("ellipse", &ellipse),
            [90.0, 40.0, 110.0, 60.0]
        ));
    }
}
