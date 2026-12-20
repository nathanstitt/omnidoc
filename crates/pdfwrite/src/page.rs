//! The document: pages cut into bands, painted in parallel, and assembled
//! into one file.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};

use omnidoc_layout::{Item, Page, Pages};
use omnidoc_render::Matrix;

use crate::device::{content_hash, EncodedImage, GlyphImages, PageDevice, PendingForm, Resources};
use crate::font::FontEmbedder;
use crate::object::{dict, format_real, Dict, Obj, Ref, Writer};
use crate::{Error, Options};

/// A vertical slice of a layout page on one PDF page.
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

/// The content of a band and its resources.
struct Rendered {
    /// The content stream, with the matrix that flips the page into PDF
    /// space, compressed (zlib) by the painter thread.
    content: Vec<u8>,
    res: Resources,
    pdf_w: f64,
    pdf_h: f64,
}

/// Writes the pages as a PDF to `out`.
///
/// A page that panics is left out, and logged. The error is the error of
/// `out`.
pub fn write_document(
    out: &mut dyn std::io::Write,
    pages: &Pages,
    opts: &Options,
) -> Result<(), Error> {
    let margin = opts.margin_pt.max(0.0);
    let pinned = set_size(opts.page_height_pt);
    let mut bands = Vec::new();
    for lp in &pages.pages {
        let (pdf_w, pdf_h) = pdf_page_size(lp, opts);
        if pinned.is_none() {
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
        let cuts = fragment(lp, content_h);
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
        let w = set_size(opts.page_width_pt).unwrap_or(612.0);
        let h = pinned.unwrap_or(792.0);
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
        tracing::warn!("pdfwrite: CSS filter painted UNFILTERED (a PDF writer has no offscreen raster surface to run the pixel math on); the content is present and correctly placed");
    }

    let mut w = Writer::new(out);
    let pages_ref = w.alloc();
    let fonts = embed.emit_all(&mut w);
    let kids = render_and_write(&bands, &embed, opts, &mut w, pages_ref, &fonts);
    finish(w, pages_ref, kids, opts)
}

/// The state that the painters and the writer share.
struct Queue {
    /// The band results that are not written yet: `None` while a band is
    /// painted, `Some(None)` for a band that panicked.
    results: Vec<Option<Option<Rendered>>>,
    /// The bands written so far.
    written: usize,
    /// The output failed: the painters stop.
    stop: bool,
}

/// Paints the bands on a pool of threads, and writes each page to `w` in
/// band order as soon as it is painted; the page objects, in order. A band
/// that panics is left out.
///
/// A painter does not start a band more than `2 * workers` bands ahead of
/// the writer, so the pages that wait in memory are bounded, not the whole
/// document.
fn render_and_write(
    bands: &[Band<'_>],
    embed: &FontEmbedder,
    opts: &Options,
    w: &mut Writer<'_>,
    pages_ref: Ref,
    fonts: &Dict,
) -> Vec<Obj> {
    let workers = opts
        .workers
        .or_else(|| std::thread::available_parallelism().ok())
        .map_or(1, |n| n.get())
        .min(bands.len());
    let window = 2 * workers.max(1);
    let queue = Mutex::new(Queue {
        results: bands.iter().map(|_| None).collect(),
        written: 0,
        stop: false,
    });
    let ready = Condvar::new();
    let lock = || queue.lock().unwrap_or_else(|e| e.into_inner());
    let next = AtomicUsize::new(0);
    let trace = omnidoc_render::TraceContext::capture();
    let mut kids = Vec::new();
    let mut images = ImageObjects::default();
    let glyph_images = GlyphImages::default();
    std::thread::scope(|s| {
        for _ in 0..workers {
            s.spawn(|| {
                trace.run(|| loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(b) = bands.get(i) else {
                        break;
                    };
                    {
                        let mut q = lock();
                        while i >= q.written + window && !q.stop {
                            q = ready.wait(q).unwrap_or_else(|e| e.into_inner());
                        }
                        if q.stop {
                            break;
                        }
                    }
                    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        render_band(b, embed, &glyph_images)
                    }));
                    let r = match r {
                        Ok(r) => Some(r),
                        Err(p) => {
                            let msg = p
                                .downcast_ref::<&str>()
                                .map(|s| (*s).to_string())
                                .or_else(|| p.downcast_ref::<String>().cloned())
                                .unwrap_or_default();
                            tracing::warn!("pdfwrite: page {i} panicked: {msg}");
                            None
                        }
                    };
                    lock().results[i] = Some(r);
                    ready.notify_all();
                })
            });
        }
        for i in 0..bands.len() {
            let r = {
                let mut q = lock();
                loop {
                    if let Some(r) = q.results[i].take() {
                        q.written = i + 1;
                        break r;
                    }
                    q = ready.wait(q).unwrap_or_else(|e| e.into_inner());
                }
            };
            ready.notify_all();
            if let Some(rp) = r {
                kids.push(Obj::Ref(write_page(w, &rp, pages_ref, fonts, &mut images)));
            }
            if w.failed() {
                lock().stop = true;
                ready.notify_all();
                break;
            }
        }
    });
    kids
}

/// Paints the band with its top at the top of the content area.
///
/// A band of a page that is cut is clipped to its content area, and only
/// the items that touch the band are painted. So the output does not grow
/// with the bands times the items, and the items next to a cut do not show
/// again in the margins of the pages before and after it (rule
/// pdf-band-clip).
fn render_band(b: &Band<'_>, embed: &FontEmbedder, glyph_images: &GlyphImages) -> Rendered {
    let mut dev = PageDevice::new(b.pdf_w, b.pdf_h, embed).with_glyph_images(glyph_images);
    let mat = Matrix::translate(b.margin, b.margin - b.top);
    if b.split {
        dev.clip_band(b.margin, b.bottom - b.top);
        let page = Page {
            width_pt: b.page.width_pt,
            height_pt: b.page.height_pt,
            items: band_items(&b.page.items, b.top, b.bottom),
        };
        omnidoc_layout_paint::paint_page(&mut dev, &page, mat);
    } else {
        omnidoc_layout_paint::paint_page(&mut dev, b.page, mat);
    }
    let (body, res) = dev.finish();
    let mut content = format!("1 0 0 -1 0 {} cm\n", format_real(b.pdf_h));
    content.push_str(&body);
    drop(body);
    Rendered {
        content: miniz_oxide::deflate::compress_to_vec_zlib(content.as_bytes(), 6),
        res,
        pdf_w: b.pdf_w,
        pdf_h: b.pdf_h,
    }
}

/// Writes one page: its content stream, its resources and the page object.
fn write_page(
    w: &mut Writer<'_>,
    rp: &Rendered,
    pages_ref: Ref,
    fonts: &Dict,
    images: &mut ImageObjects,
) -> Ref {
    let content_ref = w.add_zlib_stream(Dict::new(), &rp.content);
    let res = resources(w, &rp.res, fonts, images);
    w.put1(Obj::Dict(dict([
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
    ])))
}

/// Writes the page tree, the catalog and the information, then the
/// cross-reference table.
fn finish(mut w: Writer<'_>, pages_ref: Ref, kids: Vec<Obj>, opts: &Options) -> Result<(), Error> {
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
    if let Some(title) = &opts.title {
        let info = w.put1(Obj::Dict(dict([(
            "Title",
            Obj::Str(title.as_bytes().to_vec()),
        )])));
        w.set_info(info);
    }
    w.finish()
}

/// The resource dictionary of a content stream: the fonts, images, forms
/// (each with resources of its own), shadings and graphics states.
///
/// A form has the fonts too, because text in a group is in the form (rule
/// pdf-form-fonts).
fn resources(w: &mut Writer, res: &Resources, fonts: &Dict, images: &mut ImageObjects) -> Dict {
    let mut out = Dict::new();
    if !fonts.is_empty() {
        out.insert("Font".into(), Obj::Dict(fonts.clone()));
    }
    let mut xobjs = Dict::new();
    for (name, img) in &res.images {
        xobjs.insert(name.clone(), Obj::Ref(images.embed(w, img)));
    }
    for f in &res.forms {
        xobjs.insert(f.name.clone(), Obj::Ref(embed_form(w, f, fonts, images)));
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
            // The mask form is a resource of the same content. /BC [0] is a
            // black backdrop, so that outside the form the mask hides.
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

/// The most bytes of encoded images that [`ImageObjects`] keeps to find
/// an equal image again. A colour glyph is a few kilobytes, so this holds
/// thousands of distinct emoji; a document of more distinct images writes
/// the later ones again for each page, as each page did before.
const IMAGE_OBJECTS_BUDGET: usize = 32 << 20;

/// The image objects of the document, by content. A colour glyph (an
/// emoji) is an image, and the same glyph on each page is one object.
#[derive(Default)]
struct ImageObjects {
    by_hash: HashMap<u64, Vec<(Arc<EncodedImage>, Ref)>>,
    held: usize,
}

impl ImageObjects {
    /// The object of an image: the object of an equal image written
    /// before, else a new one.
    fn embed(&mut self, w: &mut Writer, img: &Arc<EncodedImage>) -> Ref {
        let key = content_hash(img);
        if let Some((_, r)) = self
            .by_hash
            .get(&key)
            .and_then(|v| v.iter().find(|(e, _)| e == img))
        {
            return *r;
        }
        let r = embed_image(w, img);
        let size = img.rgb.len() + img.alpha.as_ref().map_or(0, Vec::len);
        if self.held + size <= IMAGE_OBJECTS_BUDGET {
            self.held += size;
            self.by_hash.entry(key).or_default().push((img.clone(), r));
        }
        r
    }
}

/// Writes an RGB image XObject, with a DeviceGray `/SMask` for the alpha.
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
        let smask = w.add_zlib_stream(base("DeviceGray"), alpha);
        d.insert("SMask".into(), Obj::Ref(smask));
    }
    w.add_zlib_stream(d, &img.rgb)
}

/// Writes a Form XObject that is a transparency group, with its own
/// resources (a form does not take the resources of the page).
fn embed_form(w: &mut Writer, f: &PendingForm, fonts: &Dict, images: &mut ImageObjects) -> Ref {
    let res = resources(w, &f.res, fonts, images);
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

/// The PDF page size: the set size for each axis, else the size of the
/// layout page, else US Letter.
fn pdf_page_size(lp: &Page, o: &Options) -> (f64, f64) {
    let pick = |set: Option<f64>, own: f64, letter: f64| {
        set_size(set)
            .or_else(|| set_size(Some(own)))
            .unwrap_or(letter)
    };
    (
        pick(o.page_width_pt, lp.width_pt, 612.0),
        pick(o.page_height_pt, lp.height_pt, 792.0),
    )
}

/// A page size that is set and above 0; another value is ignored.
fn set_size(v: Option<f64>) -> Option<f64> {
    v.filter(|&v| v > 0.0)
}

/// The bands of a layout page, at most `content_h` tall, cut between
/// items. An item taller than a band overflows (logged).
fn fragment(lp: &Page, content_h: f64) -> Vec<(f64, f64)> {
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
        let cut = straddle_safe_cut(&intervals, top, target);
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

/// The vertical extent of each item that has one.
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

/// The cut at `target`, moved up above an item that it would cut. An item
/// that is taller than a band stays cut (logged).
fn straddle_safe_cut(intervals: &[(f64, f64)], top: f64, target: f64) -> f64 {
    let mut cut = target;
    for &(it_top, it_bottom) in intervals {
        if it_top < cut && it_bottom > cut {
            if it_top > top {
                cut = it_top;
            } else {
                tracing::warn!(
                    "pdfwrite: content taller than the page height; it overflows the page"
                );
            }
        }
    }
    if cut <= top {
        cut = target;
    }
    cut
}

/// The lowest edge of the items.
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

    /// The streams of a PDF, inflated.
    fn inflated_streams(pdf: &[u8]) -> Vec<String> {
        let mut out = Vec::new();
        let mut rest = pdf;
        while let Some(at) = rest.windows(7).position(|w| w == b"stream\n") {
            let body = &rest[at + 7..];
            let end = body
                .windows(10)
                .position(|w| w == b"\nendstream")
                .unwrap_or(body.len());
            if let Ok(data) = miniz_oxide::inflate::decompress_to_vec_zlib(&body[..end]) {
                out.push(String::from_utf8_lossy(&data).into_owned());
            }
            rest = body.get(end + 10..).unwrap_or_default();
        }
        out
    }

    // A colour glyph (layers or an image) is also text that is not seen
    // (render mode 3), and the ToUnicode map gives its whole cluster: a
    // ZWJ sequence, a flag and a skin tone are each one glyph of several
    // code points. A face with only bitmaps (CBDT) is embedded with empty
    // glyphs for that.
    #[test]
    fn colour_glyph_cluster_is_text() {
        let clusters = [
            "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}",
            "\u{1F1EF}\u{1F1F5}",
            "\u{1F44D}\u{1F3FD}",
        ];
        for font in [
            &include_bytes!("../../../testdata/gen/fonts/NotoColorEmoji-COLRv1.ttf")[..],
            &include_bytes!("../../../testdata/gen/fonts/NotoColorEmoji-CBDT.ttf")[..],
        ] {
            let face = std::sync::Arc::new(omnidoc_font::Face::load_sfnt(font).unwrap());
            let gids: Vec<u16> = ['\u{1F600}', '\u{1F389}', '\u{1F44D}']
                .iter()
                .map(|&r| u16::try_from(face.gid(u32::from(r)).unwrap()).unwrap())
                .collect();
            let items = clusters
                .iter()
                .zip(&gids)
                .enumerate()
                .map(|(i, (text, &gid))| {
                    Item::Glyph(omnidoc_layout::GlyphItem {
                        outline: None,
                        x_pt: 10.0 + 30.0 * i as f64,
                        y_pt: 40.0,
                        size_pt: 24.0,
                        color: omnidoc_render::Rgba8::new(0, 0, 0, 255),
                        face: Some(face.clone()),
                        gid,
                        runes: text.chars().collect(),
                        rotate: 0.0,
                    })
                })
                .collect();
            let pages = Pages {
                pages: vec![Page {
                    width_pt: 200.0,
                    height_pt: 100.0,
                    items,
                }],
                ..Pages::default()
            };
            let mut out = Vec::new();
            write_document(&mut out, &pages, &Options::default()).unwrap();
            let streams = inflated_streams(&out);
            let content = streams.iter().find(|s| s.contains(" cm\n")).unwrap();
            assert_eq!(content.matches("3 Tr").count(), 3, "{content}");
            let cmap = streams.iter().find(|s| s.contains("beginbfchar")).unwrap();
            for (text, gid) in clusters.iter().zip(&gids) {
                let utf16: String = text.encode_utf16().map(|u| format!("{u:04X}")).collect();
                assert!(cmap.contains(&format!("<{gid:04X}> <{utf16}>")), "{cmap}");
            }
        }
    }

    // A colour glyph is an image. The same emoji 50 times on each of two
    // pages is one image object in the file, not one for each glyph.
    #[test]
    fn same_colour_glyph_is_one_image() {
        let font = include_bytes!("../../../testdata/gen/fonts/NotoColorEmoji-CBDT.ttf");
        let face = std::sync::Arc::new(omnidoc_font::Face::load_sfnt(font).unwrap());
        let (r, gid) = ('\u{1F300}'..='\u{1FAFF}')
            .find_map(|r| {
                let gid = u16::try_from(face.gid(u32::from(r))?).ok()?;
                face.color_bitmap_for(gid, 16.0).map(|_| (r, gid))
            })
            .unwrap();
        let glyph = |i: usize| {
            Item::Glyph(omnidoc_layout::GlyphItem {
                outline: None,
                x_pt: 10.0 + 16.0 * (i % 10) as f64,
                y_pt: 20.0 + 20.0 * (i / 10) as f64,
                size_pt: 16.0,
                color: omnidoc_render::Rgba8::new(0, 0, 0, 255),
                face: Some(face.clone()),
                gid,
                runes: std::iter::once(r).collect(),
                rotate: 0.0,
            })
        };
        let page = || Page {
            width_pt: 200.0,
            height_pt: 200.0,
            items: (0..50).map(glyph).collect(),
        };
        let pages = Pages {
            pages: vec![page(), page()],
            ..Pages::default()
        };
        let mut out = Vec::new();
        write_document(&mut out, &pages, &Options::default()).unwrap();
        let s = String::from_utf8_lossy(&out);
        assert_eq!(s.matches("/ColorSpace /DeviceRGB").count(), 1);
    }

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
        let b = fragment(&page, 100.0);
        assert_eq!(b, vec![(0.0, 90.0), (90.0, 190.0), (190.0, 250.0)]);
    }

    #[test]
    fn tall_item_overflows_and_is_logged() {
        let page = Page {
            width_pt: 100.0,
            height_pt: 300.0,
            items: vec![rule(0.0, 250.0)],
        };
        let (b, logs) = omnidoc_testlog::capture(|| fragment(&page, 100.0));
        assert_eq!(b[0], (0.0, 100.0));
        assert!(!logs.is_empty());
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
            let r = render_band(&b, &embed, &GlyphImages::default());
            let data = miniz_oxide::inflate::decompress_to_vec_zlib(&r.content).unwrap();
            let content = String::from_utf8(data).unwrap();
            assert!(content.starts_with("1 0 0 -1 0 100 cm\nq\n0 0 100 100 re\nW n\n"));
            // One rule in each band.
            assert_eq!(content.matches("\nf\n").count(), 1);
        }
    }

    #[test]
    fn blank_page_has_the_pinned_height() {
        let opts = Options {
            page_height_pt: Some(100.0),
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
        let mut out = Vec::new();
        let mut w = Writer::new(&mut out);
        resources(&mut w, &res, &Dict::new(), &mut ImageObjects::default());
        let root = w.put1(Obj::Dict(Dict::new()));
        w.set_root(root);
        w.finish().unwrap();
        let s = String::from_utf8_lossy(&out).into_owned();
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
        let lines = omnidoc_testlog::lines(|| {
            write_document(&mut Vec::new(), &pages, &Options::default()).unwrap()
        });
        assert!(lines.iter().any(|m| m.contains("UNFILTERED")));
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
    fn pages_are_written_in_order() {
        let pages = Pages {
            pages: (1..=40)
                .map(|h| Page {
                    width_pt: 50.0,
                    height_pt: f64::from(h),
                    items: vec![rule(0.0, 1.0)],
                })
                .collect(),
            ..Pages::default()
        };
        let opts = Options {
            workers: std::num::NonZeroUsize::new(3),
            ..Options::default()
        };
        let mut out = Vec::new();
        write_document(&mut out, &pages, &opts).unwrap();
        let s = String::from_utf8_lossy(&out);
        assert!(s.contains("/Count 40"));
        let mut at = 0;
        for h in 1..=40 {
            let found = s[at..].find(&format!("/MediaBox [0 0 50 {h}]"));
            at += found.unwrap_or_else(|| panic!("page {h} out of order"));
        }
    }

    #[test]
    fn output_error_is_the_error() {
        struct Full;
        impl std::io::Write for Full {
            fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
                Err(std::io::Error::other("full"))
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let pages = Pages {
            pages: vec![Page::default(); 30],
            ..Pages::default()
        };
        let r = write_document(&mut Full, &pages, &Options::default());
        assert!(matches!(r, Err(Error::Write(_))));
    }

    #[test]
    fn title_is_escaped() {
        let mut out = Vec::new();
        let opts = Options {
            title: Some("a(b)".into()),
            ..Options::default()
        };
        write_document(&mut out, &Pages::default(), &opts).unwrap();
        assert!(String::from_utf8_lossy(&out).contains("/Title (a\\(b\\))"));
    }
}
