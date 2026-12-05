//! Native `/Shading` dictionaries for gradients. Port of Go `shading.go`.

use omnidoc_render::{Rgba8, ShadingDesc, ShadingKind, ShadingStop, SpreadMode};

use crate::object::{dict, Dict, Obj};

/// Go `canEmitShading`: why a gradient has no native form, or `None` if it
/// has one. `/Extend` only models pad.
pub(crate) fn cannot_emit(desc: &ShadingDesc) -> Option<&'static str> {
    if desc.stops.len() < 2 {
        return Some("fewer than two stops");
    }
    if desc.spread != SpreadMode::Pad {
        return Some("spread method has no native PDF /Extend equivalent");
    }
    None
}

/// Go `needsAlphaMask`: a stop is not opaque, so the alpha goes in a soft
/// mask (a shading has no alpha).
pub(crate) fn needs_alpha_mask(desc: &ShadingDesc) -> bool {
    desc.stops.iter().any(|s| s.color.a != 0xFF)
}

/// Go `buildShadingDict`: the colours, in DeviceRGB.
pub(crate) fn color_shading(desc: &ShadingDesc) -> Dict {
    shading_with(desc, "DeviceRGB", stitched(&desc.stops, rgb))
}

/// Go `buildAlphaShadingDict`: the alpha of the stops as DeviceGray, with
/// the geometry of the colour shading.
pub(crate) fn alpha_shading(desc: &ShadingDesc) -> Dict {
    shading_with(desc, "DeviceGray", stitched(&desc.stops, alpha))
}

fn shading_with(desc: &ShadingDesc, color_space: &str, function: Dict) -> Dict {
    let n = match desc.kind {
        ShadingKind::Radial => 6,
        ShadingKind::Axial => 4,
    };
    dict([
        ("ColorSpace", Obj::name(color_space)),
        ("Extend", Obj::Array(vec![Obj::Bool(true), Obj::Bool(true)])),
        ("Function", Obj::Dict(function)),
        (
            "ShadingType",
            Obj::Int(if desc.kind == ShadingKind::Radial {
                3
            } else {
                2
            }),
        ),
        (
            "Coords",
            Obj::Array(desc.coords[..n].iter().map(|&c| Obj::Real(c)).collect()),
        ),
    ])
}

/// The smallest interval between two `/Bounds`. Two stops at one offset are
/// a hard break; PDF needs strictly increasing bounds, and a real is written
/// with 4 decimals, so the step must be larger than 1e-4.
const MIN_STOP_SPAN: f64 = 5e-4;

/// Go `buildStitchedFunction`: one linear function for two stops, else a
/// stitching function of one linear function for each pair.
fn stitched(stops: &[ShadingStop], comps: fn(Rgba8) -> Vec<Obj>) -> Dict {
    let n = stops.len();
    if n == 2 {
        return linear(stops[0], stops[1], comps);
    }
    let offsets = spread_offsets(stops);
    let functions = stops
        .windows(2)
        .map(|p| Obj::Dict(linear(p[0], p[1], comps)))
        .collect();
    let bounds = offsets[1..n - 1].iter().map(|&o| Obj::Real(o)).collect();
    let encode = (0..n - 1)
        .flat_map(|_| [Obj::Real(0.0), Obj::Real(1.0)])
        .collect();
    dict([
        ("FunctionType", Obj::Int(3)),
        ("Domain", Obj::Array(vec![Obj::Real(0.0), Obj::Real(1.0)])),
        ("Functions", Obj::Array(functions)),
        ("Bounds", Obj::Array(bounds)),
        ("Encode", Obj::Array(encode)),
    ])
}

/// Go `exponentialFunc` with N = 1.
fn linear(c0: ShadingStop, c1: ShadingStop, comps: fn(Rgba8) -> Vec<Obj>) -> Dict {
    dict([
        ("FunctionType", Obj::Int(2)),
        ("Domain", Obj::Array(vec![Obj::Real(0.0), Obj::Real(1.0)])),
        ("C0", Obj::Array(comps(c0.color))),
        ("C1", Obj::Array(comps(c1.color))),
        ("N", Obj::Int(1)),
    ])
}

fn rgb(c: Rgba8) -> Vec<Obj> {
    [c.r, c.g, c.b]
        .iter()
        .map(|&v| Obj::Real(f64::from(v) / 255.0))
        .collect()
}

fn alpha(c: Rgba8) -> Vec<Obj> {
    vec![Obj::Real(f64::from(c.a) / 255.0)]
}

/// Go `spreadOffsets`: the offsets made strictly increasing and inside
/// `(0, 1)`: a forward pass moves a stop past its predecessor, and a
/// backward pass pulls the stops that went past 1 back.
fn spread_offsets(stops: &[ShadingStop]) -> Vec<f64> {
    let mut out: Vec<f64> = Vec::with_capacity(stops.len());
    for s in stops {
        let v = match out.last() {
            Some(&prev) if s.offset <= prev + MIN_STOP_SPAN => prev + MIN_STOP_SPAN,
            _ => s.offset,
        };
        out.push(v);
    }
    let mut ceiling = 1.0;
    for v in out.iter_mut().rev() {
        if *v >= ceiling {
            *v = ceiling - MIN_STOP_SPAN;
        }
        ceiling = *v;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stop(offset: f64) -> ShadingStop {
        ShadingStop {
            offset,
            color: Rgba8 {
                r: 0,
                g: 0,
                b: 0,
                a: 255,
            },
        }
    }

    #[test]
    fn offsets_increase_inside_the_domain() {
        let o = spread_offsets(&[stop(0.0), stop(1.0), stop(1.0), stop(1.0)]);
        assert!(o.windows(2).all(|p| p[0] < p[1]));
        assert!(o[2] < 1.0);
        let o = spread_offsets(&[stop(0.0), stop(0.5), stop(0.5), stop(1.0)]);
        assert_eq!(o[2], 0.5 + MIN_STOP_SPAN);
    }

    #[test]
    fn emit_rules() {
        let mut d = ShadingDesc {
            kind: ShadingKind::Axial,
            coords: [0.0; 6],
            stops: vec![stop(0.0)],
            spread: SpreadMode::Pad,
        };
        assert!(cannot_emit(&d).is_some());
        d.stops.push(stop(1.0));
        assert!(cannot_emit(&d).is_none());
        assert!(!needs_alpha_mask(&d));
        d.spread = SpreadMode::Repeat;
        assert!(cannot_emit(&d).is_some());
    }
}
