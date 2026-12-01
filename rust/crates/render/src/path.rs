use crate::Matrix;

/// A 2-D point in device space (pixels), origin top-left, y down.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

impl Point {
    pub const fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }
}

/// An axis-aligned box.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub min_x: f64,
    pub min_y: f64,
    pub max_x: f64,
    pub max_y: f64,
}

/// One element of a path.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Segment {
    MoveTo(Point),
    LineTo(Point),
    /// A cubic Bézier with control points `c1`, `c2` and endpoint `to`.
    CubeTo {
        c1: Point,
        c2: Point,
        to: Point,
        /// True if this segment is one of SEVERAL that flatten one source
        /// command (an SVG elliptical arc). SVG markers attach to path-data
        /// vertices, so marker placement must skip the start vertex of a
        /// continuation segment.
        continuation: bool,
    },
    Close,
}

/// A sequence of segments in device space.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Path {
    pub segments: Vec<Segment>,
}

impl Path {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn move_to(&mut self, x: f64, y: f64) {
        self.segments.push(Segment::MoveTo(Point::new(x, y)));
    }

    pub fn line_to(&mut self, x: f64, y: f64) {
        self.segments.push(Segment::LineTo(Point::new(x, y)));
    }

    pub fn cube_to(&mut self, x0: f64, y0: f64, x1: f64, y1: f64, x2: f64, y2: f64) {
        self.push_cubic(x0, y0, x1, y1, x2, y2, false);
    }

    /// As [`Path::cube_to`], but marks the segment as a continuation of the
    /// source command that the previous segment started.
    pub fn cube_to_continuation(&mut self, x0: f64, y0: f64, x1: f64, y1: f64, x2: f64, y2: f64) {
        self.push_cubic(x0, y0, x1, y1, x2, y2, true);
    }

    #[allow(clippy::too_many_arguments)]
    fn push_cubic(
        &mut self,
        x0: f64,
        y0: f64,
        x1: f64,
        y1: f64,
        x2: f64,
        y2: f64,
        continuation: bool,
    ) {
        self.segments.push(Segment::CubeTo {
            c1: Point::new(x0, y0),
            c2: Point::new(x1, y1),
            to: Point::new(x2, y2),
            continuation,
        });
    }

    pub fn close(&mut self) {
        self.segments.push(Segment::Close);
    }

    pub fn is_empty(&self) -> bool {
        self.segments.is_empty()
    }

    /// Clears the path and keeps the capacity.
    pub fn reset(&mut self) {
        self.segments.clear();
    }

    /// The tight bounding box of the geometry: the true extent of the lines
    /// and curves, not the control-point hull. This is the SVG
    /// `objectBoundingBox` (no stroke width, markers, or clip).
    ///
    /// `None` for a path with no drawable extent (empty, or `MoveTo` only).
    /// Non-finite points are ignored.
    pub fn bounds(&self) -> Option<Rect> {
        let mut acc: Option<Rect> = None;
        let mut consider = |pt: Point| {
            if !pt.x.is_finite() || !pt.y.is_finite() {
                return;
            }
            match &mut acc {
                None => {
                    acc = Some(Rect {
                        min_x: pt.x,
                        min_y: pt.y,
                        max_x: pt.x,
                        max_y: pt.y,
                    })
                }
                Some(r) => {
                    r.min_x = r.min_x.min(pt.x);
                    r.min_y = r.min_y.min(pt.y);
                    r.max_x = r.max_x.max(pt.x);
                    r.max_y = r.max_y.max(pt.y);
                }
            }
        };

        let mut cur = Point::default();
        let mut drawn = false;
        for s in &self.segments {
            match *s {
                Segment::MoveTo(p) => cur = p,
                Segment::LineTo(p) => {
                    consider(cur);
                    consider(p);
                    cur = p;
                    drawn = true;
                }
                Segment::CubeTo { c1, c2, to, .. } => {
                    consider(cur);
                    consider(to);
                    let at = |t: f64| {
                        Point::new(
                            cubic_eval(cur.x, c1.x, c2.x, to.x, t),
                            cubic_eval(cur.y, c1.y, c2.y, to.y, t),
                        )
                    };
                    for t in cubic_axis_extrema(cur.x, c1.x, c2.x, to.x)
                        .into_iter()
                        .flatten()
                    {
                        consider(at(t));
                    }
                    for t in cubic_axis_extrema(cur.y, c1.y, c2.y, to.y)
                        .into_iter()
                        .flatten()
                    {
                        consider(at(t));
                    }
                    cur = to;
                    drawn = true;
                }
                Segment::Close => {}
            }
        }
        if drawn {
            acc
        } else {
            None
        }
    }

    /// Returns a copy with each point mapped through `m`. The `continuation`
    /// flag is kept: it is a property of the authored structure.
    #[must_use]
    pub fn transform(&self, m: Matrix) -> Path {
        let ap = |p: Point| {
            let (x, y) = m.apply(p.x, p.y);
            Point::new(x, y)
        };
        Path {
            segments: self
                .segments
                .iter()
                .map(|s| match *s {
                    Segment::MoveTo(p) => Segment::MoveTo(ap(p)),
                    Segment::LineTo(p) => Segment::LineTo(ap(p)),
                    Segment::CubeTo {
                        c1,
                        c2,
                        to,
                        continuation,
                    } => Segment::CubeTo {
                        c1: ap(c1),
                        c2: ap(c2),
                        to: ap(to),
                        continuation,
                    },
                    Segment::Close => Segment::Close,
                })
                .collect(),
        }
    }
}

fn cubic_eval(p0: f64, p1: f64, p2: f64, p3: f64, t: f64) -> f64 {
    let mt = 1.0 - t;
    mt * mt * mt * p0 + 3.0 * mt * mt * t * p1 + 3.0 * mt * t * t * p2 + t * t * t * p3
}

/// The roots in `(0,1)` of the derivative of one axis of a cubic Bézier.
/// `B'(t)/3 = a*t^2 + b*t + c`.
fn cubic_axis_extrema(p0: f64, p1: f64, p2: f64, p3: f64) -> [Option<f64>; 2] {
    let a = -p0 + 3.0 * p1 - 3.0 * p2 + p3;
    let b = 2.0 * (p0 - 2.0 * p1 + p2);
    let c = p1 - p0;
    let in_range = |t: f64| (t > 0.0 && t < 1.0).then_some(t);

    const EPSILON: f64 = 1e-12;
    if a.abs() < EPSILON {
        if b.abs() < EPSILON {
            return [None, None];
        }
        return [in_range(-c / b), None];
    }
    let disc = b * b - 4.0 * a * c;
    if disc < 0.0 {
        return [None, None];
    }
    let sq = disc.sqrt();
    [
        in_range((-b + sq) / (2.0 * a)),
        in_range((-b - sq) / (2.0 * a)),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounds_empty() {
        assert!(Path::new().bounds().is_none());
    }

    #[test]
    fn bounds_move_to_only() {
        let mut p = Path::new();
        p.move_to(5.0, 5.0);
        assert!(p.bounds().is_none());
    }

    #[test]
    fn bounds_rect_exact() {
        let mut p = Path::new();
        p.move_to(10.0, 20.0);
        p.line_to(110.0, 20.0);
        p.line_to(110.0, 220.0);
        p.line_to(10.0, 220.0);
        p.close();
        assert_eq!(
            p.bounds(),
            Some(Rect {
                min_x: 10.0,
                min_y: 20.0,
                max_x: 110.0,
                max_y: 220.0
            })
        );
    }

    #[test]
    fn bounds_cubic_bulge() {
        let mut p = Path::new();
        p.move_to(0.0, 0.0);
        p.cube_to(0.0, -1000.0, 100.0, -1000.0, 100.0, 0.0);
        let b = p.bounds().unwrap();
        assert!(b.min_y > -1000.0);
        let want = cubic_eval(0.0, -1000.0, -1000.0, 0.0, 0.5);
        assert!((b.min_y - want).abs() < 1e-9);
        assert_eq!((b.min_x, b.max_x, b.max_y), (0.0, 100.0, 0.0));
    }

    #[test]
    fn bounds_circle_from_cubics() {
        const K: f64 = 0.5522847498307936;
        const R: f64 = 100.0;
        const CX: f64 = 500.0;
        const CY: f64 = 500.0;
        let mut p = Path::new();
        p.move_to(CX + R, CY);
        p.cube_to(CX + R, CY + R * K, CX + R * K, CY + R, CX, CY + R);
        p.cube_to(CX - R * K, CY + R, CX - R, CY + R * K, CX - R, CY);
        p.cube_to(CX - R, CY - R * K, CX - R * K, CY - R, CX, CY - R);
        p.cube_to(CX + R * K, CY - R, CX + R, CY - R * K, CX + R, CY);
        p.close();
        let b = p.bounds().unwrap();
        const TOL: f64 = 1e-9;
        assert!((b.min_x - (CX - R)).abs() < TOL && (b.max_x - (CX + R)).abs() < TOL);
        assert!((b.min_y - (CY - R)).abs() < TOL && (b.max_y - (CY + R)).abs() < TOL);
    }

    #[test]
    fn transform_keeps_continuation() {
        let mut p = Path::new();
        p.move_to(0.0, 0.0);
        p.cube_to_continuation(1.0, 1.0, 2.0, 2.0, 3.0, 3.0);
        let t = p.transform(Matrix::translate(10.0, 0.0));
        assert_eq!(
            t.segments[1],
            Segment::CubeTo {
                c1: Point::new(11.0, 1.0),
                c2: Point::new(12.0, 2.0),
                to: Point::new(13.0, 3.0),
                continuation: true
            }
        );
    }
}
