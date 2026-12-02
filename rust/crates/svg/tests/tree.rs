//! Differential test of the element tree and the document index against Go
//! (parity unit 3). Go `pkg/internal/svg/porttree_test.go` records the tree
//! of the resvg test files, of edge cases and of damaged documents:
//!
//!     OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/internal/svg -run TestRecordTrees
//!
//! The recordings are in `tests/data`, so the test needs no Go toolchain.
//!
//! The XML reader is not a port (`quick-xml`, not Go `encoding/xml`). A
//! document that is XML must give the tree of Go. A damaged document must
//! give the result class of Go or an error, and must not panic; the test
//! counts the damaged documents with the tree of Go.

use std::cell::Cell;
use std::fmt::Write;

use omnidoc_svg::doc::{Content, Document, Error};
use omnidoc_svg::index::DocIndex;

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> &'a [u8] {
        let (head, tail) = self.0.split_at(n);
        self.0 = tail;
        head
    }
    fn u8(&mut self) -> u8 {
        self.take(1)[0]
    }
    fn u32(&mut self) -> u32 {
        u32::from_le_bytes(self.take(4).try_into().unwrap())
    }
    fn bytes(&mut self) -> &'a [u8] {
        let n = self.u32() as usize;
        self.take(n)
    }
    fn str(&mut self) -> &'a str {
        std::str::from_utf8(self.bytes()).unwrap()
    }
}

fn esc(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
}

/// The text form of Go `portTreeDump`.
fn dump(doc: &Document) -> String {
    let mut b = String::new();
    for el in &doc.elements {
        let parent = el.parent.map_or(-1, |p| p as i64);
        writeln!(b, "E {}|{}|{parent}", el.space, el.local).unwrap();
        for (k, v) in &el.attrs {
            writeln!(b, "A {}={}", esc(k), esc(v)).unwrap();
        }
        writeln!(b, "I {}", esc(&el.id)).unwrap();
        writeln!(b, "C {}", esc(&el.classes.join(","))).unwrap();
        writeln!(b, "T {}", esc(&el.text)).unwrap();
        for c in &el.content {
            match c {
                Content::Element(id) => writeln!(b, "K e{id}").unwrap(),
                Content::Text(t) => writeln!(b, "K t{}", esc(t)).unwrap(),
            }
        }
    }
    let mut warns = Vec::new();
    let idx = DocIndex::build(doc, &mut |key, _| warns.push(key.to_string()));
    for (tag, map) in [("ID", &idx.ids), ("DEF", &idx.defs)] {
        let mut keys: Vec<&String> = map.keys().collect();
        keys.sort();
        for k in keys {
            writeln!(b, "{tag} {} {}", esc(k), map[k]).unwrap();
        }
    }
    for sheet in &idx.sheets {
        let decls: usize = sheet.rules.iter().map(|r| r.declarations.len()).sum();
        writeln!(
            b,
            "S {} {decls} {}",
            sheet.rules.len(),
            sheet.unsupported.len()
        )
        .unwrap();
    }
    for w in warns {
        writeln!(b, "W {}", esc(&w)).unwrap();
    }
    b
}

/// The first line that differs.
fn first_difference(want: &str, got: &str) -> String {
    let (mut w, mut g) = (want.lines(), got.lines());
    for n in 1.. {
        match (w.next(), g.next()) {
            (None, None) => break,
            (a, b) if a != b => {
                return format!("line {n}: go {:?}, rust {:?}", a, b);
            }
            _ => {}
        }
    }
    "no difference".to_string()
}

#[derive(Default)]
struct Report {
    /// Documents that are XML.
    valid: usize,
    elements: usize,
    differences: Vec<String>,
    /// Damaged documents, and those with the result class and the tree of
    /// Go.
    damaged: usize,
    damaged_same_class: usize,
    damaged_same_tree: usize,
    /// Go gives a tree and Rust gives an error.
    damaged_rejected: usize,
}

fn replay(file: &str, report: &mut Report) {
    let data_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data");
    let corpus =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../testdata/svg/resvg");
    let data = std::fs::read(data_dir.join(file)).unwrap_or_else(|e| panic!("{file}: {e}"));
    let mut r = Reader(&data);
    while !r.0.is_empty() {
        let group = r.u8();
        let name = r.str();
        let src = if r.u8() == 1 {
            r.bytes().to_vec()
        } else {
            std::fs::read(corpus.join(name)).unwrap_or_else(|e| panic!("{name}: {e}"))
        };
        let go_status = r.u8();
        let go_logs = r.u32() as usize;
        let want = r.str();

        let logs = Cell::new(0usize);
        let result = Document::parse(&src, &|_| logs.set(logs.get() + 1));
        let (status, got) = match &result {
            Ok(doc) => (0, dump(doc)),
            Err(Error::NotSvg(_)) => (1, String::new()),
            Err(Error::Xml(_) | Error::Utf8(_)) => (2, String::new()),
        };
        if group == 0 {
            report.valid += 1;
            if let Ok(doc) = &result {
                report.elements += doc.elements.len();
            }
            if status != go_status {
                report
                    .differences
                    .push(format!("{name}: go status {go_status}, rust {status}"));
            } else if got != want {
                report
                    .differences
                    .push(format!("{name}: {}", first_difference(want, &got)));
            } else if logs.get() != go_logs {
                report.differences.push(format!(
                    "{name}: go logs {go_logs} messages, rust {}",
                    logs.get()
                ));
            }
        } else {
            report.damaged += 1;
            if status == go_status {
                report.damaged_same_class += 1;
                if got == want {
                    report.damaged_same_tree += 1;
                }
            } else {
                if go_status == 0 {
                    report.damaged_rejected += 1;
                }
                if std::env::var_os("TREE_VERBOSE").is_some() {
                    eprintln!("  class: {name}: go {go_status}, rust {status}");
                }
            }
        }
    }
}

#[test]
fn trees() {
    let mut report = Report::default();
    replay("svg-tree-cases.bin", &mut report);
    replay("svg-trees.bin", &mut report);
    eprintln!(
        "trees: {} documents ({} elements), {} differences",
        report.valid,
        report.elements,
        report.differences.len()
    );
    eprintln!(
        "trees: {} damaged documents: {} with the result class of Go, {} with the tree of Go, \
         {} that Go reads and Rust rejects",
        report.damaged,
        report.damaged_same_class,
        report.damaged_same_tree,
        report.damaged_rejected
    );
    for d in report.differences.iter().take(40) {
        eprintln!("  {d:.400}");
    }
    assert!(
        report.differences.is_empty(),
        "{} documents differ from Go",
        report.differences.len()
    );
    assert!(report.valid >= 900 && report.damaged >= 500);
}
