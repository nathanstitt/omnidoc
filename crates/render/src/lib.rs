//! Device-independent graphics layer: the [`Device`] trait that every frontend
//! paints through, and the geometry types (paths, matrices, paint) shared by
//! the frontends and the backends.

mod blend;
mod color;
mod device;
mod matrix;
mod nan;
mod paint;
mod path;
mod trace;
mod vertex;

pub use blend::BlendMode;
pub use color::{clamp8, cmyk_to_rgba, gray_to_rgba, rgb_to_rgba, Rgba8};
pub use device::{
    AlphaKind, AlphaMask, Device, GlyphFace, GlyphImage, GlyphImageKey, GlyphRef, GroupMask, IRect,
    MaskPath, Pixmap, Shader, ShadingDesc, ShadingKind, ShadingStop, SpreadMode,
};
pub use matrix::Matrix;
pub use nan::{nan_max, nan_min};
pub use paint::{FillPaint, FillRule, LineCap, LineJoin, StrokePaint};
pub use path::{Path, Point, Rect, Segment};
pub use trace::{ErrorChain, TraceContext};
pub use vertex::{bisector, vertices, Vector, Vertex};
