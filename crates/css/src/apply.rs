//! One declaration applied to a computed style: the property table and the
//! shorthands.
//!
//! A value that is not valid for its property leaves the style as it was. A
//! shorthand with one component that is not valid is dropped whole, unless
//! a comment at the shorthand says otherwise.

use std::borrow::Cow;

use omnidoc_render::Rgba8;

use crate::background::{
    is_position_component, is_repeat_component, normalize_box_value, parse_background_image,
    parse_background_image_list, parse_background_position, parse_background_size, parse_bg_list,
    parse_position, parse_repeat_style, BackgroundLayer, BackgroundPos, BackgroundRepeat,
    BackgroundSize, BgList, INITIAL_POSITION,
};
use crate::boxshadow::parse_box_shadow;
use crate::color::parse_color;
use crate::counter::{parse_content, parse_counter_ops};
use crate::customprop::is_custom_property;
use crate::gradient::{parse_angle_deg, Gradient};
use crate::grid::{
    parse_grid_area, parse_grid_column_row, parse_template_areas, parse_track_list, GridAreas,
    TrackList, TrackSize,
};
use crate::number::{parse_integer, parse_number};
use crate::radius::{parse_border_radius, parse_corner_radius};
use crate::stringset::parse_string_set;
use crate::style::{ComputedStyle, MEDIUM_BORDER};
use crate::text::{keyword, shared, Text};
use crate::token::{TokenKind, Tokenizer};
use crate::transform::{parse_transform, Transform};
use crate::util::{
    expand_box, has_fold_prefix, split_components, split_slash_parts, split_top_level,
    split_top_level_commas, unquote,
};
use crate::value::{
    length_value, parse_length, parse_number_or_length, single_token, Length, LengthUnit,
};

const BORDER_STYLES: [&str; 10] = [
    "none", "hidden", "dotted", "dashed", "solid", "double", "groove", "ridge", "inset", "outset",
];

/// Common values of the properties whose value is kept as written. A value
/// in this table needs no allocation.
const COMMON: [&str; 36] = [
    "block",
    "inline",
    "inline-block",
    "none",
    "flex",
    "inline-flex",
    "grid",
    "inline-grid",
    "list-item",
    "table",
    "table-row",
    "table-cell",
    "table-row-group",
    "table-header-group",
    "table-footer-group",
    "table-column",
    "table-column-group",
    "table-caption",
    "inline-table",
    "contents",
    "flow-root",
    "solid",
    "dashed",
    "dotted",
    "double",
    "hidden",
    "groove",
    "ridge",
    "inset",
    "outset",
    "disc",
    "circle",
    "square",
    "decimal",
    "vertical",
    "horizontal",
];

/// The text of a value that is kept as written.
fn raw(value: &str) -> Text {
    keyword(value, &COMMON).unwrap_or_else(|| shared(value))
}

/// The text of a value that has keywords only, in ASCII lower case (CSS
/// Values 4 §2.2).
fn raw_keywords(value: &str) -> Text {
    keyword(value, &COMMON).unwrap_or_else(|| shared(&value.to_ascii_lowercase()))
}

/// True if the value is the keyword `kw` (in lower case), in any ASCII case.
fn is_keyword(value: &str, kw: &str) -> bool {
    value.trim().eq_ignore_ascii_case(kw)
}

/// `max-width` and `max-height`: `none` is no maximum.
fn max_length(value: &str) -> Option<Length> {
    if is_keyword(value, "none") {
        return Some(Length::AUTO);
    }
    length_value(value)
}

/// `letter-spacing` and `word-spacing`: `normal` is zero.
fn spacing_length(value: &str) -> Option<Length> {
    if is_keyword(value, "normal") {
        return Some(Length::ZERO);
    }
    length_value(value)
}

/// A length that is not `auto`.
fn length_not_auto(value: &str) -> Option<Length> {
    length_value(value).filter(|l| l.unit != LengthUnit::Auto)
}

/// A `<line-width>` (CSS Backgrounds 3 §3.3): `thin`, `medium` or `thick`
/// (1px, 3px and 5px), or a length of 0 or more; not a percentage. `None`
/// if it is not valid.
fn line_width(value: &str) -> Option<Length> {
    let v = value.trim();
    let px = |n| Some(Length::new(n, LengthUnit::Px));
    if v.eq_ignore_ascii_case("thin") {
        return px(1.0);
    }
    if v.eq_ignore_ascii_case("medium") {
        return Some(MEDIUM_BORDER);
    }
    if v.eq_ignore_ascii_case("thick") {
        return px(5.0);
    }
    let mut tz = Tokenizer::new(v);
    let l = parse_length(&tz.next())?;
    let valid = tz.next().kind == TokenKind::Eof
        && l.value >= 0.0
        && !matches!(l.unit, LengthUnit::Auto | LengthUnit::Percent);
    valid.then_some(l)
}

/// `clip` (CSS 2.1 §11.1.2, CSS Masking 1 §11): `auto` (`Some(None)`) or
/// `rect(top, right, bottom, left)`, each a length or `auto`. The four
/// offsets are separated by commas, or by white space only (the older
/// form that CSS Masking keeps). `None` if the value is not valid.
fn parse_clip(value: &str) -> Option<Option<[Length; 4]>> {
    let v = value.trim();
    if v.eq_ignore_ascii_case("auto") {
        return Some(None);
    }
    let open = v.find('(')?;
    if !v[..open].eq_ignore_ascii_case("rect") {
        return None;
    }
    let inner = v[open + 1..].strip_suffix(')')?;
    let parts: Vec<&str> = if inner.contains(',') {
        inner.split(',').map(str::trim).collect()
    } else {
        inner.split_ascii_whitespace().collect()
    };
    let side = |s: &&str| {
        length_value(s).filter(|l| !matches!(l.unit, LengthUnit::Percent | LengthUnit::Content))
    };
    let sides: Vec<Length> = parts.iter().map(side).collect::<Option<_>>()?;
    <[Length; 4]>::try_from(sides).ok().map(Some)
}

/// A `<line-style>` (CSS Backgrounds 3 §3.2), in lower case; `None` if the
/// value is not one.
fn border_style(value: &str) -> Option<Text> {
    keyword(value.trim(), &BORDER_STYLES)
}

/// A border colour; `Some(None)` for `currentcolor`, `None` if it is not
/// valid.
fn border_color(value: &str) -> Option<Option<Rgba8>> {
    if value.trim().eq_ignore_ascii_case("currentcolor") {
        return Some(None);
    }
    parse_color(value).map(Some)
}

/// Sets the colour of a border side (0 top, 1 right, 2 bottom, 3 left);
/// `None` is `currentcolor`.
fn set_border_color(cs: &mut ComputedStyle, side: usize, color: Option<Rgba8>) {
    cs.border_current_color[side] = color.is_none();
    let slot = match side {
        0 => &mut cs.border_top_color,
        1 => &mut cs.border_right_color,
        2 => &mut cs.border_bottom_color,
        _ => &mut cs.border_left_color,
    };
    if let Some(c) = color {
        *slot = c;
    }
}

/// A number that is 0 or more.
fn parse_non_neg_number(s: &str) -> Option<f64> {
    parse_number(s.trim()).filter(|v| *v >= 0.0)
}

/// `column-gap` and `row-gap`: a length (not `auto`), or `normal` for 0.
fn parse_gap_length(s: &str) -> Option<Length> {
    if is_keyword(s, "normal") {
        return Some(Length::ZERO);
    }
    length_not_auto(s)
}

fn parse_flex_basis(s: &str) -> Option<Length> {
    match s.trim().to_ascii_lowercase().as_str() {
        "auto" => Some(Length::AUTO),
        "content" => Some(Length::new(0.0, LengthUnit::Content)),
        _ => length_not_auto(s),
    }
}

/// `position: running(name)`; the name as written (a custom ident is
/// case-sensitive).
fn parse_running(v: &str) -> Option<String> {
    let name = v.trim().strip_prefix("running(")?.strip_suffix(')')?.trim();
    (!name.is_empty()).then(|| name.to_string())
}

/// `grid-auto-flow`: `row` or `column`, with an optional `dense`.
fn normalize_auto_flow(value: &str) -> Option<&'static str> {
    let fields = split_components(value.trim());
    if fields.is_empty() || fields.len() > 2 {
        return None;
    }
    let (mut row, mut column, mut dense) = (false, false, false);
    for f in &fields {
        match f.to_ascii_lowercase().as_str() {
            "row" => row = true,
            "column" => column = true,
            "dense" => dense = true,
            _ => return None,
        }
    }
    match (row, column, dense) {
        (true, true, _) => None,
        (_, true, true) => Some("column dense"),
        (_, true, false) => Some("column"),
        (_, false, true) => Some("row dense"),
        (_, false, false) => Some("row"),
    }
}

/// A `font-family` list with each quote and each space around a name
/// removed. A list with no name is kept as written.
fn clean_family_list(value: &str) -> Text {
    let cleaned: Vec<Cow<'_, str>> = split_top_level(value)
        .into_iter()
        .map(|p| unquote(p.trim()))
        .filter(|p| !p.is_empty())
        .collect();
    if cleaned.is_empty() {
        return shared(value);
    }
    match cleaned.as_slice() {
        [one] => keyword(one, &["serif", "sans-serif", "monospace"]).unwrap_or_else(|| shared(one)),
        _ => Text::from(cleaned.join(", ")),
    }
}

/// The computed font size and weight of the parent: `em`, percentages,
/// `larger` and `smaller` in a font size are of the size, and `bolder` and
/// `lighter` of the weight.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ParentFont {
    pub size: f64,
    pub weight: f64,
}

/// Applies one declaration. Returns `false`, and leaves the style as it
/// was, if the property is not known or does not accept the value.
pub(crate) fn apply_declaration(
    cs: &mut ComputedStyle,
    property: &str,
    value: &str,
    parent: ParentFont,
) -> bool {
    // The cascade keeps custom properties itself.
    !is_custom_property(property) && apply_known(cs, property, value, parent).is_some()
}

/// [`apply_declaration`] for a property that is not a custom property.
fn apply_known(
    cs: &mut ComputedStyle,
    property: &str,
    value: &str,
    parent: ParentFont,
) -> Option<()> {
    match property {
        "display" => cs.display = raw_keywords(value.trim()),
        "color" => cs.color = parse_color(value)?,
        "background-color" => cs.background_color = parse_color(value)?,
        "background-image" => {
            let layers = parse_background_image_list(value)?;
            // `none` is a layer with no image, so there is a first layer.
            let first = layers.first().cloned().unwrap_or_default();
            (cs.background_image, cs.background_gradient) = (first.image, first.gradient);
            cs.background_layers = layers;
        }
        // The value is kept as text; the filter grammar is in the layout.
        "filter" => {
            let v = value.trim();
            cs.filter = if v.eq_ignore_ascii_case("none") {
                Text::EMPTY
            } else {
                shared(v)
            };
        }
        // The background longhands are comma lists: one value for each
        // layer (CSS Backgrounds 3 §2.2).
        "background-repeat" => {
            cs.background_repeat = parse_bg_list(value, |v| {
                let comps = split_components(v);
                parse_repeat_style(&comps.iter().map(String::as_str).collect::<Vec<_>>())
            })?
        }
        "background-position" => {
            cs.background_position = parse_bg_list(value, parse_background_position)?
        }
        "background-size" => cs.background_size = parse_bg_list(value, parse_background_size)?,
        "background-origin" => cs.background_origin = parse_bg_list(value, normalize_box_value)?,
        "background-clip" => cs.background_clip = parse_bg_list(value, normalize_box_value)?,
        "background-attachment" => {
            cs.background_attach = parse_bg_list(value, |v| {
                keyword(&v.to_ascii_lowercase(), &["scroll", "local", "fixed"])
            })?
        }
        // `none` and a value that is not valid give no shadow.
        "box-shadow" => cs.box_shadow = parse_box_shadow(value).unwrap_or_default(),
        "background" => apply_background(cs, value)?,
        "font" => parse_font(value, parent)?.apply(cs),
        "font-family" => cs.font_family = clean_family_list(value),
        "font-size" => cs.font_size_pt = font_size_value(value, parent.size)?,
        "font-weight" => cs.font_weight = font_weight(value.trim(), parent.weight)?,
        "font-style" => cs.italic = font_style_is_italic(&split_components(value))?,
        "line-height" => cs.line_height = line_height_value(value)?,
        "text-align" => {
            cs.text_align = match value.to_ascii_lowercase().as_str() {
                "match-parent" => "start".into(),
                _ => keyword(
                    value,
                    &["left", "right", "center", "justify", "start", "end"],
                )?,
            }
        }
        "text-indent" => cs.text_indent = length_value(value)?,
        "text-decoration" | "text-decoration-line" => {
            cs.text_decoration_line =
                parse_text_decoration(value, property == "text-decoration")?.into()
        }
        "text-transform" => {
            cs.text_transform = keyword(value, &["uppercase", "lowercase", "capitalize", "none"])?
        }
        "transform" => {
            cs.transform = match parse_transform(value) {
                Some(t) => t,
                None if value.trim().eq_ignore_ascii_case("none") => Transform::IDENTITY,
                None => return None,
            }
        }
        "white-space" => {
            cs.white_space = keyword(value, &["normal", "nowrap", "pre", "pre-wrap", "pre-line"])?
        }
        "overflow-wrap" | "word-wrap" => {
            cs.overflow_wrap = keyword(value, &["normal", "break-word", "anywhere"])?
        }
        "word-break" => cs.word_break = keyword(value, &["normal", "break-all", "keep-all"])?,
        "letter-spacing" => cs.letter_spacing = spacing_length(value)?,
        "word-spacing" => cs.word_spacing = spacing_length(value)?,
        "list-style-type" => cs.list_style_type = raw(value.trim()),
        "list-style-position" => cs.list_style_position = keyword(value, &["outside", "inside"])?,
        "list-style" => {
            (cs.list_style_position, cs.list_style_type) = parse_list_style(value)?;
        }
        "counter-reset" => cs.counter_reset = parse_counter_ops(value, 0),
        "counter-increment" => cs.counter_increment = parse_counter_ops(value, 1),
        "counter-set" => cs.counter_set = parse_counter_ops(value, 0),
        "content" => cs.content = parse_content(value),
        "margin-top" => cs.margin_top = length_value(value)?,
        "margin-right" => cs.margin_right = length_value(value)?,
        "margin-bottom" => cs.margin_bottom = length_value(value)?,
        "margin-left" => cs.margin_left = length_value(value)?,
        "margin" => {
            (
                cs.margin_top,
                cs.margin_right,
                cs.margin_bottom,
                cs.margin_left,
            ) = box_lengths(value, length_value)?.into();
        }
        "padding-top" => cs.padding_top = length_value(value)?,
        "padding-right" => cs.padding_right = length_value(value)?,
        "padding-bottom" => cs.padding_bottom = length_value(value)?,
        "padding-left" => cs.padding_left = length_value(value)?,
        "padding" => {
            (
                cs.padding_top,
                cs.padding_right,
                cs.padding_bottom,
                cs.padding_left,
            ) = box_lengths(value, length_not_auto)?.into();
        }
        "width" => cs.width = length_value(value)?,
        "height" => cs.height = length_value(value)?,
        "min-width" => cs.min_width = length_value(value)?,
        "max-width" => cs.max_width = max_length(value)?,
        "min-height" => cs.min_height = length_value(value)?,
        "max-height" => cs.max_height = max_length(value)?,
        "box-sizing" => cs.box_sizing = keyword(value, &["content-box", "border-box"])?,
        "object-fit" => {
            cs.object_fit = keyword(value, &["fill", "contain", "cover", "none", "scale-down"])?
        }
        "object-position" => cs.object_position = parse_position(value)?,
        "overflow" => cs.overflow = parse_overflow_shorthand(value)?,
        "text-overflow" => cs.text_overflow = keyword(value, &["clip", "ellipsis"])?,
        "-webkit-line-clamp" | "line-clamp" => {
            cs.line_clamp = if is_keyword(value, "none") {
                0
            } else {
                parse_integer(value.trim()).filter(|&n| n > 0)?
            }
        }
        "-webkit-box-orient" => cs.box_orient = raw_keywords(value.trim()),
        // One axis only sets the style if it clips: the style has one value
        // for the two axes.
        "overflow-x" | "overflow-y" => {
            let v = overflow_keyword(value)?;
            if v != "visible" {
                cs.overflow = v;
            }
        }
        "break-before" | "page-break-before" => cs.break_before = keyword(value, &BREAK_OUTSIDE)?,
        "break-after" | "page-break-after" => cs.break_after = keyword(value, &BREAK_OUTSIDE)?,
        "break-inside" | "page-break-inside" => {
            cs.break_inside = keyword(
                value,
                &[
                    "auto",
                    "avoid",
                    "avoid-page",
                    "avoid-column",
                    "avoid-region",
                ],
            )?
        }
        "page" => {
            cs.page = if value.eq_ignore_ascii_case("auto") {
                Text::EMPTY
            } else {
                // A page name is a custom ident: case-sensitive.
                shared(value)
            }
        }
        "string-set" => cs.string_set = parse_string_set(value),
        "widows" => cs.widows = parse_integer(value.trim()).filter(|&n| n >= 1)?,
        "orphans" => cs.orphans = parse_integer(value.trim()).filter(|&n| n >= 1)?,
        "border-collapse" => cs.border_collapse = keyword(value, &["separate", "collapse"])?,
        "border-spacing" => apply_border_spacing(cs, value)?,
        "table-layout" => cs.table_layout = keyword(value, &["auto", "fixed"])?,
        "vertical-align" => {
            cs.vertical_align = keyword(
                value,
                &[
                    "baseline",
                    "top",
                    "middle",
                    "bottom",
                    "sub",
                    "super",
                    "text-top",
                    "text-bottom",
                ],
            )?
        }
        "caption-side" => cs.caption_side = keyword(value, &["top", "bottom"])?,
        "empty-cells" => cs.empty_cells = keyword(value, &["show", "hide"])?,
        "direction" => cs.direction = keyword(value, &["ltr", "rtl"])?,
        // The SVG 1.1 values are horizontal.
        "writing-mode" => {
            cs.writing_mode = match value.to_ascii_lowercase().as_str() {
                "horizontal-tb" | "lr" | "lr-tb" | "rl" | "rl-tb" => "horizontal-tb".into(),
                _ => keyword(value, &["vertical-rl", "vertical-lr"])?,
            }
        }
        "text-orientation" => {
            cs.text_orientation = match value.to_ascii_lowercase().as_str() {
                "sideways-right" => "sideways".into(),
                _ => keyword(value, &["mixed", "upright", "sideways"])?,
            }
        }
        "unicode-bidi" => {
            cs.unicode_bidi = keyword(
                value,
                &[
                    "normal",
                    "embed",
                    "isolate",
                    "bidi-override",
                    "isolate-override",
                    "plaintext",
                ],
            )?
        }
        "float" => cs.float = keyword(value, &["left", "right", "none"])?,
        "clear" => cs.clear = keyword(value, &["left", "right", "both", "none"])?,
        "position" => {
            let v = value.trim();
            (cs.position, cs.running_name) = match parse_running(v) {
                Some(name) => ("running".into(), Text::from(name)),
                None => (
                    keyword(v, &["static", "relative", "absolute", "fixed"])?,
                    Text::EMPTY,
                ),
            };
        }
        "top" => cs.top = length_value(value)?,
        "right" => cs.right = length_value(value)?,
        "bottom" => cs.bottom = length_value(value)?,
        "left" => cs.left = length_value(value)?,
        // CSS Logical 1 §4.3: one to four values, as `margin`, for the
        // physical sides (the writing mode is horizontal here).
        "inset" => {
            (cs.top, cs.right, cs.bottom, cs.left) = box_lengths(value, length_value)?.into()
        }
        "clip" => cs.clip = parse_clip(value)?,
        "z-index" => {
            if is_keyword(value, "auto") {
                cs.z_index_auto = true;
            } else {
                (cs.z_index, cs.z_index_auto) = (parse_integer(value.trim())?, false);
            }
        }
        "border-top-width" => cs.border_top_width = line_width(value)?,
        "border-right-width" => cs.border_right_width = line_width(value)?,
        "border-bottom-width" => cs.border_bottom_width = line_width(value)?,
        "border-left-width" => cs.border_left_width = line_width(value)?,
        "border-top-color" => set_border_color(cs, 0, border_color(value)?),
        "border-right-color" => set_border_color(cs, 1, border_color(value)?),
        "border-bottom-color" => set_border_color(cs, 2, border_color(value)?),
        "border-left-color" => set_border_color(cs, 3, border_color(value)?),
        "border-top-style" => cs.border_top_style = border_style(value)?,
        "border-right-style" => cs.border_right_style = border_style(value)?,
        "border-bottom-style" => cs.border_bottom_style = border_style(value)?,
        "border-left-style" => cs.border_left_style = border_style(value)?,
        "border-width" => {
            (
                cs.border_top_width,
                cs.border_right_width,
                cs.border_bottom_width,
                cs.border_left_width,
            ) = box_lengths(value, line_width)?.into();
        }
        "border-style" => {
            let sides = expand_box(&split_components(value))?;
            let [top, right, bottom, left] = sides.map(|s| border_style(&s));
            (
                cs.border_top_style,
                cs.border_right_style,
                cs.border_bottom_style,
                cs.border_left_style,
            ) = (top?, right?, bottom?, left?);
        }
        "border-color" => {
            let sides = expand_box(&split_components(value))?;
            let colors = [
                border_color(&sides[0])?,
                border_color(&sides[1])?,
                border_color(&sides[2])?,
                border_color(&sides[3])?,
            ];
            for (side, color) in colors.into_iter().enumerate() {
                set_border_color(cs, side, color);
            }
        }
        "border" => {
            let side = border_side(value)?;
            for i in 0..4 {
                set_border_side(cs, i, side.clone());
            }
        }
        "border-top" => set_border_side(cs, 0, border_side(value)?),
        "border-right" => set_border_side(cs, 1, border_side(value)?),
        "border-bottom" => set_border_side(cs, 2, border_side(value)?),
        "border-left" => set_border_side(cs, 3, border_side(value)?),
        "border-radius" => {
            let [tl, tr, br, bl] = parse_border_radius(value)?;
            (cs.border_top_left_radius, cs.border_top_right_radius) = (tl, tr);
            (cs.border_bottom_right_radius, cs.border_bottom_left_radius) = (br, bl);
        }
        "border-top-left-radius" => cs.border_top_left_radius = parse_corner_radius(value)?,
        "border-top-right-radius" => cs.border_top_right_radius = parse_corner_radius(value)?,
        "border-bottom-right-radius" => cs.border_bottom_right_radius = parse_corner_radius(value)?,
        "border-bottom-left-radius" => cs.border_bottom_left_radius = parse_corner_radius(value)?,
        "flex-direction" => cs.flex_direction = keyword(value, &FLEX_DIRECTIONS)?,
        "flex-wrap" => cs.flex_wrap = keyword(value, &FLEX_WRAPS)?,
        // Each of the two that the value does not give is its initial value.
        "flex-flow" => (cs.flex_direction, cs.flex_wrap) = parse_flex_flow(value)?,
        "justify-content" | "align-items" | "align-self" | "justify-items" | "justify-self"
        | "align-content" => *alignment_field(cs, property) = alignment_value(property, value)?,
        "column-gap" => cs.column_gap = parse_gap_length(value)?,
        "row-gap" => cs.row_gap = parse_gap_length(value)?,
        "flex-grow" => cs.flex_grow = parse_non_neg_number(value)?,
        "flex-shrink" => cs.flex_shrink = parse_non_neg_number(value)?,
        "flex-basis" => cs.flex_basis = parse_flex_basis(value)?,
        "order" => cs.order = parse_integer(value.trim())?,
        "flex" => apply_flex_shorthand(cs, value)?,
        "gap" => {
            let fields = split_components(value);
            (cs.row_gap, cs.column_gap) = match fields.as_slice() {
                [both] => {
                    let g = parse_gap_length(both)?;
                    (g, g)
                }
                [row, column] => (parse_gap_length(row)?, parse_gap_length(column)?),
                _ => return None,
            };
        }
        "grid-template-columns" => cs.grid_template_columns = parse_track_list(value)?,
        "grid-template-rows" => cs.grid_template_rows = parse_track_list(value)?,
        "grid-template-areas" => cs.grid_template_areas = parse_template_areas(value)?,
        "grid-auto-columns" => cs.grid_auto_columns = parse_track_list(value)?.expand(0.0),
        "grid-auto-rows" => cs.grid_auto_rows = parse_track_list(value)?.expand(0.0),
        "grid-auto-flow" => cs.grid_auto_flow = normalize_auto_flow(value)?.into(),
        "grid-column" => {
            (cs.grid_placement.col_start, cs.grid_placement.col_end) =
                parse_grid_column_row(value)?;
        }
        "grid-row" => {
            (cs.grid_placement.row_start, cs.grid_placement.row_end) =
                parse_grid_column_row(value)?;
        }
        "grid-area" => cs.grid_placement = parse_grid_area(value)?,
        "place-items" => apply_place_pair(cs, value, "align-items", "justify-items")?,
        "place-content" => apply_place_pair(cs, value, "align-content", "justify-content")?,
        "place-self" => apply_place_pair(cs, value, "align-self", "justify-self")?,
        "grid-template" => parse_grid_template(value)?.apply(cs),
        "grid" => parse_grid_shorthand(value)?.apply(cs),
        _ => return None,
    }
    Some(())
}

const BREAK_OUTSIDE: [&str; 9] = [
    "auto",
    "avoid",
    "avoid-page",
    "page",
    "always",
    "left",
    "right",
    "recto",
    "verso",
];
const FLEX_DIRECTIONS: [&str; 4] = ["row", "row-reverse", "column", "column-reverse"];
const FLEX_WRAPS: [&str; 3] = ["nowrap", "wrap", "wrap-reverse"];

/// One to four lengths as the four sides.
fn box_lengths(value: &str, parse: fn(&str) -> Option<Length>) -> Option<[Length; 4]> {
    let [t, r, b, l] = expand_box(&split_components(value))?;
    Some([parse(&t)?, parse(&r)?, parse(&b)?, parse(&l)?])
}

/// `border-spacing`: one or two lengths that are not `auto` and not a
/// percentage.
fn apply_border_spacing(cs: &mut ComputedStyle, value: &str) -> Option<()> {
    let mut tz = Tokenizer::new(value);
    let mut lens = Vec::new();
    loop {
        let tok = tz.next();
        match tok.kind {
            TokenKind::Eof => break,
            TokenKind::Whitespace => continue,
            _ => {}
        }
        let l = crate::value::parse_length(&tok)
            .filter(|l| !matches!(l.unit, LengthUnit::Auto | LengthUnit::Percent))?;
        lens.push(l.value);
    }
    (cs.border_spacing_h, cs.border_spacing_v) = match lens.as_slice() {
        [both] => (*both, *both),
        [h, v] => (*h, *v),
        _ => return None,
    };
    Some(())
}

/// The width, style and colour of one side of a border; a colour of `None`
/// is `currentcolor`.
type BorderSide = (Length, Text, Option<Rgba8>);

/// The width, style and colour of a `border` or `border-<side>` shorthand,
/// in any order, each one time. A part that the value does not give is its
/// initial value: `medium`, `none` and `currentcolor`. `None` if a
/// component is none of the three.
fn border_side(value: &str) -> Option<BorderSide> {
    let (mut width, mut style, mut color) = (None, None, None);
    let comps = split_components(value);
    if comps.is_empty() {
        return None;
    }
    for comp in comps {
        if let Some(l) = line_width(&comp) {
            set_once(&mut width, l)?;
        } else if let Some(s) = border_style(&comp) {
            set_once(&mut style, s)?;
        } else {
            set_once(&mut color, border_color(&comp)?)?;
        }
    }
    Some((
        width.unwrap_or(MEDIUM_BORDER),
        style.unwrap_or(Text::Static("none")),
        color.flatten(),
    ))
}

/// Sets one side of a border (0 top, 1 right, 2 bottom, 3 left).
fn set_border_side(cs: &mut ComputedStyle, side: usize, (width, style, color): BorderSide) {
    let (w, s) = match side {
        0 => (&mut cs.border_top_width, &mut cs.border_top_style),
        1 => (&mut cs.border_right_width, &mut cs.border_right_style),
        2 => (&mut cs.border_bottom_width, &mut cs.border_bottom_style),
        _ => (&mut cs.border_left_width, &mut cs.border_left_style),
    };
    (*w, *s) = (width, style);
    set_border_color(cs, side, color);
}

/// Sets a component of a shorthand; `None` if it was set before.
fn set_once<T>(slot: &mut Option<T>, value: T) -> Option<()> {
    slot.replace(value).is_none().then_some(())
}

/// `flex-flow`: a direction and a wrap, in any order, each one time. Each
/// of the two that the value does not give is its initial value.
fn parse_flex_flow(value: &str) -> Option<(Text, Text)> {
    let comps = split_components(value);
    if comps.is_empty() {
        return None;
    }
    let (mut direction, mut wrap) = (None, None);
    for comp in comps {
        if let Some(d) = keyword(&comp, &FLEX_DIRECTIONS) {
            set_once(&mut direction, d)?;
        } else {
            set_once(&mut wrap, keyword(&comp, &FLEX_WRAPS)?)?;
        }
    }
    Some((
        direction.unwrap_or("row".into()),
        wrap.unwrap_or("nowrap".into()),
    ))
}

/// `list-style`: a position, an image and a type, in any order, each one
/// time (CSS Lists 3 §3.1). The image is not modelled. `none` is the image
/// or the type, whichever the value does not give. A part that is not given
/// is its initial value (`outside`, `disc`).
fn parse_list_style(value: &str) -> Option<(Text, Text)> {
    let comps = split_components(value);
    if comps.is_empty() {
        return None;
    }
    let (mut position, mut image, mut list_type, mut nones) = (None, None, None, 0);
    for comp in &comps {
        if let Some(p) = keyword(&comp.to_ascii_lowercase(), &["inside", "outside"]) {
            set_once(&mut position, p)?;
        } else if comp.eq_ignore_ascii_case("none") {
            nones += 1;
        } else if has_fold_prefix(comp, "url(") || parse_background_image(comp).is_some() {
            set_once(&mut image, ())?;
        } else {
            set_once(&mut list_type, raw(comp))?;
        }
    }
    // Each `none` fills the image or the type.
    let free = usize::from(image.is_none()) + usize::from(list_type.is_none());
    if nones > free {
        return None;
    }
    if nones > 0 && list_type.is_none() {
        list_type = Some("none".into());
    }
    Some((
        position.unwrap_or("outside".into()),
        list_type.unwrap_or("disc".into()),
    ))
}

/// The line of `text-decoration` (`shorthand`) or `text-decoration-line`:
/// `underline` or `line-through` (the first of the two in the value), else
/// `none`. Overline, blink, the style, the colour and the thickness are
/// valid in the shorthand and not modelled. Each component is given one
/// time; `None` for a value with a component that is not valid.
fn parse_text_decoration(value: &str, shorthand: bool) -> Option<&'static str> {
    const LINES: [&str; 4] = ["underline", "overline", "line-through", "blink"];
    const STYLES: [&str; 5] = ["solid", "double", "dotted", "dashed", "wavy"];
    let comps = split_components(value);
    if comps.is_empty() {
        return None;
    }
    let (mut none, mut style, mut color, mut thickness) = (None, None, None, None);
    let mut lines: Vec<&str> = Vec::new();
    for comp in &comps {
        let lower = comp.to_ascii_lowercase();
        if lower == "none" {
            set_once(&mut none, ())?;
        } else if let Some(line) = LINES.iter().find(|l| **l == lower) {
            if lines.contains(line) {
                return None;
            }
            lines.push(*line);
        } else if !shorthand {
            return None;
        } else if STYLES.contains(&lower.as_str()) {
            set_once(&mut style, ())?;
        } else if matches!(lower.as_str(), "auto" | "from-font") || length_not_auto(comp).is_some()
        {
            set_once(&mut thickness, ())?;
        } else {
            set_once(&mut color, parse_color(comp)?)?;
        }
    }
    if none.is_some() && !lines.is_empty() {
        return None;
    }
    let modelled = lines
        .into_iter()
        .find(|l| matches!(*l, "underline" | "line-through"));
    Some(modelled.unwrap_or("none"))
}

/// `flex`: `none`, `auto`, `initial`, or one to three components (grow,
/// shrink, basis). With components, a part that is not given is 1, 1, 0 %.
fn apply_flex_shorthand(cs: &mut ComputedStyle, value: &str) -> Option<()> {
    let v = value.trim();
    let preset = match v.to_ascii_lowercase().as_str() {
        "none" => Some((0.0, 0.0)),
        "auto" => Some((1.0, 1.0)),
        "initial" => Some((0.0, 1.0)),
        _ => None,
    };
    if let Some((grow, shrink)) = preset {
        (cs.flex_grow, cs.flex_shrink, cs.flex_basis) = (grow, shrink, Length::AUTO);
        return Some(());
    }
    let fields = split_components(v);
    if fields.is_empty() || fields.len() > 3 {
        return None;
    }
    let mut basis = None;
    let mut nums = Vec::new();
    for f in &fields {
        // A basis is a keyword, a dimension or a percentage; a number with
        // no unit is grow or shrink.
        let is_basis_token = matches!(f.trim(), "auto" | "content")
            || matches!(
                Tokenizer::new(f).next().kind,
                TokenKind::Dimension | TokenKind::Percent
            );
        let n = parse_non_neg_number(f);
        match parse_flex_basis(f).filter(|_| is_basis_token) {
            Some(b) => set_once(&mut basis, b)?,
            // CSS Flexbox 1 §7.2: a unitless zero after the two factors is
            // the basis (`flex: 1 1 0`).
            None if nums.len() == 2 && n == Some(0.0) => set_once(&mut basis, Length::ZERO)?,
            None => nums.push(n?),
        }
    }
    if nums.len() > 2 {
        return None;
    }
    cs.flex_grow = nums.first().copied().unwrap_or(1.0);
    cs.flex_shrink = nums.get(1).copied().unwrap_or(1.0);
    cs.flex_basis = basis.unwrap_or(Length::percent(0.0));
    Some(())
}

/// The value of an alignment property: one of its keywords, with the words
/// of `last baseline` separated by one space; `first baseline` is
/// `baseline` (CSS Box Alignment 3 §4.2).
fn alignment_value(property: &str, value: &str) -> Option<Text> {
    let words: Vec<&str> = value.split_ascii_whitespace().collect();
    match words.as_slice() {
        [first, base] if first.eq_ignore_ascii_case("first") => {
            keyword(base, alignment_keywords(property)).filter(|k| *k == "baseline")
        }
        [last, base]
            if last.eq_ignore_ascii_case("last") && base.eq_ignore_ascii_case("baseline") =>
        {
            keyword("last baseline", alignment_keywords(property))
        }
        [one] => keyword(one, alignment_keywords(property)),
        _ => None,
    }
}

/// The keywords of an alignment property.
fn alignment_keywords(property: &str) -> &'static [&'static str] {
    match property {
        "justify-content" => &[
            "flex-start",
            "flex-end",
            "center",
            "space-between",
            "space-around",
            "space-evenly",
            "start",
            "end",
            "stretch",
            "normal",
        ],
        "align-items" => &[
            "stretch",
            "flex-start",
            "flex-end",
            "center",
            "baseline",
            "last baseline",
            "start",
            "end",
            "self-start",
            "self-end",
            "normal",
        ],
        "align-self" => &[
            "auto",
            "stretch",
            "flex-start",
            "flex-end",
            "center",
            "baseline",
            "last baseline",
            "start",
            "end",
            "self-start",
            "self-end",
            "normal",
        ],
        "justify-items" => &[
            "start",
            "end",
            "center",
            "stretch",
            "baseline",
            "last baseline",
            "flex-start",
            "flex-end",
            "self-start",
            "self-end",
            "left",
            "right",
            "normal",
        ],
        "justify-self" => &[
            "auto",
            "start",
            "end",
            "center",
            "stretch",
            "baseline",
            "last baseline",
            "flex-start",
            "flex-end",
            "self-start",
            "self-end",
            "left",
            "right",
            "normal",
        ],
        "align-content" => &[
            "start",
            "end",
            "center",
            "space-between",
            "space-around",
            "space-evenly",
            "stretch",
            "flex-start",
            "flex-end",
            "normal",
        ],
        _ => &[],
    }
}

/// The field of an alignment property.
fn alignment_field<'a>(cs: &'a mut ComputedStyle, property: &str) -> &'a mut Text {
    match property {
        "justify-content" => &mut cs.justify_content,
        "align-items" => &mut cs.align_items,
        "align-self" => &mut cs.align_self,
        "justify-items" => &mut cs.justify_items,
        "justify-self" => &mut cs.justify_self,
        _ => &mut cs.align_content,
    }
}

/// `place-items`, `place-content`, `place-self`: the align value, then the
/// justify value (the same if one is given). Both must be valid.
fn apply_place_pair(cs: &mut ComputedStyle, value: &str, align: &str, justify: &str) -> Option<()> {
    let fields = split_components(value);
    let (first, last) = match fields.as_slice() {
        [one] => (one, one),
        [first, last] => (first, last),
        _ => return None,
    };
    let a = keyword(first, alignment_keywords(align))?;
    let j = keyword(last, alignment_keywords(justify))?;
    *alignment_field(cs, align) = a;
    *alignment_field(cs, justify) = j;
    Some(())
}

/// A track list, or `none` (no explicit tracks).
fn track_list_or_none(s: &str) -> Option<TrackList> {
    if s.trim().eq_ignore_ascii_case("none") {
        return Some(TrackList::default());
    }
    parse_track_list(s)
}

/// The explicit grid of `grid-template` or `grid`.
struct GridTemplate {
    rows: TrackList,
    columns: TrackList,
    areas: GridAreas,
}

impl GridTemplate {
    fn apply(self, cs: &mut ComputedStyle) {
        cs.grid_template_rows = self.rows;
        cs.grid_template_columns = self.columns;
        cs.grid_template_areas = self.areas;
    }
}

/// `grid-template`: `<rows> / <columns>`, where the rows can have area
/// strings between the track sizes. `None` if a part is not valid.
fn parse_grid_template(value: &str) -> Option<GridTemplate> {
    let parts = split_slash_parts(value)?;
    let [rows, columns] = parts.as_slice() else {
        return None;
    };
    let (rows, columns) = (rows.trim(), columns.trim());
    let columns = track_list_or_none(columns)?;
    if !rows.contains(['"', '\'']) {
        return Some(GridTemplate {
            rows: track_list_or_none(rows)?,
            columns,
            areas: GridAreas::default(),
        });
    }
    // The strings are the areas; the other tokens are the row tracks.
    let (mut areas, mut tracks) = (String::new(), String::new());
    let mut tz = Tokenizer::new(rows);
    loop {
        let tok = tz.next();
        match tok.kind {
            TokenKind::Eof => break,
            TokenKind::Whitespace => {
                areas.push(' ');
                tracks.push(' ');
            }
            TokenKind::String => {
                areas.push('"');
                areas.push_str(tok.text);
                areas.push_str("\" ");
            }
            _ => {
                tracks.push_str(&tok.source());
                tracks.push(' ');
            }
        }
    }
    // A row with no track size is `auto` (no explicit size here).
    let rows = if tracks.trim().is_empty() {
        TrackList::default()
    } else {
        parse_track_list(&tracks)?
    };
    Some(GridTemplate {
        rows,
        columns,
        areas: parse_template_areas(&areas)?,
    })
}

/// The value of the `grid` shorthand: each grid property.
struct GridShorthand {
    template: GridTemplate,
    auto_rows: Vec<TrackSize>,
    auto_columns: Vec<TrackSize>,
    auto_flow: &'static str,
}

impl GridShorthand {
    fn apply(self, cs: &mut ComputedStyle) {
        self.template.apply(cs);
        cs.grid_auto_rows = self.auto_rows;
        cs.grid_auto_columns = self.auto_columns;
        cs.grid_auto_flow = self.auto_flow.into();
    }
}

/// `grid`: a `grid-template` value, or one side is `auto-flow [dense]
/// [<tracks>]` and the other side is the explicit tracks of the other axis.
/// Each grid property that the value does not give is its initial value.
fn parse_grid_shorthand(value: &str) -> Option<GridShorthand> {
    let v = value.trim();
    if !v.to_ascii_lowercase().contains("auto-flow") {
        return Some(GridShorthand {
            template: parse_grid_template(v)?,
            auto_rows: Vec::new(),
            auto_columns: Vec::new(),
            auto_flow: "row",
        });
    }
    let parts = split_slash_parts(v)?;
    let [left, right] = parts.as_slice() else {
        return None;
    };
    let (left, right) = (left.trim(), right.trim());
    // The text after `auto-flow`: whether it has `dense`, and the tracks.
    let auto_flow = |side: &str| -> Option<Option<(bool, Vec<TrackSize>)>> {
        if !has_fold_prefix(side, "auto-flow") {
            return Some(None);
        }
        let rest = side["auto-flow".len()..].trim();
        let dense = has_fold_prefix(rest, "dense");
        let tracks = if dense {
            rest["dense".len()..].trim()
        } else {
            rest
        };
        let tracks = if tracks.is_empty() {
            Vec::new()
        } else {
            parse_track_list(tracks)?.expand(0.0)
        };
        Some(Some((dense, tracks)))
    };
    let empty = || TrackList::default();
    let template = |rows, columns| GridTemplate {
        rows,
        columns,
        areas: GridAreas::default(),
    };
    if let Some((dense, tracks)) = auto_flow(left)? {
        return Some(GridShorthand {
            template: template(empty(), track_list_or_none(right)?),
            auto_rows: tracks,
            auto_columns: Vec::new(),
            auto_flow: if dense { "row dense" } else { "row" },
        });
    }
    let (dense, tracks) = auto_flow(right)??;
    Some(GridShorthand {
        template: template(track_list_or_none(left)?, empty()),
        auto_rows: Vec::new(),
        auto_columns: tracks,
        auto_flow: if dense { "column dense" } else { "column" },
    })
}

/// The value of one layer of the `background` shorthand.
struct BackgroundShorthand {
    color: Rgba8,
    has_color: bool,
    image: Text,
    gradient: Option<Box<Gradient>>,
    repeat: BackgroundRepeat,
    position: BackgroundPos,
    size: BackgroundSize,
    origin: Text,
    clip: Text,
    attach: Text,
}

/// `background`: layers with commas between them. Only the last layer can
/// have a colour. Each longhand gets the list of the values of the layers.
fn apply_background(cs: &mut ComputedStyle, value: &str) -> Option<()> {
    let parts = split_top_level_commas(value);
    let parsed = parts
        .iter()
        .map(|part| parse_background_shorthand(part))
        .collect::<Option<Vec<_>>>()?;
    let (last, others) = parsed.split_last()?;
    if others.iter().any(|p| p.has_color) {
        return None;
    }
    fn list<T: Clone>(
        parsed: &[BackgroundShorthand],
        f: impl Fn(&BackgroundShorthand) -> &T,
    ) -> BgList<T> {
        parsed.iter().map(|p| f(p).clone()).collect()
    }
    cs.background_color = last.color;
    cs.background_layers = parsed
        .iter()
        .map(|p| BackgroundLayer {
            image: p.image.clone(),
            gradient: p.gradient.clone(),
        })
        .collect();
    cs.background_image = parsed[0].image.clone();
    cs.background_gradient = parsed[0].gradient.clone();
    cs.background_repeat = list(&parsed, |p| &p.repeat);
    cs.background_position = list(&parsed, |p| &p.position);
    cs.background_size = list(&parsed, |p| &p.size);
    cs.background_origin = list(&parsed, |p| &p.origin);
    cs.background_clip = list(&parsed, |p| &p.clip);
    cs.background_attach = list(&parsed, |p| &p.attach);
    Some(())
}

fn parse_background_shorthand(value: &str) -> Option<BackgroundShorthand> {
    let mut out = BackgroundShorthand {
        color: Rgba8::default(),
        has_color: false,
        image: Text::EMPTY,
        gradient: None,
        repeat: BackgroundRepeat::default(),
        position: INITIAL_POSITION,
        size: BackgroundSize::default(),
        origin: "padding-box".into(),
        clip: "border-box".into(),
        attach: "scroll".into(),
    };
    let comps = background_components(value);
    // Each component is given one time at most (CSS Backgrounds 3 §3.10).
    let (mut image, mut repeat, mut attach, mut color, mut position) =
        (false, false, false, false, false);
    let mut boxes = 0;
    let mut i = 0;
    while i < comps.len() {
        let comp = &comps[i];
        let lower = comp.to_ascii_lowercase();
        i += 1;
        if is_repeat_component(comp) {
            // A `<repeat-style>` is one or two components.
            once(&mut repeat)?;
            let start = i - 1;
            if comps.get(i).is_some_and(|c| is_repeat_component(c)) {
                i += 1;
            }
            let parts: Vec<&str> = comps[start..i].iter().map(String::as_str).collect();
            out.repeat = parse_repeat_style(&parts)?;
        } else if let Some(k) = keyword(&lower, &["scroll", "fixed", "local"]) {
            once(&mut attach)?;
            out.attach = k;
        } else if let Some(k) = keyword(&lower, &["border-box", "padding-box", "content-box"]) {
            // One box is the origin and the clip; a second is the clip.
            boxes += 1;
            match boxes {
                1 => (out.origin, out.clip) = (k.clone(), k),
                2 => out.clip = k,
                _ => return None,
            }
        } else if let Some((url, gradient)) = parse_background_image(comp) {
            once(&mut image)?;
            (out.image, out.gradient) = (url, gradient);
        } else if let Some(c) = parse_color(comp) {
            once(&mut color)?;
            (out.color, out.has_color) = (c, true);
        } else if is_position_component(comp) {
            // The position is the run of position components, and the size
            // is after a `/` that follows it.
            once(&mut position)?;
            let start = i - 1;
            while comps.get(i).is_some_and(|c| is_position_component(c)) {
                i += 1;
            }
            out.position = parse_background_position(&comps[start..i].join(" "))?;
            if comps.get(i).map(String::as_str) == Some("/") {
                let start = i + 1;
                i = start;
                while i < start + 2 && comps.get(i).is_some_and(|c| is_size_component(c)) {
                    i += 1;
                }
                out.size = parse_background_size(&comps[start..i].join(" "))?;
            }
        } else {
            return None;
        }
    }
    Some(out)
}

/// Marks a component of the `background` shorthand as seen; `None` if it
/// was seen before.
fn once(seen: &mut bool) -> Option<()> {
    (!std::mem::replace(seen, true)).then_some(())
}

/// A component of `<bg-size>`: `auto`, `cover`, `contain` or a length.
fn is_size_component(comp: &str) -> bool {
    matches!(
        comp.to_ascii_lowercase().as_str(),
        "auto" | "cover" | "contain"
    ) || length_value(comp).is_some()
}

/// The components of a `background` layer: [`split_components`], with each
/// `/` that is not in parentheses as a component of its own.
fn background_components(value: &str) -> Vec<String> {
    let mut out = Vec::new();
    for comp in split_components(value) {
        let mut depth = 0u32;
        let mut start = 0;
        for (i, c) in comp.bytes().enumerate() {
            match c {
                b'(' => depth += 1,
                b')' => depth = depth.saturating_sub(1),
                b'/' if depth == 0 => {
                    out.push(comp[start..i].to_string());
                    out.push("/".to_string());
                    start = i + 1;
                }
                _ => {}
            }
        }
        out.push(comp[start..].to_string());
    }
    out.retain(|c| !c.is_empty());
    out
}

fn overflow_keyword(v: &str) -> Option<Text> {
    keyword(v, &["visible", "hidden", "scroll", "auto", "clip"])
}

/// `overflow`: one or two keywords (x, y). The style has one value: the
/// first that clips, else the second.
fn parse_overflow_shorthand(value: &str) -> Option<Text> {
    let comps = split_components(value);
    let first = overflow_keyword(comps.first()?)?;
    match comps.as_slice() {
        [_] => Some(first),
        [_, second] => {
            let second = overflow_keyword(second)?;
            Some(if first != "visible" { first } else { second })
        }
        _ => None,
    }
}

/// The ratio of `larger` and `smaller` (CSS Fonts 4 §2.5 suggests 1.2).
const RELATIVE_SIZE_RATIO: f64 = 1.2;

/// A computed `font-size` (CSS Fonts 4 §2.5): a length that is not
/// negative, a percentage, an absolute-size keyword, or `larger` or
/// `smaller`. `em`, percentages and the relative keywords are of `parent`,
/// the computed font size of the parent. The number of a px or pt length
/// is kept (the style reads px as pt).
fn font_size_value(s: &str, parent: f64) -> Option<f64> {
    if let Some(l) = length_not_auto(s) {
        let size = match l.unit {
            LengthUnit::Em => l.value * parent,
            LengthUnit::Percent => l.value / 100.0 * parent,
            _ => l.value,
        };
        return (size >= 0.0).then_some(size);
    }
    // The absolute sizes for a `medium` of 16px, as in browsers.
    Some(match s.to_ascii_lowercase().as_str() {
        "xx-small" => 9.0,
        "x-small" => 10.0,
        "small" => 13.0,
        "medium" => 16.0,
        "large" => 18.0,
        "x-large" => 24.0,
        "xx-large" => 32.0,
        "xxx-large" => 48.0,
        "larger" => parent * RELATIVE_SIZE_RATIO,
        "smaller" => parent / RELATIVE_SIZE_RATIO,
        _ => return None,
    })
}

/// A `line-height`: `normal` ([`Length::AUTO`]), a number, or a length. Em
/// and percent stay; [`ComputedStyle::resolve_font_relative`] resolves them
/// with the computed font size of the element.
fn line_height_value(value: &str) -> Option<Length> {
    if is_keyword(value, "normal") {
        return Some(Length::AUTO);
    }
    parse_number_or_length(&single_token(value)?)
}

/// The computed `font-weight` (CSS Fonts 4 §2.2: normal | bold | bolder |
/// lighter | <number [1,1000]>, keywords in ASCII case) of an element whose
/// parent has the weight `parent`; `None` if the value is not valid.
/// `bolder` and `lighter` follow the table of relative weights.
pub fn font_weight(value: &str, parent: f64) -> Option<f64> {
    Some(match value.to_ascii_lowercase().as_str() {
        "normal" => 400.0,
        "bold" => 700.0,
        "bolder" if parent < 350.0 => 400.0,
        "bolder" if parent < 550.0 => 700.0,
        "bolder" if parent < 900.0 => 900.0,
        "bolder" => parent,
        "lighter" if parent < 100.0 => parent,
        "lighter" if parent < 550.0 => 100.0,
        "lighter" if parent < 750.0 => 400.0,
        "lighter" => 700.0,
        _ => parse_number(value).filter(|w| (1.0..=1000.0).contains(w))?,
    })
}

/// True if a weight selects the bold face. The faces have two weights, 400
/// and 700, and font matching (CSS Fonts 4 §5.2) selects 700 for a weight
/// above 500.
pub fn is_bold_weight(weight: f64) -> bool {
    weight > 500.0
}

/// A `font-style` (CSS Fonts 4 §2.4: normal | italic | oblique
/// <angle [-90deg,90deg]>?), from its components, as whether it is
/// slanted; `None` if it is not valid. `oblique 0deg` is upright.
fn font_style_is_italic(comps: &[String]) -> Option<bool> {
    let keyword = comps.first()?.to_ascii_lowercase();
    match (keyword.as_str(), &comps[1..]) {
        ("normal", []) => Some(false),
        ("italic" | "oblique", []) => Some(true),
        ("oblique", [angle]) => {
            let deg = parse_angle_deg(angle).filter(|d| (-90.0..=90.0).contains(d))?;
            Some(deg != 0.0)
        }
        _ => None,
    }
}

/// The value of the `font` shorthand.
struct FontShorthand {
    weight: f64,
    italic: bool,
    size: f64,
    line_height: Length,
    family: Text,
}

impl FontShorthand {
    fn apply(self, cs: &mut ComputedStyle) {
        (cs.font_weight, cs.italic, cs.font_size_pt) = (self.weight, self.italic, self.size);
        (cs.line_height, cs.font_family) = (self.line_height, self.family);
    }
}

/// `font`: `[style || variant || weight || width]? size [/ line-height]?
/// family` (CSS Fonts 4 §2.8). The size is the first component that is a
/// size. Each part that the value does not give is its initial value. The
/// variant and the width are valid and not modelled. `None` if a component
/// is not valid. A relative size or weight is of `parent`; `em` and
/// percentages in the line height are of the computed font size, as for
/// `line-height`.
fn parse_font(value: &str, parent: ParentFont) -> Option<FontShorthand> {
    const WIDTHS: [&str; 8] = [
        "ultra-condensed",
        "extra-condensed",
        "condensed",
        "semi-condensed",
        "semi-expanded",
        "expanded",
        "extra-expanded",
        "ultra-expanded",
    ];
    let comps = background_components(value);
    let size_idx = comps
        .iter()
        .position(|c| font_size_value(c, parent.size).is_some())?;
    let (mut style, mut variant, mut weight, mut width) = (None, None, None, None);
    let mut parts = &comps[..size_idx];
    // Four parts at most; `oblique` with its angle is one part.
    for _ in 0..4 {
        let Some(c) = parts.first() else { break };
        let lower = c.to_ascii_lowercase();
        let mut len = 1;
        match lower.as_str() {
            // `normal` is a value of each of the four.
            "normal" => {}
            "italic" | "oblique" => {
                if lower == "oblique" && parts.get(1).is_some_and(|a| parse_angle_deg(a).is_some())
                {
                    len = 2;
                }
                set_once(&mut style, font_style_is_italic(&parts[..len])?)?
            }
            "small-caps" => set_once(&mut variant, ())?,
            _ if WIDTHS.contains(&lower.as_str()) => set_once(&mut width, ())?,
            _ => set_once(&mut weight, font_weight(c, parent.weight)?)?,
        }
        parts = &parts[len..];
    }
    if !parts.is_empty() {
        return None;
    }
    let size = font_size_value(&comps[size_idx], parent.size)?;
    let mut rest = &comps[size_idx + 1..];
    let mut line_height = Length::AUTO;
    if rest.first().map(String::as_str) == Some("/") {
        line_height = line_height_value(rest.get(1)?)?;
        rest = &rest[2..];
    }
    if rest.is_empty() || rest.iter().any(|c| c == "/") {
        return None; // no family
    }
    Some(FontShorthand {
        weight: weight.unwrap_or(400.0),
        italic: style.unwrap_or(false),
        size,
        line_height,
        family: clean_family_list(&rest.join(" ")),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const PARENT: ParentFont = ParentFont {
        size: 16.0,
        weight: 400.0,
    };

    fn style(decls: &[(&str, &str)]) -> ComputedStyle {
        let mut cs = ComputedStyle::initial();
        for (p, v) in decls {
            apply_declaration(&mut cs, p, v, PARENT);
        }
        cs.resolve_computed();
        cs
    }

    fn px(v: f64) -> Length {
        Length::new(v, LengthUnit::Px)
    }

    // CSS Values 4 §2.2: a shorthand value with a component that its grammar
    // does not have, or with a component two times, is invalid as a whole.
    #[test]
    fn shorthands_with_an_unknown_component_are_invalid() {
        let base = [
            ("border", "2px dashed blue"),
            ("flex-flow", "row-reverse wrap"),
            ("list-style", "inside square"),
            ("font", "italic 12px serif"),
            ("text-decoration", "underline"),
            ("grid-template", "10px / 20px"),
            ("place-items", "end"),
        ];
        let initial = style(&base);
        for (property, value) in [
            ("border", "1px bogus red"),
            ("border", "1px solid red solid"),
            ("border-top", "bogus"),
            ("border-left", "1px 2px"),
            ("flex-flow", "column bogus"),
            ("flex-flow", "column row"),
            ("list-style", "outside circle disc"),
            ("list-style", "inside outside"),
            ("font", "bogus 12px serif"),
            ("font", "bold bold 12px serif"),
            ("text-decoration", "line-through bogus"),
            ("text-decoration-line", "line-through red"),
            ("grid-template", "30px / bogus"),
            ("grid-template", "bogus / 30px"),
            ("grid", "auto-flow 5px / bogus"),
            ("place-items", "center bogus"),
        ] {
            let mut cs = initial.clone();
            apply_declaration(&mut cs, property, value, PARENT);
            assert!(cs == initial, "{property}: {value}");
        }
        // The components that the grammar has but the style does not model
        // are valid.
        let cs = style(&[
            ("text-decoration", "red wavy line-through 2px"),
            ("font", "small-caps condensed 700 12px serif"),
            ("list-style", "url(a.png) square inside"),
        ]);
        assert_eq!(
            (
                cs.text_decoration_line.as_str(),
                cs.bold(),
                cs.font_size_pt,
                cs.list_style_type.as_str()
            ),
            ("line-through", true, 12.0, "square")
        );
    }

    #[test]
    fn boxes() {
        let cs = style(&[
            ("margin", "1px 2px 3px"),
            ("padding", "1px auto"),
            ("border", "2px DASHED red"),
            ("border-left", "blue"),
        ]);
        assert_eq!(
            (
                cs.margin_top,
                cs.margin_right,
                cs.margin_bottom,
                cs.margin_left
            ),
            (px(1.0), px(2.0), px(3.0), px(2.0))
        );
        assert_eq!(cs.padding_top, Length::ZERO); // `auto` makes the padding shorthand invalid
        assert_eq!(
            (
                cs.border_top_width,
                cs.border_top_style.as_str(),
                cs.border_top_color.r
            ),
            (px(2.0), "dashed", 255)
        );
        assert_eq!(
            (
                cs.border_left_width,
                cs.border_left_style.as_str(),
                cs.border_left_color.b
            ),
            // The width of a side with the style `none` is 0.
            (Length::ZERO, "none", 255)
        );
        // CSS Backgrounds 3 §3.2, §3.3: the initial width is `medium` and
        // the initial colour `currentcolor`, which is the `color` of the
        // element also when `color` comes later; `thin`, `medium` and
        // `thick` are widths; a percentage is not.
        let cs = style(&[
            ("border-style", "solid"),
            ("border-left-width", "THICK"),
            ("border-right", "thin solid"),
            ("border-bottom-color", "currentColor"),
            ("border-top-color", "red"),
            ("color", "rgb(0, 0, 255)"),
            ("border-bottom-width", "10%"),
        ]);
        assert_eq!(
            [
                cs.border_top_width,
                cs.border_right_width,
                cs.border_bottom_width,
                cs.border_left_width
            ],
            [px(3.0), px(1.0), px(3.0), px(5.0)]
        );
        assert_eq!(
            [
                cs.border_top_color,
                cs.border_right_color,
                cs.border_bottom_color,
                cs.border_left_color
            ],
            [
                Rgba8::new(255, 0, 0, 255),
                Rgba8::new(0, 0, 255, 255),
                Rgba8::new(0, 0, 255, 255),
                Rgba8::new(0, 0, 255, 255)
            ]
        );
        // The order of the width and the style does not matter.
        let cs = style(&[("border-width", "4px"), ("border-style", "solid")]);
        assert_eq!(cs.border_top_width, px(4.0));
        let cs = style(&[
            ("border-style", "solid bogus"),
            ("border-color", "red #00f"),
            ("border-width", "1px 2px 3px 4px 5px"),
        ]);
        assert_eq!(
            (
                cs.border_top_style.as_str(),
                cs.border_right_color.b,
                cs.border_top_width
            ),
            ("", 255, Length::ZERO)
        );
        let cs = style(&[
            ("border-radius", "4px / 8px"),
            ("border-top-left-radius", "1px"),
            ("border-spacing", "2px 3pt"),
        ]);
        assert_eq!(
            (
                cs.border_top_left_radius.v.value,
                cs.border_top_right_radius.v.value
            ),
            (1.0, 8.0)
        );
        // 3pt is 4px (CSS Values 4 §6.2).
        assert_eq!((cs.border_spacing_h, cs.border_spacing_v), (2.0, 4.0));
    }

    #[test]
    fn text() {
        let cs = style(&[("font", "italic bold 12px/1.5 'Times New Roman', serif")]);
        assert!(cs.bold() && cs.italic);
        assert_eq!(
            (cs.font_size_pt, cs.line_height, cs.font_family.as_str()),
            (
                12.0,
                Length::new(1.5, LengthUnit::Number),
                "Times New Roman, serif"
            )
        );
        let cs = style(&[
            ("font-size", "20px"),
            ("line-height", "150%"),
            ("font", "large"),
            ("font-weight", "500"),
        ]);
        assert_eq!(
            (cs.font_size_pt, cs.line_height, cs.bold()),
            (20.0, Length::new(30.0, LengthUnit::Pt), false)
        );
        let cs = style(&[
            ("text-decoration", "underline dotted"),
            ("text-align", "match-parent"),
            ("letter-spacing", "2px"),
            ("letter-spacing", " normal "),
        ]);
        assert_eq!(
            (
                cs.text_decoration_line.as_str(),
                cs.text_align.as_str(),
                cs.letter_spacing
            ),
            ("underline", "start", Length::ZERO)
        );
        let cs = style(&[
            ("font-family", " , ,"),
            ("page", "Auto"),
            ("writing-mode", "lr-tb"),
            ("text-orientation", "sideways-right"),
        ]);
        assert_eq!(
            (
                cs.font_family.as_str(),
                cs.page.as_str(),
                cs.writing_mode.as_str(),
                cs.text_orientation.as_str()
            ),
            (" , ,", "", "horizontal-tb", "sideways")
        );
    }

    // CSS Syntax 3 §2.1 and CSS Values 4 §2.2: keywords are ASCII
    // case-insensitive. A character that only Unicode folding maps to an
    // ASCII letter (U+017F long s, U+212A Kelvin sign) is not that letter.
    #[test]
    fn keywords_are_ascii_case_insensitive() {
        // A page name is a custom ident, which is case-sensitive (CSS
        // Values 4 §4.2).
        let cs = style(&[("page", "AUTO"), ("page", "Chapter")]);
        assert_eq!(cs.page.as_str(), "Chapter");
        let cs = style(&[("page", "chapter"), ("page", "Auto")]);
        assert_eq!(cs.page.as_str(), "");
        assert!(parse_box_shadow("INSET 1px 1px").is_some_and(|s| s[0].inset));
        assert_eq!(parse_box_shadow("in\u{17F}et 1px 1px"), None);
        assert!(parse_color("BLACK").is_some());
        assert_eq!(parse_color("blac\u{212A}"), None);
        let cs = style(&[("filter", "NONE")]);
        assert_eq!(cs.filter.as_str(), "");
        let cs = style(&[("filter", "\u{212A}")]);
        assert_eq!(cs.filter.as_str(), "\u{212A}");
        let cs = style(&[("position", "running(\u{212A})")]);
        assert_eq!(cs.running_name.as_str(), "\u{212A}");
    }

    // Rule `css-keyword-case`: each keyword of a property value is ASCII
    // case-insensitive (CSS Values 4 §2.2), and the style keeps it in lower
    // case.
    #[test]
    fn property_keywords_have_no_case() {
        let cs = style(&[
            ("line-height", "3"),
            ("line-height", "NORMAL"),
            ("max-width", "5px"),
            ("max-width", "None"),
            ("display", "INLINE-Block"),
            ("text-align", "CENTER"),
            ("z-index", "2"),
            ("z-index", "AUTO"),
            ("flex", "NONE"),
            ("writing-mode", "Vertical-RL"),
            ("letter-spacing", "3px"),
            ("letter-spacing", "Normal"),
            ("float", "LEFT"),
            ("flex-basis", "Content"),
            ("display", "RUN-IN"),
        ]);
        assert_eq!(cs.line_height, Length::AUTO);
        assert_eq!(cs.max_width, Length::AUTO);
        assert_eq!(cs.display.as_str(), "run-in");
        assert_eq!(cs.text_align.as_str(), "center");
        assert!(cs.z_index_auto);
        assert_eq!((cs.flex_grow, cs.flex_shrink), (0.0, 0.0));
        assert_eq!(cs.writing_mode.as_str(), "vertical-rl");
        assert_eq!(cs.letter_spacing, Length::ZERO);
        assert_eq!(cs.float.as_str(), "left");
        assert_eq!(cs.flex_basis.unit, LengthUnit::Content);
        let cs = style(&[("display", "INLINE-Block")]);
        assert_eq!(cs.display.as_str(), "inline-block");
    }

    // Rule `css-grid-abspos-self-align`: CSS Box Alignment 3 §4.2, §6: the
    // self-alignment keywords, `left` and `right` in the inline axis only,
    // and the two-word baseline values.
    #[test]
    fn self_alignment_keywords() {
        let one = |property: &str, value: &str| {
            let cs = style(&[(property, "center"), (property, value)]);
            let field = match property {
                "justify-self" => cs.justify_self,
                "justify-items" => cs.justify_items,
                "align-items" => cs.align_items,
                _ => cs.align_self,
            };
            field.as_str().to_string()
        };
        assert_eq!(one("justify-self", "Self-End"), "self-end");
        assert_eq!(one("justify-items", "left"), "left");
        assert_eq!(one("align-items", "self-start"), "self-start");
        assert_eq!(one("align-self", "LAST  baseline"), "last baseline");
        assert_eq!(one("align-self", "first baseline"), "baseline");
        for bad in ["left", "first center", "last", "baseline last"] {
            assert_eq!(one("align-self", bad), "center", "{bad}");
        }
    }

    // Rule `css-border-longhands`: a `border-*-style` value must be a
    // `<line-style>` and a `border-width` side a `<line-width>` (CSS
    // Backgrounds 3 §3.2, §3.3); a value that is not valid is dropped.
    #[test]
    fn border_longhands_are_validated() {
        let cs = style(&[
            ("border-top-style", "dotted"),
            ("border-top-style", "wavy"),
            ("border-left-style", "SOLID"),
            ("border-right-style", "solid"),
            ("border-right-style", "solid solid"),
            ("border-width", "1px 2px 3px 4px"),
            ("border-width", "10%"),
            ("border-width", "-1px"),
            ("border-bottom-style", "ridge"),
            ("border-style", "solid bogus"),
        ]);
        assert_eq!(cs.border_top_style.as_str(), "dotted");
        assert_eq!(cs.border_left_style.as_str(), "solid");
        assert_eq!(cs.border_right_style.as_str(), "solid");
        assert_eq!(cs.border_bottom_style.as_str(), "ridge");
        assert_eq!(cs.border_left_width, px(4.0));
        let cs = style(&[("border-style", "solid"), ("border-width", "thin THICK")]);
        assert_eq!(
            (cs.border_top_width, cs.border_right_width),
            (px(1.0), px(5.0))
        );
    }

    // Rule `css-inset`: `inset` sets `top`, `right`, `bottom` and `left`
    // with one to four values, as `margin` (CSS Logical 1 §4.3).
    #[test]
    fn inset_sets_the_four_offsets() {
        let cs = style(&[("inset", "1px 2px 3px")]);
        assert_eq!(
            (cs.top, cs.right, cs.bottom, cs.left),
            (px(1.0), px(2.0), px(3.0), px(2.0))
        );
        let cs = style(&[("inset", "auto 10%")]);
        assert_eq!(
            (cs.top, cs.right, cs.bottom, cs.left),
            (
                Length::AUTO,
                Length::percent(10.0),
                Length::AUTO,
                Length::percent(10.0)
            )
        );
        let cs = style(&[("left", "4px"), ("inset", "1px 2px 3px 4px 5px")]);
        assert_eq!(cs.left, px(4.0));
    }

    // Rule `css-single-token`: a value with tokens after its grammar is not
    // valid (CSS Values 4 §2.1), so the declaration is dropped.
    #[test]
    fn tokens_after_a_value_make_it_invalid() {
        let cs = style(&[
            ("width", "10px"),
            ("width", "20px 30px"),
            ("line-height", "2"),
            ("line-height", "1.5 3"),
            ("margin-left", "4px"),
            ("margin-left", "5px x"),
            ("text-indent", "6px"),
            ("text-indent", "7px,"),
        ]);
        assert_eq!(cs.width, px(10.0));
        assert_eq!(cs.line_height, Length::new(2.0, LengthUnit::Number));
        assert_eq!(cs.margin_left, px(4.0));
        assert_eq!(cs.text_indent, px(6.0));
    }

    // CSS Syntax 3 §4.3.12: a number is `[+-]? digits? (. digits)?
    // ([eE] [+-]? digits)?`. Other float forms (`1_000`, `0x1p3`, `inf`,
    // `nan`) are not CSS numbers.
    #[test]
    fn numbers_follow_the_css_grammar() {
        let grow = |v: &str| style(&[("flex-grow", v)]).flex_grow;
        assert_eq!(
            [grow("1e2"), grow("+2"), grow(".5"), grow("2E-1")],
            [100.0, 2.0, 0.5, 0.2]
        );
        for bad in [
            "1_000", "0x1p3", "inf", "Infinity", "nan", "5.", "1e", "--1", "1 2",
        ] {
            assert_eq!(grow(bad), 0.0, "{bad}");
        }
        let cs = style(&[("width", "1e3px"), ("height", "+5px"), ("widows", "+3")]);
        assert_eq!((cs.width, cs.height, cs.widows), (px(1000.0), px(5.0), 3));
        let cs = style(&[("widows", "1_0"), ("orphans", "0x5"), ("line-clamp", "+2")]);
        assert_eq!((cs.widows, cs.orphans, cs.line_clamp), (2, 2, 2));
        assert_eq!(parse_color("rgb(1_0, 0, 0)"), None);
        assert_eq!(
            parse_color("rgb(1e1, 0, 0)"),
            Some(Rgba8::new(10, 0, 0, 255))
        );
        assert_eq!(parse_color("rgb(inf, 0, 0)"), None);
    }

    #[test]
    fn flex_and_grid() {
        let cs = style(&[
            ("flex", "2 3 10px"),
            ("flex-flow", "column wrap"),
            ("gap", "1px 2px"),
            ("order", "-3"),
        ]);
        assert_eq!(
            (cs.flex_grow, cs.flex_shrink, cs.flex_basis),
            (2.0, 3.0, px(10.0))
        );
        assert_eq!(
            (
                cs.flex_direction.as_str(),
                cs.flex_wrap.as_str(),
                cs.row_gap,
                cs.column_gap,
                cs.order
            ),
            ("column", "wrap", px(1.0), px(2.0), -3)
        );
        let cs = style(&[("flex", "1")]);
        assert_eq!(
            (cs.flex_grow, cs.flex_shrink, cs.flex_basis),
            (1.0, 1.0, Length::percent(0.0))
        );
        // A unitless zero after two factors is the basis; a third factor
        // or a second basis is not valid.
        let cs = style(&[("flex", "3 2 0"), ("flex", "1 1 1"), ("flex", "1 0 5px 0")]);
        assert_eq!(
            (cs.flex_grow, cs.flex_shrink, cs.flex_basis),
            (3.0, 2.0, Length::ZERO)
        );
        let cs = style(&[
            ("flex", "none"),
            ("flex-grow", "inf"),
            ("flex-shrink", "-1"),
        ]);
        assert_eq!(
            (cs.flex_grow, cs.flex_shrink, cs.flex_basis),
            (0.0, 0.0, Length::AUTO)
        );
        let cs = style(&[
            ("flex", "1 bogus"),
            ("place-items", "center start"),
            ("place-self", "end"),
        ]);
        assert_eq!(
            (
                cs.flex_grow,
                cs.align_items.as_str(),
                cs.justify_items.as_str(),
                cs.justify_self.as_str()
            ),
            (0.0, "center", "start", "end")
        );
        let cs = style(&[
            ("grid-template", "'a b' 10px 'c d' / 1fr 2fr"),
            ("grid-auto-flow", "DENSE column"),
        ]);
        assert_eq!(
            (
                cs.grid_template_areas.rows,
                cs.grid_template_rows.expand(0.0).len(),
                cs.grid_template_columns.expand(0.0).len()
            ),
            (2, 1, 2)
        );
        assert_eq!(cs.grid_auto_flow.as_str(), "column dense");
        let cs = style(&[
            ("grid-template-areas", "'a'"),
            ("grid", "auto-flow dense 5px / 1fr 1fr"),
        ]);
        assert_eq!(
            (
                cs.grid_auto_flow.as_str(),
                cs.grid_auto_rows.len(),
                cs.grid_template_columns.expand(0.0).len(),
                cs.grid_template_areas.rows
            ),
            ("row dense", 1, 2, 0)
        );
        let cs = style(&[("grid", "10px / auto-flow 20px")]);
        assert_eq!(
            (
                cs.grid_auto_flow.as_str(),
                cs.grid_auto_columns.len(),
                cs.grid_template_rows.expand(0.0).len()
            ),
            ("column", 1, 1)
        );
    }

    #[test]
    fn backgrounds() {
        let cs = style(&[("background", "url(a.png) no-repeat content-box fixed right top / cover, linear-gradient(red, blue) #0f0")]);
        assert_eq!(cs.background_layers.len(), 2);
        // CSS Backgrounds 3 §2.2: each longhand is the list of the values of
        // the layers.
        let texts = |l: &[Text]| l.iter().map(|t| t.to_string()).collect::<Vec<_>>();
        assert_eq!(cs.background_image.as_str(), "a.png");
        let rep = |x, y| BackgroundRepeat { x, y };
        use crate::RepeatKind::{NoRepeat, Repeat, Round, Space};
        assert_eq!(
            &cs.background_repeat[..],
            [rep(NoRepeat, NoRepeat), rep(Repeat, Repeat)]
        );
        assert_eq!(texts(&cs.background_attach), ["fixed", "scroll"]);
        assert_eq!(texts(&cs.background_origin), ["content-box", "padding-box"]);
        assert_eq!(texts(&cs.background_clip), ["content-box", "border-box"]);
        assert_eq!(cs.background_color.g, 255);
        assert_eq!(
            (cs.background_position[0].x, cs.background_size[0].kind),
            (Length::percent(100.0), crate::BackgroundSizeKind::Cover)
        );
        assert_eq!(
            (cs.background_position[1], cs.background_size[1]),
            (INITIAL_POSITION, BackgroundSize::default())
        );
        assert!(cs.background_layers[1].gradient.is_some() && cs.background_gradient.is_none());
        let cs = style(&[
            ("background-repeat", "no-repeat, REPEAT-X"),
            ("background-position", "1px 2px, right 3px top"),
            ("background-size", "cover, 1px auto"),
            ("background-origin", "border-box, content-box"),
            ("background-clip", "content-box"),
            ("background-attachment", "fixed, local"),
        ]);
        assert_eq!(
            &cs.background_repeat[..],
            [rep(NoRepeat, NoRepeat), rep(Repeat, NoRepeat)]
        );
        // CSS Backgrounds 3 §2.4: one or two of repeat | space | round |
        // no-repeat; `repeat-x` and `repeat-y` are alone.
        let repeat = |v| style(&[("background-repeat", v)]).background_repeat[0];
        assert_eq!(repeat("space"), rep(Space, Space));
        assert_eq!(repeat("ROUND no-repeat"), rep(Round, NoRepeat));
        assert_eq!(repeat("repeat-y"), rep(NoRepeat, Repeat));
        for bad in ["repeat-x repeat", "space round repeat", "repeat-x repeat-y"] {
            assert_eq!(repeat(bad), rep(Repeat, Repeat), "{bad}");
        }
        assert_eq!(
            style(&[("background", "url(a) round space")]).background_repeat[0],
            rep(Round, Space)
        );
        assert_eq!(
            style(&[("background", "url(a) round space repeat")]),
            style(&[])
        );
        assert_eq!(
            (
                cs.background_position.len(),
                cs.background_position[1].x_from_end
            ),
            (2, true)
        );
        assert_eq!(
            (cs.background_size[0].kind, cs.background_size[1].w),
            (crate::BackgroundSizeKind::Cover, px(1.0))
        );
        assert_eq!(texts(&cs.background_origin), ["border-box", "content-box"]);
        assert_eq!(texts(&cs.background_clip), ["content-box"]);
        assert_eq!(texts(&cs.background_attach), ["fixed", "local"]);
        // A list with a bad value is ignored as a whole.
        for (property, bad) in [
            ("background-repeat", "no-repeat, bogus"),
            ("background-position", "1px 2px,"),
            ("background-size", "cover, bogus"),
            ("background-origin", "border-box, bogus"),
        ] {
            assert_eq!(style(&[(property, bad)]), style(&[]), "{bad}");
        }
        // CSS Backgrounds 3 §3.10: `<bg-position> [ / <bg-size> ]?`, and the
        // other components in any order, each one time.
        let cs = style(&[("background", "url(a.png) right top / cover fixed")]);
        assert_eq!(
            (
                cs.background_image.as_str(),
                cs.background_position[0].x,
                cs.background_size[0].kind,
                cs.background_attach[0].as_str()
            ),
            (
                "a.png",
                Length::percent(100.0),
                crate::BackgroundSizeKind::Cover,
                "fixed"
            )
        );
        let cs = style(&[("background", "url(a) right 10px top / cover")]);
        assert_eq!(
            (
                cs.background_position[0].x,
                cs.background_position[0].x_from_end,
                cs.background_size[0].kind
            ),
            (px(10.0), true, crate::BackgroundSizeKind::Cover)
        );
        let cs = style(&[("background", "top/50% auto no-repeat url(b)")]);
        assert_eq!(
            (
                cs.background_image.as_str(),
                cs.background_size[0].w,
                cs.background_size[0].h,
                cs.background_repeat[0]
            ),
            (
                "b",
                Length::percent(50.0),
                Length::AUTO,
                rep(NoRepeat, NoRepeat)
            )
        );
        for bad in [
            "url(a) / cover",
            "url(a) top / cover / contain",
            "top url(a) left",
            "url(a) url(b)",
            "red url(a) blue",
            "fixed url(a) scroll",
            "url(a) top / cover 1px 2px",
            "border-box padding-box content-box",
        ] {
            let cs = style(&[("background", bad)]);
            assert!(cs.background_layers.is_empty(), "{bad}");
        }
        // A colour in a layer that is not the last makes the value invalid.
        let cs = style(&[("background", "red, blue")]);
        assert_eq!((cs.background_layers.len(), cs.background_color.a), (0, 0));
        let cs = style(&[
            ("background", "red"),
            ("background-image", "none"),
            ("background-position", "bogus"),
        ]);
        assert_eq!(
            (
                cs.background_color.r,
                cs.background_layers.len(),
                cs.background_position[..] == [INITIAL_POSITION]
            ),
            (255, 1, true)
        );
    }

    #[test]
    fn others() {
        let cs = style(&[
            ("overflow", "visible hidden"),
            ("object-position", "right 25%"),
            ("z-index", " 7 "),
            ("position", "running( Header )"),
        ]);
        // CSS Values 4 §9.1: `right 25%` is x = right, y = 25 %.
        let p = cs.object_position;
        assert_eq!(
            (cs.overflow.as_str(), p.x.value, p.y.value),
            ("hidden", 100.0, 25.0)
        );
        // The position as fractions; each component is a percentage.
        let position = |v: &str| {
            let p = style(&[("object-position", v)]).object_position;
            assert_eq!(
                (p.x.unit, p.y.unit),
                (LengthUnit::Percent, LengthUnit::Percent)
            );
            (p.x.value / 100.0, p.y.value / 100.0)
        };
        assert_eq!(position("bottom LEFT"), (0.0, 1.0));
        assert_eq!(position("top"), (0.5, 0.0));
        assert_eq!(position("top 25%"), (0.5, 0.5)); // invalid
        assert_eq!(position("10% 20%"), (0.1, 0.2));
        // Four components: edges with offsets (CSS Values 4 §9.1); three
        // are not a `<position>`.
        assert_eq!(position("right 10% bottom 20%"), (0.9, 0.8));
        assert_eq!(position("top 25% left 50%"), (0.5, 0.25));
        assert_eq!(position("right 10% top"), (0.5, 0.5)); // invalid
                                                           // CSS Images 3 §5.6: `object-position` is a `<position>`, with
                                                           // lengths too; an offset from the right or bottom edge stays one.
        let lengths = |v: &str| {
            let p = style(&[("object-position", v)]).object_position;
            (
                p.x.value,
                p.x.unit,
                p.x_from_end,
                p.y.value,
                p.y.unit,
                p.y_from_end,
            )
        };
        assert_eq!(
            lengths("10px 2em"),
            (10.0, LengthUnit::Px, false, 2.0, LengthUnit::Em, false)
        );
        assert_eq!(
            lengths("right 5px top 50%"),
            (5.0, LengthUnit::Px, true, 50.0, LengthUnit::Percent, false)
        );
        assert_eq!(
            (
                cs.z_index,
                cs.z_index_auto,
                cs.position.as_str(),
                cs.running_name.as_str()
            ),
            (7, false, "running", "Header")
        );
        let cs = style(&[
            ("overflow-x", "visible"),
            ("overflow-y", "auto"),
            ("max-width", "none"),
            ("line-clamp", "3"),
            ("widows", "0"),
        ]);
        assert_eq!(
            (cs.overflow.as_str(), cs.max_width, cs.line_clamp, cs.widows),
            ("auto", Length::AUTO, 3, 2)
        );
        let cs = style(&[
            ("filter", " blur(2px) "),
            ("box-shadow", "1px 1px"),
            ("box-shadow", "bogus"),
            ("--x", "1"),
            ("unknown", "1"),
        ]);
        assert_eq!(
            (
                cs.filter.as_str(),
                cs.box_shadow.len(),
                cs.custom_props.len()
            ),
            ("blur(2px)", 0, 0)
        );
    }

    // CSS Fonts 4 §2.2 and §2.4: `font-weight` is normal | bold | bolder |
    // lighter | <number [1,1000]>, `font-style` is normal | italic |
    // oblique <angle [-90deg,90deg]>?; another value is invalid and
    // changes nothing. A weight above 500 selects the bold face (§5.2).
    #[test]
    fn font_keywords() {
        // Whether the value is valid, and the weight after it from a bold
        // and from a normal weight.
        let bold = |v: &str| {
            let mut from_bold = style(&[("font-weight", "bold")]);
            let valid = apply_declaration(&mut from_bold, "font-weight", v, PARENT);
            let from_normal = style(&[("font-weight", v)]);
            (valid, from_bold.bold(), from_normal.bold())
        };
        for (v, want) in [
            ("normal", false),
            ("NORMAL", false),
            ("Bold", true),
            ("bolder", true),
            ("lighter", false),
            ("1", false),
            ("500", false),
            ("501", true),
            ("600", true),
            ("1000", true),
            ("7e2", true),
        ] {
            assert_eq!(bold(v), (true, want, want), "{v}");
        }
        // An invalid value leaves the weight as it was.
        for v in ["bogus", "0", "1001", "-700", "700px", "bold bold", ""] {
            assert_eq!(bold(v), (false, true, false), "{v}");
        }
        let italic = |v: &str| {
            let mut cs = style(&[("font-style", "italic")]);
            let valid = apply_declaration(&mut cs, "font-style", v, PARENT);
            (valid, cs.italic)
        };
        for (v, want) in [
            ("normal", false),
            ("ITALIC", true),
            ("oblique", true),
            ("oblique 10deg", true),
            ("oblique -90deg", true),
            ("oblique 0.25rad", true),
            ("oblique 0deg", false),
        ] {
            assert_eq!(italic(v), (true, want), "{v}");
        }
        for v in [
            "bogus",
            "oblique 91deg",
            "oblique 10",
            "oblique 10px",
            "italic 10deg",
            "oblique 1deg 2deg",
        ] {
            assert_eq!(italic(v), (false, true), "{v}");
        }
        let cs = style(&[("font", "oblique 20deg 600 12px serif")]);
        assert_eq!((cs.italic, cs.bold(), cs.font_size_pt), (true, true, 12.0));
        let cs = style(&[
            ("font", "lighter 12px serif"),
            ("font", "bolder 12px serif"),
        ]);
        assert!(cs.bold());
        let cs = style(&[("font", "oblique 91deg 12px serif")]);
        assert_eq!((cs.italic, cs.font_size_pt), (false, 16.0));
    }

    // CSS Values 4 §5.2: an integer out of the supported range is clamped
    // to it.
    #[test]
    fn integers_are_clamped() {
        let cs = style(&[
            ("z-index", "99999999999999999999"),
            ("order", "-99999999999999999999"),
            ("widows", "99999999999999999999"),
            ("orphans", "+12"),
        ]);
        assert_eq!(
            (cs.z_index, cs.order, cs.widows, cs.orphans),
            (i64::MAX, i64::MIN, i64::MAX, 12)
        );
        let cs = style(&[("z-index", "-"), ("order", "1.5"), ("order", "")]);
        assert_eq!((cs.z_index, cs.z_index_auto, cs.order), (0, true, 0));
        let cs = style(&[("counter-increment", "c 99999999999999999999")]);
        assert_eq!(cs.counter_increment[0].value, i64::MAX);
    }
}
