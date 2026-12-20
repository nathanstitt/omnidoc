//! The SVG backend: a [`Device`] that writes paint calls as SVG markup.
//!
//! Device space is SVG user space (origin top-left, y down), so coordinates
//! are written as they are. Paths, clips, groups and gradients stay vector.
//! Masks, offscreen content and a shading with no native SVG form are
//! rasterized by the raster backend and embedded as PNG images.
//!
//! Glyphs are written as outlines: one `<path>` in `<defs>` for each
//! distinct outline, and a `<use>` for each glyph, with an `aria-label` that
//! holds the source characters. The definitions are keyed on the outline,
//! not on the face: a PDF font is made again at each `Tf`, and the address
//! of a face can be reused by another face.
//!
//! Text in attributes and elements is escaped once for XML, and characters
//! that XML does not allow are dropped. A mask that covers no area hides its
//! group.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::sync::Arc;

use base64::Engine as _;
use omnidoc_raster::RasterDevice;
use omnidoc_render::{
    AlphaKind, AlphaMask, BlendMode, Device, FillPaint, FillRule, GlyphRef, GroupMask, IRect,
    LineCap, LineJoin, MaskPath, Matrix, Path, Pixmap, Rgba8, Segment, Shader, ShadingDesc,
    ShadingKind, ShadingStop, SpreadMode, StrokePaint,
};
use omnidoc_xml::escape::Escape;

/// The largest image that the writer samples (a shading with no native
/// form), as in the raster backend.
const MAX_PIXELS: u64 = 1 << 27;

/// The document-level settings of [`SvgDevice::finish`].
#[derive(Debug, Clone, Default)]
pub(crate) struct Options {
    /// Fills the page before the content. `None` leaves it transparent.
    pub background: Option<Rgba8>,
    /// The root `<title>`; none if `None`.
    pub title: Option<String>,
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

/// The intersection of two clip bounds. `None` is "not clipped"; an empty result is a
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

/// One open group: its content, the depth of the element stack when it
/// started, and how it composites.
struct GroupFrame {
    scratch: String,
    elem_base: usize,
    alpha: f64,
    blend: BlendMode,
    clip_mask: Option<GroupMask>,
    soft_mask: Option<GroupMask>,
}

/// A device that writes the markup of one page to its output as it comes.
///
/// The content of an open group is held until the group ends: a group with
/// no content writes nothing, and the ids of its mask definitions come
/// after those of its content. The
/// `<clipPath>`, `<mask>`, gradient and glyph definitions are written to the
/// output when they are made, before the content that refers to them (also
/// when that content is in a group that is still held). An id resolves from
/// anywhere in the document.
pub(crate) struct SvgDevice<'o> {
    out: std::io::BufWriter<&'o mut dyn std::io::Write>,
    /// The first error of the output; nothing more is written.
    err: Option<std::io::Error>,
    /// A `<defs>` element is open in the output.
    defs_open: bool,
    w: u32,
    h: u32,
    elems: Vec<Elem>,
    clip_rect: Option<ClipBounds>,
    groups: Vec<GroupFrame>,
    /// The id of each glyph outline, by its path data.
    glyph_ids: HashMap<String, String>,
    /// The id of each shared glyph outline of a face, by its address: a
    /// glyph drawn again is not written as path data again.
    outline_ids: HashMap<usize, (Arc<Path>, String)>,
    /// The glyph outlines written as path data (a work count).
    #[cfg(test)]
    glyph_paths: usize,
    empty_clip_defined: bool,
    next_id: u64,
    warned: HashSet<&'static str>,
}

impl<'o> SvgDevice<'o> {
    /// A device for a page of `w` by `h` user units that writes to `out`.
    /// The document start (the root element, the title and the background)
    /// is written now. What SVG cannot hold is a `tracing` warning, one
    /// time for each kind.
    pub(crate) fn new(out: &'o mut dyn std::io::Write, w: u32, h: u32, opts: &Options) -> Self {
        let mut d = Self {
            out: std::io::BufWriter::with_capacity(1 << 16, out),
            err: None,
            defs_open: false,
            w,
            h,
            elems: Vec::new(),
            clip_rect: None,
            groups: Vec::new(),
            glyph_ids: HashMap::new(),
            outline_ids: HashMap::new(),
            #[cfg(test)]
            glyph_paths: 0,
            empty_clip_defined: false,
            next_id: 0,
            warned: HashSet::new(),
        };
        let mut sb = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
        let _ = writeln!(
            sb,
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}\" height=\"{h}\" viewBox=\"0 0 {w} {h}\">"
        );
        if let Some(title) = &opts.title {
            let _ = writeln!(sb, "<title>{}</title>", escape_text(title));
        }
        if let Some(bg) = opts.background {
            let (hex, alpha) = color_attr(bg);
            if alpha > 0.0 {
                let _ = write!(sb, "<rect width=\"{w}\" height=\"{h}\" fill=\"{hex}\"");
                write_opacity(&mut sb, "fill-opacity", alpha);
                sb.push_str("/>\n");
            }
        }
        d.emit(sb.as_bytes());
        d
    }

    /// Closes the open elements, ends the document and flushes the output;
    /// the first error of the output.
    pub(crate) fn finish(mut self) -> std::io::Result<()> {
        while !self.groups.is_empty() {
            self.end_group();
        }
        while !self.elems.is_empty() {
            self.pop_elem();
        }
        self.close_defs();
        self.emit(b"</svg>\n");
        if self.err.is_none() {
            if let Err(e) = std::io::Write::flush(&mut self.out) {
                self.err = Some(e);
            }
        }
        self.err.map_or(Ok(()), Err)
    }

    fn emit(&mut self, data: &[u8]) {
        if self.err.is_some() {
            return;
        }
        if let Err(e) = std::io::Write::write_all(&mut self.out, data) {
            self.err = Some(e);
        }
    }

    fn close_defs(&mut self) {
        if self.defs_open {
            self.defs_open = false;
            self.emit(b"</defs>\n");
        }
    }

    /// Writes markup to the current output: the innermost open group, else
    /// the document.
    fn write(&mut self, s: &str) {
        if let Some(g) = self.groups.last_mut() {
            g.scratch.push_str(s);
            return;
        }
        self.close_defs();
        self.emit(s.as_bytes());
    }

    /// Writes a definition to the document, before each use of it. An
    /// element that is never rendered where it is (`<clipPath>`, `<mask>`,
    /// a gradient) needs no `<defs>`; another one (a glyph `<path>`) is put
    /// in a `<defs>` that the next content closes.
    fn write_def(&mut self, s: &str, in_defs: bool) {
        if in_defs && !self.defs_open {
            self.defs_open = true;
            self.emit(b"<defs>\n");
        }
        self.emit(s.as_bytes());
    }

    /// The id of the definition of a glyph outline, which is written at its
    /// first use. The outline is in em space; one definition serves each
    /// size and position, through the transform of the `<use>`.
    fn glyph_def(&mut self, outline: &Path) -> String {
        let mut data = String::new();
        append_path_data(&mut data, outline);
        #[cfg(test)]
        {
            self.glyph_paths += 1;
        }
        if let Some(id) = self.glyph_ids.get(&data) {
            return id.clone();
        }
        let id = self.id("g");
        self.write_def(&format!("<path id=\"{id}\" d=\"{data}\"/>\n"), true);
        self.glyph_ids.insert(data, id.clone());
        id
    }

    fn warn_once(&mut self, key: &'static str, msg: impl FnOnce() -> String) {
        if self.warned.insert(key) {
            tracing::warn!("{}", msg());
        }
    }

    fn id(&mut self, prefix: &str) -> String {
        self.next_id += 1;
        format!("{prefix}{}", self.next_id)
    }

    fn open_elem(&mut self, tag: &'static str, attrs: &str, from_save: bool) {
        self.write(&format!("<{tag}{attrs}>\n"));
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
            self.write(&format!("</{tag}>\n"));
        }
        self.clip_rect = e.clip;
        e.from_save
    }

    fn ensure_empty_clip(&mut self) {
        if self.empty_clip_defined {
            return;
        }
        self.empty_clip_defined = true;
        self.write_def(
            "<clipPath id=\"empty-clip\"><path d=\"\"/></clipPath>\n",
            false,
        );
    }

    /// The mask as a `<mask>` definition, and its id. The mask is cut to
    /// `rect`, the part of it that covers something (see [`coverage`]).
    fn mask_def(&mut self, m: Option<&GroupMask>, rect: Option<IRect>) -> Option<String> {
        let img = alpha_to_pixmap(m?, rect?)?;
        let Some(href) = png_data_uri(&img) else {
            self.warn_once("mask", || {
                "svgwrite: mask could not be encoded; group painted unmasked".into()
            });
            return None;
        };
        let r = rect?;
        let (x, y, w, h) = (r.min_x, r.min_y, r.width(), r.height());
        let id = self.id("mask");
        self.write_def(&format!(
            "<mask id=\"{id}\" mask-type=\"alpha\" maskUnits=\"userSpaceOnUse\" x=\"{x}\" y=\"{y}\" width=\"{w}\" height=\"{h}\"><image x=\"{x}\" y=\"{y}\" width=\"{w}\" height=\"{h}\" preserveAspectRatio=\"none\" href=\"{href}\"/></mask>\n"
        ), false);
        Some(id)
    }

    /// Fills the clip with a native SVG gradient; false if the geometry has no native form.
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
        self.write_def(&def, false);

        let mut s = format!(
            "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" fill=\"url(#{id})\"",
            format_coord(b.min_x),
            format_coord(b.min_y),
            format_coord(b.max_x - b.min_x),
            format_coord(b.max_y - b.min_y)
        );
        write_blend(&mut s, blend);
        s.push_str("/>\n");
        self.write(&s);
        true
    }

    /// Samples the shader over the clip bounds and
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

impl Device for SvgDevice<'_> {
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
        self.write(&s);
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
        self.write(&s);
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
        self.write(&s);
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
        let Some(outline) = g.face.outline_shared(g.gid) else {
            return;
        };
        if outline.is_empty() {
            return;
        }
        let key = Arc::as_ptr(&outline) as usize;
        let id = match self.outline_ids.get(&key) {
            Some((_, id)) => id.clone(),
            None => {
                let id = self.glyph_def(&outline);
                // Only an outline that the face keeps comes again with the
                // same address. The map holds the `Arc`, so that no other
                // outline gets the address while the device lives.
                if Arc::strong_count(&outline) > 1 {
                    self.outline_ids.insert(key, (outline, id.clone()));
                }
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
        self.write(&s);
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
        self.write_def(&def, false);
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

    fn begin_group(
        &mut self,
        alpha: f64,
        blend: BlendMode,
        clip_mask: Option<&GroupMask>,
        soft_mask: Option<&GroupMask>,
    ) {
        self.groups.push(GroupFrame {
            scratch: String::new(),
            elem_base: self.elems.len(),
            alpha,
            blend,
            clip_mask: clip_mask.cloned(),
            soft_mask: soft_mask.cloned(),
        });
    }

    fn end_group(&mut self) {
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
        let (alpha, blend) = (frame.alpha, frame.blend);
        let (clip_mask, soft_mask) = (frame.clip_mask.as_ref(), frame.soft_mask.as_ref());
        let body = frame.scratch;
        if body.is_empty() {
            return;
        }
        // A mask that covers no area hides the group (rule svg-empty-mask).
        let (clip_rect, soft_rect) = (clip_mask.map(coverage), soft_mask.map(coverage));
        if matches!(clip_rect, Some(None)) || matches!(soft_rect, Some(None)) {
            return;
        }
        let mut attrs = String::new();
        write_opacity(&mut attrs, "opacity", alpha);
        write_blend(&mut attrs, blend);
        // The two masks are two nested elements: one element has only one
        // mask attribute.
        if let Some(id) = self.mask_def(clip_mask, clip_rect.flatten()) {
            let _ = write!(attrs, " mask=\"url(#{id})\"");
        }
        let soft = self.mask_def(soft_mask, soft_rect.flatten());
        if let Some(id) = &soft {
            self.write(&format!("<g mask=\"url(#{id})\">\n"));
        }
        self.write(&format!("<g{attrs}>\n"));
        self.write(&body);
        self.write("</g>\n");
        if soft.is_some() {
            self.write("</g>\n");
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

/// The inverse of `m`; `None` if the determinant is near 0.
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

/// A coordinate as text: at most 4 decimals, no trailing zeros. A value that is
/// not finite is 0, and a large value is clamped, so a viewer does not drop
/// the element.
pub(crate) fn format_coord(f: f64) -> String {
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

/// Appends the path data of `p`: `M`, `L`, `C` and `Z`, separated by spaces.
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

/// A colour as attribute values: the RGB as hex, and the alpha in `[0,1]`.
fn color_attr(c: Rgba8) -> (String, f64) {
    (
        format!("#{:02x}{:02x}{:02x}", c.r, c.g, c.b),
        f64::from(c.a) / 255.0,
    )
}

/// Writes an opacity attribute, only when the value is less than 1.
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

/// Writes the stroke attributes. The values are in device space, as the path.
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

/// Writes the dash attributes: no dash for an empty list, a negative dash or a sum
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

/// The image as a `data:image/png` URL, with straight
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
    let samples = crate::png_samples::samples(w, h, &straight);
    let out = crate::png_samples::encode_png(&samples).ok()?;
    let mut uri = String::from("data:image/png;base64,");
    base64::engine::general_purpose::STANDARD.encode_string(&out, &mut uri);
    Some(uri)
}

/// A premultiplied pixel with straight alpha, computed with 16-bit
/// channel values. A channel above the alpha (not valid) is clamped.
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

/// The zero pixels that [`coverage`] keeps around the covered pixels, so
/// that a renderer that filters the mask image at another scale reads the
/// same values at the edge of the covered part as in the whole mask.
const MASK_PAD: i32 = 2;

/// The part of a mask that the `<mask>` holds: the bounds of the pixels
/// that cover something, [`MASK_PAD`] wider on each side, inside the mask
/// rectangle. Outside the `<mask>` region a mask hides, as a zero pixel
/// does, so the cut does not change what shows. `None` if no pixel covers
/// anything.
fn coverage(m: &GroupMask) -> Option<IRect> {
    let w = m.rect.width() as usize;
    if w == 0 {
        return None;
    }
    let mut b: Option<IRect> = None;
    for (y, row) in m.data.chunks_exact(w).enumerate() {
        let Some(first) = row.iter().position(|&a| a != 0) else {
            continue;
        };
        let last = row.iter().rposition(|&a| a != 0).unwrap_or(first);
        let (y, x0, x1) = (y as i32, first as i32, last as i32 + 1);
        b = Some(match b {
            None => IRect {
                min_x: x0,
                min_y: y,
                max_x: x1,
                max_y: y + 1,
            },
            Some(r) => IRect {
                min_x: r.min_x.min(x0),
                min_y: r.min_y,
                max_x: r.max_x.max(x1),
                max_y: y + 1,
            },
        });
    }
    let b = b?;
    let r = m.rect;
    Some(IRect {
        min_x: (r.min_x + b.min_x - MASK_PAD).max(r.min_x),
        min_y: (r.min_y + b.min_y - MASK_PAD).max(r.min_y),
        max_x: (r.min_x + b.max_x + MASK_PAD).min(r.max_x),
        max_y: (r.min_y + b.max_y + MASK_PAD).min(r.max_y),
    })
}

/// The coverage of the mask in `rect` (device pixels) in the alpha channel
/// of a white image, for a `<mask mask-type="alpha">`. `None` for a
/// rectangle with no area.
fn alpha_to_pixmap(m: &AlphaMask, rect: IRect) -> Option<Pixmap> {
    let (w, h) = (rect.width(), rect.height());
    if w == 0 || h == 0 {
        return None;
    }
    let data = (0..h as i32)
        .flat_map(|y| (0..w as i32).map(move |x| (x, y)))
        .flat_map(|(x, y)| [255, 255, 255, m.alpha_at(rect.min_x + x, rect.min_y + y)])
        .collect();
    Some(Pixmap {
        width: w,
        height: h,
        alpha: AlphaKind::Straight,
        data,
    })
}

/// `s` escaped for XML text and attributes, with the characters that XML
/// does not allow dropped (rule xml-chars).
fn escape_text(s: &str) -> String {
    Escape::XML_QUOTES.escape(s)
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

    /// The document that `paint` writes on a device of `w` by `h`.
    fn svg(w: u32, h: u32, paint: impl FnOnce(&mut SvgDevice<'_>)) -> String {
        let mut out = Vec::new();
        let mut d = SvgDevice::new(&mut out, w, h, &Options::default());
        paint(&mut d);
        d.finish().unwrap();
        String::from_utf8(out).unwrap()
    }

    #[test]
    fn unbalanced_calls_close() {
        let out = svg(10, 10, |d| {
            d.restore();
            d.end_group();
            d.save();
            d.push_clip(&tri(), FillRule::EvenOdd);
            d.begin_group(1.0, BlendMode::Normal, None, None);
            d.fill(&tri(), &FillPaint::default());
        });
        assert!(out.contains("clip-rule=\"evenodd\""));
        assert_eq!(out.matches("<g").count(), out.matches("</g>").count());
        assert_eq!(
            out.matches("<defs>").count(),
            out.matches("</defs>").count()
        );
    }

    #[test]
    fn definitions_come_before_their_use_and_the_header_first() {
        let mut out = Vec::new();
        let opts = Options {
            background: Some(Rgba8::new(255, 255, 255, 255)),
            title: Some("t".into()),
        };
        let mut d = SvgDevice::new(&mut out, 10, 10, &opts);
        d.push_clip(&tri(), FillRule::NonZero);
        d.begin_group(0.5, BlendMode::Normal, None, None);
        d.push_clip(&tri(), FillRule::NonZero);
        d.fill(&tri(), &FillPaint::default());
        d.end_group();
        d.finish().unwrap();
        let out = String::from_utf8(out).unwrap();
        let at = |s: &str| out.find(s).unwrap_or_else(|| panic!("{s} in {out}"));
        assert!(at("<title>t</title>") < at("<rect width=\"10\""));
        assert!(at("<rect width=\"10\"") < at("<clipPath"));
        // A clip path is never rendered where it is: no `<defs>`.
        assert!(!out.contains("<defs>"), "{out}");
        assert!(at("id=\"clip1\"") < at("url(#clip1)"));
        assert!(at("id=\"clip2\"") < at("url(#clip2)"));
        assert!(at("<g opacity=\"0.5\">") < at("url(#clip2)"));
        assert!(out.ends_with("</svg>\n"));
    }

    #[test]
    fn output_error_is_the_result() {
        struct Full;
        impl std::io::Write for Full {
            fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
                Err(std::io::Error::other("full"))
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let mut out = Full;
        let d = SvgDevice::new(&mut out, 10, 10, &Options::default());
        assert!(d.finish().is_err());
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

    #[test]
    fn finish_closes_an_open_group() {
        let out = svg(10, 10, |d| {
            d.begin_group(1.0, BlendMode::Normal, None, None);
            d.fill(&tri(), &FillPaint::default());
        });
        assert!(out.contains("<path"));
    }

    #[test]
    fn glyphs_share_one_definition_and_trim_the_label() {
        let out = svg(10, 10, |d| {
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
        });
        assert_eq!(out.matches("<path id=").count(), 1);
        assert_eq!(out.matches(" aria-label=\"a\"").count(), 2, "{out}");
        assert!(out.contains("mix-blend-mode:color-dodge"));
    }

    /// A face that keeps one outline for each glyph, as the font faces do.
    struct SharedFace([Arc<Path>; 2]);
    impl omnidoc_render::GlyphFace for SharedFace {
        fn outline(&self, gid: u16) -> Option<Path> {
            self.outline_shared(gid).map(|p| (*p).clone())
        }
        fn outline_shared(&self, gid: u16) -> Option<Arc<Path>> {
            self.0.get(usize::from(gid)).cloned()
        }
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
    }

    // A fuzz input (convert_write: 28 KB of binary as Markdown, to SVG)
    // drew 16 724 glyphs with 585 outlines. Each glyph was written as path
    // data again to find its definition: 86% of 10.5 s in the fuzz build.
    #[test]
    fn a_glyph_drawn_again_is_not_written_as_path_data_again() {
        let mut square = Path::new();
        square.move_to(0.0, 0.0);
        square.line_to(1.0, 0.0);
        square.line_to(1.0, 1.0);
        square.close();
        let face = SharedFace([Arc::new(tri()), Arc::new(square)]);
        let mut out = Vec::new();
        let mut d = SvgDevice::new(&mut out, 10, 10, &Options::default());
        for i in 0..1000u16 {
            d.draw_glyph(&GlyphRef {
                face: &face,
                gid: i % 2,
                chars: &['a'],
                transform: Matrix::IDENTITY,
                advance: 1.0,
                color: Rgba8::new(0, 0, 0, 255),
                blend: BlendMode::Normal,
            });
        }
        let paths = d.glyph_paths;
        d.finish().unwrap();
        let out = String::from_utf8(out).unwrap();
        assert_eq!(paths, 2);
        assert_eq!(out.matches("<path id=").count(), 2);
        assert_eq!(out.matches("<use href=\"#g1\"").count(), 500);
        assert_eq!(out.matches("<use href=\"#g2\"").count(), 500);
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
        let out = svg(10, 10, |d| {
            d.push_clip(&Path::new(), FillRule::NonZero);
            d.fill_shading(&Centres(Some(desc)), Matrix::IDENTITY, BlendMode::Normal);
        });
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
        let out = svg(4, 2, |d| {
            d.fill_shading(&Centres(Some(desc)), Matrix::IDENTITY, BlendMode::Normal)
        });
        assert!(!out.contains("radialGradient"));
        assert!(out.contains("transform=\"matrix(4 0 0 2 0 0)\""), "{out}");
        // No point painted: no image.
        struct Never;
        impl Shader for Never {
            fn color_at(&self, _: f64, _: f64) -> Option<Rgba8> {
                None
            }
        }
        let out = svg(4, 2, |d| {
            d.fill_shading(&Never, Matrix::IDENTITY, BlendMode::Normal)
        });
        assert!(!out.contains("<image"));
    }

    #[test]
    fn near_singular_shading_is_skipped() {
        let mut out = String::new();
        let logs = omnidoc_testlog::lines(|| {
            out = svg(4, 4, |d| {
                d.fill_shading(&Centres(None), Matrix::scale(1e-7, 1e-7), BlendMode::Normal)
            })
        });
        assert!(!out.contains("<image"));
        assert_eq!(
            logs,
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
    fn black_and_white_image_is_one_bit_gray() {
        // A scan as 8-bit RGB took 24 times the data, and made the SVG of a
        // scanned PDF page slow.
        let img = Pixmap {
            width: 3,
            height: 1,
            alpha: AlphaKind::Straight,
            data: vec![0, 0, 0, 255, 255, 255, 255, 255, 0, 0, 0, 255],
        };
        let uri = png_data_uri(&img).unwrap();
        let data = base64::engine::general_purpose::STANDARD
            .decode(&uri["data:image/png;base64,".len()..])
            .unwrap();
        // IHDR bit depth and colour type, at bytes 24 and 25: 1-bit gray.
        assert_eq!((data[24], data[25]), (1, 0));
        let pix = omnidoc_layout_css::decode_image_bytes(&data, "image/png")
            .unwrap()
            .data;
        assert_eq!(pix, img.data);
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
        let pix = alpha_to_pixmap(&m, m.rect).unwrap();
        assert_eq!(pix.data, [255, 255, 255, 10, 255, 255, 255, 20]);
        let m = Arc::new(m);
        let out = svg(10, 10, |d| {
            d.begin_group(1.0, BlendMode::Normal, None, Some(&m));
            d.fill(&tri(), &FillPaint::default());
            d.end_group();
        });
        assert!(
            out.contains("x=\"5\" y=\"6\" width=\"2\" height=\"1\">"),
            "{out}"
        );
        // An empty soft mask hides the group.
        let out = svg(10, 10, |d| {
            d.begin_group(
                1.0,
                BlendMode::Normal,
                None,
                Some(&Arc::new(AlphaMask::empty())),
            );
            d.fill(&tri(), &FillPaint::default());
            d.end_group();
        });
        assert!(!out.contains("<path"));
    }

    #[test]
    fn mask_is_cut_to_its_coverage() {
        let rect = |min_x, min_y, max_x, max_y| omnidoc_render::IRect {
            min_x,
            min_y,
            max_x,
            max_y,
        };
        let mut m = AlphaMask::new(rect(0, 0, 100, 50));
        m.data[20 * 100 + 30] = 255;
        m.data[22 * 100 + 40] = 9;
        let m = Arc::new(m);
        let r = MASK_PAD;
        assert_eq!(coverage(&m), Some(rect(30 - r, 20 - r, 41 + r, 23 + r)));
        // The pad stays inside the mask.
        let mut edge = AlphaMask::new(rect(10, 10, 20, 20));
        edge.data[0] = 1;
        assert_eq!(
            coverage(&Arc::new(edge)),
            Some(rect(10, 10, 11 + r, 11 + r))
        );
        let out = svg(100, 50, |d| {
            d.begin_group(1.0, BlendMode::Normal, Some(&m), None);
            d.fill(&tri(), &FillPaint::default());
            d.end_group();
        });
        let (w, h) = (11 + 2 * r, 3 + 2 * r);
        let want = format!(
            "x=\"{}\" y=\"{}\" width=\"{w}\" height=\"{h}\"><image",
            30 - r,
            20 - r
        );
        assert!(out.contains(&want), "{out}");
    }

    #[test]
    fn empty_mask_hides_group() {
        let mut p = Path::new();
        p.move_to(0.0, 0.0);
        p.line_to(5.0, 5.0);
        let out = svg(10, 10, |d| {
            let empty = d.build_clip_mask(&[]);
            d.begin_group(1.0, BlendMode::Normal, Some(&empty), None);
            d.fill(&p, &FillPaint::default());
            d.end_group();
        });
        assert!(!out.contains("<path"));
        // A mask with an area and no coverage hides the group too.
        let zero = Arc::new(AlphaMask::new(omnidoc_render::IRect {
            min_x: 0,
            min_y: 0,
            max_x: 10,
            max_y: 10,
        }));
        let out = svg(10, 10, |d| {
            d.begin_group(1.0, BlendMode::Normal, None, Some(&zero));
            d.fill(&tri(), &FillPaint::default());
            d.end_group();
        });
        assert!(!out.contains("<path") && !out.contains("<mask"), "{out}");
    }
}
