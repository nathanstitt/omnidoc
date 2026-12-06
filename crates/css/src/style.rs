//! The computed style of an element, with its initial values and its
//! inheritance.

use omnidoc_render::Rgba8;

use crate::background::{
    BackgroundLayer, BackgroundPos, BackgroundRepeat, BackgroundSize, BgList, INITIAL_POSITION,
};
use crate::boxshadow::BoxShadow;
use crate::counter::{ContentPart, CounterOp};
use crate::customprop::CustomProps;
use crate::gradient::Gradient;
use crate::grid::{GridAreas, GridPlacement, TrackList, TrackSize};
use crate::radius::CornerRadius;
use crate::stringset::StringSetEntry;
use crate::text::Text;
use crate::transform::Transform;
use crate::value::{Length, LengthUnit};

/// The style of one element after the cascade and inheritance. The layout
/// engine reads it. A keyword property is text; where a comment in this
/// file gives no list, the text is the declared value as written.
///
/// Conventions: a length with the unit `Auto` is `auto` (for `max-*`,
/// `none`; for `line-height`, `normal`). `font_size_pt` is the computed font
/// size, with `em` and percentages resolved (px is read as pt). A colour
/// with alpha 0 is transparent or not
/// set.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ComputedStyle {
    pub display: Text,
    pub custom_props: CustomProps,
    pub color: Rgba8,
    pub background_color: Rgba8,
    pub filter: Text,
    /// The image and the gradient of the first layer.
    pub background_image: Text,
    /// The `background-image` list: one layer for each image, the top
    /// layer first.
    pub background_layers: Vec<BackgroundLayer>,
    pub background_gradient: Option<Box<Gradient>>,
    /// The lists of the other background longhands: the value of layer `i`
    /// is [`crate::layer_value`] of the list.
    pub background_repeat: BgList<BackgroundRepeat>,
    pub background_position: BgList<BackgroundPos>,
    pub background_size: BgList<BackgroundSize>,
    pub background_origin: BgList<Text>,
    pub background_clip: BgList<Text>,
    pub background_attach: BgList<Text>,
    pub box_shadow: Vec<BoxShadow>,
    pub font_family: Text,
    pub font_size_pt: f64,
    /// The font size of the root element, for `rem`. Inherited.
    pub root_font_size_pt: f64,
    /// The computed `font-weight`, 1 to 1000 (CSS Fonts 4 §2.2).
    pub font_weight: f64,
    pub italic: bool,
    pub line_height: Length,
    pub line_height_min: Length,
    pub text_align: Text,
    pub text_indent: Length,
    pub text_decoration_line: Text,
    pub text_transform: Text,
    pub transform: Transform,
    pub white_space: Text,
    pub overflow_wrap: Text,
    pub word_break: Text,
    pub letter_spacing: Length,
    pub word_spacing: Length,
    pub list_style_type: Text,
    pub list_style_position: Text,
    pub counter_reset: Vec<CounterOp>,
    pub counter_increment: Vec<CounterOp>,
    pub counter_set: Vec<CounterOp>,
    pub content: Vec<ContentPart>,
    pub margin_top: Length,
    pub margin_right: Length,
    pub margin_bottom: Length,
    pub margin_left: Length,
    pub padding_top: Length,
    pub padding_right: Length,
    pub padding_bottom: Length,
    pub padding_left: Length,
    pub border_top_width: Length,
    pub border_right_width: Length,
    pub border_bottom_width: Length,
    pub border_left_width: Length,
    pub border_top_color: Rgba8,
    pub border_right_color: Rgba8,
    pub border_bottom_color: Rgba8,
    pub border_left_color: Rgba8,
    /// The sides (top, right, bottom, left) whose colour is `currentcolor`
    /// while the declarations are applied: at the end the cascade sets
    /// their colour to the `color` of the element and clears the flags.
    pub border_current_color: [bool; 4],
    pub border_top_style: Text,
    pub border_right_style: Text,
    pub border_bottom_style: Text,
    pub border_left_style: Text,
    pub border_top_left_radius: CornerRadius,
    pub border_top_right_radius: CornerRadius,
    pub border_bottom_right_radius: CornerRadius,
    pub border_bottom_left_radius: CornerRadius,
    pub width: Length,
    pub height: Length,
    pub min_width: Length,
    pub max_width: Length,
    pub min_height: Length,
    pub max_height: Length,
    pub box_sizing: Text,
    pub object_fit: Text,
    pub object_position: BackgroundPos,
    pub overflow: Text,
    pub text_overflow: Text,
    pub line_clamp: i64,
    pub box_orient: Text,
    pub break_before: Text,
    pub break_after: Text,
    pub break_inside: Text,
    pub page: Text,
    pub widows: i64,
    pub orphans: i64,
    pub string_set: Vec<StringSetEntry>,
    pub float: Text,
    pub clear: Text,
    pub position: Text,
    pub running_name: Text,
    pub top: Length,
    pub right: Length,
    pub bottom: Length,
    pub left: Length,
    /// The `clip` rectangle (CSS 2.1 §11.1.2): the top, right, bottom and
    /// left offsets from the top left corner of the border box, each a
    /// length or `auto` ([`Length::AUTO`]); `None` for `clip: auto`.
    pub clip: Option<[Length; 4]>,
    pub z_index: i64,
    pub z_index_auto: bool,
    pub flex_direction: Text,
    pub flex_wrap: Text,
    pub justify_content: Text,
    pub align_items: Text,
    pub align_self: Text,
    pub column_gap: Length,
    pub row_gap: Length,
    pub flex_grow: f64,
    pub flex_shrink: f64,
    pub flex_basis: Length,
    pub order: i64,
    pub grid_template_columns: TrackList,
    pub grid_template_rows: TrackList,
    pub grid_template_areas: GridAreas,
    pub grid_auto_columns: Vec<TrackSize>,
    pub grid_auto_rows: Vec<TrackSize>,
    pub grid_auto_flow: Text,
    pub justify_items: Text,
    pub justify_self: Text,
    pub align_content: Text,
    pub grid_placement: GridPlacement,
    pub border_collapse: Text,
    pub border_spacing_h: f64,
    pub border_spacing_v: f64,
    pub table_layout: Text,
    pub vertical_align: Text,
    pub caption_side: Text,
    pub empty_cells: Text,
    pub direction: Text,
    pub unicode_bidi: Text,
    pub writing_mode: Text,
    pub text_orientation: Text,
}

/// The border width `medium` (CSS Backgrounds 3 §3.3).
pub(crate) const MEDIUM_BORDER: Length = Length {
    value: 3.0,
    unit: LengthUnit::Px,
};

impl ComputedStyle {
    /// The weight selects the bold face ([`crate::is_bold_weight`]).
    pub fn bold(&self) -> bool {
        crate::is_bold_weight(self.font_weight)
    }

    /// Sets the weight to `bold` (700) or `normal` (400).
    pub fn set_bold(&mut self, bold: bool) {
        self.font_weight = if bold { 700.0 } else { 400.0 };
    }

    /// The values that depend on other properties of the element, after its
    /// declarations are applied, so that their order does not change the
    /// result: [`Self::resolve_font_relative`] and the borders.
    pub(crate) fn resolve_computed(&mut self) {
        self.resolve_font_relative();
        self.resolve_borders();
    }

    /// A `currentcolor` border colour is the `color` of the element (CSS
    /// Color 4 §6.4), and the width of a side with the style `none` or
    /// `hidden` is 0 (CSS Backgrounds 3 §3.3). The computed colour is the
    /// colour, so a child that inherits it gets this colour, not its own
    /// (CSS 2.2 §6.2.1).
    fn resolve_borders(&mut self) {
        let color = self.color;
        let sides = [
            (
                &mut self.border_top_color,
                &mut self.border_top_width,
                &self.border_top_style,
            ),
            (
                &mut self.border_right_color,
                &mut self.border_right_width,
                &self.border_right_style,
            ),
            (
                &mut self.border_bottom_color,
                &mut self.border_bottom_width,
                &self.border_bottom_style,
            ),
            (
                &mut self.border_left_color,
                &mut self.border_left_width,
                &self.border_left_style,
            ),
        ];
        for ((c, w, style), current) in sides.into_iter().zip(&mut self.border_current_color) {
            if std::mem::take(current) {
                *c = color;
            }
            if style.is_empty()
                || style.eq_ignore_ascii_case("none")
                || style.eq_ignore_ascii_case("hidden")
            {
                *w = Length::ZERO;
            }
        }
    }

    /// Resolves the `em` and percentages of `line-height` and the `em` of
    /// `transform` with the computed font size of the element, after its
    /// declarations are applied (CSS Values 4 §6.1.1; CSS Inline 3
    /// §4.2: a length or percentage line height computes to an absolute
    /// length). The order of the declarations does not change the result.
    fn resolve_font_relative(&mut self) {
        let size = self.font_size_pt;
        let lh = self.line_height;
        match lh.unit {
            LengthUnit::Em => self.line_height = Length::new(lh.value * size, LengthUnit::Pt),
            LengthUnit::Percent => {
                self.line_height = Length::new(lh.value / 100.0 * size, LengthUnit::Pt)
            }
            _ => {}
        }
        self.transform = self.transform.resolve_em(size);
    }

    /// The initial value of each property.
    pub fn initial() -> ComputedStyle {
        ComputedStyle {
            display: "inline".into(),
            color: Rgba8::new(0, 0, 0, 255),
            font_family: "serif".into(),
            font_size_pt: 16.0,
            root_font_size_pt: 16.0,
            font_weight: 400.0,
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
            // `medium` and `currentcolor` (CSS Backgrounds 3 §3.2, §3.3).
            border_top_width: MEDIUM_BORDER,
            border_right_width: MEDIUM_BORDER,
            border_bottom_width: MEDIUM_BORDER,
            border_left_width: MEDIUM_BORDER,
            border_top_color: Rgba8::new(0, 0, 0, 255),
            border_right_color: Rgba8::new(0, 0, 0, 255),
            border_bottom_color: Rgba8::new(0, 0, 0, 255),
            border_left_color: Rgba8::new(0, 0, 0, 255),
            border_current_color: [true; 4],
            background_repeat: BgList::from([BackgroundRepeat::default()]),
            background_position: BgList::from([INITIAL_POSITION]),
            background_size: BgList::from([BackgroundSize::default()]),
            background_origin: BgList::from(["padding-box".into()]),
            background_clip: BgList::from(["border-box".into()]),
            background_attach: BgList::from(["scroll".into()]),
            width: Length::AUTO,
            height: Length::AUTO,
            max_width: Length::AUTO,
            max_height: Length::AUTO,
            box_sizing: "content-box".into(),
            object_fit: "fill".into(),
            object_position: BackgroundPos {
                x: Length::percent(50.0),
                y: Length::percent(50.0),
                x_from_end: false,
                y_from_end: false,
            },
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
            font_weight: parent.font_weight,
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
