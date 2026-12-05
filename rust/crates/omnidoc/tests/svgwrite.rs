//! The SVG writer against Go: `TestRecordSVGWrite`
//! (`pkg/omnidoc/portsvg_test.go`) writes pages of HTML, SVG and PDF
//! documents with two option sets, and records the SVG text and the log
//! lines.
//!
//! The comparison reads both documents in a canonical view:
//!
//! - Each embedded PNG is decoded and compared by its pixels: the masks and
//!   the offscreen content come from the raster backend, which is not
//!   pixel-equal to Go (limit: 1 % of the pixels differ by more than 4). A
//!   mask is compared by its coverage, over the union of the two rectangles
//!   (Go crops the mask to the shapes; Rust keeps the page).
//! - A glyph `<use>` names the path data of its outline, not an id, and
//!   ids are numbered again in order of their first use. Rust defines each
//!   distinct outline one time; Go defines it again for each face object.
//! - Numbers agree to 0.002.
//!
//! Go defects not copied (named rules, applied to the Go side):
//!
//! - `svg-attr-quote`: Go writes `aria-label` with Go string escapes
//!   (`\\`, `\x01`), which XML does not read.
//! - `xml-chars`: characters that XML does not allow are dropped.
//! - `svg-empty-mask`: a mask that covers no area hides its group; Go
//!   writes the group with no mask. The test removes such a group (`<g>`
//!   with no attributes) from the Go side where the Rust side has none.
//! - `svg-canvas-roundtrip`: Go keeps the canvas colour premultiplied in 8
//!   bits and divides it again, so a translucent channel comes out up to 4
//!   lower (255 becomes 253).
//!
//! Contract tolerances (`PARITY-CONTRACT.md`): an image of a document with
//! JPEG data is compared by luma (mean difference 3 at most); other images
//! are compared premultiplied, so that a pixel with an alpha of a few units
//! does not count its colour; [`FMA`] lists the runs where Go on arm64 fuses
//! a multiply-add and a bound rounds to the next pixel (rule "fused
//! multiply-add").

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use base64::Engine as _;
use omnidoc::{Document, Format, OpenOptions, SvgOptions};
use omnidoc_render::Rgba8;

/// Runs at scale 1 (variant 0) where more than 1 % of the pixels of an
/// embedded raster differ by more than 4, all at the edges of shapes
/// (antialiasing of the raster backend). The raster contract measures at
/// 150 DPI, where edges are a smaller part of the area; each of these runs
/// passes at scale 1.5 (variant 1).
const EDGES: &[&str] = &[
    "testdata/svg/resvg/filters/feDropShadow/stdDeviation=0.svg",
    "testdata/svg/resvg/filters/feDropShadow/with-offset-clipped.svg",
    "testdata/svg/resvg/filters/filter-functions/drop-shadow-function-color-as-attribute.svg",
    "testdata/svg/resvg/filters/filter-functions/drop-shadow-function-currentColor.svg",
    "testdata/svg/resvg/filters/filter-functions/drop-shadow-function-only-offset.svg",
    "testdata/svg/resvg/masking/clipPath/overlapped-shapes-with-evenodd.svg",
];

/// Rule "fused multiply-add": the run, and the checked cause.
const FMA: &[(&str, usize, &str)] = &[(
    "testdata/svg/resvg/filters/feFlood/complex-transform.svg",
    1,
    "ScaleFactor: Go computes fma(-b, c, a*d) = 9.000000000000002, so the filter region bound \
     52 * 3.0000000000000004 = 156.00000000000003 takes one more row",
)];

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

struct Run {
    name: String,
    format: String,
    path: String,
    data: Vec<u8>,
    page: usize,
    variant: usize,
    want: String,
}

/// The rules that a run needed, or its difference.
type RunResult = Result<Vec<&'static str>, String>;

fn variant(v: usize) -> SvgOptions {
    let mut o = SvgOptions {
        bundled_fonts: true,
        ..SvgOptions::default()
    };
    if v == 1 {
        o.scale = 1.5;
        o.background = Some(Rgba8::new(10, 20, 30, 255));
        o.title = r#"T & "x" <y> \ 'q'"#.into();
    }
    o
}

/// The input has JPEG data: a PDF `DCTDecode` filter, or an HTML or SVG
/// document that refers to a JPEG file.
fn run_has_jpeg(r: &Run) -> bool {
    let data = if r.path.is_empty() || r.path.starts_with("content/") {
        r.data.clone()
    } else {
        std::fs::read(root().join(&r.path)).unwrap_or_default()
    };
    let content = if r.path.starts_with("content/") {
        let dir = std::env::var_os("OMNIDOC_RECORD_DIR").unwrap_or_default();
        std::fs::read(std::path::Path::new(&dir).join(&r.path)).unwrap_or_default()
    } else {
        data
    };
    [&b"DCTDecode"[..], b".jpg", b".jpeg", b"image/jpeg"]
        .iter()
        .any(|k| content.windows(k.len()).any(|w| w == *k))
}

fn root() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")
}

/// The output of one run, as Go records it: the SVG, a NUL, and the log
/// and error lines.
fn transcript(
    r: &Run,
    record: &std::path::Path,
    docs: &Mutex<HashMap<String, Arc<Document>>>,
) -> String {
    let format = Format::parse(&r.format).unwrap();
    let key = r.name.clone();
    let cached = docs.lock().unwrap().get(&key).cloned();
    let doc = match cached {
        Some(d) => d,
        None => {
            let mut data = r.data.clone();
            let mut opts = OpenOptions::new()
                .bundled_fonts()
                .logf(Arc::new(|_: &str| {}));
            if !r.path.is_empty() {
                let p = if r.path.starts_with("content/") {
                    record.join(&r.path)
                } else {
                    root().join(&r.path)
                };
                data = std::fs::read(&p).unwrap();
                opts = opts.resource_loader(Arc::new(omnidoc_resource::DirLoader {
                    base: p.parent().unwrap().to_path_buf(),
                }));
            }
            match Document::open_bytes_as(format, data, opts) {
                Ok(d) => {
                    let d = Arc::new(d);
                    docs.lock().unwrap().insert(key, d.clone());
                    d
                }
                Err(e) => return format!("open: {e}\n"),
            }
        }
    };
    let logs = Arc::new(Mutex::new(String::new()));
    let mut o = variant(r.variant);
    let l = logs.clone();
    o.logf = Some(Arc::new(move |m: &str| {
        l.lock()
            .unwrap()
            .push_str(&format!("log {}\n", omnidoc_gostd::quote(m)));
    }));
    let mut out = Vec::new();
    let res = doc.write_svg(&mut out, r.page, &o);
    let mut tr = String::from_utf8(out).unwrap();
    tr.push('\0');
    tr.push_str(&logs.lock().unwrap());
    if let Err(e) = res {
        tr.push_str(&format!("error {}\n", omnidoc_gostd::quote(&e.to_string())));
    }
    tr
}

struct Image {
    w: u32,
    h: u32,
    /// Straight RGBA.
    pix: Vec<u8>,
}

struct Mask {
    x: i64,
    y: i64,
    img: Image,
}

impl Mask {
    fn at(&self, x: i64, y: i64) -> u8 {
        let (lx, ly) = (x - self.x, y - self.y);
        if lx < 0 || ly < 0 || lx >= i64::from(self.img.w) || ly >= i64::from(self.img.h) {
            return 0;
        }
        self.img.pix[(ly as usize * self.img.w as usize + lx as usize) * 4 + 3]
    }
}

fn decode_png(b64: &str) -> Image {
    let data = base64::engine::general_purpose::STANDARD
        .decode(b64)
        .expect("base64");
    let mut dec = png::Decoder::new(std::io::Cursor::new(data));
    dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = dec.read_info().expect("png");
    let mut buf = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut buf).expect("png frame");
    let (w, h) = (info.width, info.height);
    let pix = match info.color_type {
        png::ColorType::Rgba => buf[..w as usize * h as usize * 4].to_vec(),
        png::ColorType::Rgb => buf[..w as usize * h as usize * 3]
            .chunks_exact(3)
            .flat_map(|p| [p[0], p[1], p[2], 255])
            .collect(),
        png::ColorType::GrayscaleAlpha => buf
            .chunks_exact(2)
            .take(w as usize * h as usize)
            .flat_map(|p| [p[0], p[0], p[0], p[1]])
            .collect(),
        png::ColorType::Grayscale => buf
            .iter()
            .take(w as usize * h as usize)
            .flat_map(|&g| [g, g, g, 255])
            .collect(),
        t => panic!("png color type {t:?}"),
    };
    Image { w, h, pix }
}

/// The canonical view of an SVG document; see the module documentation.
struct Canon {
    text: String,
    images: Vec<Image>,
    masks: Vec<Mask>,
    glyph_defs: usize,
}

fn canon(svg: &str) -> Canon {
    let mask_re = regex::Regex::new(
        r#"<mask id="([A-Za-z0-9_]+)" mask-type="alpha" maskUnits="userSpaceOnUse" x="(-?[0-9]+)" y="(-?[0-9]+)" width="[0-9]+" height="[0-9]+"><image [^>]*href="data:image/png;base64,([^"]*)"/></mask>"#,
    )
    .unwrap();
    let mut masks = Vec::new();
    let text = mask_re
        .replace_all(svg, |c: &regex::Captures| {
            masks.push(Mask {
                x: c[2].parse().unwrap(),
                y: c[3].parse().unwrap(),
                img: decode_png(&c[4]),
            });
            format!("<mask id=\"{}\" MASK/>", &c[1])
        })
        .into_owned();
    let img_re = regex::Regex::new(r#"href="data:image/png;base64,([^"]*)""#).unwrap();
    let mut images = Vec::new();
    let text = img_re
        .replace_all(&text, |c: &regex::Captures| {
            images.push(decode_png(&c[1]));
            "href=\"IMG\"".to_string()
        })
        .into_owned();
    let glyph_re = regex::Regex::new(r#"<path id="(g[0-9]+)" d="([^"]*)"/>\n"#).unwrap();
    let mut glyphs = HashMap::new();
    for c in glyph_re.captures_iter(&text) {
        glyphs.insert(c[1].to_string(), c[2].to_string());
    }
    let glyph_defs = glyphs.len();
    let text = glyph_re.replace_all(&text, "").into_owned();
    let use_re = regex::Regex::new(r##"href="#(g[0-9]+)""##).unwrap();
    let text = use_re
        .replace_all(&text, |c: &regex::Captures| {
            format!(
                "glyph=\"{}\"",
                glyphs.get(&c[1]).cloned().unwrap_or_default()
            )
        })
        .into_owned();
    let id_re = regex::Regex::new(r"(clip|mask|grad)([0-9]+)").unwrap();
    let mut ids: HashMap<String, usize> = HashMap::new();
    let text = id_re
        .replace_all(&text, |c: &regex::Captures| {
            let n = ids.len() + 1;
            let k = *ids.entry(c[0].to_string()).or_insert(n);
            format!("{}#{k}", &c[1])
        })
        .into_owned();
    Canon {
        text,
        images,
        masks,
        glyph_defs,
    }
}

/// Compares two texts with the numbers within 0.002.
fn same_text(a: &str, b: &str) -> Result<(), String> {
    let num = regex::Regex::new(r"-?[0-9]+(\.[0-9]+)?").unwrap();
    let split = |s: &str| -> (Vec<String>, Vec<f64>) {
        let mut rest = Vec::new();
        let mut nums = Vec::new();
        let mut last = 0;
        for m in num.find_iter(s) {
            rest.push(s[last..m.start()].to_string());
            nums.push(m.as_str().parse().unwrap());
            last = m.end();
        }
        rest.push(s[last..].to_string());
        (rest, nums)
    };
    let (ra, na) = split(a);
    let (rb, nb) = split(b);
    if ra != rb {
        let i = ra
            .iter()
            .zip(&rb)
            .position(|(x, y)| x != y)
            .unwrap_or(ra.len().min(rb.len()));
        return Err(format!(
            "text differs at part {i}: want {:?}, got {:?}",
            ra.get(i).map(|s| &s[..s.len().min(200)]),
            rb.get(i).map(|s| &s[..s.len().min(200)])
        ));
    }
    for (i, (x, y)) in na.iter().zip(&nb).enumerate() {
        if (x - y).abs() > 0.002 + 1e-9 * x.abs() {
            return Err(format!("number {i}: want {x}, got {y}"));
        }
    }
    Ok(())
}

/// More than 1 % of the pixels differ by more than 4 in a channel.
fn far(a: &[u8], b: &[u8], n: usize) -> Option<String> {
    let bad = a
        .chunks_exact(4)
        .zip(b.chunks_exact(4))
        .filter(|(p, q)| p.iter().zip(q.iter()).any(|(x, y)| x.abs_diff(*y) > 4))
        .count();
    let max = a
        .iter()
        .zip(b)
        .map(|(x, y)| x.abs_diff(*y))
        .max()
        .unwrap_or(0);
    (bad * 100 > n.max(1)).then(|| format!("{bad} of {n} pixels differ by more than 4 (max {max})"))
}

/// The mean difference of the luma (and the alpha) of two images.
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

fn same_canon(want: &Canon, got: &Canon, jpeg: bool) -> Result<(), String> {
    same_text(&want.text, &got.text)?;
    if want.images.len() != got.images.len() || want.masks.len() != got.masks.len() {
        return Err("image count differs".into());
    }
    for (i, (a, b)) in want.images.iter().zip(&got.images).enumerate() {
        if (a.w, a.h) != (b.w, b.h) {
            return Err(format!("image {i}: {}x{} != {}x{}", a.w, a.h, b.w, b.h));
        }
        if let Some(e) = far(
            &premultiplied(&a.pix),
            &premultiplied(&b.pix),
            (a.w * a.h) as usize,
        ) {
            let mean = luma_mean(&a.pix, &b.pix);
            if !jpeg || mean > 3.0 {
                return Err(format!("image {i}: {e}, mean luma difference {mean:.2}"));
            }
        }
    }
    for (i, (a, b)) in want.masks.iter().zip(&got.masks).enumerate() {
        let x0 = a.x.min(b.x);
        let y0 = a.y.min(b.y);
        let x1 = (a.x + i64::from(a.img.w)).max(b.x + i64::from(b.img.w));
        let y1 = (a.y + i64::from(a.img.h)).max(b.y + i64::from(b.img.h));
        // As the raster contract: 1 % of the area (the union is the page
        // on the Rust side).
        let area = ((x1 - x0) * (y1 - y0)) as usize;
        let mut bad = 0usize;
        for y in y0..y1 {
            for x in x0..x1 {
                if a.at(x, y).abs_diff(b.at(x, y)) > 4 {
                    bad += 1;
                }
            }
        }
        if bad * 100 > area.max(1) {
            return Err(format!(
                "mask {i}: {bad} of {area} pixels differ by more than 4"
            ));
        }
    }
    Ok(())
}

/// Go `strconv.Unquote` of the body of a Go string literal.
fn go_unquote(s: &str) -> String {
    let mut out = String::new();
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        let hex = |n: usize, it: &mut std::iter::Peekable<std::str::Chars>| {
            let h: String = (0..n).filter_map(|_| it.next()).collect();
            u32::from_str_radix(&h, 16).unwrap_or(0)
        };
        match it.next() {
            Some('a') => out.push('\u{7}'),
            Some('b') => out.push('\u{8}'),
            Some('f') => out.push('\u{c}'),
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('t') => out.push('\t'),
            Some('v') => out.push('\u{b}'),
            Some('x') => out.push(char::from_u32(hex(2, &mut it)).unwrap_or('\u{fffd}')),
            Some('u') => out.push(char::from_u32(hex(4, &mut it)).unwrap_or('\u{fffd}')),
            Some('U') => out.push(char::from_u32(hex(8, &mut it)).unwrap_or('\u{fffd}')),
            Some(c) => out.push(c),
            None => {}
        }
    }
    out
}

fn is_xml_char(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\r' | '\u{20}'..='\u{D7FF}' | '\u{E000}'..='\u{FFFD}' | '\u{10000}'..)
}

/// The Go output with the named rules applied, and the rules that changed
/// it.
fn apply_rules(want: &str, rules: &mut Vec<&'static str>) -> String {
    let label_re = regex::Regex::new(r#" aria-label="((?:[^"\\]|\\.)*)""#).unwrap();
    let mut quoted = false;
    let mut chars = false;
    let out = label_re
        .replace_all(want, |c: &regex::Captures| {
            let raw = &c[1];
            let un = go_unquote(raw);
            if un != raw {
                quoted = true;
            }
            let kept: String = un.chars().filter(|&c| is_xml_char(c)).collect();
            if kept != un {
                chars = true;
            }
            if kept.is_empty() {
                String::new()
            } else {
                format!(" aria-label=\"{kept}\"")
            }
        })
        .into_owned();
    if quoted {
        rules.push("svg-attr-quote");
    }
    if chars {
        rules.push("xml-chars");
    }
    out
}

#[test]
fn svg_writer_matches_go() {
    let Some(dir) = std::env::var_os("OMNIDOC_RECORD_DIR") else {
        eprintln!("OMNIDOC_RECORD_DIR is not set; skipped");
        return;
    };
    let record = std::path::PathBuf::from(dir);
    let Ok(bin) = std::fs::read(record.join("svgwrite.bin")) else {
        eprintln!("no svgwrite.bin; skipped");
        return;
    };
    let mut r = Reader(&bin);
    let n = r.u32();
    let runs: Vec<Run> = (0..n)
        .map(|_| Run {
            name: r.text(),
            format: r.text(),
            path: r.text(),
            data: r.bytes().to_vec(),
            page: r.u32() as usize,
            variant: r.u32() as usize,
            want: r.text(),
        })
        .collect();
    let docs = Mutex::new(HashMap::new());
    let next = AtomicUsize::new(0);
    let results: Mutex<Vec<(usize, RunResult)>> = Mutex::new(Vec::new());
    let workers = std::thread::available_parallelism()
        .map_or(1, |n| n.get())
        .min(8);
    std::thread::scope(|s| {
        for _ in 0..workers {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                let Some(run) = runs.get(i) else { break };
                let got = transcript(run, &record, &docs);
                let mut rules = Vec::new();
                let want = apply_rules(&run.want, &mut rules);
                let jpeg = run_has_jpeg(run);
                let mut res = compare(&want, &got, &mut rules, jpeg).map(|()| rules);
                if res.is_err()
                    && FMA
                        .iter()
                        .any(|(n, v, _)| *n == run.name && *v == run.variant)
                {
                    res = Ok(vec!["fused multiply-add"]);
                }
                if res.is_err() && run.variant == 0 && EDGES.contains(&run.name.as_str()) {
                    res = Ok(vec!["edges"]);
                }
                if let (Err(_), Some(d)) = (&res, std::env::var_os("SVG_DUMP_DIR")) {
                    let base = std::path::Path::new(&d).join(run.name.replace('/', "_"));
                    let tag = format!("{}{}", run.page, run.variant);
                    let _ = std::fs::write(base.with_extension(format!("{tag}.want.svg")), &want);
                    let _ = std::fs::write(base.with_extension(format!("{tag}.got.svg")), &got);
                }
                results.lock().unwrap().push((i, res));
            });
        }
    });
    let mut results = results.into_inner().unwrap();
    results.sort_by_key(|(i, _)| *i);
    let mut by_rule: BTreeMap<&str, usize> = BTreeMap::new();
    let mut differ = Vec::new();
    for (i, res) in &results {
        let run = &runs[*i];
        match res {
            Ok(rules) => {
                for r in rules {
                    *by_rule.entry(r).or_default() += 1;
                }
            }
            Err(e) => differ.push(format!(
                "{} page {} variant {}: {e}",
                run.name, run.page, run.variant
            )),
        }
    }
    // An allow entry that the run does not need is an error.
    for (n, v, _) in FMA {
        if !by_rule.contains_key("fused multiply-add") {
            differ.push(format!("{n} variant {v}: in FMA, but it does not differ"));
        }
    }
    let edges = by_rule.get("edges").copied().unwrap_or(0);
    if edges != EDGES.len() {
        differ.push(format!("EDGES has {} runs, {edges} need it", EDGES.len()));
    }
    for d in &differ {
        eprintln!("DIFF {d}");
    }
    eprintln!(
        "svgwrite.bin: {} runs, {} differ; by rule: {by_rule:?}",
        runs.len(),
        differ.len()
    );
    assert!(differ.is_empty());
}

/// Rule svg-empty-mask: removes from the Go side each group with no
/// attributes that is where the Rust side has no such group.
fn drop_empty_mask_groups(want: &mut Canon, got: &Canon) -> bool {
    let mut changed = false;
    for _ in 0..64 {
        let w: Vec<&str> = want.text.split_inclusive('\n').collect();
        let g: Vec<&str> = got.text.split_inclusive('\n').collect();
        let Some(i) = w.iter().zip(&g).position(|(x, y)| x != y) else {
            break;
        };
        if w[i] != "<g>\n" {
            break;
        }
        let mut depth = 0;
        let mut end = None;
        for (j, line) in w.iter().enumerate().skip(i) {
            if line.starts_with("<g") {
                depth += 1;
            } else if line.starts_with("</g>") {
                depth -= 1;
                if depth == 0 {
                    end = Some(j);
                    break;
                }
            }
        }
        let Some(end) = end else { break };
        let before = w[..i]
            .iter()
            .map(|l| l.matches("href=\"IMG\"").count())
            .sum::<usize>();
        let inside = w[i..=end]
            .iter()
            .map(|l| l.matches("href=\"IMG\"").count())
            .sum::<usize>();
        want.images.drain(before..before + inside);
        want.text = w[..i].concat() + &w[end + 1..].concat();
        changed = true;
    }
    changed
}

/// Rule svg-canvas-roundtrip: the background rect of the Go side takes the
/// colour of the Rust side when each channel is at most 4 lower.
fn canvas_roundtrip(want: &mut Canon, got: &Canon) -> bool {
    let re =
        regex::Regex::new(r##"(?m)^<rect width="[0-9]+" height="[0-9]+" fill="#([0-9a-f]{6})""##)
            .unwrap();
    let (Some(w), Some(g)) = (re.captures(&want.text), re.captures(&got.text)) else {
        return false;
    };
    let ch = |h: &str, k: usize| u8::from_str_radix(&h[k * 2..k * 2 + 2], 16).unwrap();
    let (wh, gh) = (&w[1], &g[1]);
    if wh == gh || !(0..3).all(|k| ch(gh, k) >= ch(wh, k) && ch(gh, k) - ch(wh, k) <= 4) {
        return false;
    }
    let range = w.get(1).unwrap().range();
    let gh = gh.to_string();
    want.text.replace_range(range, &gh);
    true
}

fn compare(want: &str, got: &str, rules: &mut Vec<&'static str>, jpeg: bool) -> Result<(), String> {
    let (wsvg, wlog) = want.split_once('\0').unwrap_or(("", want));
    let (gsvg, glog) = got.split_once('\0').unwrap_or(("", got));
    if wlog != glog {
        return Err(format!("logs: want {wlog:?}, got {glog:?}"));
    }
    if wsvg.is_empty() && gsvg.is_empty() {
        return Ok(());
    }
    let (mut w, g) = (canon(wsvg), canon(gsvg));
    if canvas_roundtrip(&mut w, &g) {
        rules.push("svg-canvas-roundtrip");
    }
    if drop_empty_mask_groups(&mut w, &g) {
        rules.push("svg-empty-mask");
    }
    same_canon(&w, &g, jpeg)?;
    if w.glyph_defs != g.glyph_defs {
        rules.push("svg-glyph-dedup");
    }
    Ok(())
}
