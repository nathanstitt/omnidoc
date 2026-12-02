//! SVG documents. Port of Go `pkg/internal/svg`.
//!
//! - `geom`: numbers, lengths, angles, transforms, the viewBox matrix; path
//!   data and the outlines of the basic shapes.
//! - `doc`, `index`: the element tree, the id tables, the stylesheets.
//! - `cascade`, `style`: the cascade and the computed style.
//! - `scene`: the scene (groups, shapes, text, paint servers, clip paths,
//!   masks, markers, filters).
//!
//! Not ported yet: the draw of a scene to a `Device` (Go `svg/draw`).

pub mod cascade;
pub mod doc;
pub mod geom;
pub mod index;
pub mod scene;
pub mod style;

mod arc;
mod pathdata;
mod shapes;
