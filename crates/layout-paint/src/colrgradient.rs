//! The gradient of a colour glyph layer (COLR v1). Port of Go
//! `colrgradient.go`.

use omnidoc_font::{ColorGradient, Extend};
use omnidoc_render::{Rgba8, Shader};

/// A gradient in font units, as a shader in em units.
pub(crate) struct ColorGradientShader<'g> {
    g: &'g ColorGradient,
    upem: f64,
}

impl<'g> ColorGradientShader<'g> {
    /// `None` for a gradient with no stops or with no extent.
    pub fn new(g: &'g ColorGradient, upem: f64) -> Option<Self> {
        let same_point = g.x0 == g.x1 && g.y0 == g.y1;
        let degenerate = if g.radial {
            g.r0 == g.r1 && same_point
        } else {
            same_point
        };
        (!g.stops.is_empty() && upem > 0.0 && !degenerate)
            .then_some(ColorGradientShader { g, upem })
    }

    /// The parameter of a linear gradient at a point. The line p0–p1 is
    /// made perpendicular to p0–p2 first (the rotation point of COLR).
    fn linear_param(&self, x: f64, y: f64) -> f64 {
        let g = self.g;
        let (mut dx, mut dy) = (g.x1 - g.x0, g.y1 - g.y0);
        let (rx, ry) = (g.x2 - g.x0, g.y2 - g.y0);
        if rx != 0.0 || ry != 0.0 {
            let d = rx * dx + ry * dy;
            if d != 0.0 {
                let k = d / (rx * rx + ry * ry);
                dx -= k * rx;
                dy -= k * ry;
            }
        }
        let den = dx * dx + dy * dy;
        if den == 0.0 {
            0.0
        } else {
            ((x - g.x0) * dx + (y - g.y0) * dy) / den
        }
    }

    /// The parameter of a two-circle gradient at a point: the largest `t`
    /// whose circle has the point and a radius of 0 or more.
    fn radial_param(&self, x: f64, y: f64) -> Option<f64> {
        let g = self.g;
        let (cdx, cdy, dr) = (g.x1 - g.x0, g.y1 - g.y0, g.r1 - g.r0);
        let (px, py) = (x - g.x0, y - g.y0);
        let a = cdx * cdx + cdy * cdy - dr * dr;
        let b = px * cdx + py * cdy + g.r0 * dr;
        let c = px * px + py * py - g.r0 * g.r0;
        let valid = |t: f64| g.r0 + t * dr >= 0.0;
        if a.abs() < 1e-9 {
            if b == 0.0 {
                return None;
            }
            let t = c / (2.0 * b);
            return valid(t).then_some(t);
        }
        let disc = b * b - a * c;
        if disc < 0.0 {
            return None;
        }
        let sq = disc.sqrt();
        [(b + sq) / a, (b - sq) / a].into_iter().find(|t| valid(*t))
    }

    fn color_at_offset(&self, t: f64) -> Rgba8 {
        let stops = &self.g.stops;
        let (first, last) = (stops[0], stops[stops.len() - 1]);
        if t <= first.offset {
            return first.color;
        }
        if t >= last.offset {
            return last.color;
        }
        let Some(i) = (1..stops.len()).find(|&i| t <= stops[i].offset) else {
            return last.color;
        };
        let (a, b) = (stops[i - 1], stops[i]);
        let span = b.offset - a.offset;
        if span <= 0.0 {
            return b.color;
        }
        lerp_rgba(a.color, b.color, (t - a.offset) / span)
    }
}

/// A mix of two straight colours, premultiplied for the mix.
fn lerp_rgba(a: Rgba8, b: Rgba8, t: f64) -> Rgba8 {
    let (aa, ba) = (f64::from(a.a) / 255.0, f64::from(b.a) / 255.0);
    let alpha = aa + (ba - aa) * t;
    if alpha <= 0.0 {
        return Rgba8::default();
    }
    let mix = |ca: u8, cb: u8| {
        let (pa, pb) = (f64::from(ca) / 255.0 * aa, f64::from(cb) / 255.0 * ba);
        ((pa + (pb - pa) * t) / alpha * 255.0).clamp(0.0, 255.0) + 0.5
    };
    Rgba8 {
        r: mix(a.r, b.r) as u8,
        g: mix(a.g, b.g) as u8,
        b: mix(a.b, b.b) as u8,
        a: (alpha * 255.0 + 0.5) as u8,
    }
}

impl Shader for ColorGradientShader<'_> {
    fn color_at(&self, x: f64, y: f64) -> Option<Rgba8> {
        let (fx, fy) = (x * self.upem, y * self.upem);
        let t = if self.g.radial {
            self.radial_param(fx, fy)?
        } else {
            self.linear_param(fx, fy)
        };
        let t = if (0.0..=1.0).contains(&t) {
            t
        } else {
            match self.g.extend {
                Extend::Repeat => t - t.floor(),
                Extend::Reflect => {
                    // `math.Mod`: the `%` of Rust is the same operation.
                    let m = t.abs() % 2.0;
                    if m > 1.0 {
                        2.0 - m
                    } else {
                        m
                    }
                }
                Extend::Pad => t.clamp(0.0, 1.0),
            }
        };
        Some(self.color_at_offset(t))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use omnidoc_font::GradientStop;

    // Go TestColrGradientShader*.
    #[test]
    fn linear_and_extend() {
        let stops = vec![
            GradientStop {
                offset: 0.0,
                color: Rgba8::new(255, 0, 0, 255),
            },
            GradientStop {
                offset: 1.0,
                color: Rgba8::new(0, 0, 255, 255),
            },
        ];
        let mut g = ColorGradient {
            x1: 1000.0,
            stops,
            ..Default::default()
        };
        let at = |g: &ColorGradient, x: f64| {
            ColorGradientShader::new(g, 1000.0)
                .unwrap()
                .color_at(x, 0.0)
                .unwrap()
        };
        assert_eq!(at(&g, 0.5), Rgba8::new(128, 0, 128, 255));
        assert_eq!(at(&g, 1.5), Rgba8::new(0, 0, 255, 255));
        g.extend = Extend::Repeat;
        assert_eq!(at(&g, 1.25), Rgba8::new(191, 0, 64, 255));
        g.extend = Extend::Reflect;
        assert_eq!(at(&g, 1.25), Rgba8::new(64, 0, 191, 255));
        g.x1 = 0.0;
        assert!(ColorGradientShader::new(&g, 1000.0).is_none());
    }
}
