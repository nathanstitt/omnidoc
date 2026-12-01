//! The CSS layout engine. Port of Go `pkg/internal/layout/css` and
//! `pkg/internal/layout/cssbox`, in progress.
//!
//! Ported: the box tree and box generation (an HTML document to boxes: the
//! cascade, anonymous boxes, whitespace, counters and list markers, table
//! and flex/grid fix-ups). Not ported yet: the layout of the boxes.

mod anon;
mod boxtree;
mod build;
mod control;
mod counters;
mod fixup;

pub use boxtree::{
    BoxKind, BoxNode, ControlKind, DisplayKind, FloatKind, FormattingContext, MarkerContent,
    PositionKind, ReplacedContent, INLINE_SVG_ATTR,
};
pub use build::{build, BoxTree, Logf};
