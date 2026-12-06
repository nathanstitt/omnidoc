//! The write-only PDF object model and the file serializer. Port of Go
//! `object.go`.

use std::collections::BTreeMap;
use std::fmt::Write as _;

/// An indirect object id, from 1. The writer gives out ids; there is no
/// "null" id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct Ref(u32);

/// A dictionary. Keys have no leading slash, and are written in byte order
/// so that the output is the same on each run.
pub(crate) type Dict = BTreeMap<String, Obj>;

/// A dictionary from its entries.
pub(crate) fn dict<const N: usize>(entries: [(&str, Obj); N]) -> Dict {
    entries
        .into_iter()
        .map(|(k, v)| (k.to_string(), v))
        .collect()
}

/// A PDF value.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Obj {
    Name(String),
    Int(i64),
    Real(f64),
    Bool(bool),
    /// The bytes of a literal string.
    Str(Vec<u8>),
    Ref(Ref),
    Dict(Dict),
    Array(Vec<Obj>),
}

impl Obj {
    pub(crate) fn name(s: &str) -> Obj {
        Obj::Name(s.into())
    }
}

/// A body object: a value, or a stream with its encoded data.
enum Body {
    Value(Obj),
    Stream(Dict, Vec<u8>),
}

/// Collects the indirect objects of a file.
#[derive(Default)]
pub(crate) struct Writer {
    objs: Vec<Option<Body>>,
    root: Option<Ref>,
    info: Option<Ref>,
}

impl Writer {
    /// Reserves the next id.
    pub(crate) fn alloc(&mut self) -> Ref {
        self.objs.push(None);
        Ref(self.objs.len() as u32)
    }

    pub(crate) fn put(&mut self, id: Ref, obj: Obj) {
        self.objs[id.0 as usize - 1] = Some(Body::Value(obj));
    }

    /// Allocates an object that holds `obj`.
    pub(crate) fn put1(&mut self, obj: Obj) -> Ref {
        let id = self.alloc();
        self.put(id, obj);
        id
    }

    pub(crate) fn set_root(&mut self, id: Ref) {
        self.root = Some(id);
    }

    pub(crate) fn set_info(&mut self, id: Ref) {
        self.info = Some(id);
    }

    /// Adds a stream: the data is compressed (zlib) and `/Filter` and
    /// `/Length` are set.
    pub(crate) fn add_stream(&mut self, dict: Dict, data: &[u8]) -> Ref {
        self.add_zlib_stream(dict, miniz_oxide::deflate::compress_to_vec_zlib(data, 6))
    }

    /// Adds a stream whose data is already compressed (zlib).
    pub(crate) fn add_zlib_stream(&mut self, mut dict: Dict, data: Vec<u8>) -> Ref {
        dict.insert("Filter".into(), Obj::name("FlateDecode"));
        dict.insert("Length".into(), Obj::Int(data.len() as i64));
        let id = self.alloc();
        self.objs[id.0 as usize - 1] = Some(Body::Stream(dict, data));
        id
    }

    /// The whole file: header, body, cross-reference table and trailer.
    /// An id that was allocated and never filled is an error of the writer.
    pub(crate) fn serialize(&self) -> Result<Vec<u8>, crate::Error> {
        let mut b: Vec<u8> = b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n".to_vec();
        let mut offsets = Vec::with_capacity(self.objs.len());
        for (i, obj) in self.objs.iter().enumerate() {
            let id = i + 1;
            let Some(obj) = obj else {
                return Err(crate::Error::Unfilled(id));
            };
            offsets.push(b.len());
            b.extend_from_slice(format!("{id} 0 obj\n").as_bytes());
            match obj {
                Body::Value(o) => write_obj(&mut b, o),
                Body::Stream(d, data) => {
                    write_dict(&mut b, d);
                    b.extend_from_slice(b"\nstream\n");
                    b.extend_from_slice(data);
                    b.extend_from_slice(b"\nendstream");
                }
            }
            b.extend_from_slice(b"\nendobj\n");
        }
        let xref = b.len();
        let n = self.objs.len() + 1;
        let mut t = format!("xref\n0 {n}\n0000000000 65535 f \n");
        for off in &offsets {
            let _ = writeln!(t, "{off:010} 00000 n ");
        }
        b.extend_from_slice(t.as_bytes());
        let mut trailer = Dict::new();
        trailer.insert("Size".into(), Obj::Int(n as i64));
        if let Some(root) = self.root {
            trailer.insert("Root".into(), Obj::Ref(root));
        }
        if let Some(info) = self.info {
            trailer.insert("Info".into(), Obj::Ref(info));
        }
        b.extend_from_slice(b"trailer\n");
        write_dict(&mut b, &trailer);
        b.extend_from_slice(format!("\nstartxref\n{xref}\n%%EOF\n").as_bytes());
        Ok(b)
    }
}

fn write_obj(b: &mut Vec<u8>, o: &Obj) {
    match o {
        Obj::Name(n) => {
            b.push(b'/');
            b.extend_from_slice(escape_name(n).as_bytes());
        }
        Obj::Int(i) => b.extend_from_slice(i.to_string().as_bytes()),
        Obj::Real(f) => b.extend_from_slice(format_real(*f).as_bytes()),
        Obj::Bool(x) => b.extend_from_slice(if *x { b"true" } else { b"false" }),
        Obj::Str(s) => {
            b.push(b'(');
            escape_string(b, s);
            b.push(b')');
        }
        Obj::Ref(r) => b.extend_from_slice(format!("{} 0 R", r.0).as_bytes()),
        Obj::Dict(d) => write_dict(b, d),
        Obj::Array(a) => {
            b.push(b'[');
            for (i, e) in a.iter().enumerate() {
                if i > 0 {
                    b.push(b' ');
                }
                write_obj(b, e);
            }
            b.push(b']');
        }
    }
}

fn write_dict(b: &mut Vec<u8>, d: &Dict) {
    b.extend_from_slice(b"<<");
    for (k, v) in d {
        b.push(b'/');
        b.extend_from_slice(escape_name(k).as_bytes());
        b.push(b' ');
        write_obj(b, v);
        b.push(b' ');
    }
    b.extend_from_slice(b">>");
}

/// The largest magnitude of a real that the writer writes (the 32-bit
/// float range of ISO 32000-1 Annex C.2).
const MAX_REAL: f64 = 3.403e38;

/// Go `formatReal`: fixed point with at most 4 decimals, no trailing zeros
/// and no "-0". A value that is not finite is 0, and a large value is
/// clamped, so a reader does not reject the file.
pub(crate) fn format_real(f: f64) -> String {
    let f = if f.is_finite() {
        f.clamp(-MAX_REAL, MAX_REAL)
    } else {
        0.0
    };
    let mut s = format!("{f:.4}");
    if s.contains('.') {
        s.truncate(s.trim_end_matches('0').trim_end_matches('.').len());
    }
    if s.is_empty() || s == "-0" {
        s = "0".into();
    }
    s
}

/// Go `escapeName`: `#xx` for the bytes that a bare name cannot hold.
fn escape_name(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for &c in s.as_bytes() {
        if !(b'!'..=b'~').contains(&c) || b"#/()<>[]{}%".contains(&c) {
            let _ = write!(out, "#{c:02X}");
        } else {
            out.push(c as char);
        }
    }
    out
}

/// Go `escapeString`: the body of a literal string.
fn escape_string(b: &mut Vec<u8>, s: &[u8]) {
    for &c in s {
        match c {
            b'(' | b')' | b'\\' => b.extend_from_slice(&[b'\\', c]),
            b'\n' => b.extend_from_slice(b"\\n"),
            b'\r' => b.extend_from_slice(b"\\r"),
            _ => b.push(c),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reals() {
        assert_eq!(format_real(1.0), "1");
        assert_eq!(format_real(-0.00001), "0");
        assert_eq!(format_real(0.12346), "0.1235");
        assert_eq!(format_real(f64::NAN), "0");
        assert_eq!(format_real(f64::INFINITY), "0");
        assert_eq!(format_real(1e300), format_real(3.403e38));
        assert_eq!(format_real(1e300).len(), 39);
    }

    #[test]
    fn names_and_strings() {
        assert_eq!(escape_name("A b#/"), "A#20b#23#2F");
        let mut b = Vec::new();
        escape_string(&mut b, b"a(b)\\\n\r");
        assert_eq!(b, b"a\\(b\\)\\\\\\n\\r");
    }

    #[test]
    fn unfilled_object_is_an_error() {
        let mut w = Writer::default();
        w.alloc();
        assert!(matches!(w.serialize(), Err(crate::Error::Unfilled(1))));
    }
}
