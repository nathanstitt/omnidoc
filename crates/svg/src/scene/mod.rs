//! The scene of an SVG document: groups, shapes and text with resolved
//! styles, paint servers, clip paths, masks, markers and filters.
//!
//! A clip path, a mask, a marker and a filter are built one time for each
//! id and viewport, and shared (`Arc`).

mod builder;
mod clip;
mod filter;
mod marker;
mod mask;
mod paint;
mod text;
mod usage;

use std::sync::Arc;

use omnidoc_render::{BlendMode, FillRule, Matrix, Path, Rgba8, Shader};

use crate::cascade::{CascadeCtx, HostContext};
use crate::doc::{Document, Error};
use crate::geom::{parse_length, ViewBox};
use crate::index::{DocIndex, ImportSheets};
use crate::style::Style;

/// The size of the viewport if the root has no size and no viewBox (CSS
/// replaced elements).
const DEFAULT_WIDTH: f64 = 300.0;
const DEFAULT_HEIGHT: f64 = 150.0;

/// A node of the scene.
#[derive(Debug, Clone)]
pub enum Node {
    Group(Group),
    Shape(Box<Shape>),
    Text(Box<Text>),
}

#[derive(Debug, Clone)]
pub struct Group {
    /// The local transform of the children.
    pub m: Matrix,
    /// 1: no transparency group is necessary.
    pub opacity: f64,
    pub kids: Vec<Node>,
    pub clip_path: Option<Arc<ClipPath>>,
    pub mask: Option<Arc<Mask>>,
    pub filter: Option<Arc<Filter>>,
    /// The viewport of a `symbol` instance, in the space after `m`.
    pub viewport_clip: Option<Path>,
}

impl Default for Group {
    fn default() -> Group {
        Group {
            m: Matrix::IDENTITY,
            opacity: 1.0,
            kids: Vec::new(),
            clip_path: None,
            mask: None,
            filter: None,
            viewport_clip: None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Shape {
    pub m: Matrix,
    /// The outline in user space, before `m`.
    pub path: Path,
    pub style: Style,
    pub fill_gradient: Option<Arc<GradientPaint>>,
    pub stroke_gradient: Option<Arc<GradientPaint>>,
    pub fill_pattern: Option<Arc<PatternPaint>>,
    pub stroke_pattern: Option<Arc<PatternPaint>>,
    pub clip_path: Option<Arc<ClipPath>>,
    pub mask: Option<Arc<Mask>>,
    pub filter: Option<Arc<Filter>>,
    pub marker_start: Option<Arc<Marker>>,
    pub marker_mid: Option<Arc<Marker>>,
    pub marker_end: Option<Arc<Marker>>,
}

/// A resolved gradient.
#[derive(Clone)]
pub struct GradientPaint {
    pub shader: Arc<dyn Shader>,
    /// From the space of the gradient to the user space of the shape.
    pub m: Matrix,
}

impl std::fmt::Debug for GradientPaint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GradientPaint").field("m", &self.m).finish()
    }
}

/// A resolved pattern.
#[derive(Debug, Clone)]
pub struct PatternPaint {
    pub tile: Group,
    /// `patternTransform`.
    pub m: Matrix,
    /// The cell in the space of the pattern.
    pub x: f64,
    pub y: f64,
    pub cell_w: f64,
    pub cell_h: f64,
    /// From the content of the tile to the cell.
    pub content_m: Matrix,
}

/// The coordinate system of a clip path, a mask or a filter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Units {
    UserSpaceOnUse,
    ObjectBoundingBox,
}

impl Units {
    pub fn as_str(self) -> &'static str {
        match self {
            Units::UserSpaceOnUse => "userSpaceOnUse",
            Units::ObjectBoundingBox => "objectBoundingBox",
        }
    }
}

#[derive(Debug, Clone)]
pub struct ClipPath {
    pub m: Matrix,
    pub units: Units,
    pub kids: Vec<ClipPathChild>,
    /// The `clip-path` of the `clipPath` element.
    pub clip: Option<Arc<ClipPath>>,
}

/// A child of a clip path: a shape (`path`) or a text.
#[derive(Debug, Clone)]
pub struct ClipPathChild {
    pub path: Option<Path>,
    pub m: Matrix,
    pub rule: FillRule,
    pub text: Option<Box<Text>>,
    /// The `clip-path` of the child.
    pub clip: Option<Arc<ClipPath>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MaskKind {
    Luminance,
    Alpha,
}

#[derive(Debug, Clone)]
pub struct Mask {
    pub units: Units,
    pub content_units: Units,
    pub region: [f64; 4],
    pub kind: MaskKind,
    pub kids: Group,
    /// The `mask` of the `mask` element.
    pub mask: Option<Arc<Mask>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct MarkerOrient {
    pub auto: bool,
    pub reversed: bool,
    /// In degrees, if not `auto`.
    pub angle: f64,
}

#[derive(Debug, Clone)]
pub struct Marker {
    /// The reference point, in the marker viewport.
    pub ref_x: f64,
    pub ref_y: f64,
    pub width: f64,
    pub height: f64,
    /// The marker is scaled by the stroke width.
    pub units_stroke_width: bool,
    pub orient: MarkerOrient,
    pub view_box_m: Matrix,
    pub kids: Group,
    pub clip_to_viewport: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PrimitiveKind {
    #[default]
    Flood,
    Offset,
    GaussianBlur,
    Composite,
    Blend,
    ColorMatrix,
    Merge,
}

/// The input of a filter primitive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilterInput {
    /// The result of the primitive with this index.
    Result(usize),
    SourceGraphic,
    SourceAlpha,
}

impl Default for FilterInput {
    /// The result with index 0. An input that a primitive does not read has
    /// this value.
    fn default() -> FilterInput {
        FilterInput::Result(0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CompositeOperator {
    #[default]
    Over,
    In,
    Out,
    Atop,
    Xor,
    Arithmetic,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FilterColorSpace {
    #[default]
    LinearRgb,
    Srgb,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct FilterPrimitive {
    pub kind: PrimitiveKind,
    pub input: FilterInput,
    pub input2: FilterInput,
    /// `None` for a primitive that is not `feMerge`.
    pub merge_inputs: Option<Vec<FilterInput>>,
    pub has_subregion: bool,
    pub has_x: bool,
    pub has_y: bool,
    pub has_w: bool,
    pub has_h: bool,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    /// A negative width or height: the result is transparent.
    pub subregion_invalid: bool,
    pub flood_color: Rgba8,
    pub dx: f64,
    pub dy: f64,
    pub std_dev_x: f64,
    pub std_dev_y: f64,
    pub operator: CompositeOperator,
    pub k: [f64; 4],
    /// `None`: normal.
    pub blend_mode: Option<BlendMode>,
    pub matrix: [f64; 20],
    pub space: FilterColorSpace,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Filter {
    pub units: Units,
    pub primitive_units: Units,
    pub region: [f64; 4],
    /// The region has no area: the element is not drawn.
    pub region_invalid: bool,
    pub primitives: Vec<FilterPrimitive>,
    /// From a CSS filter function list: the region is not a limit.
    pub unbounded: bool,
    /// The name of the first primitive that is not supported; empty if
    /// there is none.
    pub unsupported: String,
}

#[derive(Debug, Clone)]
pub struct Text {
    pub m: Matrix,
    pub chars: Vec<TextChar>,
    /// The indices of the characters that start a text chunk.
    pub anchors: Vec<usize>,
    pub lengths: Vec<TextLength>,
    pub clip_path: Option<Arc<ClipPath>>,
    pub mask: Option<Arc<Mask>>,
    pub opacity: f64,
    pub filter: Option<Arc<Filter>>,
}

/// A `textLength` on the characters `start..end`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextLength {
    pub start: usize,
    pub end: usize,
    pub target: f64,
    /// `lengthAdjust="spacingAndGlyphs"`.
    pub glyphs: bool,
}

#[derive(Debug, Clone)]
pub struct TextChar {
    pub r: char,
    pub style: Arc<Style>,
    pub fill_gradient: Option<Arc<GradientPaint>>,
    pub stroke_gradient: Option<Arc<GradientPaint>>,
    pub fill_pattern: Option<Arc<PatternPaint>>,
    pub stroke_pattern: Option<Arc<PatternPaint>>,
    pub abs_x: f64,
    pub abs_y: f64,
    pub has_abs_x: bool,
    pub has_abs_y: bool,
    pub dx: f64,
    pub dy: f64,
    pub clip_path: Option<Arc<ClipPath>>,
    pub mask: Option<Arc<Mask>>,
    pub rotate_deg: f64,
}

/// The sizes that the root element gives, for the layout of a replaced
/// element.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct IntrinsicSize {
    pub width: Option<f64>,
    pub height: Option<f64>,
    /// The width and the height of the viewBox.
    pub ratio: Option<(f64, f64)>,
}

/// A parsed SVG document.
#[derive(Debug, Clone)]
pub struct Scene {
    pub width_pt: f64,
    pub height_pt: f64,
    /// The children of the root element.
    pub root: Group,
    /// From the viewBox to the viewport.
    pub root_m: Matrix,
    pub intrinsic: IntrinsicSize,
}

impl Scene {
    /// Parses a document that is not in a host document.
    pub fn parse(data: &[u8]) -> Result<Scene, Error> {
        Scene::parse_with_host(data, None)
    }

    /// Parses an inline `<svg>` with the sheets and the inherited values of
    /// its host document.
    pub fn parse_with_host(data: &[u8], host: Option<&HostContext>) -> Result<Scene, Error> {
        Scene::parse_with(data, host, None)
    }

    /// As [`Scene::parse_with_host`]; `imports` reads the `@import` rules
    /// of the `<style>` sheets of the document.
    pub fn parse_with(
        data: &[u8],
        host: Option<&HostContext>,
        imports: Option<ImportSheets<'_>>,
    ) -> Result<Scene, Error> {
        let doc = Document::parse(data)?;
        let root = doc.root();

        let vb = resolve_view_box(root.attr("viewBox"));
        let (width_pt, height_pt) = resolve_size(root.attr("width"), root.attr("height"), vb);
        let intrinsic = IntrinsicSize {
            width: absolute_length(root.attr("width")),
            height: absolute_length(root.attr("height")),
            ratio: vb
                .filter(|vb| vb.w > 0.0 && vb.h > 0.0)
                .map(|vb| (vb.w, vb.h)),
        };
        let root_m = vb.map_or(Matrix::IDENTITY, |vb| {
            vb.matrix(
                width_pt,
                height_pt,
                root.attr("preserveAspectRatio").unwrap_or_default(),
            )
        });

        let mut warned = std::collections::HashSet::new();
        let idx = DocIndex::build_with_imports(&doc, imports, &mut |key, msg| {
            if warned.insert(key.to_string()) {
                crate::warn(&msg);
            }
        });
        let vp = vb.map_or((width_pt, height_pt), |vb| (vb.w, vb.h));
        let mut b = builder::SceneBuilder::new(&doc, &idx, warned, vp);
        let ctx = CascadeCtx {
            doc: &doc,
            idx: Some(&idx),
            host,
        };
        let mut group = b.build_group(Document::ROOT, &root_style(&ctx), &ctx);
        group.opacity = builder::element_opacity(Document::ROOT, &ctx);
        if root
            .attr("viewBox")
            .is_some_and(ViewBox::disables_rendering)
        {
            group.kids.clear();
        }
        Ok(Scene {
            width_pt,
            height_pt,
            root: group,
            root_m,
            intrinsic,
        })
    }
}

/// The style that the children of the root inherit.
fn root_style(ctx: &CascadeCtx<'_>) -> Style {
    let mut base = Style::default();
    if let Some(h) = ctx.host_context() {
        if h.color.a != 0 {
            base.color = h.color;
        }
        if h.font_size_pt > 0.0 {
            base.font_size_pt = h.font_size_pt;
        }
        if !h.font_family.is_empty() {
            base.font_family = h.font_family.clone();
        }
    }
    let full = base.apply(Document::ROOT, ctx);
    // The properties of the root that are not inherited apply to the root
    // group, not to the children.
    let d = Style::default();
    Style {
        opacity: d.opacity,
        clip_path_ref: d.clip_path_ref,
        mask_ref: d.mask_ref,
        filter_ref: d.filter_ref,
        mask_type: d.mask_type,
        overflow: d.overflow,
        display: d.display,
        ..full
    }
}

fn resolve_view_box(attr: Option<&str>) -> Option<ViewBox> {
    let s = attr?;
    let vb = ViewBox::parse(s);
    if vb.is_none() && !ViewBox::disables_rendering(s) {
        tracing::warn!("svg: ignoring viewBox={s:?}: unparseable or negative extent");
    }
    vb
}

/// The size of the viewport: the attributes; with one of them and a
/// viewBox, the other by the ratio; then the viewBox; then 300 by 150.
fn resolve_size(width: Option<&str>, height: Option<&str>, vb: Option<ViewBox>) -> (f64, f64) {
    match (absolute_length(width), absolute_length(height), vb) {
        (Some(w), Some(h), _) => (w, h),
        (Some(w), None, Some(vb)) if vb.w != 0.0 => (w, w * (vb.h / vb.w)),
        (None, Some(h), Some(vb)) if vb.h != 0.0 => (h * (vb.w / vb.h), h),
        (w, h, vb) => (
            w.unwrap_or(vb.map_or(DEFAULT_WIDTH, |vb| vb.w)),
            h.unwrap_or(vb.map_or(DEFAULT_HEIGHT, |vb| vb.h)),
        ),
    }
}

/// A length above 0 that is not a percentage.
fn absolute_length(s: Option<&str>) -> Option<f64> {
    let s = s.filter(|s| !s.is_empty() && !has_percent_suffix(s))?;
    parse_length(s, 0.0).filter(|v| *v > 0.0)
}

fn has_percent_suffix(s: &str) -> bool {
    s.trim_end_matches([' ', '\t', '\n', '\r', '\x0c'])
        .ends_with('%')
}

#[cfg(test)]
mod tests {
    use super::*;

    const NS: &str = r#"xmlns="http://www.w3.org/2000/svg""#;

    fn count_shapes(g: &Group) -> usize {
        g.kids
            .iter()
            .map(|k| match k {
                Node::Group(g) => count_shapes(g),
                Node::Shape(_) => 1,
                Node::Text(_) => 0,
            })
            .sum()
    }

    fn shapes(src: &str) -> usize {
        count_shapes(&Scene::parse(src.as_bytes()).unwrap().root)
    }

    // SVG 2 §8.6: a viewBox width or height of 0 disables the rendering of
    // its element (the root, a symbol, a marker, a pattern); a negative one
    // is an error, and the viewBox is ignored.
    #[test]
    fn zero_view_box_disables_rendering() {
        let rect = r#"<rect width="10" height="10"/>"#;
        assert_eq!(
            shapes(&format!(r#"<svg {NS} viewBox="0 0 8 0">{rect}</svg>"#)),
            0
        );
        assert_eq!(
            shapes(&format!(r#"<svg {NS} viewBox="0 0 0 8">{rect}</svg>"#)),
            0
        );
        assert_eq!(
            shapes(&format!(r#"<svg {NS} viewBox="0 0 -8 8">{rect}</svg>"#)),
            1
        );
        let symbol = |vb| {
            format!(
                r##"<svg {NS}><symbol id="s" viewBox="{vb}">{rect}</symbol><use href="#s" width="5" height="5"/></svg>"##
            )
        };
        assert_eq!(shapes(&symbol("0 0 0 10")), 0);
        assert_eq!(shapes(&symbol("0 0 10 10")), 1);
        assert!(ViewBox::disables_rendering(" 0,0 0 0 "));
        assert!(!ViewBox::disables_rendering("0 0 1 1") && !ViewBox::disables_rendering("0 0 0"));
    }

    // `use` elements in the content of `use` targets are cut at 64 levels.
    #[test]
    fn use_depth_limit() {
        let groups: String = (1..=70)
            .map(|i| format!(r##"<g id="g{i}"><use href="#g{}"/></g>"##, i - 1))
            .collect();
        let doc = |n: usize| {
            format!(
                r##"<svg {NS}><defs><rect id="g0" width="1" height="1"/>{groups}</defs><use href="#g{n}"/></svg>"##
            )
        };
        assert_eq!(shapes(&doc(63)), 1);
        assert_eq!(shapes(&doc(64)), 0);
    }

    // Rule `svg-use-of-use`: a `use` that names a `use` draws the target of
    // that `use`, also in a chain.
    #[test]
    fn use_of_use_draws_its_target() {
        let src = format!(
            r##"<svg {NS}><rect id="r" width="1" height="1"/><use id="a" href="#r"/><use id="b" href="#a"/><use href="#b"/></svg>"##
        );
        assert_eq!(shapes(&src), 4);
    }

    // SVG 2 §5.6: a `use` on a circular reference is in error and draws
    // nothing, also when the cycle goes through an ancestor of the `use`.
    // The other content of the target is drawn one time.
    #[test]
    fn use_on_a_cycle_draws_nothing() {
        let cases = [
            (r##"<use id="a" href="#a"/>"##, 0),
            (r##"<use id="a" href="#b"/><use id="b" href="#a"/>"##, 0),
            (
                r##"<g id="g"><use id="u" href="#g"/><rect width="1" height="1"/></g>"##,
                1,
            ),
            (
                r##"<g id="g"><use href="#b"/></g><use id="b" href="#g"/><rect width="1" height="1"/>"##,
                1,
            ),
            // A `use` that names a group with a cycle inside it is not on
            // the cycle: it draws the group.
            (
                r##"<g id="g"><use id="s" href="#s"/><rect width="1" height="1"/></g><use href="#g"/>"##,
                2,
            ),
        ];
        for (body, want) in cases {
            assert_eq!(shapes(&format!("<svg {NS}>{body}</svg>")), want, "{body}");
        }
    }

    /// The styles of the shapes in the mask of the first masked shape.
    fn mask_content_styles(body: &str) -> Vec<Style> {
        fn masked(g: &Group) -> Option<&Arc<Mask>> {
            g.kids.iter().find_map(|k| match k {
                Node::Group(g) => masked(g),
                Node::Shape(s) => s.mask.as_ref(),
                Node::Text(_) => None,
            })
        }
        let scene = Scene::parse(format!("<svg {NS}>{body}</svg>").as_bytes()).unwrap();
        let mask = masked(&scene.root).expect("a masked shape");
        mask.kids
            .kids
            .iter()
            .filter_map(|k| match k {
                Node::Shape(s) => Some(s.style.clone()),
                _ => None,
            })
            .collect()
    }

    // Rule `svg-percent-lengths`: in content with `objectBoundingBox`
    // units a percentage is of the bounding box, so 50% is 0.5 (SVG 2 §8.9,
    // CSS Masking 1 §6.1, §7.1).
    #[test]
    fn percentages_in_bounding_box_units() {
        fn first_shape(g: &Group) -> Option<&Shape> {
            g.kids.iter().find_map(|k| match k {
                Node::Group(g) => first_shape(g),
                Node::Shape(s) => Some(s),
                Node::Text(_) => None,
            })
        }
        let src = format!(
            r#"<svg {NS} width="200" height="100"><clipPath id="c" clipPathUnits="objectBoundingBox"><rect width="50%" height="100%"/></clipPath><mask id="m" maskContentUnits="objectBoundingBox"><rect width="50%" height="25%" fill="white"/></mask><rect width="10" height="10" clip-path="url(#c)" mask="url(#m)"/></svg>"#
        );
        let scene = Scene::parse(src.as_bytes()).unwrap();
        let shape = first_shape(&scene.root).unwrap();
        let clip = shape.clip_path.as_ref().unwrap();
        let b = clip.kids[0].path.as_ref().unwrap().bounds().unwrap();
        assert_eq!([b.max_x, b.max_y], [0.5, 1.0]);
        let mask = shape.mask.as_ref().unwrap();
        let b = first_shape(&mask.kids).unwrap().path.bounds().unwrap();
        assert_eq!([b.max_x, b.max_y], [0.5, 0.25]);
    }

    // Rule `svg-mask-url-space`: CSS white space before `url(` is not part
    // of the reference, also in the `mask` attribute of a `mask` that the
    // cycle check reads. A mask on a cycle of masks is not masked.
    #[test]
    fn mask_url_with_white_space() {
        for space in ["", " ", "\n\t "] {
            let src = format!(
                r##"<svg {NS}><mask id="m1" mask="url(#m2)"><rect width="1" height="1" fill="white"/></mask><mask id="m2" mask="{space}url(#m1)"><rect width="1" height="1" fill="white"/></mask><rect width="1" height="1" mask="url(#m1)"/></svg>"##
            );
            let scene = Scene::parse(src.as_bytes()).unwrap();
            let Some(Node::Shape(shape)) = scene.root.kids.first() else {
                panic!("a shape");
            };
            let mask = shape.mask.as_ref().expect("masked");
            assert!(mask.mask.is_none(), "{space:?}");
        }
    }

    // Rule `svg-mask-cycle-cascade`: the cycle check follows the cascaded
    // `mask` property of each mask, also when a `style` attribute or a
    // sheet sets it, so a mask on a cycle of masks is not masked.
    #[test]
    fn mask_cycle_check_reads_the_cascade() {
        let rect = r#"<rect width="1" height="1" fill="white"/>"#;
        let cases = [
            format!(
                r#"<mask id="m1" style="mask: url(#m2)">{rect}</mask><mask id="m2" style="mask: url(#m1)">{rect}</mask>"#
            ),
            format!(
                "<style>#m1 {{ mask: url(#m2) }} #m2 {{ mask: url(#m1) }}</style><mask id=\"m1\">{rect}</mask><mask id=\"m2\">{rect}</mask>"
            ),
        ];
        for body in cases {
            let src =
                format!(r#"<svg {NS}>{body}<rect width="1" height="1" mask="url(#m1)"/></svg>"#);
            let scene = Scene::parse(src.as_bytes()).unwrap();
            let shape = all_shapes(&scene.root)[0];
            let mask = shape.mask.as_ref().expect("masked");
            assert!(mask.mask.is_none(), "{body}");
        }
    }

    // Rule `svg-mask-inherit`: the content of a mask inherits from the
    // `mask` element and its ancestors, not from the element that uses the
    // mask (CSS Masking 1 §7.1, SVG 2 §8.3: a `mask` is a container). The
    // `display` of the mask and of its ancestors does not apply.
    #[test]
    fn mask_content_inherits_from_the_mask() {
        let lime = Rgba8::new(0, 255, 0, 255);
        let rect = r#"<rect width="1" height="1"/>"#;
        let user = r#"<rect width="1" height="1" fill="blue" mask="url(#m)"/>"#;

        let got = mask_content_styles(&format!(
            r#"<g fill="red"><mask id="m" fill="lime">{rect}</mask></g>{user}"#
        ));
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].fill, lime);

        let got = mask_content_styles(&format!(
            r#"<g fill="lime"><mask id="m">{rect}</mask></g>{user}"#
        ));
        assert_eq!(got[0].fill, lime);

        // `opacity` is not inherited.
        let got = mask_content_styles(&format!(
            r#"<g display="none"><mask id="m" display="none" opacity="0.5">{rect}</mask></g>{user}"#
        ));
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].opacity, 1.0);
    }

    // Rule `svg-display-referenced`: `display` does not apply to a
    // `clipPath` (CSS Masking 1 §6.1) or a `marker` (SVG 2), nor to their
    // ancestors: their content is used where they are referenced. A child
    // with `display: none` is still left out.
    #[test]
    fn display_none_does_not_hide_clip_paths_and_markers() {
        let kids = r#"<rect width="1" height="1"/><rect width="2" height="2" display="none"/>"#;
        for wrap in [
            ("<g>", "</g>", ""),
            (r#"<g display="none">"#, "</g>", ""),
            ("<g>", "</g>", r#" display="none""#),
        ] {
            let (open, close, own) = wrap;
            let src = format!(
                r##"<svg {NS}>{open}<clipPath id="c"{own}>{kids}</clipPath><marker id="k"{own}>{kids}</marker>{close}<path d="M0 0L1 1" clip-path="url(#c)" marker-start="url(#k)"/></svg>"##
            );
            let scene = Scene::parse(src.as_bytes()).unwrap();
            let shape = all_shapes(&scene.root)[0];
            let clip = shape.clip_path.as_ref().expect("clipped");
            assert_eq!(clip.kids.len(), 1, "{src}");
            let marker = shape.marker_start.as_ref().expect("a marker");
            assert_eq!(all_shapes(&marker.kids).len(), 1, "{src}");
        }
    }

    /// The shapes of a group and its descendants, in document order.
    fn all_shapes(g: &Group) -> Vec<&Shape> {
        g.kids
            .iter()
            .flat_map(|k| match k {
                Node::Group(g) => all_shapes(g),
                Node::Shape(s) => vec![s.as_ref()],
                Node::Text(_) => Vec::new(),
            })
            .collect()
    }

    // Rule `svg-memo-viewport`: a clip path, a mask, a marker or a filter
    // used in two viewports is built for each: a percentage in user space is
    // of the viewport where it is used (SVG 2, "Units"), here the root
    // (200 × 100) and a `symbol` instance (20 × 40).
    #[test]
    fn referenced_content_is_built_for_each_viewport() {
        let shape = r#"<path d="M0 0L10 10" clip-path="url(#c)" mask="url(#m)" filter="url(#f)" marker-start="url(#k)"/>"#;
        let src = format!(
            r##"<svg {NS} width="200" height="100"><clipPath id="c"><rect width="50%" height="50%"/></clipPath><mask id="m" maskUnits="userSpaceOnUse" width="50%" height="50%"><rect width="1" height="1" fill="white"/></mask><filter id="f" filterUnits="userSpaceOnUse" width="50%" height="50%"><feFlood/></filter><marker id="k" markerWidth="50%" markerHeight="50%"><rect width="1" height="1"/></marker>{shape}<symbol id="s">{shape}</symbol><use href="#s" width="20" height="40"/></svg>"##
        );
        let scene = Scene::parse(src.as_bytes()).unwrap();
        let shapes = all_shapes(&scene.root);
        assert_eq!(shapes.len(), 2);
        let sizes: Vec<[f64; 8]> = shapes
            .iter()
            .map(|s| {
                let clip = s.clip_path.as_ref().unwrap().kids[0].path.as_ref().unwrap();
                let b = clip.bounds().unwrap();
                let mask = s.mask.as_ref().unwrap().region;
                let filter = s.filter.as_ref().unwrap().region;
                let marker = s.marker_start.as_ref().unwrap();
                [
                    b.max_x,
                    b.max_y,
                    mask[2],
                    mask[3],
                    filter[2],
                    filter[3],
                    marker.width,
                    marker.height,
                ]
            })
            .collect();
        assert_eq!(
            sizes[0],
            [100.0, 50.0, 100.0, 50.0, 100.0, 50.0, 100.0, 50.0]
        );
        assert_eq!(sizes[1], [10.0, 20.0, 10.0, 20.0, 10.0, 20.0, 10.0, 20.0]);
    }

    /// The marker names on the shapes in a marker, in depth-first order:
    /// `s` for a start marker and `e` for an end marker, with the content
    /// of each in brackets.
    fn marker_tree(g: &Group) -> String {
        let one = |name: &str, m: &Option<Arc<Marker>>| {
            m.as_ref()
                .map(|m| format!("{name}[{}]", marker_tree(&m.kids)))
                .unwrap_or_default()
        };
        all_shapes(g)
            .iter()
            .map(|s| one("s", &s.marker_start) + &one("e", &s.marker_end))
            .collect()
    }

    // Rule `svg-memo-viewport`: a marker in the content of a marker that is
    // open is cut. The content that holds a cut depends on which markers are
    // open, so it is built again for each reference, and the start and the
    // end markers of `marker/recursive-5.svg` each draw one level of the
    // other marker, whichever is built first.
    #[test]
    fn a_cut_marker_cycle_does_not_depend_on_the_order() {
        let src = format!(
            r##"<svg {NS}><marker id="m1" markerWidth="6" markerHeight="6"><use href="#p"/></marker><marker id="m2" markerWidth="6" markerHeight="6"><use href="#p"/></marker><path id="p" d="M1 1L5 3" marker-start="url(#m1)" marker-end="url(#m2)"/></svg>"##
        );
        let scene = Scene::parse(src.as_bytes()).unwrap();
        let shapes = all_shapes(&scene.root);
        assert_eq!(
            marker_tree(&Group {
                kids: vec![Node::Shape(Box::new(shapes[0].clone()))],
                ..Default::default()
            }),
            "s[e[]]e[s[]]"
        );
    }

    // Rule `svg-stroke-percent`: a percentage in `stroke-width`,
    // `stroke-dasharray` and `stroke-dashoffset` is of the normalized
    // diagonal of the viewport where the element is drawn (SVG 2, "Units"),
    // and a child inherits the percentage. The dash array takes lengths with
    // units. `em` is of the font size of the element.
    #[test]
    fn stroke_percentages_are_of_the_viewport_diagonal() {
        let src = format!(
            r##"<svg {NS} width="300" height="400"><g stroke-width="10%" stroke-dasharray="1% 2px 1mm 0.5em" stroke-dashoffset="2%" font-size="20"><path d="M0 0L1 1"/><symbol id="s"><path d="M0 0L1 1"/></symbol><use href="#s" width="30" height="40"/></g></svg>"##
        );
        let scene = Scene::parse(src.as_bytes()).unwrap();
        let shapes = all_shapes(&scene.root);
        let near = |a: f64, b: f64| (a - b).abs() < 1e-9;
        let check = |s: &Shape, diag: f64| {
            assert!(
                near(s.style.stroke_width, 0.1 * diag),
                "{}",
                s.style.stroke_width
            );
            assert!(near(s.style.dash_offset, 0.02 * diag));
            let want = [0.01 * diag, 2.0, 96.0 / 25.4, 10.0];
            assert_eq!(s.style.dashes.len(), 4);
            for (got, want) in s.style.dashes.iter().zip(want) {
                assert!(near(*got, want), "{got} {want}");
            }
        };
        check(shapes[0], 500.0 / std::f64::consts::SQRT_2);
        check(shapes[1], 50.0 / std::f64::consts::SQRT_2);
    }

    // Rule `svg-viewbox-viewport`: the viewBox of a pattern, a marker or a
    // symbol is the viewport of its content, so a percentage there is of the
    // viewBox (SVG 2, "Units"). The `x` and `y` of a pattern are in the user
    // space of the element that uses it: a percentage there is of the
    // viewport of that element.
    #[test]
    fn a_view_box_is_the_viewport_of_its_content() {
        let content = r#"<rect width="50%" height="50%"/>"#;
        let vb = r#"viewBox="0 0 10 20""#;
        let src = format!(
            r##"<svg {NS} width="200" height="100"><pattern id="p" patternUnits="userSpaceOnUse" x="50%" y="50%" width="40" height="40" {vb}>{content}</pattern><marker id="k" markerWidth="40" markerHeight="40" {vb}>{content}</marker><symbol id="s" {vb}>{content}</symbol><path d="M0 0L1 1" fill="url(#p)" marker-start="url(#k)"/><use href="#s" width="40" height="40"/></svg>"##
        );
        let scene = Scene::parse(src.as_bytes()).unwrap();
        let shapes = all_shapes(&scene.root);
        let max = |g: &Group| {
            let b = all_shapes(g)[0].path.bounds().unwrap();
            [b.max_x, b.max_y]
        };
        let pattern = shapes[0].fill_pattern.as_ref().expect("a pattern");
        assert_eq!([pattern.x, pattern.y], [100.0, 50.0]);
        assert_eq!(max(&pattern.tile), [5.0, 10.0]);
        let marker = shapes[0].marker_start.as_ref().expect("a marker");
        assert_eq!(max(&marker.kids), [5.0, 10.0]);
        let b = shapes[1].path.bounds().unwrap();
        assert_eq!([b.max_x, b.max_y], [5.0, 10.0]);
    }
}
