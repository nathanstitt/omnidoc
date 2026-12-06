//! The CSS layout engine. Port of Go `pkg/internal/layout/css` and
//! `pkg/internal/layout/cssbox`, in progress.
//!
//! Ported: the box tree and box generation ([`build`]); the layout of
//! block, inline, flex, grid and table formatting contexts, floats, positioning, replaced
//! elements, form controls, backgrounds, shadows and filters, as one page
//! ([`Engine`]); the paint order of the fragments ([`Frags`]).
//!
//! Pagination ([`Engine::layout_paged`], [`Engine::layout_paged_doc`]) with
//! page margin boxes.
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
    BoxKind, BoxNode, ControlKind, DisplayKind, FloatKind, FormattingContext, MarkerContent,
    PositionKind, ReplacedContent, INLINE_SVG_ATTR,
};
pub use build::{build, BoxTree};
pub use control::ControlContent;
pub use decode_errors::ImageError;
pub use engine::{propagate_canvas_background, Engine};
pub use fragment::{
    BackgroundImageContent, BorderEdge, FragId, Fragment, Frags, GlyphFragment, ImageContent,
    LineFragment, PositionedInfo, ShadowSpec, VectorContent,
};
pub use geom::Rect;
pub use images::decode_image_bytes;
pub use paginate::PagedConfig;
