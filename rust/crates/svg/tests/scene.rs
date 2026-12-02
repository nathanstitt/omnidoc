//! Differential test of the scene builder against Go (parity unit 3). Go
//! `pkg/internal/svg/portscene_test.go` records the scene of the resvg
//! test files and of generated documents (the size of the root, each kind
//! of node, gradients, patterns, clip paths, masks, markers, `use`,
//! filters, text, an inline `<svg>` with a host):
//!
//!     OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/internal/svg -run TestRecordScenes
//!     OMNIDOC_RECORD_DIR=/abs/dir cargo test -p omnidoc-svg --test scene -- --nocapture
//!
//! With no `OMNIDOC_RECORD_DIR` the test does nothing.

mod common;

use std::cell::Cell;
use std::fmt::Write;
use std::sync::Arc;

use omnidoc_css::Stylesheet;
use omnidoc_render::{Matrix, Path, Rgba8, Segment};
use omnidoc_svg::cascade::HostContext;
use omnidoc_svg::scene::*;

use common::{compare_with_rule, host_element, rgba, rule, style_line, Reader};

/// PARITY-CONTRACT.md: the tolerance of the coordinates of a path (the
/// centre of an arc is the square root of a rounding residue). The values
/// of a colour matrix are `f32` numbers, and Go fuses a multiply and an add
/// on arm64.
const TOLERANCE: f64 = 1e-6;

/// Named rule "arc split": an arc of a quarter turn within rounding is one
/// cubic or two, by the last bit of its sweep (Go on arm64 fuses a
/// multiply and an add). The two paths have the same vertices. This gives
/// the vertices of the paths of a line: a cubic that is a continuation is
/// removed, and another cubic keeps its end point only.
fn path_vertices(line: &str) -> String {
    let tokens: Vec<&str> = line.split(' ').collect();
    let mut out: Vec<&str> = Vec::new();
    let mut i = 0;
    while i < tokens.len() {
        let is_cubic = tokens[i] == "C"
            && tokens.len() >= i + 7
            && tokens[i + 1..i + 7].iter().all(|t| t.starts_with("f:"));
        if !is_cubic {
            out.push(tokens[i]);
            i += 1;
            continue;
        }
        if tokens.get(i + 7) == Some(&"c") {
            i += 8;
        } else {
            out.push("C");
            out.extend(&tokens[i + 5..i + 7]);
            i += 7;
        }
    }
    out.join(" ")
}

fn fs(vs: &[f64]) -> String {
    vs.iter()
        .map(|v| format!("f:{:016x}", v.to_bits()))
        .collect::<Vec<_>>()
        .join(" ")
}

fn m(m: Matrix) -> String {
    fs(&[m.a, m.b, m.c, m.d, m.e, m.f])
}

fn bit(v: bool) -> u8 {
    u8::from(v)
}

fn path(p: Option<&Path>) -> String {
    let Some(p) = p else {
        return "-".to_string();
    };
    let mut b = String::new();
    for s in &p.segments {
        match s {
            Segment::MoveTo(p) => write!(b, "M {} ", fs(&[p.x, p.y])),
            Segment::LineTo(p) => write!(b, "L {} ", fs(&[p.x, p.y])),
            Segment::CubeTo {
                c1,
                c2,
                to,
                continuation,
            } => write!(
                b,
                "C {} {}",
                fs(&[c1.x, c1.y, c2.x, c2.y, to.x, to.y]),
                if *continuation { "c " } else { "" }
            ),
            Segment::Close => write!(b, "Z "),
        }
        .unwrap();
    }
    b
}

/// The user-space points where a gradient is sampled.
const SAMPLES: [f64; 6] = [-20.0, 28.0, 76.0, 124.0, 172.0, 220.0];

struct Dump {
    b: String,
}

impl Dump {
    fn line(&mut self, depth: usize, text: std::fmt::Arguments<'_>) {
        writeln!(self.b, "{depth} {text}").unwrap();
    }

    fn gradient(&mut self, depth: usize, tag: &str, g: Option<&Arc<GradientPaint>>) {
        let Some(g) = g else { return };
        let mut b = String::new();
        if let Some(inv) = g.m.invert() {
            for y in SAMPLES {
                for x in SAMPLES {
                    let (lx, ly) = inv.apply(x, y);
                    match g.shader.color_at(lx, ly) {
                        Some(c) => write!(b, "c:{} ", rgba(c)).unwrap(),
                        None => b.push_str("c:none "),
                    }
                }
            }
        }
        self.line(depth, format_args!("{tag} GR {} {b}", m(g.m)));
    }

    fn pattern(&mut self, depth: usize, tag: &str, p: Option<&Arc<PatternPaint>>) {
        let Some(p) = p else { return };
        self.line(
            depth,
            format_args!(
                "{tag} PT {} {} {}",
                m(p.m),
                fs(&[p.x, p.y, p.cell_w, p.cell_h]),
                m(p.content_m)
            ),
        );
        self.group(depth + 1, &p.tile);
    }

    fn clip(&mut self, depth: usize, tag: &str, c: Option<&Arc<ClipPath>>) {
        let Some(c) = c else { return };
        self.line(
            depth,
            format_args!("{tag} CP {} {}", m(c.m), c.units.as_str()),
        );
        self.clip(depth + 1, "self", c.clip.as_ref());
        for k in &c.kids {
            self.line(
                depth + 1,
                format_args!("CC {} {} {}", m(k.m), rule(k.rule), path(k.path.as_ref())),
            );
            if let Some(t) = &k.text {
                self.text(depth + 2, t);
            }
            self.clip(depth + 2, "self", k.clip.as_ref());
        }
    }

    fn mask(&mut self, depth: usize, tag: &str, mk: Option<&Arc<Mask>>) {
        let Some(mk) = mk else { return };
        self.line(
            depth,
            format_args!(
                "{tag} MK {} {} {} {}",
                mk.units.as_str(),
                mk.content_units.as_str(),
                fs(&mk.region),
                mk.kind as u8
            ),
        );
        self.mask(depth + 1, "self", mk.mask.as_ref());
        self.group(depth + 1, &mk.kids);
    }

    fn marker(&mut self, depth: usize, tag: &str, mr: Option<&Arc<Marker>>) {
        let Some(mr) = mr else { return };
        self.line(
            depth,
            format_args!(
                "{tag} MR {} {} {} {} {} {} {}",
                fs(&[mr.ref_x, mr.ref_y, mr.width, mr.height]),
                bit(mr.units_stroke_width),
                bit(mr.orient.auto),
                bit(mr.orient.reversed),
                fs(&[mr.orient.angle]),
                m(mr.view_box_m),
                bit(mr.clip_to_viewport)
            ),
        );
        self.group(depth + 1, &mr.kids);
    }

    fn filter(&mut self, depth: usize, f: Option<&Arc<Filter>>) {
        let Some(f) = f else { return };
        self.line(
            depth,
            format_args!(
                "F {} {} {} {} {} [{}]",
                f.units.as_str(),
                f.primitive_units.as_str(),
                fs(&f.region),
                bit(f.region_invalid),
                bit(f.unbounded),
                f.unsupported
            ),
        );
        let input = |i: FilterInput| match i {
            FilterInput::SourceGraphic => "SG".to_string(),
            FilterInput::SourceAlpha => "SA".to_string(),
            FilterInput::Result(i) => format!("R{i}"),
        };
        for p in &f.primitives {
            let merge = p.merge_inputs.as_ref().map_or("-".to_string(), |nodes| {
                let parts: Vec<String> = nodes.iter().map(|n| input(*n)).collect();
                format!("[{}]", parts.join(","))
            });
            let blend = p.blend_mode.map_or(String::new(), |b| format!("{b:?}"));
            self.line(
                depth + 1,
                format_args!(
                    "FP {} {} {} {merge} {}{}{}{}{}{} {} {} {} {} {} {} [{blend}] {} {}",
                    p.kind as u8,
                    input(p.input),
                    input(p.input2),
                    bit(p.has_subregion),
                    bit(p.has_x),
                    bit(p.has_y),
                    bit(p.has_w),
                    bit(p.has_h),
                    bit(p.subregion_invalid),
                    fs(&[p.x, p.y, p.w, p.h]),
                    rgba(p.flood_color),
                    fs(&[p.dx, p.dy]),
                    fs(&[p.std_dev_x, p.std_dev_y]),
                    p.operator as u8,
                    fs(&p.k),
                    fs(&p.matrix),
                    p.space as u8
                ),
            );
        }
    }

    fn text(&mut self, depth: usize, t: &Text) {
        let anchors: Vec<String> = t.anchors.iter().map(usize::to_string).collect();
        let mut lengths = String::new();
        for l in &t.lengths {
            write!(
                lengths,
                "{}-{}:{}:{} ",
                l.start,
                l.end,
                fs(&[l.target]),
                bit(l.glyphs)
            )
            .unwrap();
        }
        self.line(
            depth,
            format_args!(
                "T {} {} [{}] {lengths}",
                m(t.m),
                fs(&[t.opacity]),
                anchors.join(",")
            ),
        );
        self.clip(depth + 1, "clip", t.clip_path.as_ref());
        self.mask(depth + 1, "mask", t.mask.as_ref());
        self.filter(depth + 1, t.filter.as_ref());
        // The style, the paints, the clip path and the mask of a run of
        // characters are written with its first character.
        fn same<T>(a: &Option<Arc<T>>, b: &Option<Arc<T>>) -> bool {
            match (a, b) {
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                (None, None) => true,
                _ => false,
            }
        }
        let mut prev: Option<(&TextChar, String)> = None;
        for c in &t.chars {
            self.line(
                depth + 1,
                format_args!(
                    "C {} {} {}{} {} {}",
                    c.r as u32,
                    fs(&[c.abs_x, c.abs_y]),
                    bit(c.has_abs_x),
                    bit(c.has_abs_y),
                    fs(&[c.dx, c.dy]),
                    fs(&[c.rotate_deg])
                ),
            );
            let line = style_line(&c.style);
            let run_continues = prev.as_ref().is_some_and(|(p, prev_line)| {
                *prev_line == line
                    && same(&p.clip_path, &c.clip_path)
                    && same(&p.mask, &c.mask)
                    && same(&p.fill_gradient, &c.fill_gradient)
                    && same(&p.stroke_gradient, &c.stroke_gradient)
                    && same(&p.fill_pattern, &c.fill_pattern)
                    && same(&p.stroke_pattern, &c.stroke_pattern)
            });
            if !run_continues {
                self.line(depth + 2, format_args!("ST {line}"));
                for d in &c.style.decorations {
                    self.line(
                        depth + 2,
                        format_args!("D {} {}", d.line.as_str(), style_line(&d.style)),
                    );
                }
                self.gradient(depth + 2, "fill", c.fill_gradient.as_ref());
                self.gradient(depth + 2, "stroke", c.stroke_gradient.as_ref());
                self.pattern(depth + 2, "fill", c.fill_pattern.as_ref());
                self.pattern(depth + 2, "stroke", c.stroke_pattern.as_ref());
                self.clip(depth + 2, "clip", c.clip_path.as_ref());
                self.mask(depth + 2, "mask", c.mask.as_ref());
            }
            prev = Some((c, line));
        }
    }

    fn group(&mut self, depth: usize, g: &Group) {
        self.line(
            depth,
            format_args!(
                "G {} {} {}",
                m(g.m),
                fs(&[g.opacity]),
                path(g.viewport_clip.as_ref())
            ),
        );
        self.clip(depth + 1, "clip", g.clip_path.as_ref());
        self.mask(depth + 1, "mask", g.mask.as_ref());
        self.filter(depth + 1, g.filter.as_ref());
        for k in &g.kids {
            self.node(depth + 1, k);
        }
    }

    fn node(&mut self, depth: usize, n: &Node) {
        match n {
            Node::Group(g) => self.group(depth, g),
            Node::Text(t) => self.text(depth, t),
            Node::Shape(s) => {
                self.line(depth, format_args!("S {} {}", m(s.m), path(Some(&s.path))));
                self.line(depth + 1, format_args!("ST {}", style_line(&s.style)));
                self.gradient(depth + 1, "fill", s.fill_gradient.as_ref());
                self.gradient(depth + 1, "stroke", s.stroke_gradient.as_ref());
                self.pattern(depth + 1, "fill", s.fill_pattern.as_ref());
                self.pattern(depth + 1, "stroke", s.stroke_pattern.as_ref());
                self.clip(depth + 1, "clip", s.clip_path.as_ref());
                self.mask(depth + 1, "mask", s.mask.as_ref());
                self.filter(depth + 1, s.filter.as_ref());
                self.marker(depth + 1, "start", s.marker_start.as_ref());
                self.marker(depth + 1, "mid", s.marker_mid.as_ref());
                self.marker(depth + 1, "end", s.marker_end.as_ref());
            }
        }
    }
}

fn scene_text(scene: &Scene) -> String {
    let mut d = Dump { b: String::new() };
    let i = scene.intrinsic;
    let (rw, rh) = i.ratio.unwrap_or_default();
    d.line(
        0,
        format_args!(
            "DOC {} {} {}{}{} {}",
            fs(&[scene.width_pt, scene.height_pt]),
            m(scene.root_m),
            bit(i.width.is_some()),
            bit(i.height.is_some()),
            bit(i.ratio.is_some()),
            fs(&[
                i.width.unwrap_or_default(),
                i.height.unwrap_or_default(),
                rw,
                rh
            ])
        ),
    );
    d.group(1, &scene.root);
    d.b
}

#[test]
fn scenes() {
    let Some(dir) = std::env::var_os("OMNIDOC_RECORD_DIR") else {
        eprintln!("scenes: skipped (OMNIDOC_RECORD_DIR is not set)");
        return;
    };
    let data =
        std::fs::read(std::path::Path::new(&dir).join("svg-scenes.bin")).expect("svg-scenes.bin");
    let corpus =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../testdata/svg/resvg");
    let only = std::env::var("SCENE_DOC").ok();

    let (mut docs, mut lines, mut differences) = (0, 0, Vec::new());
    let mut arc_split = 0usize;
    let mut r = Reader(&data);
    while !r.0.is_empty() {
        let name = r.str();
        let src = if r.u8() == 1 {
            r.bytes().to_vec()
        } else {
            std::fs::read(corpus.join(name)).unwrap_or_else(|e| panic!("{name}: {e}"))
        };
        let host = (r.u8() == 1).then(|| {
            let sheets = r.list().into_iter().map(Stylesheet::parse).collect();
            let ancestors = r.list().into_iter().map(host_element).collect();
            let c = r.take(4);
            HostContext {
                sheets,
                ancestors,
                color: Rgba8::new(c[0], c[1], c[2], c[3]),
                font_size_pt: f64::from_le_bytes(r.take(8).try_into().unwrap()),
                font_family: r.str().to_string(),
            }
        });
        let go_failed = r.u8() == 1;
        let (go_logs, want) = if go_failed {
            (0, "")
        } else {
            (r.u32() as usize, r.str())
        };
        if only.as_deref().is_some_and(|o| o != name) {
            continue;
        }

        let logs = Cell::new(0usize);
        let logf = |msg: &str| {
            logs.set(logs.get() + 1);
            if only.is_some() {
                eprintln!("log: {msg}");
            }
        };
        let scene = Scene::parse_with_host(&src, host.as_ref(), &logf);
        docs += 1;
        match (&scene, go_failed) {
            (Err(_), true) => {}
            (Err(e), false) => differences.push(format!("{name}: rust error {e}, go none")),
            (Ok(_), true) => differences.push(format!("{name}: go error, rust none")),
            (Ok(scene), false) => {
                let got = scene_text(scene);
                lines += want.lines().count();
                let result =
                    compare_with_rule(want, &got, TOLERANCE, &path_vertices, &mut arc_split);
                if let Err(e) = result {
                    differences.push(format!("{name}: {e}"));
                } else if logs.get() != go_logs {
                    differences.push(format!(
                        "{name}: go logs {go_logs} messages, rust {}",
                        logs.get()
                    ));
                }
            }
        }
    }
    eprintln!(
        "scenes: {docs} documents, {lines} lines, {} differences; rule arc split: {arc_split} lines",
        differences.len()
    );
    for d in differences.iter().take(40) {
        eprintln!("  {d:.400}");
    }
    assert!(
        differences.is_empty(),
        "{} documents differ from Go",
        differences.len()
    );
    assert!(only.is_some() || docs >= 900);
}
