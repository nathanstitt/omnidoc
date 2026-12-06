//! SVG content in an HTML document: an inline `<svg>`, an `<img>` of an SVG
//! document, and an SVG background.

use std::collections::HashMap;
use std::sync::Arc;

use omnidoc_layout::{NaturalSize, VectorScene};
use omnidoc_render::ErrorChain;
use omnidoc_render::{Device, Matrix};
use omnidoc_resource::{load_data_url, ResourceLoader};
use omnidoc_svg::cascade::HostContext;
use omnidoc_svg::scene::Scene;
use omnidoc_svg::ImportSheets;
use omnidoc_svg_draw::Renderer;

use crate::sheets::svg_style_imports;

const SVG_CONTENT_TYPE: &str = "image/svg+xml";
/// The largest SVG source. A larger one is not parsed.
const MAX_SVG_BYTES: usize = 32 << 20;
/// The size of an SVG with no size and no viewBox (CSS replaced elements).
pub(crate) const SVG_DEFAULT_W: f64 = 300.0;
pub(crate) const SVG_DEFAULT_H: f64 = 150.0;

/// The result of the parse of one SVG source.
#[derive(Clone, Default)]
pub(crate) struct ParsedSvg {
    /// `None`: the source did not parse.
    pub scene: Option<Arc<Scene>>,
    /// The source is SVG (also if it did not parse): the raster image path
    /// must not try it.
    pub was_svg: bool,
}

/// The SVG documents of a layout: by reference, and by inline markup.
pub(crate) struct SvgCache<'a> {
    loader: Option<&'a dyn ResourceLoader>,
    by_ref: HashMap<String, ParsedSvg>,
    by_markup: HashMap<(String, String), ParsedSvg>,
}

impl<'a> SvgCache<'a> {
    pub(crate) fn new(loader: Option<&'a dyn ResourceLoader>) -> SvgCache<'a> {
        SvgCache {
            loader,
            by_ref: HashMap::new(),
            by_markup: HashMap::new(),
        }
    }

    /// The SVG document of a reference. A reference that does not load, or
    /// that is not SVG, gives `was_svg` false with no log: the image path
    /// tries it next and reports.
    pub(crate) fn get(&mut self, reference: &str) -> ParsedSvg {
        if reference.is_empty() {
            return ParsedSvg::default();
        }
        if let Some(found) = self.by_ref.get(reference) {
            return found.clone();
        }
        let parsed = self.parse_ref(reference);
        self.by_ref.insert(reference.to_string(), parsed.clone());
        parsed
    }

    fn parse_ref(&self, reference: &str) -> ParsedSvg {
        let loaded = if reference.starts_with("data:") {
            load_data_url(reference)
        } else if let Some(loader) = self.loader {
            loader.load(reference)
        } else {
            return ParsedSvg::default();
        };
        let Ok(resource) = loaded else {
            return ParsedSvg::default();
        };
        let content_type = resource
            .content_type
            .split(';')
            .next()
            .unwrap_or_default()
            .trim();
        if omnidoc_xml::case::to_lower(content_type) != SVG_CONTENT_TYPE {
            return ParsedSvg::default();
        }
        // An SVG image loads no other resource (HTML, "SVG images": secure
        // static mode), so its `@import` rules are not read.
        ParsedSvg {
            scene: parse_svg_bytes(&resource.data, reference, None, None),
            was_svg: true,
        }
    }

    /// The SVG document of inline markup. The parse depends on the host
    /// (its sheets reach the content, and the content inherits from it),
    /// so `host_key` is in the cache key.
    pub(crate) fn get_inline(
        &mut self,
        markup: &str,
        host: Option<&HostContext>,
        host_key: String,
    ) -> ParsedSvg {
        if markup.is_empty() {
            return ParsedSvg {
                scene: None,
                was_svg: true,
            };
        }
        // The markup is part of the document: its `@import` rules are
        // relative to the document.
        let imports = self
            .loader
            .map(|loader| move |sheet| svg_style_imports(loader, sheet));
        let imports = imports.as_ref().map(|f| f as ImportSheets<'_>);
        self.by_markup
            .entry((markup.to_string(), host_key))
            .or_insert_with(|| ParsedSvg {
                scene: parse_svg_bytes(markup.as_bytes(), "", host, imports),
                was_svg: true,
            })
            .clone()
    }
}

/// Parses SVG source. `None` (with a log message) for a source that is too
/// large or that does not parse.
fn parse_svg_bytes(
    data: &[u8],
    reference: &str,
    host: Option<&HostContext>,
    imports: Option<ImportSheets<'_>>,
) -> Option<Arc<Scene>> {
    let place = if reference.is_empty() {
        "inline <svg>".to_string()
    } else {
        format!("svg {reference}")
    };
    if data.len() > MAX_SVG_BYTES {
        tracing::warn!(
            "css layout: {place} is {} bytes, over the {MAX_SVG_BYTES}-byte limit; skipped",
            data.len()
        );
        return None;
    }
    match Scene::parse_with(data, host, imports) {
        Ok(scene) => Some(Arc::new(scene)),
        Err(e) => {
            tracing::warn!("css layout: parse {place} failed: {}", ErrorChain(&e));
            None
        }
    }
}

/// The intrinsic size of an SVG document from its attributes, with no
/// default: the width and the height; one of them and the ratio of the
/// viewBox; the size of the viewBox. `None` if these give no size.
pub(crate) fn svg_intrinsic(scene: &Scene) -> Option<(f64, f64)> {
    let i = scene.intrinsic;
    match (i.width, i.height, i.ratio) {
        (Some(w), Some(h), _) => Some((w, h)),
        (Some(w), None, Some((rw, rh))) => Some((w, w * rh / rw)),
        (None, Some(h), Some((rw, rh))) => Some((h * rw / rh, h)),
        (None, None, Some(ratio)) => Some(ratio),
        _ => None,
    }
    .filter(|(w, h)| *w > 0.0 && *h > 0.0)
}

/// The natural size of an SVG document (CSS Images 3 §5.1): its `width`
/// and `height` that are not percentages, and the ratio of its viewBox or
/// of its two sizes. A size or a ratio of 0 or less is not there.
pub(crate) fn svg_natural_size(scene: &Scene) -> NaturalSize {
    let i = scene.intrinsic;
    let positive = |v: &f64| *v > 0.0;
    let (w, h) = (i.width.filter(positive), i.height.filter(positive));
    let ratio = match (w, h, i.ratio) {
        (Some(w), Some(h), _) => Some(w / h),
        (_, _, Some((rw, rh))) => Some(rw / rh),
        _ => None,
    };
    NaturalSize {
        w,
        h,
        ratio: ratio.filter(|r| r.is_finite() && *r > 0.0),
    }
}

/// The scene of a document, in its own size.
pub(crate) fn new_svg_scene(scene: &Arc<Scene>) -> Arc<dyn VectorScene> {
    Arc::new(Renderer::new(scene.clone()))
}

/// A scene that is drawn in a box of another size.
struct ScaledScene {
    inner: Arc<dyn VectorScene>,
    sx: f64,
    sy: f64,
}

impl VectorScene for ScaledScene {
    fn draw_vector(&self, dev: &mut dyn Device, ctm: Matrix) {
        self.inner
            .draw_vector(dev, Matrix::scale(self.sx, self.sy).then(ctm));
    }
}

/// The scene of a document, scaled to a box. The box can have another
/// ratio (`object-fit: fill`).
pub(crate) fn fit_scene_to(scene: &Arc<Scene>, box_w: f64, box_h: f64) -> Arc<dyn VectorScene> {
    let inner = new_svg_scene(scene);
    if scene.width_pt <= 0.0 || scene.height_pt <= 0.0 {
        return inner;
    }
    let (sx, sy) = (box_w / scene.width_pt, box_h / scene.height_pt);
    const TOLERANCE: f64 = 1e-9;
    if (sx - 1.0).abs() < TOLERANCE && (sy - 1.0).abs() < TOLERANCE {
        return inner;
    }
    Arc::new(ScaledScene { inner, sx, sy })
}
