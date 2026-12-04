//! Differential test against Go. Go `pkg/pdf/portcases_test.go` parses each
//! fixture PDF, and damaged variants of it, and records a canonical dump of
//! the result. This module makes the same dump and compares.
//!
//!     OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/pdf -run TestRecordPDFCases
//!     OMNIDOC_RECORD_DIR=/abs/dir cargo test -p omnidoc-pdf differential -- --nocapture
//!
//! The fixtures with no damage are committed (`testdata/pdf-core-cases.bin`),
//! so `core_cases` runs with no Go toolchain. It covers the Go tests that
//! parse the generated fixtures (`pdf_test.go`, `crypt_test.go`,
//! `contents_test.go`, `malformed_test.go`).

use std::fmt::Write;

use sha2::{Digest, Sha256};

use crate::error::Error;
use crate::object::{Dict, Object};
use crate::page::Rectangle;
use crate::Document;

fn hex(b: &[u8]) -> String {
    b.iter().fold(String::new(), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

fn hash(b: &[u8]) -> String {
    hex(&Sha256::digest(b)[..8])
}

fn rect(r: Rectangle) -> String {
    let bits = |v: f64| format!("{:016x}", v.to_bits());
    [bits(r.llx), bits(r.lly), bits(r.urx), bits(r.ury)].join(",")
}

fn canon_dict(d: &Dict) -> String {
    // `Dict` iterates in the order of the key bytes, as the Go dump sorts.
    let parts: Vec<String> = d
        .iter()
        .map(|(k, v)| format!("{}={}", hex(k.as_bytes()), canon(v)))
        .collect();
    format!("<<{}>>", parts.join(" "))
}

fn canon(o: &Object) -> String {
    match o {
        Object::Null => "null".into(),
        Object::Boolean(v) => v.to_string(),
        Object::Integer(v) => format!("i:{v}"),
        Object::Real(v) => format!("r:{:016x}", v.to_bits()),
        Object::String(v) => format!("s:{}", hex(v)),
        Object::Name(v) => format!("n:{}", hex(v.as_bytes())),
        Object::Reference(r) => format!("R:{}:{}", r.number, r.generation),
        Object::Array(a) => format!("[{}]", a.iter().map(canon).collect::<Vec<_>>().join(" ")),
        Object::Dict(d) => canon_dict(d),
        Object::Stream(s) => format!(
            "stream({},{},{})",
            canon_dict(&s.dict),
            s.raw.len(),
            hash(&s.raw)
        ),
    }
}

fn err_class(e: &Error) -> &'static str {
    use omnidoc_filter::ErrorKind;
    match e.root() {
        Error::NeedsPassword => "needs-password",
        Error::Encrypted(_) => "encrypted",
        Error::Filter { source, .. } => match source.kind() {
            ErrorKind::TooLarge => "filter-too-large",
            ErrorKind::Unsupported => "filter-unsupported",
            ErrorKind::Ccitt => "filter-ccitt",
            _ => "error",
        },
        _ => "error",
    }
}

/// Accepted Go defect (PARITY-CONTRACT.md, 2026-12-01): on a truncated
/// deflate stream, Go `compress/flate` drops the last complete symbol. The
/// Rust output is then the Go output and 258 bytes at most.
///
/// `go_line` is the line of the Go dump for the same object or page, and
/// `field` is `decoded` or `content`. If the Go result `ok:LEN:HASH` is a
/// prefix of `rust` in that way, this gives the Go length and hash.
fn accepted_truncation(go_line: Option<&str>, field: &str, rust: &[u8]) -> Option<(usize, String)> {
    let value = go_line?
        .split(' ')
        .find_map(|part| part.strip_prefix(field)?.strip_prefix("=ok:"))?;
    let (len, go_hash) = value.split_once(':')?;
    let len: usize = len.parse().ok()?;
    let longer = rust.len() > len && rust.len() - len <= 258;
    (longer && hash(&rust[..len]) == go_hash).then(|| (len, go_hash.to_string()))
}

/// The canonical dump of one document. Keep it in step with Go `portDump`.
///
/// `go` is the Go dump, if there is one. It is read only to apply
/// `accepted_truncation`; `known` counts the lines where that rule applied.
fn dump(data: &[u8], go: Option<&str>, known: &mut usize) -> String {
    let go_line = |prefix: &str| go?.lines().find(|l| l.starts_with(prefix));
    let d = match Document::parse(data.to_vec()) {
        Ok(d) => d,
        Err(e) => return format!("parse: {}\n", err_class(&e)),
    };
    let mut b = String::new();
    let trailer = d.trailer().map_or("nil".into(), |t| canon_dict(t));
    let _ = writeln!(
        b,
        "parse: ok\npages: {}\ntrailer: {trailer}",
        d.page_count()
    );
    for (i, pg) in d.pages().iter().enumerate() {
        let _ = write!(
            b,
            "page {i}: mb={} cb={} rot={} res={} dict={}",
            rect(pg.media_box),
            rect(pg.crop_box),
            pg.rotate,
            canon_dict(&pg.resources),
            canon_dict(pg.dict()),
        );
        let _ = match pg.content_bytes(&d) {
            Ok(content) => {
                let go = accepted_truncation(go_line(&format!("page {i}: ")), "content", &content);
                *known += usize::from(go.is_some());
                let (len, sum) = go.unwrap_or_else(|| (content.len(), hash(&content)));
                writeln!(b, " content=ok:{len}:{sum}")
            }
            Err(e) => writeln!(b, " content={}", err_class(&e)),
        };
    }
    let mut nums: Vec<i64> = d.xref.keys().copied().collect();
    nums.sort_unstable();
    for num in nums {
        let obj = d.load_object(num);
        let _ = write!(b, "obj {num}: {}", canon(&obj));
        if let Object::Stream(s) = &obj {
            let _ = match d.decoded_stream(s) {
                Ok((decoded, image_filter)) => {
                    let go =
                        accepted_truncation(go_line(&format!("obj {num}: ")), "decoded", &decoded);
                    *known += usize::from(go.is_some());
                    let (len, sum) = go.unwrap_or_else(|| (decoded.len(), hash(&decoded)));
                    let image_filter = image_filter.unwrap_or_default();
                    write!(
                        b,
                        " decoded=ok:{len}:{sum} img={}",
                        hex(image_filter.as_bytes())
                    )
                }
                Err(e) => write!(b, " decoded={}", err_class(&e)),
            };
        }
        b.push('\n');
    }
    b
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> &'a [u8] {
        let (head, tail) = self.0.split_at(n);
        self.0 = tail;
        head
    }
    fn u32(&mut self) -> usize {
        u32::from_le_bytes(self.take(4).try_into().unwrap()) as usize
    }
    fn bytes(&mut self) -> &'a [u8] {
        let n = self.u32();
        self.take(n)
    }
}

fn compare(label: &str, file: &[u8]) {
    let mut r = Reader(file);
    assert_eq!(r.take(6), b"OPCV1\0");
    let total = r.u32();
    let mut differences = Vec::new();
    let mut parsed = 0;
    let mut known = 0;
    for _ in 0..total {
        let name = String::from_utf8_lossy(r.bytes()).into_owned();
        let data = r.bytes();
        let want = String::from_utf8_lossy(r.bytes()).into_owned();
        let got = dump(data, Some(&want), &mut known);
        parsed += usize::from(want.starts_with("parse: ok"));
        if got != want {
            // The first line that differs.
            let line = want
                .lines()
                .zip(got.lines())
                .enumerate()
                .find(|(_, (w, g))| w != g)
                .map(|(i, (w, g))| {
                    format!("line {i}:\n      go:   {:.300}\n      rust: {:.300}", w, g)
                })
                .unwrap_or_else(|| {
                    format!(
                        "go has {} lines, rust has {}",
                        want.lines().count(),
                        got.lines().count()
                    )
                });
            differences.push(format!("{name}: {line}"));
        }
    }
    eprintln!(
        "{label}: {total} cases compared ({parsed} parse in Go), {} differences, {known} streams with the accepted truncated-symbol difference",
        differences.len()
    );
    for d in differences.iter().take(25) {
        eprintln!("  {d}");
    }
    assert!(
        differences.is_empty(),
        "{} of {total} cases differ from Go",
        differences.len()
    );
}

#[test]
fn core_cases() {
    compare("core_cases", include_bytes!("testdata/pdf-core-cases.bin"));
}

#[test]
fn differential() {
    let Some(dir) = std::env::var_os("OMNIDOC_RECORD_DIR") else {
        eprintln!("differential: skipped (OMNIDOC_RECORD_DIR is not set)");
        return;
    };
    let path = std::path::Path::new(&dir).join("pdf-cases.bin");
    let file = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    compare("differential", &file);
}

/// The PDF bytes of one committed fixture.
fn core_fixture(name: &str) -> Vec<u8> {
    let mut r = Reader(include_bytes!("testdata/pdf-core-cases.bin"));
    r.take(6);
    for _ in 0..r.u32() {
        let (case, data, _dump) = (r.bytes(), r.bytes(), r.bytes());
        if case == name.as_bytes() {
            return data.to_vec();
        }
    }
    panic!("no fixture {name}");
}

// A `Document` is shared between the page-render threads. Go has the same
// test with the race detector (`TestConcurrentResolve`); here the compiler
// checks `Sync`, and this test checks that the lazy caches give the same
// objects to each thread.
#[test]
fn concurrent_access_gives_the_same_objects() {
    fn assert_sync<T: Send + Sync>() {}
    assert_sync::<Document>();

    for name in [
        "core-objstm",
        "core-xref-stream",
        "core-encrypted-rc4",
        "core-multipage",
    ] {
        let doc = Document::parse(core_fixture(name)).unwrap();
        let mut nums: Vec<i64> = doc.xref.keys().copied().collect();
        nums.sort_unstable();
        let read = |reverse: bool| {
            let mut order = nums.clone();
            if reverse {
                order.reverse();
            }
            let mut objects: Vec<(i64, String)> = order
                .iter()
                .map(|&n| (n, canon(&doc.load_object(n))))
                .collect();
            objects.sort();
            let contents: Vec<_> = doc
                .pages()
                .iter()
                .map(|p| p.content_bytes(&doc).ok())
                .collect();
            (objects, contents)
        };
        let results: Vec<_> = std::thread::scope(|s| {
            let threads: Vec<_> = (0..8).map(|i| s.spawn(move || read(i % 2 == 1))).collect();
            threads.into_iter().map(|t| t.join().unwrap()).collect()
        });
        // A new document, read on one thread, is the reference.
        let fresh = Document::parse(core_fixture(name)).unwrap();
        let reference: Vec<(i64, String)> = nums
            .iter()
            .map(|&n| (n, canon(&fresh.load_object(n))))
            .collect();
        for (objects, contents) in &results {
            assert_eq!(objects, &reference, "{name}");
            assert_eq!(contents, &results[0].1, "{name}");
        }
    }
}

// Go: the bomb tests of `pdf_test.go` lower the limit with
// `filter.SetMaxDecodedSizeForTest`. Here the limit is an argument.
#[test]
fn decoded_size_limit_is_an_error_class() {
    let data = core_fixture("core-flate");
    let doc = Document::parse(data.clone()).unwrap();
    let content = doc.page(0).unwrap().content_bytes(&doc).unwrap();
    assert!(content.len() > 8);

    let limited = Document::parse_with_limit(data, 8).unwrap();
    let err = limited
        .page(0)
        .unwrap()
        .content_bytes(&limited)
        .unwrap_err();
    assert_eq!(err_class(&err), "filter-too-large", "{err}");
}

// Go `TestDecryptStandard` and `TestDecryptNeedsPassword`.
#[test]
fn decrypt_standard() {
    for name in [
        "core-encrypted-rc4",
        "gen-encrypted-aesv2",
        "gen-encrypted-aesv3",
    ] {
        let doc = Document::parse(core_fixture(name)).unwrap();
        assert_eq!(doc.page_count(), 1, "{name}");
        // Stream decryption.
        let content = doc.page(0).unwrap().content_bytes(&doc).unwrap();
        assert_eq!(content, b"1 0 0 rg 100 100 200 150 re f", "{name}");
        // String decryption.
        let root = doc.get_dict(doc.trailer().unwrap().get("Root")).unwrap();
        let title = doc.resolve_opt(root.get("Title"));
        assert_eq!(
            title,
            Some(Object::String(b"Omnidoc Secret".to_vec())),
            "{name}"
        );
    }
    let err = Document::parse(core_fixture("gen-encrypted-needs-password")).unwrap_err();
    assert!(matches!(err, Error::NeedsPassword), "{err}");
}

#[test]
fn garbage_is_an_error_and_not_a_panic() {
    for data in [
        &b""[..],
        b"%PDF-1.4",
        b"not a pdf",
        b"startxref\n0\n%%EOF",
        b"1 0 obj << >> endobj",
    ] {
        assert!(
            Document::parse(data.to_vec()).is_err(),
            "{:?}",
            String::from_utf8_lossy(data)
        );
    }
}
