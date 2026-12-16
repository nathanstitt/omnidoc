//! The XML layer: a tokenizer with no namespace resolution, and an element
//! tree (prefixes kept as written, attribute order kept, character data,
//! CDATA, comments and processing instructions kept).
//!
//! The tokenizer is `quick-xml` (owner decision, 2026-12-01: a Rust XML
//! crate, and malformed XML can be rejected). A part that is not
//! well-formed is an error.

use quick_xml::events::attributes::AttrError;
use quick_xml::events::{BytesRef, BytesStart, Event};
use quick_xml::Reader;

use crate::escape::{is_xml_char, Escape};

/// Why XML data is not well-formed, or is refused.
#[derive(Clone, Debug, thiserror::Error)]
#[non_exhaustive]
pub enum XmlError {
    /// The tokenizer found a syntax error.
    #[error("malformed XML")]
    Syntax(#[from] quick_xml::Error),
    /// An attribute is malformed.
    #[error("malformed attribute")]
    Attr(#[from] AttrError),
    /// An element or attribute name is not an XML name, or has more than one
    /// colon.
    #[error("invalid name {0:?}")]
    Name(String),
    /// A reference that is not a character reference or one of the five
    /// predefined entities.
    #[error("invalid character entity &{0};")]
    Entity(String),
    /// An `&` in an attribute value with no `;` after it.
    #[error("unterminated character entity")]
    UnterminatedEntity,
    /// An attribute value has a `<`.
    #[error("unescaped < in an attribute value")]
    LessThanInAttr,
    /// Text or an attribute value has a character that XML does not allow.
    #[error("illegal character U+{:04X}", u32::from(*.0))]
    IllegalChar(char),
    /// An end element with no start element.
    #[error("unexpected end element {0:?}")]
    UnexpectedEnd(String),
    /// The data ends inside an element.
    #[error("unexpected end of data")]
    UnexpectedEof,
    /// The data has no element.
    #[error("no element")]
    NoElement,
    /// The XML declaration has a version other than 1.0.
    #[error("unsupported XML version {0:?}")]
    Version(String),
    /// The XML declaration has an encoding other than UTF-8.
    #[error("unsupported encoding {0:?}")]
    Encoding(String),
    /// A part has a DOCTYPE, which OOXML does not allow.
    #[error("DOCTYPE not allowed")]
    Doctype,
    /// Text that is not white space, or CDATA, before or after the root
    /// element (XML 1.0 §2.1).
    #[error("text outside the root element")]
    TextOutsideRoot,
    /// A second element after the root element (XML 1.0 §2.1).
    #[error("element {0:?} after the root element")]
    AfterRoot(String),
    /// An element that the schema allows once, repeated.
    #[error(transparent)]
    Repeated(#[from] crate::unmarshal::Repeated),
}

/// An attribute as written: `space` is the prefix (`r` of `r:id`).
#[derive(Clone, Debug, PartialEq)]
pub struct Attr {
    pub space: String,
    pub key: String,
    pub value: String,
}

impl Attr {
    /// The name as written (`r:id`).
    pub fn full_key(&self) -> String {
        if self.space.is_empty() {
            self.key.clone()
        } else {
            format!("{}:{}", self.space, self.key)
        }
    }
}

/// One token.
#[derive(Clone, Debug, PartialEq)]
pub enum Token {
    Start {
        space: String,
        local: String,
        attrs: Vec<Attr>,
    },
    End {
        space: String,
        local: String,
    },
    /// Character data with the references replaced and the line ends `\n`.
    Text {
        data: String,
        cdata: bool,
    },
    Comment(String),
    ProcInst {
        target: String,
        inst: String,
    },
    Directive(String),
}

/// Whether `name` is an XML name. The tokenizer takes the bytes of a tag to
/// white space as its name, so `<a:b="x">` and `<p w<x="1">` come here and
/// are rejected.
fn is_name(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_alphabetic() || first == '_' || first == ':')
        && chars.all(|c| c.is_alphanumeric() || matches!(c, '_' | ':' | '.' | '-' | '\u{B7}'))
}

/// The prefix and the local name of a name: one colon divides them; a name
/// with two colons is an error.
fn split_name(name: &str) -> Result<(String, String), XmlError> {
    if !is_name(name) {
        return Err(XmlError::Name(name.to_string()));
    }
    let colons = name.bytes().filter(|&b| b == b':').count();
    if colons > 1 {
        return Err(XmlError::Name(name.to_string()));
    }
    Ok(match name.split_once(':') {
        Some((space, local)) if !space.is_empty() && !local.is_empty() => {
            (space.to_string(), local.to_string())
        }
        _ => (String::new(), name.to_string()),
    })
}

/// Normalizes the line ends: `\r\n` and `\r` become `\n` (XML 1.0 §2.11).
fn normalize_newlines(mut s: String) -> String {
    if s.contains('\r') {
        s = s.replace("\r\n", "\n").replace('\r', "\n");
    }
    s
}

/// A reference: a character reference or one of the five predefined
/// entities. Another name is an error.
fn resolve_ref(name: &str) -> Result<String, XmlError> {
    if name.starts_with('#') {
        return match BytesRef::new(name).resolve_char_ref() {
            Ok(Some(c)) => Ok(c.to_string()),
            _ => Err(XmlError::Entity(name.to_string())),
        };
    }
    // Not `quick_xml::escape::resolve_predefined_entity`: with the feature
    // `escape-html`, which another crate of the workspace turns on, it also
    // knows the HTML entities, and an XML part has only the five.
    let text = match name {
        "lt" => "<",
        "gt" => ">",
        "amp" => "&",
        "apos" => "'",
        "quot" => "\"",
        _ => return Err(XmlError::Entity(name.to_string())),
    };
    Ok(text.to_string())
}

/// An attribute value with the references replaced and the line ends
/// `\n`. The other white space of a value is not normalized.
fn attr_value(raw: &str) -> Result<String, XmlError> {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let semi = rest[amp..].find(';').ok_or(XmlError::UnterminatedEntity)?;
        out.push_str(&resolve_ref(&rest[amp + 1..amp + semi])?);
        rest = &rest[amp + semi + 1..];
    }
    if rest.contains('<') {
        return Err(XmlError::LessThanInAttr);
    }
    out.push_str(rest);
    Ok(normalize_newlines(out))
}

fn start_token(start: &BytesStart<'_>) -> Result<Token, XmlError> {
    let (space, local) = split_name(start.name().as_ref())?;
    let mut attrs = Vec::new();
    for a in start.attributes() {
        let a = a?;
        let (space, key) = split_name(a.key.as_ref())?;
        attrs.push(Attr {
            space,
            key,
            value: checked(attr_value(&a.value)?)?,
        });
    }
    Ok(Token::Start {
        space,
        local,
        attrs,
    })
}

/// The tokens of a part, in order, with no namespace resolution: the text
/// between two markup items is one token (its references included), and a
/// CDATA section is its own token. The iterator ends after an error.
pub struct Tokenizer<'a> {
    reader: Reader<&'a [u8]>,
    event_start: usize,
    /// Text read before a token that ends it.
    text: Option<String>,
    pending: Option<Result<Token, XmlError>>,
    done: bool,
}

impl<'a> Tokenizer<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        let mut reader = Reader::from_reader(data);
        let config = reader.config_mut();
        config.expand_empty_elements = true;
        config.check_end_names = true;
        Tokenizer {
            reader,
            event_start: 0,
            text: None,
            pending: None,
            done: false,
        }
    }

    pub(crate) fn event_range(&self) -> std::ops::Range<usize> {
        self.event_start..self.reader.buffer_position() as usize
    }

    fn raw_next(&mut self) -> Option<Result<Token, XmlError>> {
        loop {
            self.event_start = self.reader.buffer_position() as usize;
            let event = match self.reader.read_event() {
                Ok(e) => e,
                Err(e) => return Some(Err(e.into())),
            };
            let token = match event {
                Event::Start(s) => start_token(&s),
                Event::End(e) => {
                    split_name(e.name().as_ref()).map(|(space, local)| Token::End { space, local })
                }
                Event::Empty(_) => unreachable!("empty elements are expanded"),
                Event::Text(t) => {
                    // Normalize literal line ends before appending any
                    // character references, whose values must stay exact.
                    self.text
                        .get_or_insert_with(String::new)
                        .push_str(&t.xml10_content());
                    continue;
                }
                Event::GeneralRef(r) => {
                    match resolve_ref(&r) {
                        Ok(v) => self.text.get_or_insert_with(String::new).push_str(&v),
                        Err(e) => return Some(Err(e)),
                    }
                    continue;
                }
                Event::CData(c) => checked(normalize_newlines(c.to_string()))
                    .map(|data| Token::Text { data, cdata: true }),
                Event::Comment(c) => Ok(Token::Comment(normalize_newlines(c.to_string()))),
                Event::Decl(d) => {
                    let inst = d.get(3..).unwrap_or_default();
                    Ok(Token::ProcInst {
                        target: "xml".into(),
                        inst: inst.trim_start().to_string(),
                    })
                }
                Event::PI(p) => {
                    let content: &str = &p;
                    let (target, inst) = content
                        .split_once(|c: char| c.is_ascii_whitespace())
                        .unwrap_or((content, ""));
                    Ok(Token::ProcInst {
                        target: target.to_string(),
                        inst: inst.trim_start().to_string(),
                    })
                }
                Event::DocType(d) => Ok(Token::Directive(format!("DOCTYPE {}", &*d))),
                Event::Eof => return None,
            };
            return Some(token);
        }
    }
}

impl Iterator for Tokenizer<'_> {
    type Item = Result<Token, XmlError>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.done {
            return None;
        }
        if let Some(t) = self.pending.take() {
            if t.is_err() {
                self.done = true;
            }
            return Some(t);
        }
        let next = self.raw_next();
        if let Some(text) = self.text.take() {
            let text = checked(text);
            if text.is_err() {
                self.done = true;
            } else {
                self.pending = next;
            }
            return Some(text.map(|data| Token::Text { data, cdata: false }));
        }
        match next {
            Some(Err(e)) => {
                self.done = true;
                Some(Err(e))
            }
            other => other,
        }
    }
}

/// A node of the tree.
#[derive(Clone, Debug, PartialEq)]
pub enum Node {
    Element(Element),
    Text { data: String, cdata: bool },
    Comment(String),
    ProcInst { target: String, inst: String },
    Directive(String),
}

/// An element: `space` is the prefix as written.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Element {
    pub space: String,
    pub tag: String,
    pub attrs: Vec<Attr>,
    pub children: Vec<Node>,
}

impl Element {
    pub fn new(tag: &str) -> Element {
        let (space, tag) = match tag.split_once(':') {
            Some((s, t)) => (s.to_string(), t.to_string()),
            None => (String::new(), tag.to_string()),
        };
        Element {
            space,
            tag,
            ..Default::default()
        }
    }

    /// The name as written (`x14:cfRule`).
    pub(crate) fn full_tag(&self) -> String {
        if self.space.is_empty() {
            self.tag.clone()
        } else {
            format!("{}:{}", self.space, self.tag)
        }
    }

    /// The value of the first attribute with the key; a key
    /// with no prefix matches each prefix.
    pub fn attr(&self, key: &str) -> Option<&str> {
        let (space, key) = match key.split_once(':') {
            Some((s, k)) => (s, k),
            None => ("", key),
        };
        self.attrs
            .iter()
            .find(|a| (space.is_empty() || a.space == space) && a.key == key)
            .map(|a| a.value.as_str())
    }

    pub fn attr_or<'a>(&'a self, key: &str, default: &'a str) -> &'a str {
        self.attr(key).unwrap_or(default)
    }

    /// The child elements.
    pub fn elements(&self) -> impl Iterator<Item = &Element> {
        self.children.iter().filter_map(|n| match n {
            Node::Element(e) => Some(e),
            _ => None,
        })
    }

    /// The child elements with the local name.
    pub fn children_named<'a>(&'a self, local: &'a str) -> impl Iterator<Item = &'a Element> {
        self.elements().filter(move |e| e.tag == local)
    }

    /// The first child element with the local name.
    pub fn child(&self, local: &str) -> Option<&Element> {
        self.elements().find(|e| e.tag == local)
    }

    /// The character data before the first child element
    /// (a comment does not end it).
    pub fn text(&self) -> String {
        let mut text = String::new();
        for n in &self.children {
            match n {
                Node::Text { data, .. } => text.push_str(data),
                Node::Comment(_) => {}
                _ => break,
            }
        }
        text
    }

    /// Whether [`Element::attr`] finds the key.
    pub fn has_attr(&self, key: &str) -> bool {
        self.attr(key).is_some()
    }

    /// Sets the attribute with the same prefix and key,
    /// or append it.
    pub fn create_attr(&mut self, key: &str, value: &str) {
        let (space, key) = key.split_once(':').unwrap_or(("", key));
        match self
            .attrs
            .iter_mut()
            .find(|a| a.space == space && a.key == key)
        {
            Some(a) => a.value = value.to_string(),
            None => self.attrs.push(Attr {
                space: space.to_string(),
                key: key.to_string(),
                value: value.to_string(),
            }),
        }
    }

    /// Removes the first attribute with exactly this prefix
    /// and key.
    pub fn remove_attr(&mut self, key: &str) {
        let (space, key) = key.split_once(':').unwrap_or(("", key));
        if let Some(i) = self
            .attrs
            .iter()
            .position(|a| a.space == space && a.key == key)
        {
            self.attrs.remove(i);
        }
    }

    /// The character data before the first other token
    /// becomes `text` (none when `text` is empty).
    pub fn set_text(&mut self, text: &str) {
        let end = self
            .children
            .iter()
            .position(|n| !matches!(n, Node::Text { .. }))
            .unwrap_or(self.children.len());
        self.children.drain(..end);
        if !text.is_empty() {
            self.children.insert(
                0,
                Node::Text {
                    data: text.to_string(),
                    cdata: false,
                },
            );
        }
    }

    /// Appends a new child element with the tag; the new child.
    pub fn create_element(&mut self, tag: &str) -> &mut Element {
        self.add_child(Element::new(tag))
    }

    /// Appends a child element; the added child.
    pub fn add_child(&mut self, el: Element) -> &mut Element {
        self.children.push(Node::Element(el));
        match self.children.last_mut() {
            Some(Node::Element(e)) => e,
            _ => unreachable!(),
        }
    }

    /// Inserts a child element at `index` (at the end when `index` is past
    /// it); the inserted child.
    pub fn insert_child_at(&mut self, index: usize, el: Element) -> &mut Element {
        let index = index.min(self.children.len());
        self.children.insert(index, Node::Element(el));
        self.known_element_mut(index)
    }

    /// The child element at an index that holds one (an index from
    /// `index_of`, or of an element just inserted).
    fn known_element_mut(&mut self, index: usize) -> &mut Element {
        match &mut self.children[index] {
            Node::Element(e) => e,
            _ => unreachable!("token {index} is not an element"),
        }
    }

    /// The token indices of the child elements with the local name.
    pub fn indices_named(&self, local: &str) -> Vec<usize> {
        self.children
            .iter()
            .enumerate()
            .filter(|(_, n)| matches!(n, Node::Element(e) if e.tag == local))
            .map(|(i, _)| i)
            .collect()
    }

    /// The token indices of the child elements.
    pub fn element_indices(&self) -> Vec<usize> {
        self.children
            .iter()
            .enumerate()
            .filter(|(_, n)| matches!(n, Node::Element(_)))
            .map(|(i, _)| i)
            .collect()
    }

    /// The token index of the first child element with the local name.
    pub fn index_of(&self, local: &str) -> Option<usize> {
        self.children
            .iter()
            .position(|n| matches!(n, Node::Element(e) if e.tag == local))
    }

    /// The child element at a token index; `None` if the index is past the
    /// children or the token there is not an element.
    pub fn element_at(&self, index: usize) -> Option<&Element> {
        match self.children.get(index)? {
            Node::Element(e) => Some(e),
            _ => None,
        }
    }

    /// The child element at a token index, for a change; `None` if the
    /// index is past the children or the token there is not an element.
    pub fn element_at_mut(&mut self, index: usize) -> Option<&mut Element> {
        match self.children.get_mut(index)? {
            Node::Element(e) => Some(e),
            _ => None,
        }
    }

    /// The first child element with the local name.
    pub fn child_mut(&mut self, local: &str) -> Option<&mut Element> {
        let i = self.index_of(local)?;
        self.element_at_mut(i)
    }

    /// The child elements, for mutation.
    pub fn elements_mut(&mut self) -> impl Iterator<Item = &mut Element> {
        self.children.iter_mut().filter_map(|n| match n {
            Node::Element(e) => Some(e),
            _ => None,
        })
    }

    /// Removes the first child element with the local name.
    pub fn remove_child_named(&mut self, local: &str) -> Option<Element> {
        let i = self.index_of(local)?;
        match self.children.remove(i) {
            Node::Element(e) => Some(e),
            _ => None,
        }
    }

    /// Removes the child token at an index.
    pub fn remove_at(&mut self, index: usize) -> Node {
        self.children.remove(index)
    }

    /// The child with the local name,
    /// created at its place in the schema sequence `order` when absent (an
    /// unknown name is appended).
    pub fn ensure_child_in_order(&mut self, name: &str, order: &[&str]) -> &mut Element {
        if let Some(i) = self.index_of(name) {
            return self.known_element_mut(i);
        }
        let rank = |n: &str| order.iter().position(|o| *o == n);
        let el = Element::new(name);
        let Some(mine) = rank(name) else {
            return self.add_child(el);
        };
        let before = self.children.iter().position(|n| match n {
            Node::Element(e) => rank(&e.tag).is_some_and(|r| r > mine),
            _ => false,
        });
        match before {
            Some(i) => self.insert_child_at(i, el),
            None => self.add_child(el),
        }
    }

    /// The bytes of a document with this element as its root.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = String::new();
        self.write(&mut out);
        out.into_bytes()
    }

    fn write(&self, out: &mut String) {
        out.push('<');
        out.push_str(&self.full_tag());
        for a in &self.attrs {
            out.push(' ');
            out.push_str(&a.full_key());
            out.push_str("=\"");
            Escape::DOM.escape_into(out, &a.value);
            out.push('"');
        }
        if self.children.is_empty() {
            out.push_str("/>");
            return;
        }
        out.push('>');
        for n in &self.children {
            n.write(out);
        }
        out.push_str("</");
        out.push_str(&self.full_tag());
        out.push('>');
    }
}

impl Node {
    fn write(&self, out: &mut String) {
        match self {
            Node::Element(e) => e.write(out),
            Node::Text { data, cdata: true } => {
                out.push_str("<![CDATA[");
                out.push_str(data);
                out.push_str("]]>");
            }
            Node::Text { data, .. } => Escape::DOM_TEXT.escape_into(out, data),
            Node::Comment(c) => {
                out.push_str("<!--");
                out.push_str(c);
                out.push_str("-->");
            }
            Node::ProcInst { target, inst } => {
                out.push_str("<?");
                out.push_str(target);
                if !inst.is_empty() {
                    out.push(' ');
                    out.push_str(inst);
                }
                out.push_str("?>");
            }
            Node::Directive(d) => {
                out.push_str("<!");
                out.push_str(d);
                out.push('>');
            }
        }
    }
}

/// Checks the characters of character data, a CDATA section or an
/// attribute value (its references resolved): a character that XML does
/// not allow is an error.
fn checked(s: String) -> Result<String, XmlError> {
    match s.chars().find(|&c| !is_xml_char(c)) {
        Some(c) => Err(XmlError::IllegalChar(c)),
        None => Ok(s),
    }
}

/// A parsed part: the tokens at the top level, the root element among them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Part {
    pub nodes: Vec<Node>,
}

impl Part {
    /// The tree of a well-formed part: at most one element at the top, and
    /// beside it only comments, processing instructions and white space
    /// (XML 1.0 §2.1). A DOCTYPE is refused. A leading byte order mark is
    /// the encoding signature, not a node (the tokenizer skips it), so
    /// [`Part::to_bytes`] writes no mark.
    pub fn parse(data: &[u8]) -> Result<Part, XmlError> {
        let mut top: Vec<Node> = Vec::new();
        let mut stack: Vec<Element> = Vec::new();
        let mut has_root = false;
        for token in Tokenizer::new(data) {
            let node = match token? {
                Token::Start { local, .. } if stack.is_empty() && has_root => {
                    return Err(XmlError::AfterRoot(local));
                }
                Token::Text { data, cdata }
                    if stack.is_empty() && (cdata || !crate::unmarshal::is_xml_space(&data)) =>
                {
                    return Err(XmlError::TextOutsideRoot);
                }
                Token::Start {
                    space,
                    local,
                    attrs,
                } => {
                    stack.push(Element {
                        space,
                        tag: local,
                        attrs,
                        children: Vec::new(),
                    });
                    continue;
                }
                Token::End { local, .. } => {
                    let Some(done) = stack.pop() else {
                        return Err(XmlError::UnexpectedEnd(local));
                    };
                    has_root |= stack.is_empty();
                    Node::Element(done)
                }
                Token::Text { data, cdata } => Node::Text { data, cdata },
                Token::Comment(c) => Node::Comment(c),
                Token::ProcInst { target, inst } => Node::ProcInst { target, inst },
                Token::Directive(_) => return Err(XmlError::Doctype),
            };
            match stack.last_mut() {
                Some(parent) => parent.children.push(node),
                None => top.push(node),
            }
        }
        if !stack.is_empty() {
            return Err(XmlError::UnexpectedEof);
        }
        Ok(Part { nodes: top })
    }

    /// The bytes of the part, with no XML declaration added.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = String::new();
        for n in &self.nodes {
            n.write(&mut out);
        }
        out.into_bytes()
    }

    pub fn root_mut(&mut self) -> Option<&mut Element> {
        self.nodes.iter_mut().find_map(|n| match n {
            Node::Element(e) => Some(e),
            _ => None,
        })
    }

    pub fn root(&self) -> Option<&Element> {
        self.nodes.iter().find_map(|n| match n {
            Node::Element(e) => Some(e),
            _ => None,
        })
    }
}

/// Whether two elements are equal: the same prefixed name, the same
/// attributes in any order, the same text, and equal child elements in
/// order.
pub fn equal(a: &Element, b: &Element) -> bool {
    if a.space != b.space || a.tag != b.tag || a.attrs.len() != b.attrs.len() {
        return false;
    }
    let key = |x: &Attr| format!("{}:{}={}", x.space, x.key, x.value);
    let mut ak: Vec<String> = a.attrs.iter().map(key).collect();
    let mut bk: Vec<String> = b.attrs.iter().map(key).collect();
    ak.sort();
    bk.sort();
    if ak != bk || a.text() != b.text() {
        return false;
    }
    let (ac, bc): (Vec<&Element>, Vec<&Element>) = (a.elements().collect(), b.elements().collect());
    ac.len() == bc.len() && ac.iter().zip(&bc).all(|(x, y)| equal(x, y))
}

/// The namespace URI that `prefix` is bound to on the path `ancestors`
/// (outermost first): the nearest `xmlns:prefix` declaration; "" when it
/// is not bound.
pub fn namespace_uri<'a>(ancestors: &[&'a Element], prefix: &str) -> &'a str {
    for el in ancestors.iter().rev() {
        if let Some(a) = el
            .attrs
            .iter()
            .find(|a| a.space == "xmlns" && a.key == prefix)
        {
            return &a.value;
        }
    }
    ""
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn literal_and_referenced_line_ends() {
        let p = Part::parse(b"<a>\r\n&#13;\n\r&#10;</a>").unwrap();
        let text = "\n\r\n\n\n";
        assert_eq!(p.root().unwrap().text(), text);
        let saved = p.to_bytes();
        assert_eq!(saved, b"<a>\n&#13;\n\n\n</a>");
        assert_eq!(Part::parse(&saved).unwrap().root().unwrap().text(), text);
    }

    #[test]
    fn tokens_and_tree() {
        let src = b"<?xml version=\"1.0\"?>\r\n<a x:y=\"1&amp;2\r\n\"><b>t&lt;u<![CDATA[v]]>w</b><!--c--></a>";
        let part = Part::parse(src).unwrap();
        let root = part.root().unwrap();
        assert_eq!(root.attrs[0].space, "x");
        assert_eq!(root.attrs[0].value, "1&2\n");
        let b = root.child("b").unwrap();
        assert_eq!(b.text(), "t<uvw");
        assert_eq!(b.children.len(), 3);
        assert_eq!(
            String::from_utf8(root.to_bytes()).unwrap(),
            "<a x:y=\"1&amp;2\n\"><b>t&lt;u<![CDATA[v]]>w</b><!--c--></a>"
        );
        assert!(matches!(
            Part::parse(b"<a>&nbsp;</a>"),
            Err(XmlError::Entity(e)) if e == "nbsp"
        ));
        assert!(matches!(Part::parse(b"<a></b>"), Err(XmlError::Syntax(_))));
        assert!(matches!(
            Part::parse(b"<!DOCTYPE a><a/>"),
            Err(XmlError::Doctype)
        ));
    }

    // XML 1.0 §2.1: a document has one root element; outside it only
    // comments, processing instructions and white space.
    #[test]
    fn one_root_and_no_text_outside_it() {
        let part = Part::parse(b"<!--c-->\n<a/>\r\n<?p?> <!--d-->").unwrap();
        assert_eq!(part.root().map(|r| r.tag.as_str()), Some("a"));
        assert_eq!(part.to_bytes(), b"<!--c-->\n<a/>\n<?p?> <!--d-->");
        assert!(matches!(
            Part::parse(b"<a/><b/>"),
            Err(XmlError::AfterRoot(t)) if t == "b"
        ));
        assert!(matches!(
            Part::parse(b"<a/>x"),
            Err(XmlError::TextOutsideRoot)
        ));
        assert!(matches!(
            Part::parse(b"x<a/>"),
            Err(XmlError::TextOutsideRoot)
        ));
        assert!(matches!(
            Part::parse(b"<a/><![CDATA[ ]]>"),
            Err(XmlError::TextOutsideRoot)
        ));
    }

    // A byte order mark is the encoding signature, not character data (XML
    // 1.0 §4.3.3, Appendix F): the tree does not keep it, and the output
    // has no mark.
    #[test]
    fn byte_order_mark_is_not_text() {
        let part = Part::parse(b"\xEF\xBB\xBF<?xml version=\"1.0\"?><a>t</a>").unwrap();
        assert!(
            matches!(part.nodes[0], Node::ProcInst { .. }),
            "{:?}",
            part.nodes
        );
        assert_eq!(
            String::from_utf8(part.to_bytes()).unwrap(),
            "<?xml version=\"1.0\"?><a>t</a>"
        );
        assert_eq!(Part::parse(b"\xEF\xBB\xBF<a/>").unwrap().nodes.len(), 1);
    }
}
