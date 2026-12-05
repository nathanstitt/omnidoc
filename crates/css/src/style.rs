//! The computed style of an element. Port of the `ComputedStyle` type of Go
//! `cascade.go`, with its initial values and its inheritance.

use omnidoc_render::Rgba8;

use crate::background::{BackgroundLayer, BackgroundPos, BackgroundSize, INITIAL_POSITION};
use crate::boxshadow::BoxShadow;
use crate::counter::{ContentPart, CounterOp};
use crate::customprop::CustomProps;
use crate::gradient::Gradient;
use crate::grid::{GridAreas, GridPlacement, TrackList, TrackSize};
use crate::port::go_struct;
use crate::radius::CornerRadius;
use crate::stringset::StringSetEntry;
use crate::text::Text;
use crate::transform::Transform;
use crate::value::Length;

go_struct! {
    /// The style of one element after the cascade and inheritance. The
    /// layout engine reads it. A keyword property is text; where a comment
    /// in this file gives no list, the text is the declared value as
    /// written.
    ///
    /// Conventions: a length with the unit `Auto` is `auto` (for `max-*`,
    /// `none`; for `line-height`, `normal`). `font_size_pt` is the declared
    /// number (px is read as pt). A colour with alpha 0 is transparent or
    /// not set.
    #[derive(Debug, Clone, PartialEq, Default)]
    pub struct ComputedStyle {
        pub display: Text = "Display",
        pub custom_props: CustomProps = "CustomProps",
        pub color: Rgba8 = "Color",
        pub background_color: Rgba8 = "BackgroundColor",
        pub filter: Text = "Filter",
        pub background_image: Text = "BackgroundImage",
        pub background_layers: Vec<BackgroundLayer> = "BackgroundLayers",
        pub background_gradient: Option<Box<Gradient>> = "BackgroundGradient",
        pub background_repeat: Text = "BackgroundRepeat",
        pub background_position: BackgroundPos = "BackgroundPosition",
        pub background_size: BackgroundSize = "BackgroundSize",
        pub background_origin: Text = "BackgroundOrigin",
        pub background_clip: Text = "BackgroundClip",
        pub background_attach: Text = "BackgroundAttach",
        pub box_shadow: Vec<BoxShadow> = "BoxShadow",
        pub font_family: Text = "FontFamily",
        pub font_size_pt: f64 = "FontSizePt",
        /// The font size of the root element, for `rem`. Inherited.
        pub root_font_size_pt: f64 = "RootFontSizePt",
        pub bold: bool = "Bold",
        pub italic: bool = "Italic",
        pub line_height: Length = "LineHeight",
        pub line_height_min: Length = "LineHeightMin",
        pub text_align: Text = "TextAlign",
        pub text_indent: Length = "TextIndent",
        pub text_decoration_line: Text = "TextDecorationLine",
        pub text_transform: Text = "TextTransform",
        pub transform: Transform = "Transform",
        pub white_space: Text = "WhiteSpace",
        pub overflow_wrap: Text = "OverflowWrap",
        pub word_break: Text = "WordBreak",
        pub letter_spacing: Length = "LetterSpacing",
        pub word_spacing: Length = "WordSpacing",
        pub list_style_type: Text = "ListStyleType",
        pub list_style_position: Text = "ListStylePosition",
        pub counter_reset: Vec<CounterOp> = "CounterReset",
        pub counter_increment: Vec<CounterOp> = "CounterIncrement",
        pub counter_set: Vec<CounterOp> = "CounterSet",
        pub content: Vec<ContentPart> = "Content",
        pub margin_top: Length = "MarginTop",
        pub margin_right: Length = "MarginRight",
        pub margin_bottom: Length = "MarginBottom",
        pub margin_left: Length = "MarginLeft",
        pub padding_top: Length = "PaddingTop",
        pub padding_right: Length = "PaddingRight",
        pub padding_bottom: Length = "PaddingBottom",
        pub padding_left: Length = "PaddingLeft",
        pub border_top_width: Length = "BorderTopWidth",
        pub border_right_width: Length = "BorderRightWidth",
        pub border_bottom_width: Length = "BorderBottomWidth",
        pub border_left_width: Length = "BorderLeftWidth",
        pub border_top_color: Rgba8 = "BorderTopColor",
        pub border_right_color: Rgba8 = "BorderRightColor",
        pub border_bottom_color: Rgba8 = "BorderBottomColor",
        pub border_left_color: Rgba8 = "BorderLeftColor",
        pub border_top_style: Text = "BorderTopStyle",
        pub border_right_style: Text = "BorderRightStyle",
        pub border_bottom_style: Text = "BorderBottomStyle",
        pub border_left_style: Text = "BorderLeftStyle",
        pub border_top_left_radius: CornerRadius = "BorderTopLeftRadius",
        pub border_top_right_radius: CornerRadius = "BorderTopRightRadius",
        pub border_bottom_right_radius: CornerRadius = "BorderBottomRightRadius",
        pub border_bottom_left_radius: CornerRadius = "BorderBottomLeftRadius",
        pub width: Length = "Width",
        pub height: Length = "Height",
        pub min_width: Length = "MinWidth",
        pub max_width: Length = "MaxWidth",
        pub min_height: Length = "MinHeight",
        pub max_height: Length = "MaxHeight",
        pub box_sizing: Text = "BoxSizing",
        pub object_fit: Text = "ObjectFit",
        pub object_position_x: f64 = "ObjectPositionX",
        pub object_position_y: f64 = "ObjectPositionY",
        pub overflow: Text = "Overflow",
        pub text_overflow: Text = "TextOverflow",
        pub line_clamp: i64 = "LineClamp",
        pub box_orient: Text = "BoxOrient",
        pub break_before: Text = "BreakBefore",
        pub break_after: Text = "BreakAfter",
        pub break_inside: Text = "BreakInside",
        pub page: Text = "Page",
        pub widows: i64 = "Widows",
        pub orphans: i64 = "Orphans",
        pub string_set: Vec<StringSetEntry> = "StringSet",
        pub float: Text = "Float",
        pub clear: Text = "Clear",
        pub position: Text = "Position",
        pub running_name: Text = "RunningName",
        pub top: Length = "Top",
        pub right: Length = "Right",
        pub bottom: Length = "Bottom",
        pub left: Length = "Left",
        pub z_index: i64 = "ZIndex",
        pub z_index_auto: bool = "ZIndexAuto",
        pub flex_direction: Text = "FlexDirection",
        pub flex_wrap: Text = "FlexWrap",
        pub justify_content: Text = "JustifyContent",
        pub align_items: Text = "AlignItems",
        pub align_self: Text = "AlignSelf",
        pub column_gap: Length = "ColumnGap",
        pub row_gap: Length = "RowGap",
        pub flex_grow: f64 = "FlexGrow",
        pub flex_shrink: f64 = "FlexShrink",
        pub flex_basis: Length = "FlexBasis",
        pub order: i64 = "Order",
        pub grid_template_columns: TrackList = "GridTemplateColumns",
        pub grid_template_rows: TrackList = "GridTemplateRows",
        pub grid_template_areas: GridAreas = "GridTemplateAreas",
        pub grid_auto_columns: Vec<TrackSize> = "GridAutoColumns",
        pub grid_auto_rows: Vec<TrackSize> = "GridAutoRows",
        pub grid_auto_flow: Text = "GridAutoFlow",
        pub justify_items: Text = "JustifyItems",
        pub justify_self: Text = "JustifySelf",
        pub align_content: Text = "AlignContent",
        pub grid_placement: GridPlacement = "GridPlacement",
        pub border_collapse: Text = "BorderCollapse",
        pub border_spacing_h: f64 = "BorderSpacingH",
        pub border_spacing_v: f64 = "BorderSpacingV",
        pub table_layout: Text = "TableLayout",
        pub vertical_align: Text = "VerticalAlign",
        pub caption_side: Text = "CaptionSide",
        pub empty_cells: Text = "EmptyCells",
        pub direction: Text = "Direction",
        pub unicode_bidi: Text = "UnicodeBidi",
        pub writing_mode: Text = "WritingMode",
        pub text_orientation: Text = "TextOrientation",
    }
}

impl ComputedStyle {
    /// The initial value of each property.
    pub fn initial() -> ComputedStyle {
        ComputedStyle {
            display: "inline".into(),
            color: Rgba8::new(0, 0, 0, 255),
            font_family: "serif".into(),
            font_size_pt: 16.0,
            root_font_size_pt: 16.0,
            line_height: Length::AUTO,
            text_align: "start".into(),
            text_decoration_line: "none".into(),
            text_transform: "none".into(),
            transform: Transform::IDENTITY,
            white_space: "normal".into(),
            overflow_wrap: "normal".into(),
            word_break: "normal".into(),
            list_style_type: "disc".into(),
            list_style_position: "outside".into(),
            background_repeat: "repeat".into(),
            background_position: INITIAL_POSITION,
            background_origin: "padding-box".into(),
            background_clip: "border-box".into(),
            background_attach: "scroll".into(),
            width: Length::AUTO,
            height: Length::AUTO,
            max_width: Length::AUTO,
            max_height: Length::AUTO,
            box_sizing: "content-box".into(),
            object_fit: "fill".into(),
            object_position_x: 0.5,
            object_position_y: 0.5,
            overflow: "visible".into(),
            float: "none".into(),
            clear: "none".into(),
            position: "static".into(),
            top: Length::AUTO,
            right: Length::AUTO,
            bottom: Length::AUTO,
            left: Length::AUTO,
            z_index_auto: true,
            flex_direction: "row".into(),
            flex_wrap: "nowrap".into(),
            justify_content: "flex-start".into(),
            align_items: "stretch".into(),
            align_self: "auto".into(),
            flex_shrink: 1.0,
            flex_basis: Length::AUTO,
            grid_auto_flow: "row".into(),
            justify_items: "stretch".into(),
            justify_self: "auto".into(),
            align_content: "start".into(),
            border_collapse: "separate".into(),
            table_layout: "auto".into(),
            vertical_align: "baseline".into(),
            caption_side: "top".into(),
            empty_cells: "show".into(),
            direction: "ltr".into(),
            writing_mode: "horizontal-tb".into(),
            text_orientation: "mixed".into(),
            unicode_bidi: "normal".into(),
            widows: 2,
            orphans: 2,
            ..Default::default()
        }
    }

    /// The style of a child before its own declarations: the inherited
    /// properties of the parent, and the initial value of the others.
    pub(crate) fn inherit_from(parent: &ComputedStyle) -> ComputedStyle {
        ComputedStyle {
            custom_props: parent.custom_props.clone(),
            color: parent.color,
            font_family: parent.font_family.clone(),
            font_size_pt: parent.font_size_pt,
            root_font_size_pt: parent.root_font_size_pt,
            bold: parent.bold,
            italic: parent.italic,
            line_height: parent.line_height,
            line_height_min: parent.line_height_min,
            text_align: parent.text_align.clone(),
            text_indent: parent.text_indent,
            text_decoration_line: parent.text_decoration_line.clone(),
            text_transform: parent.text_transform.clone(),
            white_space: parent.white_space.clone(),
            overflow_wrap: parent.overflow_wrap.clone(),
            word_break: parent.word_break.clone(),
            letter_spacing: parent.letter_spacing,
            word_spacing: parent.word_spacing,
            list_style_type: parent.list_style_type.clone(),
            list_style_position: parent.list_style_position.clone(),
            border_collapse: parent.border_collapse.clone(),
            border_spacing_h: parent.border_spacing_h,
            border_spacing_v: parent.border_spacing_v,
            caption_side: parent.caption_side.clone(),
            empty_cells: parent.empty_cells.clone(),
            direction: parent.direction.clone(),
            writing_mode: parent.writing_mode.clone(),
            text_orientation: parent.text_orientation.clone(),
            page: parent.page.clone(),
            widows: parent.widows,
            orphans: parent.orphans,
            ..ComputedStyle::initial()
        }
    }
}

/// How `white-space` treats text: (collapse spaces, keep newlines, wrap).
/// A value that is not known is `normal`.
pub fn white_space_flags(white_space: &str) -> (bool, bool, bool) {
    match white_space {
        "nowrap" => (true, false, false),
        "pre" => (false, true, false),
        "pre-wrap" => (false, true, true),
        "pre-line" => (true, true, true),
        _ => (true, false, true),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inheritance() {
        let mut parent = ComputedStyle::initial();
        parent.color = Rgba8::new(1, 2, 3, 255);
        parent.font_size_pt = 20.0;
        parent.display = "block".into();
        parent.margin_top = Length::new(5.0, crate::LengthUnit::Px);
        parent.page = "chapter".into();
        let child = ComputedStyle::inherit_from(&parent);
        assert_eq!(
            (child.color, child.font_size_pt, child.page.as_str()),
            (parent.color, 20.0, "chapter")
        );
        assert_eq!(
            (child.display.as_str(), child.margin_top),
            ("inline", Length::ZERO)
        );
        assert_eq!(white_space_flags("pre-line"), (true, true, true));
        assert_eq!(white_space_flags("bogus"), (true, false, true));
    }
}
