//! Differential test of `Program` against the Go glyph program layer. Go
//! `pkg/internal/font/portcases_test.go` records, for each fixture font, the
//! units per em, the metrics, and for each glyph its name, advances and
//! outline, and the glyph of a list of characters:
//!
//!     OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/internal/font -run TestRecordFontPrograms
//!     OMNIDOC_RECORD_DIR=/abs/dir cargo test -p omnidoc-font --test programs -- --nocapture
//!
//! With no `OMNIDOC_RECORD_DIR` the test does nothing (the recording has the
//! font files and is 27 MB).

use omnidoc_font::{Program, ProgramKind};
use omnidoc_render::{Path, Segment};

/// PARITY-CONTRACT.md: a glyph outline coordinate can differ by 0.5 font
/// unit.
const OUTLINE_TOLERANCE_UNITS: f64 = 0.5;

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
    fn path(&mut self) -> Option<Path> {
        let n = self.u32();
        let mut p = Path::new();
        for _ in 0..n {
            match self.u8() {
                0 => p.move_to(self.f64(), self.f64()),
                1 => p.line_to(self.f64(), self.f64()),
                2 => {
                    let v = [
                        self.f64(),
                        self.f64(),
                        self.f64(),
                        self.f64(),
                        self.f64(),
                        self.f64(),
                    ];
                    p.cube_to(v[0], v[1], v[2], v[3], v[4], v[5]);
                }
                _ => p.close(),
            }
        }
        (n > 0).then_some(p)
    }
}

fn coords(s: &Segment) -> Vec<f64> {
    match *s {
        Segment::MoveTo(p) | Segment::LineTo(p) => vec![p.x, p.y],
        Segment::CubeTo { c1, c2, to, .. } => vec![c1.x, c1.y, c2.x, c2.y, to.x, to.y],
        Segment::Close => vec![],
    }
}

/// The largest coordinate difference in em, or `None` if the two outlines
/// differ in the number or kind of segments.
fn outline_difference(a: Option<&Path>, b: Option<&Path>) -> Option<f64> {
    let (a, b) = match (a, b) {
        (None, None) => return Some(0.0),
        (Some(a), Some(b)) => (a, b),
        _ => return None,
    };
    if a.segments.len() != b.segments.len() {
        return None;
    }
    let mut max = 0.0f64;
    for (x, y) in a.segments.iter().zip(&b.segments) {
        if std::mem::discriminant(x) != std::mem::discriminant(y) {
            return None;
        }
        for (p, q) in coords(x).into_iter().zip(coords(y)) {
            max = max.max((p - q).abs());
        }
    }
    Some(max)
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

    let mut differences: Vec<String> = Vec::new();
    let (mut fonts, mut glyphs, mut exact, mut go_cannot_load) = (0u32, 0u64, 0u64, 0u64);
    let mut max_units = 0.0f64;
    for _ in 0..r.u32() {
        let name = String::from_utf8_lossy(r.bytes()).into_owned();
        let kind = match r.u8() {
            0 => ProgramKind::TrueType,
            1 => ProgramKind::Cff,
            _ => ProgramKind::Type1,
        };
        let data = r.bytes();
        let go_ok = r.u8() != 0;
        let program = Program::parse(data, kind);
        if !go_ok {
            if program.is_ok() {
                differences.push(format!("{name}: go does not parse, rust does"));
            }
            continue;
        }
        fonts += 1;
        let mut diff = |what: String| {
            if differences.len() < 60 {
                differences.push(format!("{name}: {what}"));
            } else if differences.len() == 60 {
                differences.push("...".into());
            }
        };
        let upm = r.f64();
        let n = r.u32();
        let go_metrics = (r.f64(), r.f64(), r.f64());
        let go_v = (r.u8() != 0, r.f64(), r.f64(), r.f64());
        let program = program.unwrap_or_else(|e| panic!("{name}: go parses, rust does not: {e}"));

        if program.units_per_em() != upm || program.num_glyphs() != n {
            diff(format!(
                "upm {upm} / {} glyphs {n} / {}",
                program.units_per_em(),
                program.num_glyphs()
            ));
        }
        if program.metrics() != go_metrics {
            diff(format!(
                "metrics go {go_metrics:?} rust {:?}",
                program.metrics()
            ));
        }
        let rust_v = program.v_metrics();
        if rust_v.map_or((false, 0.0, 0.0, 0.0), |v| (true, v.0, v.1, v.2)) != go_v {
            diff(format!("vertical metrics go {go_v:?} rust {rust_v:?}"));
        }

        for gid in 0..n {
            glyphs += 1;
            let go_name = String::from_utf8_lossy(r.bytes()).into_owned();
            let (go_adv, go_vadv) = (r.f64(), r.f64());
            let go_path = r.path();
            let rust_path = program.outline(gid);

            // Accepted Go defect (PARITY-CONTRACT.md, 2026-12-01): the Go charstring
            // interpreter cannot load some Type 1 glyphs; they have no
            // outline and advance 0 in Go.
            if kind == ProgramKind::Type1
                && go_path.is_none()
                && go_adv == 0.0
                && rust_path.is_some()
            {
                go_cannot_load += 1;
                continue;
            }
            if program.glyph_name(gid) != go_name {
                diff(format!(
                    "gid {gid} name go {go_name:?} rust {:?}",
                    program.glyph_name(gid)
                ));
            }
            if program.advance_em(gid) != go_adv {
                diff(format!(
                    "gid {gid} {go_name:?} advance go {go_adv} rust {}",
                    program.advance_em(gid)
                ));
            }
            if program.v_advance_em(gid) != go_vadv {
                diff(format!(
                    "gid {gid} {go_name:?} v-advance go {go_vadv} rust {}",
                    program.v_advance_em(gid)
                ));
            }
            match outline_difference(rust_path.as_ref(), go_path.as_ref()) {
                Some(d) => {
                    exact += u64::from(rust_path == go_path);
                    max_units = max_units.max(d * upm);
                    if d * upm > OUTLINE_TOLERANCE_UNITS {
                        diff(format!(
                            "gid {gid} {go_name:?} outline differs by {} font units",
                            d * upm
                        ));
                    }
                }
                None => diff(format!(
                    "gid {gid} {go_name:?} outline structure: go {:?} segments, rust {:?}",
                    go_path.map(|p| p.segments.len()),
                    rust_path.map(|p| p.segments.len())
                )),
            }
        }
        for _ in 0..r.u32() {
            let (c, ok, gid) = (r.u32(), r.u8() != 0, r.u32());
            let (go, rust) = (ok.then_some(gid), program.gid_for_rune(c));
            if go != rust {
                diff(format!("char U+{c:04X} go {go:?} rust {rust:?}"));
            }
        }
    }
    eprintln!(
        "programs: {fonts} fonts, {glyphs} glyphs compared: {exact} outlines have the same bits, the largest difference of the others is {max_units:.3e} font units; {go_cannot_load} Type 1 glyphs that Go cannot load (accepted); {} differences",
        differences.len()
    );
    for d in &differences {
        eprintln!("  {d}");
    }
    assert!(
        differences.is_empty(),
        "{} differences from Go",
        differences.len()
    );
}
