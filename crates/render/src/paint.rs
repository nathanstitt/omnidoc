use crate::{BlendMode, Rgba8};

/// How the interior of a path is found.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub enum FillRule {
    /// Nonzero winding (PDF `f`).
    #[default]
    NonZero,
    /// Even-odd (PDF `f*`).
    EvenOdd,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub enum LineCap {
    #[default]
    Butt,
    Round,
    Square,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub enum LineJoin {
    #[default]
    Miter,
    Round,
    Bevel,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct FillPaint {
    pub color: Rgba8,
    pub rule: FillRule,
    pub blend: BlendMode,
}

/// How to stroke a path. `width`, `dash_array` and `dash_phase` are in device
/// space.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct StrokePaint {
    pub color: Rgba8,
    pub width: f64,
    pub cap: LineCap,
    pub join: LineJoin,
    pub miter_limit: f64,
    pub dash_array: Vec<f64>,
    pub dash_phase: f64,
    pub blend: BlendMode,
}
