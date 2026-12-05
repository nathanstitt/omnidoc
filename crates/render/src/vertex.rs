//! The vertices of a path with their tangents, for SVG markers. Port of Go
//! `render/vertex.go`.

use crate::path::{Path, Point, Segment};

/// A direction. The length has no meaning.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Vector {
    pub x: f64,
    pub y: f64,
}

impl Vector {
    pub fn is_zero(self) -> bool {
        self.x == 0.0 && self.y == 0.0
    }

    /// The angle from the x axis, in radians.
    pub fn angle(self) -> f64 {
        libm::atan2(self.y, self.x)
    }

    /// The unit vector; `None` for a vector with no length.
    fn normalize(self) -> Option<Vector> {
        let l = libm::hypot(self.x, self.y);
        (l >= 1e-9).then(|| Vector {
            x: self.x / l,
            y: self.y / l,
        })
    }
}

fn sub(a: Point, b: Point) -> Vector {
    Vector {
        x: a.x - b.x,
        y: a.y - b.y,
    }
}

/// A vertex of a path: where a marker can be.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Vertex {
    pub pos: Point,
    /// The direction of the path where it comes to the vertex; zero at the
    /// start of an open subpath.
    pub in_tangent: Vector,
    /// The direction of the path where it goes from the vertex; zero at the
    /// end of an open subpath.
    pub out_tangent: Vector,
    pub is_subpath_start: bool,
}

/// The direction of a marker at a vertex between two segments: the
/// bisector of the two tangents. For opposite tangents it is the normal of
/// the incoming one, on the side of the turn.
pub fn bisector(incoming: Vector, outgoing: Vector) -> Vector {
    let (in_u, out_u) = match (incoming.normalize(), outgoing.normalize()) {
        (None, None) => return Vector::default(),
        (None, Some(out_u)) => return out_u,
        (Some(in_u), None) => return in_u,
        (Some(in_u), Some(out_u)) => (in_u, out_u),
    };
    let sum = Vector {
        x: in_u.x + out_u.x,
        y: in_u.y + out_u.y,
    };
    if sum.normalize().is_some() {
        return sum;
    }
    let perp = Vector {
        x: -in_u.y,
        y: in_u.x,
    };
    if perp.x * outgoing.x + perp.y * outgoing.y < 0.0 {
        return Vector {
            x: in_u.y,
            y: -in_u.x,
        };
    }
    perp
}

/// The tangent of a cubic at its start: to the first control point that is
/// not at the start.
fn cubic_out_tangent(cur: Point, c1: Point, c2: Point, to: Point) -> Vector {
    [c1, c2]
        .into_iter()
        .map(|p| sub(p, cur))
        .find(|v| !v.is_zero())
        .unwrap_or(sub(to, cur))
}

/// The tangent of a cubic at its end.
fn cubic_in_tangent(cur: Point, c1: Point, c2: Point, to: Point) -> Vector {
    [c2, c1]
        .into_iter()
        .map(|p| sub(to, p))
        .find(|v| !v.is_zero())
        .unwrap_or(sub(to, cur))
}

/// The vertices of a path. The cubics of one arc (the first of them has
/// `continuation`) give no vertex between them. A `Close` that draws a
/// line gives a vertex at the start point again.
pub fn vertices(p: &Path) -> Vec<Vertex> {
    let mut verts: Vec<Vertex> = Vec::new();
    let mut subpath_start: Option<usize> = None;
    let mut cur = Point::default();
    // In the cubics of one arc, after the first.
    let mut in_run = false;

    /// Ends a run of continuation cubics that has no last cubic.
    fn end_run(verts: &mut Vec<Vertex>, cur: Point, in_run: &mut bool) {
        if *in_run {
            verts.push(Vertex {
                pos: cur,
                ..Default::default()
            });
            *in_run = false;
        }
    }
    /// The index of the vertex at the current point. A segment with no
    /// `MoveTo` before it starts a subpath.
    fn start_index(
        verts: &mut Vec<Vertex>,
        subpath_start: &mut Option<usize>,
        cur: Point,
    ) -> usize {
        if subpath_start.is_none() {
            verts.push(Vertex {
                pos: cur,
                is_subpath_start: true,
                ..Default::default()
            });
            *subpath_start = Some(verts.len() - 1);
        }
        verts.len() - 1
    }

    for s in &p.segments {
        match *s {
            Segment::MoveTo(to) => {
                verts.push(Vertex {
                    pos: to,
                    is_subpath_start: true,
                    ..Default::default()
                });
                subpath_start = Some(verts.len() - 1);
                cur = to;
                in_run = false;
            }
            Segment::LineTo(to) => {
                end_run(&mut verts, cur, &mut in_run);
                let start = start_index(&mut verts, &mut subpath_start, cur);
                let dir = sub(to, cur);
                verts[start].out_tangent = dir;
                verts.push(Vertex {
                    pos: to,
                    in_tangent: dir,
                    ..Default::default()
                });
                cur = to;
            }
            Segment::CubeTo {
                c1,
                c2,
                to,
                continuation,
            } => {
                if !in_run {
                    let start = start_index(&mut verts, &mut subpath_start, cur);
                    verts[start].out_tangent = cubic_out_tangent(cur, c1, c2, to);
                }
                if continuation {
                    in_run = true;
                } else {
                    verts.push(Vertex {
                        pos: to,
                        in_tangent: cubic_in_tangent(cur, c1, c2, to),
                        ..Default::default()
                    });
                    in_run = false;
                }
                cur = to;
            }
            Segment::Close => {
                end_run(&mut verts, cur, &mut in_run);
                let Some(start_idx) = subpath_start.filter(|_| !verts.is_empty()) else {
                    continue;
                };
                let start = verts[start_idx];
                let dir = sub(start.pos, cur);
                cur = start.pos;
                // The current point is at the start: the close draws no
                // line.
                if dir.is_zero() {
                    continue;
                }
                let prev = verts.len() - 1;
                verts[prev].out_tangent = dir;
                verts.push(Vertex {
                    pos: start.pos,
                    in_tangent: dir,
                    out_tangent: start.out_tangent,
                    is_subpath_start: false,
                });
                verts[start_idx].in_tangent = dir;
            }
        }
    }
    verts
}
