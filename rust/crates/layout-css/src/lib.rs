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
//! Not ported yet: SVG content. The engine records each such part that a
//! document uses in [`Engine::unported`].

mod anon;
mod background;
mod boxtree;
mod build;
mod control;
mod counters;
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
mod split;
mod table;

pub use boxtree::{
    BoxKind, BoxNode, ControlKind, DisplayKind, FloatKind, FormattingContext, MarkerContent,
    PositionKind, ReplacedContent, INLINE_SVG_ATTR,
};
pub use build::{build, BoxTree, Logf};
pub use control::ControlContent;
pub use engine::{propagate_canvas_background, Engine};
pub use fragment::{
    BackgroundImageContent, BorderEdge, FragId, Fragment, Frags, GlyphFragment, ImageContent,
    LineFragment, PositionedInfo, ShadowSpec, VectorContent,
};
pub use geom::Rect;
pub use paginate::PagedConfig;
