//! The rules that map an element to the struct shapes that the readers
//! use. A field matches by local name, with any prefix. A child that the
//! schema allows once is an error when it is repeated ([`one`],
//! [`kids2`]). A text field takes the character data of the element itself,
//! not of its children. A number field that does not parse makes the whole
//! read fail.

use crate::dom::{Element, Node, Token, XmlError};

/// A number attribute or text that does not parse.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum NumError {
    /// The text is not a number.
    #[error("invalid number {0:?}")]
    Syntax(String),
    /// The number is out of the range of the type.
    #[error("number {0:?} out of range")]
    Range(String),
}

/// The value of the last attribute with the local name, or "".
pub fn attr_str(el: &Element, local: &str) -> String {
    attr_last(el, local).unwrap_or_default().to_string()
}

/// The value of the last attribute with the local name.
pub fn attr_last<'a>(el: &'a Element, local: &str) -> Option<&'a str> {
    el.attrs
        .iter()
        .rev()
        .find(|a| a.key == local)
        .map(|a| a.value.as_str())
}

/// An integer value: "" is 0, else the trimmed text as a decimal `i64`.
pub fn parse_int(v: &str) -> Result<i64, NumError> {
    use std::num::IntErrorKind;
    if v.is_empty() {
        return Ok(0);
    }
    let t = v.trim();
    t.parse()
        .map_err(|e: std::num::ParseIntError| match e.kind() {
            IntErrorKind::PosOverflow | IntErrorKind::NegOverflow => NumError::Range(t.to_string()),
            _ => NumError::Syntax(t.to_string()),
        })
}

/// A float value: "" is 0, else the trimmed text in the grammar of
/// [`crate::number::parse_float`]; a value out of range is an error.
pub fn parse_float(v: &str) -> Result<f64, NumError> {
    if v.is_empty() {
        return Ok(0.0);
    }
    let t = v.trim();
    match crate::number::parse_float(t) {
        Some(f) => Ok(f),
        None => {
            if crate::number::parse_float_or_inf(t).is_some() {
                Err(NumError::Range(t.to_string()))
            } else {
                Err(NumError::Syntax(t.to_string()))
            }
        }
    }
}

/// Each attribute with the local name is parsed in order; the last value
/// stays. `None` when there is no such attribute.
pub fn attr_int(el: &Element, local: &str) -> Result<Option<i64>, NumError> {
    let mut out = None;
    for a in el.attrs.iter().filter(|a| a.key == local) {
        out = Some(parse_int(&a.value)?);
    }
    Ok(out)
}

pub fn attr_float(el: &Element, local: &str) -> Result<Option<f64>, NumError> {
    let mut out = None;
    for a in el.attrs.iter().filter(|a| a.key == local) {
        out = Some(parse_float(&a.value)?);
    }
    Ok(out)
}

/// The character data of the element itself (CDATA included).
pub fn chardata(el: &Element) -> String {
    let mut out = String::new();
    for n in &el.children {
        if let Node::Text { data, .. } = n {
            out.push_str(data);
        }
    }
    out
}

/// The children with the local name, in order.
pub fn kids<'a>(el: &'a Element, local: &'a str) -> impl Iterator<Item = &'a Element> {
    el.elements().filter(move |e| e.tag == local)
}

/// An element that the schema allows once, repeated.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("<{parent}> has more than one <{child}>")]
pub struct Repeated {
    pub parent: String,
    pub child: String,
}

/// A number that does not parse, or an element that the schema allows
/// once, repeated.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ShapeError {
    #[error(transparent)]
    Num(#[from] NumError),
    #[error(transparent)]
    Repeated(#[from] Repeated),
}

/// The child with the local name that the schema allows at most once;
/// `None` when there is none, and an error when there are two.
pub fn one<'a>(el: &'a Element, local: &str) -> Result<Option<&'a Element>, Repeated> {
    let mut it = el.elements().filter(|e| e.tag == local);
    let first = it.next();
    if it.next().is_some() {
        return Err(Repeated {
            parent: el.tag.clone(),
            child: local.to_string(),
        });
    }
    Ok(first)
}

/// The grandchildren `outer > inner`, in order. `outer` is a list element
/// that the schema allows at most once: a repeated one is an error.
pub fn kids2<'a>(
    el: &'a Element,
    outer: &str,
    inner: &'a str,
) -> Result<impl Iterator<Item = &'a Element>, Repeated> {
    Ok(one(el, outer)?
        .into_iter()
        .flat_map(move |o| kids(o, inner)))
}

/// True for text of XML white space only (§2.3, `S`).
pub(crate) fn is_xml_space(s: &str) -> bool {
    s.bytes().all(|b| matches!(b, b' ' | b'\t' | b'\r' | b'\n'))
}

/// The root element of a well-formed document (XML 1.0 §2.1: one element,
/// and outside it only comments, processing instructions and white space).
/// A DOCTYPE is an error, as is an `<?xml?>` declaration of another version
/// than 1.0 or of an encoding other than UTF-8. A document with no element
/// is [`XmlError::NoElement`].
pub fn root(data: &[u8]) -> Result<Element, XmlError> {
    let mut stack: Vec<Element> = Vec::new();
    let mut done: Option<Element> = None;
    for token in crate::dom::Tokenizer::new(data) {
        match token? {
            Token::Start { local, .. } if done.is_some() => {
                return Err(XmlError::AfterRoot(local));
            }
            Token::Start {
                space,
                local,
                attrs,
            } => stack.push(Element {
                space,
                tag: local,
                attrs,
                children: Vec::new(),
            }),
            Token::End { local, .. } => {
                let el = stack.pop().ok_or(XmlError::UnexpectedEnd(local))?;
                match stack.last_mut() {
                    Some(parent) => parent.children.push(Node::Element(el)),
                    None => done = Some(el),
                }
            }
            Token::ProcInst { target, inst } if target == "xml" => {
                crate::decoder::check_xml_decl(&inst)?;
            }
            Token::Text { data, cdata } => match stack.last_mut() {
                Some(parent) => parent.children.push(Node::Text { data, cdata }),
                None if !cdata && is_xml_space(&data) => {}
                None => return Err(XmlError::TextOutsideRoot),
            },
            Token::Directive(_) => return Err(XmlError::Doctype),
            Token::Comment(_) | Token::ProcInst { .. } => {}
        }
    }
    match done {
        Some(el) => Ok(el),
        None if stack.is_empty() => Err(XmlError::NoElement),
        None => Err(XmlError::UnexpectedEof),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn root_as_unmarshal() {
        let r = root(
            b"\xEF\xBB\xBF<?xml version='1.0' encoding=\"UTF-8\"?>\n<!--c--><?pi x?>\r\n\
              <p a='1'>t<q/></p>\n<!--after--><?pi y?> \t",
        )
        .unwrap();
        assert_eq!((r.tag.as_str(), chardata(&r).as_str()), ("p", "t"));
        assert!(matches!(root(b"").unwrap_err(), XmlError::NoElement));
        assert!(matches!(
            root(b"<?xml version=\"1.0\" encoding=\"latin1\"?><p/>").unwrap_err(),
            XmlError::Encoding(e) if e == "latin1"
        ));
        assert!(matches!(
            root(b"<?xml version=\"1.1\"?><p/>").unwrap_err(),
            XmlError::Version(v) if v == "1.1"
        ));
        assert!(matches!(root(b"<p>").unwrap_err(), XmlError::UnexpectedEof));
        assert_eq!(parse_int("x1").unwrap_err(), NumError::Syntax("x1".into()));
        assert_eq!(
            parse_int("99999999999999999999").unwrap_err().to_string(),
            "number \"99999999999999999999\" out of range"
        );
    }

    // XML 1.0 §2.1 (`document ::= prolog element Misc*`) and §2.8: one root
    // element; outside it only comments, processing instructions and white
    // space. A DOCTYPE is refused, as by `dom::Part::parse`: OPC (ECMA-376
    // Part 2 §8.1.4, M1.17) does not allow a DTD, and this reader reads no
    // DTD, so an entity that one declares could not be read.
    #[test]
    fn root_is_the_one_element_of_a_well_formed_document() {
        let err = |d: &[u8]| root(d).unwrap_err();
        assert!(matches!(err(b"<p/>junk"), XmlError::TextOutsideRoot));
        assert!(matches!(
            err(b"<p/>junk<"),
            XmlError::Syntax(_) | XmlError::TextOutsideRoot
        ));
        assert!(matches!(err(b"x<p/>"), XmlError::TextOutsideRoot));
        assert!(matches!(err(b"<p/><q/>"), XmlError::AfterRoot(t) if t == "q"));
        assert!(matches!(
            err(b"<p/><![CDATA[ ]]>"),
            XmlError::TextOutsideRoot
        ));
        assert!(matches!(err(b"<!DOCTYPE p><p/>"), XmlError::Doctype));
        assert!(matches!(err(b"<p/><!DOCTYPE p>"), XmlError::Doctype));
    }

    // An element that the schema allows once (maxOccurs 1) is an error when
    // it is repeated; it is not read again into the same value.
    #[test]
    fn a_single_element_is_not_repeated() {
        let r = root(b"<r><a x='1'/><b><i/><i/></b><b><i/></b><c/></r>").unwrap();
        assert_eq!(
            one(&r, "a").unwrap().map(|a| attr_str(a, "x")),
            Some("1".into())
        );
        assert!(one(&r, "z").unwrap().is_none());
        assert_eq!(
            one(&r, "b").unwrap_err(),
            Repeated {
                parent: "r".into(),
                child: "b".into()
            }
        );
        assert_eq!(
            one(&r, "b").unwrap_err().to_string(),
            "<r> has more than one <b>"
        );
        assert!(kids2(&r, "b", "i").is_err());
        assert_eq!(kids2(&r, "c", "i").unwrap().count(), 0);
        assert_eq!(kids2(&r, "z", "i").unwrap().count(), 0);
        let r = root(b"<r><b><i/><i/></b></r>").unwrap();
        assert_eq!(kids2(&r, "b", "i").unwrap().count(), 2);
    }
}
