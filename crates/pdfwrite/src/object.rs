//! The write-only PDF object model and the file serializer.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::Write as _;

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

/// Writes the indirect objects of a file to its output as they come.
///
/// An object is written when it gets its value, so the file holds the
/// objects in that order (not in id order); the cross-reference table at
/// the end gives the offset of each id. The first error of the output stops
/// the writes and is the result of [`Writer::finish`].
pub(crate) struct Writer<'o> {
    out: std::io::BufWriter<&'o mut dyn std::io::Write>,
    /// The bytes written so far.
    pos: usize,
    /// The offset of each id, from id 1; `None` for an id that has no value
    /// yet.
    offsets: Vec<Option<usize>>,
    root: Option<Ref>,
    info: Option<Ref>,
    err: Option<std::io::Error>,
    /// The serialized value (or stream dictionary) of the current object.
    scratch: Vec<u8>,
}

impl<'o> Writer<'o> {
    /// A writer that has written the file header to `out`.
    pub(crate) fn new(out: &'o mut dyn std::io::Write) -> Self {
        let mut w = Writer {
            out: std::io::BufWriter::with_capacity(1 << 16, out),
            pos: 0,
            offsets: Vec::new(),
            root: None,
            info: None,
            err: None,
            scratch: Vec::new(),
        };
        w.emit(b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n");
        w
    }

    /// True if the output gave an error; nothing more is written.
    pub(crate) fn failed(&self) -> bool {
        self.err.is_some()
    }

    fn emit(&mut self, data: &[u8]) {
        if self.err.is_some() {
            return;
        }
        match self.out.write_all(data) {
            Ok(()) => self.pos += data.len(),
            Err(e) => self.err = Some(e),
        }
    }

    /// Writes object `id`: the value (or stream dictionary) in `scratch`,
    /// then the stream data if there is one.
    fn emit_object(&mut self, id: Ref, stream: Option<&[u8]>) {
        self.offsets[id.0 as usize - 1] = Some(self.pos);
        let scratch = std::mem::take(&mut self.scratch);
        self.emit(format!("{} 0 obj\n", id.0).as_bytes());
        self.emit(&scratch);
        if let Some(data) = stream {
            self.emit(b"\nstream\n");
            self.emit(data);
            self.emit(b"\nendstream");
        }
        self.emit(b"\nendobj\n");
        self.scratch = scratch;
    }

    /// Reserves the next id.
    pub(crate) fn alloc(&mut self) -> Ref {
        self.offsets.push(None);
        Ref(self.offsets.len() as u32)
    }

    pub(crate) fn put(&mut self, id: Ref, obj: Obj) {
        self.scratch.clear();
        write_obj(&mut self.scratch, &obj);
        self.emit_object(id, None);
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
        self.add_zlib_stream(dict, &miniz_oxide::deflate::compress_to_vec_zlib(data, 6))
    }

    /// Adds a stream whose data is already compressed (zlib).
    pub(crate) fn add_zlib_stream(&mut self, mut dict: Dict, data: &[u8]) -> Ref {
        dict.insert("Filter".into(), Obj::name("FlateDecode"));
        dict.insert("Length".into(), Obj::Int(data.len() as i64));
        let id = self.alloc();
        self.scratch.clear();
        write_dict(&mut self.scratch, &dict);
        self.emit_object(id, Some(data));
        id
    }

    /// Writes the cross-reference table and the trailer, and flushes the
    /// output. An id that was allocated and never filled is an error of the
    /// writer.
    pub(crate) fn finish(mut self) -> Result<(), crate::Error> {
        if let Some(e) = self.err.take() {
            return Err(crate::Error::Write(e));
        }
        if let Some(i) = self.offsets.iter().position(Option::is_none) {
            return Err(crate::Error::Unfilled(i + 1));
        }
        let xref = self.pos;
        let n = self.offsets.len() + 1;
        let mut t = format!("xref\n0 {n}\n0000000000 65535 f \n");
        for off in self.offsets.iter().flatten() {
            let _ = writeln!(t, "{off:010} 00000 n ");
        }
        let mut b = t.into_bytes();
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
        self.emit(&b);
        if self.err.is_none() {
            if let Err(e) = self.out.flush() {
                self.err = Some(e);
            }
        }
        match self.err {
            Some(e) => Err(crate::Error::Write(e)),
            None => Ok(()),
        }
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

/// A real as text: fixed point with at most 4 decimals, no trailing zeros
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

/// A name with `#xx` for the bytes that a bare name cannot hold.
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

/// Writes the escaped body of a literal string.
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
        let mut out = Vec::new();
        let mut w = Writer::new(&mut out);
        w.alloc();
        assert!(matches!(w.finish(), Err(crate::Error::Unfilled(1))));
    }

    #[test]
    fn objects_are_written_in_put_order_with_their_offsets() {
        let mut out = Vec::new();
        let mut w = Writer::new(&mut out);
        let a = w.alloc();
        let b = w.put1(Obj::Int(7));
        w.put(a, Obj::Ref(b));
        w.set_root(a);
        w.finish().unwrap();
        let at = |pat: &[u8]| out.windows(pat.len()).position(|w| w == pat).unwrap();
        let (one, two) = (at(b"1 0 obj"), at(b"2 0 obj"));
        let s = String::from_utf8_lossy(&out).into_owned();
        assert!(two < one, "{s}");
        let want = format!("{one:010} 00000 n \n{two:010} 00000 n ");
        assert!(s.contains(&want), "{s}");
    }

    #[test]
    fn output_error_is_the_result() {
        struct Full;
        impl std::io::Write for Full {
            fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
                Err(std::io::Error::other("full"))
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let mut out = Full;
        let mut w = Writer::new(&mut out);
        w.put1(Obj::Str(vec![b'x'; 1 << 17]));
        assert!(w.failed());
        assert!(matches!(w.finish(), Err(crate::Error::Write(_))));
    }
}
