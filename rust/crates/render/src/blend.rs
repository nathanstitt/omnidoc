//! PDF (ISO 32000-1 §11.3.5) blend functions. A blend gives a blended source
//! color `B(Cd, Cs)` from the backdrop and source colors; the caller then
//! composites it over the backdrop with the source coverage. The functions are
//! channel math on `[0,1]` values with no alpha.
//!
//! They are here, not in a backend, because the raster compositor and the SVG
//! `<feBlend>` primitive use the same set and must not drift.

/// A separable blend: one destination and one source channel to one result.
pub type SeparableBlend = fn(cd: f64, cs: f64) -> f64;

/// A non-separable blend on RGB triples.
pub type NonSeparableBlend = fn(dst: [f64; 3], src: [f64; 3]) -> [f64; 3];

/// A PDF `/BM` blend mode. `Normal` is source-over.
///
/// Go passes the mode as a string and each backend treats an unknown name as
/// source-over. Here the name is parsed one time at the boundary
/// ([`BlendMode::from_pdf_name`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub enum BlendMode {
    #[default]
    Normal,
    Multiply,
    Screen,
    Overlay,
    Darken,
    Lighten,
    ColorDodge,
    ColorBurn,
    HardLight,
    SoftLight,
    Difference,
    Exclusion,
    Hue,
    Saturation,
    Color,
    Luminosity,
}

impl BlendMode {
    /// Parses a PDF `/BM` name. `""` and `"Normal"` give `Normal`. An unknown
    /// name gives `None`; use `unwrap_or_default()` for the Go behaviour
    /// (source-over).
    pub fn from_pdf_name(name: &str) -> Option<BlendMode> {
        Some(match name {
            "" | "Normal" => BlendMode::Normal,
            "Multiply" => BlendMode::Multiply,
            "Screen" => BlendMode::Screen,
            "Overlay" => BlendMode::Overlay,
            "Darken" => BlendMode::Darken,
            "Lighten" => BlendMode::Lighten,
            "ColorDodge" => BlendMode::ColorDodge,
            "ColorBurn" => BlendMode::ColorBurn,
            "HardLight" => BlendMode::HardLight,
            "SoftLight" => BlendMode::SoftLight,
            "Difference" => BlendMode::Difference,
            "Exclusion" => BlendMode::Exclusion,
            "Hue" => BlendMode::Hue,
            "Saturation" => BlendMode::Saturation,
            "Color" => BlendMode::Color,
            "Luminosity" => BlendMode::Luminosity,
            _ => return None,
        })
    }

    pub fn pdf_name(self) -> &'static str {
        match self {
            BlendMode::Normal => "Normal",
            BlendMode::Multiply => "Multiply",
            BlendMode::Screen => "Screen",
            BlendMode::Overlay => "Overlay",
            BlendMode::Darken => "Darken",
            BlendMode::Lighten => "Lighten",
            BlendMode::ColorDodge => "ColorDodge",
            BlendMode::ColorBurn => "ColorBurn",
            BlendMode::HardLight => "HardLight",
            BlendMode::SoftLight => "SoftLight",
            BlendMode::Difference => "Difference",
            BlendMode::Exclusion => "Exclusion",
            BlendMode::Hue => "Hue",
            BlendMode::Saturation => "Saturation",
            BlendMode::Color => "Color",
            BlendMode::Luminosity => "Luminosity",
        }
    }

    /// The channel function of a separable mode. `None` for `Normal` and the
    /// non-separable modes.
    pub fn separable(self) -> Option<SeparableBlend> {
        Some(match self {
            BlendMode::Multiply => |cd, cs| cd * cs,
            BlendMode::Screen => |cd, cs| cd + cs - cd * cs,
            // Overlay(b, s) = HardLight(s, b)
            BlendMode::Overlay => |cd, cs| hard_light(cs, cd),
            BlendMode::Darken => go_min,
            BlendMode::Lighten => go_max,
            BlendMode::ColorDodge => color_dodge,
            BlendMode::ColorBurn => color_burn,
            BlendMode::HardLight => hard_light,
            BlendMode::SoftLight => soft_light,
            BlendMode::Difference => |cd, cs| (cd - cs).abs(),
            BlendMode::Exclusion => |cd, cs| cd + cs - 2.0 * cd * cs,
            _ => return None,
        })
    }

    /// The function of a non-separable mode. `None` for all other modes.
    pub fn non_separable(self) -> Option<NonSeparableBlend> {
        Some(match self {
            BlendMode::Hue => |dst, src| set_lum(set_sat(src, sat(dst)), lum(dst)),
            BlendMode::Saturation => |dst, src| set_lum(set_sat(dst, sat(src)), lum(dst)),
            BlendMode::Color => |dst, src| set_lum(src, lum(dst)),
            BlendMode::Luminosity => |dst, src| set_lum(dst, lum(src)),
            _ => return None,
        })
    }
}

// Go's math.Min/Max return NaN if an argument is NaN; f64::min/max return the
// other argument. These keep the Go result.
fn go_min(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else {
        a.min(b)
    }
}

fn go_max(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else {
        a.max(b)
    }
}

fn color_dodge(cd: f64, cs: f64) -> f64 {
    if cd == 0.0 {
        0.0
    } else if cs == 1.0 {
        1.0
    } else {
        go_min(1.0, cd / (1.0 - cs))
    }
}

fn color_burn(cd: f64, cs: f64) -> f64 {
    if cd == 1.0 {
        1.0
    } else if cs == 0.0 {
        0.0
    } else {
        1.0 - go_min(1.0, (1.0 - cd) / cs)
    }
}

fn hard_light(cd: f64, cs: f64) -> f64 {
    if cs <= 0.5 {
        cd * (2.0 * cs)
    } else {
        cd + (2.0 * cs - 1.0) - cd * (2.0 * cs - 1.0)
    }
}

fn soft_light(cd: f64, cs: f64) -> f64 {
    if cs <= 0.5 {
        return cd - (1.0 - 2.0 * cs) * cd * (1.0 - cd);
    }
    let d = if cd <= 0.25 {
        ((16.0 * cd - 12.0) * cd + 4.0) * cd
    } else {
        cd.sqrt()
    };
    cd + (2.0 * cs - 1.0) * (d - cd)
}

// --- Non-separable helpers (PDF §11.3.5.3) ---

fn lum(c: [f64; 3]) -> f64 {
    0.3 * c[0] + 0.59 * c[1] + 0.11 * c[2]
}

fn clip_color(mut c: [f64; 3]) -> [f64; 3] {
    let l = lum(c);
    let n = go_min(c[0], go_min(c[1], c[2]));
    let x = go_max(c[0], go_max(c[1], c[2]));
    if n < 0.0 {
        for v in &mut c {
            *v = l + (*v - l) * l / (l - n);
        }
    }
    if x > 1.0 {
        for v in &mut c {
            *v = l + (*v - l) * (1.0 - l) / (x - l);
        }
    }
    c
}

fn set_lum(c: [f64; 3], l: f64) -> [f64; 3] {
    let d = l - lum(c);
    clip_color([c[0] + d, c[1] + d, c[2] + d])
}

fn sat(c: [f64; 3]) -> f64 {
    go_max(c[0], go_max(c[1], c[2])) - go_min(c[0], go_min(c[1], c[2]))
}

/// Sets the saturation of `c` to `s` and keeps the channel order (PDF SetSat).
fn set_sat(c: [f64; 3], s: f64) -> [f64; 3] {
    let mut idx = [0usize, 1, 2];
    if c[idx[0]] > c[idx[1]] {
        idx.swap(0, 1);
    }
    if c[idx[1]] > c[idx[2]] {
        idx.swap(1, 2);
    }
    if c[idx[0]] > c[idx[1]] {
        idx.swap(0, 1);
    }
    let [lo, mid, hi] = idx;
    let mut out = [0.0; 3];
    if c[hi] > c[lo] {
        out[mid] = (c[mid] - c[lo]) * s / (c[hi] - c[lo]);
        out[hi] = s;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_round_trip() {
        for name in [
            "Normal",
            "Multiply",
            "Screen",
            "Overlay",
            "Darken",
            "Lighten",
            "ColorDodge",
            "ColorBurn",
            "HardLight",
            "SoftLight",
            "Difference",
            "Exclusion",
            "Hue",
            "Saturation",
            "Color",
            "Luminosity",
        ] {
            assert_eq!(BlendMode::from_pdf_name(name).unwrap().pdf_name(), name);
        }
        assert_eq!(BlendMode::from_pdf_name(""), Some(BlendMode::Normal));
        assert_eq!(BlendMode::from_pdf_name("Bogus"), None);
    }

    #[test]
    fn each_mode_is_in_one_table_only() {
        assert!(BlendMode::Normal.separable().is_none());
        assert!(BlendMode::Normal.non_separable().is_none());
        assert!(BlendMode::Multiply.separable().is_some());
        assert!(BlendMode::Multiply.non_separable().is_none());
        assert!(BlendMode::Hue.separable().is_none());
        assert!(BlendMode::Hue.non_separable().is_some());
    }

    #[test]
    fn separable_values() {
        let f = |m: BlendMode, cd, cs| m.separable().unwrap()(cd, cs);
        assert_eq!(f(BlendMode::Multiply, 0.5, 0.5), 0.25);
        assert_eq!(f(BlendMode::Screen, 0.5, 0.5), 0.75);
        assert_eq!(f(BlendMode::ColorDodge, 0.0, 1.0), 0.0);
        assert_eq!(f(BlendMode::ColorDodge, 0.5, 1.0), 1.0);
        assert_eq!(f(BlendMode::ColorBurn, 1.0, 0.0), 1.0);
        assert_eq!(f(BlendMode::ColorBurn, 0.5, 0.0), 0.0);
        assert_eq!(f(BlendMode::Overlay, 0.25, 0.5), 0.25);
        assert_eq!(f(BlendMode::HardLight, 0.5, 0.25), 0.25);
    }

    #[test]
    fn luminosity_of_gray_keeps_source_lum() {
        let out = BlendMode::Luminosity.non_separable().unwrap()([0.2, 0.2, 0.2], [0.8, 0.8, 0.8]);
        for v in out {
            assert!((v - 0.8).abs() < 1e-12);
        }
    }
}
