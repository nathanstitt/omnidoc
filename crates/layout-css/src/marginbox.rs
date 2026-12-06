//! Page margin boxes and running elements. Port of Go `marginbox.go` and
//! `runningelement.go`.

use std::collections::{BTreeMap, HashMap};

use omnidoc_css::{
    compute_margin_box, format_counter, unquote, ComputedStyle, Declaration, MarginBoxSlot,
};
use omnidoc_inline::{self as inline, Align, Run};
use omnidoc_layout::{GlyphItem, Item};
use omnidoc_render::Rgba8;

use crate::boxtree::BoxNode;
use crate::engine::Engine;
use crate::geom::Rect;
use crate::paginate::{PageGeom, PageStrings};

/// The name of `element(name)`, as written (a custom ident is
/// case-sensitive); `None` for other content.
fn margin_element_name(content: &str) -> Option<String> {
    let name = content
        .trim()
        .strip_prefix("element(")?
        .strip_suffix(')')?
        .trim();
    (!name.is_empty()).then(|| name.to_string())
}

/// The components of a `content` value: strings and functions.
fn split_content_components(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let (mut start, mut depth, mut quote, mut escaped) = (0usize, 0i32, 0u8, false);
    let mut flush = |from: &mut usize, to: usize| {
        if to > *from {
            out.push(&s[*from..to]);
        }
        *from = to;
    };
    for (i, c) in s.bytes().enumerate() {
        if quote != 0 {
            // A backslash escapes the next character, also a quote.
            if escaped {
                escaped = false;
            } else if c == b'\\' {
                escaped = true;
            } else if c == quote {
                quote = 0;
                flush(&mut start, i + 1);
            }
        } else if c == b'"' || c == b'\'' {
            flush(&mut start, i);
            quote = c;
        } else if c == b'(' {
            depth += 1;
        } else if c == b')' {
            depth -= 1;
            if depth == 0 {
                flush(&mut start, i + 1);
            }
        } else if matches!(c, b' ' | b'\t' | b'\n') && depth == 0 {
            flush(&mut start, i);
            start = i + 1;
        }
    }
    flush(&mut start, s.len());
    out
}

/// The text of the `content` of a margin box: strings, `counter(page)`,
/// `counter(pages)` and `string(name)`.
pub(crate) fn resolve_margin_content(
    content: &str,
    page: i64,
    pages: i64,
    strings: &PageStrings,
) -> String {
    let content = content.trim();
    if matches!(content, "" | "normal" | "none") {
        return String::new();
    }
    // The arguments of a function: the first, and the rest after a comma.
    let args = |comp: &'_ str, prefix: &str| -> (String, Option<String>) {
        let inner = comp[prefix.len()..]
            .strip_suffix(')')
            .unwrap_or(&comp[prefix.len()..]);
        match inner.split_once(',') {
            Some((a, b)) => (a.trim().to_string(), Some(b.trim().to_string())),
            None => (inner.trim().to_string(), None),
        }
    };
    let mut out = String::new();
    for comp in split_content_components(content) {
        if comp.starts_with(['"', '\'']) {
            out.push_str(&unquote(comp));
        } else if comp.starts_with("counter(") {
            let (name, style) = args(comp, "counter(");
            let style = style.filter(|s| !s.is_empty()).unwrap_or("decimal".into());
            match name.as_str() {
                "page" => out.push_str(&format_counter(page, &style)),
                "pages" => out.push_str(&format_counter(pages, &style)),
                _ => {}
            }
        } else if comp.starts_with("string(") {
            let (name, keyword) = args(comp, "string(");
            let keyword = keyword.map(|k| k.to_ascii_lowercase()).unwrap_or_default();
            out.push_str(strings.value(&name, &keyword));
        }
    }
    out
}

/// The band of a slot: the whole side of the page for an edge slot, the
/// corner for a corner slot.
fn margin_box_rect(slot: MarginBoxSlot, g: &PageGeom) -> Rect {
    use MarginBoxSlot::*;
    let (mt, ml) = (g.margin_t, g.margin_l);
    let (mr, mb) = (
        g.page_w - g.margin_l - g.content_w,
        g.page_h - g.margin_t - g.content_h,
    );
    let (cw, ch) = (g.content_w, g.content_h);
    let (right, bottom) = (g.page_w - mr, g.page_h - mb);
    let (x, y, w, h) = match slot {
        TopLeft | TopCenter | TopRight => (ml, 0.0, cw, mt),
        BottomLeft | BottomCenter | BottomRight => (ml, bottom, cw, mb),
        LeftTop | LeftMiddle | LeftBottom => (0.0, mt, ml, ch),
        RightTop | RightMiddle | RightBottom => (right, mt, mr, ch),
        TopLeftCorner => (0.0, 0.0, ml, mt),
        TopRightCorner => (right, 0.0, mr, mt),
        BottomLeftCorner => (0.0, bottom, ml, mb),
        BottomRightCorner => (right, bottom, mr, mb),
    };
    Rect { x, y, w, h }
}

/// Where a slot is on its side.
#[derive(PartialEq)]
enum Along {
    Lead,
    Center,
    Trail,
}

/// The rectangle of a text box: its part of the band, as wide as its text
/// (`extent`; 0 or less for the whole band).
fn margin_box_rect_shared(slot: MarginBoxSlot, g: &PageGeom, extent: f64) -> Rect {
    use MarginBoxSlot::*;
    let band = margin_box_rect(slot, g);
    let (along, horizontal) = match slot {
        TopLeft | BottomLeft => (Along::Lead, true),
        TopCenter | BottomCenter => (Along::Center, true),
        TopRight | BottomRight => (Along::Trail, true),
        LeftTop | RightTop => (Along::Lead, false),
        LeftMiddle | RightMiddle => (Along::Center, false),
        LeftBottom | RightBottom => (Along::Trail, false),
        _ => return band,
    };
    let (start, size) = if horizontal {
        (band.x, band.w)
    } else {
        (band.y, band.h)
    };
    let used = if extent <= 0.0 { size } else { extent };
    let at = match along {
        Along::Lead => start,
        Along::Center => start + (size - used) / 2.0,
        Along::Trail => start + size - used,
    };
    if horizontal {
        Rect {
            x: at,
            w: used,
            ..band
        }
    } else {
        Rect {
            y: at,
            h: used,
            ..band
        }
    }
}

impl<'a> Engine<'a> {
    /// Takes the font and the colour of the root box for the margin boxes.
    pub(crate) fn set_margin_base(&mut self, root: &BoxNode) {
        let s = &*root.style;
        let mut base = default_margin_style();
        if !s.font_family.is_empty() {
            base.font_family = s.font_family.clone();
        }
        if s.font_size_pt > 0.0 {
            base.font_size_pt = s.font_size_pt;
        }
        (base.font_weight, base.italic) = (s.font_weight, s.italic);
        if s.color.a != 0 {
            base.color = s.color;
        }
        self.margin_base = Some(base);
    }

    fn margin_run(&self, text: &str, decls: &[Declaration]) -> (Run, ComputedStyle) {
        let base = self
            .margin_base
            .clone()
            .unwrap_or_else(default_margin_style);
        let cs = compute_margin_box(decls, &base);
        let run = Run {
            text: text.to_string(),
            family: cs.font_family.to_string(),
            bold: cs.bold(),
            italic: cs.italic,
            size_pt: cs.font_size_pt,
            color: cs.color,
            ..Default::default()
        };
        (run, cs)
    }

    fn shape_one(&self, run: Run) -> Vec<inline::Glyph> {
        inline::shape(&self.faces, &[run])
    }

    /// Appends the margin boxes of a page: text, or a running element.
    pub(crate) fn append_margin_boxes(
        &mut self,
        items: &mut Vec<Item>,
        g: &PageGeom,
        page_index: usize,
        page_count: usize,
        strings: &PageStrings,
        running: Option<&'a BTreeMap<String, BoxNode>>,
    ) {
        if !g.used.has_rule || g.used.margin_boxes.is_empty() {
            return;
        }
        enum Content<'a> {
            Text(String),
            Element(&'a BoxNode),
        }
        // The width of the text of each slot, then the boxes.
        let mut boxes = Vec::new();
        let mut widths: HashMap<MarginBoxSlot, f64> = HashMap::new();
        for mb in &g.used.margin_boxes {
            if let Some(name) = margin_element_name(&mb.content) {
                if let Some(node) = running.and_then(|r| r.get(&name)) {
                    boxes.push((mb, Content::Element(node)));
                }
                continue;
            }
            let text = resolve_margin_content(
                &mb.content,
                page_index as i64 + 1,
                page_count as i64,
                strings,
            );
            if text.is_empty() {
                continue;
            }
            let glyphs = self.shape_one(self.margin_run(&text, &mb.decls).0);
            let width = if glyphs.is_empty() {
                0.0
            } else {
                inline::make_line(glyphs).width_pt
            };
            widths.insert(mb.slot, width);
            boxes.push((mb, Content::Text(text)));
        }
        for (mb, content) in boxes {
            match content {
                Content::Element(node) => {
                    let r = margin_box_rect(mb.slot, g);
                    if r.w > 0.0 && r.h > 0.0 {
                        self.place_running_element(items, node, r);
                    }
                }
                Content::Text(text) => {
                    let r = margin_box_rect_shared(
                        mb.slot,
                        g,
                        widths.get(&mb.slot).copied().unwrap_or(0.0),
                    );
                    if r.w > 0.0 && r.h > 0.0 {
                        self.append_margin_text(items, &text, &mb.decls, r);
                    }
                }
            }
        }
    }

    /// One line of text in a rectangle: at the middle of its height, with
    /// the `text-align` of the box.
    fn append_margin_text(
        &self,
        items: &mut Vec<Item>,
        text: &str,
        decls: &[Declaration],
        r: Rect,
    ) {
        let (run, cs) = self.margin_run(text, decls);
        let glyphs = self.shape_one(run);
        if glyphs.is_empty() {
            return;
        }
        let line = inline::make_line(glyphs);
        let align = match cs.text_align.as_str() {
            "right" | "end" => Align::Right,
            "center" => Align::Center,
            "justify" => Align::Justify,
            _ => Align::Left,
        };
        let p = inline::place(
            align,
            r.x,
            r.w,
            line.width_pt,
            inline::count_spaces(&line.glyphs),
            true,
        );
        let ascent = line.ascent_pt.max(line.atom_ascent_pt);
        let baseline_y = r.y + (r.h - (line.ascent_pt + line.descent_pt)) / 2.0 + ascent;
        let mut x = p.start_x;
        for glyph in &line.glyphs {
            if glyph.outline.is_some() {
                items.push(Item::Glyph(GlyphItem {
                    outline: glyph.outline.clone(),
                    x_pt: x + glyph.x_shift_pt,
                    y_pt: baseline_y - glyph.baseline_shift_pt,
                    size_pt: glyph.size_pt,
                    color: glyph.color,
                    face: glyph.face.clone(),
                    gid: glyph.gid,
                    runes: glyph.runes.clone(),
                    rotate: 0.0,
                }));
            }
            x += glyph.advance;
            if glyph.space {
                x += p.extra_per_space;
            }
        }
    }

    /// Lays out a running element at the width of a rectangle and paints
    /// it at the middle of the rectangle.
    fn place_running_element(&mut self, items: &mut Vec<Item>, node: &'a BoxNode, r: Rect) {
        // The margin box is the containing block of the running element.
        let icb = self.icb_height.replace(r.h);
        let frag = self.layout_tree(node, r.w);
        self.icb_height = icb;
        let f = self.fr(frag);
        let x = if f.w < r.w {
            r.x + (r.w - f.w) / 2.0
        } else {
            r.x
        };
        let y = if f.h < r.h {
            r.y + (r.h - f.h) / 2.0
        } else {
            r.y
        };
        let (fx, fy) = (f.x, f.y);
        self.frags.translate(frag, x - fx, y - fy);
        self.frags.append_items(frag, items);
    }
}

/// The style of a margin box when the root gives none: 11 point serif,
/// black, left.
fn default_margin_style() -> ComputedStyle {
    ComputedStyle {
        font_family: "serif".into(),
        font_size_pt: 11.0,
        color: Rgba8::new(0, 0, 0, 255),
        text_align: "left".into(),
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Go TestResolveMarginContent and TestSplitContentComponents.
    #[test]
    fn margin_content() {
        let strings = PageStrings::default();
        let text = |c: &str| resolve_margin_content(c, 3, 12, &strings);
        assert_eq!(
            text(r#""Page " counter(page) " of " counter(pages)"#),
            "Page 3 of 12"
        );
        assert_eq!(text("counter(page, lower-roman)"), "iii");
        assert_eq!(text("'a b'\"c\""), "a bc");
        // Escapes in strings (CSS Syntax 3 §4.3.5).
        assert_eq!(text("'a\\'b' \"c\\\\\" \"\\201C\""), "a'bc\\\u{201C}");
        assert_eq!(text("normal"), "");
        assert_eq!(text("counter(other) string(title)"), "");
        assert_eq!(
            split_content_components("\"a b\" counter( page , x ) y"),
            ["\"a b\"", "counter( page , x )", "y"]
        );
        assert_eq!(
            margin_element_name(" element( Header ) "),
            Some("Header".into())
        );
        // A string name is a custom ident: case-sensitive.
        let strings = PageStrings::with_last(&[("Title", "x")]);
        let text = |c: &str| resolve_margin_content(c, 1, 1, &strings);
        assert_eq!(
            (text("string(Title)"), text("string(title)")),
            ("x".to_string(), String::new())
        );
        assert_eq!(margin_element_name("element()"), None);
    }
}
