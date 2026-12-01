//! Differential test of inline layout against Go (parity unit 3). Go
//! `pkg/internal/layout/inline/portcases_test.go` shapes 32 texts in 4
//! families and 2 run layouts, and records the glyphs, the lines, the
//! visual order, the cluster starts and the truncation.
//!
//!     OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/internal/layout/inline -run TestRecordInline
//!     OMNIDOC_RECORD_DIR=/abs/dir cargo test --release -p omnidoc-inline --test differential -- --nocapture
//!
//! With no `OMNIDOC_RECORD_DIR` the test does nothing.

use std::cell::Cell;
use std::sync::Arc;

use omnidoc_font::Style;
use omnidoc_inline::*;
use omnidoc_layout_font::FaceCache;
use omnidoc_render::{Path, Rgba8, Segment};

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
    fn f64s<const N: usize>(&mut self) -> [f64; N] {
        std::array::from_fn(|_| self.f64())
    }
    fn text(&mut self) -> String {
        let n = self.u32() as usize;
        String::from_utf8_lossy(self.take(n)).into_owned()
    }
}

fn fnv(data: &[u8]) -> u64 {
    data.iter().fold(0xCBF2_9CE4_8422_2325, |h, &b| {
        (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01B3)
    })
}

/// PARITY-CONTRACT.md: a float can differ in its last bits.
fn near(a: f64, b: f64) -> bool {
    a == b || (a - b).abs() <= 1e-9 * a.abs().max(b.abs()).max(1.0)
}

/// A glyph as the Go recorder writes it.
#[derive(Debug, Clone, PartialEq)]
struct Flat {
    flags: [bool; 7],
    edge: u8,
    word_break: u8,
    color: [u8; 4],
    nums: [f64; 7],
    bidi_rune: u32,
    face: u64,
    gid: u16,
    runes: Vec<u32>,
    segments: u32,
    coordinate_sum: f64,
}

impl Flat {
    fn read(r: &mut Reader) -> Flat {
        Flat {
            flags: std::array::from_fn(|_| r.flag()),
            edge: r.u8(),
            word_break: r.u8(),
            color: r.take(4).try_into().unwrap(),
            nums: r.f64s(),
            bidi_rune: r.u32(),
            face: r.u64(),
            gid: r.u16(),
            runes: (0..r.u32()).map(|_| r.u32()).collect(),
            segments: r.u32(),
            coordinate_sum: r.f64(),
        }
    }

    fn of(g: &Glyph) -> Flat {
        let (segments, coordinate_sum) = g.outline.as_deref().map_or((0, 0.0), path_sum);
        Flat {
            flags: [
                g.space,
                g.hard_break,
                g.atomic.is_some(),
                g.no_wrap,
                g.underline,
                g.strike,
                g.inline_box.is_some(),
            ],
            edge: g.edge as u8,
            word_break: g.word_break as u8,
            color: [g.color.r, g.color.g, g.color.b, g.color.a],
            nums: [
                g.advance,
                g.size_pt,
                g.ascent_pt,
                g.descent_pt,
                g.line_gap_pt,
                g.baseline_shift_pt,
                g.x_shift_pt,
            ],
            bidi_rune: g.bidi_rune,
            face: g.face.as_ref().map_or(0, |f| fnv(f.program_bytes().0)),
            gid: g.gid,
            runes: g.runes.as_slice().iter().map(|&c| u32::from(c)).collect(),
            segments,
            coordinate_sum,
        }
    }

    /// Reports whether two glyphs are the same; floats can differ a little.
    /// The outline sum has the tolerance of glyph outlines (0.5 font unit
    /// for each coordinate).
    fn same(&self, other: &Flat) -> bool {
        let outline_tolerance = 0.5 / 1000.0 * 6.0 * f64::from(self.segments.max(1));
        (
            self.flags,
            self.edge,
            self.word_break,
            self.color,
            self.bidi_rune,
            self.face,
            self.gid,
            &self.runes,
            self.segments,
        ) == (
            other.flags,
            other.edge,
            other.word_break,
            other.color,
            other.bidi_rune,
            other.face,
            other.gid,
            &other.runes,
            other.segments,
        ) && self.nums.iter().zip(&other.nums).all(|(a, b)| near(*a, *b))
            && (self.coordinate_sum - other.coordinate_sum).abs() <= outline_tolerance
    }
}

fn path_sum(p: &Path) -> (u32, f64) {
    let mut sum = 0.0;
    for s in &p.segments {
        match *s {
            Segment::MoveTo(p) | Segment::LineTo(p) => sum += p.x + p.y,
            Segment::CubeTo { c1, c2, to, .. } => sum += c1.x + c1.y + c2.x + c2.y + to.x + to.y,
            Segment::Close => {}
        }
    }
    (p.segments.len() as u32, sum)
}

fn read_glyphs(r: &mut Reader) -> Vec<Flat> {
    (0..r.u32()).map(|_| Flat::read(r)).collect()
}

/// The first difference of two glyph lists, as text.
fn glyph_difference(go: &[Flat], rust: &[Glyph]) -> Option<String> {
    if go.len() != rust.len() {
        return Some(format!("go has {} glyphs, rust {}", go.len(), rust.len()));
    }
    go.iter().zip(rust).enumerate().find_map(|(i, (g, r))| {
        let r = Flat::of(r);
        (!g.same(&r)).then(|| format!("glyph {i}: go {g:?}, rust {r:?}"))
    })
}

#[test]
fn differential() {
    let Some(dir) = std::env::var_os("OMNIDOC_RECORD_DIR") else {
        eprintln!("inline differential: skipped (OMNIDOC_RECORD_DIR is not set)");
        return;
    };
    let path = std::path::Path::new(&dir).join("inline-cases.bin");
    let file = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let mut r = Reader(&file);
    assert_eq!(r.take(6), b"OINV1\0");

    let faces = FaceCache::new();
    let inline_box = Arc::new(InlineBoxStyle {
        background: Rgba8::new(1, 2, 3, 255),
        border_color: Rgba8::new(0, 0, 0, 255),
        border_width_pt: 1.0,
        padding_left_pt: 2.0,
        padding_right_pt: 3.0,
    });
    let atom = Arc::new(AtomicItem {
        width_pt: 30.0,
        height_pt: 20.0,
        margin_left_pt: 2.0,
        baseline_pt: 15.0,
        reference: 0,
    });
    let modes = [
        WordBreakMode::Normal,
        WordBreakMode::Word,
        WordBreakMode::Anywhere,
        WordBreakMode::All,
        WordBreakMode::KeepAll,
    ];

    let cases = r.u32();
    let (mut glyph_total, mut checks, mut null_rule) = (0usize, 0usize, 0usize);
    let mut differences: Vec<String> = Vec::new();
    for case in 0..cases {
        let (text, family, white_space) = (r.text(), r.text(), r.text());
        let word_break = modes[usize::from(r.u8())];
        let [size_pt, letter, word]: [f64; 3] = r.f64s();
        let (bold, italic) = (r.flag(), r.flag());
        let c = r.take(4);
        let color = Rgba8::new(c[0], c[1], c[2], c[3]);
        let variant = r.u8();
        // The index that the Go recorder uses for the other settings.
        let k = (case / 8) as usize * 7 + ((case / 2) % 4) as usize * 3 + variant as usize;
        let name = format!("case {case} ({text:.30?}, {family}, {white_space}, variant {variant})");
        let mut differ = |what: &str, detail: Option<String>| {
            checks += 1;
            if let Some(detail) = detail {
                if differences.len() < 40 {
                    differences.push(format!("{name}: {what}: {detail}"));
                }
            }
        };

        let main = Run {
            text: text.clone(),
            family: family.clone(),
            bold,
            italic,
            size_pt,
            color,
            white_space: white_space.clone(),
            word_break,
            letter_spacing_pt: letter,
            word_spacing_pt: word,
            underline: k.is_multiple_of(2),
            strike: k.is_multiple_of(3),
            ..Default::default()
        };
        let runs = if variant == 0 {
            vec![main]
        } else {
            let chars: Vec<char> = text.chars().collect();
            let half = chars.len() / 2;
            let part = |range: &[char], family: Option<&str>, shift: f64| Run {
                text: range.iter().collect(),
                family: family.unwrap_or(&main.family).to_string(),
                inline_box: Some(inline_box.clone()),
                baseline_shift_pt: shift,
                ..main.clone()
            };
            let edge = |edge| Run {
                family: family.clone(),
                size_pt,
                inline_box: Some(inline_box.clone()),
                inline_box_edge: edge,
                ..Default::default()
            };
            vec![
                edge(InlineEdge::Lead),
                part(&chars[..half], None, 0.0),
                Run {
                    atomic: Some(atom.clone()),
                    ..Default::default()
                },
                part(&chars[half..], Some("Times New Roman"), 3.0),
                edge(InlineEdge::Trail),
                Run {
                    hard_break: true,
                    ..Default::default()
                },
                main,
            ]
        };
        let logs = Cell::new(0u32);
        let count = |_: &str| logs.set(logs.get() + 1);
        let glyphs = shape(&faces, &runs, Some(&count));
        let go_glyphs = read_glyphs(&mut r);
        glyph_total += go_glyphs.len();
        // PARITY-CONTRACT.md, accepted Go defect "Type 1 `div`": in a Type 1
        // face U+0000 is a glyph that Go cannot load (no outline, advance
        // 0). Rust draws it. Such a case is not compared.
        let type1_null = text.contains('\0')
            && go_glyphs
                .iter()
                .any(|g| g.runes == [0] && g.face != 0 && g.nums[0] == 0.0 && g.segments == 0);
        null_rule += usize::from(type1_null);
        let shaped = glyph_difference(&go_glyphs, &glyphs).filter(|_| !type1_null);
        let comparable = shaped.is_none() && !type1_null;
        differ("shape", shaped);
        let go_logs = r.u32();
        differ(
            "log count",
            (go_logs != logs.get()).then(|| format!("go {go_logs}, rust {}", logs.get())),
        );

        // The later parts work on the glyphs; if the glyphs differ, they
        // are read and not compared.
        let mut check = |what: &str, detail: Option<String>| {
            if comparable {
                differ(what, detail);
            }
        };
        let lines = break_lines(glyphs.clone(), 90.0, 60.0);
        let go_lines = r.u32() as usize;
        check(
            "line count",
            (go_lines != lines.len()).then(|| format!("go {go_lines}, rust {}", lines.len())),
        );
        for i in 0..go_lines {
            let go = read_glyphs(&mut r);
            let measures: [f64; 6] = r.f64s();
            let spaces = r.u32() as usize;
            let Some(l) = lines.get(i) else { continue };
            check(&format!("line {i}"), glyph_difference(&go, &l.glyphs));
            let rust = [
                l.width_pt,
                l.ascent_pt,
                l.descent_pt,
                l.atom_ascent_pt,
                l.atom_descent_pt,
                l.line_gap_pt,
            ];
            let same = measures.iter().zip(&rust).all(|(a, b)| near(*a, *b))
                && spaces == count_spaces(&l.glyphs);
            check(
                &format!("line {i} measures"),
                (!same).then(|| format!("go {measures:?} {spaces}, rust {rust:?}")),
            );
        }
        let go_counts: Vec<u32> = (0..r.u32()).map(|_| r.u32()).collect();
        let mut counts = Vec::new();
        let mut rest = glyphs.as_slice();
        while !rest.is_empty() && counts.len() < 1000 {
            let (line, after) = break_next_wrap(rest, 70.0, k.is_multiple_of(2));
            counts.push(line.len() as u32);
            rest = after;
        }
        check(
            "break_next",
            (go_counts != counts).then(|| format!("go {go_counts:?}, rust {counts:?}")),
        );

        for dir in [ParagraphDirection::Ltr, ParagraphDirection::Rtl] {
            let go = read_glyphs(&mut r);
            let _: [f64; 6] = r.f64s();
            let line = make_visual_line(glyphs.clone(), dir);
            check(
                &format!("visual order {dir:?}"),
                glyph_difference(&go, &line.glyphs),
            );
        }
        for (i, g) in glyphs.iter().enumerate().take(go_glyphs.len()) {
            let go = (r.flag(), r.f64(), r.flag(), r.f64());
            let orient = ["mixed", "upright", "sideways"][i % 3];
            let (radians, sideways) = glyph_rotation(orient, g.runes.as_slice());
            let rust = (
                cluster_start(&glyphs, i),
                radians,
                sideways,
                vertical_advance_pt(g),
            );
            let same = (go.0, go.2) == (rust.0, rust.2) && near(go.1, rust.1) && near(go.3, rust.3);
            check(
                &format!("glyph {i} cluster and rotation"),
                (!same).then(|| format!("go {go:?}, rust {rust:?}")),
            );
        }
        for _ in glyphs.len()..go_glyphs.len() {
            let _ = (r.flag(), r.f64(), r.flag(), r.f64());
        }

        let has_ellipsis = r.flag();
        let ell = shape_ellipsis(
            &faces,
            &family,
            Style { bold, italic },
            size_pt,
            Rgba8::new(9, 9, 9, 255),
        );
        check(
            "ellipsis",
            (has_ellipsis != ell.is_some()).then(|| format!("go {has_ellipsis}")),
        );
        if has_ellipsis {
            let go = read_glyphs(&mut r);
            let fallback = Glyph::default();
            let ell = ell.as_ref().unwrap_or(&fallback);
            check(
                "ellipsis glyph",
                glyph_difference(&go, std::slice::from_ref(ell)),
            );
            for width in [0.0, 40.0, 1e6] {
                let changed = r.flag();
                let go = read_glyphs(&mut r);
                let cut = truncate_with_ellipsis(&glyphs, width, ell);
                check(
                    &format!("truncate to {width}"),
                    if changed != cut.is_some() {
                        Some(format!("go changed {changed}"))
                    } else {
                        glyph_difference(&go, cut.as_deref().unwrap_or(&glyphs))
                    },
                );
            }
            let go = read_glyphs(&mut r);
            check(
                "append ellipsis",
                glyph_difference(&go, &append_ellipsis(&glyphs, 55.0, ell)),
            );
        }
        let [start_x, extra]: [f64; 2] = r.f64s();
        let align = [Align::Left, Align::Center, Align::Right, Align::Justify][k % 4];
        let p = place(
            align,
            10.0,
            200.0,
            visible_width(&glyphs),
            count_spaces(&glyphs),
            k.is_multiple_of(3),
        );
        check(
            "place",
            (!(near(start_x, p.start_x) && near(extra, p.extra_per_space)))
                .then(|| format!("go {start_x} {extra}, rust {p:?}")),
        );
    }
    assert!(
        r.0.is_empty(),
        "{} bytes of the recording were not read",
        r.0.len()
    );
    eprintln!(
        "inline differential: {cases} cases, {glyph_total} glyphs, {checks} checks, {null_rule} cases under the Type 1 div rule, {} differences",
        differences.len()
    );
    for d in &differences {
        eprintln!("  {d:.600}");
    }
    assert!(
        differences.is_empty(),
        "{} differences from Go (40 at most are listed)",
        differences.len()
    );
}
