//! Mesh shadings (types 4 to 7) as triangles with a colour at each vertex.
//! Port of Go `shading_mesh.go`. A patch (types 6 and 7) is drawn from its
//! four corners only, as a bilinear grid of 10 by 10 cells.

use std::sync::Arc;

use omnidoc_function::Function;
use omnidoc_pdf::{number, Dict, Document, Stream};
use omnidoc_render::{Rgba8, Shader};

use crate::image::{components_to_rgba, resolve_shading_cs, CsKind};
use crate::shading::ShadingError;

#[derive(Debug, Clone, Copy, Default)]
struct Vertex {
    x: f64,
    y: f64,
    c: Rgba8,
}

type Triangle = [Vertex; 3];

pub(crate) struct MeshShading {
    triangles: Vec<Triangle>,
}

fn lerp8(v: f64) -> u8 {
    if v <= 0.0 {
        0
    } else if v >= 255.0 {
        255
    } else {
        (v + 0.5) as u8
    }
}

impl Shader for MeshShading {
    /// The colour of the first triangle that has the point.
    fn color_at(&self, x: f64, y: f64) -> Option<Rgba8> {
        self.triangles.iter().find_map(|t| {
            let [a, b, c] = t;
            let d = (b.y - c.y) * (a.x - c.x) + (c.x - b.x) * (a.y - c.y);
            if d.abs() < 1e-12 {
                return None; // a triangle with no area
            }
            let l0 = ((b.y - c.y) * (x - c.x) + (c.x - b.x) * (y - c.y)) / d;
            let l1 = ((c.y - a.y) * (x - c.x) + (a.x - c.x) * (y - c.y)) / d;
            let l2 = 1.0 - l0 - l1;
            const EPS: f64 = -1e-6;
            if l0 < EPS || l1 < EPS || l2 < EPS {
                return None;
            }
            let ch = |p: u8, q: u8, r: u8| {
                lerp8(l0 * f64::from(p) + l1 * f64::from(q) + l2 * f64::from(r))
            };
            Some(Rgba8::new(
                ch(a.c.r, b.c.r, c.c.r),
                ch(a.c.g, b.c.g, c.c.g),
                ch(a.c.b, b.c.b, c.c.b),
                255,
            ))
        })
    }
}

struct Decoder<'a> {
    data: &'a [u8],
    cs_kind: CsKind,
    function: Option<Function>,
    bits_coord: u32,
    bits_comp: u32,
    bits_flag: u32,
    /// Colour components of a vertex: 1 with a `/Function`.
    n_comps: usize,
    /// `/Decode`: `xmin xmax ymin ymax c0min c0max ...`.
    decode: Vec<f64>,
    byte_pos: usize,
    bit_pos: u32,
}

impl Decoder<'_> {
    /// Reads `n` bits, MSB first. Past the end of the data a bit is 0.
    fn read_bits(&mut self, n: u32) -> u32 {
        let mut v = 0u32;
        for _ in 0..n {
            let bit = self
                .data
                .get(self.byte_pos)
                .map_or(0, |b| (b >> (7 - self.bit_pos)) & 1);
            v = v << 1 | u32::from(bit);
            self.bit_pos += 1;
            if self.bit_pos == 8 {
                (self.bit_pos, self.byte_pos) = (0, self.byte_pos + 1);
            }
        }
        v
    }

    fn align(&mut self) {
        if self.bit_pos != 0 {
            (self.bit_pos, self.byte_pos) = (0, self.byte_pos + 1);
        }
    }

    fn at_end(&self) -> bool {
        self.byte_pos >= self.data.len()
    }

    fn read_scaled(&mut self, bits: u32, di: usize) -> f64 {
        let raw = self.read_bits(bits);
        let t = f64::from(raw) / ((1u64 << bits) - 1) as f64;
        let (lo, hi) = (self.decode[di], self.decode[di + 1]);
        lo + t * (hi - lo)
    }

    fn read_color(&mut self) -> Rgba8 {
        let mut comps: Vec<f64> = (0..self.n_comps)
            .map(|i| self.read_scaled(self.bits_comp, 4 + 2 * i))
            .collect();
        if let Some(f) = &self.function {
            comps = f.eval(&comps);
        }
        Rgba8 {
            a: 0xFF,
            ..components_to_rgba(self.cs_kind, &comps)
        }
    }

    fn read_point(&mut self) -> (f64, f64) {
        let x = self.read_scaled(self.bits_coord, 0);
        (x, self.read_scaled(self.bits_coord, 2))
    }

    fn read_vertex(&mut self) -> Vertex {
        let (x, y) = self.read_point();
        Vertex {
            x,
            y,
            c: self.read_color(),
        }
    }

    /// Type 4: free-form triangles. Flag 0 starts a triangle of three
    /// vertices; flag 1 and 2 share an edge with the triangle before.
    fn decode_type4(&mut self) -> Vec<Triangle> {
        let mut tris = Vec::new();
        let mut cur = [Vertex::default(); 3];
        let mut pending = 0;
        while !self.at_end() {
            let flag = self.read_bits(self.bits_flag);
            let v = self.read_vertex();
            self.align();
            if flag == 0 {
                cur[pending] = v;
                pending += 1;
                if pending == 3 {
                    tris.push(cur);
                    pending = 0;
                }
                continue;
            }
            if tris.is_empty() {
                continue;
            }
            cur = if flag == 1 {
                [cur[1], cur[2], v]
            } else {
                [cur[0], cur[2], v]
            };
            tris.push(cur);
            pending = 0;
        }
        tris
    }

    /// Type 5: a lattice of rows.
    fn decode_type5(&mut self, vertices_per_row: usize) -> Vec<Triangle> {
        let mut rows: Vec<Vec<Vertex>> = Vec::new();
        while !self.at_end() {
            let mut row = Vec::with_capacity(vertices_per_row.min(4096));
            while row.len() < vertices_per_row && !self.at_end() {
                row.push(self.read_vertex());
            }
            self.align();
            if row.len() == vertices_per_row {
                rows.push(row);
            }
        }
        let mut tris = Vec::new();
        for pair in rows.windows(2) {
            for c in 0..vertices_per_row - 1 {
                let (a, b, cc, d) = (pair[0][c], pair[0][c + 1], pair[1][c], pair[1][c + 1]);
                tris.extend([[a, b, cc], [b, d, cc]]);
            }
        }
        tris
    }

    /// Types 6 and 7: patches of 12 or 16 control points.
    fn decode_patches(&mut self, shading_type: i64) -> Vec<Triangle> {
        let n_ctrl = if shading_type == 7 { 16 } else { 12 };
        let mut tris = Vec::new();
        let mut prev: Option<[Vertex; 4]> = None;
        while !self.at_end() {
            let flag = self.read_bits(self.bits_flag);
            // With a flag that is not 0, one edge (4 points, 2 colours)
            // comes from the patch before.
            let (new_points, new_colors) = if flag != 0 {
                (n_ctrl - 4, 2)
            } else {
                (n_ctrl, 4)
            };
            let points: Vec<(f64, f64)> = (0..new_points).map(|_| self.read_point()).collect();
            let colors: Vec<Rgba8> = (0..new_colors).map(|_| self.read_color()).collect();
            self.align();
            let corner = |p: (f64, f64), c: Rgba8| Vertex { x: p.0, y: p.1, c };
            let corners = if flag == 0 {
                std::array::from_fn(|i| corner(points[[0, 3, 6, 9][i]], colors[i]))
            } else {
                let Some(prev) = prev else { break };
                let n = points.len();
                [
                    prev[1],
                    prev[2],
                    corner(points[n - 2], colors[0]),
                    corner(points[n - 1], colors[1]),
                ]
            };
            tris.extend(tessellate_patch(&corners));
            prev = Some(corners);
        }
        tris
    }
}

const PATCH_GRID: usize = 10;

fn tessellate_patch(c: &[Vertex; 4]) -> Vec<Triangle> {
    let bilinear = |p0: f64, p1: f64, p2: f64, p3: f64, u: f64, v: f64| {
        (p0 * (1.0 - u) + p1 * u) * (1.0 - v) + (p3 * (1.0 - u) + p2 * u) * v
    };
    let at = |u: f64, v: f64| {
        let ch = |get: fn(&Rgba8) -> u8| {
            lerp8(bilinear(
                f64::from(get(&c[0].c)),
                f64::from(get(&c[1].c)),
                f64::from(get(&c[2].c)),
                f64::from(get(&c[3].c)),
                u,
                v,
            ))
        };
        Vertex {
            x: bilinear(c[0].x, c[1].x, c[2].x, c[3].x, u, v),
            y: bilinear(c[0].y, c[1].y, c[2].y, c[3].y, u, v),
            c: Rgba8::new(ch(|c| c.r), ch(|c| c.g), ch(|c| c.b), 255),
        }
    };
    let step = 1.0 / PATCH_GRID as f64;
    let mut tris = Vec::with_capacity(PATCH_GRID * PATCH_GRID * 2);
    for i in 0..PATCH_GRID {
        for j in 0..PATCH_GRID {
            let (u0, v0) = (i as f64 * step, j as f64 * step);
            let (u1, v1) = (u0 + step, v0 + step);
            let (a, b, cc, d) = (at(u0, v0), at(u1, v0), at(u1, v1), at(u0, v1));
            tris.extend([[a, b, cc], [a, cc, d]]);
        }
    }
    tris
}

pub(crate) fn new_mesh_shader(
    doc: &Document,
    dict: &Dict,
    stream: &Stream,
    shading_type: i64,
) -> Result<Arc<dyn Shader>, ShadingError> {
    let (data, _) = doc
        .decoded_stream(stream)
        .map_err(ShadingError::MeshStream)?;
    let cs = resolve_shading_cs(doc, dict.get("ColorSpace")).map_err(|source| {
        ShadingError::ColorSpace {
            shading_type,
            source,
        }
    })?;
    let function = match dict.get("Function") {
        Some(obj) => Some(
            Function::parse(doc, obj).map_err(|source| ShadingError::Function {
                kind: "mesh",
                source,
            })?,
        ),
        None => None,
    };
    let int = |key: &str| doc.get_int(dict.get(key)).unwrap_or(0);
    let (bits_coord, bits_comp, bits_flag) = (
        int("BitsPerCoordinate"),
        int("BitsPerComponent"),
        int("BitsPerFlag"),
    );
    if !(1..=32).contains(&bits_coord) || !(1..=16).contains(&bits_comp) {
        return Err(ShadingError::MeshBits {
            coord: bits_coord,
            comp: bits_comp,
        });
    }
    let n_comps = match (&function, cs.kind) {
        (Some(_), _) | (None, CsKind::Gray) => 1,
        (None, CsKind::Cmyk) => 4,
        (None, _) => 3,
    };
    let decode: Vec<f64> = doc
        .get_array(dict.get("Decode"))
        .map(|a| {
            a.iter()
                .map(|e| number(&doc.resolve(e)).unwrap_or(0.0))
                .collect()
        })
        .unwrap_or_default();
    if decode.len() < 4 + 2 * n_comps {
        return Err(ShadingError::MeshDecode {
            len: decode.len(),
            want: 4 + 2 * n_comps,
        });
    }
    let mut decoder = Decoder {
        data: &data,
        cs_kind: cs.kind,
        function,
        bits_coord: bits_coord as u32,
        bits_comp: bits_comp as u32,
        // A flag is 2 bits in a valid file. Go reads the count that the file
        // gives; a value out of 0..=32 would not end, so it is limited here.
        bits_flag: bits_flag.clamp(0, 32) as u32,
        n_comps,
        decode,
        byte_pos: 0,
        bit_pos: 0,
    };
    let triangles = match shading_type {
        4 => decoder.decode_type4(),
        5 => {
            let vpr = int("VerticesPerRow");
            if vpr < 2 {
                return Err(ShadingError::VerticesPerRow(vpr));
            }
            decoder.decode_type5(vpr as usize)
        }
        6 | 7 => decoder.decode_patches(shading_type),
        other => return Err(ShadingError::UnsupportedType(other)),
    };
    if triangles.is_empty() {
        return Err(ShadingError::NoTriangles);
    }
    Ok(Arc::new(MeshShading { triangles }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn triangle_colors() {
        let v = |x, y, r| Vertex {
            x,
            y,
            c: Rgba8::new(r, 0, 0, 255),
        };
        let mesh = MeshShading {
            triangles: vec![[v(0.0, 0.0, 0), v(10.0, 0.0, 255), v(0.0, 10.0, 0)]],
        };
        assert_eq!(mesh.color_at(0.0, 0.0), Some(Rgba8::new(0, 0, 0, 255)));
        assert_eq!(mesh.color_at(10.0, 0.0), Some(Rgba8::new(255, 0, 0, 255)));
        assert_eq!(mesh.color_at(5.0, 0.0).map(|c| c.r), Some(128));
        assert_eq!(mesh.color_at(9.0, 9.0), None);
    }

    #[test]
    fn patch_grid() {
        let v = |x, y| Vertex {
            x,
            y,
            c: Rgba8::new(10, 20, 30, 255),
        };
        let tris = tessellate_patch(&[v(0.0, 0.0), v(10.0, 0.0), v(10.0, 10.0), v(0.0, 10.0)]);
        assert_eq!(tris.len(), 200);
        assert_eq!(tris[0][0].c, Rgba8::new(10, 20, 30, 255));
    }
}
