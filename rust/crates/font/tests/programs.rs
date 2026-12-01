//! Compares what `skrifa` gives for each fixture font program with what the
//! Go font library gives (recorded by Go
//! `pkg/internal/font/portcases_test.go`):
//!
//!     OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/internal/font -run TestRecordFontPrograms
//!     OMNIDOC_RECORD_DIR=/abs/dir cargo test -p omnidoc-font --test programs -- --nocapture
//!
//! This is the survey before the port of the font package: it reports, and
//! does not fail yet.

use skrifa::{DrawMemory, Font, GlyphId, PathSink, ScalerFont};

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
    fn u32(&mut self) -> u32 {
        u32::from_le_bytes(self.take(4).try_into().unwrap())
    }
    fn f64(&mut self) -> f64 {
        f64::from_le_bytes(self.take(8).try_into().unwrap())
    }
    fn bytes(&mut self) -> &'a [u8] {
        let n = self.u32() as usize;
        self.take(n)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Seg {
    Move(f64, f64),
    Line(f64, f64),
    Cube([f64; 6]),
    Close,
}

fn read_path(r: &mut Reader<'_>) -> Vec<Seg> {
    (0..r.u32())
        .map(|_| match r.u8() {
            0 => Seg::Move(r.f64(), r.f64()),
            1 => Seg::Line(r.f64(), r.f64()),
            2 => Seg::Cube([r.f64(), r.f64(), r.f64(), r.f64(), r.f64(), r.f64()]),
            _ => Seg::Close,
        })
        .collect()
}

/// Collects the raw outline in font units.
#[derive(Default)]
struct Raw(Vec<(u8, [f32; 6])>);

impl PathSink for Raw {
    fn move_to(&mut self, x: f32, y: f32) {
        self.0.push((0, [x, y, 0.0, 0.0, 0.0, 0.0]));
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.0.push((1, [x, y, 0.0, 0.0, 0.0, 0.0]));
    }
    fn quad_to(&mut self, cx0: f32, cy0: f32, x: f32, y: f32) {
        self.0.push((2, [cx0, cy0, x, y, 0.0, 0.0]));
    }
    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        self.0.push((3, [cx0, cy0, cx1, cy1, x, y]));
    }
    fn close(&mut self) {
        self.0.push((4, [0.0; 6]));
    }
}

/// The Go `program.outline` conversion: em units, a quadratic raised to a
/// cubic, and each subpath closed. The Go font library ends a contour with a
/// line back to its start if the contour is not there already.
fn go_outline(raw: &[(u8, [f32; 6])], upm: f64, type1: bool) -> Vec<Seg> {
    let em = |v: f32| f64::from(v) / upm;
    let mut out = Vec::new();
    let mut started = false;
    let mut cur = (0.0, 0.0);
    let mut start = (0.0, 0.0);
    for &(op, a) in raw {
        if !started && op != 0 {
            continue;
        }
        match op {
            0 => {
                if started {
                    if cur != start {
                        out.push(Seg::Line(start.0, start.1));
                        // A Type 1 `closepath` adds the line and leaves the
                        // current point of the Go library where it was, so
                        // the next `moveto` adds the line a second time.
                        if type1 {
                            out.push(Seg::Line(start.0, start.1));
                        }
                    }
                    out.push(Seg::Close);
                }
                cur = (em(a[0]), em(a[1]));
                start = cur;
                out.push(Seg::Move(cur.0, cur.1));
                started = true;
            }
            1 => {
                cur = (em(a[0]), em(a[1]));
                out.push(Seg::Line(cur.0, cur.1));
            }
            2 => {
                let (q, end) = ((em(a[0]), em(a[1])), (em(a[2]), em(a[3])));
                let c1 = (
                    cur.0 + (2.0 / 3.0) * (q.0 - cur.0),
                    cur.1 + (2.0 / 3.0) * (q.1 - cur.1),
                );
                let c2 = (
                    end.0 + (2.0 / 3.0) * (q.0 - end.0),
                    end.1 + (2.0 / 3.0) * (q.1 - end.1),
                );
                out.push(Seg::Cube([c1.0, c1.1, c2.0, c2.1, end.0, end.1]));
                cur = end;
            }
            3 => {
                out.push(Seg::Cube([
                    em(a[0]),
                    em(a[1]),
                    em(a[2]),
                    em(a[3]),
                    em(a[4]),
                    em(a[5]),
                ]));
                cur = (em(a[4]), em(a[5]));
            }
            // The font library closes a contour; Go closes at the next
            // MoveTo and at the end.
            _ => {}
        }
    }
    if started {
        if cur != start {
            out.push(Seg::Line(start.0, start.1));
        }
        out.push(Seg::Close);
    }
    out
}

fn coords(s: &Seg) -> Vec<f64> {
    match *s {
        Seg::Move(x, y) | Seg::Line(x, y) => vec![x, y],
        Seg::Cube(c) => c.to_vec(),
        Seg::Close => vec![],
    }
}

/// 0: same bits. 1: same structure, coordinates within `tol`. 2: different.
fn compare(a: &[Seg], b: &[Seg], tol: f64) -> u8 {
    if a == b {
        return 0;
    }
    let same_shape = a.len() == b.len()
        && a.iter().zip(b).all(|(x, y)| {
            std::mem::discriminant(x) == std::mem::discriminant(y)
                && coords(x)
                    .iter()
                    .zip(coords(y))
                    .all(|(p, q)| (p - q).abs() <= tol)
        });
    if same_shape {
        1
    } else {
        2
    }
}

#[test]
fn programs() {
    let Some(dir) = std::env::var_os("OMNIDOC_RECORD_DIR") else {
        eprintln!("programs: skipped (OMNIDOC_RECORD_DIR is not set)");
        return;
    };
    let path = std::path::Path::new(&dir).join("font-programs.bin");
    let file = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let mut r = Reader(&file);
    assert_eq!(r.take(6), b"OFPV1\0");
    for _ in 0..r.u32() {
        let name = String::from_utf8_lossy(r.bytes()).into_owned();
        let kind = r.u8();
        let data = r.bytes();
        let go_ok = r.u8() != 0;
        let font = Font::new(data.to_vec(), 0);
        if !go_ok {
            eprintln!("{name}: go does not parse; rust parses: {}", font.is_some());
            continue;
        }
        let upm = r.f64();
        let n = r.u32();
        let _metrics = (r.f64(), r.f64(), r.f64());
        let _vmetrics = (r.u8(), r.f64(), r.f64(), r.f64());
        let Some(font) = font else {
            eprintln!("{name}: go parses, RUST DOES NOT");
            for _ in 0..n {
                r.bytes();
                r.f64();
                r.f64();
                read_path(&mut r);
            }
            for _ in 0..r.u32() {
                r.take(9);
            }
            continue;
        };
        let scaler = ScalerFont::unhinted(font.clone(), None);
        let glyph_metrics = font.glyph_metrics();

        let (mut names, mut advances, mut outline) = (0u32, 0u32, [0u32; 3]);
        let mut notes: Vec<String> = Vec::new();
        let mut max_near = 0.0f64;
        let (mut structure, mut max_units) = (0u32, 0.0f64);
        let mut first_bad: Option<String> = None;
        for gid in 0..n {
            let go_name = String::from_utf8_lossy(r.bytes()).into_owned();
            let go_adv = r.f64();
            let _go_vadv = r.f64();
            let go_path = read_path(&mut r);
            let g = GlyphId::new(gid);

            // Go gives a name only if the font has one.
            let rust_name = font
                .glyph_name(g)
                .filter(|n| !n.is_synthesized())
                .map(|n| n.as_str().to_string())
                .unwrap_or_default();
            names += u32::from(rust_name == go_name);
            let rust_adv = f64::from(glyph_metrics.h_advance(g)) / upm;
            // The Go CFF adapter gives no advance (PDF /Widths gives it).
            let adv_ok = (rust_adv - go_adv).abs() < 1e-9 || kind == 1;
            advances += u32::from(adv_ok);
            if !adv_ok && notes.len() < 6 {
                notes.push(format!(
                    "advance gid {gid} {go_name:?}: go {go_adv} rust {rust_adv}"
                ));
            }

            let mut raw = Raw::default();
            if let Some(o) = scaler.outline(g) {
                let _ = o.draw(DrawMemory::Scratch, &mut raw);
            }
            let rust_path = go_outline(&raw.0, upm, kind == 2);
            let c = compare(&rust_path, &go_path, 1e-6);
            outline[usize::from(c)] += 1;
            if c == 1 {
                for (x, y) in rust_path.iter().zip(&go_path) {
                    for (p, q) in coords(x).iter().zip(coords(y)) {
                        max_near = max_near.max((p - q).abs());
                    }
                }
            }
            if c == 2 && first_bad.is_none() {
                // The first index where the two paths differ, with context.
                let at = rust_path
                    .iter()
                    .zip(&go_path)
                    .position(|(a, b)| a != b)
                    .unwrap_or(0);
                let lo = at.saturating_sub(2);
                first_bad = Some(format!(
                    "gid {gid} {go_name:?}: go {} segs, rust {} segs, first difference at {at}: go {:?} | rust {:?}",
                    go_path.len(),
                    rust_path.len(),
                    &go_path[lo..go_path.len().min(at + 3)],
                    &rust_path[lo..rust_path.len().min(at + 3)]
                ));
            }
            if c == 2 {
                let structural = rust_path.len() != go_path.len()
                    || rust_path
                        .iter()
                        .zip(&go_path)
                        .any(|(a, b)| std::mem::discriminant(a) != std::mem::discriminant(b));
                if structural {
                    structure += 1;
                } else {
                    let d = rust_path
                        .iter()
                        .zip(&go_path)
                        .flat_map(|(a, b)| coords(a).into_iter().zip(coords(b)))
                        .map(|(p, q)| (p - q).abs())
                        .fold(0.0, f64::max);
                    max_units = max_units.max(d * upm);
                }
            }
        }
        let mut chars = (0u32, 0u32);
        let charmap = font.charmap();
        for _ in 0..r.u32() {
            let (c, ok, gid) = (r.u32(), r.u8() != 0, r.u32());
            let rust = charmap.map_unicode(c).map(|g| g.to_u32());
            let go = ok.then_some(gid);
            chars.1 += 1;
            chars.0 += u32::from(rust == go);
            if rust != go && notes.len() < 14 {
                notes.push(format!("char U+{c:04X}: go {go:?} rust {rust:?}"));
            }
        }
        eprintln!(
            "{name}: upm go {upm} rust {} | glyphs go {n} rust {} | names {names}/{n} | advances {advances}/{n} | outlines same {} near {} different {} | chars {}/{}",
            font.units_per_em(),
            font.num_glyphs(),
            outline[0],
            outline[1],
            outline[2],
            chars.0,
            chars.1,
        );
        if outline[2] > 0 {
            eprintln!("    of the different outlines: {structure} differ in structure; the others by {max_units:.3} font units at most");
        }
        if max_near > 0.0 {
            eprintln!("    largest coordinate difference of a near outline: {max_near:e} em");
        }
        for note in &notes {
            eprintln!("    {note}");
        }
        if let Some(bad) = first_bad {
            eprintln!("    first different outline: {bad:.600}");
        }
    }
}
