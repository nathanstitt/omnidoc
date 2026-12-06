//! What Go `xml.Unmarshal` does with the struct shapes that the reader
//! uses. A field matches by local name, with any prefix. A repeated child
//! that maps to one value is read again into the same value, so a later
//! attribute replaces an earlier one and an absent one keeps it. A text
//! field takes the character data of the element itself, not of its
//! children. A number field that does not parse makes the whole
//! `Unmarshal` fail.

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

/// Go `copyValue` into an `int`: "" is 0, else `strconv.ParseInt` of the
/// trimmed text.
pub fn parse_int(v: &str) -> Result<i64, NumError> {
    if v.is_empty() {
        return Ok(0);
    }
    let t = v.trim();
    match omnidoc_gostd::atoi_go(t) {
        (n, true) => Ok(n),
        (_, false) => {
            let digits = t.strip_prefix(['+', '-']).unwrap_or(t);
            if !digits.is_empty() && digits.bytes().all(|c| c.is_ascii_digit()) {
                Err(NumError::Range(t.to_string()))
            } else {
                Err(NumError::Syntax(t.to_string()))
            }
        }
    }
}

/// Go `copyValue` into a `float64`: "" is 0, else `strconv.ParseFloat` of
/// the trimmed text; a range error is an error.
pub fn parse_float(v: &str) -> Result<f64, NumError> {
    if v.is_empty() {
        return Ok(0.0);
    }
    let t = v.trim();
    match omnidoc_gostd::parse_float(t) {
        Some(f) => Ok(f),
        None => {
            if omnidoc_gostd::parse_float_lossy(t).is_some() {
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

/// The grandchildren `outer > inner`, in order (a repeated `outer` is read
/// into the same struct, so its lists join).
pub fn kids2<'a>(
    el: &'a Element,
    outer: &'a str,
    inner: &'a str,
) -> impl Iterator<Item = &'a Element> {
    kids(el, outer).flat_map(move |o| kids(o, inner))
}

/// The root element as Go `xml.Unmarshal` reads it: the tokens before the
/// first start element are skipped, a DOCTYPE is ignored, and the bytes
/// after the end of the root are not read. As in Go, an `<?xml?>`
/// declaration of another version than 1.0, or of an encoding other than
/// UTF-8, is an error. A document with no element is
/// [`XmlError::NoElement`].
pub fn root(data: &[u8]) -> Result<Element, XmlError> {
    let mut stack: Vec<Element> = Vec::new();
    for token in crate::dom::Tokenizer::new(data) {
        match token? {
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
                let done = stack.pop().ok_or(XmlError::UnexpectedEnd(local))?;
                match stack.last_mut() {
                    Some(parent) => parent.children.push(Node::Element(done)),
                    None => return Ok(done),
                }
            }
            Token::ProcInst { target, inst } if target == "xml" => {
                crate::decoder::check_xml_decl(&inst)?;
            }
            Token::Text { data, cdata } => {
                if let Some(parent) = stack.last_mut() {
                    parent.children.push(Node::Text { data, cdata });
                }
            }
            Token::Comment(_) | Token::ProcInst { .. } | Token::Directive(_) => {}
        }
    }
    Err(if stack.is_empty() {
        XmlError::NoElement
    } else {
        XmlError::UnexpectedEof
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn root_as_unmarshal() {
        let r =
            root(b"<?xml version='1.0' encoding=\"UTF-8\"?><!DOCTYPE p><p a='1'>t<q/></p>junk<")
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
}
