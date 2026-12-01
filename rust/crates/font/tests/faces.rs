//! Differential test of `Face` against Go. Go
//! `pkg/internal/font/portfaces_test.go` loads faces three ways (font files
//! and damaged WOFF files, bundled families, script fallbacks) and records
//! what each face gives:
//!
//!     OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/internal/font -run TestRecordFaces
//!     OMNIDOC_RECORD_DIR=/abs/dir cargo test -p omnidoc-font --test faces -- --nocapture
//!
//! With no `OMNIDOC_RECORD_DIR` the test does nothing (the recording has the
//! font files and is 80 MB).

use omnidoc_font::{Face, LoadError, ProgramKind, Style};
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
    fn flag(&mut self) -> bool {
        self.u8() != 0
    }
    fn u16(&mut self) -> u16 {
        u16::from_le_bytes(self.take(2).try_into().unwrap())
    }
    fn u32(&mut self) -> u32 {
        u32::from_le_bytes(self.take(4).try_into().unwrap())
    }
    fn u64(&mut self) -> u64 {
        u64::from_le_bytes(self.take(8).try_into().unwrap())
    }
    fn f64(&mut self) -> f64 {
        f64::from_le_bytes(self.take(8).try_into().unwrap())
    }
    fn bytes(&mut self) -> &'a [u8] {
        let n = self.u32() as usize;
        self.take(n)
    }
    fn string(&mut self) -> String {
        String::from_utf8_lossy(self.bytes()).into_owned()
    }
    fn path(&mut self) -> Option<Path> {
        let n = self.u32();
        let mut p = Path::new();
        for _ in 0..n {
            match self.u8() {
                0 => p.move_to(self.f64(), self.f64()),
                1 => p.line_to(self.f64(), self.f64()),
                2 => {
                    let v: [f64; 6] = std::array::from_fn(|_| self.f64());
                    p.cube_to(v[0], v[1], v[2], v[3], v[4], v[5]);
                }
                _ => p.close(),
            }
        }
        (n > 0).then_some(p)
    }
}

fn fnv(data: &[u8]) -> u64 {
    data.iter().fold(0xCBF2_9CE4_8422_2325, |h, &b| {
        (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01B3)
    })
}

fn coords(s: &Segment) -> Vec<f64> {
    match *s {
        Segment::MoveTo(p) | Segment::LineTo(p) => vec![p.x, p.y],
        Segment::CubeTo { c1, c2, to, .. } => vec![c1.x, c1.y, c2.x, c2.y, to.x, to.y],
        Segment::Close => vec![],
    }
}

/// Reports whether two outlines have the same segments, with coordinates
/// that differ by `tol` em at most.
fn same_outline(a: Option<&Path>, b: Option<&Path>, tol: f64) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => {
            a.segments.len() == b.segments.len()
                && a.segments.iter().zip(&b.segments).all(|(x, y)| {
                    std::mem::discriminant(x) == std::mem::discriminant(y)
                        && coords(x)
                            .into_iter()
                            .zip(coords(y))
                            .all(|(p, q)| (p - q).abs() <= tol)
                })
        }
        _ => false,
    }
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-12 * a.abs().max(1.0)
}

#[derive(Default)]
struct Totals {
    faces: usize,
    values: u64,
    /// Glyphs under the accepted Go defect "Type 1 `div`".
    div_rule: u64,
}

/// Reads the Go dump of one face and compares the Rust face with it. The
/// dump is always read to its end; `face` is `None` if Rust did not load it.
fn check(r: &mut Reader, face: Option<&Face>, totals: &mut Totals) -> Vec<String> {
    let mut diffs: Vec<String> = Vec::new();
    macro_rules! same {
        ($what:expr, $go:expr, $rust:expr) => {{
            let go = $go;
            totals.values += 1;
            if let Some(face) = face {
                let rust = $rust(face);
                if go != rust && diffs.len() < 6 {
                    diffs.push(format!("{}: go {:?}, rust {:?}", $what, go, rust));
                }
            }
        }};
    }
    macro_rules! close {
        ($what:expr, $go:expr, $rust:expr) => {{
            let go: f64 = $go;
            totals.values += 1;
            if let Some(face) = face {
                let rust: f64 = $rust(face);
                if !near(go, rust) && diffs.len() < 6 {
                    diffs.push(format!("{}: go {go}, rust {rust}", $what));
                }
            }
        }};
    }
    totals.faces += 1;

    // Go: 0 unknown, 1 TrueType, 2 CFF, 3 Type 1.
    let kind = match r.u8() {
        1 => ProgramKind::TrueType,
        2 => ProgramKind::Cff,
        _ => ProgramKind::Type1,
    };
    same!("program kind", kind, |f: &Face| f.program_bytes().1);
    same!("program length", r.u32() as usize, |f: &Face| f
        .program_bytes()
        .0
        .len());
    same!("program bytes", r.u64(), |f: &Face| fnv(f
        .program_bytes()
        .0));
    let upm = r.f64();
    let tol = OUTLINE_TOLERANCE_UNITS / upm;
    close!("units per em", upm, |f: &Face| f.units_per_em());
    let num_glyphs = r.u32();
    same!("glyph count", num_glyphs, |f: &Face| f
        .program()
        .num_glyphs());
    let go_metrics = [r.f64(), r.f64(), r.f64()];
    for (i, go) in go_metrics.into_iter().enumerate() {
        close!(format!("metrics {i}"), go, |f: &Face| [
            f.metrics().0,
            f.metrics().1,
            f.metrics().2
        ][i]);
    }
    let v_ok = r.flag();
    let go_v = [r.f64(), r.f64(), r.f64()];
    same!("vertical metrics", v_ok, |f: &Face| f.v_metrics().is_some());
    if v_ok {
        for (i, go) in go_v.into_iter().enumerate() {
            close!(format!("vertical metrics {i}"), go, |f: &Face| {
                f.v_metrics().map_or(f64::NAN, |m| [m.0, m.1, m.2][i])
            });
        }
    }
    let family_ok = r.flag();
    let family = r.string();
    same!("family name", family_ok.then_some(family), |f: &Face| f
        .family_name());
    same!("is OpenType", r.flag(), |f: &Face| f.is_open_type());
    let has_layers = r.flag();
    same!("has colour glyphs", has_layers, |f: &Face| f
        .has_color_glyphs());
    let has_bitmaps = r.flag();
    same!("has colour bitmaps", has_bitmaps, |f: &Face| f
        .has_color_bitmaps());

    let (notdef, notdef_adv) = (r.path(), r.f64());
    same!("notdef outline", true, |f: &Face| same_outline(
        notdef.as_ref(),
        Some(&f.notdef_glyph().0),
        tol
    ));
    close!("notdef advance", notdef_adv, |f: &Face| f.notdef_glyph().1);

    for _ in 0..r.u32() {
        let rune = r.u32();
        let (gid_ok, gid) = (r.flag(), r.u16());
        same!(
            format!("U+{rune:04X} gid"),
            gid_ok.then_some(u32::from(gid)),
            |f: &Face| f.gid(rune)
        );
        let (glyph_ok, advance, outline) = (r.flag(), r.f64(), r.path());
        same!(format!("U+{rune:04X} has glyph"), glyph_ok, |f: &Face| f
            .glyph(rune)
            .is_some());
        // PARITY-CONTRACT.md, accepted Go defect: a Type 1 glyph whose
        // charstring uses `div` has no outline and advance 0 in Go. Rust
        // draws it.
        let div_rule = kind == ProgramKind::Type1
            && gid_ok
            && advance == 0.0
            && outline.is_none()
            && face.is_some_and(|f| f.glyph(rune).is_some_and(|g| g.0.is_some()));
        if div_rule {
            totals.div_rule += 1;
            let _ = (r.string(), r.f64(), r.f64());
            continue;
        }
        if glyph_ok {
            close!(format!("U+{rune:04X} advance"), advance, |f: &Face| f
                .glyph(rune)
                .map_or(f64::NAN, |g| g.1));
            same!(format!("U+{rune:04X} outline"), true, |f: &Face| {
                same_outline(
                    outline.as_ref(),
                    f.glyph(rune).and_then(|g| g.0).as_ref(),
                    tol,
                )
            });
        }
        if gid_ok {
            let gid = u32::from(gid);
            same!(format!("glyph {gid} name"), r.string(), |f: &Face| f
                .glyph_name(gid));
            close!(format!("glyph {gid} advance"), r.f64(), |f: &Face| f
                .glyph_advance(gid));
            close!(
                format!("glyph {gid} vertical advance"),
                r.f64(),
                |f: &Face| f.glyph_v_advance(gid)
            );
        }
    }

    if has_layers {
        for gid in 0..num_glyphs as u16 {
            let ok = r.flag();
            let rust = face.map(|f| f.color_layers(gid));
            let rust_layers = rust.clone().flatten().unwrap_or_default();
            let n = r.u32() as usize;
            same!(format!("glyph {gid} layers"), (ok, n), |_: &Face| (
                rust.as_ref().unwrap().is_some(),
                rust_layers.len()
            ));
            for i in 0..n {
                let layer = rust_layers.get(i).cloned().unwrap_or_default();
                let what = format!("glyph {gid} layer {i}");
                same!(format!("{what} gid"), r.u16(), |_: &Face| layer.gid);
                let c: [u8; 4] = r.take(4).try_into().unwrap();
                same!(format!("{what} colour"), c, |_: &Face| [
                    layer.color.r,
                    layer.color.g,
                    layer.color.b,
                    layer.color.a
                ]);
                same!(format!("{what} foreground"), r.flag(), |_: &Face| layer
                    .foreground);
                let m = [layer.xx, layer.yx, layer.xy, layer.yy, layer.dx, layer.dy];
                for v in m {
                    close!(format!("{what} transform"), r.f64(), |_: &Face| v);
                }
                let has_gradient = r.flag();
                same!(format!("{what} gradient"), has_gradient, |_: &Face| layer
                    .gradient
                    .is_some());
                if has_gradient {
                    let g = layer.gradient.clone().unwrap_or_default();
                    same!(format!("{what} radial"), r.flag(), |_: &Face| g.radial);
                    for v in [g.x0, g.y0, g.x1, g.y1, g.x2, g.y2, g.r0, g.r1] {
                        close!(format!("{what} gradient geometry"), r.f64(), |_: &Face| v);
                    }
                    same!(format!("{what} extend"), r.string(), |_: &Face| g
                        .extend
                        .as_str()
                        .to_string());
                    let stops = r.u32() as usize;
                    same!(format!("{what} stops"), stops, |_: &Face| g.stops.len());
                    for s in 0..stops {
                        let stop = g.stops.get(s).copied();
                        close!(format!("{what} stop offset"), r.f64(), |_: &Face| stop
                            .map_or(f64::NAN, |s| s.offset));
                        let c: [u8; 4] = r.take(4).try_into().unwrap();
                        same!(format!("{what} stop colour"), Some(c), |_: &Face| {
                            stop.map(|s| [s.color.r, s.color.g, s.color.b, s.color.a])
                        });
                    }
                }
            }
        }
    }
    if has_bitmaps {
        for gid in 0..num_glyphs as u16 {
            for size in [16.0, 109.0, 300.0] {
                let ok = r.flag();
                let bitmap = face.and_then(|f| f.color_bitmap_for(gid, size));
                let what = format!("glyph {gid} bitmap at {size}");
                same!(what.clone(), ok, |_: &Face| bitmap.is_some());
                if !ok {
                    continue;
                }
                let go = (
                    r.u32(),
                    r.u32(),
                    r.f64(),
                    r.f64(),
                    r.f64(),
                    r.flag(),
                    r.u64(),
                );
                same!(what, Some(go), |_: &Face| {
                    bitmap.as_ref().map(|b| {
                        (
                            b.img.width,
                            b.img.height,
                            b.origin_x,
                            b.bearing_y,
                            b.ppem,
                            b.has_bearing,
                            fnv(&b.img.data),
                        )
                    })
                });
            }
        }
    }
    diffs
}

#[test]
fn faces() {
    let Some(dir) = std::env::var_os("OMNIDOC_RECORD_DIR") else {
        eprintln!("faces: skipped (OMNIDOC_RECORD_DIR is not set)");
        return;
    };
    let path = std::path::Path::new(&dir).join("font-faces.bin");
    let file = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let mut r = Reader(&file);
    assert_eq!(r.take(6), b"OFFV1\0");
    let mut totals = Totals::default();
    let mut differences: Vec<String> = Vec::new();

    // Font files. A name with `#` is a damaged file.
    let (mut files, mut damaged, mut damaged_agree, mut go_panics) = (0, 0, 0, 0);
    for _ in 0..r.u32() {
        let name = r.string();
        let data = r.bytes();
        // 0 loads; 1 invalid WOFF; 2 unsupported program; 3 other error;
        // 4 Go panics at load; 5 Go panics when a glyph is read.
        let class = r.u8();
        let is_damaged = name.contains('#');
        files += 1;
        damaged += usize::from(is_damaged);
        let rust = Face::load_sfnt(data);
        let rust_class = match &rust {
            Ok(_) => 0,
            Err(LoadError::InvalidWoff(_)) => 1,
            Err(LoadError::UnsupportedFontProgram) => 2,
        };
        if class >= 4 {
            go_panics += 1; // Rust must only not panic, and it did not
            continue;
        }
        let diffs = if class == 0 {
            check(&mut r, rust.as_ref().ok(), &mut totals)
        } else {
            Vec::new()
        };
        // Go gives "other error" for a font program that does not parse.
        let agree = rust_class == class || (class == 3 && rust_class == 2);
        if is_damaged {
            // PARITY-CONTRACT.md: the two font libraries do not accept the
            // same damaged fonts. The count is reported.
            damaged_agree += usize::from(agree && diffs.is_empty());
            if !(agree && diffs.is_empty()) {
                eprintln!("  damaged {name} ({} bytes): go class {class}, rust class {rust_class}; {:.160}", data.len(), diffs.join("; "));
            }
        } else if !agree {
            differences.push(format!("{name}: go class {class}, rust class {rust_class}"));
        } else {
            differences.extend(diffs.into_iter().map(|d| format!("{name}: {d}")));
        }
    }

    let mut bundled = 0;
    for fallback in [false, true] {
        for _ in 0..r.u32() {
            let (family, rune) = if fallback {
                (String::new(), r.u32())
            } else {
                (r.string(), 0)
            };
            let style = Style {
                bold: r.flag(),
                italic: r.flag(),
            };
            let go_ok = r.flag();
            let (face, name) = if fallback {
                (
                    Face::load_script_fallback(rune, style),
                    format!("fallback U+{rune:04X} {style:?}"),
                )
            } else {
                (
                    Face::load_standard(&family, style),
                    format!("standard {family:?} {style:?}"),
                )
            };
            bundled += 1;
            if go_ok != face.is_some() {
                differences.push(format!(
                    "{name}: go loads {go_ok}, rust loads {}",
                    face.is_some()
                ));
            }
            if go_ok {
                let diffs = check(&mut r, face.as_ref(), &mut totals);
                differences.extend(diffs.into_iter().map(|d| format!("{name}: {d}")));
            }
        }
    }
    assert!(
        r.0.is_empty(),
        "{} bytes of the recording were not read",
        r.0.len()
    );

    eprintln!(
        "faces: {files} font files ({damaged} damaged: {damaged_agree} agree, {go_panics} where Go panics), \
         {bundled} bundled lookups, {} faces and {} values compared, {} glyphs under the Type 1 div rule, \
         {} differences",
        totals.faces,
        totals.values,
        totals.div_rule,
        differences.len()
    );
    for d in differences.iter().take(40) {
        eprintln!("  {d:.300}");
    }
    assert!(
        differences.is_empty(),
        "{} differences from Go",
        differences.len()
    );
}
