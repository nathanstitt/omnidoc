//! The document: pages cut into bands, painted in parallel, and assembled
//! into one file. Port of Go `page.go`.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use omnidoc_layout::{Item, Page, Pages};
use omnidoc_render::Matrix;

use crate::device::{EncodedImage, PageDevice, PendingForm, Resources};
use crate::font::FontEmbedder;
use crate::object::{dict, format_real, Dict, Obj, Ref, Writer};
use crate::Options;

/// Go `band`: a vertical slice of a layout page on one PDF page.
struct Band<'p> {
    page: &'p Page,
    top: f64,
    bottom: f64,
    /// The layout page is cut into two or more bands.
    split: bool,
    pdf_w: f64,
    pdf_h: f64,
    margin: f64,
}

/// Go `renderedPage`: the content of a band and its resources.
struct Rendered {
    content: String,
    res: Resources,
    pdf_w: f64,
    pdf_h: f64,
}

/// Go `WriteDocument`: the pages as a PDF.
///
/// A page that panics is left out, and logged. The error is the error of
/// `out`.
pub fn write_document(
    out: &mut dyn std::io::Write,
    pages: &Pages,
    opts: &Options,
) -> Result<(), String> {
    let log = |m: &str| {
        if let Some(f) = &opts.logf {
            f(m);
        }
    };
    let margin = opts.margin_pt.max(0.0);
    let pinned = opts.page_height_pt > 0.0;
    let mut bands = Vec::new();
    for lp in &pages.pages {
        let (pdf_w, pdf_h) = pdf_page_size(lp, opts);
        if !pinned {
            // The layout page is a finished page.
            bands.push(Band {
                page: lp,
                top: 0.0,
                bottom: pdf_h,
                split: false,
                pdf_w,
                pdf_h,
                margin: 0.0,
            });
            continue;
        }
        let (mut m, mut content_h) = (margin, pdf_h - 2.0 * margin);
        if content_h <= 0.0 {
            (m, content_h) = (0.0, pdf_h);
        }
        let cuts = fragment(lp, content_h, &log);
        let split = cuts.len() > 1;
        for (top, bottom) in cuts {
            bands.push(Band {
                page: lp,
                top,
                bottom,
                split,
                pdf_w,
                pdf_h,
                margin: m,
            });
        }
    }
    let blank;
    if bands.is_empty() {
        // One blank page, so that the output is a valid PDF.
        let w = if opts.page_width_pt > 0.0 {
            opts.page_width_pt
        } else {
            612.0
        };
        let h = if pinned { opts.page_height_pt } else { 792.0 };
        blank = Page {
            width_pt: w,
            height_pt: h,
            items: Vec::new(),
        };
        bands.push(Band {
            page: &blank,
            top: 0.0,
            bottom: h,
            split: false,
            pdf_w: w,
            pdf_h: h,
            margin: 0.0,
        });
    }

    // The codes of the glyphs are given in document order before the
    // pages are painted, so that each page uses the same codes.
    let mut embed = FontEmbedder::default();
    for b in &bands {
        for it in &b.page.items {
            if let Item::Glyph(g) = it {
                if let Some(face) = &g.face {
                    embed.use_glyph(face, g.gid, g.runes.as_slice());
                }
            }
        }
    }
    let filtered = bands.iter().any(|b| {
        b.page
            .items
            .iter()
            .any(|it| matches!(it, Item::FilterPush(_)))
    });
    if filtered {
        log("pdfwrite: CSS filter painted UNFILTERED (a PDF writer has no offscreen raster surface to run the pixel math on); the content is present and correctly placed");
    }

    let rendered = render_parallel(&bands, &embed, opts);
    let data = assemble(&rendered, &embed, opts)?;
    out.write_all(&data)
        .map_err(|e| format!("pdfwrite: write: {e}"))
}

/// Go `renderBandsParallel`: the bands on a pool of threads, in band
/// order.
fn render_parallel(
    bands: &[Band<'_>],
    embed: &FontEmbedder,
    opts: &Options,
) -> Vec<Option<Rendered>> {
    let workers = match opts.workers {
        0 => std::thread::available_parallelism().map_or(1, |n| n.get()),
        n => n,
    }
    .min(bands.len());
    let results: Mutex<Vec<Option<Rendered>>> = Mutex::new(bands.iter().map(|_| None).collect());
    let next = AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..workers {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                let Some(b) = bands.get(i) else {
                    break;
                };
                let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    render_band(b, embed, opts)
                }));
                match r {
                    Ok(r) => results.lock().unwrap_or_else(|e| e.into_inner())[i] = Some(r),
                    Err(p) => {
                        if let Some(f) = &opts.logf {
                            let msg = p
                                .downcast_ref::<&str>()
                                .map(|s| (*s).to_string())
                                .or_else(|| p.downcast_ref::<String>().cloned())
                                .unwrap_or_default();
                            f(&format!("pdfwrite: page {i} panicked: {msg}"));
                        }
                    }
                }
            });
        }
    });
    results.into_inner().unwrap_or_else(|e| e.into_inner())
}

/// Go `renderBand`: the band painted with its top at the top of the
/// content area.
///
/// A band of a page that is cut is clipped to its content area, and only
/// the items that touch the band are painted. (Go paints each item of the
/// page on each band, and only the media box clips: the output grows with
/// the bands times the items, and the items next to a cut show again in
/// the margins of the page before and after it. Rule pdf-band-clip.)
fn render_band(b: &Band<'_>, embed: &FontEmbedder, opts: &Options) -> Rendered {
    let mut dev = PageDevice::new(b.pdf_w, b.pdf_h, embed, opts.logf.clone());
    let mat = Matrix::translate(b.margin, b.margin - b.top);
    if b.split && !opts.band_all_items {
        dev.clip_band(b.margin, b.bottom - b.top);
        let page = Page {
            width_pt: b.page.width_pt,
            height_pt: b.page.height_pt,
            items: band_items(&b.page.items, b.top, b.bottom),
        };
        omnidoc_layout_paint::paint_page(&mut dev, &page, mat, None);
    } else {
        omnidoc_layout_paint::paint_page(&mut dev, b.page, mat, None);
    }
    let (content, res) = dev.finish();
    Rendered {
        content,
        res,
        pdf_w: b.pdf_w,
        pdf_h: b.pdf_h,
    }
}

/// Go `assemble`: the fonts one time, then each page with its resources.
fn assemble(
    rendered: &[Option<Rendered>],
    embed: &FontEmbedder,
    opts: &Options,
) -> Result<Vec<u8>, String> {
    let mut w = Writer::default();
    let pages_ref = w.alloc();
    let fonts = embed.emit_all(&mut w);
    let mut kids = Vec::new();
    for rp in rendered.iter().flatten() {
        let mut content = format!("1 0 0 -1 0 {} cm\n", format_real(rp.pdf_h));
        content.push_str(&rp.content);
        let content_ref = w.add_stream(Dict::new(), content.as_bytes());
        let res = resources(&mut w, &rp.res, &fonts);
        let page = w.put1(Obj::Dict(dict([
            ("Type", Obj::name("Page")),
            ("Parent", Obj::Ref(pages_ref)),
            (
                "MediaBox",
                Obj::Array(vec![
                    Obj::Int(0),
                    Obj::Int(0),
                    Obj::Real(rp.pdf_w),
                    Obj::Real(rp.pdf_h),
                ]),
            ),
            ("Contents", Obj::Ref(content_ref)),
            ("Resources", Obj::Dict(res)),
        ])));
        kids.push(Obj::Ref(page));
    }
    let count = kids.len() as i64;
    w.put(
        pages_ref,
        Obj::Dict(dict([
            ("Type", Obj::name("Pages")),
            ("Kids", Obj::Array(kids)),
            ("Count", Obj::Int(count)),
        ])),
    );
    let catalog = w.put1(Obj::Dict(dict([
        ("Type", Obj::name("Catalog")),
        ("Pages", Obj::Ref(pages_ref)),
    ])));
    w.set_root(catalog);
    if !opts.title.is_empty() {
        let info = w.put1(Obj::Dict(dict([(
            "Title",
            Obj::Str(opts.title.as_bytes().to_vec()),
        )])));
        w.set_info(info);
    }
    w.serialize()
}

/// The resource dictionary of a content stream: the fonts, images, forms
/// (each with resources of its own), shadings and graphics states.
///
/// A form has the fonts too, because text in a group is in the form. (Go
/// gives a form no `/Font`, and its text has no font: rule
/// pdf-form-fonts.)
fn resources(w: &mut Writer, res: &Resources, fonts: &Dict) -> Dict {
    let mut out = Dict::new();
    if !fonts.is_empty() {
        out.insert("Font".into(), Obj::Dict(fonts.clone()));
    }
    let mut xobjs = Dict::new();
    for (name, img) in &res.images {
        xobjs.insert(name.clone(), Obj::Ref(embed_image(w, img)));
    }
    for f in &res.forms {
        xobjs.insert(f.name.clone(), Obj::Ref(embed_form(w, f, fonts)));
    }
    if !res.shadings.is_empty() {
        let shadings = res
            .shadings
            .iter()
            .map(|(name, d)| (name.clone(), Obj::Ref(w.put1(Obj::Dict(d.clone())))))
            .collect();
        out.insert("Shading".into(), Obj::Dict(shadings));
    }
    if !res.ext_gstates.is_empty() {
        let mut states = Dict::new();
        for (name, g) in &res.ext_gstates {
            let mut d = g.dict();
            // Go `extGStateDict`: the mask form is a resource of the same
            // content. /BC [0] is a black backdrop, so that outside the
            // form the mask hides.
            if let Some(m) = &g.smask {
                if let Some(form) = xobjs.get(&m.form) {
                    d.insert(
                        "SMask".into(),
                        Obj::Dict(dict([
                            ("S", Obj::name(if m.alpha { "Alpha" } else { "Luminosity" })),
                            ("G", form.clone()),
                            ("BC", Obj::Array(vec![Obj::Int(0)])),
                        ])),
                    );
                }
            }
            states.insert(name.clone(), Obj::Ref(w.put1(Obj::Dict(d))));
        }
        out.insert("ExtGState".into(), Obj::Dict(states));
    }
    if !xobjs.is_empty() {
        out.insert("XObject".into(), Obj::Dict(xobjs));
    }
    out
}

/// Go `embedImage`: an RGB image XObject, with a DeviceGray `/SMask` for
/// the alpha.
fn embed_image(w: &mut Writer, img: &EncodedImage) -> Ref {
    let base = |cs: &str| {
        dict([
            ("Type", Obj::name("XObject")),
            ("Subtype", Obj::name("Image")),
            ("Width", Obj::Int(i64::from(img.width))),
            ("Height", Obj::Int(i64::from(img.height))),
            ("ColorSpace", Obj::name(cs)),
            ("BitsPerComponent", Obj::Int(8)),
        ])
    };
    let mut d = base("DeviceRGB");
    if let Some(alpha) = &img.alpha {
        let smask = w.add_zlib_stream(base("DeviceGray"), alpha.clone());
        d.insert("SMask".into(), Obj::Ref(smask));
    }
    w.add_zlib_stream(d, img.rgb.clone())
}

/// Go `embedForm`: a Form XObject that is a transparency group, with its
/// own resources (a form does not take the resources of the page).
fn embed_form(w: &mut Writer, f: &PendingForm, fonts: &Dict) -> Ref {
    let res = resources(w, &f.res, fonts);
    let d = dict([
        ("Type", Obj::name("XObject")),
        ("Subtype", Obj::name("Form")),
        (
            "BBox",
            Obj::Array(f.bbox.iter().map(|&v| Obj::Real(v)).collect()),
        ),
        (
            "Group",
            Obj::Dict(dict([
                ("S", Obj::name("Transparency")),
                ("CS", Obj::name(f.color_space)),
                ("I", Obj::Bool(true)),
            ])),
        ),
        ("Resources", Obj::Dict(res)),
    ]);
    w.add_stream(d, f.content.as_bytes())
}

/// Go `pdfPageSize`: the set size for each axis, else the size of the
/// layout page, else US Letter.
fn pdf_page_size(lp: &Page, o: &Options) -> (f64, f64) {
    let pick = |set: f64, own: f64, letter: f64| {
        if set > 0.0 {
            set
        } else if own > 0.0 {
            own
        } else {
            letter
        }
    };
    (
        pick(o.page_width_pt, lp.width_pt, 612.0),
        pick(o.page_height_pt, lp.height_pt, 792.0),
    )
}

/// Go `fragment`: the bands of a layout page, at most `content_h` tall,
/// cut between items. An item taller than a band overflows (logged).
fn fragment(lp: &Page, content_h: f64, log: &dyn Fn(&str)) -> Vec<(f64, f64)> {
    let mut total = lp.height_pt;
    if total <= 0.0 {
        total = items_extent(lp);
    }
    if total <= content_h || content_h <= 0.0 {
        return vec![(0.0, total.max(content_h))];
    }
    let intervals = item_intervals(lp);
    let mut bands = Vec::new();
    let mut top = 0.0;
    while top < total - 1e-6 {
        let target = top + content_h;
        if target >= total {
            bands.push((top, total));
            break;
        }
        let cut = straddle_safe_cut(&intervals, top, target, log);
        bands.push((top, cut));
        top = cut;
    }
    if bands.is_empty() {
        bands.push((0.0, total));
    }
    bands
}

/// The items of a page that can paint in the band `[top, bottom]`. An item
/// with no extent (a clip, a transform, a filter, and their ends) is kept,
/// and so is each item in a transform, which can move it. A glyph can paint
/// one em below its baseline and above its em box.
fn band_items(items: &[Item], top: f64, bottom: f64) -> Vec<Item> {
    const PAD: f64 = 2.0;
    let mut depth = 0usize;
    let mut out = Vec::new();
    for it in items {
        match it {
            Item::TransformPush(_) => depth += 1,
            Item::TransformPop => depth = depth.saturating_sub(1),
            _ => {}
        }
        let keep = depth > 0
            || match (it, extent(it)) {
                (Item::Glyph(g), Some((t, b))) => t - g.size_pt < bottom && b + g.size_pt > top,
                (_, Some((t, b))) => t - PAD < bottom && b + PAD > top,
                (_, None) => true,
            };
        if keep {
            out.push(it.clone());
        }
    }
    out
}

/// Go `itemIntervals`: the vertical extent of each item.
fn item_intervals(lp: &Page) -> Vec<(f64, f64)> {
    lp.items.iter().filter_map(extent).collect()
}

/// The vertical extent of an item; `None` for an item with no extent.
fn extent(it: &Item) -> Option<(f64, f64)> {
    match it {
        // The ink of a glyph is above its baseline.
        Item::Glyph(g) => Some((g.y_pt - g.size_pt, g.y_pt)),
        Item::Rule(r) | Item::Background(r) => Some((r.y_pt, r.y_pt + r.h_pt)),
        Item::Border(b) => Some((b.y_pt, b.y_pt + b.h_pt)),
        Item::Image(i) => Some((i.y_pt, i.y_pt + i.h_pt)),
        Item::BackgroundImage(b) => Some((b.clip_y, b.clip_y + b.clip_h)),
        Item::Vector(v) => Some((v.y_pt, v.y_pt + v.h_pt)),
        // The box of the shadow and its offset, spread shape; the blur
        // does not paint in a PDF.
        Item::Shadow(s) => Some((
            s.y_pt.min(s.y_pt + s.offset_y - s.spread),
            (s.y_pt + s.h_pt).max(s.y_pt + s.h_pt + s.offset_y + s.spread),
        )),
        _ => None,
    }
}

/// Go `straddleSafeCut`: the target moved up above an item that it would
/// cut. An item that is taller than a band stays cut (logged).
fn straddle_safe_cut(intervals: &[(f64, f64)], top: f64, target: f64, log: &dyn Fn(&str)) -> f64 {
    let mut cut = target;
    for &(it_top, it_bottom) in intervals {
        if it_top < cut && it_bottom > cut {
            if it_top > top {
                cut = it_top;
            } else {
                log("pdfwrite: content taller than the page height; it overflows the page");
            }
        }
    }
    if cut <= top {
        cut = target;
    }
    cut
}

/// Go `itemsExtent`: the lowest edge of the items.
fn items_extent(lp: &Page) -> f64 {
    lp.items
        .iter()
        .map(|it| match it {
            Item::Glyph(g) => g.y_pt,
            Item::Rule(r) | Item::Background(r) => r.y_pt + r.h_pt,
            Item::Border(b) => b.y_pt + b.h_pt,
            Item::Image(i) => i.y_pt + i.h_pt,
            Item::BackgroundImage(b) => b.clip_y + b.clip_h,
            Item::Vector(v) => v.y_pt + v.h_pt,
            Item::Shadow(s) => (s.y_pt + s.h_pt).max(s.y_pt + s.h_pt + s.offset_y + s.spread),
            _ => 0.0,
        })
        .fold(0.0, |m: f64, y| if y > m { y } else { m })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::{ExtGState, SoftMask};
    use omnidoc_layout::RuleItem;
    use std::sync::Arc;

    fn rule(y: f64, h: f64) -> Item {
        Item::Rule(RuleItem {
            y_pt: y,
            h_pt: h,
            w_pt: 10.0,
            ..RuleItem::default()
        })
    }

    #[test]
    fn fragment_cuts_above_a_straddling_item() {
        let page = Page {
            width_pt: 100.0,
            height_pt: 250.0,
            items: vec![rule(90.0, 20.0)],
        };
        let b = fragment(&page, 100.0, &|_| {});
        assert_eq!(b, vec![(0.0, 90.0), (90.0, 190.0), (190.0, 250.0)]);
    }

    #[test]
    fn tall_item_overflows_and_is_logged() {
        let page = Page {
            width_pt: 100.0,
            height_pt: 300.0,
            items: vec![rule(0.0, 250.0)],
        };
        let logs = std::cell::RefCell::new(0);
        let b = fragment(&page, 100.0, &|_| *logs.borrow_mut() += 1);
        assert_eq!(b[0], (0.0, 100.0));
        assert!(*logs.borrow() > 0);
    }

    #[test]
    fn band_items_keep_what_touches_the_band() {
        let items = vec![
            rule(0.0, 10.0),
            Item::ClipPop,
            rule(100.0, 10.0),
            Item::TransformPush(Matrix::IDENTITY),
            rule(500.0, 10.0),
            Item::TransformPop,
            rule(500.0, 10.0),
        ];
        let kept = band_items(&items, 95.0, 200.0);
        assert_eq!(kept.len(), 5);
        assert!(matches!(kept[0], Item::ClipPop));
        assert!(matches!(kept[2], Item::TransformPush(_)));
    }

    #[test]
    fn cut_page_is_clipped_to_each_band() {
        let page = Page {
            width_pt: 100.0,
            height_pt: 250.0,
            items: vec![rule(10.0, 10.0), rule(150.0, 10.0)],
        };
        let pages = Pages {
            pages: vec![page],
            ..Pages::default()
        };
        let opts = Options {
            page_height_pt: 100.0,
            ..Options::default()
        };
        let embed = FontEmbedder::default();
        let bands = [(0.0, 100.0), (100.0, 200.0)];
        for (top, bottom) in bands {
            let b = Band {
                page: &pages.pages[0],
                top,
                bottom,
                split: true,
                pdf_w: 100.0,
                pdf_h: 100.0,
                margin: 0.0,
            };
            let r = render_band(&b, &embed, &opts);
            assert!(r.content.starts_with("q\n0 0 100 100 re\nW n\n"));
            // One rule in each band.
            assert_eq!(r.content.matches("\nf\n").count(), 1);
        }
    }

    #[test]
    fn blank_page_has_the_pinned_height() {
        let opts = Options {
            page_height_pt: 100.0,
            ..Options::default()
        };
        let mut out = Vec::new();
        write_document(&mut out, &Pages::default(), &opts).unwrap();
        let s = String::from_utf8_lossy(&out);
        assert!(s.contains("/MediaBox [0 0 612 100]"), "{s}");
    }

    #[test]
    fn alpha_soft_mask_reads_alpha() {
        let res = Resources {
            forms: vec![PendingForm {
                name: "Fm0".into(),
                content: String::new(),
                bbox: [0.0, 0.0, 1.0, 1.0],
                color_space: "DeviceRGB",
                res: Resources::default(),
            }],
            ext_gstates: vec![(
                "GS0".into(),
                ExtGState {
                    smask: Some(SoftMask {
                        form: "Fm0".into(),
                        alpha: true,
                    }),
                    ..ExtGState::default()
                },
            )],
            ..Resources::default()
        };
        let mut w = Writer::default();
        resources(&mut w, &res, &Dict::new());
        let root = w.put1(Obj::Dict(Dict::new()));
        w.set_root(root);
        let s = String::from_utf8_lossy(&w.serialize().unwrap()).into_owned();
        assert!(s.contains("/S /Alpha"), "{s}");
    }

    #[test]
    fn filter_is_logged() {
        let page = Page {
            width_pt: 10.0,
            height_pt: 10.0,
            items: vec![Item::FilterPush(Default::default()), Item::FilterPop],
        };
        let pages = Pages {
            pages: vec![page],
            ..Pages::default()
        };
        let lines = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let l = lines.clone();
        let opts = Options {
            logf: Some(Arc::new(move |m: &str| l.lock().unwrap().push(m.into()))),
            ..Options::default()
        };
        write_document(&mut Vec::new(), &pages, &opts).unwrap();
        assert!(lines
            .lock()
            .unwrap()
            .iter()
            .any(|m| m.contains("UNFILTERED")));
    }

    #[test]
    fn empty_document_is_one_blank_page() {
        let mut out = Vec::new();
        write_document(&mut out, &Pages::default(), &Options::default()).unwrap();
        let s = String::from_utf8_lossy(&out);
        assert!(s.contains("/Count 1"));
        assert!(s.contains("/MediaBox [0 0 612 792]"));
        assert!(s.ends_with("%%EOF\n"));
    }

    #[test]
    fn title_is_escaped() {
        let mut out = Vec::new();
        let opts = Options {
            title: "a(b)".into(),
            ..Options::default()
        };
        write_document(&mut out, &Pages::default(), &opts).unwrap();
        assert!(String::from_utf8_lossy(&out).contains("/Title (a\\(b\\))"));
    }
}
