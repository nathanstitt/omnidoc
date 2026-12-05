//! Minimum and maximum that propagate NaN.

/// The smaller of `a` and `b`, or NaN if either argument is NaN.
///
/// `f64::min` returns the other argument when one is NaN; this one does not
/// (Go `math.Min`).
pub fn nan_min(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else {
        a.min(b)
    }
}

/// The larger of `a` and `b`, or NaN if either argument is NaN.
///
/// `f64::max` returns the other argument when one is NaN; this one does not
/// (Go `math.Max`).
pub fn nan_max(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else {
        a.max(b)
    }
}
