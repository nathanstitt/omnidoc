//! Differential test of the cascade and the computed style against Go
//! (parity unit 3). Go `pkg/internal/svg/portstyle_test.go` records the
//! style of each element of the resvg test files and of generated
//! documents (each property with each form of value; the cascade; an
//! inline `<svg>` with the sheets and the ancestors of its host):
//!
//!     OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/internal/svg -run TestRecordStyles
//!     OMNIDOC_RECORD_DIR=/abs/dir cargo test -p omnidoc-svg --test styles -- --nocapture
//!
//! With no `OMNIDOC_RECORD_DIR` the test does nothing.

mod common;

use std::cell::Cell;
use std::fmt::Write;

use omnidoc_css::Stylesheet;
use omnidoc_svg::cascade::{CascadeCtx, HostContext};
use omnidoc_svg::doc::{Document, ElId};
use omnidoc_svg::index::DocIndex;
use omnidoc_svg::style::Style;

use common::{compare, host_element, style_line, Reader};

/// PARITY-CONTRACT.md: a float result can differ in the last bits. Go on
/// arm64 fuses the multiply and the add of `baseline-shift`.
const TOLERANCE: f64 = 1e-12;

fn dump(doc: &Document, ctx: &CascadeCtx<'_>) -> String {
    fn lines(b: &mut String, tag: &str, st: &Style) {
        writeln!(b, "{tag} {}", style_line(st)).unwrap();
        for d in &st.decorations {
            writeln!(b, "D {} {}", d.line.as_str(), style_line(&d.style)).unwrap();
        }
    }
    fn walk(b: &mut String, doc: &Document, id: ElId, parent: &Style, ctx: &CascadeCtx<'_>) {
        let st = parent.apply(id, ctx);
        lines(b, "S", &st);
        lines(b, "R", &st.clone().rebase_decorations().reset_baselines());
        for &kid in &doc.el(id).kids {
            walk(b, doc, kid, &st, ctx);
        }
    }
    let mut b = String::new();
    walk(&mut b, doc, Document::ROOT, &Style::default(), ctx);
    b
}

#[test]
fn styles() {
    let Some(dir) = std::env::var_os("OMNIDOC_RECORD_DIR") else {
        eprintln!("styles: skipped (OMNIDOC_RECORD_DIR is not set)");
        return;
    };
    let data =
        std::fs::read(std::path::Path::new(&dir).join("svg-styles.bin")).expect("svg-styles.bin");
    let corpus =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../testdata/svg/resvg");
    let only = std::env::var("STYLE_DOC").ok();

    let (mut docs, mut elements, mut hosts, mut differences) = (0, 0, 0, Vec::new());
    let mut r = Reader(&data);
    while !r.0.is_empty() {
        let name = r.str();
        let src = if r.u8() == 1 {
            r.bytes().to_vec()
        } else {
            std::fs::read(corpus.join(name)).unwrap_or_else(|e| panic!("{name}: {e}"))
        };
        let host = (r.u8() == 1).then(|| HostContext {
            sheets: r.list().into_iter().map(Stylesheet::parse).collect(),
            ancestors: r.list().into_iter().map(host_element).collect(),
            ..Default::default()
        });
        let go_logs = r.u32() as usize;
        let want = r.str();
        if only.as_deref().is_some_and(|o| o != name) {
            continue;
        }

        let doc = Document::parse(&src, &|_| {}).unwrap_or_else(|e| panic!("{name}: {e}"));
        let idx = DocIndex::build(&doc, &mut |_, _| {});
        let logs = Cell::new(0usize);
        let logf = |_: &str| logs.set(logs.get() + 1);
        let ctx = CascadeCtx {
            doc: &doc,
            idx: Some(&idx),
            host: host.as_ref(),
            logf: &logf,
        };
        let got = dump(&doc, &ctx);
        docs += 1;
        elements += doc.elements.len();
        hosts += usize::from(host.is_some());
        if let Err(e) = compare(want, &got, TOLERANCE) {
            differences.push(format!("{name}: {e}"));
            if only.is_some() {
                eprintln!("{}", String::from_utf8_lossy(&src));
            }
        } else if logs.get() != go_logs {
            differences.push(format!(
                "{name}: go logs {go_logs} messages, rust {}",
                logs.get()
            ));
        }
    }
    eprintln!(
        "styles: {docs} documents ({hosts} with a host), {elements} elements, {} differences",
        differences.len()
    );
    for d in differences.iter().take(40) {
        eprintln!("  {d:.300}");
    }
    assert!(
        differences.is_empty(),
        "{} documents differ from Go",
        differences.len()
    );
    assert!(only.is_some() || docs >= 2000);
}
