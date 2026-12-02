//! The element tree of an SVG document. Port of Go `xml.go` and
//! `cssnode.go`.
//!
//! The XML reader is `quick-xml` (owner decision, 2026-12-01: a Rust XML
//! crate, and a malformed document can be rejected). Go used `encoding/xml`
//! in its non-strict mode. The structure of the Go reader stays: an error
//! before the root element is an error, and an error after it gives the
//! elements that were read, with a log message. The two tokenizers do not
//! stop at the same place in each malformed document.

use std::collections::BTreeMap;

use quick_xml::escape::resolve_predefined_entity;
use quick_xml::events::attributes::AttrError;
use quick_xml::events::{BytesRef, BytesStart, Event};
use quick_xml::name::{NamespaceResolver, ResolveResult};
use quick_xml::NsReader;

/// The SVG namespace.
pub const SVG_NS: &str = "http://www.w3.org/2000/svg";
/// The XLink namespace of the legacy `xlink:href` attribute.
const XLINK_NS: &str = "http://www.w3.org/1999/xlink";
/// The namespace of `xml:space`.
const XML_NS: &str = "http://www.w3.org/XML/1998/namespace";

/// The largest depth of an element. A document that is deeper is cut: the
/// elements before the first one that is too deep stay, and a message is
/// logged.
pub const MAX_ELEMENT_DEPTH: usize = 1024;

/// The index of an element in its [`Document`].
pub type ElId = usize;

/// Why a document did not parse.
#[derive(Debug)]
pub enum Error {
    /// The document has no root element, or the root is not `<svg>` in the
    /// SVG namespace. The string is the name of the root.
    NotSvg(String),
    /// The text before the root element is not XML.
    Xml(quick_xml::Error),
    /// The text before the root element is not UTF-8.
    Utf8(std::str::Utf8Error),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::NotSvg(name) if name.is_empty() => write!(f, "svg: not an SVG document"),
            Error::NotSvg(name) => {
                write!(
                    f,
                    "svg: root element is <{name}>, not <svg>: not an SVG document"
                )
            }
            Error::Xml(e) => write!(f, "svg: {e}"),
            Error::Utf8(e) => write!(f, "svg: {e}"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::NotSvg(_) => None,
            Error::Xml(e) => Some(e),
            Error::Utf8(e) => Some(e),
        }
    }
}

/// One entry of the content of an element, in document order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Content {
    Element(ElId),
    /// Character data as written: the white space is not collapsed.
    Text(String),
}

/// An element. An element of a foreign namespace stays in the tree; `space`
/// is its namespace, so that a later stage can skip it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Element {
    /// The namespace; empty if there is none.
    pub space: String,
    pub local: String,
    /// The attributes of the SVG namespace and of no namespace, by local
    /// name. `xlink:href` is `href` if there is no `href` before it, and
    /// `xml:space` has the key `xml:space`. Other attributes are dropped.
    pub attrs: BTreeMap<String, String>,
    pub kids: Vec<ElId>,
    /// All the character data of the element, the children left out.
    pub text: String,
    /// The children and the character data in document order. Text layout
    /// needs this order.
    pub content: Vec<Content>,
    pub parent: Option<ElId>,
    /// The `id` attribute; empty if there is none.
    pub id: String,
    /// The `class` attribute, split at white space.
    pub classes: Vec<String>,
}

impl Element {
    pub fn attr(&self, key: &str) -> Option<&str> {
        self.attrs.get(key).map(String::as_str)
    }

    /// True for an element of the SVG namespace.
    pub fn is_svg(&self) -> bool {
        self.space == SVG_NS
    }
}

/// A parsed document. The root `<svg>` element is [`Document::ROOT`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Document {
    pub elements: Vec<Element>,
}

impl Document {
    pub const ROOT: ElId = 0;

    /// Parses an SVG document. `logf` gets a message if the document is
    /// cut: at [`MAX_ELEMENT_DEPTH`], or at an error after the root element.
    pub fn parse(data: &[u8], logf: &dyn Fn(&str)) -> Result<Document, Error> {
        // Text that is not UTF-8 is an error at its first bad byte.
        let (text, bad_utf8) = match std::str::from_utf8(data) {
            Ok(text) => (text, None),
            Err(e) => (
                std::str::from_utf8(&data[..e.valid_up_to()]).unwrap_or_default(),
                Some(e),
            ),
        };
        let mut reader = NsReader::from_str(text);
        let config = reader.config_mut();
        config.expand_empty_elements = true;
        config.allow_dangling_amp = true;

        let mut doc = Document::default();
        // The open elements.
        let mut stack: Vec<ElId> = Vec::new();
        let failure: Option<String> = loop {
            let (ns, event) = match reader.read_resolved_event() {
                Ok(v) => v,
                Err(e) if doc.elements.is_empty() => return Err(Error::Xml(e)),
                Err(e) => break Some(format!("after byte {}: {e}", reader.error_position())),
            };
            match event {
                Event::Start(start) => {
                    let space = match ns {
                        ResolveResult::Bound(ns) => ns.into_inner().to_string(),
                        ResolveResult::Unbound => String::new(),
                        // Go gives the prefix that has no declaration.
                        ResolveResult::Unknown(prefix) => prefix,
                    };
                    let local = start.local_name().into_inner().to_string();
                    if doc.elements.is_empty() && (space != SVG_NS || local != "svg") {
                        return Err(Error::NotSvg(if space.is_empty() {
                            local
                        } else {
                            format!("{space}:{local}")
                        }));
                    }
                    if stack.len() >= MAX_ELEMENT_DEPTH {
                        logf(&format!(
                            "svg: element nesting exceeds {MAX_ELEMENT_DEPTH}, truncating (rendering parsed prefix)"
                        ));
                        return Ok(doc);
                    }
                    let attrs = match read_attrs(&start, reader.resolver()) {
                        Ok(attrs) => attrs,
                        Err(e) if doc.elements.is_empty() => return Err(Error::Xml(e.into())),
                        Err(e) => {
                            break Some(format!("after byte {}: {e}", reader.error_position()))
                        }
                    };
                    let id = doc.elements.len();
                    doc.elements.push(Element {
                        space,
                        local,
                        id: attrs.get("id").cloned().unwrap_or_default(),
                        classes: attrs
                            .get("class")
                            .map(|v| split_classes(v))
                            .unwrap_or_default(),
                        attrs,
                        parent: stack.last().copied(),
                        ..Default::default()
                    });
                    if let Some(&parent) = stack.last() {
                        let parent = &mut doc.elements[parent];
                        parent.kids.push(id);
                        parent.content.push(Content::Element(id));
                    }
                    stack.push(id);
                }
                Event::End(_) => {
                    stack.pop();
                    // The text after the root element is not read.
                    if stack.is_empty() && !doc.elements.is_empty() {
                        return Ok(doc);
                    }
                }
                Event::Text(t) => doc.push_text(&stack, &t.xml10_content()),
                Event::CData(t) => doc.push_text(&stack, &t.xml10_content()),
                Event::GeneralRef(r) => {
                    let mut buf = [0u8; 4];
                    let text: &str = match r.resolve_char_ref() {
                        Ok(Some(c)) => c.encode_utf8(&mut buf),
                        Ok(None) => match resolve_predefined_entity(&r) {
                            Some(v) => v,
                            // A name that is not known stays as it is
                            // written, as in Go.
                            None => {
                                doc.push_text(&stack, &format!("&{};", &*r));
                                continue;
                            }
                        },
                        Err(_) => {
                            doc.push_text(&stack, &format!("&{};", &*r));
                            continue;
                        }
                    };
                    doc.push_text(&stack, text);
                }
                Event::Eof => {
                    break match bad_utf8 {
                        Some(e) if doc.elements.is_empty() => return Err(Error::Utf8(e)),
                        Some(e) => Some(format!("after byte {}: {e}", text.len())),
                        None if doc.elements.is_empty() => {
                            return Err(Error::NotSvg(String::new()))
                        }
                        None => None,
                    };
                }
                // `expand_empty_elements` gives no `Empty`.
                Event::Empty(_)
                | Event::Comment(_)
                | Event::Decl(_)
                | Event::PI(_)
                | Event::DocType(_) => {}
            }
        };
        match failure {
            Some(why) => logf(&format!(
                "svg: malformed XML {why} (rendering parsed prefix)"
            )),
            None => logf("svg: unexpected end of document (rendering parsed prefix)"),
        }
        Ok(doc)
    }

    /// Adds character data to the innermost open element. One run of
    /// `content` has the text that a comment, a reference or a CDATA
    /// section divides.
    fn push_text(&mut self, stack: &[ElId], text: &str) {
        let Some(&top) = stack.last() else {
            return;
        };
        let top = &mut self.elements[top];
        top.text.push_str(text);
        if let Some(Content::Text(run)) = top.content.last_mut() {
            run.push_str(text);
        } else if !text.is_empty() {
            top.content.push(Content::Text(text.to_string()));
        }
    }

    pub fn root(&self) -> &Element {
        &self.elements[Self::ROOT]
    }

    pub fn el(&self, id: ElId) -> &Element {
        &self.elements[id]
    }

    /// The selector view of an element.
    pub fn css_node(&self, id: ElId) -> CssNode<'_> {
        CssNode { doc: self, id }
    }
}

/// The attribute map of a start tag. A later attribute replaces an
/// earlier one with the same key.
fn read_attrs(
    start: &BytesStart<'_>,
    resolver: &NamespaceResolver,
) -> Result<BTreeMap<String, String>, AttrError> {
    let mut attrs = BTreeMap::new();
    let mut list = start.attributes();
    list.with_checks(false);
    for a in list {
        let a = a?;
        if a.key.as_namespace_binding().is_some() {
            continue;
        }
        let (ns, local) = resolver.resolve_attribute(a.key);
        let local = local.into_inner();
        match ns {
            ResolveResult::Unbound => {
                attrs.insert(local.to_string(), attr_value(&a.value));
            }
            ResolveResult::Bound(ns) => match ns.into_inner() {
                SVG_NS => {
                    attrs.insert(local.to_string(), attr_value(&a.value));
                }
                XLINK_NS if local == "href" => {
                    attrs
                        .entry("href".to_string())
                        .or_insert_with(|| attr_value(&a.value));
                }
                XML_NS if local == "space" => {
                    attrs.insert("xml:space".to_string(), attr_value(&a.value));
                }
                _ => {}
            },
            ResolveResult::Unknown(_) => {}
        }
    }
    Ok(attrs)
}

/// The value of an attribute: the references are replaced and the line
/// ends are `\n`. The other white space stays as written (Go does not
/// normalize an attribute value). A reference that is not known stays as
/// written.
fn attr_value(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        rest = &rest[amp..];
        let resolved = rest[1..].find(';').and_then(|semi| {
            let name = &rest[1..=semi];
            let text = match name.strip_prefix('#') {
                Some(_) => BytesRef::new(name)
                    .resolve_char_ref()
                    .ok()
                    .flatten()
                    .map(String::from),
                None => resolve_predefined_entity(name).map(str::to_string),
            };
            text.map(|t| (t, semi + 2))
        });
        match resolved {
            Some((text, len)) => {
                out.push_str(&text);
                rest = &rest[len..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    if out.contains('\r') {
        out = out.replace("\r\n", "\n").replace('\r', "\n");
    }
    out
}

/// Go `strings.Fields`: the white space of Unicode divides the classes.
fn split_classes(v: &str) -> Vec<String> {
    v.split_whitespace().map(str::to_string).collect()
}

/// An element as the selectors of `omnidoc-css` see it. The name and the
/// attribute names are compared as written: SVG names have upper-case
/// letters (`linearGradient`, `viewBox`).
///
/// Go continues the parent chain into the host HTML document for an inline
/// `<svg>`. That part comes with the HTML integration.
#[derive(Debug, Clone, Copy)]
pub struct CssNode<'a> {
    doc: &'a Document,
    id: ElId,
}

impl<'a> omnidoc_css::Node<'a> for CssNode<'a> {
    fn tag(&self) -> &'a str {
        &self.doc.elements[self.id].local
    }

    fn id(&self) -> &'a str {
        &self.doc.elements[self.id].id
    }

    fn classes(&self) -> &'a [String] {
        &self.doc.elements[self.id].classes
    }

    fn parent(&self) -> Option<Self> {
        let parent = self.doc.elements[self.id].parent?;
        Some(CssNode {
            doc: self.doc,
            id: parent,
        })
    }

    fn attr(&self, key: &str) -> Option<&'a str> {
        self.doc.elements[self.id].attr(key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(src: &str) -> Result<Document, Error> {
        Document::parse(src.as_bytes(), &|_| {})
    }

    #[test]
    fn content_keeps_document_order() {
        let doc = parse(
            r#"<svg xmlns="http://www.w3.org/2000/svg"><text>A<tspan>B</tspan>C<!-- x -->D<![CDATA[E]]></text></svg>"#,
        )
        .unwrap();
        let text = doc.el(1);
        assert_eq!(text.text, "ACDE");
        assert_eq!(
            text.content,
            [
                Content::Text("A".into()),
                Content::Element(2),
                Content::Text("CDE".into())
            ]
        );
        assert_eq!(doc.el(2).parent, Some(1));
    }

    #[test]
    fn attributes_by_namespace() {
        let doc = parse(
            r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" xmlns:o="urn:other">
                <use xlink:href="#a" o:fill="red" xml:space="preserve" class=" a  b "/>
                <use href="#b" xlink:href="#c"/>
                <use xlink:href="#c" href="#b"/>
            </svg>"##,
        )
        .unwrap();
        let first = doc.el(1);
        assert_eq!(first.attr("href"), Some("#a"));
        assert_eq!(first.attr("fill"), None);
        assert_eq!(first.attr("xml:space"), Some("preserve"));
        assert_eq!(first.classes, ["a", "b"]);
        assert_eq!(doc.el(2).attr("href"), Some("#b"));
        // `href` replaces an `xlink:href` that is before it.
        assert_eq!(doc.el(3).attr("href"), Some("#b"));
    }

    #[test]
    fn root_must_be_svg() {
        assert!(matches!(parse("<html/>"), Err(Error::NotSvg(n)) if n == "html"));
        assert!(matches!(parse("<svg/>"), Err(Error::NotSvg(n)) if n == "svg"));
        assert!(matches!(parse(""), Err(Error::NotSvg(n)) if n.is_empty()));
        assert!(matches!(parse("<svg"), Err(Error::Xml(_))));
        assert!(matches!(
            Document::parse(b"\xff\xfe", &|_| {}),
            Err(Error::Utf8(_))
        ));
    }

    #[test]
    fn references() {
        let doc = parse(
            r#"<svg xmlns="http://www.w3.org/2000/svg" a="1 &lt; &#x32;&nbsp;&unknown; &amp" b="x&#10;y
z">a&amp;b&#65;&nbsp;&unknown;</svg>"#,
        )
        .unwrap();
        assert_eq!(doc.root().attr("a"), Some("1 < 2\u{a0}&unknown; &amp"));
        assert_eq!(doc.root().attr("b"), Some("x\ny\nz"));
        assert_eq!(doc.root().text, "a&bA\u{a0}&unknown;");
        assert_eq!(doc.root().content.len(), 1);
    }

    // An error after the root element gives the elements before it.
    #[test]
    fn prefix_of_a_malformed_document() {
        let logs = std::cell::Cell::new(0);
        let count = |_: &str| logs.set(logs.get() + 1);
        let src = br#"<svg xmlns="http://www.w3.org/2000/svg"><g><rect/></g><circle"#;
        let doc = Document::parse(src, &count).unwrap();
        assert_eq!(doc.elements.len(), 3);
        assert_eq!(logs.get(), 1);

        let src = b"<svg xmlns=\"http://www.w3.org/2000/svg\"><g/>\xff<rect/></svg>";
        let doc = Document::parse(src, &count).unwrap();
        assert_eq!(doc.elements.len(), 2);
        assert_eq!(logs.get(), 2);

        let src = br#"<svg xmlns="http://www.w3.org/2000/svg"><g></svg>"#;
        let doc = Document::parse(src, &count).unwrap();
        assert_eq!(doc.elements.len(), 2);
        assert_eq!(logs.get(), 3);
    }

    #[test]
    fn deep_nesting_is_cut() {
        let depth = 3000;
        let src = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg">{}<a/>{}<rect/></svg>"#,
            "<g>".repeat(depth),
            "</g>".repeat(depth)
        );
        let logs = std::cell::Cell::new(0);
        let doc = Document::parse(src.as_bytes(), &|_| logs.set(logs.get() + 1)).unwrap();
        assert_eq!(doc.elements.len(), MAX_ELEMENT_DEPTH);
        assert_eq!(logs.get(), 1);
        // The element after the deep subtree is not in the tree.
        assert_eq!(doc.root().kids, [1]);
    }
}
