//! Differential test of the CSS layout against Go (parity unit 1, before
//! the Device: the items of a page). Go
//! `pkg/internal/layout/css/portlayout_test.go` records the items of the
//! one-page layout of each document of the box tree test, at a viewport of
//! 800 points.
//!
//!     OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/internal/layout/css -run TestRecordLayouts
//!     OMNIDOC_RECORD_DIR=/abs/dir cargo test --release -p omnidoc-layout-css --test layouts -- --nocapture
//!
//! With no `OMNIDOC_RECORD_DIR` the test does nothing.
//!
//! A document that uses a part of the engine that is not ported yet is not
//! compared; the report gives the count for each part.
//!
//! Rule "fused multiply-add" (1 document, counted): on arm64, where the
//! recordings are made, Go fuses `min + surplus*(span/flex)` in
//! `distributeAuto` into one FMA instruction. Go on amd64 and on 32-bit arm
//! does not, and Rust does not. For the table of
//! `testdata/fonts/PROVENANCE.md` the column width is 117.808 fused and
//! 117.80799999999999 not fused (checked with `math.fma`), and the header
//! "size (bytes)" no longer fits on one line. The document is listed by its
//! text; the test fails if the rule does not match exactly once.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

use omnidoc_css::Media;
use omnidoc_html::Document;
use omnidoc_layout::{CornerRadii, Item, RuleItem};
use omnidoc_layout_css::{build, propagate_canvas_background, Engine, Frags, PagedConfig};
use omnidoc_layout_font::FaceCache;
use omnidoc_render::Rgba8;
use omnidoc_resource::DirLoader;

/// The text of the documents of the fused multiply-add rule.
const FUSED_DOCUMENTS: [&str; 1] = ["Web-font test fixtures — provenance"];

/// PARITY-CONTRACT.md: a coordinate can differ by 1e-6.
const TOLERANCE: f64 = 1e-6;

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
    fn f64(&mut self) -> f64 {
        f64::from_le_bytes(self.take(8).try_into().unwrap())
    }
    fn bytes(&mut self) -> &'a [u8] {
        let n = self.u32() as usize;
        self.take(n)
    }
}

fn flag(v: bool) -> f64 {
    f64::from(u8::from(v))
}

fn color(n: &mut Vec<f64>, c: Rgba8) {
    n.extend([c.r, c.g, c.b, c.a].map(f64::from));
}

fn radii(n: &mut Vec<f64>, r: &CornerRadii) {
    n.extend([r.tl, r.tr, r.br, r.bl].into_iter().flatten());
}

fn rule(n: &mut Vec<f64>, r: &RuleItem) {
    n.extend([r.x_pt, r.y_pt, r.w_pt, r.h_pt]);
    color(n, r.color);
    radii(n, &r.radii);
}

/// The kind of an item (the Go `ItemKind`) and its numbers, as the Go
/// recorder writes them.
fn item_numbers(item: &Item) -> (u8, Vec<f64>) {
    let mut n = Vec::new();
    let kind = match item {
        Item::Glyph(g) => {
            n.extend([g.x_pt, g.y_pt, g.size_pt, g.rotate]);
            color(&mut n, g.color);
            let runes = g.runes.as_slice();
            n.extend([
                f64::from(g.gid),
                flag(g.outline.is_some()),
                flag(g.face.is_some()),
                runes.len() as f64,
            ]);
            n.extend(runes.iter().map(|r| f64::from(u32::from(*r))));
            0
        }
        Item::Rule(r) => {
            rule(&mut n, r);
            1
        }
        Item::Background(r) => {
            rule(&mut n, r);
            2
        }
        Item::Border(b) => {
            n.extend([b.x_pt, b.y_pt, b.w_pt, b.h_pt]);
            color(&mut n, b.color);
            n.extend([
                f64::from(b.style as u8),
                f64::from(b.side as u8),
                flag(b.ring.is_some()),
            ]);
            if let Some(r) = &b.ring {
                radii(&mut n, &r.outer);
                radii(&mut n, &r.inner);
                n.extend([r.top, r.right, r.bottom, r.left]);
            }
            3
        }
        Item::Image(i) => {
            n.extend([
                i.x_pt,
                i.y_pt,
                i.w_pt,
                i.h_pt,
                f64::from(i.fit as u8),
                i.pos_x,
                i.pos_y,
            ]);
            n.extend([f64::from(i.img.width), f64::from(i.img.height)]);
            4
        }
        Item::BackgroundImage(bg) => {
            n.extend([
                flag(bg.img.is_some()),
                flag(bg.scene.is_some()),
                bg.scene_w,
                bg.scene_h,
                bg.intrinsic_w,
                bg.intrinsic_h,
            ]);
            n.extend([
                bg.origin_x,
                bg.origin_y,
                bg.origin_w,
                bg.origin_h,
                bg.clip_x,
                bg.clip_y,
                bg.clip_w,
                bg.clip_h,
            ]);
            n.extend([
                f64::from(bg.size_kind as u8),
                bg.size_w,
                bg.size_h,
                bg.pos_x_frac,
                bg.pos_y_frac,
                bg.pos_x_px,
                bg.pos_y_px,
            ]);
            n.extend(
                [
                    bg.pos_x_is_pct,
                    bg.pos_y_is_pct,
                    bg.repeat_x,
                    bg.repeat_y,
                    bg.gradient.is_some(),
                ]
                .map(flag),
            );
            if let Some(g) = &bg.gradient {
                n.extend([
                    f64::from(g.kind as u8),
                    g.x0,
                    g.y0,
                    g.x1,
                    g.y1,
                    g.cx,
                    g.cy,
                    g.rx,
                    g.ry,
                    flag(g.repeating),
                    g.stops.len() as f64,
                ]);
                for s in &g.stops {
                    n.push(s.pos);
                    color(&mut n, s.color);
                }
            }
            5
        }
        Item::ClipPush(r) => {
            rule(&mut n, r);
            6
        }
        Item::ClipPop => 7,
        Item::Vector(v) => {
            n.extend([v.x_pt, v.y_pt, v.w_pt, v.h_pt, 1.0]);
            8
        }
        Item::TransformPush(m) => {
            n.extend([m.a, m.b, m.c, m.d, m.e, m.f]);
            9
        }
        Item::TransformPop => 10,
        Item::FilterPush(f) => {
            n.extend([f.x_pt, f.y_pt, f.w_pt, f.h_pt, f.funcs.len() as f64]);
            for c in &f.shadow_colors {
                color(&mut n, *c);
            }
            11
        }
        Item::FilterPop => 12,
        Item::Shadow(s) => {
            n.extend([
                s.x_pt,
                s.y_pt,
                s.w_pt,
                s.h_pt,
                s.offset_x,
                s.offset_y,
                s.blur,
                s.spread,
                flag(s.inset),
            ]);
            color(&mut n, s.color);
            13
        }
    };
    (kind, n)
}

/// The geometry and the list lengths of one fragment.
type FragmentNumbers = ([f64; 4], [u32; 4]);

/// Reads the Go dump of a fragment tree, in tree order.
fn read_fragments(r: &mut Reader) -> Vec<FragmentNumbers> {
    let mut out = Vec::new();
    let mut pending = 1usize;
    while pending > 0 {
        pending -= 1;
        let rect = [r.f64(), r.f64(), r.f64(), r.f64()];
        let counts = [r.u32(), r.u32(), r.u32(), r.u32()];
        pending += (counts[0] + counts[1]) as usize;
        out.push((rect, counts));
    }
    out
}

fn fragment_numbers(frags: &Frags, id: usize, out: &mut Vec<FragmentNumbers>) {
    let f = &frags.0[id];
    let counts = [
        f.children.len(),
        f.floats.len(),
        f.positioned.len(),
        f.lines.len(),
    ]
    .map(|n| n as u32);
    out.push(([f.x, f.y, f.w, f.h], counts));
    for &c in f.children.iter().chain(&f.floats) {
        fragment_numbers(frags, c, out);
    }
}

const KINDS: [&str; 14] = [
    "glyph",
    "rule",
    "background",
    "border",
    "image",
    "background image",
    "clip push",
    "clip pop",
    "vector",
    "transform push",
    "transform pop",
    "filter push",
    "filter pop",
    "shadow",
];

#[test]
fn layouts() {
    let Some(dir) = std::env::var_os("OMNIDOC_RECORD_DIR") else {
        eprintln!("layouts: skipped (OMNIDOC_RECORD_DIR is not set)");
        return;
    };
    let path = std::path::Path::new(&dir).join("layout-cases.bin");
    let file = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let mut r = Reader(&file);
    assert_eq!(r.take(6), b"OLYV2\0");
    let showcase = DirLoader {
        base: concat!(env!("CARGO_MANIFEST_DIR"), "/../../../testdata/htmldoc").into(),
    };
    let faces = Arc::new(FaceCache::new());
    let only: Option<u32> = std::env::var("LAYOUT_DOC")
        .ok()
        .and_then(|v| v.parse().ok());

    let documents = r.u32();
    let (mut compared, mut items, mut fragments) = (0usize, 0usize, 0usize);
    let mut differences = Vec::new();
    let mut fused = Vec::new();
    for d in 0..documents {
        let src = r.bytes();
        let with_loader = r.u8() != 0;
        if r.u8() == 0 {
            continue; // Go did not parse the document
        }
        let go_fragments = read_fragments(&mut r);
        let (go_w, go_h) = (r.f64(), r.f64());
        let go_canvas: [u8; 4] = r.take(4).try_into().unwrap();
        let go_logs = r.u32();
        let go_items: Vec<(u8, Vec<f64>)> = (0..r.u32())
            .map(|_| {
                let kind = r.u8();
                let n = r.u32();
                (kind, (0..n).map(|_| r.f64()).collect())
            })
            .collect();
        if only.is_some_and(|o| o != d) {
            continue;
        }

        let doc = Document::parse(src).expect("Go parses the document");
        let loader = with_loader.then_some(&showcase as &dyn omnidoc_resource::ResourceLoader);
        let mut tree = build(&doc, loader, Media::Screen, None);
        let canvas = propagate_canvas_background(&mut tree.root);
        let logs = Arc::new(AtomicU32::new(0));
        let counter = logs.clone();
        let logf: omnidoc_layout_css::Logf = Arc::new(move |m: &str| {
            counter.fetch_add(1, Ordering::Relaxed);
            if std::env::var_os("LAYOUT_DOC").is_some() {
                eprintln!("  log: {m}");
            }
        });
        let mut engine = Engine::new(faces.clone(), loader, Some(logf));
        engine.set_author_sheets(tree.author_sheets.clone());
        let root = engine.layout_tree(&tree.root, 800.0);
        let (root_y, root_h) = (engine.frags.0[root].y, engine.frags.0[root].h);
        let pages = omnidoc_layout::Pages {
            pages: vec![engine.frags.page(root, 800.0, root_y + root_h)],
            ..Default::default()
        };
        compared += 1;
        items += go_items.len();
        fragments += go_fragments.len();
        let mut rust_fragments = Vec::new();
        fragment_numbers(&engine.frags, root, &mut rust_fragments);
        let page = &pages.pages[0];
        let name = format!("document {d}");
        let fused_rule = FUSED_DOCUMENTS
            .iter()
            .any(|t| String::from_utf8_lossy(src).contains(t));
        let mut differ = |what: String| {
            if fused_rule {
                if fused.last() != Some(&d) {
                    fused.push(d);
                }
                return;
            }
            if differences.len() < 40 {
                differences.push(format!("{name}: {what}"));
            }
        };
        let same = |a: &([f64; 4], [u32; 4]), b: &([f64; 4], [u32; 4])| {
            a.1 == b.1
                && a.0
                    .iter()
                    .zip(&b.0)
                    .all(|(x, y)| (x - y).abs() <= TOLERANCE)
        };
        if let Some(i) = (0..go_fragments.len().max(rust_fragments.len())).find(|&i| {
            match (go_fragments.get(i), rust_fragments.get(i)) {
                (Some(a), Some(b)) => !same(a, b),
                _ => true,
            }
        }) {
            differ(format!(
                "fragment {i}: go {:?}, rust {:?}",
                go_fragments.get(i),
                rust_fragments.get(i)
            ));
            continue;
        }
        if (page.width_pt - go_w).abs() > TOLERANCE || (page.height_pt - go_h).abs() > TOLERANCE {
            differ(format!(
                "page size: go {go_w}x{go_h}, rust {}x{}",
                page.width_pt, page.height_pt
            ));
            continue;
        }
        if go_canvas != [canvas.r, canvas.g, canvas.b, canvas.a] {
            differ(format!(
                "canvas background: go {go_canvas:?}, rust {canvas:?}"
            ));
        }
        if page.items.len() != go_items.len() {
            differ(format!(
                "item count: go {}, rust {}",
                go_items.len(),
                page.items.len()
            ));
        }
        let mut item_differs = false;
        for (i, (item, (go_kind, go_n))) in page.items.iter().zip(&go_items).enumerate() {
            let (kind, n) = item_numbers(item);
            let equal = kind == *go_kind
                && n.len() == go_n.len()
                && n.iter().zip(go_n).all(|(a, b)| (a - b).abs() <= TOLERANCE);
            if !equal {
                differ(format!(
                    "item {i}: go {} {go_n:?}, rust {} {n:?}",
                    KINDS[usize::from(*go_kind)],
                    KINDS[usize::from(kind)]
                ));
                item_differs = true;
                break;
            }
        }
        let rust_logs = logs.load(Ordering::Relaxed);
        if !item_differs && rust_logs != go_logs {
            differ(format!("log count: go {go_logs}, rust {rust_logs}"));
        }
    }
    assert!(
        r.0.is_empty() || only.is_some(),
        "{} bytes of the recording were not read",
        r.0.len()
    );
    eprintln!(
        "layouts: {documents} documents, {compared} compared ({items} items, {fragments} fragments), {} differences; rule fused multiply-add: {} documents",
        differences.len(),
        fused.len()
    );
    for d in &differences {
        eprintln!("  {d:.700}");
    }
    assert!(
        differences.is_empty(),
        "{} documents differ from Go",
        differences.len()
    );
    assert!(
        only.is_some() || fused.len() == FUSED_DOCUMENTS.len(),
        "the fused multiply-add rule matched {} documents, not {}",
        fused.len(),
        FUSED_DOCUMENTS.len()
    );
}

/// Reports whether the items of a page are the Go items in a different
/// order.
fn same_item_set(items: &[Item], go_items: &[(u8, Vec<f64>)]) -> bool {
    let order = |a: &(u8, Vec<f64>), b: &(u8, Vec<f64>)| {
        a.0.cmp(&b.0)
            .then_with(|| a.1.len().cmp(&b.1.len()))
            .then_with(|| {
                let differ =
                    a.1.iter()
                        .zip(&b.1)
                        .find(|(x, y)| (*x - *y).abs() > TOLERANCE);
                differ.map_or(std::cmp::Ordering::Equal, |(x, y)| x.total_cmp(y))
            })
    };
    let mut rust: Vec<(u8, Vec<f64>)> = items.iter().map(item_numbers).collect();
    let mut go = go_items.to_vec();
    rust.sort_by(order);
    go.sort_by(order);
    rust.iter().zip(&go).all(|(a, b)| order(a, b).is_eq())
}

/// Reads the items of one page of a recording: its size and its items.
fn read_page(r: &mut Reader) -> (f64, f64, Vec<(u8, Vec<f64>)>) {
    let (w, h) = (r.f64(), r.f64());
    let items = (0..r.u32())
        .map(|_| {
            let kind = r.u8();
            let n = r.u32();
            (kind, (0..n).map(|_| r.f64()).collect())
        })
        .collect();
    (w, h, items)
}

/// Pagination against Go: `TestRecordPagedLayouts` records the pages of
/// each document in two modes. Mode 0: `LayoutPaged` at 800 by 260 points,
/// screen media. Mode 1: `LayoutPagedDoc` with the `@page` rules and a
/// fallback page of 420 by 300 points, print media.
///
///     OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/internal/layout/css -run TestRecordPagedLayouts
#[test]
fn paged_layouts() {
    let Some(dir) = std::env::var_os("OMNIDOC_RECORD_DIR") else {
        eprintln!("paged_layouts: skipped (OMNIDOC_RECORD_DIR is not set)");
        return;
    };
    let path = std::path::Path::new(&dir).join("paged-cases.bin");
    let file = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let mut r = Reader(&file);
    assert_eq!(r.take(6), b"OPGV1\0");
    let showcase = DirLoader {
        base: concat!(env!("CARGO_MANIFEST_DIR"), "/../../../testdata/htmldoc").into(),
    };
    let faces = Arc::new(FaceCache::new());
    let only: Option<u32> = std::env::var("LAYOUT_DOC")
        .ok()
        .and_then(|v| v.parse().ok());

    let documents = r.u32();
    let (mut compared, mut pages_compared, mut items, mut margin_box_order) =
        (0usize, 0usize, 0usize, 0usize);
    let mut differences = Vec::new();
    for d in 0..documents {
        let src = r.bytes();
        let with_loader = r.u8() != 0;
        if r.u8() == 0 {
            continue;
        }
        for mode in 0..2 {
            let go_canvas: [u8; 4] = r.take(4).try_into().unwrap();
            let go_logs = r.u32();
            let go_pages: Vec<_> = (0..r.u32()).map(|_| read_page(&mut r)).collect();
            if only.is_some_and(|o| o != d) {
                continue;
            }
            let doc = Document::parse(src).expect("Go parses the document");
            let loader = with_loader.then_some(&showcase as &dyn omnidoc_resource::ResourceLoader);
            let media = if mode == 0 {
                Media::Screen
            } else {
                Media::Print
            };
            let mut tree = build(&doc, loader, media, None);
            let canvas = propagate_canvas_background(&mut tree.root);
            let logs = Arc::new(AtomicU32::new(0));
            let counter = logs.clone();
            let logf: omnidoc_layout_css::Logf = Arc::new(move |m: &str| {
                counter.fetch_add(1, Ordering::Relaxed);
                if std::env::var_os("LAYOUT_DOC").is_some() {
                    eprintln!("  log: {m}");
                }
            });
            let mut engine = Engine::new(faces.clone(), loader, Some(logf));
            engine.set_author_sheets(tree.author_sheets.clone());
            let pages = if mode == 0 {
                engine.layout_paged(&tree.root, 800.0, 260.0)
            } else {
                let cfg = PagedConfig {
                    paged: true,
                    fallback_w: 420.0,
                    fallback_h: 300.0,
                    explicit_size: false,
                    pages: tree.pages.clone(),
                    running: Some(&tree.running),
                };
                engine.layout_paged_doc(&tree.root, &cfg)
            };
            compared += 1;
            let name = format!("document {d} mode {mode}");
            let mut differ = |what: String| {
                if differences.len() < 40 {
                    differences.push(format!("{name}: {what}"));
                }
            };
            if go_canvas != [canvas.r, canvas.g, canvas.b, canvas.a] {
                differ(format!(
                    "canvas background: go {go_canvas:?}, rust {canvas:?}"
                ));
            }
            if go_pages.len() != pages.pages.len() {
                differ(format!(
                    "page count: go {}, rust {}",
                    go_pages.len(),
                    pages.pages.len()
                ));
                continue;
            }
            let mut page_differs = false;
            for (pi, (page, (go_w, go_h, go_items))) in
                pages.pages.iter().zip(&go_pages).enumerate()
            {
                pages_compared += 1;
                items += go_items.len();
                if (page.width_pt - go_w).abs() > TOLERANCE
                    || (page.height_pt - go_h).abs() > TOLERANCE
                {
                    differ(format!(
                        "page {pi} size: go {go_w}x{go_h}, rust {}x{}",
                        page.width_pt, page.height_pt
                    ));
                    page_differs = true;
                    break;
                }
                let first = page
                    .items
                    .iter()
                    .zip(go_items)
                    .position(|(item, (go_kind, go_n))| {
                        let (kind, n) = item_numbers(item);
                        kind != *go_kind
                            || n.len() != go_n.len()
                            || n.iter().zip(go_n).any(|(a, b)| (a - b).abs() > TOLERANCE)
                    });
                // Named rule: Go puts the margin boxes of a page in the order
                // of a map iteration. If the items differ in sequence, they
                // must be equal as a set.
                if first.is_some()
                    && page.items.len() == go_items.len()
                    && same_item_set(&page.items, go_items)
                {
                    margin_box_order += 1;
                    continue;
                }
                if let Some(i) = first {
                    let (kind, n) = item_numbers(&page.items[i]);
                    let (go_kind, go_n) = &go_items[i];
                    differ(format!(
                        "page {pi} item {i} of {}: go {} {go_n:?}, rust {} {n:?}",
                        go_items.len(),
                        KINDS[usize::from(*go_kind)],
                        KINDS[usize::from(kind)]
                    ));
                    if std::env::var_os("LAYOUT_DOC").is_some() {
                        for j in i.saturating_sub(6)..(i + 4).min(go_items.len()) {
                            eprintln!(
                                "    go   {j}: {} {:.4?}",
                                KINDS[usize::from(go_items[j].0)],
                                &go_items[j].1[..go_items[j].1.len().min(5)]
                            );
                        }
                        for (j, item) in page
                            .items
                            .iter()
                            .enumerate()
                            .take(i + 4)
                            .skip(i.saturating_sub(6))
                        {
                            let (k, n) = item_numbers(item);
                            eprintln!(
                                "    rust {j}: {} {:.4?}",
                                KINDS[usize::from(k)],
                                &n[..n.len().min(5)]
                            );
                        }
                    }
                    page_differs = true;
                    break;
                }
                if page.items.len() != go_items.len() {
                    differ(format!(
                        "page {pi} item count: go {}, rust {}",
                        go_items.len(),
                        page.items.len()
                    ));
                    page_differs = true;
                    break;
                }
            }
            let rust_logs = logs.load(Ordering::Relaxed);
            if !page_differs && rust_logs != go_logs {
                differ(format!("log count: go {go_logs}, rust {rust_logs}"));
            }
        }
    }
    assert!(
        r.0.is_empty() || only.is_some(),
        "{} bytes of the recording were not read",
        r.0.len()
    );
    eprintln!(
        "paged_layouts: {documents} documents, {compared} layouts compared ({pages_compared} pages, {items} items), {} differences; rule margin box order (Go map iteration): {margin_box_order} pages",
        differences.len()
    );
    for d in &differences {
        eprintln!("  {d:.600}");
    }
    assert!(
        differences.is_empty(),
        "{} paged layouts differ from Go",
        differences.len()
    );
}
