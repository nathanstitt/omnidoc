//! Lengths, box edges and the sizes that come from them, for block layout
//! and positioning.

use omnidoc_css::{ComputedStyle, Length, LengthUnit};
use omnidoc_layout::{BorderStyle, CornerRadii};

use crate::boxtree::{BoxKind, BoxNode, DisplayKind, FloatKind, PositionKind};

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// The used margin, border and padding of a box, in points.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Edges {
    pub mt: f64,
    pub mr: f64,
    pub mb: f64,
    pub ml: f64,
    pub bt: f64,
    pub br: f64,
    pub bb: f64,
    pub bl: f64,
    pub pt: f64,
    pub pr: f64,
    pub pb: f64,
    pub pl: f64,
}

impl Edges {
    /// Padding and border, left and right.
    pub(crate) fn insets_x(&self) -> f64 {
        self.pl + self.pr + self.bl + self.br
    }

    /// Padding and border, top and bottom.
    pub(crate) fn insets_y(&self) -> f64 {
        self.pt + self.pb + self.bt + self.bb
    }
}

/// A length in points, or `None` for `auto`. A percentage is of
/// `pct_basis`.
pub(crate) fn resolve_len(l: Length, font_size_pt: f64, pct_basis: f64) -> Option<f64> {
    match l.unit {
        LengthUnit::Em => Some(l.value * font_size_pt),
        LengthUnit::Percent => Some(l.value / 100.0 * pct_basis),
        LengthUnit::Auto => None,
        _ => Some(l.value),
    }
}

/// [`resolve_len`] with 0 for `auto`.
pub(crate) fn len_or_zero(l: Length, font_size_pt: f64, pct_basis: f64) -> f64 {
    resolve_len(l, font_size_pt, pct_basis).unwrap_or(0.0)
}

pub(crate) fn is_auto(l: Length) -> bool {
    l.unit == LengthUnit::Auto
}

pub(crate) fn map_border_style(s: &str) -> BorderStyle {
    match s {
        "solid" => BorderStyle::Solid,
        "dashed" => BorderStyle::Dashed,
        "dotted" => BorderStyle::Dotted,
        "double" => BorderStyle::Double,
        "outset" => BorderStyle::Outset,
        "inset" => BorderStyle::Inset,
        "ridge" => BorderStyle::Ridge,
        "groove" => BorderStyle::Groove,
        _ => BorderStyle::None,
    }
}

pub(crate) fn used_edges(b: &BoxNode, cb_width: f64) -> Edges {
    let s = &*b.style;
    let fs = s.font_size_pt;
    let margin = |l: Length| len_or_zero(l, fs, cb_width);
    let pad = |l: Length| len_or_zero(l, fs, cb_width).max(0.0);
    let border = |width: Length, style: &str| {
        if map_border_style(style) == BorderStyle::None {
            return 0.0;
        }
        len_or_zero(width, fs, cb_width).max(0.0)
    };
    Edges {
        mt: margin(s.margin_top),
        mr: margin(s.margin_right),
        mb: margin(s.margin_bottom),
        ml: margin(s.margin_left),
        pt: pad(s.padding_top),
        pr: pad(s.padding_right),
        pb: pad(s.padding_bottom),
        pl: pad(s.padding_left),
        bt: border(s.border_top_width, &s.border_top_style),
        br: border(s.border_right_width, &s.border_right_style),
        bb: border(s.border_bottom_width, &s.border_bottom_style),
        bl: border(s.border_left_width, &s.border_left_style),
    }
}

/// The corner radii of a border box, corrected for overlap.
pub(crate) fn used_radii(s: &ComputedStyle, w: f64, h: f64) -> CornerRadii {
    if w <= 0.0 || h <= 0.0 {
        return CornerRadii::default();
    }
    let fs = s.font_size_pt;
    let corner = |c: omnidoc_css::CornerRadius| {
        [
            len_or_zero(c.h, fs, w).max(0.0),
            len_or_zero(c.v, fs, h).max(0.0),
        ]
    };
    let r = CornerRadii {
        tl: corner(s.border_top_left_radius),
        tr: corner(s.border_top_right_radius),
        br: corner(s.border_bottom_right_radius),
        bl: corner(s.border_bottom_left_radius),
    };
    if r.is_zero() {
        return CornerRadii::default();
    }
    r.correct(w, h)
}

pub(crate) fn clips(b: &BoxNode) -> bool {
    !b.style.overflow.is_empty() && b.style.overflow != "visible"
}

/// Reports whether a box has a transform.
pub(crate) fn transformed(b: &BoxNode) -> bool {
    !b.style.transform.is_identity()
}

pub(crate) fn filtered(b: &BoxNode) -> bool {
    crate::engine::has_filter(b)
}

pub(crate) fn establishes_new_bfc(b: &BoxNode) -> bool {
    use DisplayKind as D;
    matches!(b.position, PositionKind::Absolute | PositionKind::Fixed)
        || transformed(b)
        || matches!(
            b.display,
            D::TableCell
                | D::TableCaption
                | D::Table
                | D::Flex
                | D::InlineFlex
                | D::Grid
                | D::InlineGrid
                | D::InlineBlock
        )
        || b.float != FloatKind::None
        || clips(b)
        || filtered(b)
}

pub(crate) fn establishes_stacking_context(b: &BoxNode) -> bool {
    b.position != PositionKind::Static || filtered(b) || transformed(b)
}

pub(crate) fn is_anonymous(b: &BoxNode) -> bool {
    matches!(
        b.kind,
        BoxKind::AnonBlock
            | BoxKind::AnonInline
            | BoxKind::AnonFlexItem
            | BoxKind::AnonGridItem
            | BoxKind::AnonTablePart
    )
}

pub(crate) fn clamp_max_min(v: f64, min: f64, max: f64, has_max: bool) -> f64 {
    let v = if has_max && v > max { max } else { v };
    let v = if v < min { min } else { v };
    v.max(0.0)
}

/// The content width of a block-level box in a containing block.
pub(crate) fn resolve_content_width(b: &BoxNode, cb_width: f64, ed: &Edges) -> f64 {
    let s = &*b.style;
    let fs = s.font_size_pt;
    let horiz = ed.ml + ed.mr + ed.insets_x();
    let insets = ed.insets_x();
    if is_anonymous(b) {
        return (cb_width - horiz).max(0.0);
    }
    let border_box = s.box_sizing == "border-box";
    let content_w = match resolve_len(s.width, fs, cb_width) {
        None => cb_width - horiz,
        Some(w) if border_box => w - insets,
        Some(w) => w,
    };
    let mut max_w = len_or_zero(s.max_width, fs, cb_width);
    let mut min_w = len_or_zero(s.min_width, fs, cb_width);
    if border_box {
        max_w -= insets;
        min_w -= insets;
    }
    // `auto` is `none` for max-width.
    clamp_max_min(content_w, min_w, max_w, !is_auto(s.max_width))
}

/// The border-box width that a block-level box wants in a containing block.
pub(crate) fn child_width_for(b: &BoxNode, cb_width: f64) -> f64 {
    let ed = used_edges(b, cb_width);
    resolve_content_width(b, cb_width, &ed) + ed.insets_x()
}

/// A vertical length (`height`, `min-height`, `max-height`) in points.
/// A percentage is of `cb_h`, the height of the containing block (CSS 2.1
/// §10.5, §10.7); `None` for `auto` and for a percentage of a height that
/// is not definite (`cb_h` is `None`).
pub(crate) fn resolve_height_len(l: Length, font_size_pt: f64, cb_h: Option<f64>) -> Option<f64> {
    match (l.unit, cb_h) {
        (LengthUnit::Percent, None) => None,
        _ => resolve_len(l, font_size_pt, cb_h.unwrap_or(0.0)),
    }
}

/// Reports whether the `height` of a box is `auto`, or a percentage that is
/// `auto` because the height of the containing block is not definite.
pub(crate) fn is_height_auto(b: &BoxNode, cb_h: Option<f64>) -> bool {
    is_anonymous(b) || resolve_height_len(b.style.height, b.style.font_size_pt, cb_h).is_none()
}

/// A content height in the limits of `min-height` and `max-height`. A
/// percentage limit with no definite `cb_h` is `none` (max) or 0 (min).
fn clamp_height(b: &BoxNode, h: f64, cb_h: Option<f64>, ed: &Edges) -> f64 {
    HeightLimits::of(b, cb_h, ed).clamp(h)
}

/// The content heights that `min-height` and `max-height` give.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct HeightLimits {
    pub min: f64,
    /// `None` for `none`.
    pub max: Option<f64>,
}

impl HeightLimits {
    /// The limits of a box. A percentage limit with no definite `cb_h` is
    /// `none` (max) or 0 (min).
    pub(crate) fn of(b: &BoxNode, cb_h: Option<f64>, ed: &Edges) -> HeightLimits {
        let s = &*b.style;
        let insets = if s.box_sizing == "border-box" {
            ed.insets_y()
        } else {
            0.0
        };
        let len = |l| resolve_height_len(l, s.font_size_pt, cb_h).map(|h| h - insets);
        HeightLimits {
            min: len(s.min_height).unwrap_or(0.0),
            max: len(s.max_height),
        }
    }

    /// `h` in the limits; `min-height` wins over `max-height`.
    pub(crate) fn clamp(&self, h: f64) -> f64 {
        self.max.map_or(h, |m| h.min(m)).max(self.min).max(0.0)
    }
}

/// An `auto` content height in the limits of min-height and max-height.
pub(crate) fn clamp_auto_height(b: &BoxNode, content_h: f64, cb_h: Option<f64>, ed: &Edges) -> f64 {
    clamp_height(b, content_h, cb_h, ed)
}

/// The content height that the `height` of a box gives, in the limits of
/// min-height and max-height; `None` if the height is `auto` (or a
/// percentage of a height that is not definite).
pub(crate) fn resolve_fixed_height(
    b: &BoxNode,
    height: Length,
    cb_h: Option<f64>,
    ed: &Edges,
) -> Option<f64> {
    let s = &*b.style;
    let insets = if s.box_sizing == "border-box" {
        ed.insets_y()
    } else {
        0.0
    };
    let h = resolve_height_len(height, s.font_size_pt, cb_h)? - insets;
    Some(clamp_height(b, h, cb_h, ed))
}

/// The height of the band that a new block formatting context needs beside
/// floats, before its layout. `cb_h` is the height of its containing block,
/// if definite.
pub(crate) fn bfc_child_band_height(b: &BoxNode, cb_width: f64, cb_h: Option<f64>) -> f64 {
    if is_anonymous(b) {
        return 1.0;
    }
    let ed = used_edges(b, cb_width);
    match resolve_fixed_height(b, b.style.height, cb_h, &ed) {
        Some(h) if h > 0.0 => h,
        _ => 1.0,
    }
}

/// Adjoining margins collapse to the largest positive plus the most
/// negative.
pub(crate) fn collapse_margins(a: f64, b: f64) -> f64 {
    a.max(b).max(0.0) + a.min(b).min(0.0)
}

/// Gives the `auto` left and right margins of a block their share of the
/// free width.
pub(crate) fn resolve_auto_margins_x(b: &BoxNode, cb_width: f64, border_w: f64, ed: &mut Edges) {
    let (l_auto, r_auto) = (is_auto(b.style.margin_left), is_auto(b.style.margin_right));
    if (!l_auto && !r_auto) || is_anonymous(b) {
        return;
    }
    let leftover = cb_width - border_w - ed.ml - ed.mr;
    if leftover <= 0.0 {
        return;
    }
    match (l_auto, r_auto) {
        (true, true) => {
            ed.ml += leftover / 2.0;
            ed.mr += leftover / 2.0;
        }
        (true, false) => ed.ml += leftover,
        _ => ed.mr += leftover,
    }
}

pub(crate) fn debug_tag(b: &BoxNode) -> &'static str {
    match b.kind {
        BoxKind::AnonBlock => "anon-block",
        BoxKind::AnonInline => "anon-inline",
        BoxKind::Replaced => "replaced",
        BoxKind::Text => "text",
        BoxKind::Inline => "inline",
        _ => "block",
    }
}

/// One axis of a relative offset. A percentage with no definite basis is
/// `auto` (CSS 2.1 §9.3.2).
fn axis_relative(start: Length, end: Length, fs: f64, basis: Option<f64>) -> f64 {
    let resolve = |l: Length| match basis {
        Some(basis) => resolve_len(l, fs, basis),
        None if l.unit == LengthUnit::Percent => None,
        None => resolve_len(l, fs, 0.0),
    };
    if let Some(v) = resolve(start) {
        return v;
    }
    resolve(end).map_or(0.0, |v| -v)
}

/// The offset of a relatively positioned box. `cb_h` is the containing
/// block height if it is definite.
pub(crate) fn relative_offset(b: &BoxNode, cb_w: f64, cb_h: Option<f64>) -> (f64, f64) {
    let s = &*b.style;
    (
        axis_relative(s.left, s.right, s.font_size_pt, Some(cb_w)),
        axis_relative(s.top, s.bottom, s.font_size_pt, cb_h),
    )
}

/// One axis of an absolutely positioned box (CSS 2.1 §10.3.7 and §10.6.4):
/// the start of its border box and its content size. `cb` is the start and
/// the extent of the containing block; `offsets` are the start and end
/// offsets (`left`/`right` or `top`/`bottom`).
fn axis_abs(
    (cb_start, cb_extent): (f64, f64),
    (start, end): (Option<f64>, Option<f64>),
    margins: (f64, f64),
    margins_auto: (bool, bool),
    insets: f64,
    size: Option<f64>,
    fill_size: f64,
) -> (f64, f64) {
    let (m_start, m_end) = margins;
    let size_or_fill = size.unwrap_or(fill_size);
    match (start, end, size) {
        (Some(s), Some(e), None) => (
            cb_start + s + m_start,
            (cb_extent - s - e - m_start - m_end - insets).max(0.0),
        ),
        (Some(s), Some(e), Some(size)) => {
            let leftover = cb_extent - s - e - size - insets;
            let used_start = match margins_auto {
                (true, true) => leftover / 2.0,
                (true, false) => leftover,
                _ => m_start,
            };
            (cb_start + s + used_start, size)
        }
        (Some(s), None, _) => (cb_start + s + m_start, size_or_fill),
        (None, Some(e), _) => (
            cb_start + cb_extent - e - m_end - (size_or_fill + insets),
            size_or_fill,
        ),
        (None, None, _) => (cb_start + m_start, size_or_fill),
    }
}

/// The border box of an absolutely positioned box in its containing block,
/// and its content width. `auto_fill_w` is the content width for an `auto`
/// width that the offsets do not give.
pub(crate) fn abs_rect(b: &BoxNode, ed: &Edges, cb: Rect, auto_fill_w: f64) -> (Rect, f64) {
    let s = &*b.style;
    let fs = s.font_size_pt;
    let (insets_x, insets_y) = (ed.insets_x(), ed.insets_y());
    let border_box = s.box_sizing == "border-box";
    let w = resolve_len(s.width, fs, cb.w).map(|w| if border_box { w - insets_x } else { w });
    let h = resolve_len(s.height, fs, cb.h).map(|h| if border_box { h - insets_y } else { h });
    let (left, right) = (
        resolve_len(s.left, fs, cb.w),
        resolve_len(s.right, fs, cb.w),
    );
    let (top, bottom) = (
        resolve_len(s.top, fs, cb.h),
        resolve_len(s.bottom, fs, cb.h),
    );
    let (bx, cw) = axis_abs(
        (cb.x, cb.w),
        (left, right),
        (ed.ml, ed.mr),
        (is_auto(s.margin_left), is_auto(s.margin_right)),
        insets_x,
        w,
        auto_fill_w.max(0.0),
    );
    let h_val = h.unwrap_or(0.0);
    let (by, _) = axis_abs(
        (cb.y, cb.h),
        (top, bottom),
        (ed.mt, ed.mb),
        (is_auto(s.margin_top), is_auto(s.margin_bottom)),
        insets_y,
        h,
        h_val,
    );
    let bh = match (h, top, bottom) {
        (Some(h), _, _) => h + insets_y,
        (None, Some(t), Some(b)) => (cb.h - t - b - ed.mt - ed.mb).max(0.0),
        (None, _, _) => insets_y,
    };
    (
        Rect {
            x: bx,
            y: by,
            w: cw + insets_x,
            h: bh,
        },
        cw,
    )
}

pub(crate) fn abs_width_is_offset_constrained(b: &BoxNode) -> bool {
    is_auto(b.style.width) && !is_auto(b.style.left) && !is_auto(b.style.right)
}

pub(crate) fn abs_width_shrinks_to_fit(b: &BoxNode) -> bool {
    is_auto(b.style.width) && !abs_width_is_offset_constrained(b) && b.kind != BoxKind::Replaced
}

/// Padding and border, left and right, with percentages as 0.
pub(crate) fn horizontal_edges(b: &BoxNode) -> f64 {
    used_edges(b, 0.0).insets_x()
}

/// A `width` that is a length (not `auto`, not a percentage), as a content
/// width.
pub(crate) fn specified_fixed_width(b: &BoxNode) -> Option<f64> {
    let s = &*b.style;
    if matches!(s.width.unit, LengthUnit::Auto | LengthUnit::Percent) {
        return None;
    }
    let v = len_or_zero(s.width, s.font_size_pt, 0.0);
    Some(if s.box_sizing == "border-box" {
        (v - horizontal_edges(b)).max(0.0)
    } else {
        v
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn margins_collapse() {
        assert_eq!(collapse_margins(10.0, 20.0), 20.0);
        assert_eq!(collapse_margins(10.0, -4.0), 6.0);
        assert_eq!(collapse_margins(-10.0, -4.0), -10.0);
    }

    #[test]
    fn absolute_axis() {
        let none = (false, false);
        assert_eq!(
            axis_abs(
                (0.0, 100.0),
                (Some(10.0), Some(20.0)),
                (0.0, 0.0),
                none,
                4.0,
                None,
                0.0
            ),
            (10.0, 66.0)
        );
        assert_eq!(
            axis_abs(
                (0.0, 100.0),
                (Some(10.0), Some(20.0)),
                (0.0, 0.0),
                (true, true),
                0.0,
                Some(30.0),
                0.0
            ),
            (30.0, 30.0)
        );
        assert_eq!(
            axis_abs(
                (0.0, 100.0),
                (None, Some(20.0)),
                (0.0, 5.0),
                none,
                4.0,
                Some(30.0),
                0.0
            ),
            (41.0, 30.0)
        );
        assert_eq!(
            axis_abs(
                (7.0, 100.0),
                (None, None),
                (3.0, 0.0),
                none,
                0.0,
                None,
                50.0
            ),
            (10.0, 50.0)
        );
    }
}
