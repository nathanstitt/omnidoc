//! A CSS engine: it parses CSS, matches selectors against a DOM, and runs
//! the cascade and inheritance to give the [`ComputedStyle`] of each
//! element. It does no layout and no rendering.
//!
//! Port of Go `pkg/internal/css`.
//!
//! Malformed input never causes a panic: a token, a rule or a declaration
//! that is not valid is skipped, so one bad rule does not remove a
//! stylesheet.

mod apply;
mod background;
mod boxshadow;
mod cascade;
mod color;
mod counter;
mod customprop;
mod dom;
mod fontface;
mod gradient;
mod grid;
mod hints;
mod import;
mod longhand;
mod media;
mod number;
mod page;
mod parse;
mod radius;
mod selector;
mod stringset;
mod style;
mod text;
mod token;
mod transform;
mod util;
mod value;
mod varsubst;

pub use apply::{font_weight, is_bold_weight};
pub use background::{
    layer_value, BackgroundLayer, BackgroundPos, BackgroundRepeat, BackgroundSize,
    BackgroundSizeKind, BgList, RepeatKind,
};
pub use boxshadow::BoxShadow;
pub use cascade::{compute_margin_box, Origin, OriginSheet, Resolver};
pub use color::parse_color_value;
pub use counter::{format_counter, ContentKind, ContentPart, CounterOp};
pub use customprop::{is_custom_property, CustomProps};
pub use dom::{Node, SiblingIndex};
pub use fontface::{FontFace, FontSource};
pub use gradient::{
    normalize_stops, Gradient, GradientKind, GradientStop, RadialExtent, RadialShape, ResolvedStop,
};
pub use grid::{
    GridAreas, GridLine, GridPlacement, GridRect, LineKind, SizingFn, TrackKind, TrackList,
    TrackSize,
};
pub use import::Import;
pub use media::Media;
pub use number::parse_number;
pub use page::{MarginBoxRule, MarginBoxSlot, PagePseudo, PageRule, UsedMarginBox, UsedPage};
pub use parse::{parse_declarations, Declaration, Rule, Stylesheet, UnsupportedSelector};
pub use radius::CornerRadius;
pub use selector::{Selector, Specificity};
pub use stringset::StringSetEntry;
pub use style::{white_space_flags, ComputedStyle};
pub use text::Text;
pub use transform::Transform;
pub use util::unquote;
pub use value::{absolute_unit_px, Length, LengthUnit};
