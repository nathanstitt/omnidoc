//! Differential test of the CSS engine against Go (parity unit 3). Go
//! `pkg/internal/html/portcss_test.go` records what the Go engine gives for
//! a corpus: each string literal of the Go CSS, layout and HTML tests as a
//! stylesheet, a declaration list, a colour, and the value of each
//! property; the cascade on the showcase document and on each literal that
//! is HTML; counters; gradient and track geometry.
//!
//!     OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/internal/html -run TestRecordCSS
//!     OMNIDOC_RECORD_DIR=/abs/dir cargo test --release -p omnidoc-css --test differential -- --nocapture
//!
//! With no `OMNIDOC_RECORD_DIR` the test does nothing (the recording is
//! 770 MB).

use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use omnidoc_css::port::GoDump;
use omnidoc_css::{
    format_counter, normalize_stops, parse_color_value, parse_declarations, ComputedStyle, Media,
    Node, Origin, OriginSheet, Resolver, SiblingIndex, Stylesheet,
};

struct Reader<'a> {
    data: &'a [u8],
    /// The distinct dumps so far; a dump is written one time.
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
    fn u32(&mut self) -> u32 {
        u32::from_le_bytes(self.take(4).try_into().unwrap())
    }
    fn i32(&mut self) -> i64 {
        i64::from(i32::from_le_bytes(self.take(4).try_into().unwrap()))
    }
    fn i64(&mut self) -> i64 {
        i64::from_le_bytes(self.take(8).try_into().unwrap())
    }
    /// Text of the corpus. Go strings can have bytes that are not UTF-8;
    /// such a case is not comparable (`None`).
    fn text(&mut self) -> Option<&'a str> {
        let n = self.u32() as usize;
        std::str::from_utf8(self.take(n)).ok()
    }
    fn dump(&mut self) -> &'a str {
        let i = self.u32();
        if i == u32::MAX {
            let n = self.u32() as usize;
            let s = std::str::from_utf8(self.take(n)).expect("a dump is ASCII");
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

/// The first place where two dumps differ, for a report.
fn difference(go: &str, rust: &str) -> String {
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

struct El {
    tag: String,
    id: String,
    classes: Vec<String>,
    attrs: Vec<(String, String)>,
    parent: Option<Rc<El>>,
    sibling: SiblingIndex,
}

impl Node for El {
    fn tag(&self) -> &str {
        &self.tag
    }
    fn id(&self) -> &str {
        &self.id
    }
    fn classes(&self) -> &[String] {
        &self.classes
    }
    fn parent(&self) -> Option<&dyn Node> {
        self.parent.as_deref().map(|p| p as &dyn Node)
    }
    fn attr(&self, key: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }
    fn sibling_index(&self) -> Option<SiblingIndex> {
        Some(self.sibling)
    }
}

const ONLY_CHILD: SiblingIndex = SiblingIndex {
    pos: 1,
    last: 1,
    type_pos: 1,
    type_last: 1,
};

/// The Go `portNode` with one `style` attribute.
fn styled(style: String) -> El {
    El {
        tag: "div".into(),
        id: String::new(),
        classes: Vec::new(),
        attrs: vec![("style".into(), style)],
        parent: None,
        sibling: ONLY_CHILD,
    }
}

#[derive(Default)]
struct Report {
    compared: u64,
    not_utf8: u64,
    differences: Vec<String>,
}

impl Report {
    fn check(&mut self, what: impl FnOnce() -> String, go: &str, rust: &impl GoDump) {
        self.compared += 1;
        let rust = rust.go_dump_string();
        if !dumps_match(go, &rust) && self.differences.len() < 60 {
            self.differences
                .push(format!("{}: {}", what(), difference(go, &rust)));
        }
    }
}

/// One element of a recorded document, and its subtree. The style of each
/// element is compared with Go.
fn walk(
    r: &mut Reader,
    resolver: &Resolver,
    parent: Option<(&Rc<El>, &ComputedStyle)>,
    doc: usize,
    report: &mut Report,
) -> bool {
    let mut valid = true;
    let mut text = |r: &mut Reader| {
        let t = r.text();
        valid &= t.is_some();
        t.unwrap_or_default().to_string()
    };
    let tag = text(r);
    let attrs = (0..r.u32()).map(|_| (text(r), text(r))).collect();
    let id = text(r);
    let classes = (0..r.u32()).map(|_| text(r)).collect();
    let sibling = SiblingIndex {
        pos: r.i32(),
        last: r.i32(),
        type_pos: r.i32(),
        type_last: r.i32(),
    };
    let go = r.dump();
    let el = Rc::new(El {
        tag,
        id,
        classes,
        attrs,
        parent: parent.map(|(p, _)| p.clone()),
        sibling,
    });
    let cs = match parent {
        Some((_, parent_style)) => resolver.compute(&*el, parent_style),
        None => resolver.compute_root(&*el),
    };
    if valid {
        report.check(|| format!("document {doc} <{}>", el.tag), go, &cs);
    }
    while r.u8() == 1 {
        valid &= walk(r, resolver, Some((&el, &cs)), doc, report);
    }
    valid
}

#[test]
fn differential() {
    let Some(dir) = std::env::var_os("OMNIDOC_RECORD_DIR") else {
        eprintln!("css differential: skipped (OMNIDOC_RECORD_DIR is not set)");
        return;
    };
    let path = std::path::Path::new(&dir).join("css-cases.bin");
    let file = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let mut r = Reader {
        data: &file,
        dumps: Vec::new(),
    };
    assert_eq!(r.take(6), b"OCSV1\0");
    let mut report = Report::default();

    // A: stylesheets, and the @page rules for three pages.
    let sheets = r.u32();
    let mut ua_source = "";
    for i in 0..sheets {
        let src = r.text();
        let (go_sheet, go_print) = (r.dump(), r.dump());
        let sheet = src.map(Stylesheet::parse);
        if i == 0 {
            ua_source = src.expect("the user-agent sheet");
        }
        match &sheet {
            Some(sheet) => {
                report.check(|| format!("sheet {i}"), go_sheet, sheet);
                report.check(
                    || format!("sheet {i} for print"),
                    go_print,
                    &sheet.rules_for_media(Media::Print),
                );
            }
            None => report.not_utf8 += 1,
        }
        for _ in 0..r.u32() {
            let name = r.text();
            for page in 0..3 {
                for blank in [false, true] {
                    let go = r.dump();
                    if let (Some(sheet), Some(name)) = (&sheet, name) {
                        let used = sheet.resolve_page(page, name, blank);
                        report.check(
                            || format!("sheet {i} page {page} {name:?} blank {blank}"),
                            go,
                            &used,
                        );
                    }
                }
            }
        }
    }

    // B: declaration lists and colours.
    let mut literals = Vec::new();
    for _ in 0..r.u32() {
        let literal = r.text();
        let go = r.dump();
        let (ok, rgba) = (r.u8() != 0, r.take(4));
        literals.push(literal);
        let Some(l) = literal else {
            report.not_utf8 += 1;
            continue;
        };
        report.check(|| format!("declarations {l:?}"), go, &parse_declarations(l));
        report.compared += 1;
        let rust = parse_color_value(l).map(|c| [c.r, c.g, c.b, c.a]);
        let go_color = ok.then(|| <[u8; 4]>::try_from(rgba).unwrap());
        if rust != go_color && report.differences.len() < 60 {
            report
                .differences
                .push(format!("colour {l:?}: go {go_color:?} rust {rust:?}"));
        }
    }

    // C: each literal as the value of each property; then through a custom
    // property; then as the fallback of an important declaration.
    let properties: Vec<&str> = (0..r.u32()).map(|_| r.text().expect("property")).collect();
    let resolver = Resolver::new(Vec::new(), None);
    let mut property_values = 0u64;
    for _ in 0..r.u32() {
        let (li, pi) = (r.u32() as usize, r.u32() as usize);
        let go = [r.dump(), r.dump(), r.dump()];
        let (Some(l), p) = (literals[li], properties[pi]) else {
            report.not_utf8 += 1;
            continue;
        };
        property_values += 1;
        let styles = [
            format!("{p}:{l}"),
            format!("--v:{l};{p}:var(--v)"),
            format!("{p}:var(--none,{l}) !important;{p}:var(--none)"),
        ];
        for (style, go) in styles.into_iter().zip(go) {
            let cs = resolver.compute_root(&styled(style.clone()));
            report.check(|| format!("style {style:?}"), go, &cs);
        }
    }

    // D: the cascade on documents, for the screen and for print.
    let documents = r.u32() as usize;
    let (mut elements, mut parsed) = (0u64, 0);
    for doc in 0..documents {
        if r.u8() == 0 {
            continue; // Go did not parse the document
        }
        parsed += 1;
        let mut origin = vec![OriginSheet {
            sheet: Stylesheet::parse(ua_source),
            origin: Origin::UserAgent,
        }];
        let mut valid = true;
        for _ in 0..r.u32() {
            let author = r.text();
            valid &= author.is_some();
            origin.push(OriginSheet {
                sheet: Stylesheet::parse(author.unwrap_or_default()),
                origin: Origin::Author,
            });
        }
        for media in [Media::Screen, Media::Print] {
            let logs = Arc::new(AtomicUsize::new(0));
            let counter = logs.clone();
            let mut resolver = Resolver::new(
                origin.clone(),
                Some(Box::new(move |_: &str| {
                    counter.fetch_add(1, Ordering::Relaxed);
                })),
            );
            resolver.set_media(media);
            assert_eq!(r.u8(), 1, "a document has a root element");
            let before = report.compared;
            let mut scratch = Report::default();
            let ok = walk(
                &mut r,
                &resolver,
                None,
                doc,
                if valid { &mut report } else { &mut scratch },
            );
            elements += report.compared - before;
            let go_logs = r.u32() as usize;
            let rust_logs = logs.load(Ordering::Relaxed);
            if valid && ok && go_logs != rust_logs && report.differences.len() < 60 {
                report.differences.push(format!(
                    "document {doc} {media:?}: go logs {go_logs} messages, rust {rust_logs}"
                ));
            }
            if !(valid && ok) {
                report.not_utf8 += 1;
            }
        }
    }

    // E: counters.
    let counters = r.u32();
    for _ in 0..counters {
        let (style, value, go) = (r.text().unwrap(), r.i64(), r.text().unwrap());
        report.compared += 1;
        let rust = format_counter(value, style);
        if rust != go && report.differences.len() < 60 {
            report
                .differences
                .push(format!("counter {value} {style}: go {go:?} rust {rust:?}"));
        }
    }

    // F: gradient and track geometry. The recording names a property and a
    // value that give the gradient or the track list.
    let gradients = r.u32();
    for _ in 0..gradients {
        let (p, l) = (r.text().unwrap(), r.text().unwrap());
        let go = [r.dump(), r.dump(), r.dump()];
        let cs = resolver.compute_root(&styled(format!("{p}:{l}")));
        let matches = cs
            .background_layers
            .iter()
            .filter_map(|layer| layer.gradient.as_deref())
            .any(|g| {
                let mut geo: Vec<f64> = Vec::new();
                for (w, h) in [(300.0, 150.0), (100.0, 400.0), (0.0, 50.0)] {
                    let (x0, y0, x1, y1, len) = g.gradient_line(w, h);
                    let (rx, ry) = g.radial_radii(w, h, 100.0, 40.0, 16.0);
                    geo.extend([x0, y0, x1, y1, len, rx, ry]);
                }
                dumps_match(go[0], &geo.go_dump_string())
                    && dumps_match(
                        go[1],
                        &normalize_stops(&g.stops, 200.0, 16.0).go_dump_string(),
                    )
                    && dumps_match(
                        go[2],
                        &normalize_stops(&g.stops, 0.0, 16.0).go_dump_string(),
                    )
            });
        report.compared += 1;
        if !matches && report.differences.len() < 60 {
            report
                .differences
                .push(format!("gradient geometry {p}:{l}"));
        }
    }
    let tracks = r.u32();
    for _ in 0..tracks {
        let (p, l) = (r.text().unwrap(), r.text().unwrap());
        let go = [r.dump(), r.dump()];
        let cs = resolver.compute_root(&styled(format!("{p}:{l}")));
        let matches = [&cs.grid_template_columns, &cs.grid_template_rows]
            .into_iter()
            .any(|tl| {
                dumps_match(go[0], &tl.expand(0.0).go_dump_string())
                    && dumps_match(go[1], &tl.expand_gap(500.0, 10.0).go_dump_string())
            });
        report.compared += 1;
        if !matches && report.differences.len() < 60 {
            report.differences.push(format!("track list {p}:{l}"));
        }
    }
    assert!(
        r.data.is_empty(),
        "{} bytes of the recording were not read",
        r.data.len()
    );

    eprintln!(
        "css differential: {sheets} sheets, {} literals, {property_values} property values (3 forms each), \
         {parsed} of {documents} documents ({elements} element styles, 2 media), {counters} counters, \
         {gradients} gradients, {tracks} track lists; {} values compared, {} cases not UTF-8, {} differences",
        literals.len(),
        report.compared,
        report.not_utf8,
        report.differences.len()
    );
    for d in &report.differences {
        eprintln!("  {d:.420}");
    }
    assert!(
        report.differences.is_empty(),
        "{} differences from Go (60 at most are listed)",
        report.differences.len()
    );
}
