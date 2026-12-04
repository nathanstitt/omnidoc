//! What Go `xml.Unmarshal` does with the struct shapes that the reader
//! uses. A field matches by local name, with any prefix. A repeated child
//! that maps to one value is read again into the same value, so a later
//! attribute replaces an earlier one and an absent one keeps it. A text
//! field takes the character data of the element itself, not of its
//! children. A number field that does not parse makes the whole
//! `Unmarshal` fail.

use crate::dom::Element;

/// The Go error text of a number that does not parse.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct NumError(pub String);

/// The value of the last attribute with the local name, or "".
pub(crate) fn attr_str(el: &Element, local: &str) -> String {
    attr_last(el, local).unwrap_or_default().to_string()
}

/// The value of the last attribute with the local name.
pub(crate) fn attr_last<'a>(el: &'a Element, local: &str) -> Option<&'a str> {
    el.attrs
        .iter()
        .rev()
        .find(|a| a.key == local)
        .map(|a| a.value.as_str())
}

/// Go `copyValue` into an `int`: "" is 0, else `strconv.ParseInt` of the
/// trimmed text.
pub(crate) fn parse_int(v: &str) -> Result<i64, NumError> {
    if v.is_empty() {
        return Ok(0);
    }
    let t = v.trim();
    match omnidoc_gostd::atoi_go(t) {
        (n, true) => Ok(n),
        (_, false) => {
            let digits = t.strip_prefix(['+', '-']).unwrap_or(t);
            let why = if !digits.is_empty() && digits.bytes().all(|c| c.is_ascii_digit()) {
                "value out of range"
            } else {
                "invalid syntax"
            };
            Err(NumError(format!(
                "strconv.ParseInt: parsing {}: {why}",
                omnidoc_gostd::quote(t)
            )))
        }
    }
}

/// Go `copyValue` into a `float64`: "" is 0, else `strconv.ParseFloat` of
/// the trimmed text; a range error is an error.
pub(crate) fn parse_float(v: &str) -> Result<f64, NumError> {
    if v.is_empty() {
        return Ok(0.0);
    }
    let t = v.trim();
    match omnidoc_gostd::parse_float(t) {
        Some(f) => Ok(f),
        None => {
            let why = if omnidoc_gostd::parse_float_lossy(t).is_some() {
                "value out of range"
            } else {
                "invalid syntax"
            };
            Err(NumError(format!(
                "strconv.ParseFloat: parsing {}: {why}",
                omnidoc_gostd::quote(t)
            )))
        }
    }
}

/// Each attribute with the local name is parsed in order; the last value
/// stays. `None` when there is no such attribute.
pub(crate) fn attr_int(el: &Element, local: &str) -> Result<Option<i64>, NumError> {
    let mut out = None;
    for a in el.attrs.iter().filter(|a| a.key == local) {
        out = Some(parse_int(&a.value)?);
    }
    Ok(out)
}

pub(crate) fn attr_float(el: &Element, local: &str) -> Result<Option<f64>, NumError> {
    let mut out = None;
    for a in el.attrs.iter().filter(|a| a.key == local) {
        out = Some(parse_float(&a.value)?);
    }
    Ok(out)
}

/// The character data of the element itself (CDATA included).
pub(crate) fn chardata(el: &Element) -> String {
    let mut out = String::new();
    for n in &el.children {
        if let crate::dom::Node::Text { data, .. } = n {
            out.push_str(data);
        }
    }
    out
}

/// The children with the local name, in order.
pub(crate) fn kids<'a>(el: &'a Element, local: &'a str) -> impl Iterator<Item = &'a Element> {
    el.elements().filter(move |e| e.tag == local)
}

/// The grandchildren `outer > inner`, in order (a repeated `outer` is read
/// into the same struct, so its lists join).
pub(crate) fn kids2<'a>(
    el: &'a Element,
    outer: &'a str,
    inner: &'a str,
) -> impl Iterator<Item = &'a Element> {
    kids(el, outer).flat_map(move |o| kids(o, inner))
}
