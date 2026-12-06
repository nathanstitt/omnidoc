//! Colour glyphs as layers: the COLR table (version 0 and the supported part
//! of version 1) and the CPAL palette. Port of Go `colr.go` and `colrv1.go`.

use omnidoc_render::Rgba8;

/// One layer of a colour glyph: an outline glyph and its fill.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ColorLayer {
    pub gid: u16,
    /// The palette colour (not premultiplied). Not used if `foreground` or
    /// `gradient` is set.
    pub color: Rgba8,
    /// The layer takes the text colour (palette index 0xFFFF).
    pub foreground: bool,
    /// The transform of the layer, in font units; see [`ColorLayer::transform`].
    /// All zero means the identity.
    pub xx: f64,
    pub yx: f64,
    pub xy: f64,
    pub yy: f64,
    pub dx: f64,
    pub dy: f64,
    pub gradient: Option<ColorGradient>,
}

/// A gradient fill of a layer, in font units.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ColorGradient {
    pub radial: bool,
    /// Linear: the points p0, p1 and the rotation point p2. Radial: the two
    /// circle centres (x0, y0) and (x1, y1).
    pub x0: f64,
    pub y0: f64,
    pub x1: f64,
    pub y1: f64,
    pub x2: f64,
    pub y2: f64,
    pub r0: f64,
    pub r1: f64,
    pub stops: Vec<GradientStop>,
    pub extend: Extend,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Extend {
    #[default]
    Pad,
    Repeat,
    Reflect,
}

impl Extend {
    /// The name that Go uses: `pad`, `repeat` or `reflect`.
    pub fn as_str(self) -> &'static str {
        match self {
            Extend::Pad => "pad",
            Extend::Repeat => "repeat",
            Extend::Reflect => "reflect",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GradientStop {
    pub offset: f64,
    pub color: Rgba8,
}

impl ColorLayer {
    /// The transform (xx, yx, xy, yy, dx, dy); the identity for a layer with
    /// no transform.
    pub fn transform(&self) -> [f64; 6] {
        if self.xx == 0.0 && self.yx == 0.0 && self.xy == 0.0 && self.yy == 0.0 {
            return [1.0, 0.0, 0.0, 1.0, self.dx, self.dy];
        }
        [self.xx, self.yx, self.xy, self.yy, self.dx, self.dy]
    }

    /// Reports whether the layer has no transform.
    pub fn is_identity(&self) -> bool {
        [self.xx, self.yx, self.xy, self.yy, self.dx, self.dy] == [0.0; 6]
    }
}

/// A read out of range gives 0, as in Go.
fn be16(b: &[u8], o: usize) -> u16 {
    b.get(o..o + 2)
        .map_or(0, |w| u16::from_be_bytes([w[0], w[1]]))
}

fn be32(b: &[u8], o: usize) -> u32 {
    b.get(o..o + 4)
        .map_or(0, |w| u32::from_be_bytes([w[0], w[1], w[2], w[3]]))
}

fn i16_at(b: &[u8], o: usize) -> f64 {
    f64::from(be16(b, o) as i16)
}

fn within(b: &[u8], off: usize, n: usize) -> bool {
    off.checked_add(n).is_some_and(|end| end <= b.len())
}

#[derive(Debug, Clone)]
pub(crate) struct ColrTable {
    version: u16,
    raw: Vec<u8>,
    base_v0: usize,
    layers_v0: usize,
    num_base: usize,
    num_layers: usize,
    base_list_v1: usize,
    layer_list_v1: usize,
}

/// The first palette of a CPAL table.
#[derive(Debug, Clone)]
pub(crate) struct CpalTable {
    colors: Vec<Rgba8>,
}

impl CpalTable {
    pub(crate) fn parse(b: &[u8]) -> Option<CpalTable> {
        if b.len() < 12 {
            return None;
        }
        let entries = usize::from(be16(b, 2));
        let num_palettes = usize::from(be16(b, 4));
        let num_records = usize::from(be16(b, 6));
        let records = be32(b, 8) as usize;
        if entries == 0 || num_palettes == 0 || !within(b, records, num_records * 4) {
            return None;
        }
        if b.len() < 12 + 2 * num_palettes {
            return None;
        }
        let first = usize::from(be16(b, 12));
        if first + entries > num_records {
            return None;
        }
        // A colour record is B, G, R, A.
        let colors = (0..entries)
            .map(|i| {
                let o = records + (first + i) * 4;
                Rgba8::new(b[o + 2], b[o + 1], b[o], b[o + 3])
            })
            .collect();
        Some(CpalTable { colors })
    }

    fn color_at(&self, i: u16) -> Option<Rgba8> {
        self.colors.get(usize::from(i)).copied()
    }
}

impl ColrTable {
    pub(crate) fn parse(b: &[u8]) -> Option<ColrTable> {
        if b.len() < 14 {
            return None;
        }
        let version = be16(b, 0);
        let num_base = usize::from(be16(b, 2));
        let (base_v0, layers_v0) = (be32(b, 4) as usize, be32(b, 8) as usize);
        let num_layers = usize::from(be16(b, 12));
        if !within(b, base_v0, num_base * 6) || !within(b, layers_v0, num_layers * 4) {
            return None;
        }
        let (mut base_list_v1, mut layer_list_v1) = (0, 0);
        if version >= 1 {
            if b.len() < 30 {
                return None;
            }
            base_list_v1 = be32(b, 14) as usize;
            layer_list_v1 = be32(b, 18) as usize;
        }
        Some(ColrTable {
            version,
            raw: b.to_vec(),
            base_v0,
            layers_v0,
            num_base,
            num_layers,
            base_list_v1,
            layer_list_v1,
        })
    }

    /// The layers of a glyph, bottom layer first. `None` for a glyph with no
    /// colour data and for a paint graph that the layers cannot express
    /// (sweep gradients, composites): the caller then draws the plain
    /// outline.
    pub(crate) fn layers_for(&self, gid: u16, pal: &CpalTable) -> Option<Vec<ColorLayer>> {
        self.layers_at(gid, pal, 0)
    }

    /// `glyph_depth` counts PaintColrGlyph references, so that a glyph that
    /// refers to itself stops. (Go has no such limit and overflows its
    /// stack.)
    fn layers_at(&self, gid: u16, pal: &CpalTable, glyph_depth: usize) -> Option<Vec<ColorLayer>> {
        if let Some(layers) = self.v0_layers(gid, pal) {
            return Some(layers);
        }
        if self.version >= 1 && glyph_depth <= MAX_DEPTH {
            return self.v1_layers(gid, pal, glyph_depth);
        }
        None
    }

    fn v0_layers(&self, gid: u16, pal: &CpalTable) -> Option<Vec<ColorLayer>> {
        let b = &self.raw;
        let (mut lo, mut hi) = (0usize, self.num_base);
        while lo < hi {
            let mid = (lo + hi) / 2;
            let rec = self.base_v0 + mid * 6;
            match be16(b, rec).cmp(&gid) {
                std::cmp::Ordering::Less => lo = mid + 1,
                std::cmp::Ordering::Greater => hi = mid,
                std::cmp::Ordering::Equal => {
                    let first = usize::from(be16(b, rec + 2));
                    let count = usize::from(be16(b, rec + 4));
                    if first + count > self.num_layers || count == 0 {
                        return None;
                    }
                    let layer = |i: usize| {
                        let rec = self.layers_v0 + i * 4;
                        let gid = be16(b, rec);
                        // 0xFFFF is the text colour; an index out of the
                        // palette also falls back to it.
                        match pal.color_at(be16(b, rec + 2)) {
                            Some(color) => ColorLayer {
                                gid,
                                color,
                                ..Default::default()
                            },
                            None => ColorLayer {
                                gid,
                                foreground: true,
                                ..Default::default()
                            },
                        }
                    };
                    return Some((first..first + count).map(layer).collect());
                }
            }
        }
        None
    }

    fn v1_layers(&self, gid: u16, pal: &CpalTable, glyph_depth: usize) -> Option<Vec<ColorLayer>> {
        let off = self.v1_paint_for(gid)?;
        let mut walk = Walk {
            t: self,
            pal,
            out: Vec::new(),
            nodes: 0,
            glyph_depth,
            fill: Rgba8::default(),
            grad: None,
            have_fill: false,
            foreground: false,
            m: Affine::IDENTITY,
        };
        (walk.paint(off, 0) && !walk.out.is_empty()).then_some(walk.out)
    }

    /// The root paint offset of a glyph in the BaseGlyphList.
    fn v1_paint_for(&self, gid: u16) -> Option<usize> {
        let (b, base) = (&self.raw, self.base_list_v1);
        if base == 0 || !within(b, base, 4) {
            return None;
        }
        let n = be32(b, base) as usize;
        if !within(b, base + 4, n.checked_mul(6)?) {
            return None;
        }
        let (mut lo, mut hi) = (0usize, n);
        while lo < hi {
            let mid = (lo + hi) / 2;
            let rec = base + 4 + mid * 6;
            match be16(b, rec).cmp(&gid) {
                std::cmp::Ordering::Less => lo = mid + 1,
                std::cmp::Ordering::Greater => hi = mid,
                // An offset past the end of memory is out of the table (Go
                // adds the two as uint32 and wraps).
                std::cmp::Ordering::Equal => {
                    return base.checked_add(be32(b, rec + 2) as usize);
                }
            }
        }
        None
    }
}

// COLR version 1 paint formats.
const PAINT_COLR_LAYERS: u8 = 1;
const PAINT_SOLID: u8 = 2;
const PAINT_VAR_SOLID: u8 = 3;
const PAINT_LINEAR: u8 = 4;
const PAINT_VAR_LINEAR: u8 = 5;
const PAINT_RADIAL: u8 = 6;
const PAINT_VAR_RADIAL: u8 = 7;
const PAINT_GLYPH: u8 = 10;
const PAINT_COLR_GLYPH: u8 = 11;
const PAINT_TRANSFORM: u8 = 12;
const PAINT_VAR_TRANSFORM: u8 = 13;
const PAINT_TRANSLATE: u8 = 14;
const PAINT_VAR_TRANSLATE: u8 = 15;
const PAINT_SCALE: u8 = 16;

/// The limits of one glyph's paint graph. A graph above them is treated as
/// not expressible.
const MAX_NODES: usize = 512;
const MAX_DEPTH: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq)]
struct Affine {
    xx: f64,
    yx: f64,
    xy: f64,
    yy: f64,
    dx: f64,
    dy: f64,
}

impl Affine {
    const IDENTITY: Affine = Affine {
        xx: 1.0,
        yx: 0.0,
        xy: 0.0,
        yy: 1.0,
        dx: 0.0,
        dy: 0.0,
    };

    /// `self` after `inner`: the inner transform applies to the point first.
    fn mul(self, i: Affine) -> Affine {
        Affine {
            xx: i.xx * self.xx + i.yx * self.xy,
            yx: i.xx * self.yx + i.yx * self.yy,
            xy: i.xy * self.xx + i.yy * self.xy,
            yy: i.xy * self.yx + i.yy * self.yy,
            dx: i.dx * self.xx + i.dy * self.xy + self.dx,
            dy: i.dx * self.yx + i.dy * self.yy + self.dy,
        }
    }
}

struct Walk<'a> {
    t: &'a ColrTable,
    pal: &'a CpalTable,
    out: Vec<ColorLayer>,
    nodes: usize,
    glyph_depth: usize,
    // The fill that the paint subtree gives to the PaintGlyph above it. The
    // four fields are set and kept exactly as in Go: a paint sets some of
    // them and leaves the others.
    fill: Rgba8,
    grad: Option<ColorGradient>,
    have_fill: bool,
    foreground: bool,
    m: Affine,
}

fn f2dot14(v: u16) -> f64 {
    f64::from(v as i16) / 16384.0
}

fn fixed(v: u32) -> f64 {
    f64::from(v as i32) / 65536.0
}

/// A colour with its alpha multiplied by a paint alpha below 1.
fn with_alpha(mut c: Rgba8, alpha: f64) -> Rgba8 {
    if alpha < 1.0 {
        c.a = (f64::from(c.a) * alpha.max(0.0) + 0.5) as u8;
    }
    c
}

impl Walk<'_> {
    /// A signed 24-bit offset at `at`, from the paint at `base`.
    fn offset(&self, base: usize, at: usize) -> Option<usize> {
        let b = &self.t.raw;
        let w = b.get(at..at + 3)?;
        let mut delta = i64::from(w[0]) << 16 | i64::from(w[1]) << 8 | i64::from(w[2]);
        if delta & 0x80_0000 != 0 {
            delta -= 1 << 24;
        }
        let v = base as i64 + delta;
        (v >= 0 && (v as usize) < b.len()).then_some(v as usize)
    }

    /// Like [`Walk::offset`]; a 24-bit value that cannot be read is 0, as in
    /// Go, so the offset is the paint itself.
    fn child(&self, off: usize, at: usize) -> Option<usize> {
        if at + 3 > self.t.raw.len() {
            return Some(off);
        }
        self.offset(off, at)
    }

    fn paint(&mut self, off: usize, depth: usize) -> bool {
        if depth > MAX_DEPTH {
            return false;
        }
        self.nodes += 1;
        if self.nodes > MAX_NODES {
            return false;
        }
        let b = &self.t.raw;
        let Some(&format) = b.get(off) else {
            return false;
        };
        match format {
            PAINT_COLR_LAYERS => self.colr_layers(off, depth),
            PAINT_SOLID | PAINT_VAR_SOLID => {
                // 0xFFFF is the text colour; an index out of the palette also
                // falls back to it.
                match self.pal.color_at(be16(b, off + 1)) {
                    Some(c) => {
                        self.fill = with_alpha(c, f2dot14(be16(b, off + 3)));
                        (self.foreground, self.grad) = (false, None);
                    }
                    None => self.foreground = true,
                }
                self.have_fill = true;
                true
            }
            PAINT_GLYPH => {
                let Some(child) = self.child(off, off + 1) else {
                    return false;
                };
                let gid = be16(b, off + 4);
                let saved = (self.fill, self.foreground, self.have_fill, self.grad.take());
                self.have_fill = false;
                if !self.paint(child, depth + 1) || !self.have_fill {
                    return false;
                }
                let m = self.m;
                self.out.push(ColorLayer {
                    gid,
                    color: self.fill,
                    foreground: self.foreground,
                    gradient: self.grad.take(),
                    xx: m.xx,
                    yx: m.yx,
                    xy: m.xy,
                    yy: m.yy,
                    dx: m.dx,
                    dy: m.dy,
                });
                (self.fill, self.foreground, self.have_fill, self.grad) = saved;
                true
            }
            PAINT_COLR_GLYPH => {
                let Some(sub) = self
                    .t
                    .layers_at(be16(b, off + 1), self.pal, self.glyph_depth + 1)
                else {
                    return false;
                };
                self.nodes += sub.len();
                if self.nodes > MAX_NODES {
                    return false;
                }
                self.out.extend(sub);
                true
            }
            PAINT_TRANSFORM | PAINT_VAR_TRANSFORM => {
                let Some(to) = self.child(off, off + 4).filter(|&to| within(b, to, 24)) else {
                    return false;
                };
                let Some(child) = self.child(off, off + 1) else {
                    return false;
                };
                let v = |i: usize| fixed(be32(b, to + 4 * i));
                self.transformed(
                    Affine {
                        xx: v(0),
                        yx: v(1),
                        xy: v(2),
                        yy: v(3),
                        dx: v(4),
                        dy: v(5),
                    },
                    child,
                    depth,
                )
            }
            PAINT_TRANSLATE | PAINT_VAR_TRANSLATE => {
                let Some(child) = self.child(off, off + 1) else {
                    return false;
                };
                let t = Affine {
                    dx: i16_at(b, off + 4),
                    dy: i16_at(b, off + 6),
                    ..Affine::IDENTITY
                };
                self.transformed(t, child, depth)
            }
            PAINT_SCALE => {
                let Some(child) = self.child(off, off + 1) else {
                    return false;
                };
                let t = Affine {
                    xx: f2dot14(be16(b, off + 4)),
                    yy: f2dot14(be16(b, off + 6)),
                    ..Affine::IDENTITY
                };
                self.transformed(t, child, depth)
            }
            PAINT_LINEAR | PAINT_VAR_LINEAR => {
                let Some((stops, extend)) = self.color_line(off) else {
                    return false;
                };
                let v = |i: usize| i16_at(b, off + 4 + 2 * i);
                self.grad = Some(ColorGradient {
                    x0: v(0),
                    y0: v(1),
                    x1: v(2),
                    y1: v(3),
                    x2: v(4),
                    y2: v(5),
                    stops,
                    extend,
                    ..Default::default()
                });
                (self.have_fill, self.foreground) = (true, false);
                true
            }
            PAINT_RADIAL | PAINT_VAR_RADIAL => {
                let Some((stops, extend)) = self.color_line(off) else {
                    return false;
                };
                self.grad = Some(ColorGradient {
                    radial: true,
                    x0: i16_at(b, off + 4),
                    y0: i16_at(b, off + 6),
                    r0: f64::from(be16(b, off + 8)),
                    x1: i16_at(b, off + 10),
                    y1: i16_at(b, off + 12),
                    r1: f64::from(be16(b, off + 14)),
                    stops,
                    extend,
                    ..Default::default()
                });
                (self.have_fill, self.foreground) = (true, false);
                true
            }
            // Sweep gradients, composites, and the other transforms are not
            // expressible as layers.
            _ => false,
        }
    }

    fn transformed(&mut self, t: Affine, child: usize, depth: usize) -> bool {
        let saved = self.m;
        self.m = saved.mul(t);
        let ok = self.paint(child, depth + 1);
        self.m = saved;
        ok
    }

    /// PaintColrLayers: `count` consecutive paints of the LayerList, bottom
    /// first.
    fn colr_layers(&mut self, off: usize, depth: usize) -> bool {
        let b = &self.t.raw;
        let n = usize::from(b.get(off + 1).copied().unwrap_or(0));
        let first = be32(b, off + 2) as usize;
        let list = self.t.layer_list_v1;
        if list == 0 || !within(b, list, 4) {
            return false;
        }
        if first + n > be32(b, list) as usize {
            return false;
        }
        for i in 0..n {
            let rec = list + 4 + (first + i) * 4;
            if rec + 4 > b.len() {
                return false;
            }
            let Some(paint) = list.checked_add(be32(b, rec) as usize) else {
                return false;
            };
            if !self.paint(paint, depth + 1) {
                return false;
            }
        }
        true
    }

    /// The ColorLine of a gradient paint. A stop that uses the text colour or
    /// a colour out of the palette makes the gradient not expressible.
    fn color_line(&self, off: usize) -> Option<(Vec<GradientStop>, Extend)> {
        let b = &self.t.raw;
        let line = self.child(off, off + 1).filter(|&l| within(b, l, 3))?;
        let extend = match b[line] {
            1 => Extend::Repeat,
            2 => Extend::Reflect,
            _ => Extend::Pad,
        };
        let n = usize::from(be16(b, line + 1));
        if n == 0 || !within(b, line + 3, n * 6) {
            return None;
        }
        let stops = (0..n)
            .map(|i| {
                let r = line + 3 + i * 6;
                let color = self.pal.color_at(be16(b, r + 2))?;
                Some(GradientStop {
                    offset: f2dot14(be16(b, r)),
                    color: with_alpha(color, f2dot14(be16(b, r + 4))),
                })
            })
            .collect::<Option<Vec<_>>>()?;
        Some((stops, extend))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Go TestColorLayerIdentityDefault.
    #[test]
    fn identity_default() {
        let l = ColorLayer::default();
        assert!(l.is_identity());
        assert_eq!(l.transform(), [1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
        let moved = ColorLayer {
            dx: 3.0,
            ..Default::default()
        };
        assert!(!moved.is_identity());
        assert_eq!(moved.transform(), [1.0, 0.0, 0.0, 1.0, 3.0, 0.0]);
    }

    // Go TestMalformedColorTablesDegrade and TestMalformedCPALDegrades.
    #[test]
    fn malformed_tables() {
        assert!(ColrTable::parse(&[0; 13]).is_none());
        assert!(ColrTable::parse(&[0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]).is_none()); // v1, too short
        let mut colr = vec![0u8; 14];
        colr[3] = 9; // 9 base records at offset 0: out of range
        assert!(ColrTable::parse(&colr).is_none());
        assert!(CpalTable::parse(&[0; 11]).is_none());
        assert!(CpalTable::parse(&[0; 14]).is_none()); // no entries
    }

    #[test]
    fn affine_order() {
        let scale = Affine {
            xx: 2.0,
            yy: 2.0,
            ..Affine::IDENTITY
        };
        let shift = Affine {
            dx: 5.0,
            ..Affine::IDENTITY
        };
        // Scale outside, translation inside: the translation is scaled.
        assert_eq!(scale.mul(shift).dx, 10.0);
        assert_eq!(shift.mul(scale).dx, 5.0);
    }
}
