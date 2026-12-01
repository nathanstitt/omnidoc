//! Differential test of box generation against Go (parity unit 3). Go
//! `pkg/internal/layout/css/portboxes_test.go` records the box tree of the
//! showcase document and of each string literal of the layout tests that
//! has a tag, for the screen and for print.
//!
//!     OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/internal/layout/css -run TestRecordBoxTrees
//!     OMNIDOC_RECORD_DIR=/abs/dir cargo test --release -p omnidoc-layout-css --test boxtrees -- --nocapture
//!
//! With no `OMNIDOC_RECORD_DIR` the test does nothing.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

use omnidoc_css::port::GoDump;
use omnidoc_css::Media;
use omnidoc_html::Document;
use omnidoc_layout_css::{build, BoxNode};
use omnidoc_resource::DirLoader;

struct Reader<'a> {
    data: &'a [u8],
    dumps: Vec<&'a str>,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> &'a [u8] {
        let (head, tail) = self.data.split_at(n);
        self.data = tail;
        head
    }
    fn u8(&mut self) -> u8 {
        self.take(1)[0]
    }
    fn flag(&mut self) -> bool {
        self.u8() != 0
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
    fn dump(&mut self) -> &'a str {
        let i = self.u32();
        if i == u32::MAX {
            let s = std::str::from_utf8(self.bytes()).expect("a dump is ASCII");
            self.dumps.push(s);
            return s;
        }
        self.dumps[i as usize]
    }
}

/// Reports whether two dumps are equal, where a float (`f` and 16 hex
/// digits) can differ in its last bits (PARITY-CONTRACT.md: 1e-12 relative).
fn dumps_match(go: &str, rust: &str) -> bool {
    if go == rust {
        return true;
    }
    let (a, b) = (go.as_bytes(), rust.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    let float_at = |s: &[u8], i: usize| -> Option<f64> {
        let hex = s.get(i + 1..i + 17)?;
        if s[i] != b'f' || !hex.iter().all(u8::is_ascii_hexdigit) {
            return None;
        }
        let bits = u64::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok()?;
        Some(f64::from_bits(bits))
    };
    let mut i = 0;
    while i < a.len() {
        if a[i] != b[i] {
            return false;
        }
        match (float_at(a, i), float_at(b, i)) {
            (Some(x), Some(y)) => {
                if !(x == y || (x - y).abs() <= 1e-12 * x.abs().max(y.abs()).max(1.0)) {
                    return false;
                }
                i += 17;
            }
            _ => i += 1,
        }
    }
    true
}

/// The first place where two dumps differ.
fn dump_difference(go: &str, rust: &str) -> String {
    let at = go
        .bytes()
        .zip(rust.bytes())
        .position(|(x, y)| x != y)
        .unwrap_or(go.len().min(rust.len()));
    let start = go[..at].rfind(';').map_or(0, |i| i + 1);
    let end = |s: &str| (at + 50).min(s.len());
    format!(
        "go `{}` rust `{}`",
        &go[start..end(go)],
        &rust[start.min(rust.len())..end(rust)]
    )
}

/// Reads the Go dump of a box and its subtree and compares the Rust box
/// with it. The dump is read to its end also after a difference.
fn check(
    r: &mut Reader,
    b: Option<&BoxNode>,
    doc: &Document,
    path: &str,
    diffs: &mut Vec<String>,
    boxes: &mut usize,
) {
    *boxes += 1;
    let differ = |diffs: &mut Vec<String>, what: &str, go: String, rust: String| {
        if b.is_some() && go != rust && diffs.len() < 6 {
            diffs.push(format!("{path} {what}: go {go:.200}, rust {rust:.200}"));
        }
    };
    let kinds: [u8; 5] = r.take(5).try_into().unwrap();
    let spans = [r.i32(), r.i32(), r.i32()];
    let rust_kinds = b.map(|b| {
        [
            b.kind as u8,
            b.display as u8,
            b.formatting as u8,
            b.float as u8,
            b.position as u8,
        ]
    });
    differ(
        diffs,
        "kind, display, formatting, float, position",
        format!("{kinds:?}"),
        format!("{:?}", rust_kinds.unwrap_or_default()),
    );
    let rust_spans = b.map(|b| [b.col_span, b.row_span, b.heading_lvl]);
    differ(
        diffs,
        "spans and heading level",
        format!("{spans:?}"),
        format!("{:?}", rust_spans.unwrap_or_default()),
    );
    let texts = [r.text(), r.text(), r.text(), r.text()];
    let rust_texts = b.map(|b| {
        [
            b.running_name.clone(),
            b.sem_tag.to_string(),
            b.href.clone(),
            b.text.clone(),
        ]
    });
    differ(
        diffs,
        "running name, role, href, text",
        format!("{texts:?}"),
        format!("{:?}", rust_texts.unwrap_or_default()),
    );
    let style = r.dump();
    if let Some(b) = b {
        let rust = b.style.go_dump_string();
        if !dumps_match(style, &rust) && diffs.len() < 6 {
            diffs.push(format!("{path} style: {}", dump_difference(style, &rust)));
        }
    }
    let marker = r.flag().then(|| (r.text(), r.flag()));
    differ(
        diffs,
        "marker",
        format!("{marker:?}"),
        format!(
            "{:?}",
            b.and_then(|b| b.marker.as_ref())
                .map(|m| (m.text.clone(), m.outside))
        ),
    );
    let replaced = r.flag().then(|| {
        let (tag, control, text) = (r.text(), r.u8(), r.text());
        let attrs: Vec<(String, String)> = (0..r.u32()).map(|_| (r.text(), r.text())).collect();
        (tag, control, text, attrs, r.text())
    });
    let rust_replaced = b.and_then(|b| b.replaced.as_ref()).map(|c| {
        let host = c
            .host_parent
            .and_then(|i| doc.element_at(i))
            .map_or(String::new(), |e| e.tag().to_string());
        let attrs = c
            .attrs
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect::<Vec<_>>();
        (c.tag.clone(), c.control as u8, c.text.clone(), attrs, host)
    });
    differ(
        diffs,
        "replaced content",
        format!("{replaced:?}"),
        format!("{rust_replaced:?}"),
    );

    let count = r.u32() as usize;
    differ(
        diffs,
        "child count",
        count.to_string(),
        b.map_or(0, |b| b.children.len()).to_string(),
    );
    for i in 0..count {
        let child = b.and_then(|b| b.children.get(i));
        check(r, child, doc, &format!("{path}/{i}"), diffs, boxes);
    }
}

#[test]
fn boxtrees() {
    let Some(dir) = std::env::var_os("OMNIDOC_RECORD_DIR") else {
        eprintln!("boxtrees: skipped (OMNIDOC_RECORD_DIR is not set)");
        return;
    };
    let path = std::path::Path::new(&dir).join("boxtree-cases.bin");
    let file = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let mut r = Reader {
        data: &file,
        dumps: Vec::new(),
    };
    assert_eq!(r.take(6), b"OBXV1\0");
    let showcase = DirLoader {
        base: concat!(env!("CARGO_MANIFEST_DIR"), "/../../../testdata/htmldoc").into(),
    };

    let documents = r.u32();
    let (mut boxes, mut differences) = (0usize, Vec::new());
    for d in 0..documents {
        let src = r.bytes();
        let with_loader = r.flag();
        if !r.flag() {
            continue; // Go did not parse the document
        }
        let doc = Document::parse(src).expect("Go parses the document");
        let name = format!("document {d}");
        for media in [Media::Screen, Media::Print] {
            let logs = Arc::new(AtomicU32::new(0));
            let counter = logs.clone();
            let logf: omnidoc_layout_css::Logf = Arc::new(move |_: &str| {
                counter.fetch_add(1, Ordering::Relaxed);
            });
            let loader = with_loader.then_some(&showcase as &dyn omnidoc_resource::ResourceLoader);
            let tree = build(&doc, loader, media, Some(logf));
            let mut diffs = Vec::new();
            check(&mut r, Some(&tree.root), &doc, "", &mut diffs, &mut boxes);
            let running = r.u32() as usize;
            if running != tree.running.len() {
                diffs.push(format!(
                    "running boxes: go {running}, rust {}",
                    tree.running.len()
                ));
            }
            let mut rust_running = tree.running.iter();
            for _ in 0..running {
                let go_name = r.text();
                let rust = rust_running.next();
                if rust.is_some_and(|(n, _)| *n != go_name) {
                    diffs.push(format!("running box name: go {go_name}"));
                }
                check(
                    &mut r,
                    rust.map(|(_, b)| b),
                    &doc,
                    &format!("running({go_name})"),
                    &mut diffs,
                    &mut boxes,
                );
            }
            let (go_faces, go_pages) = (r.dump(), r.dump());
            if go_faces != tree.faces.go_dump_string() {
                diffs.push("font faces".into());
            }
            if go_pages != tree.pages.pages.go_dump_string() {
                diffs.push("page rules".into());
            }
            let (go_logs, go_author) = (r.u32(), r.u32() as usize);
            if go_logs != logs.load(Ordering::Relaxed) {
                diffs.push(format!(
                    "log count: go {go_logs}, rust {}",
                    logs.load(Ordering::Relaxed)
                ));
            }
            if go_author != tree.author_sheets.len() {
                diffs.push(format!(
                    "author sheets: go {go_author}, rust {}",
                    tree.author_sheets.len()
                ));
            }
            differences.extend(diffs.into_iter().map(|x| format!("{name} {media:?}: {x}")));
        }
    }
    assert!(
        r.data.is_empty(),
        "{} bytes of the recording were not read",
        r.data.len()
    );
    eprintln!(
        "boxtrees: {documents} documents, {boxes} boxes, {} differences",
        differences.len()
    );
    for d in differences.iter().take(30) {
        eprintln!("  {d:.500}");
    }
    assert!(
        differences.is_empty(),
        "{} differences from Go",
        differences.len()
    );
}
