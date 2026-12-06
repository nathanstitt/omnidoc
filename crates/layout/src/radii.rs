//! Rounded corners. Port of Go `borderradius.go`.

use omnidoc_render::Path;

/// The radii (horizontal, vertical) of the four corners of a box, in
/// points.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct CornerRadii {
    pub tl: [f64; 2],
    pub tr: [f64; 2],
    pub br: [f64; 2],
    pub bl: [f64; 2],
}

/// The control point distance of a quarter circle: 4/3 (√2 − 1).
const KAPPA: f64 = 0.5522847498307935;

impl CornerRadii {
    fn map(self, f: impl Fn([f64; 2]) -> [f64; 2]) -> CornerRadii {
        CornerRadii {
            tl: f(self.tl),
            tr: f(self.tr),
            br: f(self.br),
            bl: f(self.bl),
        }
    }

    /// Reports whether each corner is square: a corner is round only if
    /// its two radii are above 0.
    pub fn is_zero(&self) -> bool {
        [self.tl, self.tr, self.br, self.bl]
            .iter()
            .all(|c| !(c[0] > 0.0 && c[1] > 0.0))
    }

    /// The radii for a box of the given size: if the radii of a side are
    /// longer than the side, all the radii are scaled down by one factor
    /// (CSS Backgrounds 3 §5.5).
    pub fn correct(self, w: f64, h: f64) -> CornerRadii {
        if w <= 0.0 || h <= 0.0 {
            return CornerRadii::default();
        }
        let mut f = 1.0f64;
        for (side, a, b) in [
            (w, self.tl[0], self.tr[0]),
            (w, self.bl[0], self.br[0]),
            (h, self.tl[1], self.bl[1]),
            (h, self.tr[1], self.br[1]),
        ] {
            let sum = a + b;
            if sum > 0.0 && side / sum < f {
                f = side / sum;
            }
        }
        if f >= 1.0 {
            return self;
        }
        self.map(|c| [c[0] * f, c[1] * f])
    }

    /// The radii of the outline that is inside this one by the given
    /// widths: the padding edge of a border box. A radius is not below 0.
    pub fn inset(self, top: f64, right: f64, bottom: f64, left: f64) -> CornerRadii {
        let sub = |v: f64, by: f64| (v - by).max(0.0);
        CornerRadii {
            tl: [sub(self.tl[0], left), sub(self.tl[1], top)],
            tr: [sub(self.tr[0], right), sub(self.tr[1], top)],
            br: [sub(self.br[0], right), sub(self.br[1], bottom)],
            bl: [sub(self.bl[0], left), sub(self.bl[1], bottom)],
        }
    }

    /// The radii of a shadow shape that is larger than its box by `spread`
    /// on each side (smaller for a negative spread), CSS Backgrounds 3
    /// §7.1.1: each radius grows by the spread; a radius `r` below the
    /// spread `s` grows by `s × (1 + (r/s − 1)³)`, so a square corner stays
    /// square. A radius is not below 0.
    pub fn spread(self, spread: f64) -> CornerRadii {
        self.map(|c| {
            c.map(|r| {
                if spread < 0.0 || r >= spread {
                    (r + spread).max(0.0)
                } else {
                    r + spread * (1.0 + (r / spread - 1.0).powi(3))
                }
            })
        })
    }
}

/// Appends a rectangle with rounded corners to a path as one closed
/// contour, clockwise in y-down space from the top-left corner. Each point
/// goes through `pt` (a transform to the space of the path). The radii
/// must be corrected for the box already; each is limited to the box.
pub fn append_rounded_rect(
    p: &mut Path,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    r: CornerRadii,
    pt: impl Fn(f64, f64) -> (f64, f64),
) {
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    let (x1, y1) = (x + w, y + h);
    let r = r.map(|c| [c[0].min(w).max(0.0), c[1].min(h).max(0.0)]);
    let (tl, tr, br, bl) = (r.tl, r.tr, r.br, r.bl);
    let line_to = |p: &mut Path, px: f64, py: f64| {
        let (px, py) = pt(px, py);
        p.line_to(px, py);
    };
    // A quarter ellipse from (sx, sy) to (ex, ey) around the corner
    // (cx, cy) of the box.
    let corner = |p: &mut Path,
                  round: [f64; 2],
                  (sx, sy): (f64, f64),
                  (ex, ey): (f64, f64),
                  (cx, cy): (f64, f64)| {
        if round[0] > 0.0 && round[1] > 0.0 {
            let a = pt(sx + (cx - sx) * KAPPA, sy + (cy - sy) * KAPPA);
            let b = pt(ex + (cx - ex) * KAPPA, ey + (cy - ey) * KAPPA);
            let d = pt(ex, ey);
            p.cube_to(a.0, a.1, b.0, b.1, d.0, d.1);
        }
    };
    let start = pt(x, y + tl[1]);
    p.move_to(start.0, start.1);
    corner(p, tl, (x, y + tl[1]), (x + tl[0], y), (x, y));
    line_to(p, x1 - tr[0], y);
    corner(p, tr, (x1 - tr[0], y), (x1, y + tr[1]), (x1, y));
    line_to(p, x1, y1 - br[1]);
    corner(p, br, (x1, y1 - br[1]), (x1 - br[0], y1), (x1, y1));
    line_to(p, x + bl[0], y1);
    corner(p, bl, (x + bl[0], y1), (x, y1 - bl[1]), (x, y1));
    p.close();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(r: f64) -> CornerRadii {
        CornerRadii {
            tl: [r, r],
            tr: [r, r],
            br: [r, r],
            bl: [r, r],
        }
    }

    // CSS Backgrounds 3 §7.1.1: a radius grows by the spread; a radius below
    // the spread grows less; a negative spread shrinks it to 0 at least.
    #[test]
    fn spread_radii() {
        assert_eq!(all(20.0).spread(5.0), all(25.0));
        assert_eq!(all(0.0).spread(5.0), all(0.0));
        assert_eq!(all(5.0).spread(10.0), all(5.0 + 10.0 * (1.0 - 0.125)));
        assert_eq!(all(20.0).spread(-25.0), all(0.0));
    }

    // Go TestCornerRadii*.
    #[test]
    fn correct_and_inset() {
        assert!(CornerRadii::default().is_zero() && !all(1.0).is_zero());
        assert!(CornerRadii {
            tl: [5.0, 0.0],
            ..Default::default()
        }
        .is_zero());
        assert_eq!(all(10.0).correct(100.0, 100.0), all(10.0));
        // 80 + 80 on a side of 100: the factor is 100 / 160.
        assert_eq!(all(80.0).correct(100.0, 200.0), all(50.0));
        assert_eq!(all(10.0).correct(0.0, 5.0), CornerRadii::default());
        let inner = all(10.0).inset(2.0, 4.0, 12.0, 0.0);
        assert_eq!(
            (inner.tl, inner.tr, inner.br, inner.bl),
            ([10.0, 8.0], [6.0, 8.0], [6.0, 0.0], [10.0, 0.0])
        );
    }

    // Go TestAppendRoundedRect*.
    #[test]
    fn rounded_rect() {
        let mut p = Path::new();
        append_rounded_rect(
            &mut p,
            0.0,
            0.0,
            10.0,
            10.0,
            CornerRadii::default(),
            |x, y| (x, y),
        );
        // Move, three lines, close; the last corner has no line.
        assert_eq!(p.segments.len(), 5);
        let mut p = Path::new();
        append_rounded_rect(&mut p, 0.0, 0.0, 10.0, 10.0, all(2.0), |x, y| (x, y));
        assert_eq!(p.segments.len(), 9);
        let b = p.bounds().unwrap();
        assert_eq!((b.min_x, b.min_y, b.max_x, b.max_y), (0.0, 0.0, 10.0, 10.0));
        let mut p = Path::new();
        append_rounded_rect(&mut p, 0.0, 0.0, 0.0, 10.0, all(2.0), |x, y| (x, y));
        assert!(p.segments.is_empty());
    }
}
