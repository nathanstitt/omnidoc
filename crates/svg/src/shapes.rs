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
/// not finite, and for another element. A percentage is 0 (logged).
pub fn shape_path<'a>(
    local: &str,
    attr: &dyn Fn(&str) -> Option<&'a str>,
    logf: &dyn Fn(String),
) -> Option<Path> {
    // An attribute that is absent is 0; one that does not parse is NaN.
    let length = |name: &str| -> f64 {
        let Some(v) = attr(name) else { return 0.0 };
        if v.ends_with('%') {
            logf(format!("svg: {name} {v:?} on <{local}> resolved against 0 (viewport-relative % not yet supported)"));
        }
        parse_length(v, 0.0).unwrap_or(f64::NAN)
    };
    // One radius that is absent is the other.
    let radii = || {
        // Each attribute is read one time: a read can log.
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
                logf("svg: non-finite x/y on <rect>, dropping shape".into());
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
                logf(format!(
                    "svg: non-finite cx/cy on <{local}>, dropping shape"
                ));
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
                logf("svg: non-finite coordinate on <line>, dropping shape".into());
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
                        logf(format!(
                            "svg: bad coordinate {f:?} in points list, rendering valid prefix"
                        ));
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
