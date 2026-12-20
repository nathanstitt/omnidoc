//! Paints the items of a laid out page on a [`Device`].
//!
//! Coordinates of the items are in points, y down; `mat` maps them to
//! device pixels.

mod background;
mod colrgradient;
mod cssfilter;
mod shadow;

use omnidoc_layout::{
    BorderItem, BorderStyle, CornerRadii, EdgeSide, GlyphItem, ImageItem, Item, ObjectFit, Page,
    RuleItem, VectorItem,
};
use std::sync::Arc;

use omnidoc_font::Face;
use omnidoc_render::{
    BlendMode, Device, FillPaint, FillRule, GlyphImage, GlyphImageKey, GlyphRef, Matrix, Path,
    Rgba8,
};

/// The limit of CSS filters in filters. A filter below it is not applied.
const MAX_FILTER_NESTING_DEPTH: usize = 4;

const EPSILON: f64 = 1e-6;

/// The state of one paint: what was logged.
pub(crate) struct Painter {
    warned_region: bool,
    warned_nesting: bool,
}

impl Painter {
    fn log_filter_region_once(&mut self, reason: &str) {
        if !std::mem::replace(&mut self.warned_region, true) {
            tracing::warn!("paint: CSS filter surface unavailable ({reason}); the element was painted unfiltered");
        }
    }

    fn log_filter_nesting_once(&mut self) {
        if !std::mem::replace(&mut self.warned_nesting, true) {
            tracing::warn!(
                "paint: CSS filter nesting exceeded {MAX_FILTER_NESTING_DEPTH} levels; the element was painted unfiltered"
            );
        }
    }
}

/// Paints the items of a page. A degradation is logged one time.
pub fn paint_page(dev: &mut dyn Device, page: &Page, mat: Matrix) {
    let mut painter = Painter {
        warned_region: false,
        warned_nesting: false,
    };
    painter.paint_items(dev, &page.items, mat, 0);
}

/// The index of the pop of the push at `push`; the length of the list if
/// there is none.
fn matching_pop(
    items: &[Item],
    push: usize,
    is_push: fn(&Item) -> bool,
    is_pop: fn(&Item) -> bool,
) -> usize {
    let mut depth = 0usize;
    for (j, item) in items.iter().enumerate().skip(push) {
        if is_push(item) {
            depth += 1;
        } else if is_pop(item) {
            depth -= 1;
            if depth == 0 {
                return j;
            }
        }
    }
    items.len()
}

impl Painter {
    pub(crate) fn paint_items(
        &mut self,
        dev: &mut dyn Device,
        items: &[Item],
        mat: Matrix,
        depth: usize,
    ) {
        let mut i = 0;
        while i < items.len() {
            match &items[i] {
                // A transform applies to the items up to its pop; so does
                // a filter, on a surface of its own.
                Item::TransformPush(m) => {
                    let end = matching_pop(
                        items,
                        i,
                        |it| matches!(it, Item::TransformPush(_)),
                        |it| matches!(it, Item::TransformPop),
                    );
                    self.paint_items(dev, &items[i + 1..end], m.then(mat), depth);
                    i = end;
                }
                Item::FilterPush(filter) => {
                    let end = matching_pop(
                        items,
                        i,
                        |it| matches!(it, Item::FilterPush(_)),
                        |it| matches!(it, Item::FilterPop),
                    );
                    self.paint_filter_bracket(dev, filter, &items[i + 1..end], mat, depth);
                    i = end;
                }
                // An empty clip shows nothing up to its pop (an empty
                // `clip: rect()`, or an `overflow: hidden` box of no size).
                Item::ClipPush(r) if r.w_pt <= 0.0 || r.h_pt <= 0.0 => {
                    i = matching_pop(
                        items,
                        i,
                        |it| matches!(it, Item::ClipPush(_)),
                        |it| matches!(it, Item::ClipPop),
                    );
                }
                item => paint_item(dev, item, mat),
            }
            i += 1;
        }
    }
}

fn paint_item(dev: &mut dyn Device, item: &Item, mat: Matrix) {
    match item {
        Item::Glyph(g) => paint_glyph(dev, g, mat),
        Item::Rule(r) | Item::Background(r) => paint_rule(dev, r, mat),
        Item::Border(b) => paint_border(dev, b, mat),
        Item::Image(i) => paint_image(dev, i, mat),
        Item::BackgroundImage(bg) => background::paint_background_image(dev, bg, mat),
        Item::ClipPush(r) => {
            dev.save();
            clip_rounded_rect(dev, mat, r.x_pt, r.y_pt, r.w_pt, r.h_pt, r.radii);
        }
        Item::ClipPop => dev.restore(),
        Item::Vector(v) => paint_vector(dev, v, mat),
        Item::Shadow(s) => shadow::paint_shadow(dev, s, mat),
        // The caller of paint_item handles these.
        Item::TransformPush(_) | Item::TransformPop | Item::FilterPush(_) | Item::FilterPop => {}
    }
}

fn paint_glyph(dev: &mut dyn Device, g: &GlyphItem, mat: Matrix) {
    let mut m = Matrix::scale(g.size_pt, -g.size_pt);
    if g.rotate != 0.0 {
        m = m.then(Matrix::rotate(g.rotate));
    }
    let m = m.then(Matrix::translate(g.x_pt, g.y_pt)).then(mat);
    let colour = paint_color_glyph(dev, g, m) || paint_color_bitmap_glyph(dev, g, mat);
    if let Some(face) = &g.face {
        let glyph = GlyphRef {
            face: &**face,
            gid: g.gid,
            chars: g.runes.as_slice(),
            transform: m,
            advance: 0.0,
            color: g.color,
            blend: BlendMode::Normal,
        };
        // A colour glyph is layers or an image, which are not text: it is
        // also given as text that is not seen, so that it extracts.
        if colour {
            dev.draw_hidden_glyph(&glyph);
        } else {
            dev.draw_glyph(&glyph);
        }
        return;
    }
    if colour {
        return;
    }
    if let Some(outline) = g.outline.as_ref().filter(|o| !o.is_empty()) {
        dev.fill_glyph(&outline.transform(m), g.color, BlendMode::Normal);
    }
}

/// Paints the colour layers of a glyph (COLR). False if the glyph has
/// none; the caller paints the outline.
fn paint_color_glyph(dev: &mut dyn Device, g: &GlyphItem, m: Matrix) -> bool {
    let Some(face) = g.face.as_ref().filter(|f| f.has_color_glyphs()) else {
        return false;
    };
    let Some(layers) = face.color_layers(g.gid).filter(|l| !l.is_empty()) else {
        return false;
    };
    let upem = face.units_per_em();
    if upem <= 0.0 {
        return false;
    }
    let mut painted = false;
    for layer in &layers {
        let Some(outline) = face.outline(u32::from(layer.gid)).filter(|o| !o.is_empty()) else {
            continue;
        };
        let color = if layer.foreground {
            g.color
        } else {
            layer.color
        };
        if color.a == 0 && layer.gradient.is_none() {
            continue;
        }
        let layer_matrix = if layer.is_identity() {
            m
        } else {
            let [xx, yx, xy, yy, dx, dy] = layer.transform();
            Matrix {
                a: xx,
                b: yx,
                c: xy,
                d: yy,
                e: dx / upem,
                f: dy / upem,
            }
            .then(m)
        };
        let path = outline.transform(layer_matrix);
        match &layer.gradient {
            Some(gradient) => {
                if let Some(shader) = colrgradient::ColorGradientShader::new(gradient, upem) {
                    dev.save();
                    dev.push_clip(&path, FillRule::NonZero);
                    dev.fill_shading(&shader, layer_matrix, BlendMode::Normal);
                    dev.restore();
                }
            }
            None => dev.fill_glyph(&path, color, BlendMode::Normal),
        }
        painted = true;
    }
    painted
}

/// Paints the colour bitmap of a glyph (sbix, CBDT). False if the glyph
/// has none.
fn paint_color_bitmap_glyph(dev: &mut dyn Device, g: &GlyphItem, mat: Matrix) -> bool {
    let Some(face) = g.face.as_ref().filter(|f| f.has_color_bitmaps()) else {
        return false;
    };
    // The image depends only on the face, the glyph and the size, so a
    // device can keep it: a line of one emoji decodes its PNG one time.
    let key = GlyphImageKey {
        face: Arc::as_ptr(face) as usize,
        gid: g.gid,
        size_bits: g.size_pt.to_bits(),
    };
    // The image turns with its glyph about the pen (vertical writing).
    let mut place = Matrix::translate(g.x_pt, g.y_pt).then(mat);
    if g.rotate != 0.0 {
        place = Matrix::rotate(g.rotate).then(place);
    }
    dev.draw_glyph_image(key, place, &mut || glyph_image(face, g.gid, g.size_pt))
}

/// The colour bitmap of a glyph, and its place relative to the pen.
fn glyph_image(face: &Face, gid: u16, size_pt: f64) -> Option<GlyphImage> {
    let bm = face
        .color_bitmap_for(gid, size_pt)
        .filter(|bm| bm.ppem > 0.0)?;
    let (iw, ih) = (f64::from(bm.img.width), f64::from(bm.img.height));
    if iw <= 0.0 || ih <= 0.0 {
        return None;
    }
    let scale = size_pt / bm.ppem;
    // With no bearing in the font the image stands on the descender.
    let bearing = if bm.has_bearing {
        bm.bearing_y
    } else {
        let descent = face.metrics().1;
        ih - if descent > 0.0 {
            descent * bm.ppem
        } else {
            0.0
        }
    };
    // Image space is y up (the top row at v = 1) and the page is y down,
    // so v = 1 goes to the top edge, as for an image item.
    let local = Matrix::scale(iw * scale, -ih * scale).then(Matrix::translate(
        bm.origin_x * scale,
        (ih - bearing) * scale,
    ));
    Some(GlyphImage { img: bm.img, local })
}

fn fill(color: Rgba8, rule: FillRule) -> FillPaint {
    FillPaint {
        color,
        rule,
        blend: BlendMode::Normal,
    }
}

/// The rectangle (x0, y0)–(x1, y1) as a closed path in device space.
pub(crate) fn append_rect(p: &mut Path, mat: Matrix, x0: f64, y0: f64, x1: f64, y1: f64) {
    let mut corners = [(x0, y0), (x1, y0), (x1, y1), (x0, y1)]
        .into_iter()
        .map(|(x, y)| mat.apply(x, y));
    let (x, y) = corners.next().expect("four corners");
    p.move_to(x, y);
    corners.for_each(|(x, y)| p.line_to(x, y));
    p.close();
}

pub(crate) fn fill_rect(
    dev: &mut dyn Device,
    mat: Matrix,
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
    color: Rgba8,
) {
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    let mut p = Path::new();
    append_rect(&mut p, mat, x0, y0, x1, y1);
    dev.fill(&p, &fill(color, FillRule::NonZero));
}

pub(crate) fn clip_rect(dev: &mut dyn Device, mat: Matrix, x0: f64, y0: f64, x1: f64, y1: f64) {
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    let mut p = Path::new();
    append_rect(&mut p, mat, x0, y0, x1, y1);
    dev.push_clip(&p, FillRule::NonZero);
}

fn rounded_rect_path(mat: Matrix, x: f64, y: f64, w: f64, h: f64, r: CornerRadii) -> Option<Path> {
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let mut p = Path::new();
    omnidoc_layout::append_rounded_rect(&mut p, x, y, w, h, r, |x, y| mat.apply(x, y));
    (!p.is_empty()).then_some(p)
}

pub(crate) fn clip_rounded_rect(
    dev: &mut dyn Device,
    mat: Matrix,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    r: CornerRadii,
) {
    if r.is_zero() {
        clip_rect(dev, mat, x, y, x + w, y + h);
    } else if let Some(p) = rounded_rect_path(mat, x, y, w, h, r) {
        dev.push_clip(&p, FillRule::NonZero);
    }
}

fn paint_rule(dev: &mut dyn Device, r: &RuleItem, mat: Matrix) {
    if r.radii.is_zero() {
        fill_rect(
            dev,
            mat,
            r.x_pt,
            r.y_pt,
            r.x_pt + r.w_pt,
            r.y_pt + r.h_pt,
            r.color,
        );
    } else if let Some(p) = rounded_rect_path(mat, r.x_pt, r.y_pt, r.w_pt, r.h_pt, r.radii) {
        dev.fill(&p, &fill(r.color, FillRule::NonZero));
    }
}

/// The colour of a side of a 3D border: the top and left sides of an
/// outset border are light, its other sides are dark (half the colour).
fn edge_3d_color(c: Rgba8, side: EdgeSide, light: bool) -> Rgba8 {
    let light = light != matches!(side, EdgeSide::Bottom | EdgeSide::Right);
    if light {
        c
    } else {
        Rgba8 {
            r: c.r / 2,
            g: c.g / 2,
            b: c.b / 2,
            a: c.a,
        }
    }
}

fn paint_border(dev: &mut dyn Device, b: &BorderItem, mat: Matrix) {
    if b.style == BorderStyle::None || b.w_pt <= 0.0 || b.h_pt <= 0.0 {
        return;
    }
    if let Some(ring) = &b.ring {
        // A border with rounded corners: the area between two rounded
        // rectangles.
        let Some(mut outer) = rounded_rect_path(mat, b.x_pt, b.y_pt, b.w_pt, b.h_pt, ring.outer)
        else {
            return;
        };
        let (iw, ih) = (
            b.w_pt - ring.left - ring.right,
            b.h_pt - ring.top - ring.bottom,
        );
        if let Some(inner) = rounded_rect_path(
            mat,
            b.x_pt + ring.left,
            b.y_pt + ring.top,
            iw,
            ih,
            ring.inner,
        ) {
            outer.segments.extend(inner.segments);
        }
        dev.fill(&outer, &fill(b.color, FillRule::EvenOdd));
        return;
    }
    let (x0, y0, x1, y1) = (b.x_pt, b.y_pt, b.x_pt + b.w_pt, b.y_pt + b.h_pt);
    let horizontal = matches!(b.side, EdgeSide::Top | EdgeSide::Bottom);
    let mut rect = |x0: f64, y0: f64, x1: f64, y1: f64, color: Rgba8| {
        fill_rect(dev, mat, x0, y0, x1, y1, color)
    };
    match b.style {
        BorderStyle::None => {}
        BorderStyle::Solid => rect(x0, y0, x1, y1, b.color),
        BorderStyle::Double => {
            // Two lines, each a third of the width.
            if horizontal {
                let t = b.h_pt / 3.0;
                rect(x0, y0, x1, y0 + t, b.color);
                rect(x0, y1 - t, x1, y1, b.color);
            } else {
                let t = b.w_pt / 3.0;
                rect(x0, y0, x0 + t, y1, b.color);
                rect(x1 - t, y0, x1, y1, b.color);
            }
        }
        BorderStyle::Dashed | BorderStyle::Dotted => {
            let thick = if horizontal { b.h_pt } else { b.w_pt };
            let dash = if b.style == BorderStyle::Dotted {
                thick
            } else {
                3.0 * thick
            };
            let step = 2.0 * dash;
            if step <= 0.0 {
                return;
            }
            let (mut at, end) = if horizontal { (x0, x1) } else { (y0, y1) };
            while at < end {
                let dash_end = (at + dash).min(end);
                if horizontal {
                    rect(at, y0, dash_end, y1, b.color);
                } else {
                    rect(x0, at, x1, dash_end, b.color);
                }
                at += step;
            }
        }
        BorderStyle::Outset | BorderStyle::Inset => {
            rect(
                x0,
                y0,
                x1,
                y1,
                edge_3d_color(b.color, b.side, b.style == BorderStyle::Outset),
            );
        }
        BorderStyle::Ridge | BorderStyle::Groove => {
            let outer_light = b.style == BorderStyle::Ridge;
            let (outer, inner) = (
                edge_3d_color(b.color, b.side, outer_light),
                edge_3d_color(b.color, b.side, !outer_light),
            );
            if horizontal {
                let mid = (y0 + y1) / 2.0;
                rect(x0, y0, x1, mid, outer);
                rect(x0, mid, x1, y1, inner);
            } else {
                let mid = (x0 + x1) / 2.0;
                rect(x0, y0, mid, y1, outer);
                rect(mid, y0, x1, y1, inner);
            }
        }
    }
}

/// Where an image goes in its content box for an `object-fit` value:
/// `(x, y, w, h)`. `pos` is the `object-position` of each axis, as a
/// fraction of the free space and a length (CSS Images 3 §5.6); a length
/// moves a filled image too.
fn fit_dest(
    fit: ObjectFit,
    c: (f64, f64, f64, f64),
    iw: f64,
    ih: f64,
    pos: [(f64, f64); 2],
) -> (f64, f64, f64, f64) {
    let (cx, cy, cw, ch) = c;
    let [(fx, px), (fy, py)] = pos;
    let positioned = |w: f64, h: f64| (cx + (cw - w) * fx + px, cy + (ch - h) * fy + py, w, h);
    // The scale that fits inside the box, and the scale that covers it.
    // (An `if`, not `f64::min`: with a NaN ratio the second value wins.)
    let (rx, ry) = (cw / iw, ch / ih);
    let inside = if rx < ry { rx } else { ry };
    let cover = if rx > ry { rx } else { ry };
    match fit {
        ObjectFit::Contain => positioned(iw * inside, ih * inside),
        ObjectFit::Cover => positioned(iw * cover, ih * cover),
        ObjectFit::None => positioned(iw, ih),
        ObjectFit::ScaleDown if inside >= 1.0 => positioned(iw, ih),
        ObjectFit::ScaleDown => positioned(iw * inside, ih * inside),
        ObjectFit::Fill => positioned(cw, ch),
    }
}

fn paint_image(dev: &mut dyn Device, it: &ImageItem, mat: Matrix) {
    let (iw, ih) = (f64::from(it.img.width), f64::from(it.img.height));
    if it.w_pt <= 0.0 || it.h_pt <= 0.0 || iw <= 0.0 || ih <= 0.0 {
        return;
    }
    let (x, y, w, h) = fit_dest(
        it.fit,
        (it.x_pt, it.y_pt, it.w_pt, it.h_pt),
        iw,
        ih,
        [(it.pos_x, it.pos_x_px), (it.pos_y, it.pos_y_px)],
    );
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    let Some(pixels) = it.img.pixels() else {
        return;
    };
    // An image that is larger than its box is clipped to the box.
    let clip = x < it.x_pt - EPSILON
        || y < it.y_pt - EPSILON
        || x + w > it.x_pt + it.w_pt + EPSILON
        || y + h > it.y_pt + it.h_pt + EPSILON;
    if clip {
        dev.save();
        clip_rect(
            dev,
            mat,
            it.x_pt,
            it.y_pt,
            it.x_pt + it.w_pt,
            it.y_pt + it.h_pt,
        );
    }
    let image_matrix = Matrix::scale(w, -h).then(Matrix::translate(x, y + h));
    dev.draw_image(pixels, image_matrix.then(mat), 1.0, BlendMode::Normal);
    if clip {
        dev.restore();
    }
}

fn paint_vector(dev: &mut dyn Device, v: &VectorItem, mat: Matrix) {
    dev.save();
    clip_rect(dev, mat, v.x_pt, v.y_pt, v.x_pt + v.w_pt, v.y_pt + v.h_pt);
    v.scene
        .draw_vector(dev, Matrix::translate(v.x_pt, v.y_pt).then(mat));
    dev.restore();
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A glyph of `face` at its pen (`x`, `y`), as a page item.
    fn glyph_item(face: &Arc<Face>, gid: u16, size_pt: f64, at: (f64, f64)) -> GlyphItem {
        GlyphItem {
            outline: None,
            x_pt: at.0,
            y_pt: at.1,
            size_pt,
            color: Rgba8::new(0, 0, 0, 255),
            face: Some(face.clone()),
            gid,
            runes: Default::default(),
            rotate: 0.0,
        }
    }

    /// `g` painted on a white page of `w` by `h` pixels at 1 pixel for
    /// each point.
    fn paint_on_white(g: &GlyphItem, w: u32, h: u32) -> omnidoc_render::Pixmap {
        let white = Rgba8::new(255, 255, 255, 255);
        let mut dev = omnidoc_raster::RasterDevice::new(w, h, white).unwrap();
        paint_glyph(&mut dev, g, Matrix::IDENTITY);
        dev.finish()
    }

    /// The distance of the page from the bitmap of `gid` over white, the
    /// bitmap upright and upside down. The glyph is drawn at one pixel for
    /// each pixel of its strike, its image at (20, 20).
    fn upright_and_flipped(face: &Arc<Face>, gid: u16) -> (i64, i64) {
        let probe = face.color_bitmap_for(gid, 100.0).unwrap();
        let size_pt = probe.ppem;
        let bm = face.color_bitmap_for(gid, size_pt).unwrap();
        let (w, h) = (bm.img.width as usize, bm.img.height as usize);
        let descent = face.metrics().1.max(0.0);
        let bearing = if bm.has_bearing {
            bm.bearing_y
        } else {
            h as f64 - descent * bm.ppem
        };
        let pen = (20.0 - bm.origin_x, 20.0 + bearing);
        let glyph = glyph_item(face, gid, size_pt, pen);
        let page = paint_on_white(&glyph, w as u32 + 40, h as u32 + 40);
        let stride = (w + 40) * 4;
        // The colour channels of a straight RGBA pixel over white.
        let over_white = |p: &[u8]| -> [i64; 3] {
            let a = u32::from(p[3]);
            [0, 1, 2].map(|c| ((u32::from(p[c]) * a + 255 * (255 - a)) / 255) as i64)
        };
        let distance = |flip: bool| -> i64 {
            let mut sum = 0;
            for y in 0..h {
                let src_y = if flip { h - 1 - y } else { y };
                for x in 0..w {
                    let s = over_white(&bm.img.data[(src_y * w + x) * 4..][..4]);
                    let d = &page.data[(20 + y) * stride + (20 + x) * 4..][..3];
                    sum += s
                        .iter()
                        .zip(d)
                        .map(|(a, &b)| (a - i64::from(b)).abs())
                        .sum::<i64>();
                }
            }
            sum
        };
        (distance(false), distance(true))
    }

    /// A PNG of `w` by `h` opaque pixels, `top` in the upper half and
    /// `bottom` in the lower half: stored (not compressed) deflate blocks.
    fn two_colour_png(w: u32, h: u32, top: [u8; 3], bottom: [u8; 3]) -> Vec<u8> {
        fn crc32(data: &[u8]) -> u32 {
            let mut crc = !0u32;
            for &b in data {
                crc ^= u32::from(b);
                for _ in 0..8 {
                    crc = if crc & 1 == 1 {
                        (crc >> 1) ^ 0xEDB8_8320
                    } else {
                        crc >> 1
                    };
                }
            }
            !crc
        }
        let mut raw = Vec::new();
        for y in 0..h {
            raw.push(0);
            let c = if y < h / 2 { top } else { bottom };
            for _ in 0..w {
                raw.extend(c);
            }
        }
        let (mut a, mut b) = (1u32, 0u32);
        for &x in &raw {
            a = (a + u32::from(x)) % 65521;
            b = (b + a) % 65521;
        }
        let len = u16::try_from(raw.len()).unwrap();
        let mut zlib = vec![0x78, 0x01, 1];
        zlib.extend(len.to_le_bytes());
        zlib.extend((!len).to_le_bytes());
        zlib.extend(&raw);
        zlib.extend(((b << 16) | a).to_be_bytes());
        let mut ihdr = Vec::new();
        ihdr.extend(w.to_be_bytes());
        ihdr.extend(h.to_be_bytes());
        ihdr.extend([8, 2, 0, 0, 0]);
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        for (kind, data) in [(&b"IHDR"[..], ihdr), (b"IDAT", zlib), (b"IEND", Vec::new())] {
            png.extend(u32::try_from(data.len()).unwrap().to_be_bytes());
            let mut chunk = kind.to_vec();
            chunk.extend(&data);
            png.extend(&chunk);
            png.extend(crc32(&chunk).to_be_bytes());
        }
        png
    }

    /// Go Regular with an `sbix` strike of 20 ppem, whose glyph `A` is a
    /// PNG of 4 by 6 pixels, red above blue; and that glyph.
    fn sbix_font() -> (Arc<Face>, u16) {
        let go = include_bytes!("../../font/assets/gofont/Go-Regular.ttf");
        let face = Face::load_sfnt(go).unwrap();
        let gid = u16::try_from(face.gid(u32::from('A')).unwrap()).unwrap();
        let num_glyphs = usize::from(u16::from_be_bytes(
            omnidoc_font::parse_sfnt_tables(go).unwrap().0[b"maxp"][4..6]
                .try_into()
                .unwrap(),
        ));
        let png = two_colour_png(4, 6, [255, 0, 0], [0, 0, 255]);
        // The record: origin x and y (the bottom edge 1 pixel below the
        // baseline), the graphic type, the PNG.
        let mut record = vec![0, 0, 0xFF, 0xFF];
        record.extend(b"png ");
        record.extend(&png);
        // The strike: ppem 20, ppi 72, numGlyphs + 1 offsets from its
        // start; only the glyph has data.
        let data_at = 4 + 4 * (num_glyphs + 1);
        let mut strike = vec![0, 20, 0, 72];
        for g in 0..=num_glyphs {
            let after = usize::from(g > usize::from(gid));
            let at = data_at + after * record.len();
            strike.extend(u32::try_from(at).unwrap().to_be_bytes());
        }
        strike.extend(&record);
        // The table: version 1, flags 1, one strike at 12.
        let mut sbix = vec![0, 1, 0, 1, 0, 0, 0, 1, 0, 0, 0, 12];
        sbix.extend(&strike);
        let (mut tables, flavor) = omnidoc_font::parse_sfnt_tables(go).unwrap();
        tables.insert(*b"sbix", &sbix);
        let font = omnidoc_font::build_sfnt(flavor, &tables);
        (Arc::new(Face::load_sfnt(&font).unwrap()), gid)
    }

    // A colour bitmap glyph is drawn upright: the top row of its PNG is at
    // the top, for a CBDT and an sbix font. The page is compared with the
    // bitmap over white and with the bitmap upside down.
    #[test]
    fn bitmap_glyph_is_upright() {
        let font = include_bytes!("../../../testdata/gen/fonts/NotoColorEmoji-CBDT.ttf");
        let cbdt = Arc::new(Face::load_sfnt(font).unwrap());
        let popper = u16::try_from(cbdt.gid(0x1F389).unwrap()).unwrap();
        let (sbix, a) = sbix_font();
        for (name, face, gid) in [("CBDT", cbdt, popper), ("sbix", sbix, a)] {
            let (upright, flipped) = upright_and_flipped(&face, gid);
            assert!(
                upright * 4 < flipped,
                "{name}: upright {upright}, upside down {flipped}"
            );
        }
    }

    // A bitmap glyph turns with its glyph (vertical writing): a quarter
    // turn about the pen makes its box (4 by 6 pixels of the strike, at
    // 10 times) wide where it was tall.
    #[test]
    fn bitmap_glyph_turns() {
        let (face, gid) = sbix_font();
        let size_pt = 200.0;
        let ink = |rotate: f64| {
            let mut g = glyph_item(&face, gid, size_pt, (200.0, 200.0));
            g.rotate = rotate;
            let page = paint_on_white(&g, 400, 400);
            let (mut x0, mut y0, mut x1, mut y1) = (400usize, 400usize, 0usize, 0usize);
            for (i, p) in page.data.chunks_exact(4).enumerate() {
                if p[..3].iter().any(|&c| c < 200) {
                    let (x, y) = (i % 400, i / 400);
                    (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
                }
            }
            (x1 - x0, y1 - y0)
        };
        let ((w, h), (tw, th)) = (ink(0.0), ink(std::f64::consts::FRAC_PI_2));
        assert_ne!(w, h);
        assert!(
            tw.abs_diff(h) <= 2 && th.abs_diff(w) <= 2,
            "{w}x{h} turned {tw}x{th}"
        );
    }

    #[test]
    fn object_fit() {
        let c = (10.0, 20.0, 100.0, 50.0);
        let pos = |x: f64, y: f64| [(x, 0.0), (y, 0.0)];
        assert_eq!(
            fit_dest(ObjectFit::Fill, c, 40.0, 40.0, pos(0.5, 0.5)),
            (10.0, 20.0, 100.0, 50.0)
        );
        assert_eq!(
            fit_dest(ObjectFit::Contain, c, 40.0, 40.0, pos(0.5, 0.5)),
            (35.0, 20.0, 50.0, 50.0)
        );
        assert_eq!(
            fit_dest(ObjectFit::Cover, c, 40.0, 40.0, pos(0.5, 0.5)),
            (10.0, -5.0, 100.0, 100.0)
        );
        assert_eq!(
            fit_dest(ObjectFit::None, c, 40.0, 40.0, pos(0.0, 1.0)),
            (10.0, 30.0, 40.0, 40.0)
        );
        assert_eq!(
            fit_dest(ObjectFit::ScaleDown, c, 40.0, 40.0, pos(0.0, 0.0)),
            (10.0, 20.0, 40.0, 40.0)
        );
        assert_eq!(
            fit_dest(ObjectFit::ScaleDown, c, 200.0, 200.0, pos(0.0, 0.0)),
            (10.0, 20.0, 50.0, 50.0)
        );
    }

    // CSS Images 3 §5.6: `object-position` takes lengths; `right 5px` is
    // the whole free space less 5px. A length moves a filled image too.
    #[test]
    fn object_position_lengths() {
        let c = (10.0, 20.0, 100.0, 50.0);
        assert_eq!(
            fit_dest(ObjectFit::None, c, 40.0, 40.0, [(0.0, 7.0), (1.0, -5.0)]),
            (17.0, 25.0, 40.0, 40.0)
        );
        assert_eq!(
            fit_dest(ObjectFit::Fill, c, 40.0, 40.0, [(0.5, 3.0), (0.5, 0.0)]),
            (13.0, 20.0, 100.0, 50.0)
        );
    }

    #[test]
    fn border_3d_colors() {
        let c = Rgba8::new(200, 100, 50, 255);
        let dark = Rgba8::new(100, 50, 25, 255);
        assert_eq!(edge_3d_color(c, EdgeSide::Top, true), c);
        assert_eq!(edge_3d_color(c, EdgeSide::Bottom, true), dark);
        assert_eq!(edge_3d_color(c, EdgeSide::Left, false), dark);
        assert_eq!(edge_3d_color(c, EdgeSide::Right, false), c);
    }
}
