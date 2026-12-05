//! Filters: the `filter` element with its primitives, and CSS filter
//! function lists. Port of Go `filter.go`, `filterprims.go`,
//! `filterfunc.go` and `dropshadow.go`.

use std::collections::HashMap;
use std::sync::Arc;

use omnidoc_css::parse_color_value;
use omnidoc_filtereffects::Function;
use omnidoc_render::Rgba8;
use omnidoc_svg_filter::{
    blend_mode_from_css, hue_rotate_matrix, saturate_matrix, ColorMatrix, IDENTITY_COLOR_MATRIX,
    LUMINANCE_TO_ALPHA_MATRIX,
};

use super::builder::{fragment_id, func_iri, is_func_iri, SceneBuilder};
use super::mask::region;
use super::{
    CompositeOperator, Filter, FilterColorSpace, FilterInput, FilterPrimitive, PrimitiveKind, Units,
};
use crate::cascade::CascadeCtx;
use crate::doc::{ElId, Element};
use crate::geom::{parse_length, parse_number, parse_number_list};
use crate::style::Style;

/// The largest number of filters that a function list can chain with
/// `url()`.
const MAX_FILTER_CHAIN_DEPTH: usize = 64;
/// The largest number of primitives of one filter.
const MAX_FILTER_PRIMITIVES: usize = 64;
/// `feDropShadow` is five primitives: blur, offset, flood, composite, merge.
const DROP_SHADOW_CHAIN_LENGTH: usize = 5;

const BLACK: Rgba8 = Rgba8::new(0, 0, 0, 255);

/// Primitives that are not supported. A filter with one of them is not
/// applied.
fn is_unsupported_primitive(local: &str) -> bool {
    matches!(
        local,
        "feTurbulence"
            | "feConvolveMatrix"
            | "feDiffuseLighting"
            | "feSpecularLighting"
            | "feMorphology"
            | "feImage"
            | "feTile"
            | "feComponentTransfer"
            | "feDisplacementMap"
    )
}

fn primitive_kind(local: &str) -> Option<PrimitiveKind> {
    Some(match local {
        "feFlood" => PrimitiveKind::Flood,
        "feOffset" => PrimitiveKind::Offset,
        "feGaussianBlur" => PrimitiveKind::GaussianBlur,
        "feComposite" => PrimitiveKind::Composite,
        "feBlend" => PrimitiveKind::Blend,
        "feColorMatrix" => PrimitiveKind::ColorMatrix,
        "feMerge" => PrimitiveKind::Merge,
        _ => return None,
    })
}

/// The names of the results of the primitives before the current one.
type Results<'a> = HashMap<&'a str, usize>;

impl<'a> SceneBuilder<'a> {
    /// The filter of a `filter` value on the element `el`.
    ///
    /// - `None`: the element is not drawn (the reference does not resolve).
    /// - `Some(None)`: the element is drawn with no filter.
    pub(super) fn resolve_filter_ref(
        &mut self,
        value: &str,
        el: ElId,
        st: &Style,
    ) -> Option<Option<Arc<Filter>>> {
        if is_filter_function_list(value) {
            // A list that is not valid: no filter.
            return Some(self.resolve_filter_functions(value, el, st, 0));
        }
        self.resolve_filter_ref_at(value, 0)
    }

    fn resolve_filter_ref_at(&mut self, value: &str, depth: usize) -> Option<Option<Arc<Filter>>> {
        let value = value.trim();
        if !is_func_iri(value) {
            self.warn_once_msg(
                "svg-filter-not-funciri",
                "svg: ignoring filter: only url(#id) references and CSS filter functions are supported",
            );
            return Some(None);
        }
        let Some(iri) = func_iri(value) else {
            self.warn_once_msg(
                "svg-filter-bad-funciri",
                "svg: element not rendered: unparseable filter url() reference",
            );
            return None;
        };
        self.resolve_filter(fragment_id(iri)?, depth).map(Some)
    }

    fn resolve_filter(&mut self, id: &str, depth: usize) -> Option<Arc<Filter>> {
        if let Some(f) = self.filter_memo.get(id) {
            return Some(f.clone());
        }
        if depth >= MAX_FILTER_CHAIN_DEPTH || self.building_filter.contains(id) {
            return None;
        }
        let Some((el_id, el)) = self.svg_element(id).filter(|(_, el)| el.local == "filter") else {
            self.warn_once_msg(
                "svg-filter-unresolved",
                "svg: element not rendered: filter reference does not resolve to a <filter>",
            );
            return None;
        };
        self.building_filter.insert(id.to_string());

        let units = if el.attr("filterUnits") == Some("userSpaceOnUse") {
            Units::UserSpaceOnUse
        } else {
            Units::ObjectBoundingBox
        };
        let primitive_units = if el.attr("primitiveUnits") == Some("objectBoundingBox") {
            Units::ObjectBoundingBox
        } else {
            Units::UserSpaceOnUse
        };
        let mut f = Filter {
            units,
            primitive_units,
            region: region(el, units == Units::UserSpaceOnUse, self.vp),
            region_invalid: false,
            primitives: Vec::new(),
            unbounded: false,
            unsupported: String::new(),
        };
        if f.region[2] <= 0.0 || f.region[3] <= 0.0 {
            f.region_invalid = true;
        } else {
            (f.primitives, f.unsupported) = self.build_filter_primitives(el_id, primitive_units);
        }
        self.building_filter.remove(id);
        let f = Arc::new(f);
        self.filter_memo.insert(id.to_string(), f.clone());
        Some(f)
    }

    fn build_filter_primitives(
        &mut self,
        filter: ElId,
        primitive_units: Units,
    ) -> (Vec<FilterPrimitive>, String) {
        let doc = self.doc;
        let ctx = &self.plain_ctx();
        let mut prims: Vec<FilterPrimitive> = Vec::new();
        let mut results: Results<'a> = HashMap::new();
        let mut unsupported = String::new();
        for &kid_id in &doc.el(filter).kids {
            let kid = doc.el(kid_id);
            if !kid.is_svg() {
                continue;
            }
            if is_unsupported_primitive(&kid.local) {
                if unsupported.is_empty() {
                    unsupported.clone_from(&kid.local);
                }
                continue;
            }
            let result_name = kid.attr("result").map(str::trim).filter(|n| !n.is_empty());

            if kid.local == "feDropShadow" {
                if prims.len() + DROP_SHADOW_CHAIN_LENGTH > MAX_FILTER_PRIMITIVES {
                    self.warn_primitive_cap();
                    break;
                }
                let input = resolve_filter_input(kid.attr("in"), &results, prims.len());
                let space = primitive_color_space(kid_id, ctx);
                let mut sub = FilterPrimitive::default();
                self.read_primitive_subregion(&mut sub, kid, primitive_units);
                if sub.subregion_invalid {
                    // One transparent result, and the name is not recorded.
                    prims.push(FilterPrimitive {
                        kind: PrimitiveKind::Offset,
                        input,
                        subregion_invalid: true,
                        ..Default::default()
                    });
                    continue;
                }
                let expanded = expand_drop_shadow(kid_id, ctx, input, space, &sub, prims.len());
                if let Some(name) = result_name {
                    results.insert(name, prims.len() + expanded.len() - 1);
                }
                prims.extend(expanded);
                continue;
            }

            let Some(kind) = primitive_kind(&kid.local) else {
                continue;
            };
            if prims.len() >= MAX_FILTER_PRIMITIVES {
                self.warn_primitive_cap();
                break;
            }
            let index = prims.len();
            let mut p = FilterPrimitive {
                kind,
                input: resolve_filter_input(kid.attr("in"), &results, index),
                space: primitive_color_space(kid_id, ctx),
                ..Default::default()
            };
            self.read_primitive_subregion(&mut p, kid, primitive_units);
            match kind {
                PrimitiveKind::Flood => p.flood_color = resolve_flood_color(kid_id, ctx),
                PrimitiveKind::Offset => {
                    p.dx = plain_number_attr(kid, "dx", 0.0);
                    p.dy = plain_number_attr(kid, "dy", 0.0);
                }
                PrimitiveKind::GaussianBlur => {
                    if let Some((x, y)) = std_deviation(kid) {
                        (p.std_dev_x, p.std_dev_y) = (x, y);
                    }
                }
                PrimitiveKind::Composite => {
                    p.input2 = resolve_filter_input(kid.attr("in2"), &results, index);
                    p.operator = match kid.attr("operator").map(str::trim) {
                        Some("in") => CompositeOperator::In,
                        Some("out") => CompositeOperator::Out,
                        Some("atop") => CompositeOperator::Atop,
                        Some("xor") => CompositeOperator::Xor,
                        Some("arithmetic") => CompositeOperator::Arithmetic,
                        _ => CompositeOperator::Over,
                    };
                    p.k = ["k1", "k2", "k3", "k4"].map(|name| plain_number_attr(kid, name, 0.0));
                }
                PrimitiveKind::Blend => {
                    p.input2 = resolve_filter_input(kid.attr("in2"), &results, index);
                    p.blend_mode = kid
                        .attr("mode")
                        .and_then(|mode| blend_mode_from_css(mode.trim()));
                }
                PrimitiveKind::ColorMatrix => p.matrix = read_color_matrix(kid),
                PrimitiveKind::Merge => {
                    p.merge_inputs = Some(
                        kid.kids
                            .iter()
                            .map(|&n| doc.el(n))
                            .filter(|n| n.is_svg() && n.local == "feMergeNode")
                            .take(MAX_FILTER_PRIMITIVES)
                            .map(|n| resolve_filter_input(n.attr("in"), &results, index))
                            .collect(),
                    );
                }
            }
            if let Some(name) = result_name {
                results.insert(name, index);
            }
            prims.push(p);
        }
        (prims, unsupported)
    }

    fn warn_primitive_cap(&mut self) {
        self.warn_once_msg(
            "svg-filter-primitive-cap",
            "svg: <filter> exceeded the primitive cap; the rest were dropped",
        );
    }

    /// Reads `x`, `y`, `width` and `height` of a primitive.
    fn read_primitive_subregion(&self, p: &mut FilterPrimitive, el: &Element, units: Units) {
        let user_space = units != Units::ObjectBoundingBox;
        let read =
            |name: &str, reference: f64| parse_filter_length(el.attr(name)?, reference, user_space);
        if let Some(n) = read("x", self.vp.w) {
            (p.x, p.has_x, p.has_subregion) = (n, true, true);
        }
        if let Some(n) = read("y", self.vp.h) {
            (p.y, p.has_y, p.has_subregion) = (n, true, true);
        }
        if let Some(n) = read("width", self.vp.w) {
            p.subregion_invalid |= n < 0.0;
            (p.w, p.has_w, p.has_subregion) = (n, true, true);
        }
        if let Some(n) = read("height", self.vp.h) {
            p.subregion_invalid |= n < 0.0;
            (p.h, p.has_h, p.has_subregion) = (n, true, true);
        }
    }

    /// The filter of a CSS filter function list. `None`: the list is not
    /// valid or has no effect.
    fn resolve_filter_functions(
        &mut self,
        value: &str,
        el: ElId,
        st: &Style,
        depth: usize,
    ) -> Option<Arc<Filter>> {
        let font_size = st.font_size_pt;
        let resolver = move |token: &str| filter_length(token, font_size);
        let Some(funcs) = omnidoc_filtereffects::parse(value, &resolver) else {
            self.warn_once_msg(
                "svg-filter-function-invalid",
                "svg: ignoring an invalid filter function list; the element was rendered unfiltered",
            );
            return None;
        };
        let mut out = Filter {
            units: Units::ObjectBoundingBox,
            primitive_units: Units::UserSpaceOnUse,
            region: [-0.1, -0.1, 1.2, 1.2],
            region_invalid: false,
            primitives: Vec::new(),
            unbounded: true,
            unsupported: String::new(),
        };
        let ctx = self.plain_ctx();
        let mut prev = FilterInput::SourceGraphic;
        for func in &funcs {
            if out.primitives.len() + DROP_SHADOW_CHAIN_LENGTH > MAX_FILTER_PRIMITIVES {
                self.warn_primitive_cap();
                break;
            }
            prev = self.lower_filter_function(func, prev, &ctx, el, &mut out, depth);
        }
        (!out.primitives.is_empty()).then(|| Arc::new(out))
    }

    /// Adds the primitives of one function. The result is the input of the
    /// next function.
    fn lower_filter_function(
        &mut self,
        func: &Function,
        input: FilterInput,
        ctx: &CascadeCtx<'a>,
        el: ElId,
        out: &mut Filter,
        depth: usize,
    ) -> FilterInput {
        let matrix = match *func {
            Function::Url(ref reference) => {
                return self.lower_filter_url(reference, input, out, depth)
            }
            // `blur(0)` changes nothing.
            Function::Blur(sd) if sd <= 0.0 => return input,
            Function::Blur(sd) => {
                return push(
                    out,
                    FilterPrimitive {
                        kind: PrimitiveKind::GaussianBlur,
                        input,
                        std_dev_x: sd,
                        std_dev_y: sd,
                        space: FilterColorSpace::Srgb,
                        ..Default::default()
                    },
                )
            }
            Function::DropShadow {
                dx,
                dy,
                std_deviation,
                ref color,
            } => {
                let shadow = drop_shadow_function_color(color, el, ctx);
                let base = out.primitives.len();
                out.primitives.extend(drop_shadow_chain(
                    input,
                    FilterColorSpace::Srgb,
                    (std_deviation, std_deviation),
                    (dx, dy),
                    shadow,
                    base,
                ));
                return FilterInput::Result(out.primitives.len() - 1);
            }
            Function::HueRotate(angle) => hue_rotate_matrix(angle),
            Function::Saturate(a) => saturate_matrix(a as f32),
            Function::Grayscale(a) => saturate_matrix((1.0 - a.min(1.0)) as f32),
            Function::Sepia(a) => sepia_matrix(a.min(1.0)),
            Function::Invert(a) => {
                let a = a.min(1.0);
                scale_offset_matrix((1.0 - 2.0 * a) as f32, a as f32)
            }
            Function::Brightness(a) => scale_offset_matrix(a as f32, 0.0),
            Function::Contrast(a) => scale_offset_matrix(a as f32, (0.5 - a / 2.0) as f32),
            Function::Opacity(a) => {
                let mut m = IDENTITY_COLOR_MATRIX;
                m[18] = a.min(1.0) as f32;
                m
            }
        };
        push(
            out,
            FilterPrimitive {
                kind: PrimitiveKind::ColorMatrix,
                input,
                space: FilterColorSpace::Srgb,
                matrix: to_f64_matrix(&matrix),
                ..Default::default()
            },
        )
    }

    /// `url(#id)` in a function list: the primitives of that filter, with
    /// their inputs moved to the end of this list.
    fn lower_filter_url(
        &mut self,
        reference: &str,
        input: FilterInput,
        out: &mut Filter,
        depth: usize,
    ) -> FilterInput {
        let Some(Some(f)) = self.resolve_filter_ref_at(reference, depth + 1) else {
            return input;
        };
        let offset = out.primitives.len();
        if f.region_invalid
            || f.primitives.is_empty()
            || offset + f.primitives.len() > MAX_FILTER_PRIMITIVES
        {
            return input;
        }
        let rebind = |fi: FilterInput| match fi {
            FilterInput::Result(i) => FilterInput::Result(i + offset),
            FilterInput::SourceGraphic => input,
            FilterInput::SourceAlpha => fi,
        };
        for p in &f.primitives {
            let mut p = p.clone();
            p.input = rebind(p.input);
            p.input2 = rebind(p.input2);
            if let Some(nodes) = &mut p.merge_inputs {
                for n in nodes {
                    *n = rebind(*n);
                }
            }
            out.primitives.push(p);
        }
        if out.unsupported.is_empty() {
            out.unsupported.clone_from(&f.unsupported);
        }
        FilterInput::Result(out.primitives.len() - 1)
    }
}

fn push(out: &mut Filter, p: FilterPrimitive) -> FilterInput {
    out.primitives.push(p);
    FilterInput::Result(out.primitives.len() - 1)
}

/// The `in` of a primitive: a keyword, a result name, or the result of the
/// primitive before (the source graphic for the first).
fn resolve_filter_input(raw: Option<&str>, results: &Results<'_>, index: usize) -> FilterInput {
    let name = raw.unwrap_or_default().trim();
    match name {
        "SourceGraphic" => return FilterInput::SourceGraphic,
        "SourceAlpha" => return FilterInput::SourceAlpha,
        _ => {}
    }
    if let Some(&i) = results.get(name).filter(|_| !name.is_empty()) {
        return FilterInput::Result(i);
    }
    match index {
        0 => FilterInput::SourceGraphic,
        _ => FilterInput::Result(index - 1),
    }
}

/// A length of a primitive subregion. In bounding box units a percentage
/// is a fraction of the box.
fn parse_filter_length(v: &str, reference: f64, user_space: bool) -> Option<f64> {
    let v = v.trim();
    if v.is_empty() {
        return None;
    }
    if let Some(number) = v.strip_suffix('%') {
        let n = parse_number(number)?;
        return Some(if user_space {
            n / 100.0 * reference
        } else {
            n / 100.0
        });
    }
    parse_length(v, reference)
}

fn plain_number_attr(el: &Element, name: &str, def: f64) -> f64 {
    el.attr(name)
        .and_then(|v| parse_number(v.trim()))
        .unwrap_or(def)
}

/// `stdDeviation`: one or two numbers that are not negative.
fn std_deviation(el: &Element) -> Option<(f64, f64)> {
    let nums = parse_number_list(el.attr("stdDeviation")?)?;
    let (x, y) = match nums[..] {
        [x] => (x, x),
        [x, y] => (x, y),
        _ => return None,
    };
    (x >= 0.0 && y >= 0.0).then_some((x, y))
}

/// `color-interpolation-filters` of a primitive, inherited from its
/// ancestors. The initial value is linearRGB.
fn primitive_color_space(id: ElId, ctx: &CascadeCtx<'_>) -> FilterColorSpace {
    let mut cur = Some(id);
    while let Some(el) = cur {
        let attr = ctx.resolve(el);
        match attr.get("color-interpolation-filters").map(str::trim) {
            Some("sRGB") => return FilterColorSpace::Srgb,
            None | Some("inherit") => cur = ctx.doc.el(el).parent,
            Some(_) => return FilterColorSpace::LinearRgb,
        }
    }
    FilterColorSpace::LinearRgb
}

/// `flood-color` with `flood-opacity`.
fn resolve_flood_color(id: ElId, ctx: &CascadeCtx<'_>) -> Rgba8 {
    let attr = ctx.resolve(id);
    let cur = attr
        .get("color")
        .and_then(|v| parse_color_value(v.trim()))
        .unwrap_or(BLACK);
    let mut c = match attr.get("flood-color").map(str::trim) {
        Some("currentColor") => cur,
        // `inherit`: the value of the parent, one level only.
        Some("inherit") => ctx
            .doc
            .el(id)
            .parent
            .and_then(|parent| {
                let parent = ctx.resolve(parent);
                parse_color_value(parent.get("flood-color")?.trim())
            })
            .unwrap_or(BLACK),
        None | Some("") => BLACK,
        Some(v) => parse_color_value(v).unwrap_or(BLACK),
    };
    let opacity = match attr.get("flood-opacity").map(str::trim) {
        Some(v) => {
            let (number, pct) = match v.strip_suffix('%') {
                Some(n) => (n, true),
                None => (v, false),
            };
            match parse_number(number) {
                Some(n) => {
                    let n = if pct { n / 100.0 } else { n };
                    n.clamp(0.0, 1.0)
                }
                None => 1.0,
            }
        }
        None => 1.0,
    };
    c.a = (f64::from(c.a) * opacity) as u8;
    c
}

fn to_f64_matrix(m: &ColorMatrix) -> [f64; 20] {
    m.map(f64::from)
}

fn read_color_matrix(el: &Element) -> [f64; 20] {
    // `values` that is absent, empty or not parseable: the default of the
    // type.
    let nums = el
        .attr("values")
        .and_then(parse_number_list)
        .filter(|n| !n.is_empty());
    let one = nums.as_deref().and_then(|n| match n {
        [v] => Some(*v),
        _ => None,
    });
    match el.attr("type").unwrap_or_default().trim() {
        "saturate" => to_f64_matrix(&saturate_matrix(one.unwrap_or(1.0) as f32)),
        "hueRotate" => to_f64_matrix(&hue_rotate_matrix(one.unwrap_or(0.0))),
        "luminanceToAlpha" => to_f64_matrix(&LUMINANCE_TO_ALPHA_MATRIX),
        _ => match nums.as_deref().map(<[f64; 20]>::try_from) {
            Some(Ok(m)) => m,
            _ => to_f64_matrix(&IDENTITY_COLOR_MATRIX),
        },
    }
}

/// The five primitives of a drop shadow: the blurred input, moved,
/// coloured, with the input above.
fn drop_shadow_chain(
    input: FilterInput,
    space: FilterColorSpace,
    std_dev: (f64, f64),
    offset: (f64, f64),
    color: Rgba8,
    base: usize,
) -> [FilterPrimitive; 5] {
    let (blur, moved, flood, composite) = (base, base + 1, base + 2, base + 3);
    [
        FilterPrimitive {
            kind: PrimitiveKind::GaussianBlur,
            input,
            space,
            std_dev_x: std_dev.0,
            std_dev_y: std_dev.1,
            ..Default::default()
        },
        FilterPrimitive {
            kind: PrimitiveKind::Offset,
            input: FilterInput::Result(blur),
            space,
            dx: offset.0,
            dy: offset.1,
            ..Default::default()
        },
        FilterPrimitive {
            kind: PrimitiveKind::Flood,
            space,
            flood_color: color,
            ..Default::default()
        },
        FilterPrimitive {
            kind: PrimitiveKind::Composite,
            input: FilterInput::Result(flood),
            input2: FilterInput::Result(moved),
            space,
            operator: CompositeOperator::In,
            ..Default::default()
        },
        FilterPrimitive {
            kind: PrimitiveKind::Merge,
            input: FilterInput::Result(composite),
            space,
            merge_inputs: Some(vec![FilterInput::Result(composite), input]),
            ..Default::default()
        },
    ]
}

/// The primitives of `feDropShadow`. The subregion applies to the last
/// one.
fn expand_drop_shadow(
    id: ElId,
    ctx: &CascadeCtx<'_>,
    input: FilterInput,
    space: FilterColorSpace,
    sub: &FilterPrimitive,
    base: usize,
) -> [FilterPrimitive; 5] {
    let el = ctx.doc.el(id);
    let std_dev = std_deviation(el).unwrap_or((2.0, 2.0));
    let offset = (
        plain_number_attr(el, "dx", 2.0),
        plain_number_attr(el, "dy", 2.0),
    );
    let mut chain = drop_shadow_chain(
        input,
        space,
        std_dev,
        offset,
        resolve_flood_color(id, ctx),
        base,
    );
    let merge = &mut chain[4];
    merge.has_subregion = sub.has_subregion;
    (merge.has_x, merge.has_y, merge.has_w, merge.has_h) =
        (sub.has_x, sub.has_y, sub.has_w, sub.has_h);
    (merge.x, merge.y, merge.w, merge.h) = (sub.x, sub.y, sub.w, sub.h);
    merge.subregion_invalid = sub.subregion_invalid;
    chain
}

/// True if a `filter` value is a CSS function list, not one `url()`.
fn is_filter_function_list(v: &str) -> bool {
    let v = v.trim();
    if v.is_empty() || v == "none" {
        return false;
    }
    if !is_func_iri(v) {
        return true;
    }
    // `url(...)` and more text after it.
    match balanced_end(v) {
        Some(end) => !v[end..].trim().is_empty(),
        None => false,
    }
}

/// The index after the `)` that closes the first `(`.
fn balanced_end(s: &str) -> Option<usize> {
    let open = s.find('(')?;
    let mut depth = 0;
    for (i, c) in s.bytes().enumerate().skip(open) {
        match c {
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i + 1);
                }
            }
            _ => {}
        }
    }
    None
}

/// The colour of `drop-shadow()`: the colour of the function, or the
/// `color` of the element.
fn drop_shadow_function_color(raw: &str, el: ElId, ctx: &CascadeCtx<'_>) -> Rgba8 {
    let cur = ctx
        .resolve(el)
        .get("color")
        .and_then(|v| parse_color_value(v.trim()))
        .unwrap_or(BLACK);
    let raw = raw.trim();
    if raw.is_empty() || omnidoc_gostd::equal_fold(raw, "currentcolor") {
        return cur;
    }
    parse_color_value(raw).unwrap_or(cur)
}

/// A matrix that multiplies each colour channel by `f` and adds `c`.
fn scale_offset_matrix(f: f32, c: f32) -> ColorMatrix {
    [
        f, 0.0, 0.0, 0.0, c, //
        0.0, f, 0.0, 0.0, c, //
        0.0, 0.0, f, 0.0, c, //
        0.0, 0.0, 0.0, 1.0, 0.0,
    ]
}

fn sepia_matrix(a: f64) -> ColorMatrix {
    const FULL: [f64; 9] = [
        0.393, 0.769, 0.189, 0.349, 0.686, 0.168, 0.272, 0.534, 0.131,
    ];
    const IDENTITY: [f64; 9] = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];
    let c: [f32; 9] = std::array::from_fn(|i| (IDENTITY[i] + a * (FULL[i] - IDENTITY[i])) as f32);
    [
        c[0], c[1], c[2], 0.0, 0.0, //
        c[3], c[4], c[5], 0.0, 0.0, //
        c[6], c[7], c[8], 0.0, 0.0, //
        0.0, 0.0, 0.0, 1.0, 0.0,
    ]
}

/// A length in a filter function: no percentage; `em` and `ex` are
/// relative to the font size of the element.
fn filter_length(token: &str, font_size_pt: f64) -> Option<f64> {
    let token = token.trim();
    if token.is_empty() || token.ends_with('%') {
        return None;
    }
    let lower = omnidoc_gostd::to_lower(token);
    if let Some(number) = lower.strip_suffix("em") {
        return Some(parse_number(number)? * font_size_pt);
    }
    if let Some(number) = lower.strip_suffix("ex") {
        return Some(parse_number(number)? * font_size_pt / 2.0);
    }
    parse_length(token, 0.0)
}
