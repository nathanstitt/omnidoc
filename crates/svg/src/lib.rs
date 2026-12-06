//! SVG documents.
//!
//! - `geom`: numbers, lengths, angles, transforms, the viewBox matrix; path
//!   data and the outlines of the basic shapes.
//! - `doc`, `index`: the element tree, the id tables, the stylesheets.
//! - `cascade`, `style`: the cascade and the computed style.
//! - `scene`: the scene (groups, shapes, text, paint servers, clip paths,
//!   masks, markers, filters).
//!
//! `omnidoc-svg-draw` draws a scene on a `Device`.

pub mod cascade;
pub mod doc;
pub mod geom;
mod index;
pub mod scene;
pub mod style;

pub use index::ImportSheets;

mod arc;
mod pathdata;
mod shapes;

/// Logs a construct that is skipped or not supported.
fn warn(message: &str) {
    tracing::warn!("{message}");
}
