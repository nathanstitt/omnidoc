//! Differential test of the SVG geometry functions against Go (parity
//! unit 3). Go `pkg/internal/svg/portgeom_test.go` records numbers,
//! lengths, angles, transforms, viewBox matrices, path data and shape
//! outlines for the attribute values of the resvg test files and for edge
//! cases:
//!
//!     OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/internal/svg -run TestRecordGeometry
//!
//! The recording is in `tests/data`, so the test needs no Go toolchain.

use std::collections::BTreeMap;

use omnidoc_render::{Matrix, Path, Segment};
use omnidoc_svg::geom::*;

/// Go has its own `sin`, `cos`, `tan` and `acos`; the port uses `libm`.
const TOLERANCE: f64 = 1e-9;

/// The tolerance of the coordinates of a path. The centre of an arc whose
/// radii are too small (and are made larger) is the square root of a
/// rounding residue, so the last bits of the input decide 1e-8 of the
/// result. Go fuses a multiply and an add on arm64, and not on amd64.
const PATH_TOLERANCE: f64 = 1e-6;

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> &'a [u8] {
        let (head, tail) = self.0.split_at(n);
        self.0 = tail;
        head
    }
    fn u8(&mut self) -> u8 {
        self.take(1)[0]
    }
    fn flag(&mut self) -> bool {
        self.u8() != 0
    }
    fn u32(&mut self) -> u32 {
        u32::from_le_bytes(self.take(4).try_into().unwrap())
    }
    fn f64(&mut self) -> f64 {
        f64::from_le_bytes(self.take(8).try_into().unwrap())
    }
    fn f64s(&mut self, n: usize) -> Vec<f64> {
        (0..n).map(|_| self.f64()).collect()
    }
    fn text(&mut self) -> &'a str {
        let n = self.u32() as usize;
        std::str::from_utf8(self.take(n)).expect("the attribute values are UTF-8")
    }
    /// A path as numbers: for each segment its kind and its coordinates.
    /// `None` for no path.
    fn path(&mut self) -> Option<Vec<f64>> {
        let n = self.u32() as i32;
        if n < 0 {
            return None;
        }
        let mut out = Vec::new();
        for _ in 0..n {
            let kind = self.u8();
            out.push(f64::from(kind));
            let coords = match kind & 0x7F {
                0 | 1 => 2,
                2 => 6,
                _ => 0,
            };
            out.extend(self.f64s(coords));
        }
        Some(out)
    }
}

fn path_numbers(p: &Path) -> Vec<f64> {
    let mut out = Vec::new();
    for s in &p.segments {
        match *s {
            Segment::MoveTo(pt) => out.extend([0.0, pt.x, pt.y]),
            Segment::LineTo(pt) => out.extend([1.0, pt.x, pt.y]),
            Segment::CubeTo {
                c1,
                c2,
                to,
                continuation,
            } => {
                out.extend([
                    if continuation { 130.0 } else { 2.0 },
                    c1.x,
                    c1.y,
                    c2.x,
                    c2.y,
                    to.x,
                    to.y,
                ]);
            }
            Segment::Close => out.push(3.0),
        }
    }
    out
}

fn near(a: f64, b: f64) -> bool {
    a == b
        || (a.is_nan() && b.is_nan())
        || (a - b).abs() <= TOLERANCE * a.abs().max(b.abs()).max(1.0)
}

fn same_path(go: &[f64], rust: &[f64]) -> bool {
    let near =
        |a: f64, b: f64| a == b || (a - b).abs() <= PATH_TOLERANCE * a.abs().max(b.abs()).max(1.0);
    go.len() == rust.len() && go.iter().zip(rust).all(|(a, b)| near(*a, *b))
}

/// The vertices of a path: the kind and the end point of each segment
/// that is not a continuation.
fn vertices(numbers: &[f64]) -> Vec<f64> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < numbers.len() {
        let kind = numbers[i] as u8;
        let coords: usize = match kind & 0x7F {
            0 | 1 => 2,
            2 => 6,
            _ => 0,
        };
        if kind & 0x80 == 0 {
            out.push(f64::from(kind));
            out.extend(&numbers[i + 1 + coords.saturating_sub(2)..i + 1 + coords]);
        }
        i += 1 + coords;
    }
    out
}

/// Named rule: an arc of a quarter turn within rounding is one cubic or
/// two, by the last bit of its sweep (Go on arm64 fuses a multiply and an
/// add). The two paths have the same vertices.
fn same_but_arc_split(go: &[f64], rust: &[f64]) -> bool {
    go.len() != rust.len() && same_path(&vertices(go), &vertices(rust))
}

fn counted_arc_split(go: &[f64], rust: &[f64], count: &mut usize) -> bool {
    let split = same_but_arc_split(go, rust);
    *count += usize::from(split);
    split
}

fn same(go: &[f64], rust: &[f64]) -> bool {
    go.len() == rust.len() && go.iter().zip(rust).all(|(a, b)| near(*a, *b))
}

fn matrix(m: Matrix) -> [f64; 6] {
    [m.a, m.b, m.c, m.d, m.e, m.f]
}

#[test]
fn geometry() {
    let file = include_bytes!("data/svg-geometry-cases.bin");
    let mut r = Reader(file);
    assert_eq!(r.take(6), b"OSGV1\0");
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    let mut differences = Vec::new();
    let mut arc_split = 0usize;
    loop {
        let op = r.u8();
        let (name, difference) = match op {
            0 => break,
            1 => {
                let s = r.text();
                let (ok, n, has_list) = (r.flag(), r.f64(), r.flag());
                let count = r.u32() as usize;
                let list = r.f64s(count);
                let go = (ok.then_some(n), has_list.then_some(list));
                let rust = (parse_number(s), parse_number_list(s));
                (
                    "number",
                    (go != rust).then(|| format!("{s:?}: go {go:?}, rust {rust:?}")),
                )
            }
            2 => {
                let (s, reference) = (r.text(), r.f64());
                let (ok, n) = (r.flag(), r.f64());
                let (go, rust) = (ok.then_some(n), parse_length(s, reference));
                let equal = match (go, rust) {
                    (Some(a), Some(b)) => near(a, b),
                    (None, None) => true,
                    _ => false,
                };
                (
                    "length",
                    (!equal).then(|| format!("{s:?}: go {go:?}, rust {rust:?}")),
                )
            }
            3 => {
                let s = r.text();
                let (ok, n) = (r.flag(), r.f64());
                let (go, rust) = (ok.then_some(n), parse_angle(s));
                let equal = match (go, rust) {
                    (Some(a), Some(b)) => near(a, b),
                    (None, None) => true,
                    _ => false,
                };
                (
                    "angle",
                    (!equal).then(|| format!("{s:?}: go {go:?}, rust {rust:?}")),
                )
            }
            4 => {
                let s = r.text();
                let ok = r.flag();
                let go = r.f64s(6);
                let rust = parse_transform(s);
                let equal = ok == rust.is_some() && rust.is_none_or(|m| same(&go, &matrix(m)));
                (
                    "transform",
                    (!equal).then(|| format!("{s:?}: go {ok} {go:?}, rust {rust:?}")),
                )
            }
            5 => {
                let (s, par) = (r.text(), r.text());
                let (vw, vh) = (r.f64(), r.f64());
                let ok = r.flag();
                let go_vb = r.f64s(4);
                let go = r.f64s(6);
                let vb = ViewBox::parse(s);
                let rust_vb = vb.unwrap_or_default();
                let equal = ok == vb.is_some()
                    && same(
                        &go_vb,
                        &[rust_vb.min_x, rust_vb.min_y, rust_vb.w, rust_vb.h],
                    )
                    && same(&go, &matrix(rust_vb.matrix(vw, vh, par)));
                (
                    "viewBox",
                    (!equal)
                        .then(|| format!("{s:?} {par:?} {vw}x{vh}: go {ok} {go:?}, rust {vb:?}")),
                )
            }
            6 => {
                let v = r.f64s(4);
                let go = r.f64s(6);
                let vb = ViewBox {
                    min_x: v[0],
                    min_y: v[1],
                    w: v[2],
                    h: v[3],
                };
                let rust = matrix(vb.matrix(100.0, 100.0, "xMinYMin"));
                (
                    "viewBox",
                    (!same(&go, &rust)).then(|| format!("{vb:?}: go {go:?}, rust {rust:?}")),
                )
            }
            7 => {
                let s = r.text();
                let go = r.path().expect("path data gives a path");
                let rust = path_numbers(&parse_path_data(s));
                (
                    "path data",
                    (!same_path(&go, &rust) && !counted_arc_split(&go, &rust, &mut arc_split))
                        .then(|| format!("{s:.80?}: go {} numbers, rust {}", go.len(), rust.len())),
                )
            }
            8 => {
                let local = r.text();
                let attrs: BTreeMap<&str, &str> =
                    (0..r.u32()).map(|_| (r.text(), r.text())).collect();
                let go = r.path();
                let go_logs = r.u32();
                let logs = std::cell::Cell::new(0u32);
                let rust = shape_path(local, &|name| attrs.get(name).copied(), &|_| {
                    logs.set(logs.get() + 1)
                })
                .map(|p| path_numbers(&p));
                let equal = match (&go, &rust) {
                    (Some(a), Some(b)) => {
                        same_path(a, b) || counted_arc_split(a, b, &mut arc_split)
                    }
                    (None, None) => true,
                    _ => false,
                } && go_logs == logs.get();
                (
                    "shape",
                    (!equal).then(|| {
                        format!(
                            "<{local}> {attrs:?}: go {:?} ({go_logs} logs), rust {:?} ({} logs)",
                            go.map(|p| p.len()),
                            rust.map(|p| p.len()),
                            logs.get()
                        )
                    }),
                )
            }
            other => panic!("unknown op {other}"),
        };
        *counts.entry(name).or_default() += 1;
        differences.extend(difference.map(|d| format!("{name}: {d}")));
    }
    let total: usize = counts.values().sum();
    eprintln!(
        "svg geometry: {total} cases {counts:?}, {} differences; rule arc split (one cubic or two for a quarter arc): {arc_split}",
        differences.len()
    );
    for d in differences.iter().take(30) {
        eprintln!("  {d:.300}");
    }
    assert!(
        differences.is_empty(),
        "{} cases differ from Go",
        differences.len()
    );
}
