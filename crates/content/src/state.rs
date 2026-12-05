use std::sync::Arc;

use omnidoc_render::{BlendMode, LineCap, LineJoin, Matrix, Rgba8, Shader};

use crate::{GlyphSource, SoftMask, TintTransform};

/// The family of the current colour space.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ColorSpace {
    DeviceGray,
    DeviceRgb,
    DeviceCmyk,
    /// A named space; the component count selects the conversion.
    Other,
    Pattern,
}

/// A blend mode as the file names it. An unknown name paints as `Normal`;
/// `named` records that the name is not empty and not `Normal`, which makes a
/// form group isolate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Blend {
    pub mode: BlendMode,
    pub named: bool,
}

impl Blend {
    pub const NORMAL: Blend = Blend {
        mode: BlendMode::Normal,
        named: false,
    };

    pub fn from_name(name: &str) -> Blend {
        Blend {
            mode: BlendMode::from_pdf_name(name).unwrap_or_default(),
            named: !name.is_empty() && name != "Normal",
        }
    }
}

#[derive(Clone)]
pub(crate) struct TextState {
    pub font: Option<Arc<dyn GlyphSource>>,
    pub font_size: f64,
    /// `Tc`.
    pub char_spacing: f64,
    /// `Tw`.
    pub word_spacing: f64,
    /// `Tz` / 100.
    pub h_scale: f64,
    /// `TL`.
    pub leading: f64,
    /// `Ts`.
    pub rise: f64,
    /// `Tr`.
    pub render_mode: i64,
    pub matrix: Matrix,
    pub line_matrix: Matrix,
}

/// The graphics state.
#[derive(Clone)]
pub(crate) struct GState {
    pub ctm: Matrix,
    pub fill: Rgba8,
    pub stroke: Rgba8,
    pub fill_alpha: f64,
    pub stroke_alpha: f64,
    pub blend: Blend,
    pub line_width: f64,
    pub line_cap: LineCap,
    pub line_join: LineJoin,
    pub miter_limit: f64,
    pub dash_array: Vec<f64>,
    pub dash_phase: f64,
    pub fill_cs: ColorSpace,
    pub stroke_cs: ColorSpace,
    pub fill_tint: Option<Arc<TintTransform>>,
    pub stroke_tint: Option<Arc<TintTransform>>,
    /// The shading of a pattern fill, and its matrix to device space.
    pub fill_shading: Option<(Arc<dyn Shader>, Matrix)>,
    pub soft_mask: Option<Arc<SoftMask>>,
    /// The CTM when the soft mask was set.
    pub soft_mask_ctm: Matrix,
    pub text: TextState,
}

impl GState {
    pub fn new(base: Matrix) -> GState {
        const BLACK: Rgba8 = Rgba8::new(0, 0, 0, 255);
        GState {
            ctm: base,
            fill: BLACK,
            stroke: BLACK,
            fill_alpha: 1.0,
            stroke_alpha: 1.0,
            blend: Blend::NORMAL,
            line_width: 1.0,
            line_cap: LineCap::Butt,
            line_join: LineJoin::Miter,
            miter_limit: 10.0,
            dash_array: Vec::new(),
            dash_phase: 0.0,
            fill_cs: ColorSpace::DeviceGray,
            stroke_cs: ColorSpace::DeviceGray,
            fill_tint: None,
            stroke_tint: None,
            fill_shading: None,
            soft_mask: None,
            // Go has the zero matrix here; it is read only with a mask set.
            soft_mask_ctm: Matrix {
                a: 0.0,
                b: 0.0,
                c: 0.0,
                d: 0.0,
                e: 0.0,
                f: 0.0,
            },
            text: TextState {
                font: None,
                font_size: 0.0,
                char_spacing: 0.0,
                word_spacing: 0.0,
                h_scale: 1.0,
                leading: 0.0,
                rise: 0.0,
                render_mode: 0,
                matrix: Matrix::IDENTITY,
                line_matrix: Matrix::IDENTITY,
            },
        }
    }
}

/// A colour with its alpha scaled.
///
/// A factor out of `[0, 1]` saturates. (In Go that conversion to 8 bits
/// depends on the CPU.)
pub(crate) fn with_alpha(c: Rgba8, a: f64) -> Rgba8 {
    Rgba8 {
        a: (f64::from(c.a) * a + 0.5) as u8,
        ..c
    }
}

/// Components to a colour. A wrong count pads with 0 or truncates.
pub(crate) fn color_from_components(cs: ColorSpace, comps: &[f64]) -> Rgba8 {
    use omnidoc_render::{cmyk_to_rgba, gray_to_rgba, rgb_to_rgba};
    let get = |i: usize| comps.get(i).copied().unwrap_or(0.0);
    let (gray, rgb, cmyk) = (
        || gray_to_rgba(get(0)),
        || rgb_to_rgba(get(0), get(1), get(2)),
        || cmyk_to_rgba(get(0), get(1), get(2), get(3)),
    );
    match cs {
        ColorSpace::DeviceGray => gray(),
        ColorSpace::DeviceRgb => rgb(),
        ColorSpace::DeviceCmyk => cmyk(),
        // By the count of components.
        ColorSpace::Other | ColorSpace::Pattern => match comps.len() {
            1 => gray(),
            4 => cmyk(),
            _ => rgb(),
        },
    }
}
