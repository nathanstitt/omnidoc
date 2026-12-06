//! PDF shadings as `render::Shader`: function-based (type 1), axial (type 2),
//! radial (type 3); the mesh types are in `mesh.rs`. Port of Go `shading.go`.

use std::sync::{Arc, OnceLock};

use omnidoc_function::Function;
use omnidoc_pdf::{number, Dict, Document, Object};
use omnidoc_render::{Matrix, Rgba8, Shader, ShadingDesc, ShadingKind, ShadingStop, SpreadMode};

use crate::image::{components_to_rgba, resolve_shading_cs, CsKind, ImageError};

/// A shading that cannot be used. `kind` names the shading type (axial,
/// radial, mesh, ...).
#[derive(Debug, thiserror::Error)]
pub(crate) enum ShadingError {
    #[error("shading is not a dictionary or stream")]
    NotDict,
    #[error("shading has no /ShadingType")]
    NoType,
    #[error("unsupported /ShadingType {0}")]
    UnsupportedType(i64),
    #[error("mesh /ShadingType {0} needs a stream")]
    MeshNotStream(i64),
    #[error("color space of a type {shading_type} shading")]
    ColorSpace {
        shading_type: i64,
        #[source]
        source: ImageError,
    },
    #[error("{0} shading has no /Function")]
    NoFunction(&'static str),
    #[error("{kind} shading /Function")]
    Function {
        kind: &'static str,
        #[source]
        source: omnidoc_function::Error,
    },
    #[error("{kind} /Coords has {len} numbers, want {want}")]
    Coords {
        kind: &'static str,
        len: usize,
        want: usize,
    },
    #[error("mesh stream")]
    MeshStream(#[source] omnidoc_pdf::Error),
    #[error("mesh BitsPerCoordinate {coord} or BitsPerComponent {comp} out of range")]
    MeshBits { coord: i64, comp: i64 },
    #[error("mesh /Decode has {len} numbers, want {want}")]
    MeshDecode { len: usize, want: usize },
    #[error("type 5 mesh /VerticesPerRow {0} is below 2")]
    VerticesPerRow(i64),
    #[error("mesh has no triangles")]
    NoTriangles,
}

/// A colour function that is not a PDF function (an SVG or CSS gradient
/// ramp): parameter to components `r g b a`.
pub type RampFn = Arc<dyn Fn(f64) -> Vec<f64> + Send + Sync>;

#[derive(Clone)]
enum ColorFn {
    Pdf(Function),
    Ramp(RampFn),
}

impl ColorFn {
    fn eval(&self, input: &[f64]) -> Vec<f64> {
        match self {
            ColorFn::Pdf(f) => f.eval(input),
            ColorFn::Ramp(f) => f(input.first().copied().unwrap_or(0.0)),
        }
    }
}

enum Geometry {
    /// Type 1: a function of the position. `domain` is `x0 x1 y0 y1`; `inv`
    /// maps shading space to the domain.
    FunctionBased {
        domain: [f64; 4],
        inv: Option<Matrix>,
    },
    /// Type 2: `x0 y0 x1 y1`.
    Axial([f64; 4]),
    /// Type 3: `x0 y0 r0 x1 y1 r1`.
    Radial([f64; 6]),
}

/// An axial, radial or function-based shading.
pub struct Shading {
    geometry: Geometry,
    cs_kind: CsKind,
    function: Option<ColorFn>,
    /// The parameter interval of an axial or radial shading.
    domain: [f64; 2],
    /// The colours of `domain` at 4096 steps; made at the first use.
    ramp: OnceLock<Vec<Rgba8>>,
    extend: [bool; 2],
    spread: SpreadMode,
    /// The fourth component of the function is the alpha (gradients that
    /// SVG and CSS make). Such a shading can describe itself.
    alpha_from_fn: bool,
    describe_stops: Vec<ShadingStop>,
}

const RAMP_SIZE: usize = 4096;

/// The matrix inverse of the Go raster package: a determinant below 1e-12 is
/// singular.
pub(crate) fn invert(m: Matrix) -> Option<Matrix> {
    let det = m.a * m.d - m.b * m.c;
    if det.abs() < 1e-12 {
        return None;
    }
    let id = 1.0 / det;
    Some(Matrix {
        a: m.d * id,
        b: -m.b * id,
        c: -m.c * id,
        d: m.a * id,
        e: (m.c * m.f - m.d * m.e) * id,
        f: (m.b * m.e - m.a * m.f) * id,
    })
}

/// Folds a parameter outside `[0, 1]` by the spread mode.
fn fold_spread(v: f64, spread: SpreadMode) -> f64 {
    match spread {
        SpreadMode::Repeat => v.rem_euclid(1.0),
        SpreadMode::Reflect => {
            let f = v.rem_euclid(2.0);
            if f > 1.0 {
                2.0 - f
            } else {
                f
            }
        }
        SpreadMode::Pad => v.clamp(0.0, 1.0),
    }
}

impl Shading {
    fn gradient(
        geometry: Geometry,
        ramp: RampFn,
        stops: Vec<ShadingStop>,
        spread: SpreadMode,
    ) -> Shading {
        Shading {
            geometry,
            cs_kind: CsKind::Rgb,
            function: Some(ColorFn::Ramp(ramp)),
            domain: [0.0, 1.0],
            ramp: OnceLock::new(),
            extend: [true, true],
            spread,
            alpha_from_fn: true,
            describe_stops: stops,
        }
    }

    /// A linear gradient for SVG and CSS: `ramp` gives `r g b a` for a
    /// parameter in `[0, 1]`.
    pub fn new_axial(
        coords: [f64; 4],
        ramp: RampFn,
        stops: Vec<ShadingStop>,
        spread: SpreadMode,
    ) -> Shading {
        Shading::gradient(Geometry::Axial(coords), ramp, stops, spread)
    }

    /// A radial gradient for SVG and CSS: `fx fy fr cx cy cr`.
    pub fn new_radial(
        circles: [f64; 6],
        ramp: RampFn,
        stops: Vec<ShadingStop>,
        spread: SpreadMode,
    ) -> Shading {
        Shading::gradient(Geometry::Radial(circles), ramp, stops, spread)
    }

    fn to_rgba(&self, comps: &[f64]) -> Rgba8 {
        let c = components_to_rgba(self.cs_kind, comps);
        let a = match comps.get(3) {
            Some(&a) if self.alpha_from_fn => (a.clamp(0.0, 1.0) * 255.0).round() as u8,
            _ => 0xFF,
        };
        Rgba8 { a, ..c }
    }

    fn eval_color_at(&self, t: f64) -> Rgba8 {
        match &self.function {
            Some(f) => self.to_rgba(&f.eval(&[t])),
            None => self.to_rgba(&[t]),
        }
    }

    /// The colour of a parameter, from the lookup table.
    fn color_of(&self, t: f64) -> Rgba8 {
        let [lo, hi] = self.domain;
        if hi.partial_cmp(&lo) != Some(std::cmp::Ordering::Greater) {
            return self.eval_color_at(t);
        }
        let last = (RAMP_SIZE - 1) as f64;
        let ramp = self.ramp.get_or_init(|| {
            (0..RAMP_SIZE)
                .map(|i| self.eval_color_at(lo + (hi - lo) * i as f64 / last))
                .collect()
        });
        // `as` saturates and maps NaN to 0.
        let idx = ((t - lo) / (hi - lo) * last + 0.5) as i64;
        ramp[idx.clamp(0, RAMP_SIZE as i64 - 1) as usize]
    }

    /// The parameter in `[0, 1]`, or `None` if it is outside and that end
    /// does not extend.
    fn clamp_param(&self, s: f64) -> Option<f64> {
        if self.spread != SpreadMode::Pad && !(0.0..=1.0).contains(&s) {
            return Some(fold_spread(s, self.spread));
        }
        if s < 0.0 {
            self.extend[0].then_some(0.0)
        } else if s > 1.0 {
            self.extend[1].then_some(1.0)
        } else {
            Some(s)
        }
    }

    fn at_axial(&self, [x0, y0, x1, y1]: [f64; 4], x: f64, y: f64) -> Option<Rgba8> {
        let (dx, dy) = (x1 - x0, y1 - y0);
        let dd = dx * dx + dy * dy;
        let s = if dd == 0.0 {
            0.0
        } else {
            ((x - x0) * dx + (y - y0) * dy) / dd
        };
        let s = self.clamp_param(s)?;
        Some(self.color_of(self.domain[0] + s * (self.domain[1] - self.domain[0])))
    }

    fn at_radial(&self, [x0, y0, r0, x1, y1, r1]: [f64; 6], x: f64, y: f64) -> Option<Rgba8> {
        let (cdx, cdy, dr) = (x1 - x0, y1 - y0, r1 - r0);
        let (px, py) = (x - x0, y - y0);
        let a = cdx * cdx + cdy * cdy - dr * dr;
        let b = -2.0 * (px * cdx + py * cdy + r0 * dr);
        let c = px * px + py * py - r0 * r0;
        // The largest root whose circle has a radius of 0 or more.
        let mut best: Option<f64> = None;
        let mut consider = |sv: f64| {
            let Some(cs) = self.clamp_param(sv) else {
                return;
            };
            // NaN compares false in each test, as in Go.
            if r0 + cs * dr < 0.0 {
                return;
            }
            if sv > best.unwrap_or(f64::NEG_INFINITY) {
                best = Some(sv);
            }
        };
        const EPS: f64 = 1e-9;
        if a.abs() < EPS {
            if b.abs() > EPS {
                consider(-c / b);
            }
        } else {
            let disc = b * b - 4.0 * a * c;
            if disc >= 0.0 {
                let sq = disc.sqrt();
                consider((-b + sq) / (2.0 * a));
                consider((-b - sq) / (2.0 * a));
            }
        }
        let best = best?;
        let cs = if self.spread != SpreadMode::Pad && !(0.0..=1.0).contains(&best) {
            fold_spread(best, self.spread)
        } else {
            best.clamp(0.0, 1.0)
        };
        Some(self.color_of(self.domain[0] + cs * (self.domain[1] - self.domain[0])))
    }
}

impl Shader for Shading {
    fn color_at(&self, x: f64, y: f64) -> Option<Rgba8> {
        match &self.geometry {
            Geometry::Axial(axis) => self.at_axial(*axis, x, y),
            Geometry::Radial(circles) => self.at_radial(*circles, x, y),
            Geometry::FunctionBased { domain, inv } => {
                let (dx, dy) = inv.map_or((x, y), |m| m.apply(x, y));
                if dx < domain[0] || dx > domain[1] || dy < domain[2] || dy > domain[3] {
                    return None;
                }
                let f = self.function.as_ref()?;
                Some(self.to_rgba(&f.eval(&[dx, dy])))
            }
        }
    }

    fn describe(&self) -> Option<ShadingDesc> {
        if !self.alpha_from_fn {
            return None;
        }
        let (kind, coords) = match &self.geometry {
            Geometry::Axial(a) => (ShadingKind::Axial, [a[0], a[1], a[2], a[3], 0.0, 0.0]),
            Geometry::Radial(c) => (ShadingKind::Radial, *c),
            Geometry::FunctionBased { .. } => return None,
        };
        Some(ShadingDesc {
            kind,
            coords,
            stops: self.describe_stops.clone(),
            spread: self.spread,
        })
    }
}

/// The dictionary of a shading or pattern object (a dictionary or a stream).
pub(crate) fn shading_dict(doc: &Document, o: Option<&Object>) -> Option<Arc<Dict>> {
    doc.get_dict(o)
}

/// The numbers of the first `N` elements of an array; an element that is not
/// a number is 0. `None` if the array is shorter.
fn first_numbers<const N: usize>(doc: &Document, o: Option<&Object>) -> Option<[f64; N]> {
    let arr = doc.get_array(o).filter(|a| a.len() >= N)?;
    Some(std::array::from_fn(|i| {
        number(&doc.resolve(&arr[i])).unwrap_or(0.0)
    }))
}

/// A `[a b c d e f]` matrix; the identity if it is absent or malformed.
pub(crate) fn form_matrix(doc: &Document, o: Option<&Object>) -> Matrix {
    let Some(arr) = doc.get_array(o).filter(|a| a.len() == 6) else {
        return Matrix::IDENTITY;
    };
    let mut v = [0.0; 6];
    for (slot, e) in v.iter_mut().zip(arr.iter()) {
        match number(&doc.resolve(e)) {
            Some(n) => *slot = n,
            None => return Matrix::IDENTITY,
        }
    }
    Matrix {
        a: v[0],
        b: v[1],
        c: v[2],
        d: v[3],
        e: v[4],
        f: v[5],
    }
}

/// Makes the shader of a shading object.
pub(crate) fn new_shader(
    doc: &Document,
    obj: Option<&Object>,
) -> Result<Arc<dyn Shader>, ShadingError> {
    let stream = doc.get_stream(obj);
    let dict = shading_dict(doc, obj).ok_or(ShadingError::NotDict)?;
    let shading_type = doc
        .get_int(dict.get("ShadingType"))
        .ok_or(ShadingError::NoType)?;
    if (4..=7).contains(&shading_type) {
        let Some(stream) = stream else {
            return Err(ShadingError::MeshNotStream(shading_type));
        };
        return crate::mesh::new_mesh_shader(doc, &dict, &stream, shading_type);
    }
    let cs = resolve_shading_cs(doc, dict.get("ColorSpace")).map_err(|source| {
        ShadingError::ColorSpace {
            shading_type,
            source,
        }
    })?;
    let function = |kind: &'static str| -> Result<Option<ColorFn>, ShadingError> {
        // An absent `/Function` is an error, as in Go.
        let obj = dict.get("Function").ok_or(ShadingError::NoFunction(kind))?;
        let f =
            Function::parse(doc, obj).map_err(|source| ShadingError::Function { kind, source })?;
        Ok(Some(ColorFn::Pdf(f)))
    };
    let domain2 = first_numbers::<2>(doc, dict.get("Domain")).unwrap_or([0.0, 1.0]);
    let extend = {
        let arr = doc.get_array(dict.get("Extend"));
        let flag = |i: usize| {
            matches!(
                arr.as_ref().and_then(|a| a.get(i)).map(|e| doc.resolve(e)),
                Some(Object::Boolean(true))
            )
        };
        [flag(0), flag(1)]
    };
    let (geometry, function, domain) = match shading_type {
        1 => {
            let domain =
                first_numbers::<4>(doc, dict.get("Domain")).unwrap_or([0.0, 1.0, 0.0, 1.0]);
            let inv = invert(form_matrix(doc, dict.get("Matrix")));
            (
                Geometry::FunctionBased { domain, inv },
                function("function-based")?,
                [0.0, 0.0],
            )
        }
        2 => {
            let Some(axis) = first_numbers::<4>(doc, dict.get("Coords")) else {
                let len = doc.get_array(dict.get("Coords")).map_or(0, |a| a.len());
                return Err(ShadingError::Coords {
                    kind: "axial",
                    len,
                    want: 4,
                });
            };
            (Geometry::Axial(axis), function("axial")?, domain2)
        }
        3 => {
            let Some(circles) = first_numbers::<6>(doc, dict.get("Coords")) else {
                let len = doc.get_array(dict.get("Coords")).map_or(0, |a| a.len());
                return Err(ShadingError::Coords {
                    kind: "radial",
                    len,
                    want: 6,
                });
            };
            (Geometry::Radial(circles), function("radial")?, domain2)
        }
        other => return Err(ShadingError::UnsupportedType(other)),
    };
    Ok(Arc::new(Shading {
        geometry,
        cs_kind: cs.kind,
        function,
        domain,
        ramp: OnceLock::new(),
        extend,
        spread: SpreadMode::Pad,
        alpha_from_fn: false,
        describe_stops: Vec::new(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ramp() -> RampFn {
        Arc::new(|t| vec![t, 0.0, 1.0 - t, 1.0])
    }

    #[test]
    fn axial_gradient_and_spread() {
        let s = Shading::new_axial([0.0, 0.0, 10.0, 0.0], ramp(), Vec::new(), SpreadMode::Pad);
        assert_eq!(s.color_at(0.0, 5.0), Some(Rgba8::new(0, 0, 255, 255)));
        assert_eq!(s.color_at(10.0, 0.0), Some(Rgba8::new(255, 0, 0, 255)));
        assert_eq!(
            s.color_at(99.0, 0.0),
            Some(Rgba8::new(255, 0, 0, 255)),
            "pad"
        );
        let s = Shading::new_axial(
            [0.0, 0.0, 10.0, 0.0],
            ramp(),
            Vec::new(),
            SpreadMode::Repeat,
        );
        assert_eq!(s.color_at(20.0, 0.0), s.color_at(0.0, 0.0));
        let s = Shading::new_axial(
            [0.0, 0.0, 10.0, 0.0],
            ramp(),
            Vec::new(),
            SpreadMode::Reflect,
        );
        assert_eq!(s.color_at(15.0, 0.0), s.color_at(5.0, 0.0));
        assert!(s.describe().is_some());
    }

    #[test]
    fn radial_gradient() {
        let s = Shading::new_radial(
            [0.0, 0.0, 0.0, 0.0, 0.0, 10.0],
            ramp(),
            Vec::new(),
            SpreadMode::Pad,
        );
        assert_eq!(s.color_at(0.0, 0.0), Some(Rgba8::new(0, 0, 255, 255)));
        assert_eq!(s.color_at(10.0, 0.0), Some(Rgba8::new(255, 0, 0, 255)));
        assert_eq!(s.color_at(0.0, 5.0).map(|c| c.r), Some(128));
    }

    #[test]
    fn inverse_of_the_go_raster_package() {
        let m = Matrix {
            a: 2.0,
            b: 0.0,
            c: 0.0,
            d: 4.0,
            e: 6.0,
            f: 8.0,
        };
        let inv = invert(m).unwrap();
        assert_eq!(inv.apply(6.0, 8.0), (0.0, 0.0));
        assert!(invert(Matrix::scale(1e-7, 1e-7)).is_none());
    }
}
