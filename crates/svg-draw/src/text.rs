//! Text: the characters of a text are shaped, placed (positions, spacing,
//! `textLength`, vertical mode, bidirectional order, anchors) and painted.
//! Port of Go `text.go`.

use std::sync::Arc;

use omnidoc_inline::{
    glyph_rotation, reorder, shape, vertical_advance_pt, AtomicItem, Glyph, ParagraphDirection, Run,
};
use omnidoc_render::{BlendMode, Device, FillRule, Matrix, Path, Rect};
use omnidoc_svg::scene::{Text, TextChar};
use omnidoc_svg::style::{Baseline, DecorationLine, Style, TextAnchor};

use crate::{
    clamp01, fill_gradient, scale_alpha, ClipAndMask, PaintCtx, Renderer, Warn, MAX_DRAW_CALLS,
};

/// The family that is added to a family list: a glyph that the named
/// families do not have comes from it.
const GENERIC_FALLBACK_FAMILY: &str = "sans-serif";
/// The x-height as a fraction of the font size, for `middle`.
const X_HEIGHT_EM_FALLBACK: f64 = 0.5;
/// The positions and the thickness of the decoration lines, in em.
const UNDERLINE_OFFSET_EM: f64 = 0.09;
const STRIKE_OFFSET_EM: f64 = 0.26;
const DECORATION_THICKNESS_EM: f64 = 0.07;

/// A glyph with its advance, before it has a position.
struct Shaped {
    glyph: Glyph,
    char_index: usize,
    /// The advance with spacing and `textLength`.
    advance: f64,
    /// The horizontal scale of `lengthAdjust="spacingAndGlyphs"`.
    x_scale: f64,
}

/// A glyph with its position.
#[derive(Clone)]
pub(crate) struct Placed<'t> {
    glyph: Glyph,
    pen_x: f64,
    pen_y: f64,
    rotate_rad: f64,
    vertical: bool,
    x_scale: f64,
    advance: f64,
    /// The text chunk: the glyphs that one anchor moves.
    chunk: usize,
    ch: &'t TextChar,
}

impl Placed<'_> {
    /// From the em square of the glyph to device space.
    fn matrix(&self, tm: Matrix) -> Matrix {
        let size = self.glyph.size_pt;
        let xs = if self.x_scale == 0.0 {
            1.0
        } else {
            self.x_scale
        };
        let mut m = Matrix::scale(size * xs, -size);
        let g = &self.glyph;
        if (!self.vertical || self.rotate_rad != 0.0)
            && (g.x_shift_pt != 0.0 || g.baseline_shift_pt != 0.0)
        {
            m = m.then(Matrix::translate(g.x_shift_pt, -g.baseline_shift_pt));
        }
        if self.rotate_rad != 0.0 {
            m = m.then(Matrix::rotate(self.rotate_rad));
        }
        m.then(Matrix::translate(self.pen_x, self.pen_y)).then(tm)
    }

    /// The position along the line.
    fn pen(&self) -> f64 {
        if self.vertical {
            self.pen_y
        } else {
            self.pen_x
        }
    }

    fn set_pen(&mut self, v: f64) {
        if self.vertical {
            self.pen_y = v;
        } else {
            self.pen_x = v;
        }
    }
}

fn same_arc<T>(a: &Option<Arc<T>>, b: &Option<Arc<T>>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => Arc::ptr_eq(a, b),
        (None, None) => true,
        _ => false,
    }
}

/// An estimate of the box of the glyphs: 0.8 em above the baseline and
/// 0.2 em below.
fn user_bounds(placed: &[Placed<'_>]) -> Option<Rect> {
    let mut acc: Option<Rect> = None;
    for p in placed {
        let size = p.glyph.size_pt;
        let b = Rect {
            min_x: p.pen_x,
            min_y: p.pen_y - size * 0.8,
            max_x: p.pen_x + p.advance,
            max_y: p.pen_y + size * 0.2,
        };
        acc = Some(match acc {
            None => b,
            Some(a) => Rect {
                min_x: a.min_x.min(b.min_x),
                min_y: a.min_y.min(b.min_y),
                max_x: a.max_x.max(b.max_x),
                max_y: a.max_y.max(b.max_y),
            },
        });
    }
    acc
}

fn ascent_for(g: &Glyph, size: f64) -> f64 {
    if g.size_pt > 0.0 && g.ascent_pt > 0.0 {
        g.ascent_pt / g.size_pt * size
    } else {
        size * 0.8
    }
}

fn descent_for(g: &Glyph, size: f64) -> f64 {
    if g.size_pt > 0.0 && g.descent_pt > 0.0 {
        g.descent_pt / g.size_pt * size
    } else {
        size * 0.2
    }
}

/// How far a baseline keyword moves the glyph down.
fn baseline_offset(st: &Style, g: &Glyph) -> f64 {
    let mut kind = st.alignment_baseline;
    if matches!(kind, Baseline::Auto | Baseline::BaselineKeyword) {
        kind = st.dominant_baseline;
    }
    let (mut ascent, mut descent) = (g.ascent_pt, g.descent_pt);
    if ascent <= 0.0 && descent <= 0.0 {
        (ascent, descent) = (g.size_pt * 0.8, g.size_pt * 0.2);
    }
    let offset = match kind {
        Baseline::Hanging | Baseline::TextBeforeEdge | Baseline::BeforeEdge => ascent,
        Baseline::TextAfterEdge | Baseline::AfterEdge => -descent,
        Baseline::Middle => g.size_pt * X_HEIGHT_EM_FALLBACK / 2.0,
        Baseline::Central => (ascent - descent) / 2.0,
        Baseline::Auto | Baseline::Alphabetic | Baseline::BaselineKeyword => 0.0,
    };
    offset - st.baseline_shift_pt
}

fn is_bidi_control(r: char) -> bool {
    matches!(r, '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
}

/// True if two characters can be in one shaping run.
fn same_shaping_style(a: &Style, b: &Style) -> bool {
    a.font_family == b.font_family
        && a.font_size_pt == b.font_size_pt
        && a.font_bold == b.font_bold
        && a.font_italic == b.font_italic
        && a.direction_rtl() == b.direction_rtl()
        && a.bidi_override() == b.bidi_override()
}

fn family_with_fallback(family: &str) -> String {
    if family.is_empty() {
        return GENERIC_FALLBACK_FAMILY.to_string();
    }
    if family == GENERIC_FALLBACK_FAMILY
        || family.ends_with(&format!(", {GENERIC_FALLBACK_FAMILY}"))
    {
        return family.to_string();
    }
    format!("{family}, {GENERIC_FALLBACK_FAMILY}")
}

/// Gives each glyph the index of its character: the next character of the
/// span with the first rune of the glyph; then that rune anywhere in the
/// span (right-to-left text is not in order); then the next character.
fn map_glyphs_to_chars(glyphs: Vec<Glyph>, span: &[TextChar], span_start: usize) -> Vec<Shaped> {
    let mut out = Vec::with_capacity(glyphs.len());
    let mut next = 0;
    for g in glyphs {
        let runes = g.runes.as_slice();
        if g.hard_break || (runes.len() == 1 && is_bidi_control(runes[0])) {
            continue;
        }
        let found = runes.first().and_then(|first| {
            let at = |k: &usize| span[*k].r == *first;
            (next..span.len()).find(at).or((0..span.len()).find(at))
        });
        let idx = found.unwrap_or(next.min(span.len() - 1));
        next = idx + 1;
        out.push(Shaped {
            advance: g.advance,
            glyph: g,
            char_index: span_start + idx,
            x_scale: 1.0,
        });
    }
    out
}

/// The glyphs whose characters are in `start..end`: the first and one
/// after the last.
fn glyph_range_for(glyphs: &[Shaped], start: usize, end: usize) -> (usize, usize) {
    let inside = |g: &Shaped| g.char_index >= start && g.char_index < end;
    match glyphs.iter().position(inside) {
        Some(lo) => (lo, glyphs.iter().rposition(inside).map_or(lo, |hi| hi + 1)),
        None => (0, 0),
    }
}

/// Applies `textLength`: the outermost element first. The result is the
/// space after each glyph. With `spacingAndGlyphs` the glyphs are scaled.
fn apply_text_lengths(glyphs: &mut [Shaped], t: &Text) -> Vec<f64> {
    let mut gaps = vec![0.0; glyphs.len()];
    for l in &t.lengths {
        let (lo, hi) = glyph_range_for(glyphs, l.start, l.end);
        if lo >= hi {
            continue;
        }
        let natural: f64 = glyphs[lo..hi].iter().map(|g| g.advance).sum();
        if l.glyphs {
            if natural <= 0.0 {
                continue;
            }
            let scale = l.target / natural;
            for g in &mut glyphs[lo..hi] {
                g.advance *= scale;
                g.x_scale *= scale;
            }
            gaps[lo..hi].fill(0.0);
            continue;
        }
        let n = hi - lo - 1;
        if n == 0 {
            continue;
        }
        // No space after the last glyph.
        gaps[lo..hi - 1].fill((l.target - natural) / n as f64);
        gaps[hi - 1] = 0.0;
    }
    gaps
}

/// Puts the glyphs of each text chunk in visual order.
fn reorder_visually(placed: &mut [Placed<'_>]) {
    let mut i = 0;
    while i < placed.len() {
        let chunk = placed[i].chunk;
        let n = placed[i..].iter().take_while(|p| p.chunk == chunk).count();
        reorder_chunk(&mut placed[i..i + n]);
        i += n;
    }
}

fn reorder_chunk(run: &mut [Placed<'_>]) {
    if run.len() < 2 {
        return;
    }
    let st = &run[0].ch.style;
    let dir = if st.direction_rtl() {
        ParagraphDirection::Rtl
    } else {
        ParagraphDirection::Ltr
    };
    // The glyphs with their index, between an override and its end if the
    // text has `unicode-bidi: bidi-override`.
    let control = |c: char| Glyph {
        runes: std::iter::once(c).collect(),
        ..Default::default()
    };
    let mut tagged: Vec<Glyph> = Vec::with_capacity(run.len() + 2);
    let bidi_override = st.bidi_override();
    if bidi_override {
        tagged.push(control(if dir == ParagraphDirection::Rtl {
            '\u{202E}'
        } else {
            '\u{202D}'
        }));
    }
    for (i, p) in run.iter().enumerate() {
        let mut g = p.glyph.clone();
        g.atomic = Some(Arc::new(AtomicItem {
            reference: i,
            ..Default::default()
        }));
        tagged.push(g);
    }
    if bidi_override {
        tagged.push(control('\u{202C}'));
    }
    let Some(visual) = reorder(&tagged, dir) else {
        return;
    };
    if visual.len() != tagged.len() {
        return;
    }
    let order: Vec<usize> = visual
        .iter()
        .filter_map(|g| g.atomic.as_ref().map(|a| a.reference))
        .collect();
    if order.len() != run.len()
        || order.iter().any(|&l| l >= run.len())
        || order.iter().enumerate().all(|(i, &l)| i == l)
    {
        return;
    }
    // The space that a position attribute made before a glyph moves with
    // the glyph.
    let mut leads = vec![0.0; run.len()];
    for l in 1..run.len() {
        let gap = run[l].pen() - (run[l - 1].pen() + run[l - 1].advance);
        if gap > 0.0 {
            leads[l] = gap;
        }
    }
    let mut pen = run[0].pen();
    let mut reordered: Vec<Placed<'_>> = order.iter().map(|&l| run[l].clone()).collect();
    for (p, &l) in reordered.iter_mut().zip(&order) {
        pen += leads[l];
        p.set_pen(pen);
        pen += p.advance;
    }
    run.clone_from_slice(&reordered);
}

/// Moves each text chunk by its `text-anchor`.
fn apply_anchors(placed: &mut [Placed<'_>]) {
    let mut i = 0;
    while i < placed.len() {
        let chunk = placed[i].chunk;
        let vertical = placed[i].vertical;
        let pen = |g: &Placed<'_>| if vertical { g.pen_y } else { g.pen_x };
        let n = placed[i..].iter().take_while(|p| p.chunk == chunk).count();
        let run = &mut placed[i..i + n];
        let lo = run.iter().map(pen).fold(f64::INFINITY, f64::min);
        let hi = run
            .iter()
            .map(|g| pen(g) + g.advance)
            .fold(f64::NEG_INFINITY, f64::max);
        let extent = hi - lo;
        let st = &run[0].ch.style;
        let mut anchor = st.text_anchor;
        if st.direction_rtl() && !vertical {
            anchor = match anchor {
                TextAnchor::Start => TextAnchor::End,
                TextAnchor::End => TextAnchor::Start,
                TextAnchor::Middle => TextAnchor::Middle,
            };
        }
        let shift = match anchor {
            TextAnchor::Start => 0.0,
            TextAnchor::Middle => -extent / 2.0,
            TextAnchor::End => -extent,
        };
        if shift != 0.0 {
            for p in run {
                if vertical {
                    p.pen_y += shift;
                } else {
                    p.pen_x += shift;
                }
            }
        }
        i += n;
    }
}

/// True if two styles have the same decoration lines with the same paint.
fn same_decorations(a: &Style, b: &Style) -> bool {
    a.decorations.len() == b.decorations.len()
        && a.decorations.iter().zip(&b.decorations).all(|(x, y)| {
            let (sx, sy) = (&x.style, &y.style);
            let stroke_same = match (sx.stroke_paint(), sy.stroke_paint()) {
                (Some(p), Some(q)) => p.color == q.color && p.width == q.width,
                (None, None) => true,
                _ => false,
            };
            x.line == y.line
                && sx.fill_paint() == sy.fill_paint()
                && stroke_same
                && sx.font_size_pt == sy.font_size_pt
        })
}

impl Renderer {
    fn faces(&self) -> &omnidoc_layout_font::FaceCache {
        self.faces.get_or_init(omnidoc_layout_font::FaceCache::new)
    }

    pub(crate) fn paint_text(
        &self,
        dev: &mut dyn Device,
        t: &Text,
        m: Matrix,
        alpha: f64,
        warned: &Warn,
    ) {
        self.paint_text_with(dev, t, m, alpha, warned, None);
    }

    /// `hoisted`: the opacity of the element, which a filter applies to
    /// its result; a character with that opacity is drawn with the
    /// opacity 1. With `Some`, the filter, the clip path and the mask of
    /// the text are not applied.
    fn paint_text_with(
        &self,
        dev: &mut dyn Device,
        t: &Text,
        m: Matrix,
        alpha: f64,
        warned: &Warn,
        hoisted: Option<f64>,
    ) {
        if t.chars.is_empty() {
            return;
        }
        if warned.draw_calls.get() >= MAX_DRAW_CALLS {
            self.log_draw_budget_cap_once(warned);
            return;
        }
        let tm = t.m.then(m);
        let placed = self.layout_text(t);
        if placed.is_empty() {
            return;
        }
        let plain = hoisted.is_some();
        if let (Some(filter), false) = (&t.filter, plain) {
            let elem = clamp01(t.opacity);
            let bounds = || user_bounds(&placed);
            let clipping = ClipAndMask {
                clip: t.clip_path.as_deref(),
                mask: t.mask.as_deref(),
            };
            self.paint_filtered_then_clip(
                dev,
                clipping,
                tm,
                Some(&bounds),
                alpha * elem,
                &mut |target: &mut dyn Device, a: f64| {
                    let ctx = PaintCtx {
                        m: tm,
                        alpha: a,
                        warned,
                    };
                    self.paint_filtered_alpha(
                        target,
                        filter,
                        Some(&bounds),
                        ctx,
                        &mut |inner: &mut dyn Device| {
                            self.paint_text_with(inner, t, m, 1.0, warned, Some(elem));
                        },
                    );
                },
            );
            return;
        }
        // An element opacity of 1 hoists nothing.
        let hoisted = hoisted.filter(|elem| *elem < 1.0);
        let paint_all = |dev: &mut dyn Device, alpha: f64| {
            self.paint_decorations(dev, &placed, tm, alpha, warned, false);
            self.paint_text_runs(dev, &placed, tm, alpha, warned, hoisted);
            self.paint_decorations(dev, &placed, tm, alpha, warned, true);
        };
        let (clip, mask) = if plain {
            (None, None)
        } else {
            (t.clip_path.as_deref(), t.mask.as_deref())
        };
        if clip.is_none() && mask.is_none() {
            paint_all(dev, alpha);
            return;
        }
        let ctx = PaintCtx {
            m: tm,
            alpha,
            warned,
        };
        self.paint_grouped(dev, ClipAndMask { clip, mask }, &placed, ctx, &paint_all);
    }

    /// Paints in a group and applies a clip path and a mask to the group.
    /// Above the depth limit the content is painted with no group.
    fn paint_grouped(
        &self,
        dev: &mut dyn Device,
        clipping: ClipAndMask<'_>,
        placed: &[Placed<'_>],
        ctx: PaintCtx<'_>,
        paint: &dyn Fn(&mut dyn Device, f64),
    ) {
        let ClipAndMask { clip, mask } = clipping;
        let PaintCtx {
            m: tm,
            alpha,
            warned,
        } = ctx;
        if warned.group_depth.get() >= crate::MAX_GROUP_NESTING_DEPTH {
            self.log_group_depth_cap_once(warned);
            paint(dev, alpha);
            return;
        }
        dev.save();
        dev.begin_group();
        warned.group_depth.set(warned.group_depth.get() + 1);
        paint(dev, 1.0);
        warned.group_depth.set(warned.group_depth.get() - 1);
        let bbox = || user_bounds(placed);
        let clip_mask = clip.map(|cp| self.build_clip_mask(dev, cp, tm, Some(&bbox)));
        let soft_mask = mask.and_then(|mk| self.build_mask(dev, mk, tm, Some(&bbox)));
        dev.end_group(
            alpha,
            BlendMode::Normal,
            clip_mask.as_ref(),
            soft_mask.as_ref(),
        );
        dev.restore();
    }

    /// Paints the decoration lines: `line-through` above the glyphs
    /// (`over`), the other lines below.
    fn paint_decorations(
        &self,
        dev: &mut dyn Device,
        placed: &[Placed<'_>],
        tm: Matrix,
        alpha: f64,
        warned: &Warn,
        over: bool,
    ) {
        let mut i = 0;
        while i < placed.len() {
            let st = &placed[i].ch.style;
            if st.decorations.is_empty() {
                i += 1;
                continue;
            }
            let n = 1 + placed[i + 1..]
                .iter()
                .take_while(|p| same_decorations(st, &p.ch.style))
                .count();
            let run = &placed[i..i + n];
            for d in &st.decorations {
                if (d.line == DecorationLine::LineThrough) != over {
                    continue;
                }
                if warned.draw_calls.get() >= MAX_DRAW_CALLS {
                    self.log_draw_budget_cap_once(warned);
                    return;
                }
                let ctx = PaintCtx {
                    m: tm,
                    alpha,
                    warned,
                };
                self.paint_decoration_line(dev, run, d.line, &d.style, ctx);
            }
            i += n;
        }
    }

    /// One line of a run: a segment for each part with one baseline.
    fn paint_decoration_line(
        &self,
        dev: &mut dyn Device,
        run: &[Placed<'_>],
        line: DecorationLine,
        declaring: &Style,
        ctx: PaintCtx<'_>,
    ) {
        let warned = ctx.warned;
        let size = declaring.font_size_pt;
        if size <= 0.0 {
            return;
        }
        let mut i = 0;
        while i < run.len() {
            let mut n = 1;
            // A rotated glyph has its own segment.
            if run[i].rotate_rad == 0.0 {
                n += run[i + 1..]
                    .iter()
                    .take_while(|p| p.pen_y == run[i].pen_y && p.rotate_rad == 0.0)
                    .count();
            }
            if warned.draw_calls.get() >= MAX_DRAW_CALLS {
                self.log_draw_budget_cap_once(warned);
                return;
            }
            self.paint_decoration_segment(dev, &run[i..i + n], line, declaring, size, ctx);
            i += n;
        }
    }

    fn paint_decoration_segment(
        &self,
        dev: &mut dyn Device,
        seg: &[Placed<'_>],
        line: DecorationLine,
        declaring: &Style,
        size: f64,
        ctx: PaintCtx<'_>,
    ) {
        let PaintCtx {
            m: tm,
            alpha,
            warned,
        } = ctx;
        let first = &seg[0];
        let x0 = seg.iter().map(Placed::pen).fold(f64::INFINITY, f64::min);
        let x1 = seg
            .iter()
            .map(|g| g.pen() + g.advance)
            .fold(f64::NEG_INFINITY, f64::max);
        if x1.partial_cmp(&x0) != Some(std::cmp::Ordering::Greater) {
            return;
        }
        let thickness = size * DECORATION_THICKNESS_EM;
        let top = match line {
            DecorationLine::Underline => size * UNDERLINE_OFFSET_EM,
            DecorationLine::Overline => -ascent_for(&first.glyph, size) - thickness,
            DecorationLine::LineThrough => -size * STRIKE_OFFSET_EM,
        };
        let start = first.pen();
        let mut rect = Path::new();
        rect.move_to(x0 - start, top);
        rect.line_to(x1 - start, top);
        rect.line_to(x1 - start, top + thickness);
        rect.line_to(x0 - start, top + thickness);
        rect.close();
        let mut m = Matrix::IDENTITY;
        if first.rotate_rad != 0.0 {
            m = m.then(Matrix::rotate(first.rotate_rad));
        }
        let m = m.then(Matrix::translate(first.pen_x, first.pen_y)).then(tm);
        let dp = rect.transform(m);
        warned.draw_calls.set(warned.draw_calls.get() + 1);
        let a = alpha * clamp01(declaring.opacity);
        if let Some(mut fp) = declaring.fill_paint() {
            fp.color.a = scale_alpha(fp.color.a, a);
            dev.fill(&dp, &fp);
        }
        if let Some(mut sp) = declaring.stroke_paint() {
            let sf = tm.scale_factor();
            if sf == 0.0 {
                return;
            }
            sp.color.a = scale_alpha(sp.color.a, a);
            sp.width *= sf;
            sp.dash_phase *= sf;
            for d in &mut sp.dash_array {
                *d *= sf;
            }
            dev.stroke(&dp, &sp);
        }
    }

    /// Paints the glyphs. The glyphs of a `tspan` with a clip path or a
    /// mask are one group.
    fn paint_text_runs(
        &self,
        dev: &mut dyn Device,
        placed: &[Placed<'_>],
        tm: Matrix,
        alpha: f64,
        warned: &Warn,
        hoisted: Option<f64>,
    ) {
        let mut i = 0;
        while i < placed.len() {
            let (clip, mask) = (&placed[i].ch.clip_path, &placed[i].ch.mask);
            let n = placed[i..]
                .iter()
                .take_while(|p| same_arc(&p.ch.clip_path, clip) && same_arc(&p.ch.mask, mask))
                .count();
            let run = &placed[i..i + n];
            i += n;
            if clip.is_none() && mask.is_none() {
                for p in run {
                    if warned.draw_calls.get() >= MAX_DRAW_CALLS {
                        self.log_draw_budget_cap_once(warned);
                        return;
                    }
                    self.paint_glyph(dev, p, tm, alpha, warned, hoisted);
                }
                continue;
            }
            if warned.group_depth.get() >= crate::MAX_GROUP_NESTING_DEPTH {
                self.log_group_depth_cap_once(warned);
                for p in run {
                    self.paint_glyph(dev, p, tm, alpha, warned, hoisted);
                }
                continue;
            }
            let paint = |dev: &mut dyn Device, alpha: f64| {
                for p in run {
                    if warned.draw_calls.get() >= MAX_DRAW_CALLS {
                        self.log_draw_budget_cap_once(warned);
                        break;
                    }
                    self.paint_glyph(dev, p, tm, alpha, warned, hoisted);
                }
            };
            let clipping = ClipAndMask {
                clip: clip.as_deref(),
                mask: mask.as_deref(),
            };
            let ctx = PaintCtx {
                m: tm,
                alpha,
                warned,
            };
            self.paint_grouped(dev, clipping, run, ctx, &paint);
        }
    }

    fn paint_glyph(
        &self,
        dev: &mut dyn Device,
        p: &Placed<'_>,
        tm: Matrix,
        alpha: f64,
        warned: &Warn,
        hoisted: Option<f64>,
    ) {
        let Some(outline) = p.glyph.outline.as_ref().filter(|_| p.glyph.size_pt > 0.0) else {
            return;
        };
        let dp = outline.transform(p.matrix(tm));
        let st = &p.ch.style;
        let mut opacity = clamp01(st.opacity);
        if hoisted == Some(opacity) {
            opacity = 1.0;
        }
        let a = alpha * opacity;
        warned.draw_calls.set(warned.draw_calls.get() + 1);

        // The fill.
        let fill = st.fill_paint();
        let rule = fill.map_or(FillRule::NonZero, |fp| fp.rule);
        if let Some(g) = &p.ch.fill_gradient {
            fill_gradient(dev, &dp, rule, g, tm, a);
        } else if let Some(pattern) = &p.ch.fill_pattern {
            let ctx = PaintCtx {
                m: tm,
                alpha: a,
                warned,
            };
            self.fill_pattern(dev, &dp, rule, pattern, ctx);
        } else if let Some(mut fp) = fill {
            fp.color.a = scale_alpha(fp.color.a, a);
            if fp.rule == FillRule::NonZero {
                dev.fill_glyph(&dp, fp.color, BlendMode::Normal);
            } else {
                dev.fill(&dp, &fp);
            }
        }

        // The stroke.
        if p.ch.stroke_gradient.is_some() || p.ch.stroke_pattern.is_some() {
            self.log_stroke_gradient_once(warned);
        }
        let Some(mut sp) = st.stroke_paint() else {
            return;
        };
        let sf = tm.scale_factor();
        if sf == 0.0 {
            return;
        }
        sp.color.a = scale_alpha(sp.color.a, a);
        sp.width *= sf;
        sp.dash_phase *= sf;
        for d in &mut sp.dash_array {
            *d *= sf;
        }
        dev.stroke(&dp, &sp);
    }

    /// The outlines of the glyphs of a text in device space, for a clip
    /// path.
    pub(crate) fn text_clip_path(&self, t: &Text, m: Matrix) -> Option<Path> {
        let placed = self.layout_text(t);
        let tm = t.m.then(m);
        let mut out = Path::new();
        for p in &placed {
            if let Some(outline) = p.glyph.outline.as_ref().filter(|_| p.glyph.size_pt > 0.0) {
                out.segments
                    .extend(outline.transform(p.matrix(tm)).segments);
            }
        }
        (!out.is_empty()).then_some(out)
    }

    /// The bounding box of a text in its user space.
    pub(crate) fn text_user_bounds(&self, t: &Text) -> Option<Rect> {
        if t.chars.is_empty() {
            return None;
        }
        user_bounds(&self.layout_text(t))
    }

    /// Shapes the characters: one run for the characters with the same
    /// font and direction.
    fn shape_chars(&self, chars: &[TextChar]) -> Vec<Shaped> {
        let logf = |m: &str| self.log(m);
        let mut out = Vec::new();
        let mut i = 0;
        while i < chars.len() {
            let st = &chars[i].style;
            let n = chars[i..]
                .iter()
                .take_while(|c| same_shaping_style(st, &c.style))
                .count();
            let span = &chars[i..i + n];
            if st.font_size_pt > 0.0 {
                let run = Run {
                    text: span.iter().map(|c| c.r).collect(),
                    family: family_with_fallback(&st.font_family),
                    bold: st.font_bold,
                    italic: st.font_italic,
                    size_pt: st.font_size_pt,
                    // The white space was collapsed when the scene was
                    // built.
                    white_space: "pre".to_string(),
                    ..Default::default()
                };
                let glyphs = shape(self.faces(), &[run], Some(&logf));
                out.extend(map_glyphs_to_chars(glyphs, span, i));
            }
            i += n;
        }
        out
    }

    /// Places the glyphs of a text in its user space.
    fn layout_text<'t>(&self, t: &'t Text) -> Vec<Placed<'t>> {
        let mut glyphs = self.shape_chars(&t.chars);
        if glyphs.is_empty() {
            return Vec::new();
        }
        // `letter-spacing` (not after the last glyph) and `word-spacing`.
        let count = glyphs.len();
        for (i, g) in glyphs.iter_mut().enumerate() {
            let st = &t.chars[g.char_index].style;
            let is_word_space = g
                .glyph
                .runes
                .as_slice()
                .iter()
                .any(|r| matches!(r, ' ' | '\u{a0}'));
            if st.word_spacing_pt != 0.0 && is_word_space {
                g.advance += st.word_spacing_pt;
            }
            if i + 1 < count {
                g.advance += st.letter_spacing_pt;
            }
        }
        let gaps = apply_text_lengths(&mut glyphs, t);

        let mut placed = Vec::with_capacity(glyphs.len());
        let (mut pen_x, mut pen_y) = (0.0, 0.0);
        let mut chunk: Option<usize> = None;
        let mut next_anchor = 0;
        for (g, gap) in glyphs.into_iter().zip(gaps) {
            let c = &t.chars[g.char_index];
            // A character that starts a chunk: the glyphs from here are
            // moved by their own anchor.
            if t.anchors
                .get(next_anchor)
                .is_some_and(|a| g.char_index >= *a)
            {
                while t
                    .anchors
                    .get(next_anchor)
                    .is_some_and(|a| g.char_index >= *a)
                {
                    next_anchor += 1;
                }
                chunk = Some(chunk.map_or(0, |c| c + 1));
            }
            let chunk_index = *chunk.get_or_insert(0);
            if c.has_abs_x {
                pen_x = c.abs_x;
            }
            if c.has_abs_y {
                pen_y = c.abs_y;
            }
            pen_x += c.dx;
            pen_y += c.dy;
            let st = &c.style;
            let vertical = st.vertical();
            let (mut advance, mut orient_rad, mut cross_shift) = (g.advance, 0.0, 0.0);
            if vertical {
                let (rot, sideways) =
                    glyph_rotation(st.text_orientation.as_str(), g.glyph.runes.as_slice());
                orient_rad = rot;
                if sideways {
                    // A glyph on its side: on the centre of the line.
                    let (size, gl) = (g.glyph.size_pt, &g.glyph);
                    cross_shift = -(ascent_for(gl, size) - descent_for(gl, size)) / 2.0;
                } else {
                    advance = vertical_advance_pt(&g.glyph);
                }
            }
            placed.push(Placed {
                pen_x: pen_x + cross_shift,
                pen_y: pen_y + baseline_offset(st, &g.glyph),
                rotate_rad: c.rotate_deg * std::f64::consts::PI / 180.0 + orient_rad,
                vertical,
                x_scale: g.x_scale,
                advance,
                chunk: chunk_index,
                ch: c,
                glyph: g.glyph,
            });
            if vertical {
                pen_y += advance + gap;
            } else {
                pen_x += advance + gap;
            }
        }
        reorder_visually(&mut placed);
        apply_anchors(&mut placed);
        placed
    }
}
