//! SVG documents. Port of Go `pkg/internal/svg`, in progress.
//!
//! Ported: numbers, lengths and angles; transforms; the viewBox matrix;
//! path data with elliptical arcs; the outlines of the basic shapes; the
//! element tree, the id tables and the author stylesheets; the cascade and
//! the computed style.
//! Not ported yet: paint servers, text and the
//! other parts of the scene.

pub mod cascade;
pub mod doc;
pub mod geom;
pub mod index;
pub mod style;

mod arc;
mod pathdata;
mod shapes;
