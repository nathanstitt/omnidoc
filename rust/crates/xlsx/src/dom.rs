//! The XML layer: a tokenizer with the tokens of Go `encoding/xml`
//! (`RawToken`), and an element tree with the content of a
//! `github.com/beevik/etree` document (prefixes kept as written, attribute
//! order kept, character data, CDATA, comments and processing instructions
//! kept).
//!
//! The tokenizer is `quick-xml` (owner decision, 2026-12-01: a Rust XML
//! crate, and malformed XML can be rejected). A part that is not
//! well-formed is an error; the two tokenizers do not stop at the same place
//! in each malformed part.

use quick_xml::events::{BytesRef, BytesStart, Event};
use quick_xml::Reader;

/// An XML error. The text is the `quick-xml` text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct XmlError(pub String);

impl std::fmt::Display for XmlError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for XmlError {}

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

/// Go `nsname`: one colon divides the prefix and the local name; a name
/// with two colons is an error.
fn split_name(name: &str) -> Result<(String, String), XmlError> {
    let colons = name.bytes().filter(|&b| b == b':').count();
    if colons > 1 {
        return Err(XmlError(format!("invalid name {name:?}")));
    }
    Ok(match name.split_once(':') {
        Some((space, local)) if !space.is_empty() && !local.is_empty() => {
            (space.to_string(), local.to_string())
        }
        _ => (String::new(), name.to_string()),
    })
}

/// Line ends as Go reads them: `\r\n` and `\r` are `\n`.
fn normalize_newlines(mut s: String) -> String {
    if s.contains('\r') {
        s = s.replace("\r\n", "\n").replace('\r', "\n");
    }
    s
}

/// A reference: a character reference or one of the five predefined
/// entities. Another name is an error (Go strict mode).
fn resolve_ref(name: &str) -> Result<String, XmlError> {
    if name.starts_with('#') {
        return match BytesRef::new(name).resolve_char_ref() {
            Ok(Some(c)) => Ok(c.to_string()),
            _ => Err(XmlError(format!("invalid character entity &{name};"))),
        };
    }
    // Not `quick_xml::escape::resolve_predefined_entity`: with the feature
    // `escape-html`, which another crate of the workspace turns on, it also
    // knows the HTML entities, and Go does not.
    let text = match name {
        "lt" => "<",
        "gt" => ">",
        "amp" => "&",
        "apos" => "'",
        "quot" => "\"",
        _ => return Err(XmlError(format!("invalid character entity &{name};"))),
    };
    Ok(text.to_string())
}

/// An attribute value with the references replaced and the line ends
/// `\n`. Go does not normalize the other white space of a value.
fn attr_value(raw: &str) -> Result<String, XmlError> {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let semi = rest[amp..]
            .find(';')
            .ok_or_else(|| XmlError("invalid character entity".into()))?;
        out.push_str(&resolve_ref(&rest[amp + 1..amp + semi])?);
        rest = &rest[amp + semi + 1..];
    }
    if rest.contains('<') {
        return Err(XmlError("unescaped < inside quoted string".into()));
    }
    out.push_str(rest);
    Ok(normalize_newlines(out))
}

fn start_token(start: &BytesStart<'_>) -> Result<Token, XmlError> {
    let (space, local) = split_name(start.name().as_ref())?;
    let mut attrs = Vec::new();
    for a in start.attributes() {
        let a = a.map_err(|e| XmlError(e.to_string()))?;
        let (space, key) = split_name(a.key.as_ref())?;
        attrs.push(Attr {
            space,
            key,
            value: attr_value(&a.value)?,
        });
    }
    Ok(Token::Start {
        space,
        local,
        attrs,
    })
}

/// The tokens of a part, in order, as Go `RawToken` gives them: the text
/// between two markup items is one token (its references included), and a
/// CDATA section is its own token. The iterator ends after an error.
pub struct Tokenizer<'a> {
    reader: Reader<&'a [u8]>,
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
            text: None,
            pending: None,
            done: false,
        }
    }

    fn raw_next(&mut self) -> Option<Result<Token, XmlError>> {
        loop {
            let event = match self.reader.read_event() {
                Ok(e) => e,
                Err(e) => return Some(Err(XmlError(e.to_string()))),
            };
            let token = match event {
                Event::Start(s) => start_token(&s),
                Event::End(e) => {
                    split_name(e.name().as_ref()).map(|(space, local)| Token::End { space, local })
                }
                Event::Empty(_) => unreachable!("empty elements are expanded"),
                Event::Text(t) => {
                    self.text.get_or_insert_with(String::new).push_str(&t);
                    continue;
                }
                Event::GeneralRef(r) => {
                    match resolve_ref(&r) {
                        Ok(v) => self.text.get_or_insert_with(String::new).push_str(&v),
                        Err(e) => return Some(Err(e)),
                    }
                    continue;
                }
                Event::CData(c) => Ok(Token::Text {
                    data: normalize_newlines(c.to_string()),
                    cdata: true,
                }),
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
            self.pending = next;
            return Some(Ok(Token::Text {
                data: normalize_newlines(text),
                cdata: false,
            }));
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
    pub fn full_tag(&self) -> String {
        if self.space.is_empty() {
            self.tag.clone()
        } else {
            format!("{}:{}", self.space, self.tag)
        }
    }

    /// etree `SelectAttrValue`: the first attribute with the key; a key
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

    /// etree `Text`: the character data before the first child element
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

    /// etree `WriteToBytes` of a document with this element as its root.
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
            escape(out, &a.value);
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
            Node::Text { data, .. } => escape(out, data),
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

/// etree `escapeString` in its normal mode.
fn escape(out: &mut String, s: &str) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\'' => out.push_str("&apos;"),
            '"' => out.push_str("&quot;"),
            '\t' | '\n' | '\r' => out.push(c),
            c if is_xml_char(c) => out.push(c),
            _ => out.push('\u{FFFD}'),
        }
    }
}

/// Go `isInCharacterRange`.
fn is_xml_char(c: char) -> bool {
    matches!(c, '\u{20}'..='\u{D7FF}' | '\u{E000}'..='\u{FFFD}' | '\u{10000}'..='\u{10FFFF}')
}

/// A parsed part: the tokens at the top level, the root element among them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Part {
    pub nodes: Vec<Node>,
}

impl Part {
    /// Go `xmlpart.Parse`: the tree of a well-formed part. A DOCTYPE is
    /// refused.
    pub fn parse(data: &[u8]) -> Result<Part, XmlError> {
        let mut top: Vec<Node> = Vec::new();
        let mut stack: Vec<Element> = Vec::new();
        for token in Tokenizer::new(data) {
            let node = match token? {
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
                Token::End { .. } => {
                    let Some(done) = stack.pop() else {
                        return Err(XmlError("unexpected end element".into()));
                    };
                    Node::Element(done)
                }
                Token::Text { data, cdata } => Node::Text { data, cdata },
                Token::Comment(c) => Node::Comment(c),
                Token::ProcInst { target, inst } => Node::ProcInst { target, inst },
                Token::Directive(_) => {
                    return Err(XmlError(
                        "xmlpart: DOCTYPE directives are not allowed in OOXML parts".into(),
                    ))
                }
            };
            match stack.last_mut() {
                Some(parent) => parent.children.push(node),
                None => top.push(node),
            }
        }
        if !stack.is_empty() {
            return Err(XmlError("unexpected EOF".into()));
        }
        Ok(Part { nodes: top })
    }

    pub fn root(&self) -> Option<&Element> {
        self.nodes.iter().find_map(|n| match n {
            Node::Element(e) => Some(e),
            _ => None,
        })
    }
}

/// The namespace URI that `prefix` is bound to on the path `ancestors`
/// (outermost first), as etree `findLocalNamespaceURI` finds it; "" when
/// it is not bound.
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
        assert!(Part::parse(b"<a>&nbsp;</a>").is_err());
        assert!(Part::parse(b"<a></b>").is_err());
        assert!(Part::parse(b"<!DOCTYPE a><a/>").is_err());
    }
}
