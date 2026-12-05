//! One declaration applied to a computed style: the property table and the
//! shorthands. Port of `applyDeclaration` of Go `cascade.go` and of Go
//! `shorthand.go`.
//!
//! A value that is not valid for its property leaves the style as it was. A
//! shorthand with one component that is not valid is dropped whole, unless
//! a comment says that Go does less.

use omnidoc_render::Rgba8;

use crate::background::{
    is_position_component, normalize_box_value, parse_background_image,
    parse_background_image_list, parse_background_position, parse_background_size, BackgroundLayer,
    BackgroundPos, BackgroundSize, INITIAL_POSITION,
};
use crate::boxshadow::parse_box_shadow;
use crate::color::parse_color;
use crate::counter::{parse_content, parse_counter_ops};
use crate::customprop::is_custom_property;
use crate::gradient::Gradient;
use crate::grid::{
    parse_grid_area, parse_grid_column_row, parse_template_areas, parse_track_list, GridAreas,
    TrackList, TrackSize,
};
use crate::number::{parse_integer, parse_number};
use crate::radius::{parse_border_radius, parse_corner_radius};
use crate::stringset::parse_string_set;
use crate::style::ComputedStyle;
use crate::text::{keyword, shared, Text};
use crate::token::{TokenKind, Tokenizer};
use crate::transform::{parse_transform, Transform};
use crate::util::{
    expand_box, has_fold_prefix, split_components, split_slash_parts, split_top_level_commas,
    unquote,
};
use crate::value::{first_length, parse_number_or_length, Length, LengthUnit};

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

/// Sets `dst` if `value` is one of `keywords`.
fn set_keyword(dst: &mut Text, value: &str, keywords: &[&'static str]) {
    if let Some(k) = keyword(value, keywords) {
        *dst = k;
    }
}

fn set_length(dst: &mut Length, value: &str) {
    if let Some(l) = first_length(value) {
        *dst = l;
    }
}

/// `max-width` and `max-height`: `none` is no maximum.
fn set_max_length(dst: &mut Length, value: &str) {
    if value == "none" {
        *dst = Length::AUTO;
    } else {
        set_length(dst, value);
    }
}

/// `letter-spacing` and `word-spacing`: `normal` is zero.
fn set_spacing_length(dst: &mut Length, value: &str) {
    if value.trim() == "normal" {
        *dst = Length::ZERO;
    } else {
        set_length(dst, value);
    }
}

fn set_color(dst: &mut Rgba8, value: &str) {
    if let Some(c) = parse_color(value) {
        *dst = c;
    }
}

/// A length that is not `auto`.
fn length_not_auto(value: &str) -> Option<Length> {
    first_length(value).filter(|l| l.unit != LengthUnit::Auto)
}

/// An integer: an optional sign and digits. A value out of range wraps, as
/// in Go.
fn parse_int(s: &str) -> Option<i64> {
    let s = s.trim();
    let (negative, digits) = match s.as_bytes().first()? {
        b'-' => (true, &s[1..]),
        b'+' => (false, &s[1..]),
        _ => (false, s),
    };
    if digits.is_empty() || !digits.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let n = digits.bytes().fold(0i64, |n, c| {
        n.wrapping_mul(10).wrapping_add(i64::from(c - b'0'))
    });
    Some(if negative { n.wrapping_neg() } else { n })
}

/// A number that is 0 or more.
fn parse_non_neg_number(s: &str) -> Option<f64> {
    parse_number(s.trim()).filter(|v| *v >= 0.0)
}

/// `column-gap` and `row-gap`: a length (not `auto`), or `normal` for 0.
fn parse_gap_length(s: &str) -> Option<Length> {
    if s.trim() == "normal" {
        return Some(Length::ZERO);
    }
    length_not_auto(s)
}

fn parse_flex_basis(s: &str) -> Option<Length> {
    match s.trim() {
        "auto" => Some(Length::AUTO),
        "content" => Some(Length::new(0.0, LengthUnit::Content)),
        _ => length_not_auto(s),
    }
}

/// `position: running(name)`; the name in lowercase.
fn parse_running(v: &str) -> Option<String> {
    let name = v.trim().strip_prefix("running(")?.strip_suffix(')')?.trim();
    (!name.is_empty()).then(|| name.to_ascii_lowercase())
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
    let cleaned: Vec<&str> = value
        .split(',')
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

/// Applies one declaration.
pub(crate) fn apply_declaration(cs: &mut ComputedStyle, property: &str, value: &str) {
    if is_custom_property(property) {
        return; // the cascade keeps custom properties itself
    }
    match property {
        "display" => cs.display = raw(value),
        "color" => set_color(&mut cs.color, value),
        "background-color" => set_color(&mut cs.background_color, value),
        "background-image" => {
            if let Some(layers) = parse_background_image_list(value) {
                // `none` is a layer with no image, so there is a first layer.
                let first = layers.first().cloned().unwrap_or_default();
                (cs.background_image, cs.background_gradient) = (first.image, first.gradient);
                cs.background_layers = layers;
            }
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
        "background-repeat" => set_keyword(
            &mut cs.background_repeat,
            &value.trim().to_ascii_lowercase(),
            &["repeat", "repeat-x", "repeat-y", "no-repeat"],
        ),
        "background-position" => {
            if let Some(p) = parse_background_position(value) {
                cs.background_position = p;
            }
        }
        "background-size" => {
            if let Some(s) = parse_background_size(value) {
                cs.background_size = s;
            }
        }
        "background-origin" => {
            if let Some(v) = normalize_box_value(value) {
                cs.background_origin = v;
            }
        }
        "background-clip" => {
            if let Some(v) = normalize_box_value(value) {
                cs.background_clip = v;
            }
        }
        "background-attachment" => set_keyword(
            &mut cs.background_attach,
            &value.trim().to_ascii_lowercase(),
            &["scroll", "local", "fixed"],
        ),
        // `none` and a value that is not valid give no shadow.
        "box-shadow" => cs.box_shadow = parse_box_shadow(value).unwrap_or_default(),
        "background" => apply_background(cs, value),
        "font" => {
            if let Some(font) = parse_font(value, cs.font_size_pt) {
                font.apply(cs);
            }
        }
        "font-family" => cs.font_family = clean_family_list(value),
        // The number is kept with no regard to its unit; the layout resolves
        // em and percent.
        "font-size" => {
            if let Some(l) = length_not_auto(value) {
                cs.font_size_pt = l.value;
            }
        }
        "font-weight" => cs.bold = is_bold_weight(value),
        "font-style" => cs.italic = matches!(value, "italic" | "oblique"),
        "line-height" => {
            if let Some(l) = line_height_value(value, cs.font_size_pt) {
                cs.line_height = l;
            }
        }
        "text-align" => match value {
            "match-parent" => cs.text_align = "start".into(),
            _ => set_keyword(
                &mut cs.text_align,
                value,
                &["left", "right", "center", "justify", "start", "end"],
            ),
        },
        "text-indent" => set_length(&mut cs.text_indent, value),
        "text-decoration" | "text-decoration-line" => {
            if let Some(line) = parse_text_decoration(value, property == "text-decoration") {
                cs.text_decoration_line = line.into();
            }
        }
        "text-transform" => set_keyword(
            &mut cs.text_transform,
            value,
            &["uppercase", "lowercase", "capitalize", "none"],
        ),
        "transform" => match parse_transform(value, cs.font_size_pt) {
            Some(t) => cs.transform = t,
            None if value.trim().eq_ignore_ascii_case("none") => cs.transform = Transform::IDENTITY,
            None => {}
        },
        "white-space" => set_keyword(
            &mut cs.white_space,
            value,
            &["normal", "nowrap", "pre", "pre-wrap", "pre-line"],
        ),
        "overflow-wrap" | "word-wrap" => set_keyword(
            &mut cs.overflow_wrap,
            value,
            &["normal", "break-word", "anywhere"],
        ),
        "word-break" => set_keyword(
            &mut cs.word_break,
            value,
            &["normal", "break-all", "keep-all"],
        ),
        "letter-spacing" => set_spacing_length(&mut cs.letter_spacing, value),
        "word-spacing" => set_spacing_length(&mut cs.word_spacing, value),
        "list-style-type" => cs.list_style_type = raw(value.trim()),
        "list-style-position" => {
            set_keyword(&mut cs.list_style_position, value, &["outside", "inside"])
        }
        "list-style" => {
            if let Some((position, list_type)) = parse_list_style(value) {
                (cs.list_style_position, cs.list_style_type) = (position, list_type);
            }
        }
        "counter-reset" => cs.counter_reset = parse_counter_ops(value, 0),
        "counter-increment" => cs.counter_increment = parse_counter_ops(value, 1),
        "counter-set" => cs.counter_set = parse_counter_ops(value, 0),
        "content" => cs.content = parse_content(value),
        "margin-top" => set_length(&mut cs.margin_top, value),
        "margin-right" => set_length(&mut cs.margin_right, value),
        "margin-bottom" => set_length(&mut cs.margin_bottom, value),
        "margin-left" => set_length(&mut cs.margin_left, value),
        "margin" => {
            if let Some([t, r, b, l]) = box_lengths(value, first_length) {
                (
                    cs.margin_top,
                    cs.margin_right,
                    cs.margin_bottom,
                    cs.margin_left,
                ) = (t, r, b, l);
            }
        }
        "padding-top" => set_length(&mut cs.padding_top, value),
        "padding-right" => set_length(&mut cs.padding_right, value),
        "padding-bottom" => set_length(&mut cs.padding_bottom, value),
        "padding-left" => set_length(&mut cs.padding_left, value),
        "padding" => {
            if let Some([t, r, b, l]) = box_lengths(value, length_not_auto) {
                (
                    cs.padding_top,
                    cs.padding_right,
                    cs.padding_bottom,
                    cs.padding_left,
                ) = (t, r, b, l);
            }
        }
        "width" => set_length(&mut cs.width, value),
        "height" => set_length(&mut cs.height, value),
        "min-width" => set_length(&mut cs.min_width, value),
        "max-width" => set_max_length(&mut cs.max_width, value),
        "min-height" => set_length(&mut cs.min_height, value),
        "max-height" => set_max_length(&mut cs.max_height, value),
        "box-sizing" => set_keyword(&mut cs.box_sizing, value, &["content-box", "border-box"]),
        "object-fit" => set_keyword(
            &mut cs.object_fit,
            value,
            &["fill", "contain", "cover", "none", "scale-down"],
        ),
        "object-position" => {
            if let Some((x, y)) = parse_object_position(value) {
                (cs.object_position_x, cs.object_position_y) = (x, y);
            }
        }
        "overflow" => {
            if let Some(v) = parse_overflow_shorthand(value) {
                cs.overflow = v;
            }
        }
        "text-overflow" => set_keyword(&mut cs.text_overflow, value, &["clip", "ellipsis"]),
        "-webkit-line-clamp" | "line-clamp" => {
            if value == "none" {
                cs.line_clamp = 0;
            } else if let Some(n) = parse_integer(value.trim()).filter(|&n| n > 0) {
                cs.line_clamp = n;
            }
        }
        "-webkit-box-orient" => cs.box_orient = raw(value),
        // One axis only sets the style if it clips: the style has one value
        // for the two axes.
        "overflow-x" | "overflow-y" => {
            if let Some(v) = overflow_keyword(value).filter(|v| *v != "visible") {
                cs.overflow = v;
            }
        }
        "break-before" | "page-break-before" => {
            set_keyword(&mut cs.break_before, value, &BREAK_OUTSIDE)
        }
        "break-after" | "page-break-after" => {
            set_keyword(&mut cs.break_after, value, &BREAK_OUTSIDE)
        }
        "break-inside" | "page-break-inside" => set_keyword(
            &mut cs.break_inside,
            value,
            &[
                "auto",
                "avoid",
                "avoid-page",
                "avoid-column",
                "avoid-region",
            ],
        ),
        "page" => {
            cs.page = if value.eq_ignore_ascii_case("auto") {
                Text::EMPTY
            } else {
                Text::from(value.to_ascii_lowercase())
            }
        }
        "string-set" => cs.string_set = parse_string_set(value),
        "widows" => {
            if let Some(n) = parse_integer(value.trim()).filter(|&n| n >= 1) {
                cs.widows = n;
            }
        }
        "orphans" => {
            if let Some(n) = parse_integer(value.trim()).filter(|&n| n >= 1) {
                cs.orphans = n;
            }
        }
        "border-collapse" => set_keyword(&mut cs.border_collapse, value, &["separate", "collapse"]),
        "border-spacing" => apply_border_spacing(cs, value),
        "table-layout" => set_keyword(&mut cs.table_layout, value, &["auto", "fixed"]),
        "vertical-align" => set_keyword(
            &mut cs.vertical_align,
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
        ),
        "caption-side" => set_keyword(&mut cs.caption_side, value, &["top", "bottom"]),
        "empty-cells" => set_keyword(&mut cs.empty_cells, value, &["show", "hide"]),
        "direction" => set_keyword(&mut cs.direction, value, &["ltr", "rtl"]),
        // The SVG 1.1 values are horizontal.
        "writing-mode" => match value {
            "horizontal-tb" | "lr" | "lr-tb" | "rl" | "rl-tb" => {
                cs.writing_mode = "horizontal-tb".into()
            }
            _ => set_keyword(&mut cs.writing_mode, value, &["vertical-rl", "vertical-lr"]),
        },
        "text-orientation" => match value {
            "sideways-right" => cs.text_orientation = "sideways".into(),
            _ => set_keyword(
                &mut cs.text_orientation,
                value,
                &["mixed", "upright", "sideways"],
            ),
        },
        "unicode-bidi" => set_keyword(
            &mut cs.unicode_bidi,
            value,
            &[
                "normal",
                "embed",
                "isolate",
                "bidi-override",
                "isolate-override",
                "plaintext",
            ],
        ),
        "float" => set_keyword(&mut cs.float, value, &["left", "right", "none"]),
        "clear" => set_keyword(&mut cs.clear, value, &["left", "right", "both", "none"]),
        "position" => {
            let v = value.trim();
            if let Some(name) = parse_running(v) {
                (cs.position, cs.running_name) = ("running".into(), Text::from(name));
            } else if let Some(k) = keyword(v, &["static", "relative", "absolute", "fixed"]) {
                (cs.position, cs.running_name) = (k, Text::EMPTY);
            }
        }
        "top" => set_length(&mut cs.top, value),
        "right" => set_length(&mut cs.right, value),
        "bottom" => set_length(&mut cs.bottom, value),
        "left" => set_length(&mut cs.left, value),
        "z-index" => {
            if value == "auto" {
                cs.z_index_auto = true;
            } else if let Some(n) = parse_int(value) {
                (cs.z_index, cs.z_index_auto) = (n, false);
            }
        }
        "border-top-width" => set_length(&mut cs.border_top_width, value),
        "border-right-width" => set_length(&mut cs.border_right_width, value),
        "border-bottom-width" => set_length(&mut cs.border_bottom_width, value),
        "border-left-width" => set_length(&mut cs.border_left_width, value),
        "border-top-color" => set_color(&mut cs.border_top_color, value),
        "border-right-color" => set_color(&mut cs.border_right_color, value),
        "border-bottom-color" => set_color(&mut cs.border_bottom_color, value),
        "border-left-color" => set_color(&mut cs.border_left_color, value),
        "border-top-style" => cs.border_top_style = raw(value),
        "border-right-style" => cs.border_right_style = raw(value),
        "border-bottom-style" => cs.border_bottom_style = raw(value),
        "border-left-style" => cs.border_left_style = raw(value),
        "border-width" => {
            if let Some([t, r, b, l]) = box_lengths(value, length_not_auto) {
                (
                    cs.border_top_width,
                    cs.border_right_width,
                    cs.border_bottom_width,
                    cs.border_left_width,
                ) = (t, r, b, l);
            }
        }
        "border-style" => {
            if let Some(sides) = expand_box(&split_components(value)) {
                if sides
                    .iter()
                    .all(|s| BORDER_STYLES.contains(&s.to_ascii_lowercase().as_str()))
                {
                    let [t, r, b, l] = sides.map(|s| raw(&s));
                    (
                        cs.border_top_style,
                        cs.border_right_style,
                        cs.border_bottom_style,
                        cs.border_left_style,
                    ) = (t, r, b, l);
                }
            }
        }
        "border-color" => {
            let colors =
                expand_box(&split_components(value)).map(|sides| sides.map(|s| parse_color(&s)));
            if let Some([Some(t), Some(r), Some(b), Some(l)]) = colors {
                (
                    cs.border_top_color,
                    cs.border_right_color,
                    cs.border_bottom_color,
                    cs.border_left_color,
                ) = (t, r, b, l);
            }
        }
        "border" => {
            if let Some((width, style, color)) = border_side(cs, value) {
                (
                    cs.border_top_width,
                    cs.border_top_style,
                    cs.border_top_color,
                ) = (width, style.clone(), color);
                (
                    cs.border_right_width,
                    cs.border_right_style,
                    cs.border_right_color,
                ) = (width, style.clone(), color);
                (
                    cs.border_bottom_width,
                    cs.border_bottom_style,
                    cs.border_bottom_color,
                ) = (width, style.clone(), color);
                (
                    cs.border_left_width,
                    cs.border_left_style,
                    cs.border_left_color,
                ) = (width, style, color);
            }
        }
        "border-top" => {
            if let Some(side) = border_side(cs, value) {
                (
                    cs.border_top_width,
                    cs.border_top_style,
                    cs.border_top_color,
                ) = side;
            }
        }
        "border-right" => {
            if let Some(side) = border_side(cs, value) {
                (
                    cs.border_right_width,
                    cs.border_right_style,
                    cs.border_right_color,
                ) = side;
            }
        }
        "border-bottom" => {
            if let Some(side) = border_side(cs, value) {
                (
                    cs.border_bottom_width,
                    cs.border_bottom_style,
                    cs.border_bottom_color,
                ) = side;
            }
        }
        "border-left" => {
            if let Some(side) = border_side(cs, value) {
                (
                    cs.border_left_width,
                    cs.border_left_style,
                    cs.border_left_color,
                ) = side;
            }
        }
        "border-radius" => {
            if let Some([tl, tr, br, bl]) = parse_border_radius(value) {
                (cs.border_top_left_radius, cs.border_top_right_radius) = (tl, tr);
                (cs.border_bottom_right_radius, cs.border_bottom_left_radius) = (br, bl);
            }
        }
        "border-top-left-radius" => set_corner(&mut cs.border_top_left_radius, value),
        "border-top-right-radius" => set_corner(&mut cs.border_top_right_radius, value),
        "border-bottom-right-radius" => set_corner(&mut cs.border_bottom_right_radius, value),
        "border-bottom-left-radius" => set_corner(&mut cs.border_bottom_left_radius, value),
        "flex-direction" => set_keyword(&mut cs.flex_direction, value, &FLEX_DIRECTIONS),
        "flex-wrap" => set_keyword(&mut cs.flex_wrap, value, &FLEX_WRAPS),
        // Each of the two that the value does not give is its initial value.
        "flex-flow" => {
            if let Some((direction, wrap)) = parse_flex_flow(value) {
                (cs.flex_direction, cs.flex_wrap) = (direction, wrap);
            }
        }
        "justify-content" | "align-items" | "align-self" | "justify-items" | "justify-self"
        | "align-content" => {
            if let Some(k) = keyword(value, alignment_keywords(property)) {
                *alignment_field(cs, property) = k;
            }
        }
        "column-gap" => {
            if let Some(l) = parse_gap_length(value) {
                cs.column_gap = l;
            }
        }
        "row-gap" => {
            if let Some(l) = parse_gap_length(value) {
                cs.row_gap = l;
            }
        }
        "flex-grow" => {
            if let Some(v) = parse_non_neg_number(value) {
                cs.flex_grow = v;
            }
        }
        "flex-shrink" => {
            if let Some(v) = parse_non_neg_number(value) {
                cs.flex_shrink = v;
            }
        }
        "flex-basis" => {
            if let Some(l) = parse_flex_basis(value) {
                cs.flex_basis = l;
            }
        }
        "order" => {
            if let Some(n) = parse_int(value) {
                cs.order = n;
            }
        }
        "flex" => apply_flex_shorthand(cs, value),
        "gap" => {
            let fields = split_components(value);
            let gaps = match fields.as_slice() {
                [both] => parse_gap_length(both).map(|g| (g, g)),
                [row, column] => parse_gap_length(row).zip(parse_gap_length(column)),
                _ => None,
            };
            if let Some((row, column)) = gaps {
                (cs.row_gap, cs.column_gap) = (row, column);
            }
        }
        "grid-template-columns" => {
            if let Some(tl) = parse_track_list(value) {
                cs.grid_template_columns = tl;
            }
        }
        "grid-template-rows" => {
            if let Some(tl) = parse_track_list(value) {
                cs.grid_template_rows = tl;
            }
        }
        "grid-template-areas" => {
            if let Some(areas) = parse_template_areas(value) {
                cs.grid_template_areas = areas;
            }
        }
        "grid-auto-columns" => {
            if let Some(tl) = parse_track_list(value) {
                cs.grid_auto_columns = tl.expand(0.0);
            }
        }
        "grid-auto-rows" => {
            if let Some(tl) = parse_track_list(value) {
                cs.grid_auto_rows = tl.expand(0.0);
            }
        }
        "grid-auto-flow" => {
            if let Some(v) = normalize_auto_flow(value) {
                cs.grid_auto_flow = v.into();
            }
        }
        "grid-column" => {
            if let Some((start, end)) = parse_grid_column_row(value) {
                (cs.grid_placement.col_start, cs.grid_placement.col_end) = (start, end);
            }
        }
        "grid-row" => {
            if let Some((start, end)) = parse_grid_column_row(value) {
                (cs.grid_placement.row_start, cs.grid_placement.row_end) = (start, end);
            }
        }
        "grid-area" => {
            if let Some(p) = parse_grid_area(value) {
                cs.grid_placement = p;
            }
        }
        "place-items" => apply_place_pair(cs, value, "align-items", "justify-items"),
        "place-content" => apply_place_pair(cs, value, "align-content", "justify-content"),
        "place-self" => apply_place_pair(cs, value, "align-self", "justify-self"),
        "grid-template" => {
            if let Some(t) = parse_grid_template(value) {
                t.apply(cs);
            }
        }
        "grid" => {
            if let Some(g) = parse_grid_shorthand(value) {
                g.apply(cs);
            }
        }
        _ => {}
    }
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

fn set_corner(dst: &mut crate::CornerRadius, value: &str) {
    if let Some(c) = parse_corner_radius(value) {
        *dst = c;
    }
}

/// One to four lengths as the four sides.
fn box_lengths(value: &str, parse: fn(&str) -> Option<Length>) -> Option<[Length; 4]> {
    let [t, r, b, l] = expand_box(&split_components(value))?;
    Some([parse(&t)?, parse(&r)?, parse(&b)?, parse(&l)?])
}

/// `border-spacing`: one or two lengths that are not `auto` and not a
/// percentage.
fn apply_border_spacing(cs: &mut ComputedStyle, value: &str) {
    let mut tz = Tokenizer::new(value);
    let mut lens = Vec::new();
    loop {
        let tok = tz.next();
        match tok.kind {
            TokenKind::Eof => break,
            TokenKind::Whitespace => continue,
            _ => {}
        }
        match crate::value::parse_length(&tok) {
            Some(l) if !matches!(l.unit, LengthUnit::Auto | LengthUnit::Percent) => {
                lens.push(l.value)
            }
            _ => return,
        }
    }
    match lens.as_slice() {
        [both] => (cs.border_spacing_h, cs.border_spacing_v) = (*both, *both),
        [h, v] => (cs.border_spacing_h, cs.border_spacing_v) = (*h, *v),
        _ => {}
    }
}

/// The width, style and colour of a `border` or `border-<side>` shorthand,
/// in any order, each one time. A part that the value does not give is its
/// initial value: `medium` (3 px), `none`, and the text colour. `None` if
/// a component is none of the three.
fn border_side(cs: &ComputedStyle, value: &str) -> Option<(Length, Text, Rgba8)> {
    let (mut width, mut style, mut color) = (None, None, None);
    let comps = split_components(value);
    if comps.is_empty() {
        return None;
    }
    for comp in comps {
        if let Some(l) = length_not_auto(&comp) {
            set_once(&mut width, l)?;
        } else if BORDER_STYLES.contains(&comp.to_ascii_lowercase().as_str()) {
            set_once(&mut style, raw(&comp))?;
        } else {
            set_once(&mut color, parse_color(&comp)?)?;
        }
    }
    Some((
        width.unwrap_or(Length::new(3.0, LengthUnit::Px)),
        style.unwrap_or(Text::Static("none")),
        color.unwrap_or(cs.color),
    ))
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
fn apply_flex_shorthand(cs: &mut ComputedStyle, value: &str) {
    let v = value.trim();
    let preset = match v {
        "none" => Some((0.0, 0.0)),
        "auto" => Some((1.0, 1.0)),
        "initial" => Some((0.0, 1.0)),
        _ => None,
    };
    if let Some((grow, shrink)) = preset {
        (cs.flex_grow, cs.flex_shrink, cs.flex_basis) = (grow, shrink, Length::AUTO);
        return;
    }
    let fields = split_components(v);
    if fields.is_empty() || fields.len() > 3 {
        return;
    }
    let mut basis = Length::percent(0.0);
    let mut nums = Vec::new();
    for f in &fields {
        // A basis is a keyword, a dimension or a percentage; a number with
        // no unit is grow or shrink.
        let is_basis_token = matches!(f.trim(), "auto" | "content")
            || matches!(
                Tokenizer::new(f).next().kind,
                TokenKind::Dimension | TokenKind::Percent
            );
        match parse_flex_basis(f).filter(|_| is_basis_token) {
            Some(b) => basis = b,
            None => match parse_non_neg_number(f) {
                Some(n) => nums.push(n),
                None => return,
            },
        }
    }
    cs.flex_grow = nums.first().copied().unwrap_or(1.0);
    cs.flex_shrink = nums.get(1).copied().unwrap_or(1.0);
    cs.flex_basis = basis;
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
            "start",
            "end",
            "normal",
        ],
        "align-self" => &[
            "auto",
            "stretch",
            "flex-start",
            "flex-end",
            "center",
            "baseline",
            "start",
            "end",
            "normal",
        ],
        "justify-items" => &[
            "start",
            "end",
            "center",
            "stretch",
            "baseline",
            "flex-start",
            "flex-end",
            "normal",
        ],
        "justify-self" => &[
            "auto",
            "start",
            "end",
            "center",
            "stretch",
            "baseline",
            "flex-start",
            "flex-end",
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
fn apply_place_pair(cs: &mut ComputedStyle, value: &str, align: &str, justify: &str) {
    let fields = split_components(value);
    let (first, last) = match fields.as_slice() {
        [one] => (one, one),
        [first, last] => (first, last),
        _ => return,
    };
    let a = keyword(first, alignment_keywords(align));
    let j = keyword(last, alignment_keywords(justify));
    if let (Some(a), Some(j)) = (a, j) {
        *alignment_field(cs, align) = a;
        *alignment_field(cs, justify) = j;
    }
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
    repeat: Text,
    position: BackgroundPos,
    size: BackgroundSize,
    origin: Text,
    clip: Text,
    attach: Text,
}

/// `background`: layers with commas between them. Only the last layer can
/// have a colour. The longhands of the first layer are set too.
fn apply_background(cs: &mut ComputedStyle, value: &str) {
    let parts = split_top_level_commas(value);
    let mut layers = Vec::with_capacity(parts.len());
    let mut color = Rgba8::default();
    for (i, part) in parts.iter().enumerate() {
        let Some(parsed) = parse_background_shorthand(part) else {
            return;
        };
        let last = i == parts.len() - 1;
        if parsed.has_color && !last {
            return;
        }
        if last {
            color = parsed.color;
        }
        layers.push(BackgroundLayer {
            image: parsed.image,
            gradient: parsed.gradient,
            repeat: parsed.repeat,
            position: parsed.position,
            size: parsed.size,
            origin: parsed.origin,
            clip: parsed.clip,
            attach: parsed.attach,
        });
    }
    let first = layers[0].clone();
    cs.background_color = color;
    cs.background_layers = layers;
    cs.background_image = first.image;
    cs.background_gradient = first.gradient;
    cs.background_repeat = first.repeat;
    cs.background_position = first.position;
    cs.background_size = first.size;
    cs.background_origin = first.origin;
    cs.background_clip = first.clip;
    cs.background_attach = first.attach;
}

fn parse_background_shorthand(value: &str) -> Option<BackgroundShorthand> {
    let mut out = BackgroundShorthand {
        color: Rgba8::default(),
        has_color: false,
        image: Text::EMPTY,
        gradient: None,
        repeat: "repeat".into(),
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
        if let Some(k) = keyword(&lower, &["repeat", "repeat-x", "repeat-y", "no-repeat"]) {
            once(&mut repeat)?;
            out.repeat = k;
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
    ) || first_length(comp).is_some()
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

/// `object-position` as fractions (x, y): a `<position>` of keywords and
/// percentages. A length is not supported.
fn parse_object_position(value: &str) -> Option<(f64, f64)> {
    let p = parse_background_position(value)?;
    let fraction = |l: Length| (l.unit == LengthUnit::Percent).then_some(l.value / 100.0);
    Some((fraction(p.x)?, fraction(p.y)?))
}

/// A `font-size`: a length, or a size keyword.
fn font_size_value(s: &str) -> Option<f64> {
    if let Some(l) = length_not_auto(s) {
        return Some(l.value);
    }
    Some(match s {
        "xx-small" => 9.0,
        "x-small" => 10.0,
        "small" => 13.0,
        "medium" => 16.0,
        "large" => 18.0,
        "x-large" => 24.0,
        "xx-large" => 32.0,
        _ => return None,
    })
}

/// A `line-height`: `normal` ([`Length::AUTO`]), a number, or a length; em
/// and percent are resolved with the font size.
fn line_height_value(value: &str, font_size_pt: f64) -> Option<Length> {
    if value == "normal" {
        return Some(Length::AUTO);
    }
    let l = parse_number_or_length(&Tokenizer::new(value).next())?;
    Some(match l.unit {
        LengthUnit::Em => Length::new(l.value * font_size_pt, LengthUnit::Pt),
        LengthUnit::Percent => Length::new(l.value / 100.0 * font_size_pt, LengthUnit::Pt),
        _ => l,
    })
}

/// The `font-weight` values that the style models as bold.
fn is_bold_weight(value: &str) -> bool {
    matches!(value, "bold" | "700" | "800" | "900")
}

/// The value of the `font` shorthand.
struct FontShorthand {
    bold: bool,
    italic: bool,
    size: f64,
    line_height: Length,
    family: Text,
}

impl FontShorthand {
    fn apply(self, cs: &mut ComputedStyle) {
        (cs.bold, cs.italic, cs.font_size_pt) = (self.bold, self.italic, self.size);
        (cs.line_height, cs.font_family) = (self.line_height, self.family);
    }
}

/// `font`: `[style || variant || weight || width]? size [/ line-height]?
/// family` (CSS Fonts 4 §2.8). The size is the first component that is a
/// size. Each part that the value does not give is its initial value. The
/// variant and the width are valid and not modelled. `None` if a component
/// is not valid.
fn parse_font(value: &str, font_size_pt: f64) -> Option<FontShorthand> {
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
    let size_idx = comps.iter().position(|c| font_size_value(c).is_some())?;
    let (mut style, mut variant, mut weight, mut width) = (None, None, None, None);
    if size_idx > 4 {
        return None;
    }
    for c in &comps[..size_idx] {
        let lower = c.to_ascii_lowercase();
        match lower.as_str() {
            // `normal` is a value of each of the four.
            "normal" => {}
            "italic" | "oblique" => set_once(&mut style, ())?,
            "small-caps" => set_once(&mut variant, ())?,
            "bold" | "bolder" | "lighter" => set_once(&mut weight, lower)?,
            _ if WIDTHS.contains(&lower.as_str()) => set_once(&mut width, ())?,
            _ if parse_number(c).is_some_and(|w| (1.0..=1000.0).contains(&w)) => {
                set_once(&mut weight, lower)?
            }
            _ => return None,
        }
    }
    let size = font_size_value(&comps[size_idx])?;
    let mut rest = &comps[size_idx + 1..];
    let mut line_height = Length::AUTO;
    if rest.first().map(String::as_str) == Some("/") {
        line_height = line_height_value(rest.get(1)?, font_size_pt)?;
        rest = &rest[2..];
    }
    if rest.is_empty() || rest.iter().any(|c| c == "/") {
        return None; // no family
    }
    Some(FontShorthand {
        bold: weight.is_some_and(|w| is_bold_weight(&w)),
        italic: style.is_some(),
        size,
        line_height,
        family: clean_family_list(&rest.join(" ")),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn style(decls: &[(&str, &str)]) -> ComputedStyle {
        let mut cs = ComputedStyle::initial();
        for (p, v) in decls {
            apply_declaration(&mut cs, p, v);
        }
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
            apply_declaration(&mut cs, property, value);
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
                cs.bold,
                cs.font_size_pt,
                cs.list_style_type.as_str()
            ),
            ("line-through", true, 12.0, "square")
        );
    }

    // Go TestApplyDeclaration* for boxes and borders.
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
            (px(2.0), "DASHED", 255)
        );
        assert_eq!(
            (
                cs.border_left_width,
                cs.border_left_style.as_str(),
                cs.border_left_color.b
            ),
            (px(3.0), "none", 255)
        );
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
        assert_eq!((cs.border_spacing_h, cs.border_spacing_v), (2.0, 3.0));
    }

    // Go TestApplyDeclaration* for text and fonts.
    #[test]
    fn text() {
        let cs = style(&[("font", "italic bold 12px/1.5 'Times New Roman', serif")]);
        assert!(cs.bold && cs.italic);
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
            ("font-weight", "600"),
        ]);
        assert_eq!(
            (cs.font_size_pt, cs.line_height, cs.bold),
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
        let cs = style(&[("page", "AUTO"), ("page", "Chapter")]);
        assert_eq!(cs.page.as_str(), "chapter");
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

    // CSS Syntax 3 §4.3.12: a number is `[+-]? digits? (. digits)?
    // ([eE] [+-]? digits)?`. The Go float syntax (`1_000`, `0x1p3`, `inf`,
    // `nan`) is not CSS.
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

    // Go TestApplyDeclaration* for flex and grid.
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

    // Go TestApplyBackground*.
    #[test]
    fn backgrounds() {
        let cs = style(&[("background", "url(a.png) no-repeat content-box fixed right top / cover, linear-gradient(red, blue) #0f0")]);
        assert_eq!(cs.background_layers.len(), 2);
        assert_eq!(
            (
                cs.background_image.as_str(),
                cs.background_repeat.as_str(),
                cs.background_attach.as_str()
            ),
            ("a.png", "no-repeat", "fixed")
        );
        assert_eq!(
            (
                cs.background_origin.as_str(),
                cs.background_clip.as_str(),
                cs.background_color.g
            ),
            ("content-box", "content-box", 255)
        );
        assert_eq!(
            (cs.background_position.x, cs.background_size.kind),
            (Length::percent(100.0), crate::BackgroundSizeKind::Cover)
        );
        assert!(cs.background_layers[1].gradient.is_some() && cs.background_gradient.is_none());
        // CSS Backgrounds 3 §3.10: `<bg-position> [ / <bg-size> ]?`, and the
        // other components in any order, each one time.
        let cs = style(&[("background", "url(a.png) right top / cover fixed")]);
        assert_eq!(
            (
                cs.background_image.as_str(),
                cs.background_position.x,
                cs.background_size.kind,
                cs.background_attach.as_str()
            ),
            (
                "a.png",
                Length::percent(100.0),
                crate::BackgroundSizeKind::Cover,
                "fixed"
            )
        );
        let cs = style(&[("background", "top/50% auto no-repeat url(b)")]);
        assert_eq!(
            (
                cs.background_image.as_str(),
                cs.background_size.w,
                cs.background_size.h,
                cs.background_repeat.as_str()
            ),
            ("b", Length::percent(50.0), Length::AUTO, "no-repeat")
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
                cs.background_position
            ),
            (255, 1, INITIAL_POSITION)
        );
    }

    // Go TestApplyDeclaration* for the other properties.
    #[test]
    fn others() {
        let cs = style(&[
            ("overflow", "visible hidden"),
            ("object-position", "right 25%"),
            ("z-index", " 7 "),
            ("position", "running( Header )"),
        ]);
        // CSS Values 4 §9.1: `right 25%` is x = right, y = 25 %.
        assert_eq!(
            (
                cs.overflow.as_str(),
                cs.object_position_x,
                cs.object_position_y
            ),
            ("hidden", 1.0, 0.25)
        );
        let position = |v: &str| {
            let cs = style(&[("object-position", v)]);
            (cs.object_position_x, cs.object_position_y)
        };
        assert_eq!(position("bottom LEFT"), (0.0, 1.0));
        assert_eq!(position("top"), (0.5, 0.0));
        assert_eq!(position("top 25%"), (0.5, 0.5)); // invalid
        assert_eq!(position("10% 20%"), (0.1, 0.2));
        assert_eq!(
            (
                cs.z_index,
                cs.z_index_auto,
                cs.position.as_str(),
                cs.running_name.as_str()
            ),
            (7, false, "running", "header")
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
        assert_eq!(parse_int("+12"), Some(12));
        assert_eq!(parse_int("99999999999999999999"), Some(7766279631452241919));
        assert_eq!(
            (parse_int("-"), parse_int("1.5"), parse_int("")),
            (None, None, None)
        );
    }
}
