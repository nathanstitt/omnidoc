//! Differential test of the interpreter against Go (parity unit 1: the
//! Device op stream). Go `pkg/omnidoc/contentrecord_test.go` runs the Go
//! interpreter on fixture pages and synthetic content streams, with
//! resources that give fonts, forms and ExtGState values only, and records
//! the Device calls:
//!
//!     OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/omnidoc -run TestRecordContentOps
//!     OMNIDOC_RECORD_DIR=/abs/dir cargo test -p omnidoc-content --test interp -- --nocapture
//!
//! With no `OMNIDOC_RECORD_DIR` the test does nothing.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use omnidoc_content::{
    ExtGStateParams, Form, GlyphSource, Interpreter, Options, Resources, TintTransform,
};
use omnidoc_pdf::{number, Dict, Document, Object};
use omnidoc_render::{Matrix, Pixmap, Rgba8, Shader};

/// PARITY-CONTRACT.md: a coordinate of the op stream can differ by 1e-6
/// device pixels.
const TOLERANCE: f64 = 1e-6;

/// The resources of the Go recorder (`portRes`): fonts, forms, ExtGState.
struct PortRes {
    doc: Arc<Document>,
    dict: Arc<Dict>,
}

impl PortRes {
    fn sub(&self, category: &str, name: &str) -> Option<Object> {
        let d = self.doc.get_dict(self.dict.get(category))?;
        d.get(name).cloned()
    }

    fn numbers<const N: usize>(&self, o: Option<&Object>) -> Option<[f64; N]> {
        let arr = self.doc.get_array(o).filter(|a| a.len() == N)?;
        let mut out = [0.0; N];
        for (slot, e) in out.iter_mut().zip(arr.iter()) {
            *slot = number(&self.doc.resolve(e))?;
        }
        Some(out)
    }
}

impl Resources for PortRes {
    fn font(&self, name: &str) -> Option<Arc<dyn GlyphSource>> {
        let d = self.doc.get_dict(self.sub("Font", name).as_ref())?;
        omnidoc_font::new(&self.doc, &d, None, None).ok()
    }

    fn image(&self, _: &str, _: Rgba8) -> Option<Arc<Pixmap>> {
        None
    }

    fn inline_image(&self, _: &Dict, _: &[u8], _: Rgba8) -> Option<Arc<Pixmap>> {
        None
    }

    fn form(&self, name: &str) -> Option<Form> {
        let s = self.doc.get_stream(self.sub("XObject", name).as_ref())?;
        if self
            .doc
            .get_name(s.dict.get("Subtype"))
            .is_none_or(|n| n != "Form")
        {
            return None;
        }
        let (data, _) = self.doc.decoded_stream(&s).ok()?;
        let matrix = self
            .numbers::<6>(s.dict.get("Matrix"))
            .map_or(Matrix::IDENTITY, |v| Matrix {
                a: v[0],
                b: v[1],
                c: v[2],
                d: v[3],
                e: v[4],
                f: v[5],
            });
        // A form with no resources uses those of its parent.
        let dict = self
            .doc
            .get_dict(s.dict.get("Resources"))
            .unwrap_or_else(|| self.dict.clone());
        Some(Form {
            content: data.into_owned().into(),
            resources: Some(Arc::new(PortRes {
                doc: self.doc.clone(),
                dict,
            })),
            matrix,
            bbox: self.numbers::<4>(s.dict.get("BBox")),
            is_group: s.dict.contains_key("Group"),
        })
    }

    fn shading(&self, _: &str) -> Option<Arc<dyn Shader>> {
        None
    }

    fn pattern(&self, _: &str) -> Option<(Arc<dyn Shader>, Matrix)> {
        None
    }

    fn color_space(&self, _: &str) -> Option<Arc<TintTransform>> {
        None
    }

    fn ext_gstate(&self, name: &str) -> Option<ExtGStateParams> {
        let d = self.doc.get_dict(self.sub("ExtGState", name).as_ref())?;
        let num = |key: &str| self.doc.resolve_opt(d.get(key)).as_ref().and_then(number);
        Some(ExtGStateParams {
            fill_alpha: num("ca"),
            stroke_alpha: num("CA"),
            blend_mode: self.doc.get_name(d.get("BM")).map(|n| n.to_string()),
            ..Default::default()
        })
    }
}

#[test]
fn interp() {
    let Some(dir) = std::env::var_os("OMNIDOC_RECORD_DIR") else {
        eprintln!("interp: skipped (OMNIDOC_RECORD_DIR is not set)");
        return;
    };
    let dir = std::path::Path::new(&dir).join("content");
    let manifest = std::fs::read_to_string(dir.join("manifest.tsv")).expect("manifest.tsv");
    let read = |name: &str, ext: &str| {
        std::fs::read(dir.join(format!("{name}.{ext}")))
            .unwrap_or_else(|e| panic!("{name}.{ext}: {e}"))
    };

    let (mut streams, mut ops, mut differences) = (0, 0, Vec::new());
    for line in manifest.lines().filter(|l| !l.is_empty()) {
        let f: Vec<&str> = line.split('\t').collect();
        let (name, page) = (f[0], f[1].parse::<usize>().unwrap());
        let (w, h): (u32, u32) = (f[2].parse().unwrap(), f[3].parse().unwrap());
        let go_logs: usize = f[5].parse().unwrap();
        let want =
            omnidoc_odr::parse(&read(name, "odr")).unwrap_or_else(|e| panic!("{name}.odr: {e}"));
        let doc = Document::parse(read(name, "pdf")).unwrap_or_else(|e| panic!("{name}.pdf: {e}"));
        let doc = Arc::new(doc);
        let content = read(name, "content");

        let pg = doc.page(page).unwrap();
        let scale = 150.0 / 72.0;
        let base = Matrix {
            a: scale,
            b: 0.0,
            c: 0.0,
            d: -scale,
            e: 0.0,
            f: pg.media_box.height() * scale,
        };
        let res: Arc<dyn Resources> = Arc::new(PortRes {
            doc: doc.clone(),
            dict: pg.resources.clone(),
        });
        let logs = AtomicUsize::new(0);
        let logf = |_: &str| {
            logs.fetch_add(1, Ordering::Relaxed);
        };
        let mut dev = omnidoc_odr::Recorder::new(w, h);
        let opts = Options {
            logf: Some(&logf),
            max_ops: 5_000_000,
            ..Default::default()
        };
        Interpreter::new(&mut dev, Some(res), base, opts).run(&content);

        streams += 1;
        ops += want.ops.len();
        let rust_logs = logs.load(Ordering::Relaxed);
        if let Err(e) = omnidoc_odr::compare(&want.ops, &dev.ops, TOLERANCE) {
            differences.push(format!("{name}: {e}"));
        } else if rust_logs != go_logs {
            differences.push(format!(
                "{name}: go logs {go_logs} messages, rust {rust_logs}"
            ));
        }
    }
    eprintln!(
        "interp: {streams} content streams, {ops} ops compared, {} differences",
        differences.len()
    );
    for d in differences.iter().take(40) {
        eprintln!("  {d:.500}");
    }
    assert!(
        differences.is_empty(),
        "{} content streams differ from Go",
        differences.len()
    );
}
