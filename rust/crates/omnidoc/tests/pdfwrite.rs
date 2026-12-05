//! The PDF writer against Go: `TestRecordPDFWrite`
//! (`pkg/omnidoc/portpdf_test.go`) writes HTML, Office, text, image and SVG
//! documents with three option sets, and records the PDF and the log
//! lines. Rust writes each run on three threads.
//!
//! The comparison parses the two files and walks them from the pages: the
//! media boxes, the operators of each content stream, and each resource
//! that an operator uses (fonts, images, forms with their own content,
//! shadings, graphics states), wherever the object is in the file. Object
//! numbers and resource names are not compared. Numbers agree to 0.002.
//! Font programs and ToUnicode maps are compared byte for byte. Images are
//! compared by their pixels (limit: 1 % of the pixels differ by more than
//! 4; luma for a document with JPEG data, as in `PARITY-CONTRACT.md`). The
//! log lines are compared as a set, because the pages paint in parallel.
//!
//! Go defects not copied (named rules):
//!
//! - `pdf-image-straight`: Go writes premultiplied colours under an image
//!   soft mask; Rust writes straight colours. The Rust image is
//!   premultiplied for the comparison.
//! - `pdf-shading-flip`: Go draws a sampled shading upside down. The Go
//!   image is flipped, and its placement with it.
//! - `pdf-text-alpha`: Go paints translucent text opaque; Rust sets the
//!   alpha in a graphics state around the text.
//! - `pdf-group-alpha-shading`: in a group, Go puts the alpha mask of a
//!   gradient where the graphics state cannot find it, and the gradient
//!   paints opaque.
//! - `pdf-mask-alpha`: Go reads the luminosity of an alpha mask.
//! - `pdf-balance`: Go writes a `Q` with no `q`, and leaves a `q` open.
//! - `pdf-blank-page`: Go leaves out a page with no content (an empty
//!   buffer is a failed page for Go), and a blank document is a PDF with no
//!   pages. The blank Rust pages are not compared.
//! - `pdf-form-fonts`: Go gives a form no `/Font`, so text in a group has
//!   no font. The Go font is looked up in the page.
//! - The open errors of a malformed document have the text of the Rust XML
//!   reader after the same context (the rule of `common/mod.rs`).
//! - `pdf-band-clip`: when a layout page is cut into bands, Go paints each
//!   item of the page on each band, and the items next to a cut show again
//!   in the margins. Rust clips each band to its content area and paints
//!   the items that touch it. Such a page (its content starts with the
//!   clip `0 y w h re W n`) is compared by its pixels inside that area,
//!   both files rendered by the Rust PDF renderer at 72 DPI, and by its
//!   fonts.

use std::collections::{BTreeMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use omnidoc::{Document, Format, OpenOptions, PdfOptions};
use omnidoc_pdf::{ContentItem, ContentScanner, Dict, Document as Pdf, Object, Stream};

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn u32(&mut self) -> u32 {
        let (n, tail) = self.0.split_at(4);
        self.0 = tail;
        u32::from_le_bytes(n.try_into().unwrap())
    }
    fn bytes(&mut self) -> &'a [u8] {
        let n = self.u32() as usize;
        let (head, tail) = self.0.split_at(n);
        self.0 = tail;
        head
    }
    fn text(&mut self) -> String {
        String::from_utf8(self.bytes().to_vec()).unwrap()
    }
}

struct Run<'a> {
    name: String,
    format: String,
    path: String,
    sheets: Vec<String>,
    data: &'a [u8],
    variant: usize,
    pdf: &'a [u8],
    log: String,
}

fn variant(v: usize) -> PdfOptions {
    let mut o = PdfOptions {
        workers: 3,
        ..PdfOptions::default()
    };
    match v {
        1 => {
            o.page_width_pt = 300.0;
            o.page_height_pt = 200.0;
            o.margin_pt = 20.0;
            o.title = r#"T & "x" (y) \ é"#.into();
        }
        2 => {
            o.page_height_pt = 100.0;
            o.margin_pt = -1.0;
        }
        _ => {}
    }
    o
}

fn root() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")
}

/// Opens the document of a run, as Go does.
fn open(r: &Run) -> Result<Document, String> {
    let format = Format::parse(&r.format).unwrap();
    let mut data = r.data.to_vec();
    let mut opts = OpenOptions::new()
        .bundled_fonts()
        .logf(Arc::new(|_: &str| {}))
        .sheets(r.sheets.iter().cloned());
    let mut base = None;
    if !r.path.is_empty() {
        let p = root().join(&r.path);
        data = std::fs::read(&p).unwrap();
        base = Some(p.parent().unwrap().to_path_buf());
    }
    if let Some(d) = r.name.strip_prefix("dir/") {
        base = Some(
            root()
                .join("testdata")
                .join(d)
                .parent()
                .unwrap()
                .to_path_buf(),
        );
    }
    if let Some(base) = base {
        opts = opts.resource_loader(Arc::new(omnidoc_resource::DirLoader { base }));
    }
    Document::open_bytes_as(format, data, opts).map_err(|e| format!("open: {e}\n"))
}

/// The PDF and the log lines of a run.
fn write(doc: &Result<Document, String>, v: usize, all_items: bool) -> (Vec<u8>, String) {
    let doc = match doc {
        Ok(d) => d,
        Err(e) => return (Vec::new(), e.clone()),
    };
    let logs = Arc::new(Mutex::new(String::new()));
    let mut o = variant(v);
    let l = logs.clone();
    o.logf = Some(Arc::new(move |m: &str| {
        l.lock()
            .unwrap()
            .push_str(&format!("log {}\n", omnidoc_gostd::quote(m)));
    }));
    let mut out = Vec::new();
    let res = if all_items {
        omnidoc::differential::write_pdf_all_items(doc, &mut out, &o)
    } else {
        doc.write_pdf(&mut out, &o)
    };
    let mut log = logs.lock().unwrap().clone();
    if let Err(e) = res {
        log.push_str(&format!("error {}\n", omnidoc_gostd::quote(&e.to_string())));
    }
    (out, log)
}

/// The input has JPEG data.
fn has_jpeg(r: &Run) -> bool {
    let data = if r.path.is_empty() {
        r.data.to_vec()
    } else {
        std::fs::read(root().join(&r.path)).unwrap_or_default()
    };
    [&b".jpg"[..], b".jpeg", b"image/jpeg", b"\xFF\xD8\xFF"]
        .iter()
        .any(|k| data.windows(k.len()).any(|w| w == *k))
        || r.name.starts_with("dir/")
}

/// One operator and its operands.
#[derive(Debug)]
struct Op {
    args: Vec<Object>,
    op: String,
}

fn ops(data: &[u8]) -> Vec<Op> {
    let mut sc = ContentScanner::new(data);
    let mut out = Vec::new();
    let mut args = Vec::new();
    while let Ok(Some(it)) = sc.next() {
        match it {
            ContentItem::Operand(o) => args.push(o),
            ContentItem::Operator(op) => out.push(Op {
                args: std::mem::take(&mut args),
                op,
            }),
        }
    }
    out
}

fn num(o: &Object) -> Option<f64> {
    omnidoc_pdf::number(o)
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 0.002 + 1e-9 * a.abs()
}

/// More than 1 % of the pixels differ by more than 4 in a channel.
fn far(a: &[u8], b: &[u8]) -> Option<String> {
    let n = a.len() / 4;
    let bad = a
        .chunks_exact(4)
        .zip(b.chunks_exact(4))
        .filter(|(p, q)| p.iter().zip(q.iter()).any(|(x, y)| x.abs_diff(*y) > 4))
        .count();
    (bad * 100 > n.max(1)).then(|| format!("{bad} of {n} pixels differ by more than 4"))
}

fn luma_mean(a: &[u8], b: &[u8]) -> f64 {
    let luma =
        |p: &[u8]| 0.299 * f64::from(p[0]) + 0.587 * f64::from(p[1]) + 0.114 * f64::from(p[2]);
    let sum: f64 = a
        .chunks_exact(4)
        .zip(b.chunks_exact(4))
        .map(|(x, y)| (luma(x) - luma(y)).abs() + f64::from(x[3].abs_diff(y[3])))
        .sum();
    sum / (a.len() / 4).max(1) as f64
}

fn premultiplied(p: &[u8]) -> Vec<u8> {
    p.chunks_exact(4)
        .flat_map(|q| {
            let m = |c: u8| ((u32::from(c) * u32::from(q[3]) + 127) / 255) as u8;
            [m(q[0]), m(q[1]), m(q[2]), q[3]]
        })
        .collect()
}

/// The comparison of a Go file (`a`) and a Rust file (`b`).
struct Cmp<'a> {
    a: &'a Pdf,
    b: &'a Pdf,
    jpeg: bool,
    rules: Vec<&'static str>,
    /// The pairs of objects that are equal.
    seen: HashSet<(i64, i64)>,
    /// The bands (rule pdf-band-clip): the page and the rows of the
    /// content area.
    bands: Vec<(usize, f64, f64)>,
    /// The content area of each page of the normal Rust file; `None` for a
    /// page that is not a band.
    cut: Vec<Option<(f64, f64)>>,
    /// The fonts of the Go page, for a form that has none
    /// (pdf-form-fonts).
    page_fonts: Option<Object>,
}

fn ref_num(o: &Object) -> Option<i64> {
    match o {
        Object::Reference(r) => Some(r.number),
        _ => None,
    }
}

fn is_op(o: Option<&Op>, name: &str) -> bool {
    o.is_some_and(|o| o.op == name)
}

impl Cmp<'_> {
    fn rule(&mut self, r: &'static str) {
        if !self.rules.contains(&r) {
            self.rules.push(r);
        }
    }

    fn decoded(doc: &Pdf, s: &Stream) -> Vec<u8> {
        doc.decoded_stream(s)
            .map(|(d, _)| d.into_owned())
            .unwrap_or_default()
    }

    /// Two values, the references followed.
    fn same(&mut self, x: &Object, y: &Object, at: &str) -> Result<(), String> {
        if let (Some(p), Some(q)) = (ref_num(x), ref_num(y)) {
            if self.seen.contains(&(p, q)) {
                return Ok(());
            }
            self.same(&self.a.resolve(x), &self.b.resolve(y), at)?;
            self.seen.insert((p, q));
            return Ok(());
        }
        let (x, y) = (self.a.resolve(x), self.b.resolve(y));
        match (&x, &y) {
            (Object::Dict(p), Object::Dict(q)) => self.same_dict(p, q, at),
            (Object::Stream(p), Object::Stream(q)) => {
                self.same_dict(&p.dict, &q.dict, at)?;
                if Self::decoded(self.a, p) != Self::decoded(self.b, q) {
                    return Err(format!("{at}: stream data differs"));
                }
                Ok(())
            }
            (Object::Array(p), Object::Array(q)) => {
                if p.len() != q.len() {
                    return Err(format!("{at}: array of {} != {}", p.len(), q.len()));
                }
                for (i, (u, v)) in p.iter().zip(q.iter()).enumerate() {
                    self.same(u, v, &format!("{at}[{i}]"))?;
                }
                Ok(())
            }
            _ => match (num(&x), num(&y)) {
                (Some(u), Some(v)) if close(u, v) => Ok(()),
                (None, None) if x == y => Ok(()),
                _ => Err(format!("{at}: want {x:?}, got {y:?}")),
            },
        }
    }

    fn same_dict(&mut self, p: &Dict, q: &Dict, at: &str) -> Result<(), String> {
        let skip = |k: &[u8]| matches!(k, b"Length" | b"Filter" | b"Parent");
        let keys = |d: &Dict| -> Vec<Vec<u8>> {
            d.iter()
                .map(|(k, _)| k.as_bytes().to_vec())
                .filter(|k| !skip(k))
                .collect()
        };
        if keys(p) != keys(q) {
            return Err(format!(
                "{at}: keys {:?} != {:?}",
                keys(p)
                    .iter()
                    .map(|k| String::from_utf8_lossy(k).into_owned())
                    .collect::<Vec<_>>(),
                keys(q)
                    .iter()
                    .map(|k| String::from_utf8_lossy(k).into_owned())
                    .collect::<Vec<_>>()
            ));
        }
        for (k, v) in p.iter() {
            if skip(k.as_bytes()) {
                continue;
            }
            self.same(v, q.get_name(k).unwrap(), &format!("{at}/{k}"))?;
        }
        Ok(())
    }

    fn resource(doc: &Pdf, res: &Dict, cat: &str, name: &Object) -> Option<Object> {
        let Object::Name(n) = name else { return None };
        let d = doc.get_dict(res.get(cat))?;
        d.get_name(n).cloned()
    }

    /// The pixels of an image XObject, RGBA.
    fn pixels(doc: &Pdf, s: &Stream) -> (i64, i64, Vec<u8>) {
        let w = doc.get_int(s.dict.get("Width")).unwrap_or(0);
        let h = doc.get_int(s.dict.get("Height")).unwrap_or(0);
        let rgb = Self::decoded(doc, s);
        let alpha = doc
            .get_stream(s.dict.get("SMask"))
            .map(|m| Self::decoded(doc, &m));
        let n = (w * h).max(0) as usize;
        let mut px = Vec::with_capacity(n * 4);
        for i in 0..n {
            let c = |k: usize| rgb.get(i * 3 + k).copied().unwrap_or(0);
            let a = alpha
                .as_ref()
                .map_or(255, |a| a.get(i).copied().unwrap_or(0));
            px.extend_from_slice(&[c(0), c(1), c(2), a]);
        }
        (w, h, px)
    }

    fn same_image(&mut self, x: &Stream, y: &Stream, flip: bool, at: &str) -> Result<(), String> {
        let (w, h, mut p) = Self::pixels(self.a, x);
        let (w2, h2, q) = Self::pixels(self.b, y);
        if (w, h) != (w2, h2) {
            return Err(format!("{at}: image {w}x{h} != {w2}x{h2}"));
        }
        if flip {
            let row = w as usize * 4;
            p = p
                .chunks_exact(row.max(1))
                .rev()
                .flatten()
                .copied()
                .collect();
        }
        if far(&p, &q).is_none() {
            return Ok(());
        }
        if far(&p, &premultiplied(&q)).is_none() {
            self.rule("pdf-image-straight");
            return Ok(());
        }
        if self.jpeg && luma_mean(&p, &q) <= 3.0 {
            return Ok(());
        }
        Err(format!("{at}: image pixels: {}", far(&p, &q).unwrap()))
    }

    /// An XObject: an image, or a form and its content.
    fn same_xobject(
        &mut self,
        x: &Object,
        y: &Object,
        flip: bool,
        depth: usize,
        at: &str,
    ) -> Result<(), String> {
        let key = (ref_num(x), ref_num(y));
        if let (Some(p), Some(q)) = key {
            if !flip && self.seen.contains(&(p, q)) {
                return Ok(());
            }
        }
        let (Some(s), Some(t)) = (self.a.get_stream(Some(x)), self.b.get_stream(Some(y))) else {
            return Err(format!("{at}: XObject is missing"));
        };
        let sub = |s: &Stream| s.dict.get("Subtype").cloned();
        if sub(&s) != sub(&t) {
            return Err(format!("{at}: XObject {:?} != {:?}", sub(&s), sub(&t)));
        }
        if sub(&s) == Some(Object::Name("Image".into())) {
            self.same_image(&s, &t, flip, at)?;
        } else {
            for k in ["BBox", "Group"] {
                self.same(
                    s.dict.get(k).unwrap_or(&Object::Null),
                    t.dict.get(k).unwrap_or(&Object::Null),
                    &format!("{at}/{k}"),
                )?;
            }
            let ra = self.a.get_dict(s.dict.get("Resources")).unwrap_or_default();
            let rb = self.b.get_dict(t.dict.get("Resources")).unwrap_or_default();
            let (ca, cb) = (Self::decoded(self.a, &s), Self::decoded(self.b, &t));
            self.same_content(&ca, &ra, &cb, &rb, depth + 1, at)?;
        }
        if let (Some(p), Some(q)) = key {
            if !flip {
                self.seen.insert((p, q));
            }
        }
        Ok(())
    }

    /// Two graphics states.
    fn same_gs(&mut self, x: &Object, y: &Object, depth: usize, at: &str) -> Result<(), String> {
        let (Some(p), Some(q)) = (self.a.get_dict(Some(x)), self.b.get_dict(Some(y))) else {
            return Err(format!("{at}: ExtGState is missing"));
        };
        for k in ["ca", "CA", "BM"] {
            match (p.get(k), q.get(k)) {
                (None, None) => {}
                (Some(u), Some(v)) => self.same(u, v, &format!("{at}/{k}"))?,
                _ => return Err(format!("{at}/{k}: present on one side")),
            }
        }
        match (
            self.a.get_dict(p.get("SMask")),
            self.b.get_dict(q.get("SMask")),
        ) {
            (None, None) => Ok(()),
            (Some(m), Some(n)) => {
                let s = |d: &Dict| d.get("S").cloned();
                if s(&m) != s(&n) {
                    let cs = self
                        .b
                        .get_stream(n.get("G"))
                        .and_then(|g| self.b.get_dict(g.dict.get("Group")))
                        .and_then(|g| g.get("CS").cloned());
                    if s(&m) == Some(Object::Name("Luminosity".into()))
                        && s(&n) == Some(Object::Name("Alpha".into()))
                        && cs == Some(Object::Name("DeviceRGB".into()))
                    {
                        self.rule("pdf-mask-alpha");
                    } else {
                        return Err(format!("{at}/SMask/S: {:?} != {:?}", s(&m), s(&n)));
                    }
                }
                self.same(
                    m.get("BC").unwrap_or(&Object::Null),
                    n.get("BC").unwrap_or(&Object::Null),
                    &format!("{at}/SMask/BC"),
                )?;
                self.same_xobject(
                    m.get("G").unwrap_or(&Object::Null),
                    n.get("G").unwrap_or(&Object::Null),
                    false,
                    depth,
                    &format!("{at}/SMask/G"),
                )
            }
            (None, Some(n)) if depth > 0 => {
                // The alpha shading of a gradient: one `sh`.
                let g = self.b.get_stream(n.get("G"));
                let c = g.map(|g| Self::decoded(self.b, &g)).unwrap_or_default();
                if ops(&c).iter().map(|o| o.op.as_str()).collect::<Vec<_>>() == ["cm", "sh"] {
                    self.rule("pdf-group-alpha-shading");
                    Ok(())
                } else {
                    Err(format!("{at}/SMask: only in Rust"))
                }
            }
            _ => Err(format!("{at}/SMask: present on one side")),
        }
    }

    /// The operands of two operators with the same name.
    fn same_op(
        &mut self,
        x: &Op,
        y: &Op,
        ra: &Dict,
        rb: &Dict,
        depth: usize,
        at: &str,
    ) -> Result<(), String> {
        if x.args.len() != y.args.len() {
            return Err(format!(
                "{at}: {} operands != {}",
                x.args.len(),
                y.args.len()
            ));
        }
        let res = |cat: &str, s: &Self| {
            (
                Self::resource(s.a, ra, cat, &x.args[0]),
                Self::resource(s.b, rb, cat, &y.args[0]),
            )
        };
        match x.op.as_str() {
            "Do" => {
                let (Some(u), Some(v)) = res("XObject", self) else {
                    return Err(format!("{at}: XObject is missing"));
                };
                self.same_xobject(&u, &v, false, depth, at)
            }
            "Tf" | "gs" | "sh" => {
                let cat = match x.op.as_str() {
                    "Tf" => "Font",
                    "gs" => "ExtGState",
                    _ => "Shading",
                };
                let (mut u, v) = res(cat, self);
                if u.is_none() && x.op == "Tf" && depth > 0 {
                    if let Some(fonts) = self.page_fonts.clone() {
                        u = Self::resource(
                            self.a,
                            &{
                                let mut d = Dict::new();
                                d.insert("Font".into(), fonts);
                                d
                            },
                            "Font",
                            &x.args[0],
                        );
                        if u.is_some() {
                            self.rule("pdf-form-fonts");
                        }
                    }
                }
                let (Some(u), Some(v)) = (u, v) else {
                    return Err(format!("{at}: {cat} is missing"));
                };
                if x.op == "gs" {
                    self.same_gs(&u, &v, depth, at)
                } else {
                    for (i, (p, q)) in x.args.iter().zip(&y.args).enumerate().skip(1) {
                        self.same(p, q, &format!("{at} operand {i}"))?;
                    }
                    self.same(&u, &v, at)
                }
            }
            _ => {
                for (i, (p, q)) in x.args.iter().zip(&y.args).enumerate() {
                    self.same(p, q, &format!("{at} operand {i}"))?;
                }
                Ok(())
            }
        }
    }

    /// Two content streams, with their resources.
    fn same_content(
        &mut self,
        a: &[u8],
        ra: &Dict,
        b: &[u8],
        rb: &Dict,
        depth: usize,
        at: &str,
    ) -> Result<(), String> {
        let (ga, gb) = (ops(a), ops(b));
        let (mut i, mut j) = (0, 0);
        let mut depth_a: i64 = 0;
        // The `Q` after an `ET` of text that Rust put in a graphics state.
        let mut text_q = 0;
        loop {
            let (x, y) = (ga.get(i), gb.get(j));
            let pos = format!("{at} op {i}/{j}");
            if x.is_none() && y.is_none() {
                return Ok(());
            }
            if let (Some(x), Some(y)) = (x, y) {
                if x.op == y.op {
                    let r = self.same_op(x, y, ra, rb, depth, &pos);
                    match r {
                        Ok(()) => {}
                        Err(e) => {
                            if !self.flipped_image(&ga, &gb, i, j, ra, rb, depth, &pos) {
                                return Err(e);
                            }
                            self.rule("pdf-shading-flip");
                            i += 2;
                            j += 2;
                            continue;
                        }
                    }
                    match x.op.as_str() {
                        "q" => depth_a += 1,
                        "Q" => depth_a -= 1,
                        _ => {}
                    }
                    i += 1;
                    j += 1;
                    if x.op == "ET" && text_q > 0 {
                        if !is_op(gb.get(j), "Q") {
                            return Err(format!("{pos}: no Q after the text"));
                        }
                        text_q -= 1;
                        j += 1;
                    }
                    continue;
                }
            }
            // pdf-text-alpha: `q /GSn gs` before the colour of the text.
            if is_op(y, "q")
                && is_op(gb.get(j + 1), "gs")
                && is_op(gb.get(j + 2), "rg")
                && is_op(x, "rg")
                && is_op(ga.get(i + 1), "BT")
                && is_op(gb.get(j + 3), "BT")
            {
                self.rule("pdf-text-alpha");
                text_q += 1;
                j += 2;
                continue;
            }
            // pdf-balance: a `Q` with no `q` in Go; the `Q`s that close the
            // `q`s that Go leaves open.
            if is_op(x, "Q") && depth_a <= 0 {
                self.rule("pdf-balance");
                i += 1;
                continue;
            }
            if x.is_none()
                && gb[j..].iter().all(|o| o.op == "Q")
                && gb.len() - j <= depth_a.max(0) as usize
            {
                self.rule("pdf-balance");
                return Ok(());
            }
            return Err(format!(
                "{pos}: want {:?}, got {:?}",
                x.map(|o| (&o.op, &o.args)),
                y.map(|o| (&o.op, &o.args))
            ));
        }
    }

    /// pdf-shading-flip: Go `w 0 0 h x y cm /Im Do`, Rust
    /// `w 0 0 -h x y+h cm /Im Do`, and the Rust image is the Go image
    /// upside down.
    #[allow(clippy::too_many_arguments)]
    fn flipped_image(
        &mut self,
        ga: &[Op],
        gb: &[Op],
        i: usize,
        j: usize,
        ra: &Dict,
        rb: &Dict,
        depth: usize,
        at: &str,
    ) -> bool {
        let (Some(x), Some(y)) = (ga.get(i), gb.get(j)) else {
            return false;
        };
        if x.op != "cm" || !is_op(ga.get(i + 1), "Do") || !is_op(gb.get(j + 1), "Do") {
            return false;
        }
        let n = |o: &Op| {
            o.args
                .iter()
                .map(|a| num(a).unwrap_or(f64::NAN))
                .collect::<Vec<_>>()
        };
        let (p, q) = (n(x), n(y));
        if p.len() != 6 || q.len() != 6 {
            return false;
        }
        let want = [p[0], p[1], p[2], -p[3], p[4], p[5] + p[3]];
        if !want.iter().zip(&q).all(|(u, v)| close(*u, *v)) {
            return false;
        }
        let (Some(u), Some(v)) = (
            Self::resource(self.a, ra, "XObject", &ga[i + 1].args[0]),
            Self::resource(self.b, rb, "XObject", &gb[j + 1].args[0]),
        ) else {
            return false;
        };
        // Go samples some shadings upright and places them upside down
        // (the same pixels), and others upside down and places them so.
        let r = self
            .same_xobject(&u, &v, false, depth, at)
            .or_else(|_| self.same_xobject(&u, &v, true, depth, at));
        r.is_ok()
    }

    fn compare(&mut self) -> Result<(), String> {
        let title = |d: &Pdf| {
            let info = d.trailer().and_then(|t| d.get_dict(t.get("Info")));
            info.and_then(|i| i.get("Title").cloned())
        };
        if title(self.a) != title(self.b) {
            return Err(format!("title {:?} != {:?}", title(self.a), title(self.b)));
        }
        let pa = self.a.pages();
        // pdf-blank-page: Go leaves out the pages with no content.
        let mut pb = Vec::new();
        for (k, q) in self.b.pages().iter().enumerate() {
            let c = q.content_bytes(self.b).map_err(|e| e.to_string())?;
            if pa.len() < self.b.pages().len() && blank(&c) {
                self.rule("pdf-blank-page");
                continue;
            }
            pb.push((k, q));
        }
        if pa.len() != pb.len() {
            return Err(format!("{} pages != {}", pa.len(), pb.len()));
        }
        for (k, (p, (kb, q))) in pa.iter().zip(pb).enumerate() {
            self.page_fonts = p.resources.get("Font").cloned();
            let (m, n) = (&p.media_box, &q.media_box);
            if ![
                (m.llx, n.llx),
                (m.lly, n.lly),
                (m.urx, n.urx),
                (m.ury, n.ury),
            ]
            .iter()
            .all(|(u, v)| close(*u, *v))
            {
                return Err(format!("page {k}: media box {m:?} != {n:?}"));
            }
            let ca = p.content_bytes(self.a).map_err(|e| e.to_string())?;
            let cb = q.content_bytes(self.b).map_err(|e| e.to_string())?;
            if let Some(&Some((y, h))) = self.cut.get(kb) {
                self.rule("pdf-band-clip");
                self.bands.push((kb, y, h));
            }
            self.same_content(
                &ca,
                &p.resources,
                &cb,
                &q.resources,
                0,
                &format!("page {k}"),
            )?;
        }
        Ok(())
    }
}

/// A band of a cut page (rule pdf-band-clip): the content starts with the
/// page flip and `q 0 y w h re W n`, and ends with its `Q`. Gives the
/// content without the clip, and the rows of the content area.
fn strip_band(content: &[u8]) -> Option<(Vec<u8>, f64, f64)> {
    let o = ops(content);
    let names: Vec<&str> = o.iter().take(5).map(|o| o.op.as_str()).collect();
    if names != ["cm", "q", "re", "W", "n"] {
        return None;
    }
    let (y, h) = (num(&o[2].args[1])?, num(&o[2].args[3])?);
    let flip = content.iter().position(|&c| c == b'\n')? + 1;
    let body = content.windows(4).position(|w| w == b"W n\n")? + 4;
    let tail = content.strip_suffix(b"Q\n")?;
    let mut out = content[..flip].to_vec();
    out.extend_from_slice(&tail[body..]);
    Some((out, y, h))
}

/// A page with no content: the flip only, or an empty band.
fn blank(content: &[u8]) -> bool {
    let c = strip_band(content).map_or_else(|| content.to_vec(), |(c, _, _)| c);
    ops(&c).len() == 1
}

/// Page `k` of a PDF, rendered at 72 DPI.
fn render(pdf: &[u8], k: usize) -> Result<omnidoc_render::Pixmap, String> {
    let doc = Document::open_bytes_as(
        Format::Pdf,
        pdf.to_vec(),
        OpenOptions::new().bundled_fonts(),
    )
    .map_err(|e| e.to_string())?;
    doc.rasterize_page(
        k,
        &omnidoc::RasterOptions {
            dpi: 72.0,
            bundled_fonts: true,
            ..omnidoc::RasterOptions::default()
        },
    )
    .map_err(|e| e.to_string())
}

/// Rule pdf-band-clip: inside its content area, a band that is clipped
/// and paints only the items that touch it has the pixels of the band that
/// paints each item with no clip (both Rust, rendered by the Rust PDF
/// renderer at 72 DPI). The rows at the edges of the area are not compared
/// (the antialiasing of the clip).
fn same_band(
    all: &[u8],
    cut: &[u8],
    (k, y, h): (usize, f64, f64),
    dump: &str,
) -> Result<(), String> {
    let (p, q) = (render(all, k)?, render(cut, k)?);
    if let Some(d) = std::env::var_os("PDF_DUMP_DIR") {
        let d = std::path::Path::new(&d);
        let _ = write_png(&d.join(format!("{dump}.band{k}.all.png")), &p);
        let _ = write_png(&d.join(format!("{dump}.band{k}.cut.png")), &q);
    }
    if (p.width, p.height) != (q.width, q.height) {
        return Err(format!("band {k}: raster size differs"));
    }
    let row = p.width as usize * 4;
    let y0 = (y.floor() as usize + 1).min(p.height as usize);
    let y1 = ((y + h).ceil() as usize)
        .saturating_sub(1)
        .clamp(y0, p.height as usize);
    let (u, v) = (&p.data[y0 * row..y1 * row], &q.data[y0 * row..y1 * row]);
    if u != v {
        let n = u.chunks(4).zip(v.chunks(4)).filter(|(a, b)| a != b).count();
        return Err(format!(
            "band {k}: {n} pixels differ from the band that paints each item"
        ));
    }
    Ok(())
}

fn write_png(path: &std::path::Path, p: &omnidoc_render::Pixmap) -> std::io::Result<()> {
    let f = std::fs::File::create(path)?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(f), p.width, p.height);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut w = enc.write_header()?;
    w.write_image_data(&p.data)?;
    Ok(())
}

/// The log lines, sorted; one of each when `dedup`. An open error of a
/// malformed document keeps its context only.
fn lines(s: &str, dedup: bool) -> Vec<String> {
    let mut v: Vec<String> = s
        .lines()
        .map(|l| match l.find("XML syntax error") {
            Some(i) if l.starts_with("open: ") => l[..i].to_string(),
            _ => l.to_string(),
        })
        .collect();
    v.sort_unstable();
    if dedup {
        v.dedup();
    }
    v
}

/// The open error of Rust, cut where the Go line has its XML error.
fn same_log(want: &str, got: &str, dedup: bool) -> Result<(), String> {
    let (w, mut g) = (lines(want, dedup), lines(got, dedup));
    if w.len() == g.len() {
        for (a, b) in w.iter().zip(g.iter_mut()) {
            if a.starts_with("open: ") && a != b && b.starts_with(a.as_str()) {
                b.truncate(a.len());
            }
        }
    }
    if w != g {
        return Err(format!("log: want {w:?}, got {g:?}"));
    }
    Ok(())
}

fn compare_run(r: &Run, doc: &Result<Document, String>) -> Result<Vec<&'static str>, String> {
    let (pdf, log) = write(doc, r.variant, false);
    if let Some(d) = std::env::var_os("PDF_DUMP_DIR") {
        let base =
            std::path::Path::new(&d).join(format!("{}.{}", r.name.replace('/', "_"), r.variant));
        let _ = std::fs::write(base.with_extension(format!("{}.go.pdf", r.variant)), r.pdf);
        let _ = std::fs::write(base.with_extension(format!("{}.rs.pdf", r.variant)), &pdf);
    }
    // Go does not write a page cut into many bands (it takes gigabytes);
    // Rust writes it, and the result is not compared.
    if r.log.starts_with("skipped ") {
        return if log.contains("error ") || pdf.is_empty() {
            Err(format!("no PDF for a run that Go skipped: {log}"))
        } else {
            Ok(vec!["not recorded (bands)"])
        };
    }
    if r.pdf.is_empty() || pdf.is_empty() {
        same_log(&r.log, &log, false)?;
        return if r.pdf.is_empty() == pdf.is_empty() {
            Ok(Vec::new())
        } else {
            Err("a PDF on one side only".into())
        };
    }
    let b = Pdf::parse(pdf.clone()).map_err(|e| format!("Rust PDF: {e}"))?;
    let a = match Pdf::parse(r.pdf.to_vec()) {
        Ok(a) => a,
        // pdf-blank-page: a Go file of no pages, and Rust pages that are
        // all blank.
        Err(e) if e.to_string().contains("no pages") => {
            let blank = b
                .pages()
                .iter()
                .all(|q| q.content_bytes(&b).is_ok_and(|c| blank(&c)));
            same_log(&r.log, &log, false)?;
            return if blank {
                Ok(vec!["pdf-blank-page"])
            } else {
                Err("Go has no pages; Rust has content".into())
            };
        }
        Err(e) => return Err(format!("Go PDF: {e}")),
    };
    // pdf-band-clip: Go is compared with the Rust file whose bands paint
    // each item, and that file with the normal one by pixels.
    let all = if variant(r.variant).page_height_pt > 0.0 {
        write(doc, r.variant, true).0
    } else {
        pdf.clone()
    };
    if let Some(d) = std::env::var_os("PDF_DUMP_DIR") {
        let f = format!("{}.{}.all.pdf", r.name.replace('/', "_"), r.variant);
        let _ = std::fs::write(std::path::Path::new(&d).join(f), &all);
    }
    let b_all = Pdf::parse(all.clone()).map_err(|e| format!("Rust PDF (all items): {e}"))?;
    if b_all.pages().len() != b.pages().len() {
        return Err("the file whose bands paint each item has other pages".into());
    }
    let mut cut = Vec::new();
    for q in b.pages() {
        let c = q.content_bytes(&b).map_err(|e| e.to_string())?;
        cut.push(strip_band(&c).map(|(_, y, h)| (y, h)));
    }
    let mut c = Cmp {
        a: &a,
        b: &b_all,
        cut,
        jpeg: has_jpeg(r),
        rules: Vec::new(),
        seen: HashSet::new(),
        bands: Vec::new(),
        page_fonts: None,
    };
    c.compare()?;
    // pdf-band-clip: Go logs a note again for each band.
    same_log(&r.log, &log, !c.bands.is_empty())?;
    let dump = format!("{}.{}", r.name.replace('/', "_"), r.variant);
    for &band in &c.bands {
        same_band(&all, &pdf, band, &dump)?;
    }
    Ok(c.rules)
}

/// The rules that a run used, or its difference.
type RunResult = Result<Vec<&'static str>, String>;

#[test]
fn pdf_writer_matches_go() {
    let Some(dir) = std::env::var_os("OMNIDOC_RECORD_DIR") else {
        eprintln!("OMNIDOC_RECORD_DIR is not set; skipped");
        return;
    };
    let Ok(bin) = std::fs::read(std::path::Path::new(&dir).join("pdfwrite.bin")) else {
        eprintln!("no pdfwrite.bin; skipped");
        return;
    };
    let mut r = Reader(&bin);
    let n = r.u32();
    let runs: Vec<Run> = (0..n)
        .map(|_| {
            let name = r.text();
            let format = r.text();
            let path = r.text();
            let sheets = r.text();
            let count = r.u32() as usize;
            let sheets = if count == 0 {
                Vec::new()
            } else {
                sheets.split('\0').map(String::from).collect()
            };
            Run {
                name,
                format,
                path,
                sheets,
                data: r.bytes(),
                variant: r.u32() as usize,
                pdf: r.bytes(),
                log: r.text(),
            }
        })
        .collect();
    // PDF_ONLY: only the documents whose name has the text.
    let only = std::env::var("PDF_ONLY").unwrap_or_default();
    // PDF_SKIP: a comma-separated list; the documents whose name has one
    // of the texts are not run (for a fast run).
    let skip = std::env::var("PDF_SKIP").unwrap_or_default();
    let skip: Vec<&str> = skip.split(',').filter(|s| !s.is_empty()).collect();
    let runs: Vec<Run> = runs
        .into_iter()
        .filter(|r| r.name.contains(&only) && !skip.iter().any(|s| r.name.contains(s)))
        .collect();
    // The runs of one document are together; a task is one document.
    let mut tasks: Vec<std::ops::Range<usize>> = Vec::new();
    for (i, run) in runs.iter().enumerate() {
        match tasks.last_mut() {
            Some(t) if runs[t.start].name == run.name => t.end = i + 1,
            _ => tasks.push(i..i + 1),
        }
    }
    let next = AtomicUsize::new(0);
    let results: Mutex<Vec<(usize, RunResult)>> = Mutex::new(Vec::new());
    let workers = std::thread::available_parallelism()
        .map_or(1, |n| n.get())
        .min(6);
    std::thread::scope(|s| {
        for _ in 0..workers {
            s.spawn(|| loop {
                let t = next.fetch_add(1, Ordering::Relaxed);
                let Some(task) = tasks.get(t) else { break };
                let doc = open(&runs[task.start]);
                for i in task.clone() {
                    let res = compare_run(&runs[i], &doc);
                    results.lock().unwrap().push((i, res));
                }
            });
        }
    });
    let mut results = results.into_inner().unwrap();
    results.sort_by_key(|(i, _)| *i);
    let mut by_rule: BTreeMap<&str, usize> = BTreeMap::new();
    let mut differ = Vec::new();
    for (i, res) in &results {
        match res {
            Ok(rules) => {
                for r in rules {
                    *by_rule.entry(r).or_default() += 1;
                }
            }
            Err(e) => differ.push(format!(
                "{} variant {}: {e}",
                runs[*i].name, runs[*i].variant
            )),
        }
    }
    for d in &differ {
        eprintln!("DIFF {d}");
    }
    eprintln!(
        "pdfwrite.bin: {} runs, {} differ; by rule: {by_rule:?}",
        runs.len(),
        differ.len()
    );
    assert!(differ.is_empty());
}
