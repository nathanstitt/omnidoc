//! A PDF page on a device: the page matrix, the page resources, and the
//! bitmap entry point.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use omnidoc_content::{
    ExtGStateParams, Form, GlyphSource, Interpreter, Resources, SoftMask, TintTransform,
};
use omnidoc_font::Provider;
use omnidoc_pdf::{number, Dict, Document, Object, Page};
use omnidoc_render::ErrorChain;
use omnidoc_render::{Device, Matrix, Pixmap, Rgba8, Shader};

use crate::function::Function;
use crate::image::{
    decode_image_xobject_with, decode_inline_image_with, JBIG2_DICTIONARY_BYTES, MAX_PIXELS,
};
use crate::shading::{form_matrix, new_shader, shading_dict};
use crate::RasterDevice;

/// Options of [`render_page`] and [`run_page`].
#[derive(Clone, Default)]
pub struct Options {
    /// The resolution; 72 if `None` (or a value that is not above 0).
    pub dpi: Option<f64>,
    /// The page background; opaque white if `None`.
    pub background: Option<Rgba8>,
    /// Gives font files for fonts that are not embedded; `None` uses the
    /// bundled substitutes only.
    pub font_provider: Option<Arc<dyn Provider>>,
    /// The bytes that a JBIG2 image may hold for its dictionaries and
    /// patterns past its page bitmaps; [`JBIG2_DICTIONARY_BYTES`] if `None`.
    pub jbig2_dictionary_bytes: Option<usize>,
}

/// A page cannot be rendered. Sizes are in points for the MediaBox and in
/// pixels for the others.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[non_exhaustive]
pub enum RasterError {
    /// The MediaBox has no positive, finite size.
    #[error("invalid MediaBox {width}x{height}")]
    MediaBox { width: f64, height: f64 },
    /// The page size at the resolution is not positive and finite.
    #[error("page size {width}x{height} at the resolution is not positive")]
    ScaledSize { width: f64, height: f64 },
    /// The page has more pixels than the limit at the resolution.
    #[error("page of {width}x{height} pixels is larger than the limit of {} pixels; use a lower resolution", MAX_PIXELS)]
    TooLarge { width: f64, height: f64 },
    /// The device cannot make a bitmap of this size.
    #[error("no device for a page of {width}x{height} pixels")]
    Device { width: u32, height: u32 },
}

pub(crate) fn log(message: impl FnOnce() -> String) {
    tracing::warn!("{}", message());
}

/// Renders a page to a bitmap (premultiplied RGBA).
///
/// A page with content that is missing or cannot be decoded is blank; that
/// is not an error. A panic in the render of a page is caught and logged, and
/// the result is then the background only: one bad page must not stop a
/// batch. The device paints nothing before the end, so no part of the
/// page shows.
pub fn render_page(
    doc: &Arc<Document>,
    page: &Page,
    opts: &Options,
) -> Result<Pixmap, RasterError> {
    // A DPI of 0 or less is 72. A NaN DPI stays NaN and fails the size
    // check below.
    let dpi = match opts.dpi {
        Some(d) if d > 0.0 || d.is_nan() => d,
        _ => 72.0,
    };
    let scale = dpi / 72.0;
    let (wpt, hpt) = (page.media_box.width(), page.media_box.height());
    let positive = |v: f64| v > 0.0 && v.is_finite();
    if !positive(wpt) || !positive(hpt) {
        return Err(RasterError::MediaBox {
            width: wpt,
            height: hpt,
        });
    }
    let (fw, fh) = ((wpt * scale).ceil(), (hpt * scale).ceil());
    if !positive(fw) || !positive(fh) {
        return Err(RasterError::ScaledSize {
            width: fw,
            height: fh,
        });
    }
    if fw * fh > MAX_PIXELS as f64 {
        return Err(RasterError::TooLarge {
            width: fw,
            height: fh,
        });
    }
    let (mut w, mut h) = (fw as u32, fh as u32);
    if page.rotate == 90 || page.rotate == 270 {
        (w, h) = (h, w);
    }
    let background = opts.background.unwrap_or(Rgba8::new(255, 255, 255, 255));
    let device = || {
        RasterDevice::new(w, h, background).ok_or(RasterError::Device {
            width: w,
            height: h,
        })
    };
    let mut dev = device()?;
    // The guard stays: the device paints with `vello_cpu`, which has no
    // fallible paint or render API and asserts its own state inside them
    // (for example `RenderContext::render_to_pixmap`).
    let painted = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        run_page(doc, page, &mut dev, scale, opts);
        dev.finish()
    }));
    match painted {
        Ok(pixmap) => Ok(pixmap),
        Err(_) => {
            log(|| "raster: recovered from panic rendering page".into());
            Ok(device()?.finish())
        }
    }
}

/// Interprets the content of a page against a device, at `scale` pixels for
/// each point, with the `/Rotate` of the page. This is the part of
/// [`render_page`] that does not depend on the backend.
pub fn run_page(
    doc: &Arc<Document>,
    page: &Page,
    dev: &mut dyn Device,
    scale: f64,
    opts: &Options,
) {
    let base = page_matrix(page, scale);
    let content = match page.content_bytes(doc) {
        Ok(content) => content,
        Err(e) => {
            log(|| format!("raster: page content unavailable: {}", ErrorChain(&e)));
            return;
        }
    };
    let res = PageResources::new(
        doc.clone(),
        page.resources.clone(),
        opts.font_provider.clone(),
        "raster",
    )
    .with_jbig2_dictionary_bytes(
        opts.jbig2_dictionary_bytes
            .unwrap_or(JBIG2_DICTIONARY_BYTES),
    );
    let interp_opts = omnidoc_content::Options {
        max_ops: Some(5_000_000),
        ..Default::default()
    };
    Interpreter::new(dev, Some(Arc::new(res)), base, interp_opts).run(&content);
}

/// The matrix from the default user space (y up) to device space (y down),
/// with the rotation of the page.
fn page_matrix(page: &Page, scale: f64) -> Matrix {
    let (w, h) = (
        page.media_box.width() * scale,
        page.media_box.height() * scale,
    );
    let m = |a, b, c, d, e, f| Matrix { a, b, c, d, e, f };
    match page.rotate {
        90 => m(0.0, scale, scale, 0.0, 0.0, 0.0),
        180 => m(-scale, 0.0, 0.0, scale, w, 0.0),
        270 => m(0.0, -scale, -scale, 0.0, h, w),
        _ => m(scale, 0.0, 0.0, -scale, 0.0, h),
    }
}

/// A font that was made, and the warnings that making it gave.
struct CachedFont {
    font: Result<Arc<dyn GlyphSource>, String>,
    warnings: Vec<String>,
}

/// The fonts of a page and its forms, by the object (number, generation)
/// of the font dictionary. A content stream selects a font at each `Tf`,
/// often many times for each font; the font is made one time.
type FontCache = Mutex<HashMap<(i64, i64), Arc<CachedFont>>>;

/// The resources of a page or form, for the interpreter.
pub struct PageResources {
    doc: Arc<Document>,
    dict: Arc<Dict>,
    provider: Option<Arc<dyn Provider>>,
    /// The start of the font and form messages.
    prefix: &'static str,
    /// Shared with the resources of the forms of the page.
    fonts: Arc<FontCache>,
    /// See [`PageResources::with_jbig2_dictionary_bytes`].
    jbig2_dictionary_bytes: usize,
}

impl PageResources {
    /// `prefix` starts the messages about fonts and forms ("raster" for a
    /// render).
    pub fn new(
        doc: Arc<Document>,
        dict: Arc<Dict>,
        provider: Option<Arc<dyn Provider>>,
        prefix: &'static str,
    ) -> Self {
        PageResources {
            doc,
            dict,
            provider,
            prefix,
            fonts: Arc::default(),
            jbig2_dictionary_bytes: JBIG2_DICTIONARY_BYTES,
        }
    }

    /// The bytes that a JBIG2 image may hold for its dictionaries and
    /// patterns past its page bitmaps (default [`JBIG2_DICTIONARY_BYTES`]).
    /// Over them the image fails to decode with a warning.
    pub fn with_jbig2_dictionary_bytes(mut self, bytes: usize) -> Self {
        self.jbig2_dictionary_bytes = bytes;
        self
    }

    fn child(&self, dict: Arc<Dict>) -> Arc<dyn Resources> {
        Arc::new(PageResources {
            doc: self.doc.clone(),
            dict,
            provider: self.provider.clone(),
            prefix: self.prefix,
            jbig2_dictionary_bytes: self.jbig2_dictionary_bytes,
            fonts: self.fonts.clone(),
        })
    }

    /// Makes the font of a font dictionary.
    fn make_font(&self, font_dict: &Dict) -> CachedFont {
        let (font, warnings) =
            omnidoc_font::new_with_warnings(&self.doc, font_dict, self.provider.as_deref());
        CachedFont {
            font: font.map_err(|e| ErrorChain(&e).to_string()),
            warnings,
        }
    }

    /// The entry `name` of the resource category.
    fn entry(&self, category: &str, name: &str) -> Option<Object> {
        self.doc
            .get_dict(self.dict.get(category))?
            .get(name)
            .cloned()
    }

    /// Decodes a form XObject. A form with no `/Resources` uses those of its
    /// parent.
    fn decode_form(&self, obj: Option<&Object>, desc: &str) -> Option<Form> {
        let doc = &self.doc;
        let s = doc.get_stream(obj)?;
        if doc
            .get_name(s.dict.get("Subtype"))
            .is_none_or(|n| n != "Form")
        {
            return None;
        }
        let data = match doc.decoded_stream(&s) {
            Ok((data, _)) => data.into_owned(),
            Err(e) => {
                log(|| format!("{}: {desc}: {}", self.prefix, ErrorChain(&e)));
                return None;
            }
        };
        let child = doc
            .get_dict(s.dict.get("Resources"))
            .unwrap_or_else(|| self.dict.clone());
        let group = doc.get_dict(s.dict.get("Group"));
        let is_group = group.is_some_and(|g| {
            doc.get_name(g.get("S"))
                .is_some_and(|n| n == "Transparency")
        });
        Some(Form {
            content: data.into(),
            resources: Some(self.child(child)),
            matrix: form_matrix(doc, s.dict.get("Matrix")),
            bbox: form_bbox(doc, s.dict.get("BBox")),
            is_group,
        })
    }

    /// `/SMask` of an ExtGState.
    fn resolve_soft_mask(&self, value: &Object, p: &mut ExtGStateParams) {
        let doc = &self.doc;
        if let Some(name) = doc.get_name(Some(value)) {
            if name == "None" {
                p.explicit_none = true;
            } else {
                p.has_unsupported = true;
            }
            return;
        }
        let mask = doc.get_dict(Some(value)).and_then(|d| {
            let subtype = doc.get_name(d.get("S"))?;
            let alpha_only = subtype == "Alpha";
            if !alpha_only && subtype != "Luminosity" {
                return None;
            }
            let form = self.decode_form(d.get("G"), "form object")?;
            Some(SoftMask {
                alpha_only,
                content: form.content,
                resources: form.resources,
                matrix: form.matrix,
                bbox: form.bbox,
            })
        });
        match mask {
            Some(mask) => p.soft_mask = Some(Arc::new(mask)),
            None => p.has_unsupported = true,
        }
    }
}

/// `/BBox` with its corners in order. An element that is not a number is 0.
fn form_bbox(doc: &Document, o: Option<&Object>) -> Option<[f64; 4]> {
    let arr = doc.get_array(o).filter(|a| a.len() == 4)?;
    let v: [f64; 4] = std::array::from_fn(|i| number(&doc.resolve(&arr[i])).unwrap_or(0.0));
    let order = |a: f64, b: f64| if a > b { (b, a) } else { (a, b) };
    let ((min_x, max_x), (min_y, max_y)) = (order(v[0], v[2]), order(v[1], v[3]));
    Some([min_x, min_y, max_x, max_y])
}

/// The component count of an alternate colour space; 0 if it is not known.
fn color_space_components(doc: &Document, o: &Object) -> usize {
    if let Some(n) = doc.get_name(Some(o)) {
        return match n.as_bytes() {
            b"DeviceGray" | b"G" | b"CalGray" => 1,
            b"DeviceRGB" | b"RGB" | b"CalRGB" | b"Lab" => 3,
            b"DeviceCMYK" | b"CMYK" => 4,
            _ => 0,
        };
    }
    let Some(arr) = doc.get_array(Some(o)).filter(|a| !a.is_empty()) else {
        return 0;
    };
    match doc.get_name(arr.first()).unwrap_or_default().as_bytes() {
        b"CalGray" => 1,
        b"CalRGB" | b"Lab" => 3,
        b"ICCBased" => doc
            .get_stream(arr.get(1))
            .and_then(|st| doc.get_int(st.dict.get("N")))
            .and_then(|n| usize::try_from(n).ok())
            .unwrap_or(0),
        _ => 0,
    }
}

impl Resources for PageResources {
    /// A font in an object is made one time for the page (a direct font
    /// dictionary each time). Each call logs the warnings of the font, as
    /// when it was made, so that the log does not depend on the cache.
    fn font(&self, name: &str) -> Option<Arc<dyn GlyphSource>> {
        let entry = self.entry("Font", name);
        let font_dict = self.doc.get_dict(entry.as_ref())?;
        let made = match entry {
            Some(Object::Reference(r)) => {
                let key = (r.number, r.generation);
                let cached = self
                    .fonts
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .get(&key)
                    .cloned();
                match cached {
                    Some(made) => made,
                    None => {
                        let made = Arc::new(self.make_font(&font_dict));
                        self.fonts
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .insert(key, made.clone());
                        made
                    }
                }
            }
            _ => Arc::new(self.make_font(&font_dict)),
        };
        for message in &made.warnings {
            tracing::warn!(target: "omnidoc_font::pdf_font", "{message}");
        }
        match &made.font {
            Ok(font) => Some(font.clone()),
            Err(e) => {
                log(|| format!("{}: font {name:?}: {e}", self.prefix));
                None
            }
        }
    }

    fn image(&self, name: &str, fill: Rgba8) -> Option<Arc<Pixmap>> {
        let s = self.doc.get_stream(self.entry("XObject", name).as_ref())?;
        if self
            .doc
            .get_name(s.dict.get("Subtype"))
            .is_none_or(|n| n != "Image")
        {
            return None;
        }
        match decode_image_xobject_with(&self.doc, &s, fill, self.jbig2_dictionary_bytes) {
            Ok(img) => Some(Arc::new(img)),
            Err(e) => {
                log(|| format!("raster: image {name:?}: {}", ErrorChain(&e)));
                None
            }
        }
    }

    fn image_size(&self, name: &str) -> Option<(u32, u32)> {
        let s = self.doc.get_stream(self.entry("XObject", name).as_ref())?;
        if self
            .doc
            .get_name(s.dict.get("Subtype"))
            .is_none_or(|n| n != "Image")
        {
            return None;
        }
        let side = |key| {
            let v = self.doc.get_int(s.dict.get(key))?;
            u32::try_from(v).ok().filter(|&v| v > 0)
        };
        Some((side("Width")?, side("Height")?))
    }

    fn inline_image(&self, dict: &Dict, data: &[u8], fill: Rgba8) -> Option<Arc<Pixmap>> {
        let bytes = self.jbig2_dictionary_bytes;
        match decode_inline_image_with(&self.doc, dict, data, fill, bytes) {
            Ok(img) => Some(Arc::new(img)),
            Err(e) => {
                log(|| format!("raster: inline image: {}", ErrorChain(&e)));
                None
            }
        }
    }

    fn form(&self, name: &str) -> Option<Form> {
        self.doc.get_dict(self.dict.get("XObject"))?;
        self.decode_form(
            self.entry("XObject", name).as_ref(),
            &format!("form {name}"),
        )
    }

    fn shading(&self, name: &str) -> Option<Arc<dyn Shader>> {
        self.doc.get_dict(self.dict.get("Shading"))?;
        match new_shader(&self.doc, self.entry("Shading", name).as_ref()) {
            Ok(shader) => Some(shader),
            Err(e) => {
                log(|| format!("raster: shading {name:?}: {}", ErrorChain(&e)));
                None
            }
        }
    }

    /// Only shading patterns (`/PatternType 2`) are supported.
    fn pattern(&self, name: &str) -> Option<(Arc<dyn Shader>, Matrix)> {
        let dict = shading_dict(&self.doc, self.entry("Pattern", name).as_ref())?;
        let pattern_type = self.doc.get_int(dict.get("PatternType")).unwrap_or(0);
        if pattern_type != 2 {
            log(|| {
                format!("raster: pattern {name:?}: unsupported /PatternType {pattern_type} (only shading patterns)")
            });
            return None;
        }
        match new_shader(&self.doc, dict.get("Shading")) {
            Ok(shader) => Some((shader, form_matrix(&self.doc, dict.get("Matrix")))),
            Err(e) => {
                log(|| format!("raster: pattern {name:?}: {}", ErrorChain(&e)));
                None
            }
        }
    }

    fn ext_gstate(&self, name: &str) -> Option<ExtGStateParams> {
        let doc = &self.doc;
        let gs = doc.get_dict(self.entry("ExtGState", name).as_ref())?;
        // An alpha out of [0, 1] is clamped; NaN stays.
        let alpha = |key: &str| {
            let a = doc.resolve_opt(gs.get(key)).as_ref().and_then(number)?;
            Some(a.clamp(0.0, 1.0))
        };
        // `/BM` is a name, or an array whose first name is used.
        let blend_mode = match doc.resolve_opt(gs.get("BM")) {
            Some(Object::Name(n)) => Some(n.to_string()),
            Some(Object::Array(a)) => a
                .iter()
                .find_map(|e| doc.get_name(Some(e)))
                .map(|n| n.to_string()),
            _ => None,
        };
        let mut p = ExtGStateParams {
            fill_alpha: alpha("ca"),
            stroke_alpha: alpha("CA"),
            blend_mode: blend_mode.filter(|n| !n.is_empty()),
            ..Default::default()
        };
        if let Some(value) = gs.get("SMask") {
            self.resolve_soft_mask(value, &mut p);
        }
        Some(p)
    }

    fn actual_text(&self, name: &str) -> Option<Vec<u8>> {
        let props = self.doc.get_dict(self.entry("Properties", name).as_ref())?;
        match self.doc.resolve_opt(props.get("ActualText"))? {
            Object::String(s) => Some(s),
            _ => None,
        }
    }

    /// The tint transform of a Separation or DeviceN space.
    fn color_space(&self, name: &str) -> Option<Arc<TintTransform>> {
        let doc = &self.doc;
        let arr = doc
            .get_array(self.entry("ColorSpace", name).as_ref())
            .filter(|a| a.len() >= 4)?;
        let family = doc.get_name(arr.first())?;
        if family != "Separation" && family != "DeviceN" {
            return None;
        }
        let alternate_comps = color_space_components(doc, &arr[2]);
        if alternate_comps == 0 {
            return None;
        }
        match Function::parse(doc, &arr[3]) {
            Ok(f) => Some(Arc::new(TintTransform {
                eval: Box::new(move |t| f.eval(t)),
                alternate_comps,
            })),
            Err(e) => {
                log(|| {
                    format!(
                        "raster: {family} color space {name:?} tint /Function: {}",
                        ErrorChain(&e)
                    )
                });
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_font_object_is_made_once_and_logs_at_each_use() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../testdata/pdf-gen/text.pdf"
        );
        let doc = Arc::new(Document::open(path).unwrap());
        let page = doc.page(0).unwrap();
        let res = PageResources::new(doc.clone(), page.resources.clone(), None, "raster");
        let form = res.child(page.resources.clone());
        let ((a, b, c), logs) =
            omnidoc_testlog::messages(|| (res.font("F1"), res.font("F1"), form.font("F1")));
        let (a, b, c) = (a.unwrap(), b.unwrap(), c.unwrap());
        assert!(Arc::ptr_eq(&a, &b) && Arc::ptr_eq(&a, &c));
        let substituted = logs
            .iter()
            .filter(|m| m.contains("substituting bundled"))
            .count();
        assert_eq!(substituted, 3, "{logs:?}");
    }
}
