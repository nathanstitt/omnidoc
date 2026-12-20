//! Tests of the interpreter paths for images, shadings, patterns, tint
//! transforms, soft masks, the operator limit and the sinks, with a fake
//! `Resources`.

#[path = "support/recorder.rs"]
mod recorder;

use std::sync::Arc;

use omnidoc_content::{
    ExtGStateParams, Form, Glyph, GlyphSource, Interpreter, Options, Resources, SoftMask,
    TintTransform, VectorKind, VectorOp,
};
use omnidoc_pdf::Dict;
use omnidoc_render::{AlphaKind, BlendMode, Matrix, Path, Pixmap, Rgba8, Shader};
use recorder::{Op, Recorder};

struct Const(Rgba8);

impl Shader for Const {
    fn color_at(&self, _: f64, _: f64) -> Option<Rgba8> {
        Some(self.0)
    }
}

/// Resources with one of each kind: image `Im`, shading `Sh`, pattern `P1`,
/// colour space `Sep` (tint t to CMYK `0 t 0 0`), and the ExtGState entries
/// `Half` (fill alpha 0.5) and `Mask` (a soft mask that fills a rectangle).
struct Fake;

/// A font whose each byte is a glyph of one unit square.
struct Square;

impl GlyphSource for Square {
    fn decode_string(&self, s: &[u8]) -> Vec<Glyph> {
        let mut outline = Path::new();
        outline.move_to(0.0, 0.0);
        outline.line_to(1.0, 0.0);
        outline.line_to(1.0, 1.0);
        outline.close();
        s.iter()
            .map(|&c| Glyph {
                code: u32::from(c),
                width: 1.0,
                rune: u32::from(c),
                more_runes: Default::default(),
                is_space: false,
                outline: Some(outline.clone()),
            })
            .collect()
    }
}

/// A font whose each byte is a glyph of one em that is the characters
/// `f` and then `more` (a ligature).
struct Ligature {
    more: Arc<[u32]>,
}

impl GlyphSource for Ligature {
    fn decode_string(&self, s: &[u8]) -> Vec<Glyph> {
        s.iter()
            .map(|&c| Glyph {
                code: u32::from(c),
                width: 1.0,
                rune: u32::from('f'),
                more_runes: self.more.clone(),
                is_space: false,
                outline: None,
            })
            .collect()
    }
}

impl Resources for Fake {
    fn font(&self, name: &str) -> Option<Arc<dyn GlyphSource>> {
        match name {
            "Sq" => Some(Arc::new(Square)),
            // `fi`, and a glyph of 256 characters.
            "Fi" => Some(Arc::new(Ligature {
                more: Arc::from([u32::from('i')]),
            })),
            "Long" => Some(Arc::new(Ligature {
                more: Arc::from([u32::from('x'); 255]),
            })),
            _ => None,
        }
    }
    fn image(&self, name: &str, _: Rgba8) -> Option<Arc<Pixmap>> {
        (name == "Im").then(|| Arc::new(Pixmap::new(2, 2, AlphaKind::Straight)))
    }
    fn inline_image(&self, _: &Dict, data: &[u8], _: Rgba8) -> Option<Arc<Pixmap>> {
        (data == b"ok").then(|| Arc::new(Pixmap::new(1, 1, AlphaKind::Straight)))
    }
    fn form(&self, _: &str) -> Option<Form> {
        None
    }
    fn shading(&self, name: &str) -> Option<Arc<dyn Shader>> {
        (name == "Sh").then(|| Arc::new(Const(Rgba8::new(0, 0, 255, 255))) as Arc<dyn Shader>)
    }
    fn pattern(&self, name: &str) -> Option<(Arc<dyn Shader>, Matrix)> {
        let shader = Arc::new(Const(Rgba8::new(0, 0, 255, 255))) as Arc<dyn Shader>;
        (name == "P1").then(|| (shader, Matrix::translate(3.0, 4.0)))
    }
    fn color_space(&self, name: &str) -> Option<Arc<TintTransform>> {
        let eval = |t: &[f64]| vec![0.0, t.first().copied().unwrap_or(0.0), 0.0, 0.0];
        (name == "Sep").then(|| {
            Arc::new(TintTransform {
                eval: Box::new(eval),
                alternate_comps: 4,
            })
        })
    }
    fn ext_gstate(&self, name: &str) -> Option<ExtGStateParams> {
        match name {
            "Half" => Some(ExtGStateParams {
                fill_alpha: Some(0.5),
                ..Default::default()
            }),
            "Mask" => Some(ExtGStateParams {
                soft_mask: Some(Arc::new(SoftMask {
                    alpha_only: false,
                    content: (*b"1 g 0 0 5 5 re f").into(),
                    resources: None,
                    matrix: Matrix::IDENTITY,
                    bbox: Some([0.0, 0.0, 10.0, 10.0]),
                })),
                ..Default::default()
            }),
            "NoMask" => Some(ExtGStateParams {
                explicit_none: true,
                ..Default::default()
            }),
            _ => None,
        }
    }
}

fn run_with(content: &str, opts: Options<'_>) -> Vec<Op> {
    let mut dev = Recorder::new(100, 100);
    Interpreter::new(&mut dev, Some(Arc::new(Fake)), Matrix::IDENTITY, opts)
        .run(content.as_bytes());
    dev.ops
}

fn run(content: &str) -> Vec<Op> {
    run_with(content, Options::default())
}

fn kinds(ops: &[Op]) -> String {
    ops.iter()
        .map(|op| match op {
            Op::Fill(..) => "fill",
            Op::Stroke(..) => "stroke",
            Op::Image { .. } => "image",
            Op::Shading(..) => "shading",
            Op::PushClip(..) => "clip",
            Op::BeginGroup { .. } => "begin",
            Op::EndGroup => "end",
            Op::Save => "save",
            Op::Restore => "restore",
            Op::LumMask { .. } => "lum",
            _ => "other",
        })
        .collect::<Vec<_>>()
        .join(" ")
}

// A Separation colour goes through its tint transform, for fill and stroke.
#[test]
fn separation_tint_transform() {
    let ops = run("/Sep cs 1 scn 0 0 9 9 re f /Sep CS 1 SCN 0 0 m 9 9 l S");
    let (Op::Fill(_, fill), Op::Stroke(_, stroke)) = (&ops[0], &ops[1]) else {
        panic!("{}", kinds(&ops))
    };
    // CMYK 0 1 0 0 is magenta.
    assert_eq!(fill.color, Rgba8::new(255, 0, 255, 255));
    assert_eq!(stroke.color, Rgba8::new(255, 0, 255, 255));
}

// An image XObject is drawn with the CTM and the alpha of the graphics state.
#[test]
fn image_xobject_with_alpha() {
    let ops = run("/Half gs 10 0 0 10 5 5 cm /Im Do");
    let [Op::Image {
        ctm, alpha, blend, ..
    }] = &ops[..]
    else {
        panic!("{}", kinds(&ops))
    };
    assert_eq!((*alpha, *blend), (0.5, BlendMode::Normal));
    assert_eq!((ctm.a, ctm.e), (10.0, 5.0));
    assert_eq!(kinds(&run("BI /W 1 ID ok EI")), "image");
    assert_eq!(kinds(&run("BI /W 1 ID no EI")), "");
}

// `sh` paints a shading; a missing shading is skipped.
#[test]
fn sh_operator() {
    assert_eq!(kinds(&run("/Sh sh")), "shading");
    assert_eq!(kinds(&run("/Nope sh")), "");
}

// A shading pattern fills through a clip. A device colour clears the
// pattern, and a missing pattern falls back to a plain fill.
#[test]
fn pattern_fills() {
    assert_eq!(
        kinds(&run("/Pattern cs /P1 scn 0 0 9 9 re f")),
        "save clip shading restore"
    );
    assert_eq!(
        kinds(&run("/Pattern cs /P1 scn 1 0 0 rg 0 0 9 9 re f")),
        "fill"
    );
    assert_eq!(kinds(&run("/Pattern cs /Nope scn 0 0 9 9 re f")), "fill");
}

// A paint call under a soft mask runs in a group, and the mask form is
// rendered with its /BBox clip. `/SMask /None` removes the mask.
#[test]
fn soft_mask_group() {
    let ops = run("/Mask gs 0 0 9 9 re f /NoMask gs 0 0 9 9 re f");
    assert_eq!(kinds(&ops), "lum save begin fill end restore fill");
    let Op::LumMask {
        size,
        alpha_only,
        body,
        id,
    } = &ops[0]
    else {
        panic!()
    };
    assert_eq!((*size, *alpha_only, *id), ((100, 100), false, 0));
    assert_eq!(kinds(body), "clip fill");
    let Op::BeginGroup {
        alpha, soft, clip, ..
    } = &ops[2]
    else {
        panic!()
    };
    assert_eq!((*alpha, *soft, *clip), (1.0, 0, -1));
}

// Rule `content-text-softmask`: glyphs are painted under the soft mask as
// each other paint is (ISO 32000-1 11.6.5); a shown string is one group.
// Invisible text (mode 3) paints nothing and makes no group.
#[test]
fn text_under_soft_mask() {
    let ops = run("/Mask gs BT /Sq 1 Tf (ab) Tj ET");
    assert_eq!(kinds(&ops), "lum save begin other other end restore");
    assert!(matches!(ops[3], Op::FillGlyph(..)));
    let ops = run("/Mask gs BT /Sq 1 Tf 1 Tr (a) Tj ET");
    assert_eq!(kinds(&ops), "lum save begin stroke end restore");
    assert_eq!(kinds(&run("/Mask gs BT /Sq 1 Tf 3 Tr (a) Tj ET")), "");
    assert_eq!(kinds(&run("BT /Sq 1 Tf (a) Tj ET")), "other");
}

// Rule `content-pattern-sink`: a pattern fill goes to the graphics sink as
// each other fill does.
#[test]
fn pattern_fill_goes_to_the_graphics_sink() {
    let mut seen: Vec<VectorOp> = Vec::new();
    let mut sink = |op: VectorOp| seen.push(op);
    let opts = Options {
        graphics_sink: Some(&mut sink),
        ..Default::default()
    };
    run_with("/Pattern cs /P1 scn 0 0 9 9 re f", opts);
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].kind, VectorKind::Fill);
    assert_eq!(seen[0].path.segments.len(), 5);
}

// The interpreter stops after `max_ops` operators.
#[test]
fn max_ops_cap() {
    let content = "0 0 1 1 re f ".repeat(10);
    let opts = Options {
        max_ops: Some(6),
        ..Default::default()
    };
    // Each rectangle is two operators (re, f).
    assert_eq!(run_with(&content, opts).len(), 3);
}

// The graphics sink receives each fill and stroke.
#[test]
fn graphics_sink() {
    let mut seen: Vec<VectorOp> = Vec::new();
    let mut sink = |op: VectorOp| seen.push(op);
    let opts = Options {
        graphics_sink: Some(&mut sink),
        ..Default::default()
    };
    run_with("0 0 9 9 re f 2 w 0 0 m 9 9 l S", opts);
    assert_eq!(seen.len(), 2);
    assert_eq!(
        (seen[0].kind, seen[0].stroke_width),
        (VectorKind::Fill, 0.0)
    );
    assert_eq!(
        (seen[1].kind, seen[1].stroke_width),
        (VectorKind::Stroke, 2.0)
    );
    assert_eq!(seen[0].path.segments.len(), 5);
}

/// The text glyphs of `content`.
fn text_glyphs(content: &str) -> Vec<omnidoc_content::TextGlyph> {
    let mut seen = Vec::new();
    let mut sink = |g| seen.push(g);
    let opts = Options {
        text_sink: Some(&mut sink),
        ..Default::default()
    };
    run_with(content, opts);
    seen
}

// A glyph of more than one character gives each of them, in its extent
// along its baseline: one em of 10 units, in a line that goes down the
// page (a quarter turn).
#[test]
fn a_ligature_gives_each_character_along_its_baseline() {
    let at = |g: &omnidoc_content::TextGlyph| (g.rune, g.x, g.y, g.advance);
    let turned = text_glyphs("BT /Fi 10 Tf 0 1 -1 0 50 20 Tm (a) Tj ET");
    assert_eq!(turned.len(), 2);
    let (a, b) = (at(&turned[0]), at(&turned[1]));
    assert_eq!((a.0, b.0), (u32::from('f'), u32::from('i')));
    assert!((a.1 - b.1).abs() < 1e-9, "{a:?} {b:?}");
    assert!(((b.2 - a.2).abs() - 5.0).abs() < 1e-9, "{a:?} {b:?}");
    assert!((a.3 - 5.0).abs() < 1e-9 && (b.3 - 5.0).abs() < 1e-9);
    // An /ActualText span splits its extent the same way.
    let span = "BT /Sq 10 Tf 0 1 -1 0 50 20 Tm /Span <</ActualText (fi)>> BDC (a) Tj EMC ET";
    let turned = text_glyphs(span);
    assert_eq!(turned.len(), 2);
    let (a, b) = (at(&turned[0]), at(&turned[1]));
    assert!((a.1 - b.1).abs() < 1e-9, "{a:?} {b:?}");
    assert!(((b.2 - a.2).abs() - 5.0).abs() < 1e-9, "{a:?} {b:?}");
}

// The characters past the first of the glyphs of a page have a budget;
// past it a glyph gives its first character.
#[test]
fn ligature_text_has_a_page_budget() {
    let n = 2000;
    let content = format!("BT /Long 1 Tf ({}) Tj ET", "a".repeat(n));
    let count = text_glyphs(&content).len();
    assert!(count <= n + 64 * 1024, "{count} text glyphs for {n} glyphs");
    assert!(count > n, "{count}");
}

// With no font the pen moves half an em for each byte, and the text sink
// gets no glyph.
#[test]
fn text_sink_with_no_font() {
    let mut count = 0;
    let mut sink = |_| count += 1;
    let opts = Options {
        text_sink: Some(&mut sink),
        ..Default::default()
    };
    assert_eq!(kinds(&run_with("BT /F1 12 Tf (abc) Tj ET", opts)), "");
    assert_eq!(count, 0);
}
