//! Differential test of the HTML parser against Go (parity unit 3). Go
//! `pkg/internal/html/porthtml_test.go` parses a corpus (the showcase
//! document, each string literal of the Go tests that has a tag, and
//! documents with deep nesting) and records the DOM:
//!
//!     OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/internal/html -run TestRecordHTML
//!     cp $OMNIDOC_RECORD_DIR/html-cases.bin rust/crates/html/tests/data/
//!
//! The recording is committed, so the test needs no Go toolchain.

use omnidoc_css::port::GoDump;
use omnidoc_html::{Child, Document, ElementRef, ParseError};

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
    fn i32(&mut self) -> i64 {
        i64::from(i32::from_le_bytes(self.take(4).try_into().unwrap()))
    }
    fn bytes(&mut self) -> &'a [u8] {
        let n = self.u32() as usize;
        self.take(n)
    }
    fn text(&mut self) -> String {
        String::from_utf8_lossy(self.bytes()).into_owned()
    }
}

/// Reads the Go dump of one element and its subtree, and compares the Rust
/// element with it. The dump is read to its end also after a difference.
fn check(r: &mut Reader, el: Option<ElementRef>, path: &str, diffs: &mut Vec<String>) {
    let differ = |diffs: &mut Vec<String>, what: &str, go: String, rust: String| {
        if el.is_some() && go != rust && diffs.len() < 8 {
            diffs.push(format!("{path} {what}: go {go:.300?}, rust {rust:.300?}"));
        }
    };
    let tag = r.text();
    let path = format!("{path}/{tag}");
    differ(
        diffs,
        "tag",
        tag,
        el.map_or(String::new(), |e| e.tag().to_string()),
    );
    let go_attrs: Vec<(String, String)> = (0..r.u32()).map(|_| (r.text(), r.text())).collect();
    let rust_attrs = el.map_or(Vec::new(), |e| {
        e.attrs()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    });
    differ(
        diffs,
        "attributes",
        format!("{go_attrs:?}"),
        format!("{rust_attrs:?}"),
    );
    differ(
        diffs,
        "id",
        r.text(),
        el.map_or(String::new(), |e| e.id().to_string()),
    );
    let go_classes: Vec<String> = (0..r.u32()).map(|_| r.text()).collect();
    differ(
        diffs,
        "classes",
        format!("{go_classes:?}"),
        format!("{:?}", el.map_or(&[][..], |e| e.classes())),
    );
    let go_sibling = [r.i32(), r.i32(), r.i32(), r.i32()];
    let rust_sibling = el
        .map(|e| e.sibling_index())
        .map_or([0; 4], |s| [s.pos, s.last, s.type_pos, s.type_last]);
    differ(
        diffs,
        "sibling index",
        format!("{go_sibling:?}"),
        format!("{rust_sibling:?}"),
    );
    let (is_foreign, foreign) = (r.u8() != 0, r.text());
    let rust_foreign = el.and_then(|e| e.foreign_source());
    differ(
        diffs,
        "foreign source",
        format!("{is_foreign} {foreign}"),
        format!(
            "{} {}",
            rust_foreign.is_some(),
            rust_foreign.unwrap_or_default()
        ),
    );

    let count = r.u32() as usize;
    let children: Vec<Child> = el.map_or(Vec::new(), |e| e.children().collect());
    differ(
        diffs,
        "child count",
        count.to_string(),
        children.len().to_string(),
    );
    for i in 0..count {
        let child = children.get(i).copied();
        match r.u8() {
            1 => match child {
                Some(Child::Element(e)) => check(r, Some(e), &path, diffs),
                _ => {
                    differ(
                        diffs,
                        &format!("child {i}"),
                        "an element".into(),
                        "text or nothing".into(),
                    );
                    check(r, None, &path, diffs);
                }
            },
            _ => {
                let go = r.text();
                let rust = match child {
                    Some(Child::Text(t)) => format!("text {t}"),
                    Some(Child::Element(e)) => format!("<{}>", e.tag()),
                    None => "nothing".into(),
                };
                differ(diffs, &format!("child {i}"), format!("text {go}"), rust);
            }
        }
    }
}

#[test]
fn differential() {
    let file = include_bytes!("data/html-cases.bin");
    let mut r = Reader(file);
    assert_eq!(r.take(6), b"OHTV1\0");
    let documents = r.u32();
    let (mut parsed, mut not_utf8, mut bom_rule, mut differences) = (0, 0, 0, Vec::new());
    for doc in 0..documents {
        let src = r.bytes();
        // 0 parses; 1 the nesting is too deep; 2 another error.
        let class = r.u8();
        let rust = Document::parse(src);
        let rust_class = match &rust {
            Ok(_) => 0,
            Err(ParseError::TooDeeplyNested { .. }) => 1,
            Err(ParseError::TooManyOpenElements) => 2,
        };
        // Go keeps bytes that are not UTF-8; Rust replaces them.
        let utf8 = std::str::from_utf8(src).is_ok();
        not_utf8 += usize::from(!utf8);
        // PARITY-CONTRACT.md, accepted Go defect: a byte order mark at the
        // start is text in Go. Rust drops it, as the HTML standard says.
        let bom = src.starts_with("\u{FEFF}".as_bytes());
        bom_rule += usize::from(bom);
        let comparable = utf8 && !bom;
        let name = format!("document {doc} ({:.60?})", String::from_utf8_lossy(src));
        if comparable && class != rust_class {
            differences.push(format!("{name}: go class {class}, rust class {rust_class}"));
        }
        if class != 0 {
            continue;
        }
        parsed += 1;
        let rust = rust.ok().filter(|_| comparable);
        let mut diffs = Vec::new();
        check(&mut r, rust.as_ref().map(|d| d.root()), "", &mut diffs);
        let go_sheets: Vec<String> = (0..r.u32()).map(|_| r.text()).collect();
        let go_links: Vec<String> = (0..r.u32()).map(|_| r.text()).collect();
        if let Some(d) = &rust {
            let sheets: Vec<String> = d.style_sheets.iter().map(|s| s.go_dump_string()).collect();
            if sheets != go_sheets {
                diffs.push(format!(
                    "style sheets: go {}, rust {}",
                    go_sheets.len(),
                    sheets.len()
                ));
            }
            if d.link_refs != go_links {
                diffs.push(format!(
                    "link refs: go {go_links:?}, rust {:?}",
                    d.link_refs
                ));
            }
        }
        differences.extend(diffs.into_iter().map(|d| format!("{name}: {d}")));
    }
    assert!(
        r.0.is_empty(),
        "{} bytes of the recording were not read",
        r.0.len()
    );
    eprintln!(
        "html differential: {documents} documents ({parsed} parse in Go, {not_utf8} not UTF-8, {bom_rule} under the byte order mark rule), {} differences",
        differences.len()
    );
    for d in differences.iter().take(40) {
        eprintln!("  {d:.700}");
    }
    assert!(
        differences.is_empty(),
        "{} differences from Go",
        differences.len()
    );
}
