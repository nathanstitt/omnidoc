/// A 2-D affine transform in the six-element PDF form `[a b c d e f]`:
///
/// ```text
/// | a b 0 |
/// | c d 0 |
/// | e f 1 |
/// ```
///
/// A point `(x, y)` maps to `(a*x + c*y + e, b*x + d*y + f)`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Matrix {
    pub a: f64,
    pub b: f64,
    pub c: f64,
    pub d: f64,
    pub e: f64,
    pub f: f64,
}

impl Default for Matrix {
    /// The identity. (Go's zero `Matrix` is all zeros; no caller uses it as a
    /// transform, so the identity is the default here.)
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Matrix {
    pub const IDENTITY: Matrix = Matrix {
        a: 1.0,
        b: 0.0,
        c: 0.0,
        d: 1.0,
        e: 0.0,
        f: 0.0,
    };

    pub const fn translate(tx: f64, ty: f64) -> Matrix {
        Matrix {
            a: 1.0,
            b: 0.0,
            c: 0.0,
            d: 1.0,
            e: tx,
            f: ty,
        }
    }

    pub const fn scale(sx: f64, sy: f64) -> Matrix {
        Matrix {
            a: sx,
            b: 0.0,
            c: 0.0,
            d: sy,
            e: 0.0,
            f: 0.0,
        }
    }

    /// Rotation by `theta` radians. In the Y-down device space a positive
    /// `theta` rotates clockwise (as SVG/CSS `rotate()`).
    pub fn rotate(theta: f64) -> Matrix {
        let (s, c) = theta.sin_cos();
        Matrix {
            a: c,
            b: s,
            c: -s,
            d: c,
            e: 0.0,
            f: 0.0,
        }
    }

    /// Shear: `tan_x` shears X by Y (`skewX`), `tan_y` shears Y by X (`skewY`).
    pub const fn skew(tan_x: f64, tan_y: f64) -> Matrix {
        Matrix {
            a: 1.0,
            b: tan_y,
            c: tan_x,
            d: 1.0,
            e: 0.0,
            f: 0.0,
        }
    }

    /// Returns `self * n`: the transform that applies `self` first, then `n`.
    /// The PDF `cm` order is `new_ctm = cm.then(ctm)`.
    #[must_use]
    pub fn then(self, n: Matrix) -> Matrix {
        let m = self;
        Matrix {
            a: m.a * n.a + m.b * n.c,
            b: m.a * n.b + m.b * n.d,
            c: m.c * n.a + m.d * n.c,
            d: m.c * n.b + m.d * n.d,
            e: m.e * n.a + m.f * n.c + n.e,
            f: m.e * n.b + m.f * n.d + n.f,
        }
    }

    pub fn apply(self, x: f64, y: f64) -> (f64, f64) {
        (
            self.a * x + self.c * y + self.e,
            self.b * x + self.d * y + self.f,
        )
    }

    /// Transforms a vector (no translation).
    pub fn apply_vector(self, x: f64, y: f64) -> (f64, f64) {
        (self.a * x + self.c * y, self.b * x + self.d * y)
    }

    /// Approximate uniform scale: the square root of the absolute determinant.
    pub fn scale_factor(self) -> f64 {
        (self.a * self.d - self.b * self.c).abs().sqrt()
    }

    /// The inverse, or `None` if the matrix is singular.
    pub fn invert(self) -> Option<Matrix> {
        let det = self.a * self.d - self.b * self.c;
        if det == 0.0 {
            return None;
        }
        let inv = 1.0 / det;
        let a = self.d * inv;
        let b = -self.b * inv;
        let c = -self.c * inv;
        let d = self.a * inv;
        let e = -(self.e * a + self.f * c);
        let f = -(self.e * b + self.f * d);
        Some(Matrix { a, b, c, d, e, f })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::PI;

    fn approx(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    #[test]
    fn identity_apply() {
        let (x, y) = Matrix::IDENTITY.apply(3.0, 4.0);
        assert!(approx(x, 3.0) && approx(y, 4.0));
    }

    #[test]
    fn translate_apply() {
        let (x, y) = Matrix::translate(10.0, 20.0).apply(1.0, 2.0);
        assert!(approx(x, 11.0) && approx(y, 22.0));
    }

    #[test]
    fn mul_order() {
        let m = Matrix::scale(2.0, 2.0).then(Matrix::translate(5.0, 0.0));
        let (x, y) = m.apply(1.0, 1.0);
        assert!(approx(x, 7.0) && approx(y, 2.0), "({x},{y})");
    }

    #[test]
    fn apply_vector_ignores_translation() {
        let m = Matrix::translate(100.0, 100.0).then(Matrix::scale(2.0, 3.0));
        let (dx, dy) = m.apply_vector(1.0, 1.0);
        assert!(approx(dx, 2.0) && approx(dy, 3.0));
    }

    #[test]
    fn scale_factor() {
        assert!(approx(Matrix::scale(2.0, 8.0).scale_factor(), 4.0));
    }

    #[test]
    fn rotate_skew() {
        let (x, y) = Matrix::rotate(PI / 2.0).apply(1.0, 0.0);
        assert!(x.abs() < 1e-12 && (y - 1.0).abs() < 1e-12);
        let (x, y) = Matrix::skew((PI / 4.0).tan(), 0.0).apply(0.0, 1.0);
        assert!((x - 1.0).abs() < 1e-12 && (y - 1.0).abs() < 1e-12);
        let (x, y) = Matrix::skew(0.0, (PI / 4.0).tan()).apply(1.0, 0.0);
        assert!((x - 1.0).abs() < 1e-12 && (y - 1.0).abs() < 1e-12);
    }

    #[test]
    fn invert_round_trips() {
        let m = Matrix::translate(10.0, -5.0)
            .then(Matrix::scale(2.0, 3.0))
            .then(Matrix::rotate(0.7));
        let inv = m.invert().expect("invertible");
        let (x, y) = m.apply(3.0, 4.0);
        let (bx, by) = inv.apply(x, y);
        assert!(approx(bx, 3.0) && approx(by, 4.0));
    }

    #[test]
    fn invert_singular_is_none() {
        assert!(Matrix::scale(0.0, 1.0).invert().is_none());
    }
}
