//! The markup of an inline `<svg>` subtree, for the SVG parser. The form is
//! that of the Go serializer (`x/net/html` `Render`), so that the SVG parser
//! gets the same text.

use html5ever::ns;

use crate::sink::{Id, RawKind, RawNode, NO_PARENT};

const SVG_NAMESPACE_URI: &str = "http://www.w3.org/2000/svg";
const XLINK_NAMESPACE_URI: &str = "http://www.w3.org/1999/xlink";

/// The elements that are written as `<name/>`. One of them with a child
/// cannot be written.
const VOID_ELEMENTS: [&str; 15] = [
    "area", "base", "br", "col", "embed", "hr", "img", "input", "keygen", "link", "meta", "param",
    "source", "track", "wbr",
];

const LITERAL_TEXT_ELEMENTS: [&str; 8] = [
    "iframe",
    "noembed",
    "noframes",
    "noscript",
    "plaintext",
    "script",
    "style",
    "xmp",
];

/// Text and attribute values: `& ' < > "` and carriage return.
fn escape(s: &str, out: &mut String) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '\'' => out.push_str("&#39;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&#34;"),
            '\r' => out.push_str("&#13;"),
            _ => out.push(c),
        }
    }
}

/// Comment text: `&`, and a `>` that could end the comment (at the start,
/// or after `!` or `-`).
fn escape_comment(s: &str, out: &mut String) {
    let mut prev = None;
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '>' if matches!(prev, None | Some('!' | '-')) => out.push_str("&gt;"),
            _ => out.push(c),
        }
        prev = Some(c);
    }
}

struct Writer<'a> {
    nodes: &'a [RawNode],
    out: String,
}

/// Why the writer stopped.
enum Stop {
    /// A `<plaintext>` element: the rest of the document is its text.
    Plaintext,
    /// A void element with a child.
    Invalid,
}

fn is_html_integration_point(node: &RawNode) -> bool {
    match &node.kind {
        RawKind::Element {
            name,
            mathml_html_integration_point,
            ..
        } => {
            *mathml_html_integration_point
                || (name.ns == ns!(svg)
                    && matches!(&*name.local, "desc" | "foreignObject" | "title"))
        }
        _ => false,
    }
}

impl Writer<'_> {
    /// Reports whether the text children of an element are written with no
    /// escape: an HTML raw text element that is in HTML content.
    fn children_are_literal(&self, id: Id) -> bool {
        let namespace = |id: Id| match &self.nodes[id as usize].kind {
            RawKind::Element { name, .. } => Some(&name.ns),
            _ => None,
        };
        match &self.nodes[id as usize].kind {
            RawKind::Element { name, .. }
                if name.ns == ns!(html) && LITERAL_TEXT_ELEMENTS.contains(&&*name.local) => {}
            _ => return false,
        }
        let (mut child, mut parent) = (id, self.nodes[id as usize].parent);
        while parent != NO_PARENT {
            if let Some(ns) = namespace(parent).filter(|ns| **ns != ns!(html)) {
                if Some(ns) != namespace(child)
                    && !is_html_integration_point(&self.nodes[parent as usize])
                {
                    return false;
                }
            }
            (child, parent) = (parent, self.nodes[parent as usize].parent);
        }
        true
    }

    /// `extra` is attributes to write before those of the element.
    fn node(&mut self, id: Id, extra: &[(&str, &str)]) -> Result<(), Stop> {
        let node = &self.nodes[id as usize];
        let (name, attrs) = match &node.kind {
            RawKind::Text(text) => {
                escape(text, &mut self.out);
                return Ok(());
            }
            RawKind::Comment(text) => {
                self.out.push_str("<!--");
                escape_comment(text, &mut self.out);
                self.out.push_str("-->");
                return Ok(());
            }
            RawKind::Document => return Ok(()),
            RawKind::Element { name, attrs, .. } => (&*name.local, attrs),
        };
        self.out.push('<');
        self.out.push_str(name);
        for (key, value) in extra {
            self.out.push_str(&format!(" {key}=\"{value}\""));
        }
        for attr in attrs {
            self.out.push(' ');
            // A plain `xmlns` has an empty prefix.
            if let Some(prefix) = attr.name.prefix.as_ref().filter(|p| !p.is_empty()) {
                self.out.push_str(prefix);
                self.out.push(':');
            }
            self.out.push_str(&attr.name.local);
            self.out.push_str("=\"");
            escape(&attr.value, &mut self.out);
            self.out.push('"');
        }
        if VOID_ELEMENTS.contains(&name) {
            if !node.children.is_empty() {
                return Err(Stop::Invalid);
            }
            self.out.push_str("/>");
            return Ok(());
        }
        self.out.push('>');
        // The parser drops a newline at the start of these elements, so one
        // more is written.
        let first_text = node
            .children
            .first()
            .and_then(|&c| match &self.nodes[c as usize].kind {
                RawKind::Text(t) => Some(t.as_str()),
                _ => None,
            });
        if matches!(name, "pre" | "listing" | "textarea")
            && first_text.is_some_and(|t| t.starts_with('\n'))
        {
            self.out.push('\n');
        }
        let literal = self.children_are_literal(id);
        for &child in &node.children {
            match &self.nodes[child as usize].kind {
                RawKind::Text(text) if literal => self.out.push_str(text),
                _ => self.node(child, &[])?,
            }
        }
        if literal && name == "plaintext" {
            return Err(Stop::Plaintext);
        }
        self.out.push_str("</");
        self.out.push_str(name);
        self.out.push('>');
        Ok(())
    }
}

/// Reports whether an element of the subtree has an attribute in the XLink
/// namespace.
fn uses_xlink(nodes: &[RawNode], id: Id) -> bool {
    let node = &nodes[id as usize];
    let own = match &node.kind {
        RawKind::Element { attrs, .. } => attrs.iter().any(|a| a.name.ns == ns!(xlink)),
        _ => false,
    };
    own || node.children.iter().any(|&c| uses_xlink(nodes, c))
}

/// The markup of an `<svg>` root element. The namespace declarations that
/// the HTML parser implies (`xmlns`, and `xmlns:xlink` if the subtree uses
/// XLink) are written if the element does not have them. Empty text if the
/// subtree cannot be written.
pub(crate) fn serialize_foreign(nodes: &[RawNode], id: Id) -> String {
    let RawKind::Element { attrs, .. } = &nodes[id as usize].kind else {
        return String::new();
    };
    let prefixed = |a: &html5ever::Attribute| a.name.prefix.as_ref().is_some_and(|p| !p.is_empty());
    let has_xmlns = attrs
        .iter()
        .any(|a| !prefixed(a) && &*a.name.local == "xmlns");
    let has_xlink = attrs
        .iter()
        .any(|a| a.name.ns == ns!(xmlns) && prefixed(a) && &*a.name.local == "xlink");
    let mut extra = Vec::new();
    if !has_xmlns {
        extra.push(("xmlns", SVG_NAMESPACE_URI));
    }
    if !has_xlink && uses_xlink(nodes, id) {
        extra.push(("xmlns:xlink", XLINK_NAMESPACE_URI));
    }
    let mut writer = Writer {
        nodes,
        out: String::new(),
    };
    match writer.node(id, &extra) {
        Ok(()) | Err(Stop::Plaintext) => writer.out,
        Err(Stop::Invalid) => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes() {
        let mut out = String::new();
        escape("a&b'<c>\"\r", &mut out);
        assert_eq!(out, "a&amp;b&#39;&lt;c&gt;&#34;&#13;");
        let mut out = String::new();
        escape_comment(">a&b->c>!>", &mut out);
        assert_eq!(out, "&gt;a&amp;b-&gt;c>!&gt;");
    }
}
