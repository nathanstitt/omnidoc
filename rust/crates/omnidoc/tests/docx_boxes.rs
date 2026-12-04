//! Differential test of the DOCX lowering against Go. Go
//! `pkg/omnidoc/portdocxbox_test.go` records, for each package that the
//! reader opens, the box tree of the body, the running header and footer,
//! and the `@page` rules of the section.
//!
//!     OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/omnidoc -run TestRecordDOCXBoxes
//!     OMNIDOC_RECORD_DIR=/abs/dir cargo test --release -p omnidoc --test docx_boxes -- --nocapture
//!
//! Rules: a float in a style dump can differ in its last bits (1e-12
//! relative). A case named `fixed/…` is a Go defect that the port does not
//! copy; `fixed` checks the Rust boxes of each. A reader error is not
//! compared here (tests/docx.rs of omnidoc-docx compares it).

use std::collections::BTreeMap;

use omnidoc::differential::docx_boxes;
use omnidoc_css::port::GoDump;
use omnidoc_layout_css::{BoxNode, DisplayKind};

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

/// Two dumps are equal, where a float (`f` and 16 hex digits) can differ in
/// its last bits.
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

fn dump_difference(go: &str, rust: &str) -> String {
    let at = go
        .bytes()
        .zip(rust.bytes())
        .position(|(x, y)| x != y)
        .unwrap_or(go.len().min(rust.len()));
    let start = go[..at].rfind(';').map_or(0, |i| i + 1);
    let end = |s: &str| (at + 60).min(s.len());
    format!(
        "go `{}` rust `{}`",
        &go[start..end(go)],
        &rust[start.min(rust.len())..end(rust)]
    )
}

/// Reads the Go dump of a box and its subtree and compares the Rust box.
fn check(r: &mut Reader, b: Option<&BoxNode>, path: &str, diffs: &mut Vec<String>) {
    let mut differ = |what: &str, go: String, rust: String| {
        if b.is_some() && go != rust && diffs.len() < 6 {
            diffs.push(format!("{path} {what}: go {go:.300}, rust {rust:.300}"));
        }
    };
    let kinds: [u8; 5] = r.take(5).try_into().unwrap();
    let spans = [r.i32(), r.i32(), r.i32()];
    differ(
        "kind, display, formatting, float, position",
        format!("{kinds:?}"),
        format!(
            "{:?}",
            b.map(|b| [
                b.kind as u8,
                b.display as u8,
                b.formatting as u8,
                b.float as u8,
                b.position as u8
            ])
            .unwrap_or_default()
        ),
    );
    differ(
        "spans and heading level",
        format!("{spans:?}"),
        format!(
            "{:?}",
            b.map(|b| [b.col_span, b.row_span, b.heading_lvl])
                .unwrap_or_default()
        ),
    );
    let texts = [r.text(), r.text(), r.text(), r.text()];
    differ(
        "running name, role, href, text",
        format!("{texts:?}"),
        format!(
            "{:?}",
            b.map(|b| [
                b.running_name.clone(),
                b.sem_tag.to_string(),
                b.href.clone(),
                b.text.clone()
            ])
            .unwrap_or_default()
        ),
    );
    let style = r.dump();
    let marker = r.flag().then(|| (r.text(), r.flag()));
    differ(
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
    differ(
        "replaced content",
        format!("{replaced:?}"),
        format!(
            "{:?}",
            b.and_then(|b| b.replaced.as_ref()).map(|c| (
                c.tag.clone(),
                c.control as u8,
                c.text.clone(),
                c.attrs
                    .iter()
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect::<Vec<_>>(),
                String::new()
            ))
        ),
    );
    let count = r.u32() as usize;
    differ(
        "child count",
        count.to_string(),
        b.map_or(0, |b| b.children.len()).to_string(),
    );
    if let Some(b) = b {
        let rust = b.style.go_dump_string();
        if !dumps_match(style, &rust) && diffs.len() < 6 {
            diffs.push(format!("{path} style: {}", dump_difference(style, &rust)));
        }
    }
    for i in 0..count {
        let child = b.and_then(|b| b.children.get(i));
        check(r, child, &format!("{path}/{i}"), diffs);
    }
}

/// The deepest chain of list containers under a box.
fn list_depth(b: &BoxNode) -> usize {
    let own = usize::from(
        b.display == DisplayKind::Block
            && b.formatting != omnidoc_layout_css::FormattingContext::Inline,
    );
    own + b.children.iter().map(list_depth).max().unwrap_or(0)
}

fn fixed(name: &str, root: &BoxNode, data: &[u8]) {
    match name {
        "fixed/row-span-ends" => {
            let table = &root.children[0].children[0];
            assert_eq!(table.children[0].children[0].row_span, 1);
            // The continue cell of row 2 is not drawn.
            assert_eq!(table.children[2].children.len(), 1);
        }
        "fixed/list-level-cap" => {
            // root, body, the list, and levels 1 to 8.
            assert_eq!(list_depth(root), 11);
        }
        "fixed/seed-gridspan" => {
            let table = &root.children[0].children[0];
            assert_eq!(table.children[0].children[0].col_span, 1000);
            // The layout and the raster stay small (Go uses gigabytes).
            let doc = omnidoc::Document::open_bytes_as(
                omnidoc::Format::Docx,
                data.to_vec(),
                omnidoc::OpenOptions::new(),
            )
            .expect("the document opens");
            let opts = omnidoc::RasterOptions {
                dpi: 20.0,
                ..Default::default()
            };
            doc.rasterize_page(0, &opts).expect("page 0 rasters");
        }
        _ => panic!("no rule for {name}"),
    }
}

#[test]
fn docx_lowering() {
    let Some(dir) = std::env::var_os("OMNIDOC_RECORD_DIR") else {
        eprintln!("OMNIDOC_RECORD_DIR not set");
        return;
    };
    let path = std::path::Path::new(&dir).join("docx-boxes.bin");
    let Ok(file) = std::fs::read(&path) else {
        eprintln!("{} not found", path.display());
        return;
    };
    let mut r = Reader {
        data: &file,
        dumps: Vec::new(),
    };
    assert_eq!(r.take(6), b"ODXB1\0");
    let n = r.u32();
    let (mut opened, mut differ, mut fixed_n) = (0, 0, 0);
    for _ in 0..n {
        let name = r.text();
        let data = r.bytes();
        if !r.flag() {
            continue;
        }
        opened += 1;
        let got = docx_boxes(data);
        let (root, running, sheet) = match &got {
            Ok((root, running, sheet)) => (Some(root), Some(running), Some(sheet)),
            Err(_) => (None, None, None),
        };
        let mut diffs = Vec::new();
        if got.is_err() {
            diffs.push(format!("rust error: {:?}", got.as_ref().err()));
        }
        check(&mut r, root, "", &mut diffs);
        let go_running = r.u32() as usize;
        let empty = BTreeMap::new();
        let running = running.unwrap_or(&empty);
        if go_running != running.len() {
            diffs.push(format!("running: go {go_running}, rust {}", running.len()));
        }
        let mut rust_running = running.iter();
        for _ in 0..go_running {
            let go_name = r.text();
            let rust = rust_running.next();
            if rust.is_some_and(|(n, _)| *n != go_name) {
                diffs.push(format!("running name: go {go_name}"));
            }
            check(
                &mut r,
                rust.map(|(_, b)| b),
                &format!("running({go_name})"),
                &mut diffs,
            );
        }
        let go_pages = r.dump();
        if let Some(sheet) = sheet {
            let rust = sheet.pages.go_dump_string();
            if !dumps_match(go_pages, &rust) {
                diffs.push(format!("page rules: {}", dump_difference(go_pages, &rust)));
            }
        }
        if name.starts_with("fixed/") {
            fixed(&name, root.expect("a document"), data);
            fixed_n += 1;
            continue;
        }
        if !diffs.is_empty() {
            differ += 1;
            if differ <= 5 {
                eprintln!("DIFF {name}\n  {}", diffs.join("\n  "));
            }
        }
    }
    eprintln!("docx lowering: {n} cases, {opened} opened by Go ({fixed_n} fixed), {differ} differ");
    assert_eq!(differ, 0);
}
