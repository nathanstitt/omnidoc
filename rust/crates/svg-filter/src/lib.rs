//! Filter primitives on float pixel buffers. Port of Go
//! `pkg/internal/svg/filter`: the SVG filter effects, which the CSS
//! `filter` property and `box-shadow` use too.
//!
//! A [`Buffer`] has straight (not premultiplied) RGBA as `f32`, in linear
//! RGB or in sRGB, for a rectangle of device pixels. A pixel outside the
//! rectangle is transparent black.
//!
//! Go accepts a nil buffer as an input. Here the caller gives an empty
//! buffer ([`Buffer::new`] with an empty rectangle) with the colour space
//! that it wants for the result.

mod blur;
mod buffer;
mod colormatrix;
mod composite;

pub use blur::{blur_alpha, gaussian_blur, MAX_BLUR_STD_DEVIATION};
pub use buffer::{srgb_to_linear8, Buffer, ColorSpace};
pub use colormatrix::{
    apply_color_matrix, hue_rotate_matrix, saturate_matrix, ColorMatrix, IDENTITY_COLOR_MATRIX,
    LUMINANCE_TO_ALPHA_MATRIX,
};
pub use composite::{
    alpha_only, blend, blend_mode_from_css, composite, crop, flood, merge, offset,
    CompositeOperator,
};

use omnidoc_render::IRect;

/// The common part of two rectangles; an empty rectangle if there is none.
pub(crate) fn intersect(a: IRect, b: IRect) -> IRect {
    let r = IRect {
        min_x: a.min_x.max(b.min_x),
        min_y: a.min_y.max(b.min_y),
        max_x: a.max_x.min(b.max_x),
        max_y: a.max_y.min(b.max_y),
    };
    if r.is_empty() {
        IRect::default()
    } else {
        r
    }
}

/// The smallest rectangle that has both rectangles. An empty rectangle
/// adds nothing (Go `image.Rectangle.Union`).
pub(crate) fn union(a: IRect, b: IRect) -> IRect {
    if a.is_empty() {
        return b;
    }
    if b.is_empty() {
        return a;
    }
    IRect {
        min_x: a.min_x.min(b.min_x),
        min_y: a.min_y.min(b.min_y),
        max_x: a.max_x.max(b.max_x),
        max_y: a.max_y.max(b.max_y),
    }
}
