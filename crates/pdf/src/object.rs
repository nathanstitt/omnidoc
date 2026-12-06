use std::borrow::Borrow;
use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

/// A PDF object value.
///
/// The compound variants hold an `Arc`, so a clone is cheap and two clones
/// are the same object (`Arc::ptr_eq`), as two copies of a Go map, slice or
/// `*Stream` are.
///
/// A dictionary key that is absent is `None` at the call site; it is not
/// [`Object::Null`]. Go has the same distinction (a nil interface and
/// `Null{}`), and some code branches on it.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Object {
    #[default]
    Null,
    Boolean(bool),
    Integer(i64),
    Real(f64),
    /// The decoded bytes of a literal or hex string. Not necessarily UTF-8.
    String(Vec<u8>),
    Name(Name),
    Array(Arc<Vec<Object>>),
    Dict(Arc<Dict>),
    Stream(Arc<Stream>),
    Reference(Reference),
}

/// A name object, with no leading slash and with `#xx` escapes decoded. Not
/// necessarily UTF-8.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Name(pub Vec<u8>);

impl Name {
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }
}

impl Borrow<[u8]> for Name {
    fn borrow(&self) -> &[u8] {
        &self.0
    }
}

impl From<&str> for Name {
    fn from(s: &str) -> Self {
        Name(s.as_bytes().to_vec())
    }
}

impl PartialEq<str> for Name {
    fn eq(&self, other: &str) -> bool {
        self.0 == other.as_bytes()
    }
}

impl PartialEq<&str> for Name {
    fn eq(&self, other: &&str) -> bool {
        self.0 == other.as_bytes()
    }
}

impl fmt::Display for Name {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&String::from_utf8_lossy(&self.0))
    }
}

/// A dictionary. A key that occurs two times in the file has the last value.
///
/// Iteration is in key order. (A Go map iterates in random order.)
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Dict(BTreeMap<Name, Object>);

impl Dict {
    pub fn new() -> Self {
        Self::default()
    }

    /// The value of `key`, or `None` if the key is absent.
    pub fn get(&self, key: &str) -> Option<&Object> {
        self.0.get(key.as_bytes())
    }

    /// The value of a key that is possibly not UTF-8.
    pub fn get_name(&self, key: &Name) -> Option<&Object> {
        self.0.get(key)
    }

    pub fn contains_key(&self, key: &str) -> bool {
        self.0.contains_key(key.as_bytes())
    }

    pub fn insert(&mut self, key: Name, value: Object) -> Option<Object> {
        self.0.insert(key, value)
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = (&Name, &Object)> {
        self.0.iter()
    }
}

impl FromIterator<(Name, Object)> for Dict {
    fn from_iter<I: IntoIterator<Item = (Name, Object)>>(iter: I) -> Self {
        Dict(iter.into_iter().collect())
    }
}

/// An indirect reference (`12 0 R`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Reference {
    pub number: i64,
    pub generation: i64,
}

impl fmt::Display for Reference {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {} R", self.number, self.generation)
    }
}

/// A stream: a dictionary and the raw bytes, which are still encoded.
/// [`crate::Document::decoded_stream`] applies the filter chain.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Stream {
    pub dict: Arc<Dict>,
    pub raw: Vec<u8>,
}

/// The value of an `Integer` or `Real`.
pub fn number(o: &Object) -> Option<f64> {
    match *o {
        Object::Integer(v) => Some(v as f64),
        Object::Real(v) => Some(v),
        _ => None,
    }
}

/// The value of an `Integer`, or of a `Real` truncated to an integer.
///
/// A real that is out of range saturates and NaN is 0. (In Go the result of
/// that conversion depends on the CPU.)
pub fn int_value(o: &Object) -> Option<i64> {
    match *o {
        Object::Integer(v) => Some(v),
        Object::Real(v) => Some(v as i64),
        _ => None,
    }
}

pub(crate) fn int_value_opt(o: Option<&Object>) -> Option<i64> {
    o.and_then(int_value)
}

/// A readable form of an object, for logs and test output. It is not the PDF
/// syntax.
pub fn debug(o: Option<&Object>) -> String {
    let Some(o) = o else { return "<nil>".into() };
    match o {
        Object::Null => "null".into(),
        Object::Boolean(v) => v.to_string(),
        Object::Integer(v) => v.to_string(),
        Object::Real(v) => v.to_string(),
        Object::String(v) => format!("({})", String::from_utf8_lossy(v)),
        Object::Name(v) => format!("/{v}"),
        Object::Reference(v) => v.to_string(),
        Object::Array(v) => {
            let parts: Vec<String> = v.iter().map(|e| debug(Some(e))).collect();
            format!("[{}]", parts.join(" "))
        }
        Object::Dict(v) => dict_debug(v),
        Object::Stream(v) => format!("stream({}, {} bytes)", dict_debug(&v.dict), v.raw.len()),
    }
}

fn dict_debug(d: &Dict) -> String {
    let parts: Vec<String> = d
        .iter()
        .map(|(k, v)| format!("/{k} {}", debug(Some(v))))
        .collect();
    format!("<<{}>>", parts.join(" "))
}
