//! Tests of `RasterDevice`: fills, groups, clips and masks, blend modes,
//! offscreen renders, strokes and glyphs.

use std::sync::Arc;

use omnidoc_raster::RasterDevice;
use omnidoc_render::{
    AlphaMask, BlendMode, Device, FillPaint, FillRule, GlyphFace, GlyphRef, IRect, LineCap,
    LineJoin, MaskPath, Matrix, Path, Pixmap, Rgba8, StrokePaint,
};

const WHITE: Rgba8 = Rgba8::new(255, 255, 255, 255);
const RED: Rgba8 = Rgba8::new(255, 0, 0, 255);
const BLUE: Rgba8 = Rgba8::new(0, 0, 255, 255);
const BLACK: Rgba8 = Rgba8::new(0, 0, 0, 255);

fn new_test_device(w: u32, h: u32) -> RasterDevice {
    RasterDevice::new(w, h, WHITE).expect("device")
}

/// The premultiplied pixel at `(x, y)`.
fn at(img: &Pixmap, x: u32, y: u32) -> Rgba8 {
    let i = (y * img.width + x) as usize * 4;
    Rgba8::new(
        img.data[i],
        img.data[i + 1],
        img.data[i + 2],
        img.data[i + 3],
    )
}

fn is_white(c: Rgba8) -> bool {
    c.r == 255 && c.g == 255 && c.b == 255
}

fn rect_path(x0: f64, y0: f64, x1: f64, y1: f64) -> Path {
    let mut p = Path::new();
    p.move_to(x0, y0);
    p.line_to(x1, y0);
    p.line_to(x1, y1);
    p.line_to(x0, y1);
    p.close();
    p
}

fn fill(color: Rgba8) -> FillPaint {
    FillPaint {
        color,
        ..Default::default()
    }
}

// --- Device ---

#[test]
fn device_fill_bounded() {
    let mut dev = new_test_device(100, 100);
    dev.fill(&rect_path(10.0, 10.0, 30.0, 30.0), &fill(RED));
    let img = dev.finish();
    let c = at(&img, 20, 20);
    assert!(c.r >= 200 && c.g <= 50, "inside fill = {c:?}, want red");
    assert!(is_white(at(&img, 50, 50)), "outside fill must stay white");
}

#[test]
fn device_clip_restricts_fill() {
    let mut dev = new_test_device(100, 100);
    dev.save();
    dev.push_clip(&rect_path(10.0, 10.0, 30.0, 30.0), FillRule::NonZero);
    dev.fill(&rect_path(0.0, 0.0, 100.0, 100.0), &fill(RED));
    dev.restore();
    let img = dev.finish();
    assert!(at(&img, 20, 20).r >= 200, "inside clip must be red");
    assert!(is_white(at(&img, 60, 60)), "outside clip must stay white");
}

#[test]
fn device_clip_popped_on_restore() {
    let mut dev = new_test_device(100, 100);
    dev.save();
    dev.push_clip(&rect_path(10.0, 10.0, 30.0, 30.0), FillRule::NonZero);
    dev.restore();
    dev.fill(&rect_path(0.0, 0.0, 100.0, 100.0), &fill(BLUE));
    assert!(
        at(&dev.finish(), 60, 60).b >= 200,
        "after restore the fill must be blue everywhere"
    );
}

fn donut_path(outer: f64, inner: f64) -> Path {
    let mut p = rect_path(outer, outer, 100.0 - outer, 100.0 - outer);
    p.segments
        .extend(rect_path(inner, inner, 100.0 - inner, 100.0 - inner).segments);
    p
}

#[test]
fn even_odd_leaves_hole() {
    let mut dev = new_test_device(100, 100);
    dev.fill(
        &donut_path(20.0, 40.0),
        &FillPaint {
            color: BLACK,
            rule: FillRule::EvenOdd,
            ..Default::default()
        },
    );
    let img = dev.finish();
    assert!(at(&img, 30, 30).r <= 50, "ring pixel must be black");
    assert!(
        is_white(at(&img, 50, 50)),
        "even-odd must leave the hole empty"
    );
}

#[test]
fn non_zero_fills_hole() {
    let mut dev = new_test_device(100, 100);
    dev.fill(&donut_path(20.0, 40.0), &fill(BLACK));
    assert!(
        at(&dev.finish(), 50, 50).r <= 50,
        "nonzero must fill the hole"
    );
}

#[test]
fn fill_alpha_blends() {
    let mut dev = new_test_device(100, 100);
    dev.fill(
        &rect_path(10.0, 10.0, 40.0, 40.0),
        &fill(Rgba8::new(0, 0, 0, 128)),
    );
    let c = at(&dev.finish(), 25, 25);
    assert!((110..=145).contains(&c.r), "50% black over white = {c:?}");
}

#[test]
fn draw_image_alpha_blends() {
    let mut dev = new_test_device(100, 100);
    let mut src = Pixmap::new(4, 4, omnidoc_render::AlphaKind::Straight);
    for p in src.data.chunks_exact_mut(4) {
        p.copy_from_slice(&[0, 0, 255, 255]);
    }
    let ctm = Matrix {
        a: 40.0,
        b: 0.0,
        c: 0.0,
        d: 40.0,
        e: 20.0,
        f: 20.0,
    };
    dev.draw_image(&src, ctm, 0.5, BlendMode::Normal);
    let c = at(&dev.finish(), 40, 40);
    assert!(
        c.b >= 200 && (100..=160).contains(&c.r),
        "50% blue image over white = {c:?}"
    );
}

#[test]
fn fill_off_canvas_no_op() {
    let mut dev = new_test_device(50, 50);
    dev.fill(&rect_path(100.0, 100.0, 200.0, 200.0), &fill(RED));
    let img = dev.finish();
    assert!(img.data.chunks_exact(4).all(|p| p[..3] == [255, 255, 255]));
}

// --- Groups ---

#[test]
fn group_opacity_no_seam_at_overlap() {
    let mut dev = new_test_device(100, 100);
    dev.begin_group(0.5, BlendMode::Normal, None, None);
    dev.fill(&rect_path(10.0, 10.0, 50.0, 50.0), &fill(RED));
    dev.fill(&rect_path(30.0, 30.0, 70.0, 70.0), &fill(BLUE));
    dev.end_group();
    let img = dev.finish();
    let (overlap, non_overlap) = (at(&img, 40, 40), at(&img, 60, 60));
    assert_eq!(
        overlap, non_overlap,
        "group opacity must composite one time, not for each child"
    );
    assert!(
        non_overlap.b >= 200 && (100..=160).contains(&non_overlap.r),
        "{non_overlap:?}"
    );
    assert!(is_white(at(&img, 90, 90)));
}

#[test]
fn nested_groups_composite() {
    let mut dev = new_test_device(100, 100);
    dev.begin_group(0.5, BlendMode::Normal, None, None);
    dev.begin_group(0.5, BlendMode::Normal, None, None);
    dev.fill(&rect_path(10.0, 10.0, 50.0, 50.0), &fill(BLACK));
    dev.end_group();
    dev.end_group();
    let img = dev.finish();
    let c = at(&img, 20, 20);
    assert!(
        (175..=210).contains(&c.r),
        "nested group opacity = {c:?}, want ~191"
    );
    assert!(is_white(at(&img, 90, 90)));
}

#[test]
fn group_mask_restricts_composite() {
    let mut dev = new_test_device(100, 100);
    let mut mask = AlphaMask::new(IRect {
        min_x: 0,
        min_y: 0,
        max_x: 100,
        max_y: 100,
    });
    for row in mask.data.chunks_exact_mut(100) {
        row[..50].fill(255);
    }
    dev.begin_group(1.0, BlendMode::Normal, Some(&Arc::new(mask)), None);
    dev.fill(&rect_path(0.0, 0.0, 100.0, 100.0), &fill(RED));
    dev.end_group();
    let img = dev.finish();
    let c = at(&img, 25, 50);
    assert!(c.r >= 200 && c.g <= 50, "inside mask = {c:?}");
    assert!(
        is_white(at(&img, 75, 50)),
        "the mask must drop the right half"
    );
}

#[test]
fn unbalanced_end_group_no_panic() {
    let mut dev = new_test_device(100, 100);
    dev.end_group();
    dev.fill(&rect_path(10.0, 10.0, 30.0, 30.0), &fill(RED));
    assert!(at(&dev.finish(), 20, 20).r >= 200);
}

#[test]
fn group_save_restore_cannot_corrupt_outer_clip() {
    let mut dev = new_test_device(100, 100);
    dev.save();
    dev.push_clip(&rect_path(10.0, 10.0, 30.0, 30.0), FillRule::NonZero);
    dev.begin_group(1.0, BlendMode::Normal, None, None);
    dev.save();
    dev.push_clip(&rect_path(0.0, 0.0, 100.0, 100.0), FillRule::NonZero);
    dev.restore();
    dev.restore(); // extra: must be clamped
    dev.restore(); // extra
    dev.fill(&rect_path(0.0, 0.0, 100.0, 100.0), &fill(RED));
    dev.end_group();
    dev.restore();
    let img = dev.finish();
    assert!(at(&img, 20, 20).r >= 200, "inside outer clip must be red");
    assert!(
        is_white(at(&img, 60, 60)),
        "extra restores in the group must not remove the outer clip"
    );
}

/// A group under clips is clipped one time: its edges are those of the same
/// content painted with no group. (A clip applied to each path of the
/// content and again to the group would make the edges lighter.)
#[test]
fn group_under_clips_is_clipped_once() {
    let paint = |group: bool| {
        let mut dev = new_test_device(100, 100);
        dev.save();
        dev.push_clip(&circle_path(50.0, 50.0, 40.3), FillRule::NonZero);
        dev.save();
        dev.push_clip(&circle_path(62.7, 47.1, 30.6), FillRule::EvenOdd);
        if group {
            dev.begin_group(1.0, BlendMode::Normal, None, None);
        }
        // Two paths that do not overlap, so that each clip edge is
        // painted one time with no group too.
        dev.fill(&rect_path(0.0, 0.0, 55.0, 100.0), &fill(RED));
        dev.fill(&rect_path(55.0, 0.0, 100.0, 100.0), &fill(RED));
        if group {
            dev.end_group();
        }
        dev.restore();
        dev.restore();
        dev.finish()
    };
    let (direct, grouped) = (paint(false), paint(true));
    let largest = direct
        .data
        .iter()
        .zip(&grouped.data)
        .map(|(a, b)| a.abs_diff(*b))
        .max();
    assert!(largest <= Some(2), "largest channel difference {largest:?}");
}

/// The clips of the scope around a group apply again after it, and a
/// restore after the group removes them.
#[test]
fn clips_apply_again_after_a_group() {
    let mut dev = new_test_device(100, 100);
    dev.save();
    dev.push_clip(&rect_path(10.0, 10.0, 30.0, 30.0), FillRule::NonZero);
    dev.begin_group(0.5, BlendMode::Normal, None, None);
    dev.save();
    dev.push_clip(&rect_path(0.0, 0.0, 50.0, 50.0), FillRule::NonZero);
    dev.end_group();
    dev.fill(&rect_path(0.0, 0.0, 100.0, 100.0), &fill(RED));
    dev.restore();
    dev.fill(&rect_path(50.0, 50.0, 100.0, 100.0), &fill(BLUE));
    let img = dev.finish();
    assert_eq!(at(&img, 20, 20), RED);
    assert!(is_white(at(&img, 40, 40)), "the outer clip applies");
    assert_eq!(at(&img, 70, 70), BLUE, "the restore removes the clip");
}

#[test]
fn open_group_is_composited_at_finish() {
    let mut dev = new_test_device(100, 100);
    dev.begin_group(0.5, BlendMode::Normal, None, None);
    dev.fill(&rect_path(10.0, 10.0, 50.0, 50.0), &fill(BLACK));
    let c = at(&dev.finish(), 20, 20);
    assert!((126..=129).contains(&c.r), "{c:?}");
}

/// With a mask, the opacity applies too.
#[test]
fn group_mask_and_opacity() {
    let mut dev = new_test_device(100, 100);
    let mut mask = AlphaMask::new(IRect {
        min_x: 0,
        min_y: 0,
        max_x: 100,
        max_y: 100,
    });
    for row in mask.data.chunks_exact_mut(100) {
        row[..50].fill(255);
    }
    dev.begin_group(0.5, BlendMode::Normal, None, Some(&Arc::new(mask)));
    dev.fill(&rect_path(0.0, 0.0, 100.0, 100.0), &fill(BLACK));
    dev.end_group();
    let img = dev.finish();
    let c = at(&img, 25, 50);
    assert!((126..=129).contains(&c.r), "{c:?}");
    assert!(is_white(at(&img, 75, 50)));
}

// --- Clip masks ---

fn circle_path(cx: f64, cy: f64, r: f64) -> Path {
    let k = r * 0.5522847498;
    let mut p = Path::new();
    p.move_to(cx + r, cy);
    p.cube_to(cx + r, cy + k, cx + k, cy + r, cx, cy + r);
    p.cube_to(cx - k, cy + r, cx - r, cy + k, cx - r, cy);
    p.cube_to(cx - r, cy - k, cx - k, cy - r, cx, cy - r);
    p.cube_to(cx + k, cy - r, cx + r, cy - k, cx + r, cy);
    p.close();
    p
}

/// Fills the device red through a group that `paths` clip.
fn red_through_clip_mask(paths: &[MaskPath<'_>]) -> Pixmap {
    let mut dev = new_test_device(100, 100);
    let mask = dev.build_clip_mask(paths);
    dev.begin_group(1.0, BlendMode::Normal, Some(&mask), None);
    dev.fill(&rect_path(0.0, 0.0, 100.0, 100.0), &fill(RED));
    dev.end_group();
    dev.finish()
}

#[test]
fn build_clip_mask_unions_non_overlapping_children() {
    let (l, r) = (circle_path(20.0, 50.0, 15.0), circle_path(80.0, 50.0, 15.0));
    let img = red_through_clip_mask(&[
        MaskPath {
            path: &l,
            rule: FillRule::NonZero,
        },
        MaskPath {
            path: &r,
            rule: FillRule::NonZero,
        },
    ]);
    for (x, y) in [(20, 50), (80, 50)] {
        let c = at(&img, x, y);
        assert!(
            c.r >= 200 && c.g <= 50,
            "circle center ({x},{y}) = {c:?}, want red"
        );
    }
    assert!(
        is_white(at(&img, 50, 50)),
        "between the circles must stay white"
    );
}

#[test]
fn build_clip_mask_mixed_rule() {
    let mut donut = rect_path(10.0, 10.0, 50.0, 50.0);
    donut
        .segments
        .extend(rect_path(20.0, 20.0, 40.0, 40.0).segments);
    let rect = rect_path(60.0, 10.0, 90.0, 40.0);
    let img = red_through_clip_mask(&[
        MaskPath {
            path: &donut,
            rule: FillRule::EvenOdd,
        },
        MaskPath {
            path: &rect,
            rule: FillRule::NonZero,
        },
    ]);
    let hole = at(&img, 30, 30);
    assert!(
        hole.r == 255 && hole.g == 255,
        "donut hole = {hole:?}, want white"
    );
    assert!(at(&img, 15, 15).g <= 50, "donut ring must be red");
    assert!(at(&img, 75, 25).g <= 50, "nonzero rect must be red");
}

#[test]
fn build_clip_mask_overlapping_even_odd() {
    let (a, b) = (
        rect_path(10.0, 10.0, 60.0, 60.0),
        rect_path(40.0, 40.0, 90.0, 90.0),
    );
    let img = red_through_clip_mask(&[
        MaskPath {
            path: &a,
            rule: FillRule::EvenOdd,
        },
        MaskPath {
            path: &b,
            rule: FillRule::EvenOdd,
        },
    ]);
    for (x, y) in [(50, 50), (20, 20), (80, 80)] {
        assert!(
            at(&img, x, y).g <= 50,
            "({x},{y}) must be red: each child is evaluated alone"
        );
    }
}

#[test]
fn build_clip_mask_empty_clips_to_nothing() {
    let img = red_through_clip_mask(&[]);
    assert!(
        is_white(at(&img, 50, 50)),
        "an empty clip path must clip to nothing"
    );
}

#[test]
fn build_clip_mask_circle_antialiased_edge() {
    let mut dev = new_test_device(100, 100);
    let circle = circle_path(50.0, 50.0, 20.0);
    let mask = dev.build_clip_mask(&[MaskPath {
        path: &circle,
        rule: FillRule::NonZero,
    }]);
    let off = (20.0 / std::f64::consts::SQRT_2) as i32 + 3;
    assert_eq!(mask.alpha_at(50 - off, 50 - off), 0);
    assert_eq!(mask.alpha_at(50, 50), 255);
}

// --- Blend modes (the separable blend math is tested in omnidoc-render) ---

fn fill_blend(backdrop: Rgba8, src: Rgba8, mode: &str) -> Rgba8 {
    let mut dev = new_test_device(50, 50);
    dev.fill(&rect_path(0.0, 0.0, 50.0, 50.0), &fill(backdrop));
    let blend = BlendMode::from_pdf_name(mode).unwrap_or_default();
    dev.fill(
        &rect_path(10.0, 10.0, 40.0, 40.0),
        &FillPaint {
            color: src,
            blend,
            ..Default::default()
        },
    );
    at(&dev.finish(), 25, 25)
}

#[test]
fn blend_modes_over_opaque() {
    let near = |got: u8, want: u8| got.abs_diff(want) <= 1;
    for (mode, want) in [
        ("Multiply", (0, 0, 0)),
        ("Screen", (255, 0, 255)),
        ("Darken", (0, 0, 0)),
        ("Lighten", (255, 0, 255)),
        ("Difference", (255, 0, 255)),
        ("Exclusion", (255, 0, 255)),
    ] {
        let c = fill_blend(RED, BLUE, mode);
        assert!(
            near(c.r, want.0) && near(c.g, want.1) && near(c.b, want.2),
            "{mode}: {c:?}, want {want:?}"
        );
    }
}

#[test]
fn blend_normal_unchanged() {
    for mode in ["", "Normal", "Compatible", "BogusMode"] {
        assert_eq!(
            fill_blend(RED, BLUE, mode),
            BLUE,
            "mode {mode:?} must be source-over"
        );
    }
}

#[test]
fn blend_luminosity_is_gray() {
    let c = fill_blend(Rgba8::new(128, 128, 128, 255), RED, "Luminosity");
    assert!(
        c.r == c.g && c.g == c.b,
        "Luminosity over gray = {c:?}, want achromatic"
    );
    assert!(
        (60..=90).contains(&c.r),
        "Luminosity level = {}, want ~76",
        c.r
    );
}

// --- Offscreen renders ---

#[test]
fn render_offscreen_returns_painted_pixels() {
    let mut dev = RasterDevice::new(20, 20, Rgba8::default()).unwrap();
    let got = dev
        .render_offscreen((20, 20), &mut |scratch| {
            scratch.fill(&rect_path(5.0, 5.0, 15.0, 15.0), &fill(RED))
        })
        .expect("the raster backend can rasterize");
    let c = at(&got, 10, 10);
    assert!(c.r == 255 && c.a == 255, "painted pixel = {c:?}");
    assert_eq!(at(&got, 1, 1).a, 0, "unpainted pixel must be transparent");
}

#[test]
fn render_offscreen_does_not_disturb_the_receiver() {
    let mut dev = RasterDevice::new(10, 10, Rgba8::default()).unwrap();
    let full = rect_path(0.0, 0.0, 10.0, 10.0);
    dev.render_offscreen((10, 10), &mut |scratch| {
        scratch.fill(&full, &fill(BLUE));
        // Leave state open: it must not leak into the receiver.
        scratch.save();
        scratch.push_clip(&full, FillRule::NonZero);
        scratch.begin_group(1.0, BlendMode::Normal, None, None);
    });
    dev.fill(&full, &fill(Rgba8::new(0, 255, 0, 255)));
    let c = at(&dev.finish(), 5, 5);
    assert!(
        c.g == 255 && c.b == 0,
        "the receiver must have only its own paint: {c:?}"
    );
}

#[test]
fn render_offscreen_degenerate_input() {
    let mut dev = RasterDevice::new(10, 10, Rgba8::default()).unwrap();
    for size in [(0, 0), (0, 5), (5, 0)] {
        let mut called = false;
        let got = dev.render_offscreen(size, &mut |_| called = true);
        assert!(got.is_none(), "size {size:?} must give None");
        assert!(!called, "size {size:?} must not call paint");
    }
}

#[test]
fn render_offscreen_result_is_caller_owned() {
    let mut dev = RasterDevice::new(8, 8, Rgba8::default()).unwrap();
    let mut got = dev.render_offscreen((8, 8), &mut |_| {}).expect("surface");
    let i = (4 * 8 + 4) * 4;
    got.data[i..i + 4].copy_from_slice(&[255, 0, 0, 255]);
    let c = at(&dev.finish(), 4, 4);
    assert!(
        c.r == 0 && c.a == 0,
        "a change to the result changed the device: {c:?}"
    );
}

// --- Glyphs ---

struct OneGlyph(Path);

impl GlyphFace for OneGlyph {
    fn outline(&self, gid: u16) -> Option<Path> {
        (gid == 7).then(|| self.0.clone())
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

// A synthetic outline in em space, so that the test needs no font.
#[test]
fn draw_glyph_matches_fill_glyph() {
    let mut outline = Path::new();
    outline.move_to(0.1, 0.0);
    outline.line_to(0.5, 0.9);
    outline.line_to(0.9, 0.0);
    outline.close();
    let face = OneGlyph(outline.clone());
    let m = Matrix::scale(40.0, -40.0).then(Matrix::translate(5.0, 45.0));

    let mut want = RasterDevice::new(50, 50, Rgba8::default()).unwrap();
    want.fill_glyph(&outline.transform(m), BLACK, BlendMode::Normal);
    let mut got = RasterDevice::new(50, 50, Rgba8::default()).unwrap();
    let glyph = GlyphRef {
        face: &face,
        gid: 7,
        chars: &['A'],
        transform: m,
        advance: 0.0,
        color: BLACK,
        blend: BlendMode::Normal,
    };
    got.draw_glyph(&glyph);
    got.draw_glyph(&GlyphRef { gid: 8, ..glyph }); // a missing glyph paints nothing
    let (want, got) = (want.finish(), got.finish());
    assert!(want.data.iter().any(|&b| b != 0), "the glyph must paint");
    assert_eq!(want.data, got.data);
}

/// A face that keeps its outline: `outline` gives nothing, so a glyph
/// paints only through `outline_shared`.
struct SharedGlyph(Arc<Path>);

impl GlyphFace for SharedGlyph {
    fn outline(&self, _gid: u16) -> Option<Path> {
        None
    }
    fn outline_shared(&self, _gid: u16) -> Option<Arc<Path>> {
        Some(self.0.clone())
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

// The font faces keep the outline of each glyph; a glyph drawn again is not
// decoded again.
#[test]
fn draw_glyph_paints_the_shared_outline() {
    let mut outline = Path::new();
    outline.move_to(0.1, 0.0);
    outline.line_to(0.5, 0.9);
    outline.line_to(0.9, 0.0);
    outline.close();
    let face = SharedGlyph(Arc::new(outline));
    let mut d = RasterDevice::new(50, 50, Rgba8::default()).unwrap();
    d.draw_glyph(&GlyphRef {
        face: &face,
        gid: 7,
        chars: &['A'],
        transform: Matrix::scale(40.0, -40.0).then(Matrix::translate(5.0, 45.0)),
        advance: 0.0,
        color: BLACK,
        blend: BlendMode::Normal,
    });
    assert!(
        d.finish().data.iter().any(|&b| b != 0),
        "the glyph must paint"
    );
}

// --- Strokes ---

fn line_path(x0: f64, y0: f64, x1: f64, y1: f64) -> Path {
    let mut p = Path::new();
    p.move_to(x0, y0);
    p.line_to(x1, y1);
    p
}

fn stroked(w: u32, h: u32, path: &Path, paint: StrokePaint) -> Pixmap {
    let mut dev = new_test_device(w, h);
    dev.stroke(path, &paint);
    dev.finish()
}

fn covered(img: &Pixmap, x: u32, y: u32) -> bool {
    let c = at(img, x, y);
    c.r < 200 || c.g < 200 || c.b < 200
}

fn black_stroke(width: f64) -> StrokePaint {
    StrokePaint {
        color: BLACK,
        width,
        ..Default::default()
    }
}

#[test]
fn stroke_round_cap() {
    let line = line_path(30.0, 50.0, 60.0, 50.0);
    let butt = stroked(
        100,
        100,
        &line,
        StrokePaint {
            miter_limit: 10.0,
            ..black_stroke(12.0)
        },
    );
    assert!(
        !covered(&butt, 62, 47),
        "butt cap must not cover past the line end"
    );
    let round = stroked(
        100,
        100,
        &line,
        StrokePaint {
            cap: LineCap::Round,
            miter_limit: 10.0,
            ..black_stroke(12.0)
        },
    );
    assert!(
        covered(&round, 62, 47),
        "round cap must cover the semicircle"
    );
}

#[test]
fn stroke_square_cap() {
    let line = line_path(30.0, 50.0, 60.0, 50.0);
    assert!(!covered(
        &stroked(100, 100, &line, black_stroke(12.0)),
        63,
        50
    ));
    let square = stroked(
        100,
        100,
        &line,
        StrokePaint {
            cap: LineCap::Square,
            ..black_stroke(12.0)
        },
    );
    assert!(
        covered(&square, 63, 50),
        "square cap must extend past the line end"
    );
}

fn corner_polyline(vx: f64, vy: f64) -> Path {
    let mut p = Path::new();
    p.move_to(vx, vy - 40.0);
    p.line_to(vx, vy);
    p.line_to(vx + 40.0, vy);
    p
}

#[test]
fn stroke_join_miter_vs_bevel() {
    let path = corner_polyline(50.0, 50.0);
    let miter = stroked(
        100,
        100,
        &path,
        StrokePaint {
            miter_limit: 10.0,
            ..black_stroke(16.0)
        },
    );
    assert!(
        covered(&miter, 44, 55),
        "miter join must cover the outer corner"
    );
    let bevel = stroked(
        100,
        100,
        &path,
        StrokePaint {
            join: LineJoin::Bevel,
            miter_limit: 10.0,
            ..black_stroke(16.0)
        },
    );
    assert!(
        !covered(&bevel, 44, 55),
        "bevel join must cut the outer corner"
    );
}

#[test]
fn stroke_miter_limit_fallback() {
    let mut sharp = Path::new();
    sharp.move_to(20.0, 48.0);
    sharp.line_to(60.0, 50.0);
    sharp.line_to(20.0, 52.0);
    let limited = stroked(
        120,
        100,
        &sharp,
        StrokePaint {
            miter_limit: 1.5,
            ..black_stroke(10.0)
        },
    );
    assert!(
        !covered(&limited, 75, 50),
        "above the miter limit the join must be a bevel"
    );
    let big = stroked(
        120,
        100,
        &sharp,
        StrokePaint {
            miter_limit: 100.0,
            ..black_stroke(10.0)
        },
    );
    assert!(
        covered(&big, 75, 50),
        "a large miter limit must keep the miter tip"
    );
}

#[test]
fn stroke_alpha_honored() {
    let paint = StrokePaint {
        color: Rgba8::new(0, 0, 0, 128),
        ..black_stroke(20.0)
    };
    let c = at(
        &stroked(100, 100, &line_path(10.0, 50.0, 90.0, 50.0), paint),
        50,
        50,
    );
    assert!((100..=160).contains(&c.r), "50% stroke center = {c:?}");
}

#[test]
fn stroke_clip_respected() {
    let mut dev = new_test_device(100, 100);
    dev.save();
    dev.push_clip(&rect_path(0.0, 0.0, 40.0, 100.0), FillRule::NonZero);
    dev.stroke(&line_path(10.0, 50.0, 90.0, 50.0), &black_stroke(10.0));
    dev.restore();
    let img = dev.finish();
    assert!(covered(&img, 20, 50));
    assert!(!covered(&img, 70, 50), "the stroke must be clipped");
}

#[test]
fn stroke_empty_path_no_panic() {
    let mut dev = new_test_device(50, 50);
    let paint = StrokePaint {
        width: 4.0,
        ..Default::default()
    };
    dev.stroke(&Path::new(), &paint);
    let mut p = Path::new();
    p.move_to(10.0, 10.0);
    dev.stroke(&p, &paint);
    dev.stroke(&line_path(10.0, 10.0, 10.0, 10.0), &paint);
    // Segments with no current point (the device accepts them).
    let mut q = Path::new();
    q.line_to(5.0, 5.0);
    q.cube_to(1.0, 1.0, 2.0, 2.0, 3.0, 3.0);
    q.close();
    q.close();
    q.cube_to(1.0, 1.0, 2.0, 2.0, 3.0, 3.0);
    dev.stroke(&q, &paint);
    dev.fill(&q, &fill(RED));
    dev.finish();
}

#[test]
fn stroke_dashed() {
    let paint = StrokePaint {
        dash_array: vec![10.0, 10.0],
        ..black_stroke(8.0)
    };
    let img = stroked(120, 60, &line_path(10.0, 30.0, 110.0, 30.0), paint);
    let on = (12..108).filter(|&x| covered(&img, x, 30)).count();
    assert!(
        on > 0 && on < 96,
        "a dashed stroke must have dashes and gaps (on = {on} of 96)"
    );
}

// A zero width is the thinnest line, and a miter limit below 1 is the PDF
// default (10).
#[test]
fn stroke_zero_width_and_default_miter() {
    let img = stroked(
        100,
        100,
        &line_path(10.0, 50.5, 90.0, 50.5),
        black_stroke(0.0),
    );
    assert!(
        covered(&img, 50, 50),
        "a zero-width stroke must paint a 1 px line"
    );
    let miter = stroked(100, 100, &corner_polyline(50.0, 50.0), black_stroke(16.0));
    assert!(covered(&miter, 44, 55), "miter limit 0 must act as 10");
}
