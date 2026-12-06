//! The computed style of an SVG element.
//!
//! A value that does not parse is ignored with a log message, and the
//! inherited value stays.

use std::sync::Arc;

use omnidoc_css::parse_color_value;
use omnidoc_render::{FillPaint, FillRule, LineCap, LineJoin, Rgba8, StrokePaint};
use omnidoc_xml::case::to_lower;

use crate::cascade::{CascadeCtx, Resolved};
use crate::doc::ElId;
use crate::geom::{parse_length, parse_number, split_list};

/// The font size of the root, in points (CSS `medium`).
pub(crate) const DEFAULT_FONT_SIZE_PT: f64 = 16.0;
/// The limit of `letter-spacing`, `word-spacing` and `baseline-shift`.
pub(crate) const MAX_SPACING_PT: f64 = 1e6;
/// `baseline-shift: sub` and `super`, as a fraction of the font size.
const SUB_FRACTION: f64 = 0.2;
const SUPER_FRACTION: f64 = 0.4;

/// An enum of CSS keywords with the text of each.
macro_rules! keywords {
    ($(#[$meta:meta])* pub enum $name:ident { $($(#[$vmeta:meta])* $variant:ident = $text:literal,)+ }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
        pub enum $name {
            $($(#[$vmeta])* $variant,)+
        }

        impl $name {
            pub fn as_str(self) -> &'static str {
                match self {
                    $($name::$variant => $text,)+
                }
            }

            /// The keyword with exactly this text.
            pub fn parse(s: &str) -> Option<$name> {
                match s {
                    $($text => Some($name::$variant),)+
                    _ => None,
                }
            }
        }
    };
}

keywords! {
    pub enum MaskType {
        #[default]
        Luminance = "luminance",
        Alpha = "alpha",
    }
}

keywords! {
    pub enum Overflow {
        Visible = "visible",
        Scroll = "scroll",
        #[default]
        Hidden = "hidden",
        Auto = "auto",
    }
}

keywords! {
    pub enum TextAnchor {
        #[default]
        Start = "start",
        Middle = "middle",
        End = "end",
    }
}

keywords! {
    pub enum Direction {
        #[default]
        Ltr = "ltr",
        Rtl = "rtl",
    }
}

keywords! {
    pub enum UnicodeBidi {
        #[default]
        Normal = "normal",
        Embed = "embed",
        BidiOverride = "bidi-override",
    }
}

keywords! {
    /// `Horizontal`, the default, has the empty text.
    pub enum WritingMode {
        #[default]
        Horizontal = "",
        VerticalRl = "vertical-rl",
        VerticalLr = "vertical-lr",
    }
}

keywords! {
    /// `Mixed`, the default, has the empty text.
    pub enum TextOrientation {
        #[default]
        Mixed = "",
        Upright = "upright",
        Sideways = "sideways",
    }
}

keywords! {
    /// A value of `dominant-baseline` or `alignment-baseline` that the
    /// engine can compute.
    pub enum Baseline {
        #[default]
        Auto = "auto",
        Alphabetic = "alphabetic",
        /// The name of `alphabetic` in `alignment-baseline`.
        BaselineKeyword = "baseline",
        Middle = "middle",
        Central = "central",
        Hanging = "hanging",
        TextBeforeEdge = "text-before-edge",
        TextAfterEdge = "text-after-edge",
        BeforeEdge = "before-edge",
        AfterEdge = "after-edge",
    }
}

keywords! {
    pub enum DecorationLine {
        #[default]
        Underline = "underline",
        Overline = "overline",
        LineThrough = "line-through",
    }
}

/// A line of `text-decoration`, and the style of the element that declared
/// it: the line has the paint and the font of that element.
#[derive(Debug, Clone, PartialEq)]
pub struct Decoration {
    pub line: DecorationLine,
    pub style: Arc<Style>,
}

/// The computed style.
#[derive(Debug, Clone, PartialEq)]
pub struct Style {
    /// False for `fill: none`, and for a `url()` with no fallback colour.
    pub has_fill: bool,
    pub fill: Rgba8,
    /// The text in `fill: url(...)`; empty if there is none.
    pub fill_server: String,
    pub fill_opacity: f64,
    pub fill_rule: FillRule,

    pub has_stroke: bool,
    pub stroke: Rgba8,
    pub stroke_server: String,
    pub stroke_opacity: f64,
    /// In user units, with a percentage of the viewport that
    /// [`Style::in_viewport`] gives.
    pub stroke_width: f64,
    pub cap: LineCap,
    pub join: LineJoin,
    pub miter_limit: f64,
    /// In user units, as `stroke_width`. Empty: a solid line.
    pub dashes: Arc<[f64]>,
    pub dash_offset: f64,
    /// The computed values of `stroke-width`, `stroke-dasharray` and
    /// `stroke-dashoffset`: a percentage stays a percentage, and a child
    /// inherits it as one (SVG 2, "Stroke properties": the computed value
    /// is an absolute length or a percentage).
    pub(crate) stroke_width_value: StrokeLength,
    pub(crate) dash_values: Arc<[StrokeLength]>,
    pub(crate) dash_offset_value: StrokeLength,

    /// The `color` property (`currentColor`).
    pub color: Rgba8,
    /// Not inherited.
    pub opacity: f64,
    /// `display` is not `none`.
    pub display: bool,
    pub visible: bool,

    pub clip_rule: FillRule,
    /// The values of `clip-path`, `mask` and `filter`; empty for `none`.
    /// Not inherited.
    pub clip_path_ref: String,
    pub mask_ref: String,
    pub filter_ref: String,
    /// Not inherited.
    pub mask_type: MaskType,
    /// Not inherited.
    pub overflow: Overflow,

    pub marker_start_ref: String,
    pub marker_mid_ref: String,
    pub marker_end_ref: String,

    pub font_family: String,
    pub font_size_pt: f64,
    pub font_bold: bool,
    pub font_italic: bool,
    /// The computed weight (CSS Fonts 4 §2.2), for `bolder` and `lighter`
    /// of the children; `font_bold` is the face it selects.
    pub font_weight: f64,
    pub text_anchor: TextAnchor,
    pub direction: Direction,
    /// Not inherited.
    pub unicode_bidi: UnicodeBidi,
    pub letter_spacing_pt: f64,
    pub word_spacing_pt: f64,

    pub dominant_baseline: Baseline,
    /// Not inherited.
    pub alignment_baseline: Baseline,
    pub parent_dominant_baseline: Baseline,
    pub parent_alignment_baseline: Baseline,
    /// This element has a `dominant-baseline` that is not `inherit`.
    pub set_dominant_baseline: bool,
    /// The sum of the shifts of the element and its ancestors.
    pub baseline_shift_pt: f64,

    pub decorations: Vec<Decoration>,

    /// A value that was read and has no effect.
    pub font_stretch_ignored: bool,
    pub font_variant_ignored: bool,
    pub kerning_ignored: bool,

    pub writing_mode: WritingMode,
    pub text_orientation: TextOrientation,
}

impl Default for Style {
    /// The style of the root before its own properties.
    fn default() -> Style {
        let black = Rgba8::new(0, 0, 0, 255);
        Style {
            has_fill: true,
            fill: black,
            fill_server: String::new(),
            fill_opacity: 1.0,
            fill_rule: FillRule::NonZero,
            has_stroke: false,
            stroke: black,
            stroke_server: String::new(),
            stroke_opacity: 1.0,
            stroke_width: 1.0,
            cap: LineCap::Butt,
            join: LineJoin::Miter,
            miter_limit: 4.0,
            dashes: Arc::from([]),
            dash_offset: 0.0,
            stroke_width_value: StrokeLength::User(1.0),
            dash_values: Arc::from([]),
            dash_offset_value: StrokeLength::User(0.0),
            color: black,
            opacity: 1.0,
            display: true,
            visible: true,
            clip_rule: FillRule::NonZero,
            clip_path_ref: String::new(),
            mask_ref: String::new(),
            filter_ref: String::new(),
            mask_type: MaskType::Luminance,
            overflow: Overflow::Hidden,
            marker_start_ref: String::new(),
            marker_mid_ref: String::new(),
            marker_end_ref: String::new(),
            font_family: "sans-serif".to_string(),
            font_size_pt: DEFAULT_FONT_SIZE_PT,
            font_bold: false,
            font_italic: false,
            font_weight: 400.0,
            text_anchor: TextAnchor::Start,
            direction: Direction::Ltr,
            unicode_bidi: UnicodeBidi::Normal,
            letter_spacing_pt: 0.0,
            word_spacing_pt: 0.0,
            dominant_baseline: Baseline::Auto,
            alignment_baseline: Baseline::Auto,
            parent_dominant_baseline: Baseline::Auto,
            parent_alignment_baseline: Baseline::Auto,
            set_dominant_baseline: false,
            baseline_shift_pt: 0.0,
            decorations: Vec::new(),
            font_stretch_ignored: false,
            font_variant_ignored: false,
            kerning_ignored: false,
            writing_mode: WritingMode::Horizontal,
            text_orientation: TextOrientation::Mixed,
        }
    }
}

/// The value of a property, if there is one and it is not `inherit`.
fn prop<'a>(attr: &'a Resolved, name: &str) -> Option<&'a str> {
    attr.get(name).filter(|v| *v != "inherit")
}

/// `v` in lower case, without the white space at its two ends.
fn fold(v: &str) -> String {
    to_lower(v.trim())
}

fn unparseable(name: &str, val: &str) {
    tracing::warn!("svg: ignoring {name}={val:?}: unparseable");
}

fn clamp(v: f64, lo: f64, hi: f64) -> f64 {
    if v < lo {
        lo
    } else if v > hi {
        hi
    } else {
        v
    }
}

fn compose_alpha(mut c: Rgba8, opacity: f64) -> Rgba8 {
    c.a = (f64::from(c.a) * clamp(opacity, 0.0, 1.0)).round() as u8;
    c
}

impl Style {
    /// The style of a child with no element: the inherited properties
    /// stay, and the properties that are not inherited have their initial
    /// values.
    pub fn inherit(&self) -> Style {
        let mut s = self.clone();
        s.opacity = 1.0;
        s.clip_path_ref.clear();
        s.mask_ref.clear();
        s.filter_ref.clear();
        s.mask_type = MaskType::Luminance;
        s.overflow = Overflow::Hidden;
        s.unicode_bidi = UnicodeBidi::Normal;
        s.parent_dominant_baseline = self.dominant_baseline;
        s.parent_alignment_baseline = self.alignment_baseline;
        s.alignment_baseline = Baseline::Auto;
        s.set_dominant_baseline = false;
        s
    }

    /// The style of the element `id`, whose parent has this style.
    pub fn apply(&self, id: ElId, ctx: &CascadeCtx<'_>) -> Style {
        let parent = self;
        let mut s = parent.inherit();
        let attr = &ctx.resolve(id);
        let tag = ctx.doc.el(id).local.as_str();

        apply_font_shorthand(&mut s, parent.font_size_pt, parent.font_weight, attr);
        apply_font_size(&mut s, parent.font_size_pt, attr);
        apply_font_family(&mut s, attr);
        apply_font_weight(&mut s, parent.font_weight, attr);
        apply_font_style(&mut s, attr);
        apply_font_stretch(&mut s, attr);
        apply_font_variant(&mut s, attr);
        apply_kerning(&mut s, attr);
        apply_writing_mode(&mut s, tag, attr);
        apply_text_orientation(&mut s, attr);
        if let Some(v) = keyword(attr, "text-anchor") {
            s.text_anchor = v;
        }
        if let Some(v) = keyword(attr, "direction") {
            s.direction = v;
        }
        if let Some(v) = keyword(attr, "unicode-bidi") {
            s.unicode_bidi = v;
        }
        // After the font size: `em` uses the size of this element.
        let size = s.font_size_pt;
        apply_spacing("letter-spacing", &mut s.letter_spacing_pt, size, attr);
        apply_spacing("word-spacing", &mut s.word_spacing_pt, size, attr);
        apply_dominant_baseline(&mut s, attr);
        let parent_alignment = s.parent_alignment_baseline;
        apply_baseline_keyword(
            "alignment-baseline",
            &mut s.alignment_baseline,
            parent_alignment,
            attr,
        );
        apply_baseline_shift(&mut s, parent.baseline_shift_pt, attr);

        // `color` is before the paints: `currentColor` uses the colour of
        // this element.
        apply_color(&mut s, attr);
        let cur = s.color;
        apply_paint(
            "fill",
            &mut s.has_fill,
            &mut s.fill,
            &mut s.fill_server,
            cur,
            attr,
        );
        apply_opacity("fill-opacity", &mut s.fill_opacity, attr);
        apply_rule("fill-rule", &mut s.fill_rule, attr);
        apply_paint(
            "stroke",
            &mut s.has_stroke,
            &mut s.stroke,
            &mut s.stroke_server,
            cur,
            attr,
        );
        apply_opacity("stroke-opacity", &mut s.stroke_opacity, attr);
        apply_stroke_width(&mut s, attr);
        apply_line_cap(&mut s, attr);
        apply_line_join(&mut s, attr);
        apply_miter_limit(&mut s, attr);
        apply_dash_array(&mut s, attr);
        apply_dash_offset(&mut s, attr);
        // A percentage is 0 until the scene gives the viewport.
        s.resolve_stroke_lengths(0.0);
        apply_opacity("opacity", &mut s.opacity, attr);
        if let Some(val) = prop(attr, "display") {
            s.display = val != "none";
        }
        apply_visibility(&mut s, attr);
        apply_rule("clip-rule", &mut s.clip_rule, attr);
        apply_reference("clip-path", &mut s.clip_path_ref, attr);
        apply_reference("mask", &mut s.mask_ref, attr);
        apply_reference("filter", &mut s.filter_ref, attr);
        if let Some(val) = prop(attr, "mask-type") {
            match MaskType::parse(val) {
                Some(v) => s.mask_type = v,
                None => unparseable("mask-type", val),
            }
        }
        if let Some(v) = overflow_value(attr) {
            s.overflow = v;
        }
        apply_reference("marker-start", &mut s.marker_start_ref, attr);
        apply_reference("marker-mid", &mut s.marker_mid_ref, attr);
        apply_reference("marker-end", &mut s.marker_end_ref, attr);
        // The last step: a line keeps the complete style of this element.
        apply_text_decoration(&mut s, attr);
        s
    }

    /// The fill colour with `fill-opacity`.
    pub(crate) fn fill_rgba(&self) -> Rgba8 {
        compose_alpha(self.fill, self.fill_opacity)
    }

    /// The stroke colour with `stroke-opacity`.
    pub(crate) fn stroke_rgba(&self) -> Rgba8 {
        compose_alpha(self.stroke, self.stroke_opacity)
    }

    /// The solid fill; `None` if the element has no fill or is not visible.
    pub fn fill_paint(&self) -> Option<FillPaint> {
        (self.has_fill && self.visible).then(|| FillPaint {
            color: self.fill_rgba(),
            rule: self.fill_rule,
            ..Default::default()
        })
    }

    /// The solid stroke; `None` if the element has no stroke, is not
    /// visible, or has the width 0.
    pub fn stroke_paint(&self) -> Option<StrokePaint> {
        (self.has_stroke && self.visible && self.stroke_width > 0.0).then(|| StrokePaint {
            color: self.stroke_rgba(),
            width: self.stroke_width,
            cap: self.cap,
            join: self.join,
            miter_limit: self.miter_limit,
            dash_array: self.dashes.to_vec(),
            dash_phase: self.dash_offset,
            ..Default::default()
        })
    }

    /// True if a new viewport clips its content: `overflow` is not
    /// `visible` and not `scroll`.
    pub(crate) fn wants_viewport_clip(&self) -> bool {
        !matches!(self.overflow, Overflow::Visible | Overflow::Scroll)
    }

    pub fn direction_rtl(&self) -> bool {
        self.direction == Direction::Rtl
    }

    pub fn bidi_override(&self) -> bool {
        self.unicode_bidi == UnicodeBidi::BidiOverride
    }

    pub fn vertical(&self) -> bool {
        self.writing_mode != WritingMode::Horizontal
    }

    /// Replaces a line of the same kind and adds this one at the end.
    fn add_decoration(&mut self, line: DecorationLine, declaring: &Arc<Style>) {
        self.decorations.retain(|d| d.line != line);
        self.decorations.push(Decoration {
            line,
            style: declaring.clone(),
        });
    }

    /// This style with each decoration line declared by this style: for a
    /// subtree that is drawn with another style than its ancestors (`use`).
    pub(crate) fn rebase_decorations(mut self) -> Style {
        if self.decorations.is_empty() {
            return self;
        }
        let lines: Vec<DecorationLine> = self.decorations.iter().map(|d| d.line).collect();
        self.decorations.clear();
        let own = Arc::new(self.clone());
        self.decorations = lines
            .into_iter()
            .map(|line| Decoration {
                line,
                style: own.clone(),
            })
            .collect();
        self
    }

    /// This style at the start of a text chunk that does not continue the
    /// baseline of its ancestors.
    pub(crate) fn reset_baselines(mut self) -> Style {
        self.baseline_shift_pt = 0.0;
        if !self.set_dominant_baseline {
            self.dominant_baseline = Baseline::Auto;
        }
        self
    }
}

fn apply_color(s: &mut Style, attr: &Resolved) {
    let Some(val) = prop(attr, "color") else {
        return;
    };
    match parse_color_value(val) {
        Some(c) => s.color = c,
        None => unparseable("color", val),
    }
}

fn apply_paint(
    name: &str,
    has: &mut bool,
    c: &mut Rgba8,
    server: &mut String,
    cur: Rgba8,
    attr: &Resolved,
) {
    let Some(val) = attr.get(name) else {
        return;
    };
    let val = val.trim();
    match val {
        "inherit" => return,
        "none" => {
            *has = false;
            server.clear();
            return;
        }
        "currentColor" => {
            *has = true;
            server.clear();
            *c = cur;
            return;
        }
        _ => {}
    }
    if val.get(..4).is_some_and(|p| p.eq_ignore_ascii_case("url(")) {
        let Some((id, fallback)) = parse_paint_server_ref(val) else {
            crate::warn(&format!(
                "svg: ignoring {name}={val:?}: unparseable url() reference"
            ));
            return;
        };
        if fallback.is_empty() {
            *server = id.to_string();
            *has = false;
            return;
        }
        let Some(parsed) = parse_color_value(fallback) else {
            crate::warn(&format!(
                "svg: ignoring {name}={val:?}: unparseable fallback color"
            ));
            return;
        };
        *server = id.to_string();
        *has = true;
        *c = parsed;
        return;
    }
    // A plain colour removes the server of the parent, also if the colour
    // does not parse.
    server.clear();
    match parse_color_value(val) {
        Some(parsed) => {
            *has = true;
            *c = parsed;
        }
        None => unparseable(name, val),
    }
}

/// Divides `url(#id) fallback` at the first `)`: the text in the brackets
/// with no quotes, and the text after. CSS white space before `url(` is
/// not part of the value.
pub(crate) fn parse_paint_server_ref(val: &str) -> Option<(&str, &str)> {
    let val = val.trim_start_matches([' ', '\t', '\n', '\r', '\x0c']);
    let end = val.find(')')?;
    let id = val.get(4..end).unwrap_or_default();
    let id = id.trim().trim_matches(['"', '\'']);
    Some((id, val[end + 1..].trim()))
}

/// Reads an opacity: a number or a percentage, limited to 0..1. The result
/// is true if `dst` was set.
pub(crate) fn apply_opacity(name: &str, dst: &mut f64, attr: &Resolved) -> bool {
    let Some(val) = prop(attr, name) else {
        return false;
    };
    let number = val.strip_suffix('%').unwrap_or(val).trim();
    let Some(mut v) = parse_number(number) else {
        unparseable(name, val);
        return false;
    };
    if val.trim().ends_with('%') {
        v /= 100.0;
    }
    *dst = clamp(v, 0.0, 1.0);
    true
}

/// The `overflow` of an element; `None` if it is absent, is `inherit`, or
/// does not parse.
pub(crate) fn overflow_value(attr: &Resolved) -> Option<Overflow> {
    let val = fold(prop(attr, "overflow")?);
    let parsed = Overflow::parse(&val);
    if parsed.is_none() {
        unparseable("overflow", &val);
    }
    parsed
}

fn apply_rule(name: &str, dst: &mut FillRule, attr: &Resolved) {
    match prop(attr, name) {
        Some("nonzero") => *dst = FillRule::NonZero,
        Some("evenodd") => *dst = FillRule::EvenOdd,
        Some(val) => unparseable(name, val),
        None => {}
    }
}

/// `clip-path`, `mask`, `filter` and the markers: the value as written, or
/// empty for `none`.
fn apply_reference(name: &str, dst: &mut String, attr: &Resolved) {
    let Some(val) = prop(attr, name) else {
        return;
    };
    let val = val.trim();
    dst.clear();
    if val != "none" {
        dst.push_str(val);
    }
}

/// The value of a stroke length property: a length in user units, or a
/// percentage of the normalized diagonal of the viewport where the element
/// is drawn (SVG 2, "Units").
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum StrokeLength {
    User(f64),
    Percent(f64),
}

impl StrokeLength {
    /// A length or a percentage; `em` and `ex` are of the font size of the
    /// element.
    fn parse(val: &str, font_size: f64) -> Option<StrokeLength> {
        let val = val.trim();
        if let Some(p) = val.strip_suffix('%') {
            return parse_number(p).map(StrokeLength::Percent);
        }
        let (v, unit) = split_length_unit(val);
        match (unit, v) {
            ("em", Some(v)) => Some(StrokeLength::User(v * font_size)),
            ("ex", Some(v)) => Some(StrokeLength::User(v * font_size * 0.5)),
            _ => parse_length(val, 0.0).map(StrokeLength::User),
        }
    }

    fn is_negative(self) -> bool {
        match self {
            StrokeLength::User(v) | StrokeLength::Percent(v) => v < 0.0,
        }
    }

    fn resolve(self, diag: f64) -> f64 {
        match self {
            StrokeLength::User(v) => v,
            StrokeLength::Percent(p) => p / 100.0 * diag,
        }
    }
}

impl Style {
    /// The style with its stroke lengths in user units, for an element in a
    /// viewport whose normalized diagonal is `diag`
    /// (√(w² + h²) / √2).
    pub(crate) fn in_viewport(mut self, diag: f64) -> Style {
        self.resolve_stroke_lengths(diag);
        self
    }

    fn resolve_stroke_lengths(&mut self, diag: f64) {
        self.stroke_width = self.stroke_width_value.resolve(diag);
        self.dash_offset = self.dash_offset_value.resolve(diag);
        let dashes: Vec<f64> = self.dash_values.iter().map(|v| v.resolve(diag)).collect();
        // A sum of zero: a solid line.
        self.dashes = if dashes.iter().sum::<f64>() == 0.0 {
            Arc::from([])
        } else {
            dashes.into()
        };
    }
}

fn apply_stroke_width(s: &mut Style, attr: &Resolved) {
    let Some(val) = prop(attr, "stroke-width") else {
        return;
    };
    match StrokeLength::parse(val, s.font_size_pt) {
        Some(v) if !v.is_negative() => s.stroke_width_value = v,
        _ => unparseable("stroke-width", val),
    }
}

fn apply_line_cap(s: &mut Style, attr: &Resolved) {
    match prop(attr, "stroke-linecap") {
        Some("butt") => s.cap = LineCap::Butt,
        Some("round") => s.cap = LineCap::Round,
        Some("square") => s.cap = LineCap::Square,
        Some(val) => unparseable("stroke-linecap", val),
        None => {}
    }
}

fn apply_line_join(s: &mut Style, attr: &Resolved) {
    match prop(attr, "stroke-linejoin") {
        Some("miter") => s.join = LineJoin::Miter,
        Some("round") => s.join = LineJoin::Round,
        Some("bevel") => s.join = LineJoin::Bevel,
        Some(val @ ("arcs" | "miter-clip")) => {
            crate::warn(&format!(
                "svg: stroke-linejoin={val:?}: unsupported join geometry, using miter"
            ));
            s.join = LineJoin::Miter;
        }
        Some(val) => unparseable("stroke-linejoin", val),
        None => {}
    }
}

fn apply_miter_limit(s: &mut Style, attr: &Resolved) {
    let Some(val) = prop(attr, "stroke-miterlimit") else {
        return;
    };
    match parse_number(val) {
        Some(v) if v >= 1.0 => s.miter_limit = v,
        _ => unparseable("stroke-miterlimit", val),
    }
}

fn apply_dash_array(s: &mut Style, attr: &Resolved) {
    let Some(val) = prop(attr, "stroke-dasharray") else {
        return;
    };
    let val = val.trim();
    if val == "none" {
        s.dash_values = Arc::from([]);
        return;
    }
    let size = s.font_size_pt;
    let list: Option<Vec<StrokeLength>> = split_list(val)
        .map(|v| StrokeLength::parse(v, size))
        .collect();
    let Some(list) = list.filter(|l| !l.is_empty()) else {
        unparseable("stroke-dasharray", val);
        return;
    };
    // A negative value: a solid line.
    let solid = list.iter().any(|v| v.is_negative());
    s.dash_values = if solid { Arc::from([]) } else { list.into() };
}

fn apply_dash_offset(s: &mut Style, attr: &Resolved) {
    let Some(val) = prop(attr, "stroke-dashoffset") else {
        return;
    };
    match StrokeLength::parse(val, s.font_size_pt) {
        Some(v) => s.dash_offset_value = v,
        None => unparseable("stroke-dashoffset", val),
    }
}

fn apply_visibility(s: &mut Style, attr: &Resolved) {
    match prop(attr, "visibility") {
        Some("visible") => s.visible = true,
        Some("hidden" | "collapse") => s.visible = false,
        Some(val) => unparseable("visibility", val),
        None => {}
    }
}

/// The factor of an absolute `font-size` keyword.
fn absolute_font_size(keyword: &str) -> Option<f64> {
    Some(match keyword {
        "xx-small" => 3.0 / 5.0,
        "x-small" => 3.0 / 4.0,
        "small" => 8.0 / 9.0,
        "medium" => 1.0,
        "large" => 6.0 / 5.0,
        "x-large" => 3.0 / 2.0,
        "xx-large" => 2.0,
        _ => return None,
    })
}

fn relative_font_size(keyword: &str) -> Option<f64> {
    match keyword {
        "smaller" => Some(5.0 / 6.0),
        "larger" => Some(6.0 / 5.0),
        _ => None,
    }
}

fn apply_font_size(s: &mut Style, parent_pt: f64, attr: &Resolved) {
    let Some(val) = prop(attr, "font-size") else {
        return;
    };
    let val = &fold(val);
    if let Some(f) = absolute_font_size(val) {
        s.font_size_pt = DEFAULT_FONT_SIZE_PT * f;
        return;
    }
    if let Some(f) = relative_font_size(val) {
        s.font_size_pt = parent_pt * f;
        return;
    }
    let (v, unit) = split_length_unit(val);
    let pt = match (unit, v) {
        ("", _) => match parse_length(val, 0.0) {
            Some(abs) => abs,
            None => return unparseable("font-size", val),
        },
        (_, None) => return unparseable("font-size", val),
        ("em", Some(v)) => v * parent_pt,
        ("ex", Some(v)) => v * parent_pt * 0.5,
        (_, Some(v)) => v / 100.0 * parent_pt,
    };
    if pt < 0.0 {
        crate::warn(&format!("svg: ignoring font-size={val:?}: negative size"));
        return;
    }
    s.font_size_pt = pt;
}

/// Divides a number and a unit that is relative to the font: `em`, `ex` or
/// `%`. The unit is empty for another unit and for no unit.
fn split_length_unit(s: &str) -> (Option<f64>, &'static str) {
    for unit in ["em", "ex", "%"] {
        if let Some(number) = s.strip_suffix(unit) {
            return (parse_number(number), unit);
        }
    }
    (parse_number(s), "")
}

fn apply_font_family(s: &mut Style, attr: &Resolved) {
    let Some(val) = prop(attr, "font-family") else {
        return;
    };
    let cleaned = clean_family_list(val);
    if cleaned.is_empty() {
        crate::warn(&format!(
            "svg: ignoring font-family={val:?}: no usable family name"
        ));
        return;
    }
    s.font_family = cleaned;
}

/// A family list with no quotes and no empty names, joined with `", "`.
fn clean_family_list(val: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    for part in val.split(',') {
        let mut p = part.trim();
        let b = p.as_bytes();
        if b.len() >= 2 && (b[0] == b'"' || b[0] == b'\'') && b[b.len() - 1] == b[0] {
            p = p[1..p.len() - 1].trim();
        }
        if !p.is_empty() {
            out.push(p);
        }
    }
    out.join(", ")
}

/// `font-weight` by the parser of the CSS crate (CSS Fonts 4 §2.2).
fn apply_font_weight(s: &mut Style, parent_weight: f64, attr: &Resolved) {
    let Some(val) = prop(attr, "font-weight") else {
        return;
    };
    match omnidoc_css::font_weight(val.trim(), parent_weight) {
        Some(w) => {
            s.font_weight = w;
            s.font_bold = omnidoc_css::is_bold_weight(w);
        }
        None => unparseable("font-weight", val),
    }
}

fn apply_font_style(s: &mut Style, attr: &Resolved) {
    let Some(val) = prop(attr, "font-style") else {
        return;
    };
    match fold(val).as_str() {
        "normal" => s.font_italic = false,
        // The bundled faces have one slanted form.
        "italic" | "oblique" => s.font_italic = true,
        _ => unparseable("font-style", val),
    }
}

/// A property whose value is one keyword of `K`, with no regard to case.
fn keyword<K: KeywordSet>(attr: &Resolved, name: &str) -> Option<K> {
    let val = prop(attr, name)?;
    let parsed = K::from_keyword(&fold(val));
    if parsed.is_none() {
        unparseable(name, val);
    }
    parsed
}

trait KeywordSet: Sized {
    fn from_keyword(s: &str) -> Option<Self>;
}

impl KeywordSet for TextAnchor {
    fn from_keyword(s: &str) -> Option<Self> {
        TextAnchor::parse(s)
    }
}

impl KeywordSet for Direction {
    fn from_keyword(s: &str) -> Option<Self> {
        Direction::parse(s)
    }
}

impl KeywordSet for UnicodeBidi {
    fn from_keyword(s: &str) -> Option<Self> {
        UnicodeBidi::parse(s)
    }
}

fn apply_spacing(name: &str, dst: &mut f64, size_pt: f64, attr: &Resolved) {
    let Some(val) = prop(attr, name) else {
        return;
    };
    let val = &fold(val);
    if val == "normal" {
        *dst = 0.0;
        return;
    }
    match parse_font_rel_length(val, size_pt) {
        Some(v) => *dst = clamp(v, -MAX_SPACING_PT, MAX_SPACING_PT),
        None => unparseable(name, val),
    }
}

/// A length whose `em`, `ex` and `%` are relative to a font size.
pub(crate) fn parse_font_rel_length(s: &str, size_pt: f64) -> Option<f64> {
    let s = &fold(s);
    if let (Some(v), unit) = split_length_unit(s) {
        match unit {
            "em" => return Some(v * size_pt),
            "ex" => return Some(v * size_pt * 0.5),
            "%" => return Some(v / 100.0 * size_pt),
            _ => {}
        }
    }
    parse_length(s, size_pt)
}

fn apply_dominant_baseline(s: &mut Style, attr: &Resolved) {
    if attr
        .get("dominant-baseline")
        .is_some_and(|v| fold(v) != "inherit")
    {
        s.set_dominant_baseline = true;
    }
    let parent = s.parent_dominant_baseline;
    apply_baseline_keyword("dominant-baseline", &mut s.dominant_baseline, parent, attr);
}

fn apply_baseline_keyword(name: &str, dst: &mut Baseline, parent: Baseline, attr: &Resolved) {
    let Some(val) = attr.get(name) else {
        return;
    };
    if val == "inherit" {
        *dst = parent;
        return;
    }
    let val = &fold(val);
    if let Some(v) = Baseline::parse(val) {
        *dst = v;
        return;
    }
    match val.as_str() {
        "ideographic" | "mathematical" | "no-change" | "reset-size" | "use-script" => {
            crate::warn(&format!(
                "svg: {name}={val:?} needs OS/2 or BASE table metrics that are not read; using the alphabetic baseline"
            ));
            *dst = Baseline::Auto;
        }
        _ => unparseable(name, val),
    }
}

fn apply_baseline_shift(s: &mut Style, parent_shift: f64, attr: &Resolved) {
    let Some(val) = prop(attr, "baseline-shift") else {
        return;
    };
    let val = &fold(val);
    let delta = match val.as_str() {
        "baseline" => 0.0,
        "sub" => -SUB_FRACTION * s.font_size_pt,
        "super" => SUPER_FRACTION * s.font_size_pt,
        _ => match parse_font_rel_length(val, s.font_size_pt) {
            Some(v) => v,
            None => return unparseable("baseline-shift", val),
        },
    };
    s.baseline_shift_pt = clamp(parent_shift + delta, -MAX_SPACING_PT, MAX_SPACING_PT);
}

fn apply_text_decoration(s: &mut Style, attr: &Resolved) {
    let Some(val) = prop(attr, "text-decoration") else {
        return;
    };
    let val = &fold(val);
    if val == "none" {
        s.decorations.clear();
        return;
    }
    // The lines have the paint and the font of this element.
    let mut snapshot = s.clone();
    snapshot.decorations.clear();
    let snapshot = Arc::new(snapshot);
    let separators = [',', ' ', '\t', '\n', '\r', '\x0c'];
    for word in val.split(separators).filter(|w| !w.is_empty()) {
        match DecorationLine::parse(word) {
            Some(line) => s.add_decoration(line, &snapshot),
            None if word == "blink" || word == "none" => {}
            None => crate::warn(&format!(
                "svg: ignoring text-decoration keyword {word:?}: unsupported"
            )),
        }
    }
}

fn apply_font_stretch(s: &mut Style, attr: &Resolved) {
    let Some(val) = prop(attr, "font-stretch") else {
        return;
    };
    let val = &fold(val);
    if val == "normal" {
        return;
    }
    s.font_stretch_ignored = true;
    crate::warn(&format!(
        "svg: font-stretch={val:?} ignored: no condensed/expanded face is bundled and no synthetic stretching exists"
    ));
}

fn apply_writing_mode(s: &mut Style, tag: &str, attr: &Resolved) {
    let Some(val) = prop(attr, "writing-mode") else {
        return;
    };
    // The property applies to a text chunk; a `tspan` cannot change it.
    if tag == "tspan" {
        return;
    }
    let val = &fold(val);
    s.writing_mode = match val.as_str() {
        "horizontal-tb" | "lr" | "lr-tb" | "rl" | "rl-tb" => WritingMode::Horizontal,
        "vertical-rl" | "tb" | "tb-rl" => WritingMode::VerticalRl,
        "vertical-lr" => WritingMode::VerticalLr,
        _ => {
            crate::warn(&format!(
                "svg: writing-mode={val:?} not recognized; laying out horizontally"
            ));
            return;
        }
    };
}

fn apply_text_orientation(s: &mut Style, attr: &Resolved) {
    let Some(val) = prop(attr, "text-orientation") else {
        return;
    };
    let val = &fold(val);
    s.text_orientation = match val.as_str() {
        "mixed" => TextOrientation::Mixed,
        "upright" => TextOrientation::Upright,
        "sideways" | "sideways-right" => TextOrientation::Sideways,
        _ => {
            crate::warn(&format!(
                "svg: text-orientation={val:?} not recognized; using mixed"
            ));
            return;
        }
    };
}

fn apply_font_variant(s: &mut Style, attr: &Resolved) {
    let Some(val) = prop(attr, "font-variant") else {
        return;
    };
    let val = &fold(val);
    if val == "normal" {
        return;
    }
    s.font_variant_ignored = true;
    crate::warn(&format!(
        "svg: font-variant={val:?} ignored: no small-caps face is bundled and OpenType features are not plumbed through the shaper"
    ));
}

fn apply_kerning(s: &mut Style, attr: &Resolved) {
    for name in ["kerning", "font-kerning"] {
        let Some(val) = prop(attr, name) else {
            continue;
        };
        let val = &fold(val);
        if val == "auto" || val == "normal" {
            continue;
        }
        s.kerning_ignored = true;
        crate::warn(&format!(
            "svg: {name}={val:?} ignored: no GPOS kerning-pair pass runs for simple scripts, so there is nothing to disable or override"
        ));
    }
}

/// The `font` shorthand: `[style] [variant] [weight] [stretch] size[/line-height] family`.
/// A shorthand that does not parse changes nothing.
fn apply_font_shorthand(s: &mut Style, parent_pt: f64, parent_weight: f64, attr: &Resolved) {
    let Some(val) = prop(attr, "font") else {
        return;
    };
    let val = val.trim();
    if matches!(
        to_lower(val).as_str(),
        "caption" | "icon" | "menu" | "message-box" | "small-caption" | "status-bar"
    ) {
        crate::warn(&format!(
            "svg: ignoring font={val:?}: system font keywords name platform UI fonts this engine cannot resolve"
        ));
        return;
    }
    let fields: Vec<&str> = val.split_whitespace().collect();
    let (mut italic, mut weight) = (false, 400.0);
    // A number is the weight if a size follows it; else it is the size.
    let is_size = |token: &str| {
        let token = token.split('/').next().unwrap_or_default();
        resolve_font_size_token(token, parent_pt).is_some()
    };
    let (mut variant_ignored, mut stretch_ignored) = (false, false);
    let mut i = 0;
    while i < fields.len() {
        match to_lower(fields[i]).as_str() {
            "normal" => {}
            "italic" | "oblique" => italic = true,
            "small-caps" => {
                variant_ignored = true;
                tracing::warn!(
                    "svg: font shorthand's small-caps ignored: no small-caps face is bundled"
                );
            }
            word @ ("bold" | "bolder" | "lighter") => {
                weight = omnidoc_css::font_weight(word, parent_weight).unwrap_or(weight);
            }
            word if parse_number(word).is_some()
                && fields.get(i + 1).is_some_and(|next| is_size(next)) =>
            {
                match omnidoc_css::font_weight(word, parent_weight) {
                    Some(w) => weight = w,
                    None => {
                        crate::warn(&format!(
                            "svg: ignoring font={val:?}: unparseable font-weight {word:?}"
                        ));
                        return;
                    }
                }
            }
            "ultra-condensed" | "extra-condensed" | "condensed" | "semi-condensed"
            | "semi-expanded" | "expanded" | "extra-expanded" | "ultra-expanded" => {
                stretch_ignored = true;
                crate::warn(&format!(
                    "svg: font shorthand's stretch keyword {:?} ignored: no condensed/expanded face is bundled",
                    fields[i]
                ));
            }
            _ => break,
        }
        i += 1;
    }
    if i >= fields.len() {
        crate::warn(&format!(
            "svg: ignoring font={val:?}: no font-size in the shorthand"
        ));
        return;
    }
    let size_token = fields[i].split('/').next().unwrap_or_default();
    let Some(size_pt) = resolve_font_size_token(size_token, parent_pt) else {
        crate::warn(&format!(
            "svg: ignoring font={val:?}: unparseable font-size {size_token:?}"
        ));
        return;
    };
    let family = clean_family_list(&fields[i + 1..].join(" "));
    if family.is_empty() {
        crate::warn(&format!(
            "svg: ignoring font={val:?}: no font-family in the shorthand"
        ));
        return;
    }
    s.font_size_pt = size_pt;
    s.font_family = family;
    s.font_italic = italic;
    s.font_weight = weight;
    s.font_bold = omnidoc_css::is_bold_weight(weight);
    s.font_variant_ignored = variant_ignored;
    s.font_stretch_ignored = stretch_ignored;
}

fn resolve_font_size_token(token: &str, parent_pt: f64) -> Option<f64> {
    let token = &fold(token);
    if let Some(f) = absolute_font_size(token) {
        return Some(DEFAULT_FONT_SIZE_PT * f);
    }
    if let Some(f) = relative_font_size(token) {
        return Some(parent_pt * f);
    }
    parse_font_rel_length(token, parent_pt).filter(|v| *v >= 0.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::Document;

    /// The weight and the boldness of a group with `attr="value"` in a
    /// group with `font-weight="parent"`.
    fn weight(parent: &str, attr: &str, value: &str) -> (f64, bool) {
        let src = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg"><g font-weight="{parent}"><g {attr}="{value}"/></g></svg>"#
        );
        let doc = Document::parse(src.as_bytes()).unwrap();
        let ctx = CascadeCtx {
            doc: &doc,
            idx: None,
            host: None,
        };
        let s = [Document::ROOT, 1, 2]
            .into_iter()
            .fold(Style::default(), |s, id| s.apply(id, &ctx));
        (s.font_weight, s.font_bold)
    }

    // Rule `svg-font-weight`: `font-weight` follows CSS Fonts 4 §2.2:
    // normal | bold | bolder | lighter | <number [1,1000]>, keywords in
    // ASCII case, `bolder` and `lighter` by the table of relative weights,
    // and a weight above 500 selects the bold face (§5.2). An invalid value
    // keeps the inherited weight.
    #[test]
    fn font_weight_follows_css_fonts_4() {
        for (parent, value, want) in [
            ("400", "BOLD", (700.0, true)),
            ("400", "550", (550.0, true)),
            ("400", "500", (500.0, false)),
            ("400", "450.5", (450.5, false)),
            ("300", "bolder", (400.0, false)),
            ("400", "bolder", (700.0, true)),
            ("600", "bolder", (900.0, true)),
            ("950", "bolder", (950.0, true)),
            ("50", "lighter", (50.0, false)),
            ("500", "lighter", (100.0, false)),
            ("600", "lighter", (400.0, false)),
            ("800", "lighter", (700.0, true)),
            ("700", "bogus", (700.0, true)),
            ("700", "0", (700.0, true)),
            ("700", "1001", (700.0, true)),
        ] {
            assert_eq!(
                weight(parent, "font-weight", value),
                want,
                "{parent} {value}"
            );
        }
        // The `font` shorthand takes the same weights.
        for (parent, value, want) in [
            ("400", "600 12px serif", (600.0, true)),
            ("400", "550 12px serif", (550.0, true)),
            ("700", "bolder 12px serif", (900.0, true)),
            ("700", "12 serif", (400.0, false)),
        ] {
            assert_eq!(weight(parent, "font", value), want, "{parent} {value}");
        }
    }
}
