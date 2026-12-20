//! The page device: paint calls as content-stream operators, with the
//! graphics states, transparency groups and soft masks that they need.
//!
//! The device writes page-space coordinates (origin top-left, y down) as
//! they are; the page content starts with one matrix that flips the page
//! into PDF space.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::{Arc, Mutex};

use omnidoc_font::Face;
use omnidoc_render::{
    AlphaKind, AlphaMask, BlendMode, Device, FillPaint, FillRule, GlyphImage, GlyphImageKey,
    GlyphRef, GroupMask, IRect, LineCap, LineJoin, MaskPath, Matrix, Path, Pixmap, Rgba8, Segment,
    Shader, ShadingDesc, StrokePaint,
};

use crate::font::{FontEmbedder, GlyphCode};
use crate::object::{format_real, Dict};
use crate::shading;

/// The largest image that the device samples (a shading with no native
/// form, or a mask that is not its own), as in the raster backend.
const MAX_PIXELS: u64 = 1 << 27;

/// An image as its XObject holds it: the RGB samples and, if a pixel is not
/// opaque, the alpha, each compressed.
#[derive(PartialEq, Eq, Hash)]
pub(crate) struct EncodedImage {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) rgb: Vec<u8>,
    pub(crate) alpha: Option<Vec<u8>>,
}

/// A soft mask: the form that holds it, and whether its alpha (not its
/// luminosity) is the mask.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct SoftMask {
    pub(crate) form: String,
    pub(crate) alpha: bool,
}

/// A graphics state parameter dictionary: the constant alphas, the blend
/// mode and the soft mask.
#[derive(Debug, Clone, Default)]
pub(crate) struct ExtGState {
    pub(crate) fill_alpha: Option<f64>,
    pub(crate) stroke_alpha: Option<f64>,
    pub(crate) blend: BlendMode,
    pub(crate) smask: Option<SoftMask>,
}

impl ExtGState {
    /// True if the state is not the default (opaque, Normal, no mask). The
    /// default writes no operator.
    fn needed(&self) -> bool {
        self.fill_alpha.is_some_and(|a| a < 1.0)
            || self.stroke_alpha.is_some_and(|a| a < 1.0)
            || self.blend != BlendMode::Normal
            || self.smask.is_some()
    }

    /// The dictionary, without the soft mask (it is a reference that the
    /// assembler resolves).
    pub(crate) fn dict(&self) -> Dict {
        let mut d = Dict::new();
        if let Some(a) = self.fill_alpha {
            d.insert("ca".into(), crate::object::Obj::Real(a));
        }
        if let Some(a) = self.stroke_alpha {
            d.insert("CA".into(), crate::object::Obj::Real(a));
        }
        if self.blend != BlendMode::Normal {
            d.insert("BM".into(), crate::object::Obj::name(self.blend.pdf_name()));
        }
        d
    }

    /// The key that finds an equal state that was written before.
    fn key(&self) -> (Option<u64>, Option<u64>, BlendMode, Option<SoftMask>) {
        (
            self.fill_alpha.map(f64::to_bits),
            self.stroke_alpha.map(f64::to_bits),
            self.blend,
            self.smask.clone(),
        )
    }
}

/// The resources that one content stream refers to, by name.
#[derive(Default)]
pub(crate) struct Resources {
    pub(crate) images: Vec<(String, Arc<EncodedImage>)>,
    /// The index in `images` of each image, by a hash of its content.
    /// Add an image with [`Resources::add_image`], which keeps it.
    pub(crate) image_index: HashMap<u64, Vec<usize>>,
    pub(crate) shadings: Vec<(String, Dict)>,
    pub(crate) ext_gstates: Vec<(String, ExtGState)>,
    pub(crate) forms: Vec<PendingForm>,
}

impl Resources {
    /// The name of an image. An image equal to one that the content drew
    /// before has the name of that one: a colour glyph (an emoji) is an
    /// image, and a line of one emoji draws the same image again and again.
    pub(crate) fn add_image(&mut self, img: EncodedImage) -> String {
        let key = content_hash(&img);
        self.add_shared_image(Arc::new(img), key)
    }

    /// [`Resources::add_image`] for an image that is shared, with its
    /// [`content_hash`].
    fn add_shared_image(&mut self, img: Arc<EncodedImage>, key: u64) -> String {
        let same = self.image_index.get(&key).and_then(|at| {
            at.iter().find_map(|&i| {
                self.images
                    .get(i)
                    .filter(|(_, e)| Arc::ptr_eq(e, &img) || **e == *img)
            })
        });
        if let Some((name, _)) = same {
            return name.clone();
        }
        let name = format!("Im{}", self.images.len());
        self.image_index
            .entry(key)
            .or_default()
            .push(self.images.len());
        self.images.push((name.clone(), img));
        name
    }
}

/// The most bytes of encoded colour-glyph images that a document keeps.
/// An image after that is decoded and encoded at each draw.
const GLYPH_IMAGES_BUDGET: usize = 32 << 20;

/// An encoded glyph image, its content hash, and its place relative to
/// the pen.
type KeptGlyphImage = (Arc<EncodedImage>, u64, Matrix);

/// The colour-glyph images of one document, encoded, so that a glyph that
/// the pages draw again (an emoji on each line) is decoded and encoded
/// one time. The pages paint at the same time, so they share it through a
/// lock. A glyph with no image is kept as `None`.
#[derive(Default)]
pub(crate) struct GlyphImages {
    state: Mutex<GlyphImagesState>,
}

#[derive(Default)]
struct GlyphImagesState {
    images: HashMap<GlyphImageKey, Option<KeptGlyphImage>>,
    bytes: usize,
}

impl GlyphImages {
    fn lock(&self) -> std::sync::MutexGuard<'_, GlyphImagesState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The image of `key`: the kept one, or the one that `decode` gives,
    /// encoded. The lock is not held while the image decodes, so two pages
    /// can decode the same new glyph one time each.
    fn get(
        &self,
        key: GlyphImageKey,
        decode: &mut dyn FnMut() -> Option<GlyphImage>,
    ) -> Option<KeptGlyphImage> {
        if let Some(kept) = self.lock().images.get(&key) {
            return kept.clone();
        }
        let made = decode().and_then(|gi| {
            let encoded = encode_image(&gi.img)?;
            let hash = content_hash(&encoded);
            Some((Arc::new(encoded), hash, gi.local))
        });
        let size = made.as_ref().map_or(0, |(e, _, _)| {
            e.rgb.len() + e.alpha.as_ref().map_or(0, Vec::len)
        });
        let mut state = self.lock();
        if state
            .bytes
            .checked_add(size)
            .is_some_and(|n| n <= GLYPH_IMAGES_BUDGET)
        {
            state.bytes += size;
            state.images.insert(key, made.clone());
        }
        made
    }
}

/// A hash of the content of an image, to find an equal image fast. Equal
/// images are then compared in full.
pub(crate) fn content_hash(img: &EncodedImage) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    img.hash(&mut h);
    h.finish()
}

/// A Form XObject that is not written yet: a transparency group or the
/// content of a mask.
pub(crate) struct PendingForm {
    pub(crate) name: String,
    pub(crate) content: String,
    pub(crate) bbox: [f64; 4],
    pub(crate) color_space: &'static str,
    pub(crate) res: Resources,
}

/// A device-space rectangle that bounds the active clips. It only sizes a
/// sampled shading; the clip operators clip exactly.
#[derive(Debug, Clone, Copy, PartialEq)]
struct ClipBounds {
    min_x: f64,
    min_y: f64,
    max_x: f64,
    max_y: f64,
}

const NO_AREA: ClipBounds = ClipBounds {
    min_x: 0.0,
    min_y: 0.0,
    max_x: 0.0,
    max_y: 0.0,
};

/// The intersection of two clip bounds. `None` is "not clipped".
fn intersect(a: Option<ClipBounds>, b: Option<ClipBounds>) -> Option<ClipBounds> {
    let (Some(a), Some(b)) = (a, b) else {
        return a.or(b);
    };
    let r = ClipBounds {
        min_x: a.min_x.max(b.min_x),
        min_y: a.min_y.max(b.min_y),
        max_x: a.max_x.min(b.max_x),
        max_y: a.max_y.min(b.max_y),
    };
    if r.min_x >= r.max_x || r.min_y >= r.max_y {
        return Some(NO_AREA);
    }
    Some(r)
}

/// The state that `begin_group` put aside, and how the group composites.
struct GroupFrame {
    buf: String,
    res: Resources,
    gs_names: GsNames,
    outer_clip: Option<ClipBounds>,
    clip_stack: Vec<Option<ClipBounds>>,
    alpha: f64,
    blend: BlendMode,
    clip_mask: Option<GroupMask>,
    soft_mask: Option<GroupMask>,
}

type GsKey = (Option<u64>, Option<u64>, BlendMode, Option<SoftMask>);
type GsNames = HashMap<GsKey, String>;

/// Half a unit of the last decimal that [`format_real`] writes (the most
/// that a written number is from its value), and 1e-9 for the error of the
/// arithmetic: a baseline at 29.34375 is written 29.3438, half a unit off. A
/// glyph that a `TJ` adjustment would place further than this from its
/// laid-out origin gets a `Tm` of its own, so a position is as exact as when
/// each glyph has its `Tm`.
const HALF_UNIT: f64 = 0.000_05 + 1e-9;

/// The largest text rise, in ems (the unit of text space, as the text
/// matrix holds the em scale). A glyph nearer to the baseline than this
/// (a dot, a mark) gets a `Ts`; a glyph further away (another line) gets a
/// `Tm`.
const MAX_RISE: f64 = 1.0;

/// A number as a reader reads it back from what [`format_real`] writes.
fn written(v: f64) -> f64 {
    format_real(v).parse().unwrap_or(0.0)
}

/// A text rise as the writer writes it: 9 decimals. A rise is in ems, and
/// the text matrix scales it by the font size, so 4 decimals could put a
/// glyph further than [`HALF_UNIT`] from its place.
fn format_rise(v: f64) -> String {
    let mut s = format!("{v:.9}");
    s.truncate(s.trim_end_matches('0').trim_end_matches('.').len());
    if s.is_empty() || s == "-0" {
        s = "0".into();
    }
    s
}

/// A text rise as a reader reads it back from what [`format_rise`] writes.
fn written_rise(v: f64) -> f64 {
    format_rise(v).parse().unwrap_or(0.0)
}

/// The text object that is open at the end of the content (rule
/// pdf-text-runs). The glyphs that follow one another with the same alpha
/// and blend mode share it; a glyph adds a `rg`, a `Tf` or a `Tm` only when
/// its colour, its font or its baseline and matrix differ, and is otherwise
/// placed by a `TJ` adjustment. Any other paint, clip or state operator
/// closes it first, so the paint order does not change.
struct OpenText {
    /// The state of the `gs` that the object is in (none for the default).
    gs: GsKey,
    /// The `q` that holds the `gs`, which the end of the object closes.
    scoped: bool,
    color: Rgba8,
    /// The font resource of the last `Tf`; empty before the first.
    font: String,
    /// The last `Tm`; `None` before the first.
    place: Option<TextPlace>,
    /// The pen in text space after the last glyph, as a reader computes it
    /// from the written widths and adjustments.
    pen: f64,
    /// The text rise of the last `Ts`, as written. The rise is a part of
    /// the graphics state, not of the text object, so the end of the
    /// object sets it back to 0.
    rise: f64,
    /// The render mode is 3 (no paint), from a `3 Tr`. Like the rise, it
    /// is a part of the graphics state, so the end of the object sets it
    /// back to 0.
    hidden: bool,
    /// A `TJ` array is open, and a string in it.
    array: bool,
    string: bool,
}

/// The text matrix of an open text object, as a reader reads it.
#[derive(Clone, Copy)]
struct TextPlace {
    tm: Matrix,
    /// The inverse of the linear part, `None` if it has none: each glyph
    /// then gets a `Tm` of its own.
    inv: Option<[f64; 4]>,
}

impl TextPlace {
    fn new(m: Matrix) -> Self {
        let tm = Matrix {
            a: written(m.a),
            b: written(m.b),
            c: written(m.c),
            d: written(m.d),
            e: written(m.e),
            f: written(m.f),
        };
        let det = tm.a * tm.d - tm.b * tm.c;
        let inv = (det.is_finite() && det.abs() > 1e-12)
            .then(|| [tm.d / det, -tm.b / det, -tm.c / det, tm.a / det]);
        TextPlace { tm, inv }
    }

    /// The adjustment (in 1000 units of the em, as written) that moves the
    /// pen from `pen` to the origin of a glyph drawn with `m`, and the text
    /// rise (as written) that moves it off the baseline; or `None` if the
    /// glyph cannot be placed in this matrix: another size, slant or
    /// rotation, a rise of [`MAX_RISE`] or more, or a place further than
    /// [`HALF_UNIT`] from its origin.
    fn placement(&self, pen: f64, m: Matrix) -> Option<(f64, f64)> {
        let (tm, inv) = (self.tm, self.inv?);
        let same_linear = written(m.a) == tm.a
            && written(m.b) == tm.b
            && written(m.c) == tm.c
            && written(m.d) == tm.d;
        if !same_linear {
            return None;
        }
        // Device = (a x + c y + e, b x + d y + f), so text space is the
        // inverse of the linear part applied to the offset.
        let (dx, dy) = (m.e - tm.e, m.f - tm.f);
        let x = inv[0] * dx + inv[2] * dy;
        let rise = written_rise(inv[1] * dx + inv[3] * dy);
        if rise.abs() >= MAX_RISE {
            return None;
        }
        let adj = written((pen - x) * 1000.0);
        let at = pen - adj / 1000.0;
        // The text rise moves the glyph along the y axis of text space,
        // which does not move the pen.
        let px = tm.e + tm.a * at + tm.c * rise;
        let py = tm.f + tm.b * at + tm.d * rise;
        ((px - m.e).abs() <= HALF_UNIT && (py - m.f).abs() <= HALF_UNIT).then_some((adj, rise))
    }
}

impl OpenText {
    /// Closes the `TJ` array and its string, if they are open.
    fn close_array(&mut self, buf: &mut String) {
        if self.string {
            buf.push('>');
            self.string = false;
        }
        if self.array {
            buf.push_str("] TJ\n");
            self.array = false;
        }
    }

    /// Sets the text rise, if it is not `rise` (as written).
    fn set_rise(&mut self, buf: &mut String, rise: f64) {
        if rise != self.rise {
            self.close_array(buf);
            let _ = writeln!(buf, "{} Ts", format_rise(rise));
            self.rise = rise;
        }
    }

    /// Sets the render mode: 3 (no paint) if `hidden`, else 0.
    fn set_hidden(&mut self, buf: &mut String, hidden: bool) {
        if hidden != self.hidden {
            self.close_array(buf);
            buf.push_str(if hidden { "3 Tr\n" } else { "0 Tr\n" });
            self.hidden = hidden;
        }
    }

    /// Shows one glyph: a `Tr`, `rg`, `Tf`, `Tm` or `Ts` when it needs
    /// one, an adjustment when it is not at the pen, then its code. A
    /// glyph that is not seen keeps the colour of the object.
    fn show(&mut self, buf: &mut String, p: &PendingGlyph<'_>) {
        let (m, code) = (p.transform, &p.code);
        self.set_hidden(buf, p.hidden);
        let color = if p.hidden { self.color } else { p.color };
        if color != self.color {
            self.close_array(buf);
            write_color(buf, color, "rg");
            self.color = color;
        }
        if self.font != code.font {
            self.close_array(buf);
            let _ = writeln!(buf, "/{} 1 Tf", code.font);
            self.font = code.font.to_string();
        }
        let placement = self.place.and_then(|p| p.placement(self.pen, m));
        if let Some((_, rise)) = placement {
            self.set_rise(buf, rise);
        }
        match placement.map(|(adj, _)| adj) {
            None => {
                self.close_array(buf);
                self.set_rise(buf, 0.0);
                // The text matrix is the glyph transform; the font size is
                // 1 because the matrix holds the em scale.
                PageDevice::write_matrix(buf, m, "Tm");
                self.place = Some(TextPlace::new(m));
                self.pen = 0.0;
            }
            Some(adj) if adj != 0.0 => {
                if self.string {
                    buf.push('>');
                    self.string = false;
                }
                if !self.array {
                    buf.push('[');
                    self.array = true;
                }
                buf.push_str(&format_real(adj));
                self.pen -= adj / 1000.0;
            }
            Some(_) => {}
        }
        if !self.array {
            buf.push('[');
            self.array = true;
        }
        if !self.string {
            buf.push('<');
            self.string = true;
        }
        let _ = if code.one_byte {
            write!(buf, "{:02X}", code.code & 0xFF)
        } else {
            write!(buf, "{:04X}", code.code)
        };
        self.pen += code.width as f64 / 1000.0;
    }
}

fn write_color(buf: &mut String, c: Rgba8, op: &str) {
    let ch = |v: u8| format_real(f64::from(v) / 255.0);
    let _ = writeln!(buf, "{} {} {} {op}", ch(c.r), ch(c.g), ch(c.b));
}

/// The device that writes the content of one page.
pub(crate) struct PageDevice<'e> {
    buf: String,
    w_pt: f64,
    h_pt: f64,
    embed: &'e FontEmbedder,
    res: Resources,
    gs_names: GsNames,
    clip_rect: Option<ClipBounds>,
    clip_stack: Vec<Option<ClipBounds>>,
    groups: Vec<GroupFrame>,
    /// The masks that `build_luminance_mask` gave, and the forms that they
    /// stand for. `end_group` finds a mask by identity.
    soft_masks: Vec<(GroupMask, SoftMask)>,
    warned: Vec<&'static str>,
    text: Option<OpenText>,
    /// The glyphs of the cluster that is not written yet, and its
    /// characters (rule pdf-actual-text).
    cluster: Vec<PendingGlyph<'e>>,
    cluster_text: Vec<char>,
    /// The glyph images of the document, if the pages share them.
    glyph_images: Option<&'e GlyphImages>,
}

/// A glyph that waits for the end of its cluster.
struct PendingGlyph<'e> {
    code: GlyphCode<'e>,
    transform: Matrix,
    color: Rgba8,
    gs: ExtGState,
    /// Text that is not seen (render mode 3): a colour glyph that is
    /// painted as an image or as layers, written so that it extracts.
    hidden: bool,
}

/// The characters as a text string: UTF-16BE with its byte order mark, in
/// hex; `()` for none.
fn actual_text_string(text: &[char]) -> String {
    if text.is_empty() {
        return "()".into();
    }
    let mut s = String::from("<FEFF");
    let mut units = [0u16; 2];
    for c in text {
        for u in c.encode_utf16(&mut units) {
            let _ = write!(s, "{u:04X}");
        }
    }
    s.push('>');
    s
}

impl<'e> PageDevice<'e> {
    pub(crate) fn new(w_pt: f64, h_pt: f64, embed: &'e FontEmbedder) -> Self {
        Self {
            glyph_images: None,
            buf: String::new(),
            w_pt,
            h_pt,
            embed,
            res: Resources::default(),
            gs_names: HashMap::new(),
            clip_rect: None,
            clip_stack: Vec::new(),
            groups: Vec::new(),
            soft_masks: Vec::new(),
            warned: Vec::new(),
            text: None,
            cluster: Vec::new(),
            cluster_text: Vec::new(),
        }
    }

    /// The device keeps the colour-glyph images in `images`, which the
    /// pages of the document share.
    pub(crate) fn with_glyph_images(mut self, images: &'e GlyphImages) -> Self {
        self.glyph_images = Some(images);
        self
    }

    /// Draws the image XObject `name` through `ctm`.
    fn draw_named_image(&mut self, name: &str, ctm: Matrix, alpha: f64, blend: BlendMode) {
        self.buf.push_str("q\n");
        self.emit_gstate(ExtGState {
            fill_alpha: Some(alpha),
            blend,
            ..ExtGState::default()
        });
        Self::write_matrix(&mut self.buf, ctm, "cm");
        let _ = writeln!(self.buf, "/{name} Do");
        self.buf.push_str("Q\n");
    }

    /// The content and its resources. A group that is still open is
    /// closed, and a save that is still open is restored, so that the
    /// operators are balanced.
    pub(crate) fn finish(mut self) -> (String, Resources) {
        self.end_text();
        while !self.groups.is_empty() {
            self.end_group();
        }
        for _ in 0..self.clip_stack.len() {
            self.buf.push_str("Q\n");
        }
        (self.buf, self.res)
    }

    /// Clips to the content area of a band: the page width, `h` high from
    /// `y`. The caller restores it.
    pub(crate) fn clip_band(&mut self, y: f64, h: f64) {
        self.end_text();
        self.save();
        let _ = write!(
            self.buf,
            "0 {} {} {} re\nW n\n",
            format_real(y),
            format_real(self.w_pt),
            format_real(h)
        );
        self.clip_rect = intersect(
            self.clip_rect,
            Some(ClipBounds {
                min_x: 0.0,
                min_y: y,
                max_x: self.w_pt,
                max_y: y + h,
            }),
        );
    }

    fn log(&self, msg: &str) {
        tracing::warn!("{msg}");
    }

    /// Logs `msg` the first time that `key` is seen on this device.
    fn warn_once(&mut self, key: &'static str, msg: impl FnOnce() -> String) {
        if !self.warned.contains(&key) {
            self.warned.push(key);
            self.log(&msg());
        }
    }

    /// Writes `/GSn gs` for a state that is not the default; an equal state
    /// uses the resource that was written before.
    fn emit_gstate(&mut self, g: ExtGState) {
        if !g.needed() {
            return;
        }
        let key = g.key();
        let name = match self.gs_names.get(&key) {
            Some(n) => n.clone(),
            None => {
                let n = format!("GS{}", self.res.ext_gstates.len());
                self.gs_names.insert(key, n.clone());
                self.res.ext_gstates.push((n.clone(), g));
                n
            }
        };
        let _ = writeln!(self.buf, "/{name} gs");
    }

    fn write_matrix(buf: &mut String, m: Matrix, op: &str) {
        let _ = writeln!(
            buf,
            "{} {} {} {} {} {} {op}",
            format_real(m.a),
            format_real(m.b),
            format_real(m.c),
            format_real(m.d),
            format_real(m.e),
            format_real(m.f)
        );
    }

    /// Writes a path as `m`, `l`, `c` and `h`.
    fn write_path(&mut self, p: &Path) {
        let b = &mut self.buf;
        for s in &p.segments {
            let _ = match *s {
                Segment::MoveTo(pt) => {
                    writeln!(b, "{} {} m", format_real(pt.x), format_real(pt.y))
                }
                Segment::LineTo(pt) => {
                    writeln!(b, "{} {} l", format_real(pt.x), format_real(pt.y))
                }
                Segment::CubeTo { c1, c2, to, .. } => writeln!(
                    b,
                    "{} {} {} {} {} {} c",
                    format_real(c1.x),
                    format_real(c1.y),
                    format_real(c2.x),
                    format_real(c2.y),
                    format_real(to.x),
                    format_real(to.y)
                ),
                Segment::Close => writeln!(b, "h"),
            };
        }
    }

    fn set_color(&mut self, c: Rgba8, op: &str) {
        write_color(&mut self.buf, c, op);
    }

    /// Writes the glyphs that wait, and ends the open text object and the
    /// `q` of its state. Each operator that is not text calls this first.
    fn end_text(&mut self) {
        self.flush_cluster();
        self.close_text();
    }

    /// Writes the glyphs of the cluster. When their codes do not give the
    /// characters of the cluster through the ToUnicode CMap (more than one
    /// glyph, a code that maps to other characters, or a cluster with no
    /// characters), they are a `/Span` with the characters as its
    /// `/ActualText` (ISO 32000-1 14.9.4), so that a reader extracts the
    /// characters once, in logical order (rule pdf-actual-text). The glyphs
    /// of a cluster share their state, so they are in one text object.
    fn flush_cluster(&mut self) {
        let cluster = std::mem::take(&mut self.cluster);
        let text = std::mem::take(&mut self.cluster_text);
        let Some(first) = cluster.first() else {
            return;
        };
        let span = cluster.len() > 1 || text.is_empty() || first.code.runes != text.as_slice();
        // A reader places the text of a span from the pen at its first
        // glyph to the pen after its last one. So the base of the cluster
        // (its widest glyph, on the baseline) is a span with the
        // characters, and each other glyph (a mark, a dot above or below
        // the baseline) a span with no text.
        let base = (0..cluster.len())
            .rev()
            .max_by_key(|&i| cluster[i].code.width)
            .unwrap_or(0);
        for (i, p) in cluster.iter().enumerate() {
            self.open_text(&p.gs, p.color);
            let Some(t) = self.text.as_mut() else {
                continue;
            };
            if span {
                t.close_array(&mut self.buf);
                let actual = if i == base { text.as_slice() } else { &[] };
                let _ = writeln!(
                    self.buf,
                    "/Span <</ActualText {}>> BDC",
                    actual_text_string(actual)
                );
            }
            t.show(&mut self.buf, p);
            if span {
                t.close_array(&mut self.buf);
                self.buf.push_str("EMC\n");
            }
        }
    }

    /// Opens a text object in the state `gs`, unless one is open in it. A
    /// `gs` cannot change in a text object without a `q` around it, so
    /// another state starts a new object.
    fn open_text(&mut self, gs: &ExtGState, color: Rgba8) {
        let key = gs.key();
        if self.text.as_ref().is_some_and(|t| t.gs != key) {
            self.close_text();
        }
        if self.text.is_some() {
            return;
        }
        let scoped = gs.needed();
        if scoped {
            self.buf.push_str("q\n");
            self.emit_gstate(gs.clone());
        }
        self.set_color(color, "rg");
        self.buf.push_str("BT\n");
        self.text = Some(OpenText {
            gs: key,
            scoped,
            color,
            font: String::new(),
            place: None,
            pen: 0.0,
            rise: 0.0,
            hidden: false,
            array: false,
            string: false,
        });
    }

    /// Ends the open text object, and the `q` of its state. A text rise and
    /// a render mode are set back to 0, so that they do not change the text
    /// that follows.
    fn close_text(&mut self) {
        if let Some(mut t) = self.text.take() {
            t.set_rise(&mut self.buf, 0.0);
            t.set_hidden(&mut self.buf, false);
            t.close_array(&mut self.buf);
            self.buf.push_str("ET\n");
            if t.scoped {
                self.buf.push_str("Q\n");
            }
        }
    }

    /// Adds a glyph to the cluster that waits to be written.
    fn queue_glyph(&mut self, g: &GlyphRef<'_>, code: GlyphCode<'e>, hidden: bool) {
        // The alpha and the blend mode of the text apply (rule
        // pdf-text-alpha).
        let gs = ExtGState {
            fill_alpha: Some(f64::from(g.color.a) / 255.0),
            blend: g.blend,
            ..ExtGState::default()
        };
        // A glyph with characters starts a cluster; the glyphs with none
        // that follow it (the marks, the other glyphs of the letter) are
        // part of it (rule pdf-actual-text).
        let joins =
            g.chars.is_empty() && self.cluster.first().is_some_and(|p| p.gs.key() == gs.key());
        if !joins {
            self.flush_cluster();
            self.cluster_text = g.chars.to_vec();
        }
        self.cluster.push(PendingGlyph {
            code,
            transform: g.transform,
            color: g.color,
            gs,
            hidden,
        });
    }

    /// Writes the dash pattern. A pattern with no positive entry is a solid
    /// line.
    fn write_dash(&mut self, dashes: &[f64], phase: f64) {
        if !dashes.iter().any(|&v| v > 0.0) {
            self.buf.push_str("[] 0 d\n");
            return;
        }
        let parts: Vec<String> = dashes.iter().map(|&v| format_real(v)).collect();
        let _ = writeln!(self.buf, "[{}] {} d", parts.join(" "), format_real(phase));
    }

    /// Paints a glyph outline: the face cannot be text, or the glyph has no
    /// code.
    /// The outline is the shared one: a face that keeps its outlines does
    /// not decode a glyph again for each draw.
    fn fill_glyph_outline(&mut self, g: &GlyphRef<'_>) {
        if let Some(o) = g.face.outline_shared(g.gid).filter(|o| !o.is_empty()) {
            self.fill(
                &o.transform(g.transform),
                &FillPaint {
                    color: g.color,
                    rule: FillRule::NonZero,
                    blend: g.blend,
                },
            );
        }
    }

    /// Paints the shader as a `/Shading` with `sh`. False (and nothing
    /// written) if the shading has no native form.
    fn try_native_shading(&mut self, shader: &dyn Shader, ctm: Matrix, blend: BlendMode) -> bool {
        let Some(desc) = shader.describe() else {
            self.warn_once("shading", || {
                "pdfwrite: shading rasterized into an image (shader does not implement ShadingDescriber)".into()
            });
            return false;
        };
        if let Some(reason) = shading::cannot_emit(&desc) {
            self.warn_once("shading", || {
                format!("pdfwrite: shading rasterized into an image ({reason})")
            });
            return false;
        }
        let name = format!("Sh{}", self.res.shadings.len());
        self.res
            .shadings
            .push((name.clone(), shading::color_shading(&desc)));
        // `sh` is not changed by the constant alpha; only the blend mode
        // applies.
        let mut g = ExtGState {
            blend,
            ..ExtGState::default()
        };
        if shading::needs_alpha_mask(&desc) {
            g.smask = Some(SoftMask {
                form: self.alpha_shading_mask(&desc, ctm),
                alpha: false,
            });
        }
        self.buf.push_str("q\n");
        self.emit_gstate(g);
        Self::write_matrix(&mut self.buf, ctm, "cm");
        let _ = writeln!(self.buf, "/{name} sh");
        self.buf.push_str("Q\n");
        true
    }

    /// A DeviceGray form that paints the alpha of the gradient, for the soft
    /// mask of its colours. Gives the name of the form.
    ///
    /// The form is a resource of the current content, where the `gs` that
    /// uses it is, also when a group is open (rule pdf-group-alpha-shading).
    fn alpha_shading_mask(&mut self, desc: &ShadingDesc, ctm: Matrix) -> String {
        let mut content = String::new();
        Self::write_matrix(&mut content, ctm, "cm");
        content.push_str("/Sh0 sh\n");
        let name = format!("Fm{}", self.res.forms.len());
        self.res.forms.push(PendingForm {
            name: name.clone(),
            content,
            bbox: [0.0, 0.0, self.w_pt, self.h_pt],
            color_space: "DeviceGray",
            res: Resources {
                shadings: vec![("Sh0".into(), shading::alpha_shading(desc))],
                ..Resources::default()
            },
        });
        name
    }

    /// Samples the shader over the clip bounds, one pixel for each point,
    /// and draws the image.
    fn rasterize_shading(&mut self, shader: &dyn Shader, ctm: Matrix, blend: BlendMode) {
        let Some(inv) = invert_matrix(ctm) else {
            return;
        };
        let page = ClipBounds {
            min_x: 0.0,
            min_y: 0.0,
            max_x: self.w_pt,
            max_y: self.h_pt,
        };
        let b = intersect(self.clip_rect, Some(page)).unwrap_or(page);
        let (min_x, min_y) = (b.min_x.floor(), b.min_y.floor());
        let (w, h) = (b.max_x.ceil() - min_x, b.max_y.ceil() - min_y);
        if !(w > 0.0 && h > 0.0) {
            return;
        }
        if w * h > MAX_PIXELS as f64 {
            self.warn_once("shading-size", || {
                format!("pdfwrite: shading of {w}x{h} pixels exceeds the {MAX_PIXELS}-pixel cap; skipped")
            });
            return;
        }
        let (wu, hu) = (w as u32, h as u32);
        let mut img = Pixmap::new(wu, hu, AlphaKind::Straight);
        let mut any = false;
        for (i, px) in img.data.chunks_exact_mut(4).enumerate() {
            let (x, y) = ((i % wu as usize) as f64, (i / wu as usize) as f64);
            let (ux, uy) = inv.apply(min_x + x + 0.5, min_y + y + 0.5);
            if let Some(c) = shader.color_at(ux, uy) {
                px.copy_from_slice(&[c.r, c.g, c.b, c.a]);
                any = true;
            }
        }
        if !any {
            return;
        }
        // An image is drawn with its top row at v = 1, and this image has
        // its top row first, so the placement flips v (rule
        // pdf-shading-flip).
        let place = FLIP
            .then(Matrix::scale(w, h))
            .then(Matrix::translate(min_x, min_y));
        self.draw_image(&img, place, 1.0, blend);
    }

    /// A mask that this device did not build, as a gray image in a
    /// DeviceGray form. Gives the name of the form.
    fn raster_mask_form(&mut self, mask: &AlphaMask) -> String {
        let r = mask.rect;
        let (w, h) = (r.width(), r.height());
        let mut content = String::new();
        let mut res = Resources::default();
        let mut bbox = [0.0, 0.0, self.w_pt, self.h_pt];
        if w > 0 && h > 0 && u64::from(w) * u64::from(h) <= MAX_PIXELS {
            let data = (0..h as i32)
                .flat_map(|y| (0..w as i32).map(move |x| (x, y)))
                .flat_map(|(x, y)| {
                    let v = mask.alpha_at(r.min_x + x, r.min_y + y);
                    [v, v, v, 255]
                })
                .collect();
            let gray = Pixmap {
                width: w,
                height: h,
                alpha: AlphaKind::Straight,
                data,
            };
            if let Some(img) = encode_image(&gray) {
                let image = res.add_image(img);
                let (x, y) = (f64::from(r.min_x), f64::from(r.min_y));
                let (wf, hf) = (f64::from(w), f64::from(h));
                // Top row first, as in rasterize_shading (rule
                // pdf-shading-flip).
                let place = FLIP
                    .then(Matrix::scale(wf, hf))
                    .then(Matrix::translate(x, y));
                Self::write_matrix(&mut content, place, "cm");
                let _ = writeln!(content, "/{image} Do");
                bbox = [x, y, x + wf, y + hf];
            }
        }
        let name = format!("Fm{}", self.res.forms.len());
        self.res.forms.push(PendingForm {
            name: name.clone(),
            content,
            bbox,
            color_space: "DeviceGray",
            res,
        });
        name
    }
}

/// The unit square with v reversed.
const FLIP: Matrix = Matrix {
    a: 1.0,
    b: 0.0,
    c: 0.0,
    d: -1.0,
    e: 0.0,
    f: 1.0,
};

/// The inverse of a matrix. `None` if the determinant is near 0.
fn invert_matrix(m: Matrix) -> Option<Matrix> {
    let det = m.a * m.d - m.b * m.c;
    if det > -1e-12 && det < 1e-12 {
        return None;
    }
    let id = 1.0 / det;
    Some(Matrix {
        a: m.d * id,
        b: -m.b * id,
        c: -m.c * id,
        d: m.a * id,
        e: (m.c * m.f - m.d * m.e) * id,
        f: (m.b * m.e - m.a * m.f) * id,
    })
}

/// The straight colour of a premultiplied pixel, computed in 16 bits and
/// then cut to 8.
fn unpremultiply(p: &[u8]) -> [u8; 4] {
    let a = u32::from(p[3]) * 0x101;
    let ch = |c: u8| -> u8 {
        match p[3] {
            255 => c,
            0 => 0,
            _ => ((u32::from(c) * 0x101 * 0xffff / a) >> 8).min(255) as u8,
        }
    };
    [ch(p[0]), ch(p[1]), ch(p[2]), p[3]]
}

/// The RGB samples of an image, and the alpha if a pixel is not opaque.
/// The colours are straight (not multiplied by the alpha), as a soft mask
/// needs (rule pdf-image-straight). `None` for an empty or malformed image.
pub(crate) fn encode_image(img: &Pixmap) -> Option<EncodedImage> {
    let n = img.width as usize * img.height as usize;
    if n == 0 || img.data.len() != n * 4 {
        return None;
    }
    let mut rgb = Vec::with_capacity(n * 3);
    let mut alpha = Vec::with_capacity(n);
    for p in img.data.chunks_exact(4) {
        let p = match img.alpha {
            AlphaKind::Straight => [p[0], p[1], p[2], p[3]],
            AlphaKind::Premultiplied => unpremultiply(p),
        };
        rgb.extend_from_slice(&p[..3]);
        alpha.push(p[3]);
    }
    let z = |d: &[u8]| miniz_oxide::deflate::compress_to_vec_zlib(d, 6);
    Some(EncodedImage {
        width: img.width,
        height: img.height,
        rgb: z(&rgb),
        alpha: alpha.iter().any(|&a| a != 255).then(|| z(&alpha)),
    })
}

impl Device for PageDevice<'_> {
    fn size(&self) -> (u32, u32) {
        (self.w_pt as u32, self.h_pt as u32)
    }

    fn fill(&mut self, path: &Path, paint: &FillPaint) {
        if path.is_empty() {
            return;
        }
        self.end_text();
        let g = ExtGState {
            fill_alpha: Some(f64::from(paint.color.a) / 255.0),
            blend: paint.blend,
            ..ExtGState::default()
        };
        let scope = g.needed();
        if scope {
            self.buf.push_str("q\n");
            self.emit_gstate(g);
        }
        self.set_color(paint.color, "rg");
        self.write_path(path);
        self.buf.push_str(match paint.rule {
            FillRule::EvenOdd => "f*\n",
            FillRule::NonZero => "f\n",
        });
        if scope {
            self.buf.push_str("Q\n");
        }
    }

    fn stroke(&mut self, path: &Path, paint: &StrokePaint) {
        if path.is_empty() {
            return;
        }
        self.end_text();
        let g = ExtGState {
            stroke_alpha: Some(f64::from(paint.color.a) / 255.0),
            blend: paint.blend,
            ..ExtGState::default()
        };
        let scope = g.needed();
        if scope {
            self.buf.push_str("q\n");
            self.emit_gstate(g);
        }
        self.set_color(paint.color, "RG");
        let cap = match paint.cap {
            LineCap::Butt => 0,
            LineCap::Round => 1,
            LineCap::Square => 2,
        };
        let join = match paint.join {
            LineJoin::Miter => 0,
            LineJoin::Round => 1,
            LineJoin::Bevel => 2,
        };
        // The PDF default miter limit, as in the raster backend.
        let miter = if paint.miter_limit < 1.0 {
            10.0
        } else {
            paint.miter_limit
        };
        let _ = write!(
            self.buf,
            "{} w\n{cap} J\n{join} j\n{} M\n",
            format_real(paint.width),
            format_real(miter)
        );
        self.write_dash(&paint.dash_array, paint.dash_phase);
        self.write_path(path);
        self.buf.push_str("S\n");
        if scope {
            self.buf.push_str("Q\n");
        }
    }

    fn draw_image(&mut self, img: &Pixmap, ctm: Matrix, alpha: f64, blend: BlendMode) {
        let Some(encoded) = encode_image(img) else {
            // No reference is drawn to an image that cannot be written
            // (rule pdf-empty-image).
            self.log("pdfwrite: image embed failed: pdfwrite: empty image");
            return;
        };
        self.end_text();
        let name = self.res.add_image(encoded);
        self.draw_named_image(&name, ctm, alpha, blend);
    }

    fn draw_glyph_image(
        &mut self,
        key: GlyphImageKey,
        place: Matrix,
        decode: &mut dyn FnMut() -> Option<GlyphImage>,
    ) -> bool {
        let Some(images) = self.glyph_images else {
            let Some(gi) = decode() else {
                return false;
            };
            self.draw_image(&gi.img, gi.local.then(place), 1.0, BlendMode::Normal);
            return true;
        };
        let Some((encoded, hash, local)) = images.get(key, decode) else {
            return false;
        };
        self.end_text();
        let name = self.res.add_shared_image(encoded, hash);
        self.draw_named_image(&name, local.then(place), 1.0, BlendMode::Normal);
        true
    }

    /// Writes the glyph as text in render mode 3 (no fill, no stroke), in
    /// the text run, so that the text of a colour glyph extracts and is
    /// found by a search. A glyph with no code (a face that cannot be
    /// embedded) has none.
    fn draw_hidden_glyph(&mut self, g: &GlyphRef<'_>) {
        let Some(face) = g.face.as_any().downcast_ref::<Face>() else {
            return;
        };
        let embed = self.embed;
        if let Some(code) = embed.code(face, g.gid) {
            self.queue_glyph(g, code, true);
        }
    }

    fn fill_glyph(&mut self, outline: &Path, color: Rgba8, blend: BlendMode) {
        self.fill(
            outline,
            &FillPaint {
                color,
                rule: FillRule::NonZero,
                blend,
            },
        );
    }

    fn draw_glyph(&mut self, g: &GlyphRef<'_>) {
        let Some(face) = g.face.as_any().downcast_ref::<Face>() else {
            self.fill_glyph_outline(g);
            return;
        };
        let embed = self.embed;
        let Some(code) = embed.code(face, g.gid) else {
            self.log(&format!(
                "pdfwrite: glyph {} not embeddable as text; drawing outline",
                g.gid
            ));
            self.fill_glyph_outline(g);
            return;
        };
        self.queue_glyph(g, code, false);
    }

    fn fill_shading(&mut self, shader: &dyn Shader, ctm: Matrix, blend: BlendMode) {
        self.end_text();
        if !self.try_native_shading(shader, ctm, blend) {
            self.rasterize_shading(shader, ctm, blend);
        }
    }

    fn push_clip(&mut self, path: &Path, rule: FillRule) {
        self.end_text();
        if path.is_empty() {
            // A clip to nothing hides what follows (rule pdf-empty-clip).
            self.buf.push_str("0 0 0 0 re\nW n\n");
            self.clip_rect = Some(NO_AREA);
            return;
        }
        self.write_path(path);
        self.buf.push_str(match rule {
            FillRule::EvenOdd => "W* n\n",
            FillRule::NonZero => "W n\n",
        });
        if let Some(b) = path.bounds() {
            let b = ClipBounds {
                min_x: b.min_x,
                min_y: b.min_y,
                max_x: b.max_x,
                max_y: b.max_y,
            };
            self.clip_rect = intersect(self.clip_rect, Some(b));
        }
    }

    /// The content until `end_group` goes into a form of its own. The clip
    /// is put aside and applied one time, when the form is painted.
    fn begin_group(
        &mut self,
        alpha: f64,
        blend: BlendMode,
        clip_mask: Option<&GroupMask>,
        soft_mask: Option<&GroupMask>,
    ) {
        self.end_text();
        self.groups.push(GroupFrame {
            buf: std::mem::take(&mut self.buf),
            res: std::mem::take(&mut self.res),
            gs_names: std::mem::take(&mut self.gs_names),
            outer_clip: self.clip_rect.take(),
            clip_stack: std::mem::take(&mut self.clip_stack),
            alpha,
            blend,
            clip_mask: clip_mask.cloned(),
            soft_mask: soft_mask.cloned(),
        });
    }

    /// The group is a transparency form, painted with its alpha and blend
    /// mode, the clip mask as a clip rectangle and the soft mask in the
    /// `gs`.
    fn end_group(&mut self) {
        let Some(frame) = self.groups.pop() else {
            return;
        };
        self.end_text();
        let (alpha, blend) = (frame.alpha, frame.blend);
        let (clip_mask, soft_mask) = (frame.clip_mask.as_ref(), frame.soft_mask.as_ref());
        // Close what the group left open.
        for _ in 0..self.clip_stack.len() {
            self.buf.push_str("Q\n");
        }
        let page = ClipBounds {
            min_x: 0.0,
            min_y: 0.0,
            max_x: self.w_pt,
            max_y: self.h_pt,
        };
        let bb = intersect(Some(page), frame.outer_clip).unwrap_or(page);
        let name = format!("Fm{}", frame.res.forms.len());
        let form = PendingForm {
            name: name.clone(),
            content: std::mem::replace(&mut self.buf, frame.buf),
            bbox: [bb.min_x, bb.min_y, bb.max_x, bb.max_y],
            color_space: "DeviceRGB",
            res: std::mem::replace(&mut self.res, frame.res),
        };
        self.res.forms.push(form);
        self.gs_names = frame.gs_names;
        self.clip_rect = frame.outer_clip;
        self.clip_stack = frame.clip_stack;

        let mut g = ExtGState {
            fill_alpha: Some(alpha.clamp(0.0, 1.0)),
            blend,
            ..ExtGState::default()
        };
        if let Some(m) = soft_mask {
            g.smask = Some(
                match self.soft_masks.iter().position(|(s, _)| Arc::ptr_eq(s, m)) {
                    Some(i) => self.soft_masks.swap_remove(i).1,
                    None => SoftMask {
                        form: self.raster_mask_form(m),
                        alpha: false,
                    },
                },
            );
        }
        self.buf.push_str("q\n");
        if let Some(m) = clip_mask {
            let r = m.rect;
            let _ = write!(
                self.buf,
                "{} {} {} {} re\nW n\n",
                format_real(f64::from(r.min_x)),
                format_real(f64::from(r.min_y)),
                format_real(f64::from(r.width())),
                format_real(f64::from(r.height()))
            );
        }
        self.emit_gstate(g);
        let _ = writeln!(self.buf, "/{name} Do");
        self.buf.push_str("Q\n");
    }

    fn save(&mut self) {
        self.end_text();
        self.buf.push_str("q\n");
        self.clip_stack.push(self.clip_rect);
    }

    fn restore(&mut self) {
        // A restore with no save (in this group) does nothing, so no `Q`
        // has no `q`.
        if let Some(c) = self.clip_stack.pop() {
            self.end_text();
            self.buf.push_str("Q\n");
            self.clip_rect = c;
        }
    }

    /// The bounding box of the union, which `end_group` writes as a clip
    /// rectangle. Only the rectangle is read, so the mask holds no coverage
    /// (coverage for a large path takes much memory).
    fn build_clip_mask(&mut self, paths: &[MaskPath<'_>]) -> GroupMask {
        let union = paths
            .iter()
            .filter_map(|mp| mp.path.bounds())
            .reduce(|a, b| omnidoc_render::Rect {
                min_x: a.min_x.min(b.min_x),
                min_y: a.min_y.min(b.min_y),
                max_x: a.max_x.max(b.max_x),
                max_y: a.max_y.max(b.max_y),
            });
        let Some(u) = union else {
            return Arc::new(AlphaMask::empty());
        };
        Arc::new(AlphaMask {
            rect: IRect {
                min_x: u.min_x.floor() as i32,
                min_y: u.min_y.floor() as i32,
                max_x: u.max_x.ceil() as i32,
                max_y: u.max_y.ceil() as i32,
            },
            data: Vec::new(),
        })
    }

    /// The content goes in a form of its own, and the mask that is given
    /// back stands for that form; `end_group` finds it by identity and
    /// writes a native soft mask. The form is a resource of the current
    /// content: the mask is built before its group starts, and the `gs`
    /// that uses it is written there.
    ///
    /// For an alpha mask the soft mask reads the alpha of the form, not its
    /// luminosity (rule pdf-mask-alpha).
    fn build_luminance_mask(
        &mut self,
        size: (u32, u32),
        alpha_only: bool,
        paint: &mut dyn FnMut(&mut dyn Device),
    ) -> Option<GroupMask> {
        if size.0 == 0 || size.1 == 0 {
            return None;
        }
        let (w, h) = (f64::from(size.0), f64::from(size.1));
        let mut scratch = PageDevice::new(w, h, self.embed);
        scratch.glyph_images = self.glyph_images;
        paint(&mut scratch);
        let (content, res) = scratch.finish();
        let forms = &mut self.res.forms;
        let name = format!("Fm{}", forms.len());
        forms.push(PendingForm {
            name: name.clone(),
            content,
            bbox: [0.0, 0.0, w, h],
            color_space: if alpha_only {
                "DeviceRGB"
            } else {
                "DeviceGray"
            },
            res,
        });
        let sentinel = Arc::new(AlphaMask {
            rect: IRect {
                min_x: 0,
                min_y: 0,
                max_x: 1,
                max_y: 1,
            },
            data: vec![255],
        });
        self.soft_masks.push((
            sentinel.clone(),
            SoftMask {
                form: name,
                alpha: alpha_only,
            },
        ));
        Some(sentinel)
    }

    /// A PDF has no pixels to read back, so a filter paints unfiltered.
    fn render_offscreen(
        &mut self,
        _size: (u32, u32),
        _paint: &mut dyn FnMut(&mut dyn Device),
    ) -> Option<Pixmap> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect_path() -> Path {
        let mut p = Path::default();
        p.move_to(1.0, 2.0);
        p.line_to(3.0, 2.0);
        p.line_to(3.0, 4.0);
        p.close();
        p
    }

    fn red(a: u8) -> Rgba8 {
        Rgba8 {
            r: 255,
            g: 0,
            b: 0,
            a,
        }
    }

    // The image of a colour glyph is decoded and encoded one time for a
    // document, however many times the pages draw it.
    #[test]
    fn glyph_image_is_decoded_once() {
        let e = FontEmbedder::default();
        let images = GlyphImages::default();
        let key = |gid| GlyphImageKey {
            face: 1,
            gid,
            size_bits: 12f64.to_bits(),
        };
        let mut img = Pixmap::new(2, 2, AlphaKind::Straight);
        img.data.fill(200);
        let mut decodes = 0;
        let mut empty = 0;
        for _page in 0..2 {
            let mut d = PageDevice::new(10.0, 10.0, &e).with_glyph_images(&images);
            for i in 0..5 {
                let place = Matrix::translate(f64::from(i), 0.0);
                assert!(d.draw_glyph_image(key(5), place, &mut || {
                    decodes += 1;
                    Some(GlyphImage {
                        img: img.clone(),
                        local: Matrix::IDENTITY,
                    })
                }));
                // A glyph with no image is not asked again either.
                assert!(!d.draw_glyph_image(key(6), place, &mut || {
                    empty += 1;
                    None
                }));
            }
            let (c, res) = d.finish();
            assert_eq!(res.images.len(), 1);
            assert_eq!(c.matches("/Im0 Do").count(), 5);
        }
        assert_eq!((decodes, empty), (1, 1));
    }

    // A colour glyph is also text in render mode 3, in the run of the text
    // around it: a `Tr` changes the mode in the one text object, and the
    // mode is 0 again at its end. A glyph with no code has no text.
    #[test]
    fn hidden_glyph_is_render_mode_3() {
        let font = include_bytes!("../../font/assets/gofont/Go-Regular.ttf");
        let face = Arc::new(Face::load_sfnt(font).unwrap());
        let gid = u16::try_from(face.gid(u32::from('A')).unwrap()).unwrap();
        let mut e = FontEmbedder::default();
        e.use_glyph(&face, gid, &['A']);
        let mut d = PageDevice::new(100.0, 100.0, &e);
        let glyph = |gid, x| GlyphRef {
            face: &*face,
            gid,
            chars: &['A'],
            transform: Matrix {
                a: 10.0,
                d: -10.0,
                e: x,
                f: 50.0,
                ..Matrix::IDENTITY
            },
            advance: 0.0,
            color: red(255),
            blend: BlendMode::Normal,
        };
        d.draw_glyph(&glyph(gid, 0.0));
        d.draw_hidden_glyph(&glyph(gid, 20.0));
        d.draw_hidden_glyph(&glyph(gid + 1, 30.0));
        d.draw_glyph(&glyph(gid, 40.0));
        d.draw_hidden_glyph(&glyph(gid, 60.0));
        let (c, _) = d.finish();
        assert_eq!(c.matches("BT\n").count(), 1, "{c}");
        assert_eq!(c.matches(" Tm\n").count(), 1, "{c}");
        assert_eq!(c.matches("3 Tr\n").count(), 2, "{c}");
        assert_eq!(c.matches("0 Tr\n").count(), 2, "{c}");
        assert_eq!(c.matches(&format!("{gid:04X}")).count(), 4, "{c}");
        assert!(!c.contains(" gs\n") && !c.contains("q\n"), "{c}");
        assert!(c.ends_with("0 Tr\nET\n"), "{c}");
    }

    #[test]
    fn opaque_fill_has_no_state() {
        let e = FontEmbedder::default();
        let mut d = PageDevice::new(10.0, 10.0, &e);
        d.fill(
            &rect_path(),
            &FillPaint {
                color: red(255),
                ..FillPaint::default()
            },
        );
        let (c, res) = d.finish();
        assert_eq!(c, "1 0 0 rg\n1 2 m\n3 2 l\n3 4 l\nh\nf\n");
        assert!(res.ext_gstates.is_empty());
    }

    #[test]
    fn equal_states_share_a_resource() {
        let e = FontEmbedder::default();
        let mut d = PageDevice::new(10.0, 10.0, &e);
        for _ in 0..3 {
            d.fill(
                &rect_path(),
                &FillPaint {
                    color: red(128),
                    ..FillPaint::default()
                },
            );
        }
        let (c, res) = d.finish();
        assert_eq!(res.ext_gstates.len(), 1);
        assert_eq!(c.matches("/GS0 gs").count(), 3);
    }

    #[test]
    fn unbalanced_calls_are_closed() {
        let e = FontEmbedder::default();
        let mut d = PageDevice::new(10.0, 10.0, &e);
        d.restore();
        d.save();
        d.begin_group(1.0, BlendMode::Normal, None, None);
        d.save();
        let (c, res) = d.finish();
        assert_eq!(c, "q\nq\n/Fm0 Do\nQ\nQ\n");
        assert_eq!(res.forms[0].content, "q\nQ\n");
    }

    #[test]
    fn soft_mask_is_found_by_identity() {
        let e = FontEmbedder::default();
        let mut d = PageDevice::new(10.0, 10.0, &e);
        let m = d
            .build_luminance_mask((5, 5), true, &mut |dev| {
                dev.fill(&rect_path(), &FillPaint::default())
            })
            .unwrap();
        d.begin_group(0.5, BlendMode::Normal, None, Some(&m));
        d.end_group();
        let (_, res) = d.finish();
        // The mask form is beside the group form, where the gs is.
        assert_eq!(res.forms.len(), 2);
        let (_, g) = &res.ext_gstates[0];
        assert_eq!(
            g.smask,
            Some(SoftMask {
                form: "Fm0".into(),
                alpha: true
            })
        );
    }

    /// A mask built in an open group is a resource of that group, where
    /// the `gs` of the inner group is.
    #[test]
    fn soft_mask_in_a_group_is_a_resource_of_that_group() {
        let e = FontEmbedder::default();
        let mut d = PageDevice::new(10.0, 10.0, &e);
        d.begin_group(1.0, BlendMode::Normal, None, None);
        let m = d
            .build_luminance_mask((5, 5), false, &mut |dev| {
                dev.fill(&rect_path(), &FillPaint::default())
            })
            .unwrap();
        d.begin_group(0.5, BlendMode::Normal, None, Some(&m));
        d.end_group();
        d.end_group();
        let (_, res) = d.finish();
        assert_eq!(res.forms.len(), 1);
        let outer = &res.forms[0].res;
        assert_eq!(outer.forms.len(), 2);
        let (_, g) = &outer.ext_gstates[0];
        assert_eq!(
            g.smask,
            Some(SoftMask {
                form: "Fm0".into(),
                alpha: false
            })
        );
    }

    /// Red above y = 5 (in user space), blue below; no native form.
    struct Halves;
    impl Shader for Halves {
        fn color_at(&self, _x: f64, y: f64) -> Option<Rgba8> {
            Some(if y < 5.0 {
                red(255)
            } else {
                Rgba8 {
                    r: 0,
                    g: 0,
                    b: 255,
                    a: 255,
                }
            })
        }
    }

    fn pixels(img: &EncodedImage) -> Vec<u8> {
        miniz_oxide::inflate::decompress_to_vec_zlib(&img.rgb).unwrap()
    }

    #[test]
    fn sampled_shading_is_upright_and_logged_once() {
        let e = FontEmbedder::default();
        let mut d = PageDevice::new(10.0, 10.0, &e);
        let lines = omnidoc_testlog::lines(|| {
            d.fill_shading(&Halves, Matrix::IDENTITY, BlendMode::Normal);
            d.fill_shading(&Halves, Matrix::IDENTITY, BlendMode::Normal);
        });
        let (c, res) = d.finish();
        assert_eq!(lines.len(), 1);
        // The top row is first and is drawn at the top.
        assert!(c.contains("10 0 0 -10 0 10 cm\n/Im0 Do"), "{c}");
        let px = pixels(&res.images[0].1);
        assert_eq!(&px[..3], &[255, 0, 0]);
        assert_eq!(&px[px.len() - 3..], &[0, 0, 255]);
    }

    #[test]
    fn sampled_shading_is_cut_to_the_band() {
        let e = FontEmbedder::default();
        let mut d = PageDevice::new(10.0, 10.0, &e);
        d.clip_band(0.0, 4.0);
        d.fill_shading(&Halves, Matrix::IDENTITY, BlendMode::Normal);
        let (c, res) = d.finish();
        assert!(c.starts_with("q\n0 0 10 4 re\nW n\n"), "{c}");
        assert_eq!(res.images[0].1.height, 4);
    }

    #[test]
    fn near_singular_shading_paints_nothing() {
        let e = FontEmbedder::default();
        let mut d = PageDevice::new(10.0, 10.0, &e);
        d.fill_shading(&Halves, Matrix::scale(1e-7, 1e-7), BlendMode::Normal);
        let (c, res) = d.finish();
        assert_eq!(c, "");
        assert!(res.images.is_empty());
    }

    #[test]
    fn raster_mask_is_an_opaque_gray_image() {
        let e = FontEmbedder::default();
        let mut d = PageDevice::new(10.0, 10.0, &e);
        let m = Arc::new(AlphaMask {
            rect: IRect {
                min_x: 0,
                min_y: 0,
                max_x: 1,
                max_y: 1,
            },
            data: vec![128],
        });
        d.begin_group(1.0, BlendMode::Normal, None, Some(&m));
        d.end_group();
        let (_, res) = d.finish();
        let mask = res
            .forms
            .iter()
            .find(|f| f.color_space == "DeviceGray")
            .unwrap();
        let img = &mask.res.images[0].1;
        assert_eq!(pixels(img), vec![128, 128, 128]);
        assert!(img.alpha.is_none());
        assert!(mask.content.contains("1 0 0 -1 0 1 cm"), "{}", mask.content);
    }

    #[test]
    fn image_alpha_is_a_state() {
        let e = FontEmbedder::default();
        let mut d = PageDevice::new(10.0, 10.0, &e);
        let img = Pixmap {
            width: 1,
            height: 1,
            alpha: AlphaKind::Straight,
            data: vec![1, 2, 3, 255],
        };
        d.draw_image(&img, Matrix::IDENTITY, 0.5, BlendMode::Normal);
        let (c, res) = d.finish();
        assert!(c.contains("/GS0 gs"));
        assert_eq!(res.ext_gstates[0].1.fill_alpha, Some(0.5));
        // An opaque image has no soft mask.
        assert!(res.images[0].1.alpha.is_none());
    }

    #[test]
    fn text_has_its_alpha() {
        let face =
            Arc::new(Face::load_standard("Helvetica", omnidoc_font::Style::default()).unwrap());
        let gid = face.gid('A' as u32).unwrap() as u16;
        let mut e = FontEmbedder::default();
        e.use_glyph(&face, gid, &['A']);
        let mut d = PageDevice::new(10.0, 10.0, &e);
        d.draw_glyph(&GlyphRef {
            face: face.as_ref(),
            gid,
            chars: &['A'],
            transform: Matrix::IDENTITY,
            advance: 1.0,
            color: red(128),
            blend: BlendMode::Normal,
        });
        let (c, res) = d.finish();
        assert!(c.starts_with("q\n/GS0 gs\n1 0 0 rg\nBT\n"), "{c}");
        assert!(res.ext_gstates[0]
            .1
            .fill_alpha
            .is_some_and(|a| (a - 128.0 / 255.0).abs() < 1e-9));
    }

    /// A face that is not a font program, so its glyphs paint as outlines.
    /// It keeps its outline: `outline` gives nothing, so a glyph paints
    /// only through `outline_shared`.
    struct SharedOutline(Arc<Path>);

    impl omnidoc_render::GlyphFace for SharedOutline {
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

    #[test]
    fn a_glyph_outline_is_the_shared_outline() {
        let face = SharedOutline(Arc::new(rect_path()));
        let e = FontEmbedder::default();
        let mut d = PageDevice::new(10.0, 10.0, &e);
        d.draw_glyph(&GlyphRef {
            face: &face,
            gid: 3,
            chars: &['A'],
            transform: Matrix::IDENTITY,
            advance: 1.0,
            color: red(255),
            blend: BlendMode::Normal,
        });
        let (c, _) = d.finish();
        assert!(c.contains("1 2 m\n3 2 l\n3 4 l\nh\n"), "{c}");
    }

    /// Glyphs with the same state share one text object; another alpha
    /// starts a new one in its own `q`, and the end of the content closes
    /// the last one.
    #[test]
    fn text_object_ends_at_a_new_alpha() {
        let face =
            Arc::new(Face::load_standard("Helvetica", omnidoc_font::Style::default()).unwrap());
        let gid = face.gid('A' as u32).unwrap() as u16;
        let mut e = FontEmbedder::default();
        e.use_glyph(&face, gid, &['A']);
        let mut d = PageDevice::new(10.0, 10.0, &e);
        let glyph = |x: f64, a: u8| GlyphRef {
            face: face.as_ref(),
            gid,
            chars: &['A'],
            transform: Matrix::translate(x, 0.0),
            advance: 1.0,
            color: red(a),
            blend: BlendMode::Normal,
        };
        d.draw_glyph(&glyph(0.0, 255));
        d.draw_glyph(&glyph(2.0, 255));
        d.draw_glyph(&glyph(4.0, 128));
        let (c, _) = d.finish();
        assert_eq!(
            c,
            "1 0 0 rg\nBT\n/F0 1 Tf\n1 0 0 1 0 0 Tm\n[<00>-1333<00>] TJ\nET\n\
             q\n/GS0 gs\n1 0 0 rg\nBT\n/F0 1 Tf\n1 0 0 1 4 0 Tm\n[<00>] TJ\nET\nQ\n"
        );
    }

    /// A glyph whose code maps to its characters is plain text. A cluster
    /// of two glyphs is two spans: the wider glyph (the base) has the
    /// characters, the other one none. A glyph that maps to other
    /// characters has its own.
    #[test]
    fn clusters_have_their_actual_text() {
        let face =
            Arc::new(Face::load_standard("Helvetica", omnidoc_font::Style::default()).unwrap());
        let gid = |c: char| face.gid(c as u32).unwrap() as u16;
        let mut e = FontEmbedder::default();
        e.use_glyph(&face, gid('m'), &['m']);
        e.use_glyph(&face, gid('i'), &['i']);
        let mut d = PageDevice::new(10.0, 10.0, &e);
        let glyph = |c: char, chars: &'static [char]| GlyphRef {
            face: face.as_ref(),
            gid: gid(c),
            chars,
            transform: Matrix::IDENTITY,
            advance: 1.0,
            color: red(255),
            blend: BlendMode::Normal,
        };
        d.draw_glyph(&glyph('m', &['m']));
        d.draw_glyph(&glyph('i', &['\u{0628}']));
        d.draw_glyph(&glyph('m', &[]));
        d.draw_glyph(&glyph('i', &['x']));
        let (c, _) = d.finish();
        let spans: Vec<&str> = c.lines().filter(|l| l.ends_with("BDC")).collect();
        assert_eq!(
            spans,
            [
                "/Span <</ActualText ()>> BDC",
                "/Span <</ActualText <FEFF0628>>> BDC",
                "/Span <</ActualText <FEFF0078>>> BDC",
            ],
            "{c}"
        );
        assert_eq!(c.matches("EMC").count(), 3, "{c}");
        assert!(
            c.starts_with("1 0 0 rg\nBT\n/F0 1 Tf\n1 0 0 1 0 0 Tm\n[<00>"),
            "{c}"
        );
    }

    #[test]
    fn clips() {
        let e = FontEmbedder::default();
        let mut d = PageDevice::new(10.0, 10.0, &e);
        d.push_clip(&rect_path(), FillRule::EvenOdd);
        d.push_clip(&Path::default(), FillRule::NonZero);
        let (c, _) = d.finish();
        assert_eq!(c, "1 2 m\n3 2 l\n3 4 l\nh\nW* n\n0 0 0 0 re\nW n\n");
    }

    #[test]
    fn zero_dashes_are_solid() {
        let e = FontEmbedder::default();
        let mut d = PageDevice::new(10.0, 10.0, &e);
        d.stroke(
            &rect_path(),
            &StrokePaint {
                color: red(255),
                width: 1.0,
                dash_array: vec![0.0, 0.0],
                ..StrokePaint::default()
            },
        );
        let (c, _) = d.finish();
        assert!(c.contains("[] 0 d\n"), "{c}");
    }

    #[test]
    fn premultiplied_image_is_straight() {
        let img = Pixmap {
            width: 1,
            height: 1,
            alpha: AlphaKind::Premultiplied,
            data: vec![64, 0, 0, 128],
        };
        let e = encode_image(&img).unwrap();
        let rgb = miniz_oxide::inflate::decompress_to_vec_zlib(&e.rgb).unwrap();
        assert_eq!(rgb, vec![127, 0, 0]);
        assert!(e.alpha.is_some());
        assert!(encode_image(&Pixmap::default()).is_none());
    }
}
