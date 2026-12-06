//! Inline formatting contexts: runs, lines and their placement, and the
//! min-content and max-content widths of a box.

use std::rc::Rc;
use std::sync::Arc;

use omnidoc_css::{white_space_flags, ComputedStyle, Length, LengthUnit};
use omnidoc_font::Style as FontStyle;
use omnidoc_inline::{
    self as inline, Align, AtomicItem, Glyph, InlineBoxStyle, InlineEdge, Line, ParagraphDirection,
    Run, WordBreakMode,
};

use crate::boxtree::{BoxKind, BoxNode, DisplayKind, FloatKind, PositionKind};
use crate::engine::{Engine, FlowCtx, PositionedContext};
use crate::floats::FloatContext;
use crate::fragment::{has_color_ink, FragId, GlyphFragment, LineFragment};
use crate::geom::*;

/// The line height for `normal`, as a multiple of ascent plus descent.
const DEFAULT_LINE_MULT: f64 = 1.15;

fn glyph_has_ink(g: &Glyph) -> bool {
    !g.hard_break && g.atomic.is_none() && has_color_ink(g.face.as_deref(), g.gid)
}

fn ascent_of_line(line: &Line) -> f64 {
    line.ascent_pt.max(line.atom_ascent_pt)
}

fn auto_line_height(line: &Line) -> f64 {
    (line.ascent_pt + line.descent_pt) * DEFAULT_LINE_MULT
}

fn resolve_line_height(lh: Length, font_size_pt: f64, line: &Line) -> f64 {
    match lh.unit {
        LengthUnit::Px | LengthUnit::Pt => lh.value,
        LengthUnit::Em | LengthUnit::Number => lh.value * font_size_pt,
        LengthUnit::Percent => lh.value / 100.0 * font_size_pt,
        _ => auto_line_height(line),
    }
}

/// The first value that `get` gives in the subtree of a box, in document
/// order; a child before its descendants.
fn first_in_subtree<'b, T>(b: &'b BoxNode, get: &impl Fn(&'b BoxNode) -> Option<T>) -> Option<T> {
    b.children
        .iter()
        .find_map(|c| get(c).or_else(|| first_in_subtree(c, get)))
}

/// The line height and font size of the first text in an anonymous box.
fn first_inline_line_height(b: &BoxNode) -> Option<(Length, f64)> {
    first_in_subtree(b, &|c| {
        (c.kind == BoxKind::Text).then_some((c.style.line_height, c.style.font_size_pt))
    })
}

pub(crate) fn effective_direction(b: &BoxNode) -> &str {
    let own = Some(b.style.direction.as_str()).filter(|d| !d.is_empty());
    own.or_else(|| {
        first_in_subtree(b, &|c| {
            Some(c.style.direction.as_str()).filter(|d| !d.is_empty())
        })
    })
    .unwrap_or("ltr")
}

fn effective_text_align(b: &BoxNode) -> Align {
    let rtl = effective_direction(b) == "rtl";
    let align = if b.kind == BoxKind::AnonBlock {
        first_in_subtree(b, &|c| {
            Some(c.style.text_align.as_str()).filter(|a| !a.is_empty())
        })
        .unwrap_or("")
    } else {
        b.style.text_align.as_str()
    };
    match align {
        "right" => Align::Right,
        "center" => Align::Center,
        "justify" => Align::Justify,
        "start" if rtl => Align::Right,
        "end" if !rtl => Align::Right,
        _ => Align::Left,
    }
}

fn text_indent_pt(b: &BoxNode, content_w: f64) -> f64 {
    let ti = b.style.text_indent;
    match ti.unit {
        LengthUnit::Px | LengthUnit::Pt => ti.value,
        LengthUnit::Em => ti.value * b.style.font_size_pt,
        LengthUnit::Percent => ti.value / 100.0 * content_w,
        _ => 0.0,
    }
}

/// Changes the case of each character to one character. A character whose
/// Unicode mapping is longer stays.
fn map_case(s: &str, upper: bool) -> String {
    s.chars().map(|c| one_char_case(c, upper)).collect()
}

fn one_char_case(c: char, upper: bool) -> char {
    let mut mapped: Box<dyn Iterator<Item = char>> = if upper {
        Box::new(c.to_uppercase())
    } else {
        Box::new(c.to_lowercase())
    };
    match (mapped.next(), mapped.next()) {
        (Some(m), None) => m,
        _ => c,
    }
}

fn apply_text_transform(s: &str, transform: &str) -> String {
    match transform {
        "uppercase" => map_case(s, true),
        "lowercase" => map_case(s, false),
        "capitalize" => {
            // The first letter of each word. An apostrophe does not end a
            // word.
            let mut out = String::with_capacity(s.len());
            let mut prev_letter = false;
            for c in s.chars() {
                out.push(if !prev_letter && c.is_alphabetic() {
                    one_char_case(c, true)
                } else {
                    c
                });
                if c != '\'' && c != '\u{2019}' {
                    prev_letter = c.is_alphabetic();
                }
            }
            out
        }
        _ => s.to_string(),
    }
}

fn word_break_mode(s: &ComputedStyle) -> WordBreakMode {
    match (s.word_break.as_str(), s.overflow_wrap.as_str()) {
        ("break-all", _) => WordBreakMode::All,
        ("keep-all", _) => WordBreakMode::KeepAll,
        (_, "break-word") => WordBreakMode::Word,
        (_, "anywhere") => WordBreakMode::Anywhere,
        _ => WordBreakMode::Normal,
    }
}

/// The background, border and padding of an inline box; `None` if it has
/// none.
fn inline_box_style_for(b: &BoxNode) -> Option<Arc<InlineBoxStyle>> {
    let s = &*b.style;
    let bordered = !matches!(s.border_left_style.as_str(), "" | "none" | "hidden");
    let d = InlineBoxStyle {
        background: s.background_color,
        border_color: s.border_left_color,
        border_width_pt: if bordered {
            len_or_zero(s.border_left_width, s.font_size_pt, 0.0).max(0.0)
        } else {
            0.0
        },
        padding_left_pt: len_or_zero(s.padding_left, s.font_size_pt, 0.0),
        padding_right_pt: len_or_zero(s.padding_right, s.font_size_pt, 0.0),
    };
    (d.paints() || d.reserves()).then(|| Arc::new(d))
}

fn font_style(s: &ComputedStyle) -> FontStyle {
    FontStyle {
        bold: s.bold(),
        italic: s.italic,
    }
}

fn is_shrink_to_fit(b: &BoxNode) -> bool {
    b.float != FloatKind::None
        || b.display == DisplayKind::InlineBlock
        || matches!(b.position, PositionKind::Absolute | PositionKind::Fixed)
}

/// The content box that inline content is laid out in, and the float
/// context that narrows its lines.
#[derive(Clone, Copy)]
pub(crate) struct LineArea<'f> {
    pub content_w: f64,
    pub content_top_y: f64,
    pub content_x: f64,
    /// `content_top_y` in the coordinates of the float context.
    pub band_origin_y: f64,
    pub fc: &'f FloatContext,
}

impl<'a> Engine<'a> {
    fn shape(&self, runs: &[Run]) -> Vec<Glyph> {
        inline::shape(&self.faces, runs)
    }

    /// Lays out the inline content of a box as lines. Gives the lines, the
    /// height of the content, and the fragments of the atomic boxes.
    pub(crate) fn layout_inline(
        &mut self,
        b: &'a BoxNode,
        area: LineArea<'_>,
    ) -> (Vec<LineFragment>, f64, Vec<FragId>) {
        let LineArea {
            content_w,
            content_top_y,
            content_x,
            band_origin_y,
            fc,
        } = area;
        let (mut runs, mut atomics) = (Vec::new(), Vec::new());
        self.gather_inline_runs(b, content_w, &mut runs, &mut atomics, None);
        if runs.is_empty() {
            return Default::default();
        }
        let glyphs = self.shape(&runs);
        let s = &*b.style;
        if matches!(s.writing_mode.as_str(), "vertical-rl" | "vertical-lr") {
            return self.layout_inline_vertical(b, &glyphs, area);
        }
        let align = effective_text_align(b);
        let rtl = effective_direction(b) == "rtl";
        let dir = if rtl {
            ParagraphDirection::Rtl
        } else {
            ParagraphDirection::Ltr
        };
        let (_, _, wrap) = white_space_flags(&s.white_space);
        let line_h_guess = self.line_height_guess(b);
        let (cb_left, cb_right) = (content_x, content_x + content_w);
        let indent = text_indent_pt(b, content_w);
        let clamp_at = s.line_clamp;
        let want_ellipsis = s.text_overflow == "ellipsis" && clips(b);

        let mut lines = Vec::new();
        let mut pen_y = content_top_y;
        let mut rest = &glyphs[..];
        let mut line_no = 0;
        while !rest.is_empty() {
            // The limits of this line between the floats.
            let band_y = band_origin_y + (pen_y - content_top_y);
            let mut avail_left = fc.left_edge(band_y, line_h_guess).max(cb_left);
            let avail_right = fc.right_edge(band_y, line_h_guess).min(cb_right);
            let mut avail = avail_right - avail_left;
            if avail < 1.0 {
                let next = fc.next_drop_y(band_y, line_h_guess);
                if next > band_y {
                    pen_y += next - band_y;
                    continue;
                }
                (avail_left, avail) = (content_x, content_w);
            }
            let line_indent = if line_no == 0 { indent } else { 0.0 };
            let line_width = avail - line_indent;
            let (taken, after) = inline::break_next_wrap(rest, line_width, wrap);
            rest = after;
            line_no += 1;
            let mut line_glyphs = taken.to_vec();
            let at_clamp = clamp_at > 0 && line_no >= clamp_at && !rest.is_empty();
            let overflows = want_ellipsis && inline::visible_width(&line_glyphs) > line_width;
            if at_clamp || overflows {
                if let Some(ell) = self.ellipsis_glyph_for(b, &line_glyphs) {
                    if at_clamp {
                        line_glyphs = inline::append_ellipsis(&line_glyphs, line_width, &ell);
                    } else if let Some(cut) =
                        inline::truncate_with_ellipsis(&line_glyphs, line_width, &ell)
                    {
                        line_glyphs = cut;
                    }
                }
            }
            if at_clamp {
                rest = &[];
            }
            let space_count = inline::count_spaces(&line_glyphs);
            let line = inline::make_visual_line(line_glyphs, dir);
            let lh = self.effective_line_height(b, &line);
            let baseline_y = pen_y + ascent_of_line(&line);
            let start_x = if rtl {
                avail_left
            } else {
                avail_left + line_indent
            };
            let p = inline::place(
                align,
                start_x,
                line_width,
                line.width_pt,
                space_count,
                rest.is_empty(),
            );

            let mut emitted = Vec::with_capacity(line.glyphs.len());
            let mut x = p.start_x;
            for g in &line.glyphs {
                if let Some(atom) = &g.atomic {
                    let f = &self.frags.0[atom.reference];
                    let (dx, dy) = (
                        x + atom.margin_left_pt - f.x,
                        baseline_y - atom.baseline_pt - f.y,
                    );
                    self.frags.translate(atom.reference, dx, dy);
                } else if g.outline.is_some()
                    || glyph_has_ink(g)
                    || g.inline_box.as_ref().is_some_and(|b| b.paints())
                    || g.edge != InlineEdge::None
                {
                    emitted.push(GlyphFragment {
                        outline: g.outline.clone(),
                        x: x + g.x_shift_pt,
                        advance_pt: g.advance,
                        size_pt: g.size_pt,
                        color: g.color,
                        underline: g.underline,
                        strike: g.strike,
                        inline_box: g.inline_box.clone(),
                        edge: g.edge,
                        ascent_pt: g.ascent_pt,
                        descent_pt: g.descent_pt,
                        blank: g.outline.is_none(),
                        baseline_shift_pt: g.baseline_shift_pt,
                        face: g.face.clone(),
                        gid: g.gid,
                        runes: g.runes.clone(),
                        ..Default::default()
                    });
                }
                x += g.advance;
                if g.space {
                    x += p.extra_per_space;
                }
            }
            lines.push(LineFragment {
                baseline_y,
                glyphs: Rc::new(emitted),
                vertical: false,
            });
            pen_y += lh;
        }
        (lines, pen_y - content_top_y, atomics)
    }

    /// A vertical writing mode: one line, top to bottom, in the middle of
    /// the content box.
    fn layout_inline_vertical(
        &mut self,
        b: &BoxNode,
        glyphs: &[Glyph],
        area: LineArea<'_>,
    ) -> (Vec<LineFragment>, f64, Vec<FragId>) {
        let LineArea {
            content_w,
            content_top_y,
            content_x,
            band_origin_y,
            fc,
        } = area;
        let s = &*b.style;
        let line = inline::make_line(glyphs.to_vec());
        let baseline_x = content_x + content_w / 2.0;
        let orient = if s.text_orientation.is_empty() {
            "mixed"
        } else {
            s.text_orientation.as_str()
        };
        // An upright first glyph starts below the top by its ascent.
        let upright_first = glyphs
            .first()
            .is_some_and(|g| !inline::glyph_rotation(orient, g.runes.as_slice()).1);
        let leading_inset = if upright_first {
            ascent_of_line(&line)
        } else {
            0.0
        };
        let mut emitted = Vec::new();
        let mut pen_y = leading_inset;
        for g in glyphs {
            if g.hard_break {
                self.warn_once("css-writing-mode-vertical-break", || {
                    "css layout: a hard line break in a vertical writing-mode is not implemented; the text stays on one line".into()
                });
                continue;
            }
            if g.atomic.is_some() {
                self.warn_once("css-writing-mode-vertical-atomic", || {
                    "css layout: an atomic inline box in a vertical writing-mode is not implemented; it is not placed".into()
                });
                continue;
            }
            let (rotate, sideways) = inline::glyph_rotation(orient, g.runes.as_slice());
            let adv = if sideways {
                g.advance
            } else {
                inline::vertical_advance_pt(g)
            };
            let x = if sideways {
                baseline_x - (g.ascent_pt - g.descent_pt) / 2.0
            } else {
                baseline_x
            };
            if g.outline.is_some() || glyph_has_ink(g) {
                emitted.push(GlyphFragment {
                    outline: g.outline.clone(),
                    x,
                    y: pen_y,
                    advance_pt: adv,
                    size_pt: g.size_pt,
                    color: g.color,
                    ascent_pt: g.ascent_pt,
                    descent_pt: g.descent_pt,
                    baseline_shift_pt: g.baseline_shift_pt,
                    face: g.face.clone(),
                    gid: g.gid,
                    runes: g.runes.clone(),
                    rotate,
                    ..Default::default()
                });
            }
            pen_y += adv;
        }
        if glyphs
            .iter()
            .any(|g| g.underline || g.strike || g.inline_box.as_ref().is_some_and(|b| b.paints()))
        {
            self.warn_once("css-writing-mode-vertical-decoration", || {
                "css layout: text-decoration and inline-box decoration in a vertical writing-mode are not implemented; they are not painted".into()
            });
        }
        let height = pen_y - leading_inset;
        if is_shrink_to_fit(b) {
            self.warn_once("css-writing-mode-vertical-shrink-to-fit", || {
                "css layout: a shrink-to-fit box in a vertical writing-mode is sized on the horizontal axis; its cross size is too large".into()
            });
        }
        if fc.left_edge(band_origin_y, height) > content_x
            || fc.right_edge(band_origin_y, height) < content_x + content_w
        {
            self.warn_once("css-writing-mode-vertical-float", || {
                "css layout: a float intruding on a vertical writing-mode line is not avoided; the text overlaps it".into()
            });
        }
        // The used content height of the box, if it is definite: the
        // containing block height of its content.
        if let Some(limit) = self.cb_height.filter(|&h| h > 0.0 && height > h) {
            self.warn_once("css-writing-mode-vertical-overflow", || {
                format!(
                    "css layout: a vertical writing-mode run of {height:.0}pt overflows its {limit:.0}pt block extent; vertical line wrapping is not implemented"
                )
            });
        }
        (
            vec![LineFragment {
                baseline_y: content_top_y,
                glyphs: Rc::new(emitted),
                vertical: true,
            }],
            height,
            Vec::new(),
        )
    }

    /// The height of a line before its layout, for the float queries.
    fn line_height_guess(&self, b: &BoxNode) -> f64 {
        let own = (b.style.line_height, b.style.font_size_pt);
        let (lh, fs) = if is_anonymous(b) {
            first_inline_line_height(b).unwrap_or(own)
        } else {
            own
        };
        match lh.unit {
            LengthUnit::Px | LengthUnit::Pt => lh.value,
            LengthUnit::Em => lh.value * fs,
            _ => (if fs <= 0.0 { 12.0 } else { fs }) * DEFAULT_LINE_MULT,
        }
    }

    fn effective_line_height(&self, b: &BoxNode, line: &Line) -> f64 {
        let s = &*b.style;
        let h = if !is_anonymous(b) {
            resolve_line_height(s.line_height, s.font_size_pt, line)
        } else if let Some((lh, fs)) = first_inline_line_height(b) {
            resolve_line_height(lh, fs, line)
        } else {
            auto_line_height(line)
        };
        let min = match s.line_height_min.unit {
            LengthUnit::Px | LengthUnit::Pt => s.line_height_min.value,
            LengthUnit::Em => s.line_height_min.value * s.font_size_pt,
            _ => 0.0,
        };
        h.max(min).max(line.atom_ascent_pt + line.atom_descent_pt)
    }

    /// The ellipsis glyph for a line: in the font of the box, at the size
    /// and colour of the last glyph with ink.
    fn ellipsis_glyph_for(&self, b: &BoxNode, line: &[Glyph]) -> Option<Glyph> {
        let s = &*b.style;
        let mut color = s.color;
        if color.a == 0 {
            color.a = 0xff;
        }
        let last_ink = line
            .iter()
            .rev()
            .find(|g| g.outline.is_some() && g.size_pt > 0.0);
        let (size, color) = last_ink.map_or((s.font_size_pt, color), |g| (g.size_pt, g.color));
        if size <= 0.0 {
            return None;
        }
        inline::shape_ellipsis(&self.faces, &s.font_family, font_style(s), size, color)
    }

    /// Collects the runs of the inline content of a box. An atomic box (a
    /// replaced element, an inline-block) is laid out here; its fragment
    /// goes to `atomics`.
    pub(crate) fn gather_inline_runs(
        &mut self,
        b: &'a BoxNode,
        content_w: f64,
        runs: &mut Vec<Run>,
        atomics: &mut Vec<FragId>,
        inline_box: Option<&Arc<InlineBoxStyle>>,
    ) {
        for child in &b.children {
            let s = &*child.style;
            let atomic_display = matches!(
                child.display,
                DisplayKind::InlineBlock | DisplayKind::InlineFlex | DisplayKind::InlineGrid
            );
            if child.kind == BoxKind::Text {
                runs.push(Run {
                    text: apply_text_transform(&child.text, &s.text_transform),
                    family: s.font_family.to_string(),
                    bold: s.bold(),
                    italic: s.italic,
                    size_pt: s.font_size_pt,
                    color: s.color,
                    white_space: s.white_space.to_string(),
                    word_break: word_break_mode(s),
                    letter_spacing_pt: len_or_zero(s.letter_spacing, s.font_size_pt, 0.0),
                    word_spacing_pt: len_or_zero(s.word_spacing, s.font_size_pt, 0.0),
                    underline: s.text_decoration_line == "underline",
                    strike: s.text_decoration_line == "line-through",
                    inline_box: inline_box.cloned(),
                    baseline_shift_pt: match s.vertical_align.as_str() {
                        "super" => s.font_size_pt * 0.33,
                        "sub" => -s.font_size_pt * 0.20,
                        _ => 0.0,
                    },
                    ..Default::default()
                });
            } else if child.kind == BoxKind::Replaced {
                let (w, h) = self.replaced_used_size(child, content_w);
                let frag = self.replaced_fragment(child, w, h, 0.0, 0.0, content_w);
                atomics.push(frag);
                runs.push(self.atomic_run_for(child, frag, content_w));
            } else if atomic_display {
                let cb_width = if child.display == DisplayKind::InlineBlock {
                    self.inline_block_cb_width(child, content_w)
                } else {
                    content_w
                };
                let mut pos_ctx = PositionedContext::default();
                let mut fc = FloatContext::new(0.0, cb_width);
                let flow = FlowCtx::page(&mut fc, &mut pos_ctx);
                let res = self.layout_block(child, cb_width, 0.0, 0.0, 0.0, flow);
                self.resolve_absolute(&mut pos_ctx, res.frag, cb_width, 0.0);
                atomics.push(res.frag);
                runs.push(self.atomic_run_for(child, res.frag, cb_width));
            } else if matches!(child.kind, BoxKind::Inline | BoxKind::AnonInline) {
                let own = inline_box_style_for(child);
                self.warn_relative_inline(child, content_w);
                let edge_run = |style: &Arc<InlineBoxStyle>, edge: InlineEdge| Run {
                    family: s.font_family.to_string(),
                    bold: s.bold(),
                    italic: s.italic,
                    size_pt: s.font_size_pt,
                    inline_box: Some(style.clone()),
                    inline_box_edge: edge,
                    ..Default::default()
                };
                let reserving = own.as_ref().filter(|d| d.reserves());
                if let Some(d) = reserving {
                    runs.push(edge_run(d, InlineEdge::Lead));
                }
                self.gather_inline_runs(
                    child,
                    content_w,
                    runs,
                    atomics,
                    own.as_ref().or(inline_box),
                );
                if let Some(d) = reserving {
                    runs.push(edge_run(d, InlineEdge::Trail));
                }
            } else {
                self.log("css layout: unexpected non-inline child in inline formatting context; skipping");
            }
        }
    }

    fn warn_relative_inline(&mut self, b: &BoxNode, cb_w: f64) {
        if b.position != PositionKind::Relative {
            return;
        }
        let (dx, dy) = relative_offset(b, cb_w, self.cb_height);
        if dx != 0.0 || dy != 0.0 {
            self.warn_once("rel-inline-box", || {
                format!(
                    "css layout: position:relative on a non-replaced inline box is not supported; the box keeps its in-flow position (offset {dx}pt,{dy}pt ignored)"
                )
            });
        }
    }

    /// The width of the containing block that gives an inline-block with
    /// an `auto` width its shrink-to-fit width.
    fn inline_block_cb_width(&mut self, b: &'a BoxNode, parent_content_w: f64) -> f64 {
        if !is_auto(b.style.width) {
            return parent_content_w;
        }
        let ed = used_edges(b, parent_content_w);
        let horiz = ed.ml + ed.mr + ed.insets_x();
        let avail = (parent_content_w - horiz).max(0.0);
        let (max_c, min_c) = (self.measure_max_content(b), self.measure_min_content(b));
        avail.max(min_c).min(max_c).max(0.0) + horiz
    }

    /// The run of an atomic box. Its baseline is its last line, or its
    /// bottom for a box with no line and for a box that clips.
    fn atomic_run_for(&self, b: &BoxNode, frag: FragId, basis: f64) -> Run {
        let ed = used_edges(b, basis);
        let f = &self.frags.0[frag];
        let last_line = if clips(b) {
            None
        } else {
            self.frags.last_in_flow_baseline(frag)
        };
        Run {
            atomic: Some(Arc::new(AtomicItem {
                width_pt: ed.ml + f.w + ed.mr,
                height_pt: f.h,
                margin_left_pt: ed.ml,
                baseline_pt: last_line.map_or(f.h, |y| y - f.y),
                reference: frag,
            })),
            ..Default::default()
        }
    }

    pub(crate) fn measure_max_content(&mut self, b: &'a BoxNode) -> f64 {
        self.measure_content(b, true)
    }

    pub(crate) fn measure_min_content(&mut self, b: &'a BoxNode) -> f64 {
        self.measure_content(b, false)
    }

    /// The max-content or the min-content width of the content of a box.
    fn measure_content(&mut self, b: &'a BoxNode, want_max: bool) -> f64 {
        let key = b as *const BoxNode;
        let cached = self.measures.get(&key).copied().unwrap_or_default();
        if let Some(w) = if want_max { cached.max } else { cached.min } {
            return w;
        }
        let w = self.measure_content_uncached(b, want_max);
        let entry = self.measures.entry(key).or_default();
        *(if want_max {
            &mut entry.max
        } else {
            &mut entry.min
        }) = Some(w);
        w
    }

    fn measure_content_uncached(&mut self, b: &'a BoxNode, want_max: bool) -> f64 {
        if let Some(w) = specified_fixed_width(b) {
            return w;
        }
        if b.kind == BoxKind::Replaced {
            return self.replaced_used_size(b, 0.0).0;
        }
        if b.formatting != crate::boxtree::FormattingContext::Inline {
            let widths = b
                .children
                .iter()
                .map(|c| self.measure_content(c, want_max) + horizontal_edges(c));
            return widths.fold(0.0, f64::max);
        }
        // This lays out the atomic boxes too; their fragments are not used.
        let (mut runs, mut atomics) = (Vec::new(), Vec::new());
        self.gather_inline_runs(b, 1e9, &mut runs, &mut atomics, None);
        if runs.is_empty() {
            return 0.0;
        }
        let mut glyphs = self.shape(&runs);
        if want_max {
            return inline::visible_width(&glyphs);
        }
        // A break mode that does not make the min-content width smaller
        // (`break-word`) is off for this measure.
        for g in &mut glyphs {
            if !g.word_break.affects_min_content() {
                g.word_break = WordBreakMode::Normal;
            }
        }
        let mut widest = 0.0f64;
        let mut rest = &glyphs[..];
        while !rest.is_empty() {
            let (mut line, mut after) = inline::break_next(rest, 0.0);
            if line.is_empty() {
                // An empty line before a break drops the space at the
                // break; the glyphs after it are measured from the start
                // of the next line. With no progress, one glyph makes the
                // line.
                if after.len() < rest.len() {
                    rest = after;
                    continue;
                }
                (line, after) = rest.split_at(1);
            }
            widest = widest.max(inline::visible_width(line));
            rest = after;
        }
        widest
    }
}
