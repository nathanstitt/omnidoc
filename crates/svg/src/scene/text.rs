//! The characters of a `text` element, with the style and the position
//! attributes of each. The glyphs are laid out when
//! the scene is drawn.

use std::collections::HashMap;
use std::sync::Arc;

use omnidoc_render::Path;

use super::builder::{fragment_id, SceneBuilder};
use super::{ClipPath, GradientPaint, Mask, PatternPaint, Text, TextChar, TextLength};
use crate::cascade::CascadeCtx;
use crate::doc::{Content, ElId, Element};
use crate::geom::{parse_length, parse_number_list};
use crate::style::{parse_font_rel_length, Style, MAX_SPACING_PT};

/// The largest depth of `tspan` elements.
const MAX_TSPAN_DEPTH: usize = 64;
/// The largest number of characters of one `text` element.
const MAX_TEXT_CHARS: usize = 200_000;

type Clip = Option<Arc<ClipPath>>;
type MaskRef = Option<Arc<Mask>>;

impl<'a> SceneBuilder<'a> {
    /// The text node of a `text` element with the style `st`. `None` if the
    /// element has no character, is not visible, or has a filter that does
    /// not resolve.
    pub(super) fn build_text(
        &mut self,
        id: ElId,
        st: Style,
        ctx: &CascadeCtx<'a>,
    ) -> Option<Box<Text>> {
        if !st.visible {
            return None;
        }
        let st = Arc::new(
            st.rebase_decorations()
                .reset_baselines()
                .in_viewport(self.vp.diag()),
        );
        let el = self.el(id);
        let mut tb = TextBuilder {
            b: self,
            ctx: *ctx,
            chars: Vec::new(),
            collapsed: Vec::new(),
            lists: Vec::new(),
            lengths: Vec::new(),
            pending: None,
            saw_ink: false,
            truncated: false,
        };
        tb.walk(id, &st, xml_space_of(el, false), 0, None, None);
        tb.drop_trailing_space();
        if tb.chars.is_empty() {
            return None;
        }
        let anchors = tb.resolve_positions();
        tb.resolve_text_paints();
        let lengths = tb.trim_lengths();
        let chars = tb.chars;

        let mut t = Box::new(Text {
            m: self.element_transform(id),
            chars,
            anchors,
            lengths,
            clip_path: None,
            mask: None,
            opacity: st.opacity,
            filter: None,
        });
        if !st.clip_path_ref.is_empty() {
            t.clip_path = self.resolve_clip_path_ref(&st.clip_path_ref);
        }
        if !st.mask_ref.is_empty() {
            t.mask = self.resolve_mask_ref(&st.mask_ref);
        }
        if !st.filter_ref.is_empty() {
            t.filter = self.resolve_filter_ref(&st.filter_ref, id, &st)?;
        }
        Some(t)
    }
}

/// A white space character that is not yet a character of the text: it
/// becomes one space if more text follows.
struct PendingSpace {
    style: Arc<Style>,
    clip: Clip,
    mask: MaskRef,
}

/// The position lists of one element, for the characters `start..end`.
struct CharRangeLists {
    start: usize,
    end: usize,
    x: Vec<f64>,
    y: Vec<f64>,
    dx: Vec<f64>,
    dy: Vec<f64>,
    rotate: Option<Vec<f64>>,
}

struct TextBuilder<'b, 'a> {
    b: &'b mut SceneBuilder<'a>,
    ctx: CascadeCtx<'a>,
    chars: Vec<TextChar>,
    /// For each character: it is a space that replaces a run of white
    /// space.
    collapsed: Vec<bool>,
    lists: Vec<CharRangeLists>,
    lengths: Vec<TextLength>,
    pending: Option<PendingSpace>,
    /// A character that is not white space was read.
    saw_ink: bool,
    truncated: bool,
}

impl<'a> TextBuilder<'_, 'a> {
    fn walk(
        &mut self,
        id: ElId,
        st: &Arc<Style>,
        preserve_space: bool,
        depth: usize,
        mut clip: Clip,
        mut mask: MaskRef,
    ) {
        if depth > MAX_TSPAN_DEPTH {
            self.b.warn_once_msg(
                "text-depth",
                "svg: <tspan> nesting exceeded 64 levels; deeper content was dropped",
            );
            return;
        }
        if !st.clip_path_ref.is_empty() {
            clip = self.b.resolve_clip_path_ref(&st.clip_path_ref);
        }
        if !st.mask_ref.is_empty() {
            mask = self.b.resolve_mask_ref(&st.mask_ref);
        }
        let el = self.b.el(id);
        let start = self.chars.len();
        for c in &el.content {
            if self.truncated {
                break;
            }
            let kid_id = match c {
                Content::Text(text) => {
                    self.append_text(text, st, preserve_space, &clip, &mask);
                    continue;
                }
                Content::Element(kid) => *kid,
            };
            let kid = self.b.el(kid_id);
            if !kid.is_svg() {
                continue;
            }
            self.flush_pending_space();
            match kid.local.as_str() {
                "tref" => {
                    self.b.warn_once("tref");
                    continue;
                }
                "title" | "desc" | "metadata" => continue,
                "textPath" => self.b.warn_once_msg(
                    "textPath",
                    "svg: <textPath> not yet supported; rendering its text on a straight baseline",
                ),
                _ => {}
            }
            // `tspan`, `textPath`, and an element that is not known.
            let kid_style = st.apply(kid_id, &self.ctx).in_viewport(self.b.vp.diag());
            if kid_style.display {
                self.walk(
                    kid_id,
                    &Arc::new(kid_style),
                    xml_space_of(kid, preserve_space),
                    depth + 1,
                    clip.clone(),
                    mask.clone(),
                );
            }
        }
        let end = self.chars.len();
        self.record_lists(el, start, end);
        self.record_text_length(el, st, start, end);
    }

    fn record_text_length(&mut self, el: &Element, st: &Style, start: usize, end: usize) {
        let Some(raw) = el.attr("textLength").filter(|_| end > start) else {
            return;
        };
        let target = match parse_font_rel_length(raw, st.font_size_pt) {
            Some(v) if v >= 0.0 => v.min(MAX_SPACING_PT),
            Some(_) => {
                crate::warn(&format!(
                    "svg: ignoring textLength={raw:?}: negative lengths are invalid"
                ));
                return;
            }
            None => {
                crate::warn(&format!("svg: ignoring textLength={raw:?}: unparseable"));
                return;
            }
        };
        self.lengths.push(TextLength {
            start,
            end,
            target,
            glyphs: el.attr("lengthAdjust").map(str::trim) == Some("spacingAndGlyphs"),
        });
    }

    /// The lengths with the outermost element first, limited to the
    /// characters that stay.
    fn trim_lengths(&self) -> Vec<TextLength> {
        let n = self.chars.len();
        self.lengths
            .iter()
            .rev()
            .map(|l| TextLength {
                end: l.end.min(n),
                ..*l
            })
            .filter(|l| l.start < l.end)
            .collect()
    }

    fn record_lists(&mut self, el: &Element, start: usize, end: usize) {
        let lists = CharRangeLists {
            start,
            end,
            x: text_coord_list(el, "x"),
            y: text_coord_list(el, "y"),
            dx: text_coord_list(el, "dx"),
            dy: text_coord_list(el, "dy"),
            rotate: el.attr("rotate").and_then(parse_number_list),
        };
        let empty = lists.x.is_empty()
            && lists.y.is_empty()
            && lists.dx.is_empty()
            && lists.dy.is_empty()
            && lists.rotate.is_none();
        if !empty {
            self.lists.push(lists);
        }
    }

    fn append_text(
        &mut self,
        s: &str,
        st: &Arc<Style>,
        preserve_space: bool,
        clip: &Clip,
        mask: &MaskRef,
    ) {
        for r in s.chars() {
            if self.truncated {
                return;
            }
            if matches!(r, ' ' | '\t' | '\r' | '\n') {
                if preserve_space {
                    self.emit(' ', st, clip, mask, false);
                } else if self.saw_ink {
                    // White space before the first character is dropped.
                    self.pending = Some(PendingSpace {
                        style: st.clone(),
                        clip: clip.clone(),
                        mask: mask.clone(),
                    });
                }
                continue;
            }
            self.flush_pending_space();
            if self.truncated {
                return;
            }
            self.saw_ink = true;
            self.emit(r, st, clip, mask, false);
        }
    }

    /// Makes the pending white space one space, if the text does not end
    /// with a space.
    fn flush_pending_space(&mut self) {
        let Some(p) = self.pending.take() else {
            return;
        };
        if !self.ends_with_space() {
            self.emit(' ', &p.style, &p.clip, &p.mask, true);
        }
    }

    fn ends_with_space(&self) -> bool {
        self.chars.last().is_some_and(|c| c.r == ' ')
    }

    /// Removes the collapsed spaces at the end of the text.
    fn drop_trailing_space(&mut self) {
        self.pending = None;
        while self.chars.last().is_some_and(|c| c.r == ' ') && self.collapsed.last() == Some(&true)
        {
            self.chars.pop();
            self.collapsed.pop();
        }
    }

    fn emit(&mut self, r: char, st: &Arc<Style>, clip: &Clip, mask: &MaskRef, collapsed: bool) {
        if self.chars.len() >= MAX_TEXT_CHARS {
            if !self.truncated {
                self.truncated = true;
                self.b.warn_once_msg(
                    "text-budget",
                    "svg: <text> character budget exhausted; remaining characters were dropped",
                );
            }
            return;
        }
        self.chars.push(TextChar {
            r,
            style: st.clone(),
            fill_gradient: None,
            stroke_gradient: None,
            fill_pattern: None,
            stroke_pattern: None,
            abs_x: 0.0,
            abs_y: 0.0,
            has_abs_x: false,
            has_abs_y: false,
            dx: 0.0,
            dy: 0.0,
            clip_path: clip.clone(),
            mask: mask.clone(),
            rotate_deg: 0.0,
        });
        self.collapsed.push(collapsed);
    }

    /// Resolves the paint servers of the characters against an estimate of
    /// the bounding box of the text: the glyphs are not laid out yet.
    fn resolve_text_paints(&mut self) {
        let origin_x = self
            .chars
            .iter()
            .find(|c| c.has_abs_x)
            .map_or(0.0, |c| c.abs_x);
        let origin_y = self
            .chars
            .iter()
            .find(|c| c.has_abs_y)
            .map_or(0.0, |c| c.abs_y);
        let max_size = self
            .chars
            .iter()
            .map(|c| c.style.font_size_pt)
            .fold(0.0, |a: f64, s| if s > a { s } else { a });
        let advance = self.chars.len() as f64 * max_size * 0.5;
        let bbox = text_bbox(origin_x, origin_y, advance, max_size);

        type Paints = (Option<Arc<GradientPaint>>, Option<Arc<PatternPaint>>);
        let mut memo: HashMap<(String, String), (Paints, Paints)> = HashMap::new();
        for c in &mut self.chars {
            let (fill, stroke) = (&c.style.fill_server, &c.style.stroke_server);
            if fill.is_empty() && stroke.is_empty() {
                continue;
            }
            let (fill_paint, stroke_paint) = memo
                .entry((fill.clone(), stroke.clone()))
                .or_insert_with(|| {
                    let mut resolve = |server: &str| match fragment_id(server) {
                        Some(id) => self.b.resolve_paint(id, &bbox),
                        None => (None, None),
                    };
                    (resolve(fill), resolve(stroke))
                })
                .clone();
            (c.fill_gradient, c.fill_pattern) = fill_paint;
            (c.stroke_gradient, c.stroke_pattern) = stroke_paint;
        }
    }

    /// Gives each character its values from the position lists; a list of
    /// an inner element replaces that of an outer one. The result is the
    /// indices of the characters that start a text chunk.
    fn resolve_positions(&mut self) -> Vec<usize> {
        // An inner element is before its ancestors in `lists`, so the walk
        // from the end applies the ancestors first.
        for l in self.lists.iter().rev() {
            let end = l.end.min(self.chars.len());
            let range = self.chars.get_mut(l.start..end).unwrap_or_default();
            for (k, c) in range.iter_mut().enumerate() {
                if let Some(&v) = l.x.get(k) {
                    (c.abs_x, c.has_abs_x) = (v, true);
                }
                if let Some(&v) = l.y.get(k) {
                    (c.abs_y, c.has_abs_y) = (v, true);
                }
                if let Some(&v) = l.dx.get(k) {
                    c.dx = v;
                }
                if let Some(&v) = l.dy.get(k) {
                    c.dy = v;
                }
                // The last angle applies to the characters after the list.
                if let Some(&v) = l.rotate.as_ref().and_then(|r| r.get(k).or(r.last())) {
                    c.rotate_deg = v;
                }
            }
        }
        (0..self.chars.len())
            .filter(|&i| i == 0 || self.chars[i].has_abs_x || self.chars[i].has_abs_y)
            .collect()
    }
}

/// A list of lengths (`x`, `y`, `dx`, `dy`). Empty if the attribute is
/// absent or if one value does not parse.
fn text_coord_list(el: &Element, name: &str) -> Vec<f64> {
    let Some(raw) = el.attr(name) else {
        return Vec::new();
    };
    raw.split([',', ' ', '\t', '\n', '\r', '\x0c'])
        .filter(|f| !f.is_empty())
        .take(MAX_TEXT_CHARS)
        .map(|f| parse_length(f, 0.0))
        .collect::<Option<Vec<f64>>>()
        .unwrap_or_default()
}

/// An estimate of the box of a line of text: 0.8 em above the baseline and
/// 0.2 em below.
fn text_bbox(origin_x: f64, origin_y: f64, advance: f64, size_pt: f64) -> Path {
    let advance = if advance <= 0.0 { size_pt } else { advance };
    let mut p = Path::default();
    p.move_to(origin_x, origin_y - size_pt * 0.8);
    p.line_to(origin_x + advance, origin_y - size_pt * 0.8);
    p.line_to(origin_x + advance, origin_y + size_pt * 0.2);
    p.line_to(origin_x, origin_y + size_pt * 0.2);
    p.close();
    p
}

/// `xml:space` of an element: `preserve` keeps the white space.
fn xml_space_of(el: &Element, inherited: bool) -> bool {
    match el.attr("xml:space").map(str::trim) {
        Some("preserve") => true,
        Some("default") => false,
        _ => inherited,
    }
}
