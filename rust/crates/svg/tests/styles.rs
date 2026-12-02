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

use std::cell::Cell;
use std::fmt::Write;

use omnidoc_css::Stylesheet;
use omnidoc_render::{FillRule, LineCap, LineJoin, Rgba8};
use omnidoc_svg::cascade::{CascadeCtx, HostContext, HostElement};
use omnidoc_svg::doc::{Document, ElId};
use omnidoc_svg::index::DocIndex;
use omnidoc_svg::style::Style;

/// PARITY-CONTRACT.md: a float result can differ in the last bits. Go on
/// arm64 fuses the multiply and the add of `baseline-shift`.
const TOLERANCE: f64 = 1e-12;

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
    fn list(&mut self) -> Vec<&'a str> {
        (0..self.u32()).map(|_| self.str()).collect()
    }
}

fn esc(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
}

fn rgba(c: Rgba8) -> String {
    format!("{:02x}{:02x}{:02x}{:02x}", c.r, c.g, c.b, c.a)
}

fn rule(r: FillRule) -> u8 {
    match r {
        FillRule::NonZero => 0,
        FillRule::EvenOdd => 1,
    }
}

/// The text form of Go `portStyleLine`.
fn style_line(s: &Style) -> String {
    let mut b = String::new();
    macro_rules! f {
        ($v:expr) => {
            write!(b, "f:{:016x} ", f64::to_bits($v)).unwrap()
        };
    }
    macro_rules! t {
        ($($arg:tt)*) => {
            write!(b, "[{}] ", esc(&format!($($arg)*))).unwrap()
        };
    }
    let bit = |v: bool| u8::from(v);
    t!("{}{}", bit(s.has_fill), rgba(s.fill));
    t!("{}", s.fill_server);
    f!(s.fill_opacity);
    t!("{}", rule(s.fill_rule));
    t!("{}{}", bit(s.has_stroke), rgba(s.stroke));
    t!("{}", s.stroke_server);
    f!(s.stroke_opacity);
    f!(s.stroke_width);
    let cap = match s.cap {
        LineCap::Butt => 0,
        LineCap::Round => 1,
        LineCap::Square => 2,
    };
    let join = match s.join {
        LineJoin::Miter => 0,
        LineJoin::Round => 1,
        LineJoin::Bevel => 2,
    };
    t!("{cap} {join}");
    f!(s.miter_limit);
    t!("{}", s.dashes.len());
    for d in s.dashes.iter() {
        f!(*d);
    }
    f!(s.dash_offset);
    t!("{}", rgba(s.color));
    f!(s.opacity);
    t!("{}{}{}", bit(s.display), bit(s.visible), rule(s.clip_rule));
    t!("{}", s.clip_path_ref);
    t!("{}", s.mask_ref);
    t!("{}", s.filter_ref);
    t!("{}", s.mask_type.as_str());
    t!("{}", s.overflow.as_str());
    t!("{}", s.marker_start_ref);
    t!("{}", s.marker_mid_ref);
    t!("{}", s.marker_end_ref);
    t!("{}", s.font_family);
    f!(s.font_size_pt);
    t!(
        "{}{}{}",
        bit(s.font_bold),
        bit(s.font_italic),
        s.font_weight
    );
    t!("{}", s.text_anchor.as_str());
    t!("{}", s.direction.as_str());
    t!("{}", s.unicode_bidi.as_str());
    f!(s.letter_spacing_pt);
    f!(s.word_spacing_pt);
    t!("{}", s.dominant_baseline.as_str());
    t!("{}", s.alignment_baseline.as_str());
    t!("{}", s.parent_dominant_baseline.as_str());
    t!("{}", s.parent_alignment_baseline.as_str());
    t!("{}", bit(s.set_dominant_baseline));
    f!(s.baseline_shift_pt);
    t!(
        "{}{}{}",
        bit(s.font_stretch_ignored),
        bit(s.font_variant_ignored),
        bit(s.kerning_ignored)
    );
    t!("{}", s.writing_mode.as_str());
    t!("{}", s.text_orientation.as_str());
    t!("{}{}", rgba(s.fill_rgba()), rgba(s.stroke_rgba()));
    t!("{}", s.decorations.len());
    b
}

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

/// Compares two dumps; a float (`f:` and the bits) can differ by the
/// tolerance. The result is the first difference.
fn compare(want: &str, got: &str) -> Result<(), String> {
    if want == got {
        return Ok(());
    }
    let (mut w, mut g) = (want.lines(), got.lines());
    for n in 1.. {
        let (a, b) = match (w.next(), g.next()) {
            (None, None) => break,
            (Some(a), Some(b)) => (a, b),
            (a, b) => return Err(format!("line {n}: go {a:?}, rust {b:?}")),
        };
        if a == b {
            continue;
        }
        let (ta, tb): (Vec<&str>, Vec<&str>) = (a.split(' ').collect(), b.split(' ').collect());
        let close = |x: &str, y: &str| {
            let bits = |s: &str| {
                s.strip_prefix("f:")
                    .and_then(|h| u64::from_str_radix(h, 16).ok())
                    .map(f64::from_bits)
            };
            match (bits(x), bits(y)) {
                (Some(x), Some(y)) => (x - y).abs() <= TOLERANCE * x.abs().max(y.abs()),
                _ => false,
            }
        };
        let same = ta.len() == tb.len() && ta.iter().zip(&tb).all(|(x, y)| x == y || close(x, y));
        if !same {
            let at = ta
                .iter()
                .zip(&tb)
                .position(|(x, y)| x != y && !close(x, y))
                .unwrap_or(ta.len().min(tb.len()));
            return Err(format!(
                "line {n}, field {at}: go {:?}, rust {:?}",
                ta.get(at),
                tb.get(at)
            ));
        }
    }
    Ok(())
}

/// `tag#id.class.class`, as Go `portHost`.
fn host_element(text: &str) -> HostElement {
    let mut parts = text.split('.');
    let head = parts.next().unwrap_or_default();
    let (tag, id) = head.split_once('#').unwrap_or((head, ""));
    HostElement {
        tag: tag.to_string(),
        id: id.to_string(),
        classes: parts.map(str::to_string).collect(),
        ..Default::default()
    }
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
        if let Err(e) = compare(want, &got) {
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
