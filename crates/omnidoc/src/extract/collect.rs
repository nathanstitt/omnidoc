//! The glyphs, ruling lines and images of a page (Go `collect.go`).

use std::sync::Arc;

use omnidoc_content::{
    ExtGStateParams, Form, GlyphSource, Interpreter, Resources, TextGlyph, TintTransform,
    VectorKind, VectorOp,
};
use omnidoc_pdf::{Dict, Document};
use omnidoc_raster::PageResources;
use omnidoc_render::{
    BlendMode, Device, FillPaint, FillRule, GlyphRef, GroupMask, MaskPath, Matrix, Path, Pixmap,
    Rgba8, Segment, Shader, StrokePaint,
};

use super::images::{ClipBox, ImageRef};
use super::{log, Glyph, Logf, Rule};

/// A stroke wider than this, or a filled bar thicker than this, is content,
/// not a ruling line.
const MAX_RULE_THICKNESS: f64 = 3.0;
/// The most that a segment can move on its minor axis and be straight.
const STRAIGHT_TOL: f64 = 0.75;
/// A shorter segment is not a rule.
const MIN_RULE_LENGTH: f64 = 3.0;
/// The limit on the operators of a content stream.
const MAX_OPS: usize = 5_000_000;

/// What the collection of a page gives.
#[derive(Default)]
pub(crate) struct PageContent {
    pub glyphs: Vec<Glyph>,
    pub rules: Vec<Rule>,
    pub images: Vec<ImageRef>,
    pub width: f64,
}

/// The budget, in bytes of RGBA pixels, of the images that the extraction of
/// one document keeps. Go keeps each image that a page paints, with no
/// limit, so a small file that paints a large image many times takes much
/// memory.
pub(crate) const MAX_IMAGE_BYTES: usize = 512 << 20;

/// The image budget left for a document.
pub(crate) struct ImageBudget {
    pub left: usize,
    pub logged: bool,
}

impl Default for ImageBudget {
    fn default() -> Self {
        ImageBudget {
            left: MAX_IMAGE_BYTES,
            logged: false,
        }
    }
}

/// Go `isWhitespaceGlyph`: a glyph of code 32 is a space only if it has no
/// character or a space character. A subset font can give code 32 a visible
/// glyph.
fn is_whitespace_glyph(g: &TextGlyph) -> bool {
    // Go `unicode.IsSpace`: the Latin-1 spaces and the White_Space property.
    g.is_space && (g.rune == 0 || char::from_u32(g.rune).is_some_and(char::is_whitespace))
}

fn glyph(g: &TextGlyph) -> Glyph {
    Glyph {
        rune: g.rune,
        x: g.x,
        y: g.y,
        x1: g.x + g.advance,
        size: g.size_pt,
        is_space: is_whitespace_glyph(g),
    }
}

/// Go `collector.vector`: the rules of a painted path.
fn vector_rules(op: &VectorOp, rules: &mut Vec<Rule>) {
    match op.kind {
        VectorKind::Stroke if op.stroke_width <= MAX_RULE_THICKNESS => {
            stroked_rules(&op.path, rules)
        }
        VectorKind::Stroke => {}
        VectorKind::Fill => filled_bar_rules(&op.path, rules),
    }
}

/// Go `rulesFromStrokedSegments`: each straight segment that is near
/// horizontal or vertical.
fn stroked_rules(p: &Path, rules: &mut Vec<Rule>) {
    let mut pen = None;
    for s in &p.segments {
        match *s {
            Segment::MoveTo(pt) => pen = Some(pt),
            Segment::LineTo(pt) => {
                if let Some(from) = pen {
                    record_segment(from.x, from.y, pt.x, pt.y, rules);
                }
                pen = Some(pt);
            }
            Segment::CubeTo { to, .. } => pen = Some(to),
            // The closing segment is not a rule (Go does not keep the start
            // of the subpath).
            Segment::Close => pen = None,
        }
    }
}

fn record_segment(x0: f64, y0: f64, x1: f64, y1: f64, rules: &mut Vec<Rule>) {
    let (dx, dy) = ((x1 - x0).abs(), (y1 - y0).abs());
    if dy <= STRAIGHT_TOL && dx >= MIN_RULE_LENGTH {
        rules.push(Rule {
            horizontal: true,
            a: (y0 + y1) / 2.0,
            b0: x0.min(x1),
            b1: x0.max(x1),
        });
    } else if dx <= STRAIGHT_TOL && dy >= MIN_RULE_LENGTH {
        rules.push(Rule {
            horizontal: false,
            a: (x0 + x1) / 2.0,
            b0: y0.min(y1),
            b1: y0.max(y1),
        });
    }
}

/// Go `rulesFromFilledBars`: each thin filled subpath of 3 points or more.
fn filled_bar_rules(p: &Path, rules: &mut Vec<Rule>) {
    for (min_x, min_y, max_x, max_y) in subpath_bounds(p) {
        let (w, h) = (max_x - min_x, max_y - min_y);
        if h <= MAX_RULE_THICKNESS && w >= MIN_RULE_LENGTH {
            rules.push(Rule {
                horizontal: true,
                a: (min_y + max_y) / 2.0,
                b0: min_x,
                b1: max_x,
            });
        } else if w <= MAX_RULE_THICKNESS && h >= MIN_RULE_LENGTH {
            rules.push(Rule {
                horizontal: false,
                a: (min_x + max_x) / 2.0,
                b0: min_y,
                b1: max_y,
            });
        }
    }
}

/// Go `subpathBounds`: the box of the points of each subpath that has 3
/// points or more. The control points of a curve count.
fn subpath_bounds(p: &Path) -> Vec<(f64, f64, f64, f64)> {
    let mut out = Vec::new();
    let mut cur = (0.0, 0.0, 0.0, 0.0);
    let mut pts = 0;
    let add = |cur: &mut (f64, f64, f64, f64), pts: &mut usize, x: f64, y: f64| {
        *cur = if *pts == 0 {
            (x, y, x, y)
        } else {
            (cur.0.min(x), cur.1.min(y), cur.2.max(x), cur.3.max(y))
        };
        *pts += 1;
    };
    for s in &p.segments {
        match *s {
            Segment::MoveTo(pt) => {
                if pts >= 3 {
                    out.push(cur);
                }
                pts = 0;
                add(&mut cur, &mut pts, pt.x, pt.y);
            }
            Segment::LineTo(pt) => add(&mut cur, &mut pts, pt.x, pt.y),
            Segment::CubeTo { c2, to, .. } => {
                add(&mut cur, &mut pts, c2.x, c2.y);
                add(&mut cur, &mut pts, to.x, to.y);
            }
            Segment::Close => {}
        }
    }
    if pts >= 3 {
        out.push(cur);
    }
    out
}

/// Go `nullDevice`: paints nothing. It keeps the images, and the box of the
/// clip, to crop them.
struct NullDevice<'b> {
    w: u32,
    h: u32,
    images: Vec<ImageRef>,
    clip: ClipBox,
    clip_stack: Vec<ClipBox>,
    budget: &'b mut ImageBudget,
    logf: Logf,
}

impl Device for NullDevice<'_> {
    fn size(&self) -> (u32, u32) {
        (self.w, self.h)
    }
    fn fill(&mut self, _: &Path, _: &FillPaint) {}
    fn stroke(&mut self, _: &Path, _: &StrokePaint) {}

    fn draw_image(&mut self, img: &Pixmap, ctm: Matrix, alpha: f64, _: BlendMode) {
        // Go `collector.image`: an image with no alpha, or with a box that
        // is not finite, is not kept.
        if alpha.is_nan() || alpha <= 0.0 {
            return;
        }
        let Some(r) = ImageRef::new(img, ctm, self.clip) else {
            return;
        };
        let bytes = img.data.len();
        if bytes > self.budget.left {
            if !self.budget.logged {
                log(&self.logf, || {
                    format!("extract: images over the {MAX_IMAGE_BYTES}-byte limit are dropped")
                });
                self.budget.logged = true;
            }
            return;
        }
        self.budget.left -= bytes;
        self.images.push(r);
    }

    fn fill_glyph(&mut self, _: &Path, _: Rgba8, _: BlendMode) {}
    fn draw_glyph(&mut self, _: &GlyphRef<'_>) {}
    fn fill_shading(&mut self, _: &dyn Shader, _: Matrix, _: BlendMode) {}

    fn push_clip(&mut self, path: &Path, _: FillRule) {
        self.clip = self.clip.intersect(ClipBox::of_path(path));
    }

    fn begin_group(&mut self) {}
    fn end_group(&mut self, _: f64, _: BlendMode, _: Option<&GroupMask>, _: Option<&GroupMask>) {}

    fn save(&mut self) {
        self.clip_stack.push(self.clip);
    }

    fn restore(&mut self) {
        if let Some(c) = self.clip_stack.pop() {
            self.clip = c;
        }
    }

    fn build_clip_mask(&mut self, _: &[MaskPath<'_>]) -> GroupMask {
        Arc::new(omnidoc_render::AlphaMask::empty())
    }

    fn build_luminance_mask(
        &mut self,
        _: (u32, u32),
        _: bool,
        _: &mut dyn FnMut(&mut dyn Device),
    ) -> Option<GroupMask> {
        Some(Arc::new(omnidoc_render::AlphaMask::empty()))
    }

    /// No pixels: the interpreter then paints the filtered content with no
    /// filter, so its text is collected.
    fn render_offscreen(
        &mut self,
        _: (u32, u32),
        _: &mut dyn FnMut(&mut dyn Device),
    ) -> Option<Pixmap> {
        None
    }
}

/// Go `pageResources`: fonts, forms and images. Shadings, patterns,
/// graphics states and color spaces do not change the structure, so they
/// are not resolved.
struct ExtractResources(Arc<dyn Resources>);

impl Resources for ExtractResources {
    fn font(&self, name: &str) -> Option<Arc<dyn GlyphSource>> {
        self.0.font(name)
    }
    fn image(&self, name: &str, fill: Rgba8) -> Option<Arc<Pixmap>> {
        self.0.image(name, fill)
    }
    fn inline_image(&self, dict: &Dict, data: &[u8], fill: Rgba8) -> Option<Arc<Pixmap>> {
        self.0.inline_image(dict, data, fill)
    }
    fn form(&self, name: &str) -> Option<Form> {
        let mut f = self.0.form(name)?;
        f.resources = f
            .resources
            .map(|r| Arc::new(ExtractResources(r)) as Arc<dyn Resources>);
        Some(f)
    }
    fn shading(&self, _: &str) -> Option<Arc<dyn Shader>> {
        None
    }
    fn pattern(&self, _: &str) -> Option<(Arc<dyn Shader>, Matrix)> {
        None
    }
    fn ext_gstate(&self, _: &str) -> Option<ExtGStateParams> {
        None
    }
    fn color_space(&self, _: &str) -> Option<Arc<TintTransform>> {
        None
    }
}

/// Go `pageExtractMatrix`: PDF space to a y-down space at scale 1, with
/// the `/Rotate` of the page. Glyphs sorted by y are then in reading order.
fn page_extract_matrix(w: f64, h: f64, rotate: i64) -> Matrix {
    let m = |a, b, c, d, e, f| Matrix { a, b, c, d, e, f };
    match rotate {
        90 => m(0.0, 1.0, 1.0, 0.0, 0.0, 0.0),
        180 => m(-1.0, 0.0, 0.0, 1.0, w, 0.0),
        270 => m(0.0, -1.0, -1.0, 0.0, h, w),
        _ => m(1.0, 0.0, 0.0, -1.0, 0.0, h),
    }
}

/// Go `Collect`: the content of the page at `index`. A panic in the
/// interpreter is caught, and the content collected before it is kept.
pub(crate) fn collect(
    doc: &Arc<Document>,
    index: usize,
    logf: &Logf,
    budget: &mut ImageBudget,
) -> PageContent {
    let Some(pg) = doc.page(index) else {
        return PageContent::default();
    };
    let (wpt, hpt) = (pg.media_box.width(), pg.media_box.height());
    let mut pc = PageContent {
        width: wpt,
        ..PageContent::default()
    };
    let content = match pg.content_bytes(doc) {
        Ok(c) => c,
        Err(e) => {
            log(logf, || {
                format!("extract: page {index} content unavailable: {e}")
            });
            return pc;
        }
    };
    let res = PageResources::new(doc.clone(), pg.resources.clone(), logf.clone(), None)
        .with_log_prefix("extract");
    let res: Arc<dyn Resources> = Arc::new(ExtractResources(Arc::new(res)));
    // Go converts the page size with `int(math.Ceil(...))`; the device size
    // is not read.
    let dim = |v: f64| v.ceil().clamp(0.0, f64::from(u32::MAX)) as u32;
    let mut dev = NullDevice {
        w: dim(wpt),
        h: dim(hpt),
        images: Vec::new(),
        clip: ClipBox::default(),
        clip_stack: Vec::new(),
        budget,
        logf: logf.clone(),
    };
    let (mut glyphs, mut rules) = (Vec::new(), Vec::new());
    let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut text = |g: TextGlyph| glyphs.push(glyph(&g));
        let mut vector = |op: VectorOp| vector_rules(&op, &mut rules);
        let interp_log = logf.as_deref().map(|f| f as &(dyn Fn(&str) + Sync));
        let opts = omnidoc_content::Options {
            logf: interp_log,
            max_ops: MAX_OPS,
            text_sink: Some(&mut text),
            graphics_sink: Some(&mut vector),
        };
        Interpreter::new(
            &mut dev,
            Some(res),
            page_extract_matrix(wpt, hpt, pg.rotate),
            opts,
        )
        .run(&content);
    }));
    if let Err(panic) = ran {
        let what = panic
            .downcast_ref::<&str>()
            .map(|s| s.to_string())
            .or_else(|| panic.downcast_ref::<String>().cloned())
            .unwrap_or_default();
        log(logf, || {
            format!("extract: recovered from panic collecting page {index}: {what}")
        });
    }
    pc.glyphs = glyphs;
    pc.rules = rules;
    pc.images = dev.images;
    pc
}

#[cfg(test)]
mod tests {
    use super::*;
    use omnidoc_render::Point;

    fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Path {
        let mut p = Path::new();
        p.segments = vec![
            Segment::MoveTo(Point::new(x0, y0)),
            Segment::LineTo(Point::new(x1, y0)),
            Segment::LineTo(Point::new(x1, y1)),
            Segment::LineTo(Point::new(x0, y1)),
            Segment::Close,
        ];
        p
    }

    fn op(kind: VectorKind, path: Path, stroke_width: f64) -> VectorOp {
        VectorOp {
            kind,
            path,
            stroke_width,
        }
    }

    #[test]
    fn rules_from_strokes_and_bars() {
        let mut rules = Vec::new();
        let mut line = Path::new();
        line.segments = vec![
            Segment::MoveTo(Point::new(10.0, 50.0)),
            Segment::LineTo(Point::new(100.0, 50.5)),
            Segment::LineTo(Point::new(100.0, 90.0)),
            Segment::LineTo(Point::new(140.0, 120.0)),
            Segment::LineTo(Point::new(141.0, 120.0)),
        ];
        vector_rules(&op(VectorKind::Stroke, line.clone(), 1.0), &mut rules);
        assert_eq!(
            rules,
            [
                Rule {
                    horizontal: true,
                    a: 50.25,
                    b0: 10.0,
                    b1: 100.0
                },
                Rule {
                    horizontal: false,
                    a: 100.0,
                    b0: 50.5,
                    b1: 90.0
                },
            ]
        );
        rules.clear();
        vector_rules(&op(VectorKind::Stroke, line, 4.0), &mut rules);
        assert!(rules.is_empty());
        vector_rules(
            &op(VectorKind::Fill, rect(0.0, 10.0, 200.0, 11.0), 0.0),
            &mut rules,
        );
        vector_rules(
            &op(VectorKind::Fill, rect(5.0, 0.0, 6.0, 30.0), 0.0),
            &mut rules,
        );
        vector_rules(
            &op(VectorKind::Fill, rect(0.0, 0.0, 50.0, 50.0), 0.0),
            &mut rules,
        );
        vector_rules(
            &op(VectorKind::Fill, rect(0.0, 0.0, 1.0, 1.0), 0.0),
            &mut rules,
        );
        assert_eq!(
            rules,
            [
                Rule {
                    horizontal: true,
                    a: 10.5,
                    b0: 0.0,
                    b1: 200.0
                },
                Rule {
                    horizontal: false,
                    a: 5.5,
                    b0: 0.0,
                    b1: 30.0
                },
            ]
        );
    }

    #[test]
    fn a_two_point_subpath_is_not_a_bar() {
        let mut p = Path::new();
        p.segments = vec![
            Segment::MoveTo(Point::new(0.0, 0.0)),
            Segment::LineTo(Point::new(100.0, 0.0)),
            Segment::MoveTo(Point::new(0.0, 5.0)),
            Segment::LineTo(Point::new(100.0, 5.0)),
            Segment::LineTo(Point::new(100.0, 6.0)),
        ];
        assert_eq!(subpath_bounds(&p), [(0.0, 5.0, 100.0, 6.0)]);
        // The second control point of a curve counts; the first does not.
        let mut c = Path::new();
        c.segments = vec![
            Segment::MoveTo(Point::new(0.0, 0.0)),
            Segment::CubeTo {
                c1: Point::new(-20.0, 0.0),
                c2: Point::new(50.0, 9.0),
                to: Point::new(100.0, 1.0),
                continuation: false,
            },
        ];
        assert_eq!(subpath_bounds(&c), [(0.0, 0.0, 100.0, 9.0)]);
    }

    #[test]
    fn code_32_is_a_space_only_without_a_visible_character() {
        let g = |rune, is_space| TextGlyph {
            rune,
            is_space,
            x: 0.0,
            y: 0.0,
            size_pt: 10.0,
            advance: 5.0,
            font_id: 0,
        };
        assert!(is_whitespace_glyph(&g(0, true)));
        assert!(is_whitespace_glyph(&g(' ' as u32, true)));
        assert!(is_whitespace_glyph(&g(0xA0, true)));
        assert!(!is_whitespace_glyph(&g('R' as u32, true)));
        assert!(!is_whitespace_glyph(&g(' ' as u32, false)));
    }

    #[test]
    fn page_matrices() {
        let m = |rot| page_extract_matrix(200.0, 100.0, rot).apply(10.0, 20.0);
        assert_eq!(m(0), (10.0, 80.0));
        assert_eq!(m(90), (20.0, 10.0));
        assert_eq!(m(180), (190.0, 20.0));
        assert_eq!(m(270), (80.0, 190.0));
    }

    #[test]
    fn clip_is_scoped_to_save_and_restore() {
        let mut budget = ImageBudget::default();
        let mut dev = NullDevice {
            w: 10,
            h: 10,
            images: Vec::new(),
            clip: ClipBox::default(),
            clip_stack: Vec::new(),
            budget: &mut budget,
            logf: None,
        };
        dev.save();
        dev.push_clip(&rect(0.0, 0.0, 50.0, 50.0), FillRule::NonZero);
        dev.push_clip(&rect(10.0, 10.0, 100.0, 100.0), FillRule::NonZero);
        assert_eq!(dev.clip, ClipBox::new(10.0, 10.0, 50.0, 50.0));
        dev.restore();
        assert_eq!(dev.clip, ClipBox::default());
        dev.restore();
        assert_eq!(dev.clip, ClipBox::default());
        // A nested save keeps the clip of its level.
        dev.push_clip(&rect(0.0, 0.0, 50.0, 50.0), FillRule::NonZero);
        dev.save();
        dev.push_clip(&rect(10.0, 10.0, 100.0, 100.0), FillRule::NonZero);
        dev.restore();
        assert_eq!(dev.clip, ClipBox::new(0.0, 0.0, 50.0, 50.0));
    }

    #[test]
    fn a_slanted_segment_is_not_a_rule() {
        let mut rules = Vec::new();
        record_segment(0.0, 0.0, 100.0, 0.75, &mut rules);
        assert_eq!(rules.len(), 1);
        record_segment(0.0, 0.0, 100.0, 2.0, &mut rules);
        record_segment(0.0, 0.0, 2.0, 100.0, &mut rules);
        assert_eq!(rules.len(), 1);
    }

    #[test]
    fn images_over_the_budget_are_dropped_and_logged_once() {
        let logged = Arc::new(std::sync::Mutex::new(Vec::new()));
        let l2 = logged.clone();
        let mut budget = ImageBudget {
            left: 8,
            logged: false,
        };
        let mut dev = NullDevice {
            w: 10,
            h: 10,
            images: Vec::new(),
            clip: ClipBox::default(),
            clip_stack: Vec::new(),
            budget: &mut budget,
            logf: Some(Arc::new(move |s: &str| {
                l2.lock().unwrap().push(s.to_string())
            })),
        };
        let img = Pixmap::new(1, 1, omnidoc_render::AlphaKind::Straight);
        let ctm = Matrix {
            a: 10.0,
            b: 0.0,
            c: 0.0,
            d: -10.0,
            e: 0.0,
            f: 10.0,
        };
        for _ in 0..4 {
            dev.draw_image(&img, ctm, 1.0, BlendMode::Normal);
        }
        dev.draw_image(&img, ctm, 0.0, BlendMode::Normal);
        assert_eq!(dev.images.len(), 2);
        assert_eq!(logged.lock().unwrap().len(), 1);
    }
}
