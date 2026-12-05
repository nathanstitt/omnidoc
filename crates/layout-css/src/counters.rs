//! CSS counters, list markers and `content`. Port of Go `counters.go`.

use std::collections::HashMap;
use std::sync::Arc;

use omnidoc_css::{format_counter, ContentKind, ContentPart};

use crate::boxtree::{BoxKind, BoxNode, DisplayKind, MarkerContent};

/// Resolves the counters of a box tree: each list item gets its marker,
/// and each box with `content` gets its text, as a text box before its
/// other children.
pub(crate) fn resolve_counters(root: &mut BoxNode) {
    Counters::default().walk(root);
}

/// The values of each counter name: one for each nested scope.
#[derive(Default)]
struct Counters(HashMap<String, Vec<i64>>);

impl Counters {
    /// The innermost value of a counter; the counter is made if there is
    /// none.
    fn innermost(&mut self, name: &str) -> &mut i64 {
        let values = self.0.entry(name.to_string()).or_default();
        if values.is_empty() {
            values.push(0);
        }
        values.last_mut().expect("one value")
    }

    fn current(&self, name: &str) -> i64 {
        self.0
            .get(name)
            .and_then(|v| v.last())
            .copied()
            .unwrap_or(0)
    }

    /// Visits a box and its subtree. Gives the names that the box reset: a
    /// reset makes a scope that ends with the parent of the box.
    fn walk(&mut self, b: &mut BoxNode) -> Vec<String> {
        let style = b.style.clone();
        let mut reset = Vec::new();
        for op in &style.counter_reset {
            self.0.entry(op.name.clone()).or_default().push(op.value);
            reset.push(op.name.clone());
        }
        if b.display == DisplayKind::ListItem {
            let v = self.innermost("list-item");
            *v = v.saturating_add(1);
        }
        for op in &style.counter_increment {
            let v = self.innermost(&op.name);
            *v = v.saturating_add(op.value);
        }
        for op in &style.counter_set {
            *self.innermost(&op.name) = op.value;
        }
        if b.display == DisplayKind::ListItem && style.list_style_type != "none" {
            if let Some(marker) = self.marker_for(b) {
                b.children.insert(0, counter_text(b, marker.text.clone()));
                b.marker = Some(marker);
            }
        }
        if !style.content.is_empty() {
            let text = self.render_content(&style.content);
            if !text.is_empty() {
                b.children.insert(0, counter_text(b, text));
            }
        }
        let mut child_reset = Vec::new();
        for c in &mut b.children {
            child_reset.extend(self.walk(c));
        }
        for name in child_reset {
            if let Some(values) = self.0.get_mut(&name) {
                values.pop();
            }
        }
        reset
    }

    fn marker_for(&self, b: &BoxNode) -> Option<MarkerContent> {
        let style = b.style.list_style_type.as_str();
        let text = format_counter(self.current("list-item"), style);
        if text.is_empty() {
            return None;
        }
        // A number gets a point; a bullet gets a space.
        let numeric = !matches!(style, "disc" | "circle" | "square" | "none");
        let text = format!("{text}{}", if numeric { ". " } else { " " });
        Some(MarkerContent {
            text,
            outside: b.style.list_style_position != "inside",
        })
    }

    fn render_content(&self, parts: &[ContentPart]) -> String {
        let style_of = |p: &ContentPart| {
            if p.style.is_empty() {
                "decimal".to_string()
            } else {
                p.style.clone()
            }
        };
        let mut out = String::new();
        for p in parts {
            match p.kind {
                ContentKind::String => out.push_str(&p.text),
                ContentKind::Counter => {
                    out.push_str(&format_counter(self.current(&p.name), &style_of(p)))
                }
                ContentKind::Counters => {
                    let values = self.0.get(&p.name).map(Vec::as_slice).unwrap_or_default();
                    let texts: Vec<String> = values
                        .iter()
                        .map(|&v| format_counter(v, &style_of(p)))
                        .collect();
                    out.push_str(&texts.join(&p.sep));
                }
            }
        }
        out
    }
}

/// A text box with the style of its parent, and no counters and no content
/// of its own.
fn counter_text(parent: &BoxNode, text: String) -> BoxNode {
    let mut style = (*parent.style).clone();
    style.content = Vec::new();
    style.counter_reset = Vec::new();
    style.counter_increment = Vec::new();
    style.counter_set = Vec::new();
    BoxNode {
        kind: BoxKind::Text,
        display: DisplayKind::Inline,
        style: Arc::new(style),
        text,
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use omnidoc_css::{ComputedStyle, CounterOp};

    // A counter that passes the integer range stays at its end (CSS
    // integers are clamped, CSS Values 4 §5.2); it does not wrap.
    #[test]
    fn counters_do_not_wrap() {
        let op = |value| CounterOp {
            name: "c".into(),
            value,
        };
        let mut style = ComputedStyle::initial();
        style.counter_reset = vec![op(i64::MAX)];
        style.counter_increment = vec![op(1)];
        style.content = vec![ContentPart {
            kind: ContentKind::Counter,
            name: "c".into(),
            ..Default::default()
        }];
        let mut root = BoxNode {
            style: Arc::new(style),
            ..Default::default()
        };
        resolve_counters(&mut root);
        assert_eq!(root.children[0].text, i64::MAX.to_string());
    }
}
