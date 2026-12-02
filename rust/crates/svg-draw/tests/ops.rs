//! Differential test of the SVG draw against Go (parity unit 1: the Device
//! op stream). Go `pkg/omnidoc/devicerecord_test.go` records the Device
//! calls of the page of each resvg test file:
//!
//!     OMNIDOC_RECORD_DIR=/abs/dir OMNIDOC_RECORD_ONLY=svg- go test ./pkg/omnidoc -run TestRecordDeviceOps
//!     OMNIDOC_RECORD_DIR=/abs/dir cargo test -p omnidoc-svg-draw --test ops -- --nocapture
//!
//! With no `OMNIDOC_RECORD_DIR` the test does nothing.
//!
//! Text is not ported yet: a document whose scene has a text is counted
//! and not compared.

use std::sync::Arc;

use omnidoc_layout::{Item, Page, VectorItem};
use omnidoc_layout_paint::paint_page;
use omnidoc_odr::{compare_with, Op, Recorder};
use omnidoc_render::{Device, Matrix, Path, Pixmap, Rgba8, Segment};
use omnidoc_svg::scene::{ClipPath, Group, Mask, Node, PatternPaint, Scene};
use omnidoc_svg_draw::Renderer;

/// PARITY-CONTRACT.md: a coordinate of the op stream can differ by 1e-6
/// device pixels.
const TOLERANCE: f64 = 1e-6;
/// The mean difference of an image that comes from a rasterized surface
/// (the result of a filter).
const IMAGE_TOLERANCE: f64 = 1.0;
/// The recordings are at 150 DPI.
const SCALE: f64 = 150.0 / 72.0;

/// Renders an offscreen surface with the raster backend.
fn render_offscreen(size: (u32, u32), paint: &mut dyn FnMut(&mut dyn Device)) -> Option<Pixmap> {
    let mut dev = omnidoc_raster::RasterDevice::new(size.0, size.1, Rgba8::default())?;
    paint(&mut dev);
    Some(dev.finish())
}

/// Named rule "arc split" (see PORTING.md, "SVG geometry"): an arc of a
/// quarter turn within rounding is one cubic or two. This keeps the
/// vertices of each path: a cubic that is a continuation is removed, and
/// another cubic is a line to its end point.
fn keep_vertices(ops: &mut [Op]) {
    fn path(p: &mut Path) {
        p.segments.retain(|s| {
            !matches!(
                s,
                Segment::CubeTo {
                    continuation: true,
                    ..
                }
            )
        });
        for s in &mut p.segments {
            if let Segment::CubeTo { to, .. } = *s {
                *s = Segment::LineTo(to);
            }
        }
    }
    for op in ops {
        match op {
            Op::Fill(p, _) | Op::Stroke(p, _) | Op::PushClip(p, _) | Op::FillGlyph(p, ..) => {
                path(p);
            }
            Op::BuildClipMask { paths, .. } => paths.iter_mut().for_each(|(p, _)| path(p)),
            Op::LumMask { body, .. } | Op::Offscreen { body, .. } => keep_vertices(body),
            _ => {}
        }
    }
}

fn has_defined_mask(ops: &[Op]) -> bool {
    ops.iter().any(|op| match op {
        Op::DefineMask { .. } => true,
        Op::LumMask { body, .. } | Op::Offscreen { body, .. } => has_defined_mask(body),
        _ => false,
    })
}

fn clip_has_text(c: &ClipPath) -> bool {
    c.kids
        .iter()
        .any(|k| k.text.is_some() || k.clip.as_deref().is_some_and(clip_has_text))
        || c.clip.as_deref().is_some_and(clip_has_text)
}

fn mask_has_text(m: &Mask) -> bool {
    group_has_text(&m.kids) || m.mask.as_deref().is_some_and(mask_has_text)
}

fn pattern_has_text(p: Option<&Arc<PatternPaint>>) -> bool {
    p.is_some_and(|p| group_has_text(&p.tile))
}

/// True if a text is in the group, or in a clip path, a mask, a marker or
/// a pattern that the group uses.
fn group_has_text(g: &Group) -> bool {
    g.clip_path.as_deref().is_some_and(clip_has_text)
        || g.mask.as_deref().is_some_and(mask_has_text)
        || g.kids.iter().any(|k| match k {
            Node::Text(_) => true,
            Node::Group(g) => group_has_text(g),
            Node::Shape(s) => {
                s.clip_path.as_deref().is_some_and(clip_has_text)
                    || s.mask.as_deref().is_some_and(mask_has_text)
                    || pattern_has_text(s.fill_pattern.as_ref())
                    || pattern_has_text(s.stroke_pattern.as_ref())
                    || [&s.marker_start, &s.marker_mid, &s.marker_end]
                        .into_iter()
                        .flatten()
                        .any(|m| group_has_text(&m.kids))
            }
        })
}

fn svg_files(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            svg_files(&p, out);
        } else if p.extension().is_some_and(|x| x == "svg") {
            out.push(p);
        }
    }
}

#[test]
fn ops() {
    let Some(dir) = std::env::var_os("OMNIDOC_RECORD_DIR") else {
        eprintln!("ops: skipped (OMNIDOC_RECORD_DIR is not set)");
        return;
    };
    let odr_dir = std::path::Path::new(&dir).join("odr");
    let corpus =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../testdata/svg/resvg");
    let mut files = Vec::new();
    svg_files(&corpus, &mut files);
    files.sort();
    let only = std::env::var("SVG_DOC").ok();

    let (mut compared, mut ops, mut with_text, mut no_recording) = (0, 0, 0, 0);
    // The counts of the named rules.
    let (mut arc_split, mut combined_masks) = (0, 0);
    let mut differences = Vec::new();
    // The resvg files, and then the generated documents (`svgx-<name>`),
    // whose sources Go writes next to the recordings.
    let mut inputs: Vec<(String, std::path::PathBuf)> = files
        .iter()
        .map(|path| {
            let rel = path.strip_prefix(&corpus).unwrap().with_extension("");
            let name = format!("svg-{}", rel.to_string_lossy().replace('/', "-"));
            (name, path.clone())
        })
        .collect();
    let mut generated = Vec::new();
    svg_files(&odr_dir, &mut generated);
    generated.sort();
    inputs.extend(generated.iter().map(|path| {
        let name = path.file_stem().unwrap().to_string_lossy().into_owned();
        (name, path.clone())
    }));
    for (name, path) in &inputs {
        if only.as_deref().is_some_and(|o| o != name.as_str()) {
            continue;
        }
        let Ok(odr) = std::fs::read(odr_dir.join(format!("{name}-p1.odr"))) else {
            no_recording += 1;
            continue;
        };
        let want = omnidoc_odr::parse(&odr).unwrap_or_else(|e| panic!("{name}: {e}"));
        let src = std::fs::read(path).unwrap();
        let scene = Scene::parse(&src, &|_| {}).unwrap_or_else(|e| panic!("{name}: {e}"));
        if group_has_text(&scene.root) {
            with_text += 1;
            continue;
        }
        let verbose = only.is_some();
        let logf = move |m: &str| {
            if verbose {
                eprintln!("  log: {m}");
            }
        };
        // The page of the Go SVG frontend: one vector item of the size of
        // the document.
        let (w_pt, h_pt) = (scene.width_pt, scene.height_pt);
        let page = Page {
            width_pt: w_pt,
            height_pt: h_pt,
            items: vec![Item::Vector(VectorItem {
                scene: Arc::new(Renderer::new(scene, Arc::new(logf))),
                x_pt: 0.0,
                y_pt: 0.0,
                w_pt,
                h_pt,
            })],
        };
        let mut dev = Recorder::new(want.width, want.height);
        dev.offscreen = Some(render_offscreen);
        paint_page(&mut dev, &page, Matrix::scale(SCALE, SCALE), None);
        compared += 1;
        ops += want.ops.len();
        combined_masks += usize::from(has_defined_mask(&want.ops));
        let (mut want_ops, mut got_ops) = (want.ops, dev.ops);
        if let Err(e) = compare_with(&want_ops, &got_ops, TOLERANCE, IMAGE_TOLERANCE) {
            keep_vertices(&mut want_ops);
            keep_vertices(&mut got_ops);
            match compare_with(&want_ops, &got_ops, TOLERANCE, IMAGE_TOLERANCE) {
                Ok(()) => arc_split += 1,
                Err(_) => differences.push(format!("{name}: {e}")),
            }
        }
    }
    eprintln!(
        "ops: {} resvg files and {} generated documents, {compared} compared ({ops} ops), {} differences; not compared: {with_text} with text, {no_recording} with no recording",
        files.len(),
        generated.len(),
        differences.len()
    );
    eprintln!(
        "ops: rule arc split: {arc_split} pages; rule combined clip mask (the pixels are not compared): {combined_masks} pages"
    );
    for d in differences.iter().take(60) {
        eprintln!("  {d:.300}");
    }
    assert!(
        differences.is_empty(),
        "{} pages differ from Go",
        differences.len()
    );
    assert!(only.is_some() || (compared >= 400 && generated.len() >= 19));
}
