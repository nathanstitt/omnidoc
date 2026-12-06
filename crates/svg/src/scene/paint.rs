//! Paint servers: gradients and patterns.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use omnidoc_css::parse_color_value;
use omnidoc_raster::Shading;
use omnidoc_render::{Matrix, Path, Rgba8, ShadingStop, SpreadMode};

use super::builder::{fragment_id, gradient_coord, SceneBuilder, Viewport, BBOX_VIEWPORT};
use super::{GradientPaint, PatternPaint};
use crate::cascade::CascadeCtx;
use crate::doc::{Document, ElId};
use crate::geom::{parse_number, parse_transform, ViewBox};
use crate::index::DocIndex;
use crate::style::Style;

/// The largest number of `href` links that a chain can have.
const MAX_HREF_CHAIN_DEPTH: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ServerKind {
    Linear,
    Radial,
    Pattern,
}

impl ServerKind {
    fn of(local: &str) -> Option<ServerKind> {
        match local {
            "linearGradient" => Some(ServerKind::Linear),
            "radialGradient" => Some(ServerKind::Radial),
            "pattern" => Some(ServerKind::Pattern),
            _ => None,
        }
    }
}

/// A paint server with the attributes, the stops and the content that it
/// gets through its `href` chain.
#[derive(Debug)]
pub(super) struct ResolvedServer<'a> {
    kind: ServerKind,
    attrs: HashMap<&'a str, &'a str>,
    stops: Option<Arc<StopRamp>>,
    /// The content of a pattern tile.
    kids: Vec<ElId>,
}

impl<'a> ResolvedServer<'a> {
    pub(super) fn is_pattern(&self) -> bool {
        self.kind == ServerKind::Pattern
    }

    fn attr(&self, name: &str) -> Option<&'a str> {
        self.attrs.get(name).copied()
    }
}

/// Resolves paint servers by id, one time for each id.
pub(super) struct Servers<'a> {
    doc: &'a Document,
    idx: &'a DocIndex,
    memo: HashMap<String, Option<Arc<ResolvedServer<'a>>>>,
}

impl<'a> Servers<'a> {
    pub(super) fn new(doc: &'a Document, idx: &'a DocIndex) -> Servers<'a> {
        Servers {
            doc,
            idx,
            memo: HashMap::new(),
        }
    }

    pub(super) fn resolve(&mut self, id: &str) -> Option<Arc<ResolvedServer<'a>>> {
        if let Some(known) = self.memo.get(id) {
            return known.clone();
        }
        let server = self.build(id).map(Arc::new);
        self.memo.insert(id.to_string(), server.clone());
        server
    }

    fn build(&self, id: &str) -> Option<ResolvedServer<'a>> {
        let doc = self.doc;
        let start = *self.idx.ids.get(id)?;
        let kind = Some(doc.el(start))
            .filter(|el| el.is_svg())
            .and_then(|el| ServerKind::of(&el.local))?;
        let mut ps = ResolvedServer {
            kind,
            attrs: HashMap::new(),
            stops: None,
            kids: Vec::new(),
        };
        // The stops have the cascade of the document, as other content
        // that is referenced: the sheets of the document, no host.
        let ctx = CascadeCtx {
            doc,
            idx: Some(self.idx),
            host: None,
        };
        follow_href_chain(doc, self.idx, start, |link| {
            let el = doc.el(link);
            if !el.is_svg() || ServerKind::of(&el.local).is_none() {
                return false;
            }
            // An attribute of a nearer link wins.
            for (k, v) in &el.attrs {
                if k != "href" {
                    ps.attrs.entry(k).or_insert(v);
                }
            }
            if ps.stops.is_none() {
                ps.stops = parse_stops(link, &ctx).map(Arc::new);
            }
            if ps.kids.is_empty() && kind == ServerKind::Pattern {
                ps.kids = el
                    .kids
                    .iter()
                    .copied()
                    .filter(|&k| doc.el(k).is_svg())
                    .collect();
            }
            true
        });
        Some(ps)
    }
}

/// Visits an element and the elements that its `href` chain names, until
/// `visit` gives false, the chain ends, or an element occurs again.
fn follow_href_chain(
    doc: &Document,
    idx: &DocIndex,
    start: ElId,
    mut visit: impl FnMut(ElId) -> bool,
) {
    let mut visited = HashSet::new();
    let mut cur = Some(start);
    for _ in 0..MAX_HREF_CHAIN_DEPTH {
        let Some(el) = cur.filter(|el| visited.insert(*el)) else {
            return;
        };
        if !visit(el) {
            return;
        }
        let Some(id) = doc.el(el).attr("href").and_then(fragment_id) else {
            return;
        };
        cur = idx.ids.get(id).copied();
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Stop {
    offset: f64,
    color: Rgba8,
}

/// The colour stops of a gradient.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct StopRamp {
    stops: Vec<Stop>,
}

fn channel(c: u8) -> f64 {
    f64::from(c) / 255.0
}

fn rgba_floats(c: Rgba8) -> Vec<f64> {
    vec![channel(c.r), channel(c.g), channel(c.b), channel(c.a)]
}

fn lerp(a: f64, b: f64, f: f64) -> f64 {
    a + f * (b - a)
}

impl StopRamp {
    /// The colour at `t`, as four components in 0..1.
    pub(super) fn eval(&self, t: f64) -> Vec<f64> {
        let (Some(first), Some(last)) = (self.stops.first(), self.stops.last()) else {
            return vec![0.0; 4];
        };
        if self.stops.len() == 1 || t < first.offset {
            return rgba_floats(first.color);
        }
        if t > last.offset {
            return rgba_floats(last.color);
        }
        for pair in self.stops.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            if t > b.offset {
                continue;
            }
            let span = b.offset - a.offset;
            if span <= 0.0 {
                return rgba_floats(b.color);
            }
            let frac = (t - a.offset) / span;
            return vec![
                lerp(channel(a.color.r), channel(b.color.r), frac),
                lerp(channel(a.color.g), channel(b.color.g), frac),
                lerp(channel(a.color.b), channel(b.color.b), frac),
                lerp(channel(a.color.a), channel(b.color.a), frac),
            ];
        }
        rgba_floats(last.color)
    }

    fn shading_stops(&self) -> Vec<ShadingStop> {
        self.stops
            .iter()
            .map(|s| ShadingStop {
                offset: s.offset,
                color: s.color,
            })
            .collect()
    }
}

/// The stops of a gradient element; `None` if it has no `stop` child.
fn parse_stops(el: ElId, ctx: &CascadeCtx<'_>) -> Option<StopRamp> {
    let doc = ctx.doc;
    let mut stops = Vec::new();
    let mut prev = 0.0;
    for &kid in &doc.el(el).kids {
        let k = doc.el(kid);
        if !k.is_svg() || k.local != "stop" {
            continue;
        }
        // The offsets do not decrease: a smaller one becomes the one
        // before it.
        let offset = parse_stop_offset(k.attr("offset")).max(prev);
        prev = offset;
        stops.push(Stop {
            offset,
            color: resolve_stop_color(kid, ctx),
        });
    }
    (!stops.is_empty()).then_some(StopRamp { stops })
}

/// A number or a percentage with a number before `%`, limited to 0..1.
/// `None` if it does not parse.
fn fraction(val: &str) -> Option<f64> {
    let val = val.trim();
    let (number, pct) = match val.strip_suffix('%') {
        Some(n) => (n, true),
        None => (val, false),
    };
    let v = parse_number(number)?;
    let v = if pct { v / 100.0 } else { v };
    Some(v.clamp(0.0, 1.0))
}

fn parse_stop_offset(val: Option<&str>) -> f64 {
    val.and_then(fraction).unwrap_or(0.0)
}

const BLACK: Rgba8 = Rgba8::new(0, 0, 0, 255);

/// The cascaded value of a property that is not inherited; `inherit` takes
/// the value of the parent. `None` for the initial value.
fn not_inherited(id: ElId, ctx: &CascadeCtx<'_>, name: &str) -> Option<String> {
    let mut cur = Some(id);
    while let Some(el) = cur {
        let resolved = ctx.resolve(el);
        let v = resolved.get(name)?.trim();
        if !v.eq_ignore_ascii_case("inherit") {
            return Some(v.to_string());
        }
        cur = ctx.doc.el(el).parent;
    }
    None
}

/// The computed `color` of an element: `color` is inherited, so it is the
/// nearest colour of the element and its ancestors that parses, else black.
fn inherited_color(id: ElId, ctx: &CascadeCtx<'_>) -> Rgba8 {
    let mut cur = Some(id);
    while let Some(el) = cur {
        let resolved = ctx.resolve(el);
        if let Some(c) = resolved.get("color").and_then(parse_color_value) {
            return c;
        }
        cur = ctx.doc.el(el).parent;
    }
    BLACK
}

/// The colour of a `stop`. `stop-color` and `stop-opacity` are properties
/// that are not inherited (SVG 2 §14.3); `currentColor` is the `color` of
/// the stop, which is inherited.
fn resolve_stop_color(el: ElId, ctx: &CascadeCtx<'_>) -> Rgba8 {
    let mut c = match not_inherited(el, ctx, "stop-color") {
        Some(v) if v.eq_ignore_ascii_case("currentColor") => inherited_color(el, ctx),
        Some(v) => parse_color_value(&v).unwrap_or(BLACK),
        None => BLACK,
    };
    let opacity = not_inherited(el, ctx, "stop-opacity")
        .and_then(|v| fraction(&v))
        .unwrap_or(1.0);
    // `stop-opacity` multiplies the alpha of the colour, as `fill-opacity`
    // does (`compose_alpha`).
    c.a = (f64::from(c.a) * opacity).round() as u8;
    c
}

/// The gradient with this id for a shape with this outline. `None` if the
/// gradient has no stops, or if it is in bounding box units and the box
/// has no area.
pub(super) fn resolve_gradient(
    id: &str,
    ps: &ResolvedServer<'_>,
    path: &Path,
    vp: Viewport,
) -> Option<GradientPaint> {
    let stops = ps.stops.clone()?;
    let user_space = ps.attr("gradientUnits") == Some("userSpaceOnUse");
    let mut bbox_m = Matrix::IDENTITY;
    if !user_space {
        let b = path.bounds()?;
        let (w, h) = (b.max_x - b.min_x, b.max_y - b.min_y);
        if w == 0.0 || h == 0.0 {
            return None;
        }
        bbox_m = Matrix::scale(w, h).then(Matrix::translate(b.min_x, b.min_y));
    }
    let mut grad_m = Matrix::IDENTITY;
    if let Some(s) = ps.attr("gradientTransform") {
        match parse_transform(s) {
            Some(m) => grad_m = m,
            None => crate::warn(&format!(
                "svg: ignoring gradientTransform={s:?} on paint server {id:?}: unparseable"
            )),
        }
    }
    let spread = match ps.attr("spreadMethod") {
        Some("reflect") => SpreadMode::Reflect,
        Some("repeat") => SpreadMode::Repeat,
        _ => SpreadMode::Pad,
    };
    let shading_stops = stops.shading_stops();
    let ramp: omnidoc_raster::RampFn = Arc::new(move |t| stops.eval(t));
    let coord = |name: &str, def: f64, reference: f64| {
        gradient_coord(ps.attr(name), def, user_space, reference)
    };
    // The defaults: 0 % to 100 % along x; a circle at 50 % with the radius
    // 50 %. In user space a percentage is relative to the viewport.
    let (w, h, d) = if user_space {
        (vp.w, vp.h, vp.diag())
    } else {
        (1.0, 1.0, 1.0)
    };
    let shading = match ps.kind {
        ServerKind::Linear => {
            let coords = [
                coord("x1", 0.0, w),
                coord("y1", 0.0, h),
                coord("x2", w, w),
                coord("y2", 0.0, h),
            ];
            Shading::new_axial(coords, ramp, shading_stops, spread)
        }
        ServerKind::Radial => {
            let cx = coord("cx", w / 2.0, w);
            let cy = coord("cy", h / 2.0, h);
            let r = coord("r", d / 2.0, d);
            let fx = ps.attr("fx").map_or(cx, |_| coord("fx", cx, w));
            let fy = ps.attr("fy").map_or(cy, |_| coord("fy", cy, h));
            Shading::new_radial([fx, fy, 0.0, cx, cy, r], ramp, shading_stops, spread)
        }
        ServerKind::Pattern => return None,
    };
    Some(GradientPaint {
        shader: Arc::new(shading),
        m: grad_m.then(bbox_m),
    })
}

impl<'a> SceneBuilder<'a> {
    /// The pattern with this id for a shape with this outline. `None` if
    /// the tile has no content or no area, or if the tile uses its own
    /// pattern.
    pub(super) fn resolve_pattern(
        &mut self,
        id: &str,
        ps: &ResolvedServer<'a>,
        path: &Path,
    ) -> Option<PatternPaint> {
        // SVG 2 §8.6: a viewBox width or height of 0 disables rendering.
        if ps.kids.is_empty() || ps.attr("viewBox").is_some_and(ViewBox::disables_rendering) {
            return None;
        }
        if self.building_pattern.contains(id) {
            self.warn_once_msg(
                &format!("pattern-cycle:{id}"),
                "svg: <pattern> tile references itself; treating the reference as unpainted",
            );
            return None;
        }
        let units_user = ps.attr("patternUnits") == Some("userSpaceOnUse");
        let content_units_bbox = ps.attr("patternContentUnits") == Some("objectBoundingBox");

        let bounds = path.bounds();
        let (min_x, min_y, bbox_w, bbox_h) = bounds.map_or((0.0, 0.0, 0.0, 0.0), |b| {
            (b.min_x, b.min_y, b.max_x - b.min_x, b.max_y - b.min_y)
        });
        let needs_bbox = !units_user || content_units_bbox;
        if needs_bbox && (bounds.is_none() || bbox_w == 0.0 || bbox_h == 0.0) {
            return None;
        }

        let vp = self.vp;
        let coord =
            |name: &str, reference: f64| gradient_coord(ps.attr(name), 0.0, units_user, reference);
        let (mut x, mut y) = (coord("x", vp.w), coord("y", vp.h));
        let (mut w, mut h) = (coord("width", vp.w), coord("height", vp.h));
        if !units_user {
            x = min_x + x * bbox_w;
            y = min_y + y * bbox_h;
            w *= bbox_w;
            h *= bbox_h;
        }
        if w <= 0.0 || h <= 0.0 {
            return None;
        }

        let mut pat_m = Matrix::IDENTITY;
        if let Some(s) = ps.attr("patternTransform") {
            match parse_transform(s) {
                Some(m) => pat_m = m,
                None => crate::warn(&format!(
                    "svg: ignoring patternTransform={s:?} on pattern {id:?}: unparseable"
                )),
            }
        }

        // A viewBox replaces `patternContentUnits`, and is the viewport of
        // the content: a percentage there is of the viewBox (SVG 2,
        // "Units"). `x`, `y`, `width` and `height` above are in the user
        // space of the element that uses the pattern, so a percentage there
        // is of the viewport of that element.
        let mut content_m = Matrix::IDENTITY;
        let saved_vp = self.vp;
        let view_box = ps.attr("viewBox").and_then(|vb_attr| {
            let vb = ViewBox::parse(vb_attr);
            if vb.is_none() {
                crate::warn(&format!(
                    "svg: ignoring viewBox={vb_attr:?} on pattern {id:?}: unparseable or negative extent"
                ));
            }
            vb
        });
        if let Some(vb) = view_box {
            let par = ps.attr("preserveAspectRatio").unwrap_or_default();
            content_m = vb.matrix(w, h, par);
            self.vp = Viewport { w: vb.w, h: vb.h };
        } else if content_units_bbox {
            content_m = Matrix::scale(bbox_w, bbox_h);
            self.vp = BBOX_VIEWPORT;
        }

        self.building_pattern.insert(id.to_string());
        let ctx = self.plain_ctx();
        let tile = self.build_kids_group(&ps.kids, &Style::default(), &ctx);
        self.building_pattern.remove(id);
        self.vp = saved_vp;
        if tile.kids.is_empty() {
            return None;
        }
        Some(PatternPaint {
            tile,
            m: pat_m,
            x,
            y,
            cell_w: w,
            cell_h: h,
            content_m,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The stop colours of the gradient `g`.
    fn stop_colors(body: &str) -> Vec<Rgba8> {
        let src = format!(r#"<svg xmlns="http://www.w3.org/2000/svg">{body}</svg>"#);
        let doc = Document::parse(src.as_bytes()).unwrap();
        let idx = DocIndex::build(&doc, &mut |_, _| {});
        let mut servers = Servers::new(&doc, &idx);
        let ps = servers.resolve("g").unwrap();
        let stops = ps.stops.as_ref().unwrap();
        stops.stops.iter().map(|s| s.color).collect()
    }

    const RED: Rgba8 = Rgba8::new(255, 0, 0, 255);
    const LIME: Rgba8 = Rgba8::new(0, 255, 0, 255);
    const BLUE: Rgba8 = Rgba8::new(0, 0, 255, 255);

    // Rule `svg-stop-style`: `stop-color` and `stop-opacity` are properties
    // (SVG 2 §14.3), so the `style` attribute and the stylesheets apply to a
    // `stop`, and `currentColor` uses the inherited `color`.
    #[test]
    fn stop_properties_use_the_cascade() {
        let got = stop_colors(
            r#"<linearGradient id="g"><stop style="stop-color: red"/><stop stop-color="red" style="stop-color: lime"/></linearGradient>"#,
        );
        assert_eq!(got, [RED, LIME]);

        let got = stop_colors(
            r#"<style>stop { stop-color: blue } .h { stop-opacity: 0 }</style><linearGradient id="g"><stop/><stop class="h" stop-color="lime"/></linearGradient>"#,
        );
        // A rule wins over a presentation attribute.
        assert_eq!(got, [BLUE, Rgba8::new(0, 0, 255, 0)]);

        let got = stop_colors(
            r#"<g color="red"><linearGradient id="g" stop-color="lime" stop-opacity="0"><stop stop-color="currentColor"/><stop stop-color="inherit"/><stop stop-color="blue" stop-opacity="inherit"/></linearGradient></g>"#,
        );
        assert_eq!(got, [RED, LIME, Rgba8::new(0, 0, 255, 0)]);
    }

    // Rule `svg-stop-opacity-multiply`: `stop-opacity` multiplies the alpha
    // of `stop-color` (SVG 2 §14.3, CSS Color 4 §4.2).
    #[test]
    fn stop_opacity_multiplies_the_alpha() {
        let got = stop_colors(
            r##"<linearGradient id="g"><stop stop-color="#ff000080" stop-opacity="0.5"/><stop stop-color="rgba(0,0,255,0.5)"/><stop stop-color="transparent" stop-opacity="1"/></linearGradient>"##,
        );
        assert_eq!(
            got,
            [
                Rgba8::new(255, 0, 0, 64),
                Rgba8::new(0, 0, 255, 128),
                Rgba8::new(0, 0, 0, 0)
            ]
        );
    }
}
