//! SVG documents. Port of Go `pkg/internal/svg`, in progress.
//!
//! Ported: numbers, lengths and angles; transforms; the viewBox matrix;
//! path data with elliptical arcs; the outlines of the basic shapes.
//! Not ported yet: the document, the cascade, paint servers, text and the
//! other parts of the scene.

pub mod geom;

mod arc;
mod pathdata;
mod shapes;
