//! The tree that the HTML tree builder makes: an arena of nodes, and the
//! token counter for the nesting limit.

use std::borrow::Cow;
use std::cell::{Cell, RefCell};

use html5ever::tendril::StrTendril;
use html5ever::tokenizer::{TagKind, Token, TokenSink, TokenSinkResult};
use html5ever::tree_builder::{ElemName, ElementFlags, NodeOrText, QuirksMode, TreeSink};
use html5ever::{ns, Attribute, LocalName, Namespace, QualName};

pub(crate) type Id = u32;
pub(crate) const NO_PARENT: Id = u32::MAX;

pub(crate) enum RawKind {
    Document,
    Element {
        name: QualName,
        attrs: Vec<Attribute>,
        /// A MathML `annotation-xml` element whose `encoding` makes it an
        /// HTML integration point.
        mathml_html_integration_point: bool,
    },
    Text(String),
    Comment(StrTendril),
}

pub(crate) struct RawNode {
    pub kind: RawKind,
    pub parent: Id,
    pub children: Vec<Id>,
}

/// The arena. Node 0 is the document.
#[derive(Default)]
pub(crate) struct Sink {
    nodes: RefCell<Vec<RawNode>>,
}

impl Sink {
    pub(crate) fn new() -> Sink {
        let document = RawNode {
            kind: RawKind::Document,
            parent: NO_PARENT,
            children: Vec::new(),
        };
        Sink {
            nodes: RefCell::new(vec![document]),
        }
    }

    pub(crate) fn into_nodes(self) -> Vec<RawNode> {
        self.nodes.into_inner()
    }

    fn push(&self, kind: RawKind) -> Id {
        let mut nodes = self.nodes.borrow_mut();
        nodes.push(RawNode {
            kind,
            parent: NO_PARENT,
            children: Vec::new(),
        });
        (nodes.len() - 1) as Id
    }

    fn detach(nodes: &mut [RawNode], target: Id) {
        let parent = std::mem::replace(&mut nodes[target as usize].parent, NO_PARENT);
        if parent != NO_PARENT {
            nodes[parent as usize].children.retain(|&c| c != target);
        }
    }

    /// Puts a node or text in `parent` at `index` (at the end if `None`).
    /// Text goes into the text node before the position, if there is one.
    fn insert(&self, parent: Id, index: Option<usize>, child: NodeOrText<Id>) {
        let mut nodes = self.nodes.borrow_mut();
        let index = index.unwrap_or(nodes[parent as usize].children.len());
        match child {
            NodeOrText::AppendNode(node) => {
                // A node that has a parent is moved; its index can change.
                let before = nodes[parent as usize].children.get(index).copied();
                Sink::detach(&mut nodes, node);
                let children = &mut nodes[parent as usize].children;
                let index = before
                    .and_then(|b| children.iter().position(|&c| c == b))
                    .unwrap_or(children.len());
                children.insert(index, node);
                nodes[node as usize].parent = parent;
            }
            NodeOrText::AppendText(text) => {
                let previous = index
                    .checked_sub(1)
                    .map(|i| nodes[parent as usize].children[i]);
                if let Some(RawKind::Text(existing)) = previous.map(|p| &mut nodes[p as usize].kind)
                {
                    existing.push_str(&text);
                    return;
                }
                nodes.push(RawNode {
                    kind: RawKind::Text(text.to_string()),
                    parent,
                    children: Vec::new(),
                });
                let id = (nodes.len() - 1) as Id;
                nodes[parent as usize].children.insert(index, id);
            }
        }
    }
}

/// The name of an element, by value: the arena is in a `RefCell`, so a
/// borrow of the name cannot be returned.
#[derive(Debug)]
pub(crate) struct Name(QualName);

impl ElemName for Name {
    fn ns(&self) -> &Namespace {
        &self.0.ns
    }
    fn local_name(&self) -> &LocalName {
        &self.0.local
    }
}

impl TreeSink for Sink {
    type Handle = Id;
    type Output = Sink;
    type ElemName<'a> = Name;

    fn finish(self) -> Sink {
        self
    }

    fn parse_error(&self, _: Cow<'static, str>) {}

    fn get_document(&self) -> Id {
        0
    }

    fn elem_name(&self, target: &Id) -> Name {
        match &self.nodes.borrow()[*target as usize].kind {
            RawKind::Element { name, .. } => Name(name.clone()),
            _ => Name(QualName::new(None, ns!(), LocalName::from(""))),
        }
    }

    fn create_element(&self, name: QualName, attrs: Vec<Attribute>, _: ElementFlags) -> Id {
        let mathml_html_integration_point = name.ns == ns!(mathml)
            && &*name.local == "annotation-xml"
            && attrs.iter().any(|a| {
                a.name.ns == ns!()
                    && &*a.name.local == "encoding"
                    && (a.value.eq_ignore_ascii_case("text/html")
                        || a.value.eq_ignore_ascii_case("application/xhtml+xml"))
            });
        self.push(RawKind::Element {
            name,
            attrs,
            mathml_html_integration_point,
        })
    }

    fn create_comment(&self, text: StrTendril) -> Id {
        self.push(RawKind::Comment(text))
    }

    fn create_pi(&self, _: StrTendril, data: StrTendril) -> Id {
        self.push(RawKind::Comment(data))
    }

    fn append(&self, parent: &Id, child: NodeOrText<Id>) {
        self.insert(*parent, None, child);
    }

    fn append_based_on_parent_node(&self, element: &Id, prev_element: &Id, child: NodeOrText<Id>) {
        if self.nodes.borrow()[*element as usize].parent != NO_PARENT {
            self.append_before_sibling(element, child);
        } else {
            self.append(prev_element, child);
        }
    }

    fn append_doctype_to_document(&self, _: StrTendril, _: StrTendril, _: StrTendril) {}

    /// The content of a `<template>` is its children, as in the Go parser.
    fn get_template_contents(&self, target: &Id) -> Id {
        *target
    }

    fn same_node(&self, x: &Id, y: &Id) -> bool {
        x == y
    }

    fn set_quirks_mode(&self, _: QuirksMode) {}

    fn append_before_sibling(&self, sibling: &Id, child: NodeOrText<Id>) {
        let (parent, index) = {
            let nodes = self.nodes.borrow();
            let parent = nodes[*sibling as usize].parent;
            if parent == NO_PARENT {
                return;
            }
            (
                parent,
                nodes[parent as usize]
                    .children
                    .iter()
                    .position(|c| c == sibling),
            )
        };
        self.insert(parent, index, child);
    }

    fn add_attrs_if_missing(&self, target: &Id, attrs: Vec<Attribute>) {
        if let RawKind::Element {
            attrs: existing, ..
        } = &mut self.nodes.borrow_mut()[*target as usize].kind
        {
            for attr in attrs {
                if !existing.iter().any(|e| e.name == attr.name) {
                    existing.push(attr);
                }
            }
        }
    }

    fn remove_from_parent(&self, target: &Id) {
        Sink::detach(&mut self.nodes.borrow_mut(), *target);
    }

    fn reparent_children(&self, node: &Id, new_parent: &Id) {
        let mut nodes = self.nodes.borrow_mut();
        let children = std::mem::take(&mut nodes[*node as usize].children);
        for &child in &children {
            nodes[child as usize].parent = *new_parent;
        }
        nodes[*new_parent as usize].children.extend(children);
    }

    fn is_mathml_annotation_xml_integration_point(&self, handle: &Id) -> bool {
        matches!(
            self.nodes.borrow()[*handle as usize].kind,
            RawKind::Element {
                mathml_html_integration_point: true,
                ..
            }
        )
    }
}

/// The elements that are never on the stack of open elements.
const VOID_ELEMENTS: [&str; 14] = [
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
    "track", "wbr",
];

/// The token sink between the tokenizer and the tree builder. It measures
/// the nesting of tags as Go does: each start tag that is not void and not
/// self-closing is one level, and each end tag closes one. Above `limit`
/// the tree builder gets no more tokens.
pub(crate) struct NestingCounter<S> {
    pub inner: S,
    limit: usize,
    depth: Cell<usize>,
    deepest: Cell<usize>,
}

impl<S> NestingCounter<S> {
    pub(crate) fn new(inner: S, limit: usize) -> Self {
        NestingCounter {
            inner,
            limit,
            depth: Cell::new(0),
            deepest: Cell::new(0),
        }
    }

    /// The deepest nesting, if it is above the limit.
    pub(crate) fn exceeded(&self) -> Option<usize> {
        Some(self.deepest.get()).filter(|&d| d > self.limit)
    }
}

impl<S: TokenSink> TokenSink for NestingCounter<S> {
    type Handle = S::Handle;

    fn process_token(&self, token: Token, line_number: u64) -> TokenSinkResult<S::Handle> {
        if self.exceeded().is_some() {
            return TokenSinkResult::Continue;
        }
        if let Token::TagToken(tag) = &token {
            match tag.kind {
                TagKind::StartTag if !tag.self_closing && !VOID_ELEMENTS.contains(&&*tag.name) => {
                    let depth = self.depth.get() + 1;
                    self.depth.set(depth);
                    if depth > self.deepest.get() {
                        self.deepest.set(depth);
                        if depth > self.limit {
                            return TokenSinkResult::Continue;
                        }
                    }
                }
                TagKind::EndTag => self.depth.set(self.depth.get().saturating_sub(1)),
                TagKind::StartTag => {}
            }
        }
        self.inner.process_token(token, line_number)
    }

    fn end(&self) {
        if self.exceeded().is_none() {
            self.inner.end();
        }
    }

    fn adjusted_current_node_present_but_not_in_html_namespace(&self) -> bool {
        self.inner
            .adjusted_current_node_present_but_not_in_html_namespace()
    }
}
