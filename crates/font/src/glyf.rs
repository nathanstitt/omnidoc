//! TrueType (`glyf`) outlines, built as the Go font library (textlayout
//! `truetype/metrics.go`, `rd_outlines.go`) builds them. `skrifa` gives the
//! same shapes with other segments: it starts a contour that begins off the
//! curve at another point, omits a zero-length closing line, and rounds the
//! points of a scaled component. Variations are not applied (Go does not set
//! variation coordinates).
//!
//! The arithmetic is `f32`, as in Go.

use skrifa::raw::tables::glyf::{Anchor, CompositeGlyphFlags, Glyf, Glyph};
use skrifa::raw::tables::hmtx::Hmtx;
use skrifa::raw::tables::loca::Loca;
use skrifa::raw::tables::vmtx::Vmtx;
use skrifa::GlyphId;

const MAX_COMPOSITE_NESTING: usize = 20;
const PHANTOM_COUNT: usize = 4;

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct ContourPoint {
    pub x: f32,
    pub y: f32,
    pub on_curve: bool,
    pub end_point: bool,
}

/// One segment in font units.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Seg {
    Move([f32; 2]),
    Line([f32; 2]),
    Quad([f32; 2], [f32; 2]),
    Cube([f32; 2], [f32; 2], [f32; 2]),
}

pub(crate) struct GlyfTables<'a> {
    pub glyf: Glyf<'a>,
    pub loca: Loca<'a>,
    pub hmtx: Option<Hmtx<'a>>,
    pub vmtx: Option<Vmtx<'a>>,
    pub num_glyphs: u32,
    pub upem: u16,
}

impl GlyfTables<'_> {
    /// Go `getBaseAdvance`: with no metrics table the advance is the em;
    /// with a table and no entry it is 0.
    fn advance(&self, gid: u32, vertical: bool) -> i16 {
        let g = GlyphId::new(gid);
        let (present, value) = if vertical {
            (
                self.vmtx.is_some(),
                self.vmtx.as_ref().and_then(|t| t.advance(g)),
            )
        } else {
            (
                self.hmtx.is_some(),
                self.hmtx.as_ref().and_then(|t| t.advance(g)),
            )
        };
        match (present, value) {
            (false, _) => self.upem as i16,
            (true, v) => v.unwrap_or(0) as i16,
        }
    }

    fn side_bearing(&self, gid: u32, vertical: bool) -> i16 {
        let g = GlyphId::new(gid);
        let v = if vertical {
            self.vmtx.as_ref().and_then(|t| t.side_bearing(g))
        } else {
            self.hmtx.as_ref().and_then(|t| t.side_bearing(g))
        };
        v.unwrap_or(0)
    }

    /// Go `getPointsForGlyph`. Appends the points of the glyph and then its
    /// four phantom points. On a nesting error it returns with nothing more
    /// appended, as Go does.
    fn points(&self, gid: u32, depth: usize, all: &mut Vec<ContourPoint>) {
        if depth > MAX_COMPOSITE_NESTING || gid >= self.num_glyphs {
            return;
        }
        // A glyph with no data, and a glyph that does not parse, has only
        // phantom points.
        let glyph = self
            .loca
            .get_glyf(GlyphId::new(gid), &self.glyf)
            .ok()
            .flatten();
        let (x_min, y_max) = match &glyph {
            Some(Glyph::Simple(g)) => (g.x_min(), g.y_max()),
            Some(Glyph::Composite(g)) => (g.x_min(), g.y_max()),
            None => (0, 0),
        };
        // In 32 bits, where the sum of two 16-bit values cannot wrap (Go
        // wraps it at 16 bits). Each value is below 2^17, so `f32` holds it.
        let h_delta = (i32::from(x_min) - i32::from(self.side_bearing(gid, false))) as f32;
        let v_orig = (i32::from(y_max) + i32::from(self.side_bearing(gid, true))) as f32;
        let h_adv = f32::from(self.advance(gid, false));
        let v_adv = f32::from(self.advance(gid, true));
        let point = |x, y| ContourPoint {
            x,
            y,
            ..Default::default()
        };
        // Left, right, top, bottom.
        let mut phantoms = [
            point(h_delta, 0.0),
            point(h_adv + h_delta, 0.0),
            point(0.0, v_orig),
            point(0.0, v_orig - v_adv),
        ];

        match glyph {
            Some(Glyph::Simple(g)) => {
                let start = all.len();
                all.extend(g.points().map(|p| ContourPoint {
                    x: f32::from(p.x),
                    y: f32::from(p.y),
                    on_curve: p.on_curve,
                    end_point: false,
                }));
                for end in g.end_pts_of_contours() {
                    if let Some(p) = all.get_mut(start + usize::from(end.get())) {
                        p.end_point = true;
                    }
                }
                all.extend(phantoms);
            }
            Some(Glyph::Composite(g)) => {
                for item in g.components() {
                    let mut comp = Vec::new();
                    self.points(item.glyph.to_u32(), depth + 1, &mut comp);
                    let Some(lc) = comp.len().checked_sub(PHANTOM_COUNT) else {
                        return;
                    };
                    if item.flags.contains(CompositeGlyphFlags::USE_MY_METRICS) {
                        phantoms.copy_from_slice(&comp[lc..]);
                    }

                    // The component transform and translation.
                    let (tx, ty) = match item.anchor {
                        Anchor::Offset { x, y } => (f32::from(x), f32::from(y)),
                        Anchor::Point { .. } => (0.0, 0.0),
                    };
                    let t = item.transform;
                    let m = [t.xx.to_f32(), t.yx.to_f32(), t.xy.to_f32(), t.yy.to_f32()];
                    if !(tx == 0.0 && ty == 0.0 && m == [1.0, 0.0, 0.0, 1.0]) {
                        let scaled_offsets = item.flags
                            & (CompositeGlyphFlags::SCALED_COMPONENT_OFFSET
                                | CompositeGlyphFlags::UNSCALED_COMPONENT_OFFSET)
                            == CompositeGlyphFlags::SCALED_COMPONENT_OFFSET;
                        for p in &mut comp {
                            if scaled_offsets {
                                (p.x, p.y) = (p.x + tx, p.y + ty);
                            }
                            (p.x, p.y) = (p.x * m[0] + p.y * m[2], p.x * m[1] + p.y * m[3]);
                            if !scaled_offsets {
                                (p.x, p.y) = (p.x + tx, p.y + ty);
                            }
                        }
                    }
                    if let Anchor::Point { base, component } = item.anchor {
                        let (p1, p2) = (usize::from(base), usize::from(component));
                        if p1 < all.len() && p2 < lc {
                            let (dx, dy) = (all[p1].x - comp[p2].x, all[p1].y - comp[p2].y);
                            for p in &mut comp {
                                (p.x, p.y) = (p.x + dx, p.y + dy);
                            }
                        }
                    }
                    all.extend_from_slice(&comp[..lc]);
                }
                all.extend(phantoms);
            }
            None => all.extend(phantoms),
        }

        if depth == 0 {
            // The rasterizer shifts the points by the left side bearing
            // phantom.
            let tx = -phantoms[0].x;
            for p in all.iter_mut() {
                p.x += tx;
            }
        }
    }

    /// The segments of a glyph, in font units. `None` if the glyph is out of
    /// range (Go: an error, so the next outline source is tried).
    pub fn segments(&self, gid: u32) -> Option<Vec<Seg>> {
        if gid >= self.num_glyphs {
            return None;
        }
        let mut points = Vec::new();
        self.points(gid, 0, &mut points);
        // Go slices the phantom points off; with fewer than four points it
        // panics, and the caller gets no outline.
        let n = points.len().checked_sub(PHANTOM_COUNT)?;
        Some(build_segments(&points[..n]))
    }
}

/// A contour point that is possibly not set.
type Pt = Option<[f32; 2]>;

fn mid(p: [f32; 2], q: [f32; 2]) -> [f32; 2] {
    [(p[0] + q[0]) / 2.0, (p[1] + q[1]) / 2.0]
}

/// Go `buildSegments`: contour points to segments. A contour starts at its
/// first on-curve point (or between its first two off-curve points), and
/// always ends with a segment to its start, also when that has no length.
fn build_segments(points: &[ContourPoint]) -> Vec<Seg> {
    let mut out = Vec::new();
    let (mut first_on, mut first_off, mut last_off): (Pt, Pt, Pt) = (None, None, None);
    // Go clears only the "valid" flags at the end of a contour, so a contour
    // with no start point (one off-curve point) closes at the start of the
    // contour before it.
    let mut start = [0.0f32; 2];
    for point in points {
        let p = [point.x, point.y];
        match (first_on, last_off) {
            (None, _) => {
                if point.on_curve {
                    first_on = Some(p);
                    out.push(Seg::Move(p));
                } else if let Some(off) = first_off {
                    let start = mid(off, p);
                    first_on = Some(start);
                    last_off = Some(p);
                    out.push(Seg::Move(start));
                } else {
                    first_off = Some(p);
                    if !point.end_point {
                        continue;
                    }
                }
            }
            (Some(_), None) => {
                if point.on_curve {
                    out.push(Seg::Line(p));
                } else {
                    last_off = Some(p);
                    if !point.end_point {
                        continue;
                    }
                }
            }
            (Some(_), Some(off)) => {
                if point.on_curve {
                    out.push(Seg::Quad(off, p));
                    last_off = None;
                } else {
                    out.push(Seg::Quad(off, mid(off, p)));
                    last_off = Some(p);
                }
            }
        }

        if point.end_point {
            start = first_on.unwrap_or(start);
            match (first_off, last_off) {
                (None, None) => out.push(Seg::Line(start)),
                (None, Some(last)) => out.push(Seg::Quad(last, start)),
                (Some(first), None) => out.push(Seg::Quad(first, start)),
                (Some(first), Some(last)) => {
                    out.push(Seg::Quad(last, mid(last, first)));
                    out.push(Seg::Quad(first, start));
                }
            }
            (first_on, first_off, last_off) = (None, None, None);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pt(x: f32, y: f32, on_curve: bool, end_point: bool) -> ContourPoint {
        ContourPoint {
            x,
            y,
            on_curve,
            end_point,
        }
    }

    #[test]
    fn closed_contour_gets_a_zero_length_line() {
        let segs = build_segments(&[
            pt(0.0, 0.0, true, false),
            pt(4.0, 0.0, true, false),
            pt(0.0, 0.0, true, true),
        ]);
        assert_eq!(
            segs,
            [
                Seg::Move([0.0, 0.0]),
                Seg::Line([4.0, 0.0]),
                Seg::Line([0.0, 0.0]),
                Seg::Line([0.0, 0.0])
            ]
        );
    }

    #[test]
    fn contour_that_starts_off_the_curve() {
        // off, on, off(end): starts at the on-curve point.
        let segs = build_segments(&[
            pt(0.0, 2.0, false, false),
            pt(2.0, 0.0, true, false),
            pt(4.0, 2.0, false, true),
        ]);
        assert_eq!(
            segs,
            [
                Seg::Move([2.0, 0.0]),
                Seg::Quad([4.0, 2.0], [2.0, 2.0]),
                Seg::Quad([0.0, 2.0], [2.0, 0.0]),
            ]
        );
        // All off the curve: starts between the first two.
        let segs = build_segments(&[
            pt(0.0, 0.0, false, false),
            pt(4.0, 0.0, false, false),
            pt(2.0, 4.0, false, true),
        ]);
        assert_eq!(segs[0], Seg::Move([2.0, 0.0]));
        assert_eq!(segs.len(), 4);
    }
}
