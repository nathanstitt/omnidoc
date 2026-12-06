//! An HTML parser and DOM for the CSS cascade and box generation.
//!
//! The parser is `html5ever` (the HTML tree construction algorithm). The
//! document is one arena of nodes; an element is a handle
//! ([`ElementRef`]) into it, and implements the DOM view of the CSS crate.

mod serialize;
mod sink;

use std::collections::HashMap;
use std::sync::OnceLock;

use html5ever::tendril::StrTendril;
use html5ever::tokenizer::{BufferQueue, Tokenizer, TokenizerOpts};
use html5ever::tree_builder::{TreeBuilder, TreeBuilderOpts};
use html5ever::{local_name, ns, TokenizerResult};
use omnidoc_css::{Media, SiblingIndex, Stylesheet};

use sink::{Id, NestingCounter, RawKind, RawNode, Sink, NO_PARENT};

/// The limit of tag nesting. Above it the tree builder gets no more tokens.
/// The limit keeps the same answer for the same input, and it bounds the
/// depth of each recursive walk of the tree.
const MAX_NESTING_DEPTH: usize = 510;

/// The limit of the depth of the element tree.
const MAX_OPEN_ELEMENTS: usize = 512;

/// A document cannot be parsed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ParseError {
    /// The tags nest deeper than the limit.
    #[error(
        "tags nest {depth} levels deep, more than the limit of {}",
        MAX_NESTING_DEPTH
    )]
    TooDeeplyNested { depth: usize },
    /// The tree is deeper than 512 elements. (Tags that the nesting count
    /// does not see can open elements: `<span/>` is an open `span`.)
    #[error("more than {} open elements", MAX_OPEN_ELEMENTS)]
    TooManyOpenElements,
}

struct ElementData {
    tag: String,
    id: String,
    classes: Vec<String>,
    /// By key (lowercase), in key order.
    attrs: Vec<(String, String)>,
    children: Vec<Id>,
    /// The markup of an inline `<svg>`; empty for each other element.
    foreign_src: String,
    sibling: SiblingIndex,
    /// The previous element sibling; `NO_PARENT` if there is none.
    prev_element: Id,
}

enum NodeKind {
    Element(ElementData),
    Text(String),
}

struct NodeEntry {
    parent: Id,
    kind: NodeKind,
}

/// A parsed HTML document. It is read-only.
pub struct Document {
    nodes: Vec<NodeEntry>,
    /// The `<style>` elements and the `<link rel=stylesheet>` elements, in
    /// document order (the order is a cascade tie-breaker: CSS Cascade 4
    /// §6.1).
    pub sheets: Vec<DocSheet>,
    /// Each author stylesheet of the document, in document order: the
    /// `<style>` sheets and the loaded links. Box generation fills it, so
    /// that the page CSS can reach inline `<svg>` content.
    pub author_sheets: Vec<Stylesheet>,
}

/// A stylesheet of a document: the sheet of a `<style>` or the `href` of a
/// `<link rel=stylesheet>`, and the media type of its `media` attribute.
#[derive(Debug, Clone, PartialEq)]
pub struct DocSheet {
    pub source: SheetSource,
    pub media: Media,
}

/// Where the rules of a [`DocSheet`] are.
#[derive(Debug, Clone, PartialEq)]
pub enum SheetSource {
    /// The parsed text of a `<style>`.
    Style(Stylesheet),
    /// The `href` of a `<link>`, not resolved.
    Link(String),
}

/// One element of a [`Document`].
#[derive(Clone, Copy)]
pub struct ElementRef<'a> {
    doc: &'a Document,
    id: Id,
}

/// A child of an element.
#[derive(Clone, Copy)]
pub enum Child<'a> {
    Element(ElementRef<'a>),
    Text(&'a str),
}

impl Document {
    /// Parses a document. Bytes that are not UTF-8 become U+FFFD. Malformed
    /// markup is repaired as the HTML standard says; the one error is tag
    /// nesting above the limit.
    pub fn parse(data: &[u8]) -> Result<Document, ParseError> {
        let tree_builder = TreeBuilder::new(Sink::new(), TreeBuilderOpts::default());
        let counter = NestingCounter::new(tree_builder, MAX_NESTING_DEPTH);
        let tokenizer = Tokenizer::new(counter, TokenizerOpts::default());
        let input = BufferQueue::default();
        input.push_back(StrTendril::from_slice(&String::from_utf8_lossy(data)));
        // A `Script` result is a `<script>` end tag; scripts do not run.
        while !matches!(tokenizer.feed(&input), TokenizerResult::Done) {}
        if let Some(depth) = tokenizer.sink.exceeded() {
            return Err(ParseError::TooDeeplyNested { depth });
        }
        tokenizer.end();
        let raw = tokenizer.sink.inner.sink.into_nodes();
        if deeper_than(&raw, 0, MAX_OPEN_ELEMENTS) {
            return Err(ParseError::TooManyOpenElements);
        }

        let mut doc = Document {
            nodes: Vec::with_capacity(raw.len()),
            sheets: Vec::new(),
            author_sheets: Vec::new(),
        };
        match find_html(&raw, 0) {
            Some(html) => {
                doc.build(&raw, html, NO_PARENT);
            }
            None => doc.nodes.push(NodeEntry {
                parent: NO_PARENT,
                kind: NodeKind::Element(ElementData::new("html")),
            }),
        }
        Ok(doc)
    }

    /// The `<html>` element.
    pub fn root(&self) -> ElementRef<'_> {
        ElementRef { doc: self, id: 0 }
    }

    /// The element with an index that [`ElementRef::index`] gave.
    pub fn element_at(&self, index: usize) -> Option<ElementRef<'_>> {
        matches!(self.nodes.get(index)?.kind, NodeKind::Element(_)).then_some(ElementRef {
            doc: self,
            id: index as Id,
        })
    }

    fn element(&self, id: Id) -> &ElementData {
        match &self.nodes[id as usize].kind {
            NodeKind::Element(e) => e,
            NodeKind::Text(_) => unreachable!("an element handle is the index of an element"),
        }
    }

    /// Copies one element and its subtree from the parser tree. Comments
    /// are dropped. Gives the index of the element.
    fn build(&mut self, raw: &[RawNode], raw_id: Id, parent: Id) -> Id {
        let RawKind::Element { name, attrs, .. } = &raw[raw_id as usize].kind else {
            unreachable!("build is called for elements");
        };
        let mut el = ElementData::new(&name.local);
        for attr in attrs {
            // A later attribute with the same key replaces the earlier one
            // (a key is the local name, so `href` and `xlink:href` on a
            // foreign element are one key).
            let key = omnidoc_xml::case::to_lower(&attr.name.local);
            match el.attrs.iter_mut().find(|(k, _)| *k == key) {
                Some(existing) => existing.1 = attr.value.to_string(),
                None => el.attrs.push((key, attr.value.to_string())),
            }
        }
        el.attrs.sort_by(|a, b| a.0.cmp(&b.0));
        let attr = |el: &ElementData, key: &str| el.attr(key).unwrap_or_default().to_string();
        el.id = attr(&el, "id");
        el.classes = attr(&el, "class")
            .split_whitespace()
            .map(String::from)
            .collect();

        let id = self.nodes.len() as Id;
        // An inline <svg> is not made into HTML boxes: the SVG crate parses
        // its markup. Its children are not in this tree.
        if name.ns == ns!(svg) && name.local == local_name!("svg") {
            el.foreign_src = serialize::serialize_foreign(raw, raw_id);
            self.nodes.push(NodeEntry {
                parent,
                kind: NodeKind::Element(el),
            });
            return id;
        }
        let raw_children = &raw[raw_id as usize].children;
        let text_of = |c: &Id| match &raw[*c as usize].kind {
            RawKind::Text(t) => Some(t.as_str()),
            _ => None,
        };
        // The `media` attribute of a `<style>` and a `<link>` is a media
        // query list; with none, the sheet is for all media.
        let media = |el: &ElementData| el.attr("media").map_or(Media::All, Media::from_query);
        match el.tag.as_str() {
            "style" => {
                let source: String = raw_children.iter().filter_map(text_of).collect();
                if !source.trim().is_empty() {
                    self.sheets.push(DocSheet {
                        source: SheetSource::Style(Stylesheet::parse(&source)),
                        media: media(&el),
                    });
                }
            }
            "link" if is_stylesheet_link(el.attr("rel").unwrap_or_default()) => {
                if let Some(href) = el.attr("href").filter(|h| !h.is_empty()) {
                    self.sheets.push(DocSheet {
                        source: SheetSource::Link(href.to_string()),
                        media: media(&el),
                    });
                }
            }
            _ => {}
        }
        self.nodes.push(NodeEntry {
            parent,
            kind: NodeKind::Element(el),
        });

        let mut children = Vec::with_capacity(raw_children.len());
        for &child in raw_children {
            match &raw[child as usize].kind {
                RawKind::Element { .. } => children.push(self.build(raw, child, id)),
                RawKind::Text(text) => {
                    children.push(self.nodes.len() as Id);
                    self.nodes.push(NodeEntry {
                        parent: id,
                        kind: NodeKind::Text(text.clone()),
                    });
                }
                RawKind::Comment(_) | RawKind::Document => {}
            }
        }
        self.set_sibling_indexes(&children);
        match &mut self.nodes[id as usize].kind {
            NodeKind::Element(e) => e.children = children,
            NodeKind::Text(_) => unreachable!(),
        }
        id
    }

    /// Sets the positions of the element children of one parent: among all
    /// the elements, and among those with the same tag.
    fn set_sibling_indexes(&mut self, children: &[Id]) {
        let mut type_totals: HashMap<String, i64> = HashMap::new();
        let mut total = 0;
        let mut positions = Vec::new();
        for &child in children {
            if let NodeKind::Element(e) = &self.nodes[child as usize].kind {
                total += 1;
                let type_total = type_totals.entry(e.tag.clone()).or_insert(0);
                *type_total += 1;
                positions.push((child, total, *type_total));
            }
        }
        let mut prev = NO_PARENT;
        for (child, pos, type_pos) in positions {
            if let NodeKind::Element(e) = &mut self.nodes[child as usize].kind {
                let type_total = type_totals[&e.tag];
                e.sibling = SiblingIndex {
                    pos,
                    last: total - pos + 1,
                    type_pos,
                    type_last: type_total - type_pos + 1,
                };
                e.prev_element = prev;
            }
            prev = child;
        }
    }
}

/// True if a `rel` names a stylesheet that applies: its tokens (ASCII
/// case-insensitive) have `stylesheet` and not `alternate`, which is off
/// until a user selects it (HTML, "Link type `stylesheet`").
fn is_stylesheet_link(rel: &str) -> bool {
    let has = |k: &str| {
        rel.split_ascii_whitespace()
            .any(|t| t.eq_ignore_ascii_case(k))
    };
    has("stylesheet") && !has("alternate")
}

/// Reports whether an element is more than `budget` elements below the
/// node. The walk stops at that depth, so it does not use the stack without
/// limit.
fn deeper_than(raw: &[RawNode], id: Id, budget: usize) -> bool {
    raw[id as usize].children.iter().any(|&child| {
        matches!(raw[child as usize].kind, RawKind::Element { .. })
            && (budget == 0 || deeper_than(raw, child, budget - 1))
    })
}

/// The first element named `html`, in document order.
fn find_html(raw: &[RawNode], id: Id) -> Option<Id> {
    if matches!(&raw[id as usize].kind, RawKind::Element { name, .. } if &*name.local == "html") {
        return Some(id);
    }
    raw[id as usize]
        .children
        .iter()
        .find_map(|&c| find_html(raw, c))
}

impl ElementData {
    fn new(tag: &str) -> ElementData {
        ElementData {
            tag: tag.to_string(),
            id: String::new(),
            classes: Vec::new(),
            attrs: Vec::new(),
            children: Vec::new(),
            foreign_src: String::new(),
            sibling: SiblingIndex {
                pos: 1,
                last: 1,
                type_pos: 1,
                type_last: 1,
            },
            prev_element: NO_PARENT,
        }
    }

    fn attr(&self, key: &str) -> Option<&str> {
        let i = self
            .attrs
            .binary_search_by(|(k, _)| k.as_str().cmp(key))
            .ok()?;
        Some(&self.attrs[i].1)
    }
}

impl<'a> ElementRef<'a> {
    fn data(&self) -> &'a ElementData {
        self.doc.element(self.id)
    }

    /// The element name: lowercase for an HTML element; for an inline
    /// `<svg>`, `svg`.
    pub fn tag(&self) -> &'a str {
        &self.data().tag
    }

    /// The `id` attribute; empty if there is none.
    pub fn id(&self) -> &'a str {
        &self.data().id
    }

    pub fn classes(&self) -> &'a [String] {
        &self.data().classes
    }

    /// The value of an attribute. The key is lowercase.
    pub fn attr(&self, key: &str) -> Option<&'a str> {
        self.data().attr(key)
    }

    /// The attributes, in key order.
    pub fn attrs(&self) -> impl Iterator<Item = (&'a str, &'a str)> {
        self.data()
            .attrs
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
    }

    pub fn parent(&self) -> Option<ElementRef<'a>> {
        let parent = self.doc.nodes[self.id as usize].parent;
        (parent != NO_PARENT).then_some(ElementRef {
            doc: self.doc,
            id: parent,
        })
    }

    /// The previous element sibling; `None` for the first element child.
    pub fn prev_sibling(&self) -> Option<ElementRef<'a>> {
        let prev = self.data().prev_element;
        (prev != NO_PARENT).then_some(ElementRef {
            doc: self.doc,
            id: prev,
        })
    }

    /// The element and text children, in order.
    pub fn children(&self) -> impl Iterator<Item = Child<'a>> + 'a {
        let doc = self.doc;
        self.data()
            .children
            .iter()
            .map(move |&id| match &doc.nodes[id as usize].kind {
                NodeKind::Element(_) => Child::Element(ElementRef { doc, id }),
                NodeKind::Text(text) => Child::Text(text),
            })
    }

    /// The markup of an inline `<svg>` subtree, if the element is the root
    /// of one. The SVG crate parses it; the subtree is not in this
    /// document. The markup has the names that the HTML parser repairs
    /// (`clipPath`, `viewBox`) and the namespace declarations that it
    /// implies.
    pub fn foreign_source(&self) -> Option<&'a str> {
        Some(self.data().foreign_src.as_str()).filter(|s| !s.is_empty())
    }

    /// The positions of the element among the element children of its
    /// parent. A root has 1 for each.
    pub fn sibling_index(&self) -> SiblingIndex {
        self.data().sibling
    }

    /// A number that identifies the element in its document.
    pub fn index(&self) -> usize {
        self.id as usize
    }
}

impl<'a> omnidoc_css::Node<'a> for ElementRef<'a> {
    fn tag(&self) -> &'a str {
        ElementRef::tag(self)
    }
    fn id(&self) -> &'a str {
        ElementRef::id(self)
    }
    fn classes(&self) -> &'a [String] {
        ElementRef::classes(self)
    }
    fn parent(&self) -> Option<Self> {
        ElementRef::parent(self)
    }
    fn prev_sibling(&self) -> Option<Self> {
        ElementRef::prev_sibling(self)
    }
    fn attr(&self, key: &str) -> Option<&'a str> {
        ElementRef::attr(self, key)
    }
    fn sibling_index(&self) -> Option<SiblingIndex> {
        Some(ElementRef::sibling_index(self))
    }
}

/// The user-agent stylesheet: the display defaults and the presentational
/// defaults that make HTML render as HTML. It is the lowest origin of the
/// cascade.
pub fn ua_stylesheet() -> &'static Stylesheet {
    static SHEET: OnceLock<Stylesheet> = OnceLock::new();
    SHEET.get_or_init(|| Stylesheet::parse(include_str!("ua.css")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn outline(el: ElementRef, out: &mut String) {
        out.push_str(&format!("<{}", el.tag()));
        for (k, v) in el.attrs() {
            out.push_str(&format!(" {k}={v:?}"));
        }
        out.push('>');
        for child in el.children() {
            match child {
                Child::Element(e) => outline(e, out),
                Child::Text(t) => out.push_str(&format!("{t:?}")),
            }
        }
        out.push_str(&format!("</{}>", el.tag()));
    }

    fn parse(src: &str) -> Document {
        Document::parse(src.as_bytes()).unwrap()
    }

    #[test]
    fn tree() {
        let doc = parse(
            "<!doctype html><title>T</title><p ID=a Class='x  y'>one<!-- c --><b>two</p>three&amp;",
        );
        let mut out = String::new();
        outline(doc.root(), &mut out);
        assert_eq!(
            out,
            "<html><head><title>\"T\"</title></head><body><p class=\"x  y\" id=\"a\">\"one\"<b>\"two\"</b></p><b>\"three&\"</b></body></html>"
        );
        let Some(Child::Element(body)) = doc.root().children().nth(1) else {
            panic!()
        };
        let Some(Child::Element(p)) = body.children().next() else {
            panic!()
        };
        assert_eq!(
            (p.id(), p.classes(), p.parent().map(|e| e.tag())),
            ("a", &["x".to_string(), "y".into()][..], Some("body"))
        );
        assert!(doc.root().parent().is_none());
        assert_eq!(parse("").root().tag(), "html");
    }

    #[test]
    fn sibling_indexes() {
        let doc = parse("<body><p>a</p>text<div></div><p>b</p><p>c</p>");
        let Some(Child::Element(body)) = doc.root().children().nth(1) else {
            panic!()
        };
        let got: Vec<_> = body
            .children()
            .filter_map(|c| match c {
                Child::Element(e) => Some(e.sibling_index()),
                Child::Text(_) => None,
            })
            .map(|s| (s.pos, s.last, s.type_pos, s.type_last))
            .collect();
        assert_eq!(
            got,
            [(1, 4, 1, 3), (2, 3, 1, 1), (3, 2, 2, 2), (4, 1, 3, 1)]
        );
        let root = doc.root().sibling_index();
        assert_eq!(
            (root.pos, root.last, root.type_pos, root.type_last),
            (1, 1, 1, 1)
        );
        // The previous element sibling skips the text.
        let prev: Vec<_> = body
            .children()
            .filter_map(|c| match c {
                Child::Element(e) => Some(e.prev_sibling().map(|p| p.tag())),
                Child::Text(_) => None,
            })
            .collect();
        assert_eq!(prev, [None, Some("p"), Some("div"), Some("p")]);
        assert!(doc.root().prev_sibling().is_none());
    }

    #[test]
    fn sheets_and_links() {
        let doc = parse(
            "<style>p { color: red }</style><style> </style><link rel=StyleSheet href=a.css><link rel=icon href=b>\
             <link rel=stylesheet><link rel=\u{17F}tylesheet href=c.css>\
             <body><style>q{}</style><svg><style>r{}</style></svg>",
        );
        let kinds: Vec<&str> = doc
            .sheets
            .iter()
            .map(|s| match &s.source {
                SheetSource::Style(_) => "style",
                SheetSource::Link(href) => href,
            })
            .collect();
        assert_eq!(kinds, ["style", "a.css", "style"]);
        assert!(ua_stylesheet().rules.len() > 10);
    }

    #[test]
    fn inline_svg() {
        let doc = parse(
            "<p>a<svg viewbox='0 0 1 1' WIDTH=5><lineargradient id=g gradientunits='userSpaceOnUse'/>\
             <use xlink:href='#g'/><text>x &lt; y</text><!--c--><foreignobject><p>q<br></p></foreignobject></svg>b",
        );
        let Some(Child::Element(body)) = doc.root().children().nth(1) else {
            panic!()
        };
        let Some(Child::Element(p)) = body.children().next() else {
            panic!()
        };
        let Some(Child::Element(svg)) = p.children().nth(1) else {
            panic!()
        };
        assert_eq!(
            (svg.tag(), svg.children().count(), svg.attr("viewbox")),
            ("svg", 0, Some("0 0 1 1"))
        );
        assert_eq!(
            svg.foreign_source(),
            Some(
                "<svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" viewBox=\"0 0 1 1\" \
                 width=\"5\"><linearGradient id=\"g\" gradientUnits=\"userSpaceOnUse\"></linearGradient>\
                 <use xlink:href=\"#g\"></use><text>x &lt; y</text><!--c--><foreignObject><p>q<br/></p></foreignObject></svg>"
            )
        );
        assert!(p.foreign_source().is_none());
    }

    #[test]
    fn nesting_limit() {
        let nested = |n: usize| format!("{}x{}", "<div>".repeat(n), "</div>".repeat(n));
        assert!(Document::parse(nested(510).as_bytes()).is_ok());
        assert_eq!(
            Document::parse(nested(511).as_bytes()).err(),
            Some(ParseError::TooDeeplyNested { depth: 511 })
        );
        // Void tags, and tags in a comment or a script, do not count.
        let flat = format!(
            "{}<!--{}--><script>{}</script>",
            "<br><img><span/></span>".repeat(600),
            "<div>".repeat(600),
            "<div>".repeat(600)
        );
        assert!(Document::parse(flat.as_bytes()).is_ok());
        assert!(Document::parse("<p>".repeat(511).as_bytes()).is_err());
        // `<span/>` is an open element: html, body and 510 spans are 512.
        assert!(Document::parse("<span/>".repeat(510).as_bytes()).is_ok());
        assert_eq!(
            Document::parse("<span/>".repeat(511).as_bytes()).err(),
            Some(ParseError::TooManyOpenElements)
        );
    }
}
