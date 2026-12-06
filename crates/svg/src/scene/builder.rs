//! The walk of the element tree that makes the scene.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use omnidoc_render::{Matrix, Path};

use super::paint::Servers;
use super::{ClipPath, Filter, GradientPaint, Group, Marker, Mask, Node, PatternPaint, Shape};
use crate::cascade::{CascadeCtx, Resolved};
use crate::doc::{Document, ElId, Element};
use crate::geom::{parse_length, parse_number, parse_transform};
use crate::index::DocIndex;
use crate::shapes::shape_path;
use crate::style::Style;

/// The size of the viewport, for a percentage in user space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Viewport {
    pub w: f64,
    pub h: f64,
}

impl Viewport {
    /// The reference of a percentage that is not along one axis (SVG 2,
    /// "Units").
    pub(super) fn diag(self) -> f64 {
        libm::sqrt(self.w * self.w + self.h * self.h) / std::f64::consts::SQRT_2
    }
}

/// The viewport of content in `objectBoundingBox` units: a percentage there
/// is of the bounding box, which is 1 by 1 in those units.
pub(super) const BBOX_VIEWPORT: Viewport = Viewport { w: 1.0, h: 1.0 };

/// The key of a memo of referenced content (a clip path, a mask, a marker,
/// a filter): its id and the viewport of the place where it is used. A
/// percentage in user space is of that viewport, so one id used in two
/// viewports (the root and a `symbol` instance, for example) gives two
/// different results.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) struct MemoKey {
    id: String,
    vp: [u64; 2],
}

pub(super) struct SceneBuilder<'a> {
    pub doc: &'a Document,
    pub idx: &'a DocIndex,
    warned: HashSet<String>,
    pub servers: Servers<'a>,
    pub vp: Viewport,

    pub clip_memo: HashMap<MemoKey, Arc<ClipPath>>,
    pub building_clip: HashSet<String>,
    pub mask_memo: HashMap<MemoKey, Arc<Mask>>,
    pub building_mask: HashSet<String>,
    pub filter_memo: HashMap<MemoKey, Arc<Filter>>,
    pub building_filter: HashSet<String>,
    pub building_pattern: HashSet<String>,
    /// The open `use` elements of a clip path, by id and by target id.
    pub building_use: HashSet<String>,
    /// For each element: a `use` on a circular reference.
    pub cyclic_uses: Vec<bool>,
    pub use_depth: usize,
    /// The number of `use` instances in the document: a limit against a
    /// document that multiplies its content.
    pub use_nodes: usize,
    pub marker_memo: HashMap<MemoKey, Arc<Marker>>,
    pub building_marker: HashSet<String>,
    pub marker_depth: usize,
    /// The ids of the open markers whose reference was cut (a marker in its
    /// own content) in the marker that is being built.
    pub marker_cuts: HashSet<String>,
    /// The number of markers built: a limit (see `MAX_MARKER_BUILDS`).
    pub marker_builds: usize,
}

/// What `build_node` does with an element by its name.
fn is_shape(local: &str) -> bool {
    matches!(
        local,
        "rect" | "circle" | "ellipse" | "line" | "polyline" | "polygon" | "path"
    )
}

/// Elements that draw nothing where they are.
fn is_skipped(local: &str) -> bool {
    matches!(
        local,
        "defs"
            | "style"
            | "title"
            | "desc"
            | "metadata"
            | "linearGradient"
            | "radialGradient"
            | "pattern"
            | "stop"
            | "clipPath"
            | "mask"
            | "symbol"
            | "marker"
            | "filter"
    )
}

/// Elements that are not supported: skipped with their content, with a
/// warning.
fn is_unsupported(local: &str) -> bool {
    matches!(
        local,
        "tref"
            | "image"
            | "switch"
            | "foreignObject"
            | "svg"
            | "animate"
            | "animateTransform"
            | "animateMotion"
            | "animateColor"
            | "set"
    )
}

impl<'a> SceneBuilder<'a> {
    pub(super) fn new(
        doc: &'a Document,
        idx: &'a DocIndex,
        warned: HashSet<String>,
        vp: (f64, f64),
    ) -> SceneBuilder<'a> {
        SceneBuilder {
            doc,
            idx,
            warned,
            servers: Servers::new(doc, idx),
            vp: Viewport { w: vp.0, h: vp.1 },
            clip_memo: HashMap::new(),
            building_clip: HashSet::new(),
            mask_memo: HashMap::new(),
            building_mask: HashSet::new(),
            filter_memo: HashMap::new(),
            building_filter: HashSet::new(),
            building_pattern: HashSet::new(),
            building_use: HashSet::new(),
            cyclic_uses: super::usage::cyclic_uses(doc, idx),
            use_depth: 0,
            use_nodes: 0,
            marker_memo: HashMap::new(),
            building_marker: HashSet::new(),
            marker_depth: 0,
            marker_cuts: HashSet::new(),
            marker_builds: 0,
        }
    }

    /// A cascade with the sheets of the document and no host: for content
    /// that is referenced (clip paths, masks, markers, patterns, filters).
    pub(super) fn plain_ctx(&self) -> CascadeCtx<'a> {
        CascadeCtx {
            doc: self.doc,
            idx: Some(self.idx),
            host: None,
        }
    }

    /// The memo key of the content with this id, used in the current
    /// viewport.
    pub(super) fn memo_key(&self, id: &str) -> MemoKey {
        MemoKey {
            id: id.to_string(),
            vp: [self.vp.w.to_bits(), self.vp.h.to_bits()],
        }
    }

    pub(super) fn el(&self, id: ElId) -> &'a Element {
        self.doc.el(id)
    }

    /// The SVG element with this id.
    pub(super) fn svg_element(&self, id: &str) -> Option<(ElId, &'a Element)> {
        let el_id = *self.idx.ids.get(id)?;
        let el = self.doc.el(el_id);
        el.is_svg().then_some((el_id, el))
    }

    pub(super) fn build_group(&mut self, id: ElId, parent: &Style, ctx: &CascadeCtx<'a>) -> Group {
        let kids = &self.el(id).kids;
        self.build_kids_group(kids, parent, ctx)
    }

    pub(super) fn build_kids_group(
        &mut self,
        kids: &[ElId],
        parent: &Style,
        ctx: &CascadeCtx<'a>,
    ) -> Group {
        Group {
            kids: kids
                .iter()
                .filter_map(|&kid| self.build_node(kid, parent, ctx))
                .collect(),
            ..Default::default()
        }
    }

    pub(super) fn build_node(
        &mut self,
        id: ElId,
        parent: &Style,
        ctx: &CascadeCtx<'a>,
    ) -> Option<Node> {
        let el = self.el(id);
        if !el.is_svg() {
            return None;
        }
        let st = parent.apply(id, ctx);
        if !st.display {
            return None;
        }
        match el.local.as_str() {
            "g" => self.build_group_element(id, &st, ctx).map(Node::Group),
            "text" => self.build_text(id, st, ctx).map(Node::Text),
            // Text content outside a `text` element draws nothing.
            "tspan" | "textPath" => None,
            "use" => self.build_use(id, &st, ctx).map(Node::Group),
            local if is_shape(local) => self.build_shape(id, st).map(Node::Shape),
            local if is_skipped(local) => None,
            local if is_unsupported(local) => {
                self.warn_once(local);
                None
            }
            // An element that is not known: its children are drawn.
            local => {
                self.warn_once(local);
                Some(Node::Group(self.build_group(id, &st, ctx)))
            }
        }
    }

    fn build_group_element(&mut self, id: ElId, st: &Style, ctx: &CascadeCtx<'a>) -> Option<Group> {
        let mut g = self.build_group(id, st, ctx);
        g.m = self.element_transform(id);
        g.opacity = st.opacity;
        if !st.clip_path_ref.is_empty() {
            g.clip_path = self.resolve_clip_path_ref(&st.clip_path_ref);
        }
        if !st.mask_ref.is_empty() {
            g.mask = self.resolve_mask_ref(&st.mask_ref);
        }
        if !st.filter_ref.is_empty() {
            // A filter reference that does not resolve: the element is not
            // drawn.
            g.filter = self.resolve_filter_ref(&st.filter_ref, id, st)?;
        }
        Some(g)
    }

    fn build_shape(&mut self, id: ElId, st: Style) -> Option<Box<Shape>> {
        if !st.visible {
            return None;
        }
        let el = self.el(id);
        let path = self.shape_path(id)?;
        let mut s = Box::new(Shape {
            m: self.element_transform(id),
            path,
            style: st.in_viewport(self.vp.diag()),
            fill_gradient: None,
            stroke_gradient: None,
            fill_pattern: None,
            stroke_pattern: None,
            clip_path: None,
            mask: None,
            filter: None,
            marker_start: None,
            marker_mid: None,
            marker_end: None,
        });
        if let Some(server) = fragment_id(&s.style.fill_server) {
            (s.fill_gradient, s.fill_pattern) = self.resolve_paint(server, &s.path);
        }
        if let Some(server) = fragment_id(&s.style.stroke_server) {
            (s.stroke_gradient, s.stroke_pattern) = self.resolve_paint(server, &s.path);
        }
        if !s.style.clip_path_ref.is_empty() {
            s.clip_path = self.resolve_clip_path_ref(&s.style.clip_path_ref);
        }
        if !s.style.mask_ref.is_empty() {
            s.mask = self.resolve_mask_ref(&s.style.mask_ref);
        }
        if !s.style.filter_ref.is_empty() {
            s.filter = self.resolve_filter_ref(&s.style.filter_ref, id, &s.style)?;
        }
        if matches!(el.local.as_str(), "path" | "line" | "polyline" | "polygon") {
            if !s.style.marker_start_ref.is_empty() {
                s.marker_start = self.resolve_marker_ref(&s.style.marker_start_ref);
            }
            if !s.style.marker_mid_ref.is_empty() {
                s.marker_mid = self.resolve_marker_ref(&s.style.marker_mid_ref);
            }
            if !s.style.marker_end_ref.is_empty() {
                s.marker_end = self.resolve_marker_ref(&s.style.marker_end_ref);
            }
        }
        Some(s)
    }

    /// The outline of a shape element.
    pub(super) fn shape_path(&self, id: ElId) -> Option<Path> {
        let el = self.el(id);
        shape_path(&el.local, &|name| el.attr(name), (self.vp.w, self.vp.h))
    }

    /// The gradient or the pattern with this id, for a shape with this
    /// outline.
    pub(super) fn resolve_paint(
        &mut self,
        id: &str,
        path: &Path,
    ) -> (Option<Arc<GradientPaint>>, Option<Arc<PatternPaint>>) {
        let Some(server) = self.servers.resolve(id) else {
            return (None, None);
        };
        if server.is_pattern() {
            return (None, self.resolve_pattern(id, &server, path).map(Arc::new));
        }
        let gradient = super::paint::resolve_gradient(id, &server, path, self.vp);
        (gradient.map(Arc::new), None)
    }

    /// The `transform` of an element; the identity if it does not parse.
    pub(super) fn element_transform(&self, id: ElId) -> Matrix {
        let el = self.el(id);
        let Some(s) = el.attr("transform").filter(|s| !s.is_empty()) else {
            return Matrix::IDENTITY;
        };
        parse_transform(s).unwrap_or_else(|| {
            tracing::warn!(
                "svg: ignoring transform={s:?} on <{}>: unparseable",
                el.local
            );
            Matrix::IDENTITY
        })
    }

    pub(super) fn warn_once(&mut self, name: &str) {
        self.warn_once_msg(name, &format!("svg: <{name}> not yet supported (skipped)"));
    }

    /// Logs a message the first time that its key occurs.
    pub(super) fn warn_once_msg(&mut self, key: &str, msg: &str) {
        if self.warned.insert(key.to_string()) {
            crate::warn(msg);
        }
    }

    /// The style that an element inherits where it is in the document: for
    /// an element that is referenced, not drawn in place.
    pub(super) fn inherited_style_for(&self, id: ElId, ctx: &CascadeCtx<'a>) -> Style {
        let mut chain = Vec::new();
        let mut cur = self.el(id).parent;
        while let Some(a) = cur {
            chain.push(a);
            cur = self.el(a).parent;
        }
        chain
            .iter()
            .rev()
            .fold(Style::default(), |s, &a| s.apply(a, ctx))
    }
}

/// The `opacity` of an element, with no inheritance: for the root and for
/// a `symbol`.
pub(super) fn element_opacity(id: ElId, ctx: &CascadeCtx<'_>) -> f64 {
    let attr = ctx.resolve(id);
    opacity_value(&attr, "opacity").unwrap_or(1.0)
}

/// A number or a percentage, limited to 0..1. `None` if the property is
/// absent, is `inherit`, or does not parse.
pub(super) fn opacity_value(attr: &Resolved, name: &str) -> Option<f64> {
    let mut v = 1.0;
    crate::style::apply_opacity(name, &mut v, attr).then_some(v)
}

/// The id of a same-document reference `#id`.
pub(super) fn fragment_id(href: &str) -> Option<&str> {
    (href.len() >= 2 && href.starts_with('#')).then(|| &href[1..])
}

/// True if the value starts with `url(`, with no regard to case.
pub(super) fn is_func_iri(value: &str) -> bool {
    value
        .trim()
        .get(..4)
        .is_some_and(|p| p.eq_ignore_ascii_case("url("))
}

/// The text in `url(...)`, with no quotes, of a value that starts with
/// `url(`. `None` if there is no `)`.
pub(super) fn func_iri(value: &str) -> Option<&str> {
    crate::style::parse_paint_server_ref(value).map(|(id, _)| id)
}

/// A coordinate of a gradient, a pattern, a mask or a filter region. In
/// user space the value is a length, and a percentage is relative to
/// `reference`. In the bounding box space the value is a number or a
/// percentage of the box. A value that is absent, empty or not parseable
/// gives `def`.
pub(super) fn gradient_coord(val: Option<&str>, def: f64, user_space: bool, reference: f64) -> f64 {
    let Some(val) = val.map(str::trim).filter(|v| !v.is_empty()) else {
        return def;
    };
    if user_space {
        return parse_length(val, reference).unwrap_or(def);
    }
    match val.strip_suffix('%') {
        Some(number) => parse_number(number).map_or(def, |v| v / 100.0),
        None => parse_number(val).unwrap_or(def),
    }
}
