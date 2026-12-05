//! The SVG backend: a [`Device`] that writes paint calls as SVG markup.
//! Port of Go `pkg/internal/svgwrite`.
//!
//! Device space is SVG user space (origin top-left, y down), so coordinates
//! are written as they are. Paths, clips, groups and gradients stay vector.
//! Masks, offscreen content and a shading with no native SVG form are
//! rasterized by the raster backend and embedded as PNG images.
//!
//! Glyphs are written as outlines: one `<path>` in `<defs>` for each
//! distinct outline, and a `<use>` for each glyph, with an `aria-label` that
//! holds the source characters.
//!
//! Differences from Go:
//!
//! - A glyph outline is defined once for each distinct outline. Go keys the
//!   definitions on the face object, and writes the same outline again for
//!   each face object (a PDF font is made again at each `Tf`). A Rust face is
//!   a borrow, and its address can be reused by another face.
//! - Text in attributes and elements is escaped once for XML, and characters
//!   that XML does not allow are dropped. Go quotes `aria-label` with Go
//!   string escapes (`\\`, `\x01`), which XML does not read.
//! - A mask that covers no area hides its group. Go writes the group with no
//!   mask, so its content shows.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::sync::Arc;

use base64::Engine as _;
use omnidoc_raster::RasterDevice;
use omnidoc_render::{
    AlphaKind, AlphaMask, BlendMode, Device, FillPaint, FillRule, GlyphRef, GroupMask, LineCap,
    LineJoin, MaskPath, Matrix, Path, Pixmap, Rgba8, Segment, Shader, ShadingDesc, ShadingKind,
    ShadingStop, SpreadMode, StrokePaint,
};

/// Receives the notes of what SVG cannot hold.
pub type Logf = Option<Arc<dyn Fn(&str) + Send + Sync>>;

/// The largest image that the writer samples (a shading with no native
/// form), as in the raster backend.
const MAX_PIXELS: u64 = 1 << 27;

/// Go `Options`: the document-level settings of [`SvgDevice::finish`].
#[derive(Debug, Clone, Default)]
pub struct Options {
    /// Fills the page before the content. `None` leaves it transparent.
    pub background: Option<Rgba8>,
    /// The root `<title>`, when not empty.
    pub title: String,
}

/// A device-space rectangle that bounds the active clips.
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

/// Go `intersectClip`: `None` is "not clipped"; an empty result is a
/// zero rectangle, not `None`.
fn intersect_clip(a: Option<ClipBounds>, b: Option<ClipBounds>) -> Option<ClipBounds> {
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

/// One open element. `tag` is `None` for a save that opened no element.
struct Elem {
    tag: Option<&'static str>,
    from_save: bool,
    /// The clip bounds before this entry, restored when it closes.
    clip: Option<ClipBounds>,
}

/// One open group: its content, and the depth of the element stack when it
/// started.
struct GroupFrame {
    scratch: String,
    elem_base: usize,
}

/// Go `Device`: the markup of one page.
pub struct SvgDevice {
    root: String,
    /// `<clipPath>`, `<mask>`, gradient and glyph definitions. They are for
    /// the page, so an id resolves from anywhere.
    defs: String,
    w: u32,
    h: u32,
    elems: Vec<Elem>,
    clip_rect: Option<ClipBounds>,
    groups: Vec<GroupFrame>,
    /// The id of each glyph outline, by its path data.
    glyph_ids: HashMap<String, String>,
    empty_clip_defined: bool,
    next_id: u64,
    logf: Logf,
    warned: HashSet<&'static str>,
}

impl SvgDevice {
    /// A device for a page of `w` by `h` user units.
    pub fn new(w: u32, h: u32, logf: Logf) -> Self {
        Self {
            root: String::new(),
            defs: String::new(),
            w,
            h,
            elems: Vec::new(),
            clip_rect: None,
            groups: Vec::new(),
            glyph_ids: HashMap::new(),
            empty_clip_defined: false,
            next_id: 0,
            logf,
            warned: HashSet::new(),
        }
    }

    /// Go `WriteTo`: closes the open elements and returns the document.
    pub fn finish(mut self, opts: &Options) -> String {
        while !self.groups.is_empty() {
            self.end_group(1.0, BlendMode::Normal, None, None);
        }
        while !self.elems.is_empty() {
            self.pop_elem();
        }
        let (w, h) = (self.w, self.h);
        let mut sb = String::with_capacity(self.root.len() + self.defs.len() + 256);
        sb.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
        let _ = writeln!(
            sb,
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}\" height=\"{h}\" viewBox=\"0 0 {w} {h}\">"
        );
        if !opts.title.is_empty() {
            let _ = writeln!(sb, "<title>{}</title>", escape_text(&opts.title));
        }
        if !self.defs.is_empty() {
            sb.push_str("<defs>\n");
            sb.push_str(&self.defs);
            sb.push_str("</defs>\n");
        }
        if let Some(bg) = opts.background {
            let (hex, alpha) = color_attr(bg);
            if alpha > 0.0 {
                let _ = write!(sb, "<rect width=\"{w}\" height=\"{h}\" fill=\"{hex}\"");
                write_opacity(&mut sb, "fill-opacity", alpha);
                sb.push_str("/>\n");
            }
        }
        sb.push_str(&self.root);
        sb.push_str("</svg>\n");
        sb
    }

    /// The current output: the innermost open group, else the page.
    fn buf(&mut self) -> &mut String {
        match self.groups.last_mut() {
            Some(g) => &mut g.scratch,
            None => &mut self.root,
        }
    }

    fn warn_once(&mut self, key: &'static str, msg: impl FnOnce() -> String) {
        let Some(f) = &self.logf else {
            return;
        };
        if self.warned.insert(key) {
            f(&msg());
        }
    }

    fn id(&mut self, prefix: &str) -> String {
        self.next_id += 1;
        format!("{prefix}{}", self.next_id)
    }

    fn open_elem(&mut self, tag: &'static str, attrs: &str, from_save: bool) {
        let line = format!("<{tag}{attrs}>\n");
        self.buf().push_str(&line);
        self.elems.push(Elem {
            tag: Some(tag),
            from_save,
            clip: self.clip_rect,
        });
    }

    /// Closes the top element and restores its clip bounds; true if it was
    /// a save.
    fn pop_elem(&mut self) -> bool {
        let Some(e) = self.elems.pop() else {
            return false;
        };
        if let Some(tag) = e.tag {
            let line = format!("</{tag}>\n");
            self.buf().push_str(&line);
        }
        self.clip_rect = e.clip;
        e.from_save
    }

    fn ensure_empty_clip(&mut self) {
        if self.empty_clip_defined {
            return;
        }
        self.empty_clip_defined = true;
        self.defs
            .push_str("<clipPath id=\"empty-clip\"><path d=\"\"/></clipPath>\n");
    }

    /// Go `maskDef`: the mask as a `<mask>` definition, and its id.
    fn mask_def(&mut self, m: Option<&GroupMask>) -> Option<String> {
        let img = alpha_to_pixmap(m?)?;
        let Some(href) = png_data_uri(&img) else {
            self.warn_once("mask", || {
                "svgwrite: mask could not be encoded; group painted unmasked".into()
            });
            return None;
        };
        let r = m?.rect;
        let (x, y, w, h) = (r.min_x, r.min_y, r.width(), r.height());
        let id = self.id("mask");
        let _ = writeln!(
            self.defs,
            "<mask id=\"{id}\" mask-type=\"alpha\" maskUnits=\"userSpaceOnUse\" x=\"{x}\" y=\"{y}\" width=\"{w}\" height=\"{h}\"><image x=\"{x}\" y=\"{y}\" width=\"{w}\" height=\"{h}\" preserveAspectRatio=\"none\" href=\"{href}\"/></mask>"
        );
        Some(id)
    }

    /// Go `fillNativeGradient`: false if the geometry has no native form.
    fn fill_native_gradient(&mut self, desc: &ShadingDesc, ctm: Matrix, blend: BlendMode) -> bool {
        if desc.stops.is_empty() {
            return false;
        }
        let b = self.clip_rect.unwrap_or(ClipBounds {
            min_x: 0.0,
            min_y: 0.0,
            max_x: f64::from(self.w),
            max_y: f64::from(self.h),
        });
        if b.max_x <= b.min_x || b.max_y <= b.min_y {
            return true;
        }
        let c = desc.coords;
        let (open, close) = match desc.kind {
            ShadingKind::Axial => {
                if c[0] == c[2] && c[1] == c[3] {
                    return false;
                }
                (
                    format!(
                        "<linearGradient gradientUnits=\"userSpaceOnUse\" x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\"",
                        format_coord(c[0]),
                        format_coord(c[1]),
                        format_coord(c[2]),
                        format_coord(c[3])
                    ),
                    "</linearGradient>\n",
                )
            }
            ShadingKind::Radial => {
                // SVG has no focal radius.
                if c[5] <= 0.0 || c[2] != 0.0 {
                    return false;
                }
                (
                    format!(
                        "<radialGradient gradientUnits=\"userSpaceOnUse\" cx=\"{}\" cy=\"{}\" r=\"{}\" fx=\"{}\" fy=\"{}\"",
                        format_coord(c[3]),
                        format_coord(c[4]),
                        format_coord(c[5]),
                        format_coord(c[0]),
                        format_coord(c[1])
                    ),
                    "</radialGradient>\n",
                )
            }
        };
        let id = self.id("grad");
        let tag_end = open.find(' ').unwrap_or(open.len());
        let mut def = format!("{} id=\"{id}\"{}", &open[..tag_end], &open[tag_end..]);
        match desc.spread {
            SpreadMode::Pad => {}
            SpreadMode::Reflect => def.push_str(" spreadMethod=\"reflect\""),
            SpreadMode::Repeat => def.push_str(" spreadMethod=\"repeat\""),
        }
        if !is_identity(ctm) {
            let _ = write!(def, " gradientTransform=\"{}\"", matrix_attr(ctm));
        }
        def.push('>');
        write_stops(&mut def, &desc.stops);
        def.push_str(close);
        self.defs.push_str(&def);

        let mut s = format!(
            "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" fill=\"url(#{id})\"",
            format_coord(b.min_x),
            format_coord(b.min_y),
            format_coord(b.max_x - b.min_x),
            format_coord(b.max_y - b.min_y)
        );
        write_blend(&mut s, blend);
        s.push_str("/>\n");
        self.buf().push_str(&s);
        true
    }

    /// Go `rasterizeShading`: samples the shader over the clip bounds and
    /// embeds the image.
    fn rasterize_shading(&mut self, shader: &dyn Shader, ctm: Matrix, blend: BlendMode) {
        let Some(inv) = invert_matrix(ctm) else {
            self.warn_once("shading-singular", || {
                "svgwrite: shading has a singular transform; skipped".into()
            });
            return;
        };
        let page = ClipBounds {
            min_x: 0.0,
            min_y: 0.0,
            max_x: f64::from(self.w),
            max_y: f64::from(self.h),
        };
        let b = intersect_clip(self.clip_rect, Some(page)).unwrap_or(page);
        let (min_x, min_y) = (b.min_x.floor(), b.min_y.floor());
        let (w, h) = (b.max_x.ceil() - min_x, b.max_y.ceil() - min_y);
        if !(w > 0.0 && h > 0.0) {
            return;
        }
        // The bounds are inside the page, so they are finite.
        let (w, h) = (w as u32, h as u32);
        if u64::from(w) * u64::from(h) > MAX_PIXELS {
            self.warn_once("shading-size", || {
                format!("svgwrite: shading of {w}x{h} pixels exceeds the {MAX_PIXELS}-pixel cap; skipped")
            });
            return;
        }
        self.warn_once("shading-raster", || {
            "svgwrite: shading has no native SVG form; embedding a sampled image".into()
        });
        let mut img = Pixmap::new(w, h, AlphaKind::Straight);
        let mut any = false;
        for (i, px) in img.data.chunks_exact_mut(4).enumerate() {
            let (x, y) = ((i % w as usize) as f64, (i / w as usize) as f64);
            let (ux, uy) = inv.apply(min_x + x + 0.5, min_y + y + 0.5);
            if let Some(c) = shader.color_at(ux, uy) {
                px.copy_from_slice(&[c.r, c.g, c.b, c.a]);
                any = true;
            }
        }
        if !any {
            return;
        }
        // draw_image flips v (PDF image space); this image has its top row
        // first, so the placement flips it back.
        let place = FLIP
            .then(Matrix::scale(f64::from(w), f64::from(h)))
            .then(Matrix::translate(min_x, min_y));
        self.draw_image(&img, place, 1.0, blend);
    }

    /// A scratch raster device for the content that SVG cannot express.
    fn scratch(w: u32, h: u32) -> Option<RasterDevice> {
        if w == 0 || h == 0 {
            return None;
        }
        RasterDevice::new(w, h, Rgba8::default())
    }
}

/// The unit square with v reversed: PDF image space to SVG image space.
const FLIP: Matrix = Matrix {
    a: 1.0,
    b: 0.0,
    c: 0.0,
    d: -1.0,
    e: 0.0,
    f: 1.0,
};

impl Device for SvgDevice {
    fn size(&self) -> (u32, u32) {
        (self.w, self.h)
    }

    fn fill(&mut self, path: &Path, paint: &FillPaint) {
        if path.is_empty() {
            return;
        }
        let mut s = String::from("<path d=\"");
        append_path_data(&mut s, path);
        s.push('"');
        write_fill_attrs(&mut s, paint);
        write_blend(&mut s, paint.blend);
        s.push_str("/>\n");
        self.buf().push_str(&s);
    }

    fn stroke(&mut self, path: &Path, paint: &StrokePaint) {
        if path.is_empty() {
            return;
        }
        let mut s = String::from("<path d=\"");
        append_path_data(&mut s, path);
        s.push('"');
        write_stroke_attrs(&mut s, paint);
        write_blend(&mut s, paint.blend);
        s.push_str("/>\n");
        self.buf().push_str(&s);
    }

    fn draw_image(&mut self, img: &Pixmap, ctm: Matrix, alpha: f64, blend: BlendMode) {
        let Some(href) = png_data_uri(img) else {
            self.warn_once("image", || {
                "svgwrite: image could not be encoded; skipped".into()
            });
            return;
        };
        let place = FLIP.then(ctm);
        let mut s = String::with_capacity(href.len() + 128);
        s.push_str("<image width=\"1\" height=\"1\" preserveAspectRatio=\"none\" href=\"");
        s.push_str(&href);
        s.push('"');
        if !is_identity(place) {
            let _ = write!(s, " transform=\"{}\"", matrix_attr(place));
        }
        write_opacity(&mut s, "opacity", alpha);
        write_blend(&mut s, blend);
        s.push_str("/>\n");
        self.buf().push_str(&s);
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
        let Some(outline) = g.face.outline(g.gid) else {
            return;
        };
        if outline.is_empty() {
            return;
        }
        // The outline is in em space; one definition serves each size and
        // position, through the transform of the `<use>`.
        let mut data = String::new();
        append_path_data(&mut data, &outline);
        let id = match self.glyph_ids.get(&data) {
            Some(id) => id.clone(),
            None => {
                let id = self.id("g");
                let _ = writeln!(self.defs, "<path id=\"{id}\" d=\"{data}\"/>");
                self.glyph_ids.insert(data, id.clone());
                id
            }
        };
        let (hex, alpha) = color_attr(g.color);
        let mut s = format!("<use href=\"#{id}\" fill=\"{hex}\"");
        write_opacity(&mut s, "fill-opacity", alpha);
        if !is_identity(g.transform) {
            let _ = write!(s, " transform=\"{}\"", matrix_attr(g.transform));
        }
        let chars: String = g.chars.iter().collect();
        let label = escape_text(chars.trim());
        if !label.is_empty() {
            let _ = write!(s, " aria-label=\"{label}\"");
        }
        write_blend(&mut s, g.blend);
        s.push_str("/>\n");
        self.buf().push_str(&s);
    }

    fn fill_shading(&mut self, shader: &dyn Shader, ctm: Matrix, blend: BlendMode) {
        if let Some(desc) = shader.describe() {
            if self.fill_native_gradient(&desc, ctm, blend) {
                return;
            }
        }
        self.rasterize_shading(shader, ctm, blend);
    }

    fn push_clip(&mut self, path: &Path, rule: FillRule) {
        if path.is_empty() {
            // A clip to nothing hides what follows.
            self.ensure_empty_clip();
            self.open_elem("g", " clip-path=\"url(#empty-clip)\"", false);
            self.clip_rect = Some(NO_AREA);
            return;
        }
        let id = self.id("clip");
        let mut def = format!("<clipPath id=\"{id}\" clipPathUnits=\"userSpaceOnUse\"><path d=\"");
        append_path_data(&mut def, path);
        def.push('"');
        if rule == FillRule::EvenOdd {
            def.push_str(" clip-rule=\"evenodd\"");
        }
        def.push_str("/></clipPath>\n");
        self.defs.push_str(&def);
        self.open_elem("g", &format!(" clip-path=\"url(#{id})\""), false);
        if let Some(r) = path.bounds() {
            let r = ClipBounds {
                min_x: r.min_x,
                min_y: r.min_y,
                max_x: r.max_x,
                max_y: r.max_y,
            };
            self.clip_rect = intersect_clip(self.clip_rect, Some(r));
        }
    }

    fn begin_group(&mut self) {
        self.groups.push(GroupFrame {
            scratch: String::new(),
            elem_base: self.elems.len(),
        });
    }

    fn end_group(
        &mut self,
        alpha: f64,
        blend: BlendMode,
        clip_mask: Option<&GroupMask>,
        soft_mask: Option<&GroupMask>,
    ) {
        let Some(base) = self.groups.last().map(|g| g.elem_base) else {
            return;
        };
        // The closing tags go into the group, so close them before it is
        // taken off the stack.
        while self.elems.len() > base {
            self.pop_elem();
        }
        let Some(frame) = self.groups.pop() else {
            return;
        };
        let body = frame.scratch;
        if body.is_empty() {
            return;
        }
        // A mask that covers no area hides the group (rule svg-empty-mask).
        let covers_nothing = |m: Option<&GroupMask>| m.is_some_and(|m| m.rect.is_empty());
        if covers_nothing(clip_mask) || covers_nothing(soft_mask) {
            return;
        }
        let mut attrs = String::new();
        write_opacity(&mut attrs, "opacity", alpha);
        write_blend(&mut attrs, blend);
        // The two masks are two nested elements: one element has only one
        // mask attribute.
        if let Some(id) = self.mask_def(clip_mask) {
            let _ = write!(attrs, " mask=\"url(#{id})\"");
        }
        let soft = self.mask_def(soft_mask);
        let out = self.buf();
        if let Some(id) = &soft {
            let _ = writeln!(out, "<g mask=\"url(#{id})\">");
        }
        let _ = write!(out, "<g{attrs}>\n{body}</g>\n");
        if soft.is_some() {
            out.push_str("</g>\n");
        }
    }

    /// Records a restore point. It writes nothing until a clip needs an
    /// element.
    fn save(&mut self) {
        self.elems.push(Elem {
            tag: None,
            from_save: true,
            clip: self.clip_rect,
        });
    }

    fn restore(&mut self) {
        let base = self.groups.last().map_or(0, |g| g.elem_base);
        while self.elems.len() > base {
            if self.pop_elem() {
                return;
            }
        }
    }

    fn build_clip_mask(&mut self, paths: &[MaskPath<'_>]) -> GroupMask {
        match Self::scratch(self.w, self.h) {
            Some(mut rd) => rd.build_clip_mask(paths),
            None => Arc::new(AlphaMask::empty()),
        }
    }

    fn build_luminance_mask(
        &mut self,
        size: (u32, u32),
        alpha_only: bool,
        paint: &mut dyn FnMut(&mut dyn Device),
    ) -> Option<GroupMask> {
        match Self::scratch(size.0, size.1) {
            Some(mut rd) => rd.build_luminance_mask(size, alpha_only, paint),
            None => Some(Arc::new(AlphaMask::empty())),
        }
    }

    fn render_offscreen(
        &mut self,
        size: (u32, u32),
        paint: &mut dyn FnMut(&mut dyn Device),
    ) -> Option<Pixmap> {
        Self::scratch(size.0, size.1)?.render_offscreen(size, paint)
    }
}

/// Go `invertMatrix`: `None` if the determinant is near 0.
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

/// Go `formatCoord`: at most 4 decimals, no trailing zeros. A value that is
/// not finite is 0, and a large value is clamped, so a viewer does not drop
/// the element.
pub fn format_coord(f: f64) -> String {
    const MAX: f64 = 3.403e38;
    let f = if f.is_finite() {
        f.clamp(-MAX, MAX)
    } else {
        0.0
    };
    let mut s = format!("{f:.4}");
    if s.contains('.') {
        s.truncate(s.trim_end_matches('0').trim_end_matches('.').len());
    }
    if s.is_empty() || s == "-0" {
        s = "0".into();
    }
    s
}

/// Go `appendPathData`: `M`, `L`, `C` and `Z`, separated by spaces.
fn append_path_data(sb: &mut String, p: &Path) {
    for (i, s) in p.segments.iter().enumerate() {
        if i > 0 {
            sb.push(' ');
        }
        let coords: &[f64] = match *s {
            Segment::MoveTo(pt) => {
                sb.push('M');
                &[pt.x, pt.y]
            }
            Segment::LineTo(pt) => {
                sb.push('L');
                &[pt.x, pt.y]
            }
            Segment::CubeTo { c1, c2, to, .. } => {
                sb.push('C');
                &[c1.x, c1.y, c2.x, c2.y, to.x, to.y]
            }
            Segment::Close => {
                sb.push('Z');
                &[]
            }
        };
        for &v in coords {
            sb.push(' ');
            sb.push_str(&format_coord(v));
        }
    }
}

fn matrix_attr(m: Matrix) -> String {
    let v = [m.a, m.b, m.c, m.d, m.e, m.f].map(format_coord);
    format!("matrix({})", v.join(" "))
}

fn is_identity(m: Matrix) -> bool {
    m.a == 1.0 && m.b == 0.0 && m.c == 0.0 && m.d == 1.0 && m.e == 0.0 && m.f == 0.0
}

/// Go `colorAttr`: the RGB as hex, and the alpha in `[0,1]`.
fn color_attr(c: Rgba8) -> (String, f64) {
    (
        format!("#{:02x}{:02x}{:02x}", c.r, c.g, c.b),
        f64::from(c.a) / 255.0,
    )
}

/// Go `writeOpacity`: the attribute only when not opaque.
fn write_opacity(sb: &mut String, name: &str, v: f64) {
    if v >= 1.0 {
        return;
    }
    let v = if v < 0.0 { 0.0 } else { v };
    let _ = write!(sb, " {name}=\"{}\"", format_coord(v));
}

fn write_fill_attrs(sb: &mut String, paint: &FillPaint) {
    let (hex, alpha) = color_attr(paint.color);
    let _ = write!(sb, " fill=\"{hex}\"");
    write_opacity(sb, "fill-opacity", alpha);
    if paint.rule == FillRule::EvenOdd {
        sb.push_str(" fill-rule=\"evenodd\"");
    }
}

/// Go `writeStrokeAttrs`. The values are in device space, as the path.
fn write_stroke_attrs(sb: &mut String, paint: &StrokePaint) {
    let (hex, alpha) = color_attr(paint.color);
    let _ = write!(sb, " fill=\"none\" stroke=\"{hex}\"");
    write_opacity(sb, "stroke-opacity", alpha);
    if paint.width != 1.0 {
        let _ = write!(sb, " stroke-width=\"{}\"", format_coord(paint.width));
    }
    match paint.cap {
        LineCap::Butt => {}
        LineCap::Round => sb.push_str(" stroke-linecap=\"round\""),
        LineCap::Square => sb.push_str(" stroke-linecap=\"square\""),
    }
    match paint.join {
        LineJoin::Miter => {}
        LineJoin::Round => sb.push_str(" stroke-linejoin=\"round\""),
        LineJoin::Bevel => sb.push_str(" stroke-linejoin=\"bevel\""),
    }
    if paint.join == LineJoin::Miter && paint.miter_limit > 0.0 && paint.miter_limit != 4.0 {
        let _ = write!(
            sb,
            " stroke-miterlimit=\"{}\"",
            format_coord(paint.miter_limit)
        );
    }
    write_dash_attrs(sb, &paint.dash_array, paint.dash_phase);
}

/// Go `writeDashAttrs`: no dash for an empty list, a negative dash or a sum
/// of 0 (solid).
fn write_dash_attrs(sb: &mut String, dashes: &[f64], phase: f64) {
    if dashes.is_empty() || dashes.iter().any(|&d| d < 0.0) {
        return;
    }
    if dashes.iter().sum::<f64>() <= 0.0 {
        return;
    }
    let list: Vec<String> = dashes.iter().map(|&d| format_coord(d)).collect();
    let _ = write!(sb, " stroke-dasharray=\"{}\"", list.join(","));
    if phase != 0.0 {
        let _ = write!(sb, " stroke-dashoffset=\"{}\"", format_coord(phase));
    }
}

/// The CSS `mix-blend-mode` of a blend mode; nothing for source-over.
fn write_blend(sb: &mut String, mode: BlendMode) {
    let css = match mode {
        BlendMode::Normal => return,
        BlendMode::Multiply => "multiply",
        BlendMode::Screen => "screen",
        BlendMode::Overlay => "overlay",
        BlendMode::Darken => "darken",
        BlendMode::Lighten => "lighten",
        BlendMode::ColorDodge => "color-dodge",
        BlendMode::ColorBurn => "color-burn",
        BlendMode::HardLight => "hard-light",
        BlendMode::SoftLight => "soft-light",
        BlendMode::Difference => "difference",
        BlendMode::Exclusion => "exclusion",
        BlendMode::Hue => "hue",
        BlendMode::Saturation => "saturation",
        BlendMode::Color => "color",
        BlendMode::Luminosity => "luminosity",
    };
    let _ = write!(sb, " style=\"mix-blend-mode:{css}\"");
}

fn write_stops(sb: &mut String, stops: &[ShadingStop]) {
    for s in stops {
        let (hex, alpha) = color_attr(s.color);
        let _ = write!(
            sb,
            "<stop offset=\"{}\" stop-color=\"{hex}\"",
            format_coord(s.offset)
        );
        if alpha < 1.0 {
            let _ = write!(sb, " stop-opacity=\"{}\"", format_coord(alpha));
        }
        sb.push_str("/>");
    }
}

/// Go `pngDataURI`: the image as a `data:image/png` URL, with straight
/// alpha. `None` for an empty or malformed image.
fn png_data_uri(img: &Pixmap) -> Option<String> {
    let (w, h) = (img.width, img.height);
    if w == 0 || h == 0 || img.data.len() != w as usize * h as usize * 4 {
        return None;
    }
    let straight: std::borrow::Cow<[u8]> = match img.alpha {
        AlphaKind::Straight => img.data.as_slice().into(),
        AlphaKind::Premultiplied => img
            .data
            .chunks_exact(4)
            .flat_map(|p| unpremultiply([p[0], p[1], p[2], p[3]]))
            .collect::<Vec<u8>>()
            .into(),
    };
    let opaque = straight.chunks_exact(4).all(|p| p[3] == 255);
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, w, h);
        enc.set_depth(png::BitDepth::Eight);
        let rgb: Vec<u8>;
        let data: &[u8] = if opaque {
            enc.set_color(png::ColorType::Rgb);
            rgb = straight
                .chunks_exact(4)
                .flat_map(|p| [p[0], p[1], p[2]])
                .collect();
            &rgb
        } else {
            enc.set_color(png::ColorType::Rgba);
            &straight
        };
        let mut writer = enc.write_header().ok()?;
        writer.write_image_data(data).ok()?;
        writer.finish().ok()?;
    }
    let mut uri = String::from("data:image/png;base64,");
    base64::engine::general_purpose::STANDARD.encode_string(&out, &mut uri);
    Some(uri)
}

/// Go `color.NRGBAModel` of a premultiplied pixel (16-bit arithmetic). A
/// channel above the alpha (not valid) is clamped.
fn unpremultiply(p: [u8; 4]) -> [u8; 4] {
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

/// Go `alphaToImage`: the coverage in the alpha channel of a white image,
/// for a `<mask mask-type="alpha">`. `None` for a mask with no area.
fn alpha_to_pixmap(m: &AlphaMask) -> Option<Pixmap> {
    let (w, h) = (m.rect.width(), m.rect.height());
    if w == 0 || h == 0 {
        return None;
    }
    let data = (0..h as i32)
        .flat_map(|y| (0..w as i32).map(move |x| (x, y)))
        .flat_map(|(x, y)| {
            [
                255,
                255,
                255,
                m.alpha_at(m.rect.min_x + x, m.rect.min_y + y),
            ]
        })
        .collect();
    Some(Pixmap {
        width: w,
        height: h,
        alpha: AlphaKind::Straight,
        data,
    })
}

/// Go `escapeText`, with the characters that XML does not allow dropped
/// (rule xml-chars).
fn escape_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '&' => out.push_str("&amp;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            '\t'
            | '\n'
            | '\r'
            | '\u{20}'..='\u{D7FF}'
            | '\u{E000}'..='\u{FFFD}'
            | '\u{10000}'.. => {
                out.push(c);
            }
            _ => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coords() {
        assert_eq!(format_coord(0.0), "0");
        assert_eq!(format_coord(-0.00001), "0");
        assert_eq!(format_coord(1.5), "1.5");
        assert_eq!(format_coord(2.0), "2");
        assert_eq!(format_coord(0.03125), "0.0312");
        assert_eq!(format_coord(f64::NAN), "0");
        assert_eq!(format_coord(1e300), format!("{:.0}", 3.403e38));
    }

    #[test]
    fn unpremultiply_matches_go() {
        assert_eq!(unpremultiply([64, 32, 0, 128]), [127, 63, 0, 128]);
        assert_eq!(unpremultiply([1, 2, 3, 0]), [0, 0, 0, 0]);
        assert_eq!(unpremultiply([9, 8, 7, 255]), [9, 8, 7, 255]);
    }

    #[test]
    fn unbalanced_calls_close() {
        let mut d = SvgDevice::new(10, 10, None);
        d.restore();
        d.end_group(1.0, BlendMode::Normal, None, None);
        d.save();
        let mut p = Path::new();
        p.move_to(0.0, 0.0);
        p.line_to(5.0, 5.0);
        p.line_to(0.0, 5.0);
        p.close();
        d.push_clip(&p, FillRule::EvenOdd);
        d.begin_group();
        d.fill(&p, &FillPaint::default());
        let out = d.finish(&Options::default());
        assert!(out.contains("clip-rule=\"evenodd\""));
        assert_eq!(out.matches("<g").count(), out.matches("</g>").count());
    }

    fn tri() -> Path {
        let mut p = Path::new();
        p.move_to(0.0, 0.0);
        p.line_to(5.0, 5.0);
        p.line_to(0.0, 5.0);
        p.close();
        p
    }

    struct Face;
    impl omnidoc_render::GlyphFace for Face {
        fn outline(&self, _gid: u16) -> Option<Path> {
            Some(tri())
        }
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
    }

    /// A shader that paints only at pixel centres, with an optional
    /// description.
    struct Centres(Option<ShadingDesc>);
    impl Shader for Centres {
        fn color_at(&self, x: f64, y: f64) -> Option<Rgba8> {
            (x.fract() == 0.5 && y.fract() == 0.5).then_some(Rgba8::new(1, 2, 3, 255))
        }
        fn describe(&self) -> Option<ShadingDesc> {
            self.0.clone()
        }
    }

    fn logged() -> (Logf, Arc<std::sync::Mutex<Vec<String>>>) {
        let logs = Arc::new(std::sync::Mutex::new(Vec::new()));
        let l = logs.clone();
        (
            Some(Arc::new(move |m: &str| l.lock().unwrap().push(m.into()))),
            logs,
        )
    }

    #[test]
    fn finish_closes_an_open_group() {
        let mut d = SvgDevice::new(10, 10, None);
        d.begin_group();
        d.fill(&tri(), &FillPaint::default());
        assert!(d.finish(&Options::default()).contains("<path"));
    }

    #[test]
    fn glyphs_share_one_definition_and_trim_the_label() {
        let mut d = SvgDevice::new(10, 10, None);
        let (a, b) = (Face, Face);
        for face in [&a as &dyn omnidoc_render::GlyphFace, &b] {
            d.draw_glyph(&GlyphRef {
                face,
                gid: 7,
                chars: &[' ', 'a', '\u{1}', ' '],
                transform: Matrix::IDENTITY,
                advance: 1.0,
                color: Rgba8::new(0, 0, 0, 255),
                blend: BlendMode::ColorDodge,
            });
        }
        let out = d.finish(&Options::default());
        assert_eq!(out.matches("<path id=").count(), 1);
        assert_eq!(out.matches(" aria-label=\"a\"").count(), 2, "{out}");
        assert!(out.contains("mix-blend-mode:color-dodge"));
    }

    #[test]
    fn shading_in_an_empty_clip_paints_nothing() {
        let desc = ShadingDesc {
            kind: ShadingKind::Axial,
            coords: [0.0, 0.0, 10.0, 0.0, 0.0, 0.0],
            stops: vec![ShadingStop {
                offset: 0.0,
                color: Rgba8::new(255, 0, 0, 255),
            }],
            spread: SpreadMode::Pad,
        };
        let mut d = SvgDevice::new(10, 10, None);
        d.push_clip(&Path::new(), FillRule::NonZero);
        d.fill_shading(&Centres(Some(desc)), Matrix::IDENTITY, BlendMode::Normal);
        let out = d.finish(&Options::default());
        assert!(!out.contains("<rect") && !out.contains("<image"), "{out}");
    }

    #[test]
    fn sampled_shading() {
        // A focal radius has no SVG form: the shading is sampled, at the
        // pixel centres.
        let desc = ShadingDesc {
            kind: ShadingKind::Radial,
            coords: [5.0, 5.0, 1.0, 5.0, 5.0, 4.0],
            stops: vec![ShadingStop {
                offset: 0.0,
                color: Rgba8::new(255, 0, 0, 255),
            }],
            spread: SpreadMode::Pad,
        };
        let mut d = SvgDevice::new(4, 2, None);
        d.fill_shading(&Centres(Some(desc)), Matrix::IDENTITY, BlendMode::Normal);
        let out = d.finish(&Options::default());
        assert!(!out.contains("radialGradient"));
        assert!(out.contains("transform=\"matrix(4 0 0 2 0 0)\""), "{out}");
        // No point painted: no image.
        struct Never;
        impl Shader for Never {
            fn color_at(&self, _: f64, _: f64) -> Option<Rgba8> {
                None
            }
        }
        let mut d = SvgDevice::new(4, 2, None);
        d.fill_shading(&Never, Matrix::IDENTITY, BlendMode::Normal);
        assert!(!d.finish(&Options::default()).contains("<image"));
    }

    #[test]
    fn near_singular_shading_is_skipped() {
        let (logf, logs) = logged();
        let mut d = SvgDevice::new(4, 4, logf);
        d.fill_shading(&Centres(None), Matrix::scale(1e-7, 1e-7), BlendMode::Normal);
        assert!(!d.finish(&Options::default()).contains("<image"));
        assert_eq!(
            logs.lock().unwrap().as_slice(),
            ["svgwrite: shading has a singular transform; skipped"]
        );
    }

    #[test]
    fn stroke_attributes() {
        let mut s = String::new();
        write_stroke_attrs(
            &mut s,
            &StrokePaint {
                width: 0.0,
                dash_array: vec![0.0, 0.0],
                ..StrokePaint::default()
            },
        );
        assert_eq!(
            s,
            " fill=\"none\" stroke=\"#000000\" stroke-opacity=\"0\" stroke-width=\"0\""
        );
    }

    #[test]
    fn opaque_image_is_rgb() {
        let img = Pixmap {
            width: 1,
            height: 1,
            alpha: AlphaKind::Straight,
            data: vec![1, 2, 3, 255],
        };
        let uri = png_data_uri(&img).unwrap();
        let data = base64::engine::general_purpose::STANDARD
            .decode(&uri["data:image/png;base64,".len()..])
            .unwrap();
        // IHDR colour type, at byte 25: 2 is RGB.
        assert_eq!(data[25], 2);
    }

    #[test]
    fn mask_keeps_its_offset() {
        let mut m = AlphaMask::new(omnidoc_render::IRect {
            min_x: 5,
            min_y: 6,
            max_x: 7,
            max_y: 7,
        });
        m.data = vec![10, 20];
        let pix = alpha_to_pixmap(&m).unwrap();
        assert_eq!(pix.data, [255, 255, 255, 10, 255, 255, 255, 20]);
        let mut d = SvgDevice::new(10, 10, None);
        d.begin_group();
        d.fill(&tri(), &FillPaint::default());
        let m = Arc::new(m);
        d.end_group(1.0, BlendMode::Normal, None, Some(&m));
        let out = d.finish(&Options::default());
        assert!(
            out.contains("x=\"5\" y=\"6\" width=\"2\" height=\"1\">"),
            "{out}"
        );
        // An empty soft mask hides the group.
        let mut d = SvgDevice::new(10, 10, None);
        d.begin_group();
        d.fill(&tri(), &FillPaint::default());
        d.end_group(
            1.0,
            BlendMode::Normal,
            None,
            Some(&Arc::new(AlphaMask::empty())),
        );
        assert!(!d.finish(&Options::default()).contains("<path"));
    }

    #[test]
    fn empty_mask_hides_group() {
        let mut d = SvgDevice::new(10, 10, None);
        let mut p = Path::new();
        p.move_to(0.0, 0.0);
        p.line_to(5.0, 5.0);
        d.begin_group();
        d.fill(&p, &FillPaint::default());
        let empty = d.build_clip_mask(&[]);
        d.end_group(1.0, BlendMode::Normal, Some(&empty), None);
        assert!(!d.finish(&Options::default()).contains("<path"));
    }
}
