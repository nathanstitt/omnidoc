//! Outlines that are made, not read from a font: list-marker bullets and the
//! `.notdef` box. Port of Go `bullet.go` and the box of `notdef.go`.
//! Coordinates are in em, y up, baseline at 0.

use omnidoc_render::Path;

const BULLET_DIAMETER: f64 = 0.35;
/// The vertical centre: about the middle of the x-height.
const BULLET_CENTER_Y: f64 = 0.30;
pub(crate) const BULLET_ADVANCE_EM: f64 = 0.55;
/// The wall of the hollow circle.
const BULLET_RING_INSET: f64 = 0.07;
/// The cubic Bézier constant of a quarter circle: 4/3 (√2 − 1).
const KAPPA: f64 = 0.5522847498307936;

/// The outline of a list-marker bullet, for a font with no glyph for it:
/// disc `•` `●`, circle `◦` `○`, square `▪` `◾` `■`. `None` for each other
/// character.
pub(crate) fn synthetic_bullet(r: u32) -> Option<Path> {
    let radius = BULLET_DIAMETER / 2.0;
    match r {
        0x2022 | 0x25CF => Some(circle_path(radius, BULLET_CENTER_Y, radius, 0.0)),
        0x25E6 | 0x25CB => Some(circle_path(
            radius,
            BULLET_CENTER_Y,
            radius,
            radius - BULLET_RING_INSET,
        )),
        0x25AA | 0x25FE | 0x25A0 => {
            // A little smaller than the disc, so that its weight is equal.
            let side = BULLET_DIAMETER * 0.9;
            let (y0, y1) = (BULLET_CENTER_Y - side / 2.0, BULLET_CENTER_Y + side / 2.0);
            let mut p = Path::new();
            p.move_to(0.0, y0);
            p.line_to(side, y0);
            p.line_to(side, y1);
            p.line_to(0.0, y1);
            p.close();
            Some(p)
        }
        _ => None,
    }
}

/// A circle with its centre at (cx, cy): a disc if `inner_r` is 0 or less; a
/// ring if not (the inner circle has the opposite winding, so the nonzero
/// fill removes it).
pub fn circle_path(cx: f64, cy: f64, outer_r: f64, inner_r: f64) -> Path {
    let mut p = Path::new();
    add_circle(&mut p, cx, cy, outer_r, false);
    if inner_r > 0.0 && inner_r < outer_r {
        add_circle(&mut p, cx, cy, inner_r, true);
    }
    p
}

/// Four quarter arcs from the right point; clockwise if `cw`.
fn add_circle(p: &mut Path, cx: f64, cy: f64, r: f64, cw: bool) {
    let k = r * KAPPA;
    // The sign of the first vertical step: down for clockwise (y is up).
    let s = if cw { -1.0 } else { 1.0 };
    p.move_to(cx + r, cy);
    p.cube_to(cx + r, cy + s * k, cx + k, cy + s * r, cx, cy + s * r);
    p.cube_to(cx - k, cy + s * r, cx - r, cy + s * k, cx - r, cy);
    p.cube_to(cx - r, cy - s * k, cx - k, cy - s * r, cx, cy - s * r);
    p.cube_to(cx + k, cy - s * r, cx + r, cy - s * k, cx + r, cy);
    p.close();
}

pub(crate) const NOTDEF_ADVANCE_EM: f64 = 0.55;
const NOTDEF_SIDE_BEARING: f64 = 0.06;
const NOTDEF_TOP_EM: f64 = 0.70;
const NOTDEF_STROKE_EM: f64 = 0.05;

/// The hollow box for a character with no glyph, for a font whose own
/// `.notdef` is blank: an outer rectangle on the baseline and an inner one
/// with the opposite winding.
pub(crate) fn notdef_box_path() -> Path {
    let (x0, y0) = (NOTDEF_SIDE_BEARING, 0.0);
    let (x1, y1) = (NOTDEF_ADVANCE_EM - NOTDEF_SIDE_BEARING, NOTDEF_TOP_EM);
    let mut p = Path::new();
    p.move_to(x0, y0);
    p.line_to(x1, y0);
    p.line_to(x1, y1);
    p.line_to(x0, y1);
    p.close();
    let (ix0, iy0) = (x0 + NOTDEF_STROKE_EM, y0 + NOTDEF_STROKE_EM);
    let (ix1, iy1) = (x1 - NOTDEF_STROKE_EM, y1 - NOTDEF_STROKE_EM);
    if ix1 > ix0 && iy1 > iy0 {
        p.move_to(ix0, iy0);
        p.line_to(ix0, iy1);
        p.line_to(ix1, iy1);
        p.line_to(ix1, iy0);
        p.close();
    }
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    // Go TestSyntheticBullet*: three shapes, and no shape for other text.
    #[test]
    fn bullets() {
        assert_eq!(synthetic_bullet(0x2022).unwrap().segments.len(), 6);
        assert_eq!(synthetic_bullet(0x25E6).unwrap().segments.len(), 12);
        assert_eq!(synthetic_bullet(0x25AA).unwrap().segments.len(), 5);
        assert!(synthetic_bullet(0x41).is_none());
        let b = synthetic_bullet(0x25CF).unwrap().bounds().unwrap();
        assert!((b.max_x - b.min_x - BULLET_DIAMETER).abs() < 1e-12);
    }

    // Go TestNotdefBoxIsHollowAndOnTheBaseline.
    #[test]
    fn notdef_box() {
        let p = notdef_box_path();
        assert_eq!(p.segments.len(), 10);
        let b = p.bounds().unwrap();
        assert_eq!((b.min_y, b.max_y), (0.0, NOTDEF_TOP_EM));
        assert!(b.max_x < NOTDEF_ADVANCE_EM);
    }
}
