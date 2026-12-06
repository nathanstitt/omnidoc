//! `@page` rules and the used page. Port of Go `page.go` and `pagesize.go`.

use std::collections::BTreeMap;

use crate::number::{number_len, parse_number};

use crate::parse::{parse_declarations, Declaration, RuleScanner, Stylesheet};
use crate::token::{TokenKind, Tokenizer};
use crate::util::expand_box;

/// The pseudo-class of an `@page` selector.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum PagePseudo {
    #[default]
    None,
    First,
    Left,
    Right,
    Blank,
}

/// The 16 margin boxes of a page, clockwise from the top-left corner.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum MarginBoxSlot {
    #[default]
    TopLeftCorner,
    TopLeft,
    TopCenter,
    TopRight,
    TopRightCorner,
    RightTop,
    RightMiddle,
    RightBottom,
    BottomRightCorner,
    BottomRight,
    BottomCenter,
    BottomLeft,
    BottomLeftCorner,
    LeftBottom,
    LeftMiddle,
    LeftTop,
}

impl MarginBoxSlot {
    fn from_name(name: &str) -> Option<MarginBoxSlot> {
        use MarginBoxSlot::*;
        Some(match name {
            "top-left-corner" => TopLeftCorner,
            "top-left" => TopLeft,
            "top-center" => TopCenter,
            "top-right" => TopRight,
            "top-right-corner" => TopRightCorner,
            "right-top" => RightTop,
            "right-middle" => RightMiddle,
            "right-bottom" => RightBottom,
            "bottom-right-corner" => BottomRightCorner,
            "bottom-right" => BottomRight,
            "bottom-center" => BottomCenter,
            "bottom-left" => BottomLeft,
            "bottom-left-corner" => BottomLeftCorner,
            "left-bottom" => LeftBottom,
            "left-middle" => LeftMiddle,
            "left-top" => LeftTop,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PageRule {
    /// The page name, as written (a custom ident is case-sensitive); empty
    /// for `@page` with no name.
    pub name: String,
    pub pseudo: PagePseudo,
    /// `size`, the margins, and each other declaration of the page box.
    pub decls: Vec<Declaration>,
    /// The margin box rules (`@top-left` to `@bottom-right`).
    pub margin: Vec<MarginBoxRule>,
    /// The position among the `@page` rules of the sheet.
    pub order: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MarginBoxRule {
    pub slot: MarginBoxSlot,
    pub decls: Vec<Declaration>,
}

pub(crate) fn parse_page_rule(prelude: &str, body: &str, order: i64) -> PageRule {
    let (name, pseudo) = parse_page_selector(prelude);
    let (decls, margin) = parse_page_body(body);
    PageRule {
        name,
        pseudo,
        decls,
        margin,
        order,
    }
}

/// `name`, `:pseudo` or `name:pseudo`. A pseudo-class that is not known is
/// [`PagePseudo::None`]. The name is read with its escapes decoded.
fn parse_page_selector(prelude: &str) -> (String, PagePseudo) {
    let mut tz = Tokenizer::new(prelude);
    let mut tok = tz.next_non_whitespace();
    let mut name = String::new();
    if tok.kind == TokenKind::Ident {
        name = tok.value.into_owned();
        tok = tz.next_non_whitespace();
    }
    let mut pseudo = PagePseudo::None;
    if tok.kind == TokenKind::Colon {
        let class = tz.next_non_whitespace();
        if class.kind == TokenKind::Ident {
            pseudo = match class.value.to_ascii_lowercase().as_str() {
                "first" => PagePseudo::First,
                "left" => PagePseudo::Left,
                "right" => PagePseudo::Right,
                "blank" => PagePseudo::Blank,
                _ => PagePseudo::None,
            };
        }
    }
    (name, pseudo)
}

/// The body of an `@page` rule: declarations, with nested margin box rules
/// between them.
fn parse_page_body(body: &str) -> (Vec<Declaration>, Vec<MarginBoxRule>) {
    let (mut decls, mut boxes) = (Vec::new(), Vec::new());
    let mut scanner = RuleScanner { src: body, pos: 0 };
    loop {
        let mark = scanner.pos;
        let Some((prelude, inner)) = scanner.next_rule() else {
            decls.extend(parse_declarations(&body[mark..]));
            break;
        };
        // The text before a block is declarations, then `@name`.
        let Some(at) = prelude.rfind('@') else {
            decls.extend(parse_declarations(&prelude));
            continue;
        };
        decls.extend(parse_declarations(&prelude[..at]));
        if let Some(slot) = MarginBoxSlot::from_name(&prelude[at + 1..].trim().to_ascii_lowercase())
        {
            boxes.push(MarginBoxRule {
                slot,
                decls: parse_declarations(&inner),
            });
        }
    }
    (decls, boxes)
}

/// One margin box of a used page.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct UsedMarginBox {
    pub slot: MarginBoxSlot,
    /// The text of the `content` property
    /// (`counter(page) " / " counter(pages)`).
    pub content: String,
    /// All the declarations; the layout reads font, colour and alignment.
    pub decls: Vec<Declaration>,
}

/// The page box that the `@page` rules give for one page. Lengths are in
/// CSS pixels.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct UsedPage {
    pub width_pt: f64,
    pub height_pt: f64,
    pub margin_top: f64,
    pub margin_right: f64,
    pub margin_bottom: f64,
    pub margin_left: f64,
    /// In slot order. (Go gives them in map order.)
    pub margin_boxes: Vec<UsedMarginBox>,
    /// A `size` was resolved.
    pub has_size: bool,
    /// One `@page` rule or more matched.
    pub has_rule: bool,
    /// `marks`: `crop`, `cross` or `crop cross`, lowercase; empty for
    /// none.
    pub marks: String,
    /// `bleed`.
    pub bleed: f64,
}

impl Stylesheet {
    /// The page box for page `i` (from 0) with the page name `name`.
    /// `blank` is for a page that a forced break left empty.
    pub fn resolve_page(&self, i: i64, name: &str, blank: bool) -> UsedPage {
        let matched = self.matching_page_rules(i, name, blank);
        if matched.is_empty() {
            return UsedPage::default();
        }
        let mut up = UsedPage {
            has_rule: true,
            ..Default::default()
        };
        let mut by_slot: BTreeMap<i64, UsedMarginBox> = BTreeMap::new();
        for pr in matched {
            apply_page_decls(&mut up, &pr.decls);
            for mb in &pr.margin {
                let used = by_slot.entry(mb.slot as i64).or_default();
                used.slot = mb.slot;
                used.decls.extend(mb.decls.iter().cloned());
                if let Some(content) = mb.decls.iter().rev().find(|d| d.property == "content") {
                    used.content = content.value.clone();
                }
            }
        }
        up.margin_boxes = by_slot.into_values().collect();
        up
    }

    /// The rules that match the page, from the least specific to the most
    /// specific (a name counts 1, a pseudo-class 2), then in source order.
    fn matching_page_rules(&self, i: i64, name: &str, blank: bool) -> Vec<&PageRule> {
        let mut out: Vec<&PageRule> = self
            .pages
            .iter()
            .filter(|pr| pr.name.is_empty() || pr.name == name)
            .filter(|pr| match pr.pseudo {
                PagePseudo::None => true,
                PagePseudo::First => i == 0,
                // The page number is i + 1; an even number (an odd index)
                // is a left page.
                PagePseudo::Left => i.rem_euclid(2) == 1,
                PagePseudo::Right => i.rem_euclid(2) == 0,
                PagePseudo::Blank => blank,
            })
            .collect();
        let specificity = |pr: &PageRule| {
            i64::from(!pr.name.is_empty()) + 2 * i64::from(pr.pseudo != PagePseudo::None)
        };
        out.sort_by_key(|pr| (specificity(pr), pr.order));
        out
    }
}

fn apply_page_decls(up: &mut UsedPage, decls: &[Declaration]) {
    for d in decls {
        let length = |target: &mut f64| {
            if let Some(v) = parse_abs_length_px(&d.value) {
                *target = v;
            }
        };
        match d.property.as_str() {
            "size" => {
                if let Some((w, h)) = parse_page_size(&d.value) {
                    (up.width_pt, up.height_pt, up.has_size) = (w, h, true);
                }
            }
            "margin" => {
                let fields: Vec<&str> = d.value.split_whitespace().collect();
                let sides = expand_box(&fields).map(|sides| sides.map(parse_abs_length_px));
                if let Some([Some(t), Some(r), Some(b), Some(l)]) = sides {
                    (
                        up.margin_top,
                        up.margin_right,
                        up.margin_bottom,
                        up.margin_left,
                    ) = (t, r, b, l);
                }
            }
            "margin-top" => length(&mut up.margin_top),
            "margin-right" => length(&mut up.margin_right),
            "margin-bottom" => length(&mut up.margin_bottom),
            "margin-left" => length(&mut up.margin_left),
            "marks" => up.marks = d.value.trim().to_ascii_lowercase(),
            "bleed" => length(&mut up.bleed),
            _ => {}
        }
    }
}

// CSS pixels for each unit. Go computes these, and the page sizes below, as
// exact constants and rounds one time; the literals are those results.
const PX_PER_IN: f64 = 96.0;
const PX_PER_CM: f64 = 37.79527559055118;
const PX_PER_MM: f64 = 3.779527559055118;
const PX_PER_PT: f64 = 1.3333333333333333;
const PX_PER_PC: f64 = 16.0;

/// The portrait size of a page size keyword, in CSS pixels.
fn page_size_keyword(name: &str) -> Option<(f64, f64)> {
    Some(match name {
        "a5" => (559.3700787401575, 793.7007874015748),
        "a4" => (793.7007874015748, 1122.5196850393702),
        "a3" => (1122.5196850393702, 1587.4015748031495),
        "b5" => (665.1968503937007, 944.8818897637796),
        "b4" => (944.8818897637796, 1334.1732283464567),
        "jis-b5" => (687.8740157480315, 971.3385826771654),
        "jis-b4" => (971.3385826771654, 1375.748031496063),
        "letter" => (816.0, 1056.0),
        "legal" => (816.0, 1344.0),
        "ledger" => (1056.0, 1632.0),
        _ => return None,
    })
}

/// The `size` property: a keyword with an optional orientation, or one or
/// two lengths. `auto` alone gives `None`.
fn parse_page_size(value: &str) -> Option<(f64, f64)> {
    let lower = value.to_ascii_lowercase();
    let fields: Vec<&str> = lower.split_whitespace().collect();
    if fields.is_empty() || fields == ["auto"] {
        return None;
    }
    let (mut keyword, mut landscape, mut lengths) = (None, false, Vec::new());
    for f in fields {
        match f {
            "portrait" => landscape = false,
            "landscape" => landscape = true,
            "auto" => {}
            _ => match page_size_keyword(f) {
                Some(size) => keyword = Some(size),
                None => lengths.push(parse_abs_length_px(f)?),
            },
        }
    }
    match (keyword, lengths.as_slice()) {
        (Some((w, h)), _) => Some(if landscape { (h, w) } else { (w, h) }),
        (None, [side]) => Some((*side, *side)),
        (None, [w, h]) => Some((*w, *h)),
        _ => None,
    }
}

/// An absolute length in CSS pixels: `px`, `in`, `cm`, `mm`, `pt`, `pc`, or
/// a zero with no unit.
fn parse_abs_length_px(tok: &str) -> Option<f64> {
    let tok = tok.trim();
    if tok.is_empty() {
        return None;
    }
    let split = number_len(tok.as_bytes());
    let num = parse_number(&tok[..split])?;
    match tok[split..].to_ascii_lowercase().as_str() {
        "px" => Some(num),
        "" => (num == 0.0).then_some(num),
        "in" => Some(num * PX_PER_IN),
        "cm" => Some(num * PX_PER_CM),
        "mm" => Some(num * PX_PER_MM),
        "pt" => Some(num * PX_PER_PT),
        "pc" => Some(num * PX_PER_PC),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Go TestParsePageSize*, TestParseAbsLengthPx.
    #[test]
    fn sizes() {
        assert_eq!(
            parse_page_size("A4"),
            Some((793.7007874015748, 1122.5196850393702))
        );
        assert_eq!(parse_page_size("letter landscape"), Some((1056.0, 816.0)));
        assert_eq!(
            parse_page_size("landscape a5 portrait"),
            Some((559.3700787401575, 793.7007874015748))
        );
        assert_eq!(parse_page_size("5in"), Some((480.0, 480.0)));
        assert_eq!(parse_page_size("10cm 72pt"), Some((10.0 * PX_PER_CM, 96.0)));
        assert_eq!(parse_page_size("auto"), None);
        assert_eq!(parse_page_size("1px 2px 3px"), None);
        assert_eq!(parse_page_size("a4 bogus"), None);
        assert_eq!(parse_abs_length_px(" -1.5PC "), Some(-24.0));
        assert_eq!(parse_abs_length_px("0"), Some(0.0));
        assert_eq!(parse_abs_length_px("5"), None);
        assert_eq!(parse_abs_length_px("1em"), None);
        assert_eq!(parse_abs_length_px("px"), None);
    }

    // Go TestParsePageRule*, TestResolvePage*.
    #[test]
    fn page_rules() {
        let sheet = Stylesheet::parse(
            "@page { size: a4; margin: 1in 2in; @top-center { content: 'a'; color: red } bleed: 3mm }\
             @page :first { margin-top: 0; @top-center { content: 'b' } @bottom-left { content: 'c' } @bogus { x: y } }\
             @page Chapter:left { marks: CROP }",
        );
        assert_eq!(sheet.pages.len(), 3);
        assert_eq!(
            (sheet.pages[2].name.as_str(), sheet.pages[2].pseudo),
            ("Chapter", PagePseudo::Left)
        );
        assert_eq!(sheet.pages[0].decls.len(), 3);

        let first = sheet.resolve_page(0, "", false);
        assert!(first.has_rule && first.has_size);
        assert_eq!(
            (first.margin_top, first.margin_right, first.margin_left),
            (0.0, 192.0, 192.0)
        );
        assert_eq!(first.bleed, 3.0 * PX_PER_MM);
        let boxes: Vec<_> = first
            .margin_boxes
            .iter()
            .map(|b| (b.slot, b.content.as_str(), b.decls.len()))
            .collect();
        assert_eq!(
            boxes,
            [
                (MarginBoxSlot::TopCenter, "'b'", 3),
                (MarginBoxSlot::BottomLeft, "'c'", 1)
            ]
        );

        let second = sheet.resolve_page(1, "Chapter", false);
        assert_eq!((second.margin_top, second.marks.as_str()), (96.0, "crop"));
        assert_eq!(sheet.resolve_page(2, "Chapter", false).marks, "");
        // The page number i + 1 is not computed, so the last index does
        // not wrap: page 2^63 is even, a left page.
        assert_eq!(sheet.resolve_page(i64::MAX, "Chapter", false).marks, "crop");
        assert_eq!(sheet.resolve_page(i64::MAX - 1, "Chapter", false).marks, "");
        // A page name is a custom ident: case-sensitive (CSS Values 4 §4.2).
        assert_eq!(sheet.resolve_page(1, "CHAPTER", false).marks, "");
        assert!(!Stylesheet::parse("p{}").resolve_page(0, "", false).has_rule);
        let escaped = &Stylesheet::parse("@page \\43 hapter : LEFT { }").pages[0];
        assert_eq!(
            (escaped.name.as_str(), escaped.pseudo),
            ("Chapter", PagePseudo::Left)
        );
    }
}
