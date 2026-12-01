//! Form controls in box generation. Port of the classification code of Go
//! `control.go`.

use omnidoc_html::{Child, ElementRef};

use crate::boxtree::ControlKind;

/// The control kind of an element; `None` for an element that makes no box
/// (`<input type=hidden>`).
pub(crate) fn classify_control(tag: &str, input_type: Option<&str>) -> Option<ControlKind> {
    Some(match tag {
        "textarea" => ControlKind::Textarea,
        "select" => ControlKind::Select,
        "button" => ControlKind::Button,
        "input" => match omnidoc_gostd::to_lower(input_type.unwrap_or_default().trim()).as_str() {
            "hidden" => return None,
            "password" => ControlKind::Password,
            "checkbox" => ControlKind::Checkbox,
            "radio" => ControlKind::Radio,
            "submit" | "button" | "reset" => ControlKind::Button,
            _ => ControlKind::Text,
        },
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
