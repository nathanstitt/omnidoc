//! Differential test of the path vertices (`omnidoc_render::vertices`,
//! `bisector`) against Go (parity unit 3). Go
//! `pkg/internal/svg/portvertex_test.go` records the vertices of the path
//! data of the resvg test files and of edge cases:
//!
//!     OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/internal/svg -run TestRecordVertices
//!
//! The recording is in `tests/data`, so the test needs no Go toolchain.

use omnidoc_render::{bisector, vertices, Path, Point, Segment, Vector};
use omnidoc_svg::geom::parse_path_data;

/// PARITY-CONTRACT.md: the tolerance of the coordinates of a path.
const TOLERANCE: f64 = 1e-6;

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> &'a [u8] {
        let (head, tail) = self.0.split_at(n);
        self.0 = tail;
        head
    }
    fn u32(&mut self) -> u32 {
        u32::from_le_bytes(self.take(4).try_into().unwrap())
    }
    fn f64s<const N: usize>(&mut self) -> [f64; N] {
        std::array::from_fn(|_| f64::from_le_bytes(self.take(8).try_into().unwrap()))
    }
}

/// A vertex of Go: the position, the two tangents, and the subpath start
/// flag.
type GoVertex = ([f64; 6], bool);

fn near(a: f64, b: f64) -> bool {
    a == b || (a - b).abs() <= TOLERANCE * a.abs().max(b.abs()).max(1.0)
}

/// Two tangents agree if they have the same direction. An arc of a quarter
/// turn is one cubic or two (rule "arc split"), and the length of the
/// tangent is that of the first control arm.
fn same_direction(a: (f64, f64), b: (f64, f64)) -> bool {
    let unit = |(x, y): (f64, f64)| {
        let l = x.hypot(y);
        if l == 0.0 {
            (0.0, 0.0)
        } else {
            (x / l, y / l)
        }
    };
    let (a, b) = (unit(a), unit(b));
    near(a.0, b.0) && near(a.1, b.1)
}

#[test]
fn path_vertices() {
    let mut r = Reader(include_bytes!("data/svg-vertex-cases.bin"));
    let paths = r.u32();
    let (mut count, mut differences) = (0, Vec::new());
    // The path data, and then the paths that are built from segments.
    let mut cases: Vec<(String, Path, Vec<GoVertex>)> = Vec::new();
    let read_vertices = |r: &mut Reader| -> Vec<GoVertex> {
        (0..r.u32())
            .map(|_| (r.f64s::<6>(), r.take(1)[0] == 1))
            .collect()
    };
    for _ in 0..paths {
        let n = r.u32() as usize;
        let d = std::str::from_utf8(r.take(n)).unwrap();
        cases.push((d.to_string(), parse_path_data(d), read_vertices(&mut r)));
    }
    let built = r.u32();
    for i in 0..built {
        let mut p = Path::default();
        for _ in 0..r.u32() {
            let kind = r.take(1)[0];
            let v = r.f64s::<6>();
            let pt = |i: usize| Point {
                x: v[i],
                y: v[i + 1],
            };
            p.segments.push(match kind & 0x7F {
                0 => Segment::MoveTo(pt(0)),
                1 => Segment::LineTo(pt(0)),
                2 => Segment::CubeTo {
                    c1: pt(0),
                    c2: pt(2),
                    to: pt(4),
                    continuation: kind & 0x80 != 0,
                },
                _ => Segment::Close,
            });
        }
        cases.push((format!("built path {i}"), p, read_vertices(&mut r)));
    }
    for (d, path, want) in &cases {
        let got = vertices(path);
        count += want.len();
        let same = want.len() == got.len()
            && want.iter().zip(&got).all(|((w, start), g)| {
                near(w[0], g.pos.x)
                    && near(w[1], g.pos.y)
                    && same_direction((w[2], w[3]), (g.in_tangent.x, g.in_tangent.y))
                    && same_direction((w[4], w[5]), (g.out_tangent.x, g.out_tangent.y))
                    && *start == g.is_subpath_start
            });
        if !same {
            differences.push(format!(
                "{d:.60?}: go {} vertices, rust {}",
                want.len(),
                got.len()
            ));
        }
    }
    let bisectors = r.u32();
    for _ in 0..bisectors {
        let v = r.f64s::<7>();
        let got = bisector(Vector { x: v[0], y: v[1] }, Vector { x: v[2], y: v[3] });
        if !(near(v[4], got.x) && near(v[5], got.y) && near(v[6], got.angle())) {
            differences.push(format!("bisector {v:?}: rust {got:?}"));
        }
    }
    assert!(r.0.is_empty());
    eprintln!(
        "vertices: {paths} path data strings and {built} built paths ({count} vertices), {bisectors} bisectors, {} differences",
        differences.len()
    );
    for d in differences.iter().take(20) {
        eprintln!("  {d}");
    }
    assert!(differences.is_empty());
    assert!(paths >= 100 && count >= 300);
}
