//! The glyphs, ruling lines and images of a page.

use std::sync::{Arc, Mutex, PoisonError};

use omnidoc_content::{
    ExtGStateParams, Form, GlyphSource, Interpreter, Resources, TextGlyph, TintTransform,
    VectorKind, VectorOp,
};
use omnidoc_pdf::{int_value, Dict, Document, Object};
use omnidoc_raster::PageResources;
use omnidoc_render::{
    AlphaKind, BlendMode, Device, FillPaint, FillRule, GlyphRef, GroupMask, MaskPath, Matrix, Path,
    Pixmap, Rgba8, Segment, Shader, StrokePaint,
};

use super::images::{ClipBox, DecodePixels, ImageRef, SourceImage};
use super::{log, Glyph, Rule};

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

/// The bounds of the images of the extraction (see
/// `OpenOptions::image_pixel_limit` and
/// `OpenOptions::jbig2_dictionary_bytes`).
#[derive(Debug, Clone, Copy)]
pub(crate) struct ImageLimits {
    /// The most pixels that an image may declare.
    pub pixels: u64,
    /// The bytes that a JBIG2 image may hold for its dictionaries.
    pub jbig2_dictionary_bytes: usize,
}

/// The budget, in bytes of RGBA pixels, of the images that the extraction of
/// one document keeps. Without a limit, a small file that paints a large
/// image many times takes much memory.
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

/// A glyph of code 32 is a space only if it has no
/// character or a space character. A subset font can give code 32 a visible
/// glyph.
fn is_whitespace_glyph(g: &TextGlyph) -> bool {
    // A space character has the Unicode White_Space property.
    g.is_space && (g.rune == 0 || char::from_u32(g.rune).is_some_and(char::is_whitespace))
}

/// The glyph, turned back by its rotation: a baseline that goes down the
/// page goes to the right, and the next line (the column to the left of
/// it) is below it.
fn glyph(g: &TextGlyph) -> Glyph {
    let (x, y) = match g.rotation {
        1 => (g.y, -g.x),
        2 => (-g.x, -g.y),
        3 => (-g.y, g.x),
        _ => (g.x, g.y),
    };
    Glyph {
        rune: g.rune,
        x,
        y,
        x1: x + g.advance,
        size: g.size_pt,
        is_space: is_whitespace_glyph(g),
        style: omnidoc_content::FontStyle {
            bold: g.bold,
            italic: g.italic,
        },
        rotation: g.rotation,
    }
}

/// The rules of a painted path.
fn vector_rules(op: &VectorOp, rules: &mut Vec<Rule>) {
    match op.kind {
        VectorKind::Stroke if op.stroke_width <= MAX_RULE_THICKNESS => {
            stroked_rules(&op.path, rules)
        }
        VectorKind::Stroke => {}
        VectorKind::Fill => filled_bar_rules(&op.path, rules),
    }
}

/// The rules of a stroked path: each straight segment that is near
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
            // The closing segment is not a rule: the start of the subpath
            // is not kept.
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

/// The rules of a filled path: each thin filled subpath of 3 points or more.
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

/// The box of the points of each subpath that has 3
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

/// A device that paints nothing. It keeps the images, and the box of the
/// clip, to crop them.
struct NullDevice<'b> {
    w: u32,
    h: u32,
    images: Vec<ImageRef>,
    clip: ClipBox,
    clip_stack: Vec<ClipBox>,
    budget: &'b mut ImageBudget,
    /// The lazy image of the last placeholder that the resources gave.
    pending: PendingImage,
}

impl Device for NullDevice<'_> {
    fn size(&self) -> (u32, u32) {
        (self.w, self.h)
    }
    fn fill(&mut self, _: &Path, _: &FillPaint) {}
    fn stroke(&mut self, _: &Path, _: &StrokePaint) {}

    fn draw_image(&mut self, img: &Pixmap, ctm: Matrix, alpha: f64, _: BlendMode) {
        // An image with no alpha, or with a box that
        // is not finite, is not kept.
        let pending = self
            .pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if alpha.is_nan() || alpha <= 0.0 {
            return;
        }
        // The placeholder of a lazy image stands for it, and that of a
        // skipped image for nothing; any other pixels are decoded already.
        let src = match pending {
            Some((placeholder, image)) if std::ptr::eq(Arc::as_ptr(&placeholder), img) => {
                let Some(image) = image else { return };
                image
            }
            _ => Arc::new(SourceImage::ready(img)),
        };
        let bytes = (src.width as usize)
            .saturating_mul(src.height as usize)
            .saturating_mul(4);
        let Some(r) = ImageRef::new(src, ctm, self.clip) else {
            return;
        };
        if bytes > self.budget.left {
            if !self.budget.logged {
                log(|| {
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

    fn begin_group(&mut self, _: f64, _: BlendMode, _: Option<&GroupMask>, _: Option<&GroupMask>) {}
    fn end_group(&mut self) {}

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

/// The placeholder pixels that [`ExtractResources`] gave for an image, and
/// the lazy image that they stand for, until the device draws them.
/// The image is `None` for an image that is skipped (over the pixel limit):
/// the interpreter then gets pixels, so it does not log the XObject as
/// missing, and the device keeps nothing.
type PendingImage = Arc<Mutex<Option<(Arc<Pixmap>, Option<Arc<SourceImage>>)>>>;

/// The resources of a page for extraction: fonts, forms and images. Shadings, patterns,
/// graphics states and color spaces do not change the structure, so they
/// are not resolved.
///
/// An image of a known size is not decoded here: the interpreter gets a
/// placeholder of one pixel, and the device keeps the lazy image that it
/// stands for. An image over `pixel_limit` pixels (its declared size) is
/// dropped with a warning, before any decode.
struct ExtractResources {
    inner: Arc<dyn Resources>,
    pending: PendingImage,
    pixel_limit: u64,
}

impl ExtractResources {
    /// Whether an image of `w` x `h` pixels is within the pixel limit; a
    /// warning when it is not.
    fn within_limit(&self, what: &str, w: u32, h: u32) -> bool {
        let limit = self.pixel_limit;
        let within = u64::from(w) * u64::from(h) <= limit;
        if !within {
            log(|| {
                format!(
                    "extract: {what} of {w} x {h} pixels is over the image pixel limit of \
                     {limit} pixels; skipped"
                )
            });
        }
        within
    }

    /// The placeholder of a lazy image of `w` x `h` pixels, kept for the
    /// device.
    fn pend(&self, w: u32, h: u32, decode: DecodePixels) -> Arc<Pixmap> {
        let image = Arc::new(SourceImage::lazy(w, h, decode));
        self.pend_image(Some(image))
    }

    /// The placeholder of `image` (`None`: an image that the device skips).
    fn pend_image(&self, image: Option<Arc<SourceImage>>) -> Arc<Pixmap> {
        let placeholder = Arc::new(Pixmap::new(1, 1, AlphaKind::Straight));
        *self.pending.lock().unwrap_or_else(PoisonError::into_inner) =
            Some((placeholder.clone(), image));
        placeholder
    }

    /// Pixels decoded at once (their size could not be read before): over
    /// the pixel limit, the placeholder of a skipped image.
    fn decoded(&self, what: &str, img: Option<Arc<Pixmap>>) -> Option<Arc<Pixmap>> {
        let img = img?;
        if self.within_limit(what, img.width, img.height) {
            Some(img)
        } else {
            Some(self.pend_image(None))
        }
    }
}

impl Resources for ExtractResources {
    fn font(&self, name: &str) -> Option<Arc<dyn GlyphSource>> {
        self.inner.font(name)
    }
    fn image(&self, name: &str, fill: Rgba8) -> Option<Arc<Pixmap>> {
        let what = format!("image {name:?}");
        let Some((w, h)) = self.inner.image_size(name) else {
            return self.decoded(&what, self.inner.image(name, fill));
        };
        if !self.within_limit(&what, w, h) {
            return Some(self.pend_image(None));
        }
        let (inner, name) = (self.inner.clone(), name.to_string());
        let decode = move || inner.image(&name, fill).map(Arc::unwrap_or_clone);
        Some(self.pend(w, h, Box::new(decode)))
    }
    fn inline_image(&self, dict: &Dict, data: &[u8], fill: Rgba8) -> Option<Arc<Pixmap>> {
        // As the decoder reads the keys: a null value is absent, and the
        // full key wins over its abbreviation.
        let value = |key: &str| dict.get(key).filter(|v| !matches!(v, Object::Null));
        let side = |short: &str, long: &str| {
            let v = int_value(value(long).or_else(|| value(short))?)?;
            u32::try_from(v).ok().filter(|&v| v > 0)
        };
        let what = "inline image";
        let (Some(w), Some(h)) = (side("W", "Width"), side("H", "Height")) else {
            return self.decoded(what, self.inner.inline_image(dict, data, fill));
        };
        if !self.within_limit(what, w, h) {
            return Some(self.pend_image(None));
        }
        let (inner, dict, data) = (self.inner.clone(), dict.clone(), data.to_vec());
        let decode = move || {
            inner
                .inline_image(&dict, &data, fill)
                .map(Arc::unwrap_or_clone)
        };
        Some(self.pend(w, h, Box::new(decode)))
    }
    fn form(&self, name: &str) -> Option<Form> {
        let mut f = self.inner.form(name)?;
        f.resources = f.resources.map(|r| {
            Arc::new(ExtractResources {
                inner: r,
                pending: self.pending.clone(),
                pixel_limit: self.pixel_limit,
            }) as Arc<dyn Resources>
        });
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
    fn actual_text(&self, name: &str) -> Option<Vec<u8>> {
        self.inner.actual_text(name)
    }
}

/// PDF space to a y-down space at scale 1, with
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

/// The content of the page at `index`. A panic in the
/// interpreter is caught, and the content collected before it is kept.
/// The images are not decoded (see [`ExtractResources`]); they have the
/// bounds `limits`.
pub(crate) fn collect(
    doc: &Arc<Document>,
    index: usize,
    budget: &mut ImageBudget,
    limits: ImageLimits,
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
            log(|| {
                format!(
                    "extract: page {index} content unavailable: {}",
                    omnidoc_render::ErrorChain(&e)
                )
            });
            return pc;
        }
    };
    let res = PageResources::new(doc.clone(), pg.resources.clone(), None, "extract")
        .with_jbig2_dictionary_bytes(limits.jbig2_dictionary_bytes);
    let pending = PendingImage::default();
    let res: Arc<dyn Resources> = Arc::new(ExtractResources {
        inner: Arc::new(res),
        pending: pending.clone(),
        pixel_limit: limits.pixels,
    });
    // The page size is rounded up to whole pixels; the device size is not
    // read.
    let dim = |v: f64| v.ceil().clamp(0.0, f64::from(u32::MAX)) as u32;
    let mut dev = NullDevice {
        w: dim(wpt),
        h: dim(hpt),
        images: Vec::new(),
        clip: ClipBox::default(),
        clip_stack: Vec::new(),
        budget,
        pending,
    };
    let (mut glyphs, mut rules) = (Vec::new(), Vec::new());
    let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut text = |g: TextGlyph| glyphs.push(glyph(&g));
        let mut vector = |op: VectorOp| vector_rules(&op, &mut rules);
        let opts = omnidoc_content::Options {
            max_ops: Some(MAX_OPS),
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
        log(|| format!("extract: recovered from panic collecting page {index}: {what}"));
    }
    // The rules turn with the text of the main rotation, so a table of
    // turned text keeps its text in its cells.
    let turn = main_rotation(&glyphs);
    pc.rules = rules.into_iter().map(|r| turn_rule(r, turn)).collect();
    pc.glyphs = glyphs;
    pc.images = dev.images;
    pc
}

/// The rotation of the most glyphs of a page; the lowest one of a tie.
fn main_rotation(glyphs: &[Glyph]) -> u8 {
    let mut counts = [0usize; 4];
    for g in glyphs {
        counts[usize::from(g.rotation & 3)] += 1;
    }
    let mut best = 0;
    for (r, &n) in counts.iter().enumerate() {
        if n > counts[best] {
            best = r;
        }
    }
    best as u8
}

/// A rule in the frame of [`glyph`] for the rotation `turn`.
fn turn_rule(r: Rule, turn: u8) -> Rule {
    let (neg0, neg1) = (-r.b1, -r.b0);
    match (turn, r.horizontal) {
        (1, true) => Rule {
            horizontal: false,
            a: r.a,
            b0: neg0,
            b1: neg1,
        },
        (1, false) => Rule {
            horizontal: true,
            a: -r.a,
            ..r
        },
        (2, _) => Rule {
            a: -r.a,
            b0: neg0,
            b1: neg1,
            ..r
        },
        (3, true) => Rule {
            horizontal: false,
            a: -r.a,
            ..r
        },
        (3, false) => Rule {
            horizontal: true,
            a: r.a,
            b0: neg0,
            b1: neg1,
        },
        _ => r,
    }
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
            bold: false,
            italic: false,
            rotation: 0,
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
            pending: PendingImage::default(),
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

    /// Resources of one image XObject and inline images: the image has no
    /// size that can be read without a decode when `sized` is false. Each
    /// decode is counted.
    struct FakeImages {
        sized: bool,
        pixels: (u32, u32),
        decodes: std::sync::atomic::AtomicUsize,
    }

    impl FakeImages {
        fn decoded(&self) -> Option<Arc<Pixmap>> {
            self.decodes
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let (w, h) = self.pixels;
            Some(Arc::new(Pixmap::new(w, h, AlphaKind::Straight)))
        }
    }

    impl Resources for FakeImages {
        fn font(&self, _: &str) -> Option<Arc<dyn GlyphSource>> {
            None
        }
        fn image(&self, _: &str, _: Rgba8) -> Option<Arc<Pixmap>> {
            self.decoded()
        }
        fn image_size(&self, _: &str) -> Option<(u32, u32)> {
            self.sized.then_some(self.pixels)
        }
        fn inline_image(&self, _: &Dict, _: &[u8], _: Rgba8) -> Option<Arc<Pixmap>> {
            self.decoded()
        }
        fn form(&self, _: &str) -> Option<Form> {
            None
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

    /// The extraction resources over `inner` with a limit of 1000 pixels,
    /// and a device that keeps what they give.
    fn limited(inner: Arc<FakeImages>) -> (ExtractResources, PendingImage) {
        let pending = PendingImage::default();
        let res = ExtractResources {
            inner,
            pending: pending.clone(),
            pixel_limit: 1000,
        };
        (res, pending)
    }

    /// Draws `img` on a device with the pending image `pending`, and gives
    /// the images it kept.
    fn draw(img: &Pixmap, pending: PendingImage) -> usize {
        let mut budget = ImageBudget::default();
        let mut dev = NullDevice {
            w: 10,
            h: 10,
            images: Vec::new(),
            clip: ClipBox::default(),
            clip_stack: Vec::new(),
            budget: &mut budget,
            pending,
        };
        let ctm = Matrix {
            a: 10.0,
            b: 0.0,
            c: 0.0,
            d: -10.0,
            e: 0.0,
            f: 10.0,
        };
        dev.draw_image(img, ctm, 1.0, BlendMode::default());
        dev.images.len()
    }

    // An image over the limit is skipped with one warning: the interpreter
    // gets a placeholder that the device does not keep, so it does not also
    // log the XObject as not found. With no size to read, the decoded size
    // is checked.
    #[test]
    fn an_image_over_the_pixel_limit_is_skipped_with_one_warning() {
        for sized in [true, false] {
            let inner = Arc::new(FakeImages {
                sized,
                pixels: (100, 20),
                decodes: Default::default(),
            });
            let (res, pending) = limited(inner.clone());
            let (img, logs) = omnidoc_testlog::messages(|| res.image("Im0", Rgba8::default()));
            let want = "image \"Im0\" of 100 x 20 pixels is over the image pixel limit of 1000";
            assert!(logs.iter().any(|m| m.contains(want)), "{sized}: {logs:?}");
            let img = img.expect("a placeholder, not a missing XObject");
            assert_eq!(draw(&img, pending), 0, "{sized}");
            let decodes = inner.decodes.load(std::sync::atomic::Ordering::Relaxed);
            assert_eq!(decodes, usize::from(!sized), "{sized}");
        }
    }

    // With `image_pixel_limit(u64::MAX)`, an image may declare u32::MAX x
    // u32::MAX pixels: its RGBA bytes are over the extraction budget, not an
    // overflow.
    #[test]
    fn the_bytes_of_a_huge_declared_image_do_not_overflow() {
        let huge = SourceImage::lazy(u32::MAX, u32::MAX, Box::new(|| None));
        let placeholder = Arc::new(Pixmap::new(1, 1, AlphaKind::Straight));
        let pending = PendingImage::default();
        *pending.lock().unwrap() = Some((placeholder.clone(), Some(Arc::new(huge))));
        assert_eq!(draw(&placeholder, pending), 0);
    }

    // A null value is an absent key (as for the decoder), and the full key
    // wins over its abbreviation: `/W null /Width 22550` is 22550 wide.
    #[test]
    fn an_inline_image_size_reads_as_the_decoder_reads_it() {
        let inner = Arc::new(FakeImages {
            sized: true,
            pixels: (22550, 10),
            decodes: Default::default(),
        });
        let (res, pending) = limited(inner.clone());
        let mut dict = Dict::new();
        dict.insert("W".into(), omnidoc_pdf::Object::Null);
        dict.insert("Width".into(), omnidoc_pdf::Object::Integer(22550));
        dict.insert("H".into(), omnidoc_pdf::Object::Integer(10));
        let (img, logs) =
            omnidoc_testlog::messages(|| res.inline_image(&dict, &[], Rgba8::default()));
        let want = "inline image of 22550 x 10 pixels is over the image pixel limit";
        assert!(logs.iter().any(|m| m.contains(want)), "{logs:?}");
        assert_eq!(draw(&img.unwrap(), pending), 0);
        assert_eq!(inner.decodes.load(std::sync::atomic::Ordering::Relaxed), 0);
    }

    #[test]
    fn images_over_the_budget_are_dropped_and_logged_once() {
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
            pending: PendingImage::default(),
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
        let logged = omnidoc_testlog::lines(|| {
            for _ in 0..4 {
                dev.draw_image(&img, ctm, 1.0, BlendMode::Normal);
            }
            dev.draw_image(&img, ctm, 0.0, BlendMode::Normal);
        });
        assert_eq!(dev.images.len(), 2);
        assert_eq!(logged.len(), 1);
    }
}
