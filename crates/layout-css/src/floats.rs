//! Floats of one block formatting context.

use crate::boxtree::FloatKind;
use crate::fragment::FragId;

/// The margin box of a float, in the coordinates of the context.
#[derive(Debug, Clone, Copy)]
pub(crate) struct FloatBox {
    pub side: FloatKind,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub frag: Option<FragId>,
}

impl FloatBox {
    fn overlaps(&self, y: f64, h: f64) -> bool {
        y < self.y + self.h && y + h > self.y
    }

    fn bottom(&self) -> f64 {
        self.y + self.h
    }
}

#[derive(Debug, Default)]
pub(crate) struct FloatContext {
    pub cb_left: f64,
    pub cb_right: f64,
    pub floats: Vec<FloatBox>,
}

impl FloatContext {
    pub(crate) fn new(cb_left: f64, cb_right: f64) -> FloatContext {
        FloatContext {
            cb_left,
            cb_right,
            floats: Vec::new(),
        }
    }

    /// The left limit of a line box at `y` with height `h`.
    pub(crate) fn left_edge(&self, y: f64, h: f64) -> f64 {
        let lefts = self
            .floats
            .iter()
            .filter(|f| f.side == FloatKind::Left && f.overlaps(y, h));
        lefts.fold(self.cb_left, |edge, f| edge.max(f.x + f.w))
    }

    pub(crate) fn right_edge(&self, y: f64, h: f64) -> f64 {
        let rights = self
            .floats
            .iter()
            .filter(|f| f.side == FloatKind::Right && f.overlaps(y, h));
        rights.fold(self.cb_right, |edge, f| edge.min(f.x))
    }

    /// Places a float of margin-box size `w`×`h` at `y` or below, between
    /// the limits of its containing block.
    pub(crate) fn place(
        &mut self,
        side: FloatKind,
        w: f64,
        h: f64,
        mut y: f64,
        cb_left: f64,
        cb_right: f64,
    ) -> FloatBox {
        let band_w = self.cb_right - self.cb_left;
        loop {
            let left = self.left_edge(y, h).max(cb_left);
            let right = self.right_edge(y, h).min(cb_right);
            let next = self.next_drop_y(y, h);
            if w > band_w || right - left >= w || next <= y {
                let x = if side == FloatKind::Right {
                    right - w
                } else {
                    left
                };
                let fb = FloatBox {
                    side,
                    x,
                    y,
                    w,
                    h,
                    frag: None,
                };
                self.floats.push(fb);
                return fb;
            }
            y = next;
        }
    }

    /// The lowest bottom of the floats at the band that is below `y`; `y`
    /// if there is none.
    pub(crate) fn next_drop_y(&self, y: f64, h: f64) -> f64 {
        let bottoms = self
            .floats
            .iter()
            .filter(|f| f.overlaps(y, h))
            .map(FloatBox::bottom)
            .filter(|b| *b > y);
        bottoms
            .fold(None, |best: Option<f64>, b| {
                Some(best.map_or(b, |x| x.min(b)))
            })
            .unwrap_or(y)
    }

    pub(crate) fn clear_y(&self, clear: &str, y: f64) -> f64 {
        let cleared = self.floats.iter().filter(|f| match clear {
            "both" => true,
            "left" => f.side == FloatKind::Left,
            "right" => f.side == FloatKind::Right,
            _ => false,
        });
        cleared.fold(y, |out, f| out.max(f.bottom()))
    }

    pub(crate) fn max_bottom(&self) -> f64 {
        self.floats.iter().fold(0.0, |out, f| out.max(f.bottom()))
    }

    pub(crate) fn fragments(&self) -> Vec<FragId> {
        self.floats.iter().filter_map(|f| f.frag).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn place_and_clear() {
        let mut fc = FloatContext::new(0.0, 100.0);
        let a = fc.place(FloatKind::Left, 60.0, 20.0, 0.0, 0.0, 100.0);
        assert_eq!((a.x, a.y), (0.0, 0.0));
        // The second float does not fit beside the first; it drops.
        let b = fc.place(FloatKind::Left, 60.0, 10.0, 0.0, 0.0, 100.0);
        assert_eq!((b.x, b.y), (0.0, 20.0));
        let c = fc.place(FloatKind::Right, 30.0, 10.0, 0.0, 0.0, 100.0);
        assert_eq!((c.x, c.y), (70.0, 0.0));
        assert_eq!(
            (fc.left_edge(5.0, 1.0), fc.right_edge(5.0, 1.0)),
            (60.0, 70.0)
        );
        assert_eq!(fc.clear_y("left", 0.0), 30.0);
        assert_eq!(fc.clear_y("right", 0.0), 10.0);
        assert_eq!(fc.clear_y("none", 3.0), 3.0);
        assert_eq!(fc.max_bottom(), 30.0);
    }
}
