//! Markers at the vertices of a shape. Port of Go `marker.go`.

use omnidoc_render::{bisector, vertices, Device, FillRule, Matrix, Path, Point, Vertex};
use omnidoc_svg::scene::{Marker, Shape};

use crate::{PaintCtx, Renderer, Warn, MAX_DRAW_CALLS};

impl Renderer {
    pub(crate) fn paint_markers(
        &self,
        dev: &mut dyn Device,
        s: &Shape,
        sm: Matrix,
        alpha: f64,
        warned: &Warn,
    ) {
        if s.marker_start.is_none() && s.marker_mid.is_none() && s.marker_end.is_none() {
            return;
        }
        let verts = vertices(&s.path);
        let Some(last) = verts.len().checked_sub(1) else {
            return;
        };
        let stroke_width = s.style.stroke_width;
        for (i, v) in verts.iter().enumerate() {
            let marker = if i == 0 {
                &s.marker_start
            } else if i == last {
                &s.marker_end
            } else {
                &s.marker_mid
            };
            let Some(marker) = marker else {
                continue;
            };
            if warned.draw_calls.get() >= MAX_DRAW_CALLS {
                self.log_draw_budget_cap_once(warned);
                return;
            }
            let angle = marker_angle(marker, v, i == 0, i == last);
            let ctx = PaintCtx {
                m: sm,
                alpha,
                warned,
            };
            self.paint_one_marker(dev, marker, v.pos, angle, stroke_width, ctx);
        }
    }

    fn paint_one_marker(
        &self,
        dev: &mut dyn Device,
        m: &Marker,
        pos: Point,
        angle: f64,
        stroke_width: f64,
        ctx: PaintCtx<'_>,
    ) {
        let PaintCtx {
            m: sm,
            alpha,
            warned,
        } = ctx;
        let scale = if m.units_stroke_width {
            stroke_width
        } else {
            1.0
        };
        if scale <= 0.0 {
            return;
        }
        // From the marker viewport to device space: the reference point at
        // the vertex, turned and scaled.
        let clip_m = Matrix::translate(-m.ref_x, -m.ref_y)
            .then(Matrix::rotate(angle))
            .then(Matrix::scale(scale, scale))
            .then(Matrix::translate(pos.x, pos.y))
            .then(sm);
        let placement = m.view_box_m.then(clip_m);
        dev.save();
        if m.clip_to_viewport {
            let mut rect = Path::new();
            rect.move_to(0.0, 0.0);
            rect.line_to(m.width, 0.0);
            rect.line_to(m.width, m.height);
            rect.line_to(0.0, m.height);
            rect.close();
            dev.push_clip(&rect.transform(clip_m), FillRule::NonZero);
        }
        self.paint_group(dev, &m.kids, placement, alpha, warned);
        dev.restore();
    }
}

/// The angle of a marker at a vertex, in radians.
fn marker_angle(m: &Marker, v: &Vertex, is_first: bool, is_last: bool) -> f64 {
    if !m.orient.auto {
        return m.orient.angle;
    }
    let dir = if is_first {
        if v.out_tangent.is_zero() {
            v.in_tangent
        } else {
            v.out_tangent
        }
    } else if is_last {
        if v.in_tangent.is_zero() {
            v.out_tangent
        } else {
            v.in_tangent
        }
    } else {
        bisector(v.in_tangent, v.out_tangent)
    };
    let mut angle = if dir.is_zero() { 0.0 } else { dir.angle() };
    if m.orient.reversed && is_first {
        angle += std::f64::consts::PI;
    }
    angle
}
