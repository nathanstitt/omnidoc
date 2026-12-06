//! Form controls in box generation. Port of the classification code of Go
//! `control.go`.

use std::sync::Arc;

use omnidoc_font::{circle_path, Face};
use omnidoc_html::{Child, ElementRef};
use omnidoc_layout::{BorderItem, BorderStyle, EdgeSide, GlyphItem, Item, RuleItem, Runes};
use omnidoc_render::{Path, Rgba8};

use crate::boxtree::{BoxNode, ControlKind, ReplacedContent};

/// The control kind of an element; `None` for an element that makes no box
/// (`<input type=hidden>`).
pub(crate) fn classify_control(tag: &str, input_type: Option<&str>) -> Option<ControlKind> {
    Some(match tag {
        "textarea" => ControlKind::Textarea,
        "select" => ControlKind::Select,
        "button" => ControlKind::Button,
        "input" => {
            match omnidoc_xml::case::to_lower(input_type.unwrap_or_default().trim()).as_str() {
                "hidden" => return None,
                "password" => ControlKind::Password,
                "checkbox" => ControlKind::Checkbox,
                "radio" => ControlKind::Radio,
                "submit" | "button" | "reset" => ControlKind::Button,
                _ => ControlKind::Text,
            }
        }
        _ => ControlKind::None,
    })
}

/// The text that a control shows: the selected (or the first) option of a
/// select, the content of a button and of a textarea.
pub(crate) fn control_text(e: ElementRef, kind: ControlKind) -> String {
    match kind {
        ControlKind::Select => {
            let options: Vec<ElementRef> = e
                .children()
                .filter_map(|c| match c {
                    Child::Element(c) if c.tag() == "option" => Some(c),
                    _ => None,
                })
                .collect();
            let shown = options
                .iter()
                .find(|o| o.attr("selected").is_some())
                .or(options.first());
            shown.map_or(String::new(), |o| text_of(*o).trim().to_string())
        }
        ControlKind::Button | ControlKind::Textarea => text_of(e).trim().to_string(),
        _ => String::new(),
    }
}

/// The text of an element and its descendants.
fn text_of(e: ElementRef) -> String {
    fn walk(e: ElementRef, out: &mut String) {
        for c in e.children() {
            match c {
                Child::Text(t) => out.push_str(t),
                Child::Element(c) => walk(c, out),
            }
        }
    }
    let mut out = String::new();
    walk(e, &mut out);
    out
}

// ---- Layout and paint of a control (Go `control.go`, second part) ----

/// The inner padding of a text field, left and right, and top and bottom.
const PAD_X: f64 = 2.0;
const PAD_Y: f64 = 1.0;
const BUTTON_PAD_X: f64 = 6.0;
const BORDER: f64 = 1.0;
const CHECK_SIZE: f64 = 13.0;
/// The width of the triangle box of a select.
const SELECT_TRIANGLE: f64 = 16.0;
const MIN_TEXT_W: f64 = 120.0;
const MIN_TEXTAREA_W: f64 = 150.0;
const MIN_TEXTAREA_H: f64 = 40.0;
const MIN_BUTTON_W: f64 = 24.0;
const MIN_FIELD_H: f64 = 16.0;

const FIELD_BG: Rgba8 = Rgba8::new(0xff, 0xff, 0xff, 0xff);
const BUTTON_BG: Rgba8 = Rgba8::new(0xdd, 0xdd, 0xdd, 0xff);
const INK: Rgba8 = Rgba8::new(0x10, 0x10, 0x10, 0xff);
const GRAY: Rgba8 = Rgba8::new(0x99, 0x99, 0x99, 0xff);
const DISABLED_BG: Rgba8 = Rgba8::new(0xee, 0xee, 0xee, 0xff);

/// A positive integer attribute, or `default`.
fn attr_int_or(c: &ReplacedContent, key: &str, default: i64) -> f64 {
    let n = c
        .attrs
        .get(key)
        .and_then(|v| v.trim().parse::<i64>().ok())
        .filter(|n| *n > 0);
    n.unwrap_or(default) as f64
}

fn button_label(c: &ReplacedContent) -> String {
    if !c.text.is_empty() {
        return c.text.clone();
    }
    if let Some(v) = c.attrs.get("value").filter(|v| !v.is_empty()) {
        return v.clone();
    }
    let kind = c
        .attrs
        .get("type")
        .map(|t| omnidoc_xml::case::to_lower(t.trim()))
        .unwrap_or_default();
    match kind.as_str() {
        "submit" => "Submit".into(),
        "reset" => "Reset".into(),
        _ => String::new(),
    }
}

/// The width of text in the face of a control. With no face each character
/// is half an em.
fn text_width(face: Option<&Face>, s: &str, fs: f64) -> f64 {
    match face {
        None => s.chars().count() as f64 * 0.5 * fs,
        Some(face) => s
            .chars()
            .filter_map(|r| face.glyph_shared(r as u32))
            .map(|(_, adv)| adv * fs)
            .sum(),
    }
}

/// The intrinsic content size of a control, from its kind, its attributes
/// and its font.
pub(crate) fn control_intrinsic_size(b: &BoxNode, face: Option<&Face>) -> (f64, f64) {
    let Some(c) = b.replaced.as_deref() else {
        return (0.0, 0.0);
    };
    if matches!(c.control, ControlKind::Checkbox | ControlKind::Radio) {
        return (CHECK_SIZE, CHECK_SIZE);
    }
    let fs = b.style.font_size_pt;
    // The advance of `0`, and the height of one line.
    let ch = face
        .and_then(|f| f.glyph_shared('0' as u32))
        .map(|(_, adv)| adv)
        .filter(|adv| *adv > 0.0)
        .map_or(0.5 * fs, |adv| adv * fs);
    let line = face
        .map(|f| f.metrics())
        .filter(|(asc, desc, _)| asc + desc > 0.0)
        .map_or(1.2 * fs, |(asc, desc, _)| (asc + desc) * 1.15 * fs);
    let field_h = (line + 2.0 * PAD_Y + 2.0 * BORDER).max(MIN_FIELD_H);
    let chrome_x = 2.0 * PAD_X + 2.0 * BORDER;
    match c.control {
        ControlKind::Button => {
            let w = text_width(face, &button_label(c), fs) + 2.0 * BUTTON_PAD_X + 2.0 * BORDER;
            (w.max(MIN_BUTTON_W), field_h)
        }
        ControlKind::Textarea => {
            let w = attr_int_or(c, "cols", 20) * ch + chrome_x;
            let h = attr_int_or(c, "rows", 2) * line + 2.0 * PAD_Y + 2.0 * BORDER;
            (w.max(MIN_TEXTAREA_W), h.max(MIN_TEXTAREA_H))
        }
        ControlKind::Select => (
            (text_width(face, &c.text, fs) + SELECT_TRIANGLE + chrome_x).max(MIN_TEXT_W),
            field_h,
        ),
        _ => (
            (attr_int_or(c, "size", 20) * ch + chrome_x).max(MIN_TEXT_W),
            field_h,
        ),
    }
}

/// A control to paint, in its content box.
#[derive(Clone)]
pub struct ControlContent {
    pub kind: ControlKind,
    pub text: String,
    /// The text is the placeholder: it is gray.
    pub placeholder: bool,
    pub checked: bool,
    pub disabled: bool,
    pub face: Option<Arc<Face>>,
    pub font_size_pt: f64,
    pub cx: f64,
    pub cy: f64,
    pub cw: f64,
    pub ch: f64,
}

impl ControlContent {
    pub(crate) fn new(
        b: &BoxNode,
        face: Option<Arc<Face>>,
        cx: f64,
        cy: f64,
        cw: f64,
        ch: f64,
    ) -> ControlContent {
        let c = b
            .replaced
            .as_deref()
            .expect("a control box has replaced content");
        let mut placeholder = false;
        let mut text = match c.control {
            ControlKind::Button => button_label(c),
            ControlKind::Textarea | ControlKind::Select => c.text.clone(),
            _ => match (
                c.attrs.get("value").filter(|v| !v.is_empty()),
                c.attrs.get("placeholder"),
            ) {
                (Some(v), _) => v.clone(),
                (None, Some(p)) => {
                    placeholder = true;
                    p.clone()
                }
                (None, None) => String::new(),
            },
        };
        if c.control == ControlKind::Password && !placeholder {
            text = "\u{2022}".repeat(text.chars().count());
        }
        ControlContent {
            kind: c.control,
            text,
            placeholder,
            checked: c.attrs.contains_key("checked"),
            disabled: c.attrs.contains_key("disabled"),
            face,
            font_size_pt: b.style.font_size_pt,
            cx,
            cy,
            cw,
            ch,
        }
    }

    fn rule(&self, color: Rgba8) -> RuleItem {
        RuleItem {
            x_pt: self.cx,
            y_pt: self.cy,
            w_pt: self.cw,
            h_pt: self.ch,
            color,
            ..Default::default()
        }
    }

    /// The four sides of the border around the content box.
    fn bevel(&self, style: BorderStyle, dst: &mut Vec<Item>) {
        let (x, y, w, h) = (
            self.cx - BORDER,
            self.cy - BORDER,
            self.cw + 2.0 * BORDER,
            self.ch + 2.0 * BORDER,
        );
        for side in [
            EdgeSide::Top,
            EdgeSide::Right,
            EdgeSide::Bottom,
            EdgeSide::Left,
        ] {
            let (x_pt, y_pt, w_pt, h_pt) = match side {
                EdgeSide::Top => (x, y, w, BORDER),
                EdgeSide::Bottom => (x, y + h - BORDER, w, BORDER),
                EdgeSide::Left => (x, y, BORDER, h),
                EdgeSide::Right => (x + w - BORDER, y, BORDER, h),
            };
            dst.push(Item::Border(BorderItem {
                x_pt,
                y_pt,
                w_pt,
                h_pt,
                color: GRAY,
                style,
                side,
                ring: None,
            }));
        }
    }

    /// A mark in the unit square, at the size of the content box.
    fn mark(&self, outline: Path, color: Rgba8, dst: &mut Vec<Item>) {
        dst.push(Item::Glyph(glyph(
            Arc::new(outline),
            self.cx,
            self.cy + self.ch,
            self.ch,
            color,
        )));
    }

    fn append_text(&self, centered: bool, dst: &mut Vec<Item>) {
        let Some(face) = self.face.as_deref().filter(|_| !self.text.is_empty()) else {
            return;
        };
        let ink = if self.placeholder || self.disabled {
            GRAY
        } else {
            INK
        };
        let fs = self.font_size_pt;
        let baseline = self.cy + face.metrics().0 * fs + PAD_Y;
        let mut x = self.cx + PAD_X;
        if centered {
            let extra = self.cw - text_width(Some(face), &self.text, fs);
            if extra > 0.0 {
                x = self.cx + extra / 2.0;
            }
        }
        for r in self.text.chars() {
            let Some((outline, adv)) = face.glyph_shared(r as u32) else {
                continue;
            };
            if let Some(outline) = outline {
                dst.push(Item::Glyph(glyph(outline, x, baseline, fs, ink)));
            }
            x += adv * fs;
        }
    }

    pub(crate) fn append(&self, dst: &mut Vec<Item>) {
        let bg = |normal: Rgba8| if self.disabled { DISABLED_BG } else { normal };
        let ink = if self.disabled { GRAY } else { INK };
        match self.kind {
            ControlKind::Radio => {
                let (outer, inner) = (
                    (self.cw + 2.0 * BORDER) / 2.0 / self.ch,
                    self.cw / 2.0 / self.ch,
                );
                self.mark(circle_path(0.5, 0.5, outer, 0.0), GRAY, dst);
                self.mark(circle_path(0.5, 0.5, inner, 0.0), bg(FIELD_BG), dst);
                if self.checked {
                    self.mark(circle_path(0.5, 0.5, 0.25, 0.0), ink, dst);
                }
            }
            ControlKind::Checkbox => {
                dst.push(Item::Background(self.rule(bg(FIELD_BG))));
                self.bevel(BorderStyle::Inset, dst);
                if self.checked {
                    let mut p = Path::new();
                    p.move_to(0.14, 0.48);
                    for (x, y) in [
                        (0.36, 0.26),
                        (0.84, 0.74),
                        (0.74, 0.84),
                        (0.36, 0.46),
                        (0.24, 0.58),
                    ] {
                        p.line_to(x, y);
                    }
                    p.close();
                    self.mark(p, ink, dst);
                }
            }
            ControlKind::Button => {
                dst.push(Item::Background(self.rule(bg(BUTTON_BG))));
                self.bevel(BorderStyle::Outset, dst);
                self.append_text(true, dst);
            }
            _ => {
                dst.push(Item::Background(self.rule(bg(FIELD_BG))));
                self.bevel(BorderStyle::Inset, dst);
                dst.push(Item::ClipPush(self.rule(Rgba8::default())));
                self.append_text(false, dst);
                dst.push(Item::ClipPop);
                if self.kind == ControlKind::Select {
                    // The triangle: three rows, 6, 4 and 2 points wide.
                    let cx = self.cx + self.cw - SELECT_TRIANGLE + SELECT_TRIANGLE / 2.0;
                    let cy = self.cy + self.ch / 2.0;
                    for i in 0..3 {
                        let half = f64::from(3 - i);
                        let row = RuleItem {
                            x_pt: cx - half,
                            y_pt: cy - 2.0 + f64::from(i),
                            w_pt: 2.0 * half,
                            h_pt: 1.0,
                            color: ink,
                            ..Default::default()
                        };
                        dst.push(Item::Background(row));
                    }
                }
            }
        }
    }
}

fn glyph(outline: Arc<Path>, x_pt: f64, y_pt: f64, size_pt: f64, color: Rgba8) -> GlyphItem {
    GlyphItem {
        outline: Some(outline),
        x_pt,
        y_pt,
        size_pt,
        color,
        face: None,
        gid: 0,
        runes: Runes::default(),
        rotate: 0.0,
    }
}
