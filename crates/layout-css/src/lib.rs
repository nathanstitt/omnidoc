//! The CSS layout engine.
//!
//! It has: the box tree and box generation ([`build`]); the layout of
//! block, inline, flex, grid and table formatting contexts, floats, positioning, replaced
//! elements, form controls, backgrounds, shadows and filters, as one page
//! ([`Engine`]); the paint order of the fragments ([`Frags`]).
//!
//! Pagination ([`Engine::layout_paged`], [`Engine::layout_paged_doc`]) with
//! page margin boxes and footnotes at the foot of the page.
//!
//! SVG content (an inline `<svg>`, an `<img>` of an SVG document, an SVG
//! background) is parsed by `omnidoc-svg` and drawn by `omnidoc-svg-draw`.

mod anon;
mod background;
mod boxtree;
mod build;
mod control;
mod counters;
mod decode_errors;
mod engine;
mod fixup;
mod flex;
mod floats;
mod footnotes;
mod fragment;
mod geom;
mod grid;
mod images;
mod inline_layout;
mod marginbox;
mod paginate;
mod replaced;
mod sheets;
mod split;
mod svg;
mod table;

pub use boxtree::{
    BoxKind, BoxNode, ControlKind, DisplayKind, FloatKind, FormattingContext, LazySrc, MakeSrc,
    MarkerContent, ReplacedContent,
};
pub use build::build;
pub use decode_errors::ImageError;
pub use engine::{propagate_canvas_background, Engine};
pub use fragment::Fragment;
pub use geom::Rect;
pub use images::decode_image_bytes;
pub use paginate::{FootnoteArea, PagedConfig};
pub use sheets::svg_style_imports;
