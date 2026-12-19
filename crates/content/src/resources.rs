use std::sync::Arc;

use omnidoc_pdf::Dict;
use omnidoc_render::{Matrix, Pixmap, Rgba8, Shader};

use crate::GlyphSource;

/// The named resources of a content stream (the page `/Resources`, or those
/// of a form). The backend that owns the document implements it, so that
/// image decoding, shading geometry and colour math stay out of the
/// interpreter.
///
/// `None` from a method means "not found or not supported"; the interpreter
/// logs it and continues.
pub trait Resources: Send + Sync {
    fn font(&self, name: &str) -> Option<Arc<dyn GlyphSource>>;

    /// An image XObject. `fill` is the current fill colour, for an image
    /// mask.
    fn image(&self, name: &str, fill: Rgba8) -> Option<Arc<Pixmap>>;

    /// The size (`/Width`, `/Height`) that an image XObject declares, read
    /// without a decode; `None` for an XObject that is not an image, or
    /// when the backend does not know it.
    fn image_size(&self, _name: &str) -> Option<(u32, u32)> {
        None
    }

    /// An inline image (`BI ... ID ... EI`). The dictionary has the keys as
    /// written (abbreviated).
    fn inline_image(&self, dict: &Dict, data: &[u8], fill: Rgba8) -> Option<Arc<Pixmap>>;

    fn form(&self, name: &str) -> Option<Form>;

    /// A shading for the `sh` operator.
    fn shading(&self, name: &str) -> Option<Arc<dyn Shader>>;

    /// A shading pattern, and its matrix (pattern space to the default space
    /// of the page).
    fn pattern(&self, name: &str) -> Option<(Arc<dyn Shader>, Matrix)>;

    fn ext_gstate(&self, name: &str) -> Option<ExtGStateParams>;

    /// The tint transform of a named colour space (Separation, DeviceN,
    /// ICCBased, Indexed); `None` for a space with no transform.
    fn color_space(&self, name: &str) -> Option<Arc<TintTransform>>;

    /// The `/ActualText` (the bytes of the text string) of a named property
    /// list (`/Properties`), for a `BDC` that names it. The default has
    /// none.
    fn actual_text(&self, _name: &str) -> Option<Vec<u8>> {
        None
    }
}

/// A form XObject.
#[derive(Clone)]
pub struct Form {
    /// The decoded content stream.
    pub content: Arc<[u8]>,
    /// The resources of the form; `None` if it has none.
    pub resources: Option<Arc<dyn Resources>>,
    pub matrix: Matrix,
    /// `/BBox`: `[llx lly urx ury]` in form space.
    pub bbox: Option<[f64; 4]>,
    /// The form is a transparency group.
    pub is_group: bool,
}

/// The function of a [`TintTransform`]: components to alternate components.
pub(crate) type TintFn = Box<dyn Fn(&[f64]) -> Vec<f64> + Send + Sync>;

/// Maps the components of a colour space to the components of its alternate
/// space.
pub struct TintTransform {
    pub eval: TintFn,
    /// The number of components of the alternate space (1 gray, 3 RGB,
    /// 4 CMYK).
    pub alternate_comps: usize,
}

/// The entries of an `/ExtGState` dictionary that the interpreter applies.
#[derive(Clone, Default)]
pub struct ExtGStateParams {
    /// `/ca`.
    pub fill_alpha: Option<f64>,
    /// `/CA`.
    pub stroke_alpha: Option<f64>,
    /// `/BM`, as the name in the file. An unknown name paints as `Normal`,
    /// but a form group still isolates for it.
    pub blend_mode: Option<String>,
    /// `/SMask` with a mask dictionary.
    pub soft_mask: Option<Arc<SoftMask>>,
    /// `/SMask /None`: the mask is removed.
    pub explicit_none: bool,
    /// The dictionary has a soft mask that cannot be resolved.
    pub has_unsupported: bool,
}

/// A soft mask (`/SMask` of an ExtGState): a form whose luminosity or alpha
/// is the mask.
#[derive(Clone)]
pub struct SoftMask {
    /// `/S /Alpha`; if false, `/S /Luminosity`.
    pub alpha_only: bool,
    pub content: Arc<[u8]>,
    pub resources: Option<Arc<dyn Resources>>,
    pub matrix: Matrix,
    pub bbox: Option<[f64; 4]>,
}
