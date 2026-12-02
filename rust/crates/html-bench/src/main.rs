//! Times the HTML pipeline on one document, as the dashboard of the
//! embedded target uses it: one page of a fixed size for each frame.
//!
//!     html-bench <file.html> [--size WxH] [--iters N] [--png out.png] [--by-kind]
//!
//! Linked resources (fonts, images, stylesheets) are read from the
//! directory of the file. The times are the median of the iterations.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use omnidoc_css::Media;
use omnidoc_html::Document;
use omnidoc_layout::{Item, Page};
use omnidoc_layout_css::{build, propagate_canvas_background, Engine, PagedConfig};
use omnidoc_layout_font::{FaceCache, OsFontProvider};
use omnidoc_layout_paint::paint_page;
use omnidoc_raster::RasterDevice;
use omnidoc_render::{Matrix, Rgba8};
use omnidoc_resource::{DirLoader, ResourceLoader};

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

fn main() -> Result<(), String> {
    let mut args = std::env::args().skip(1);
    let (mut file, mut size, mut iters, mut png_out, mut by_kind) =
        (None, (1920u32, 480u32), 9usize, None, false);
    while let Some(a) = args.next() {
        let mut value = |name: &str| args.next().ok_or(format!("{name} needs a value"));
        match a.as_str() {
            "--size" => {
                let v = value("--size")?;
                let (w, h) = v.split_once('x').ok_or("--size is WxH")?;
                size = (
                    w.parse().map_err(|_| "--size is WxH")?,
                    h.parse().map_err(|_| "--size is WxH")?,
                );
            }
            "--iters" => {
                iters = value("--iters")?
                    .parse()
                    .map_err(|e| format!("--iters: {e}"))?
            }
            "--png" => png_out = Some(PathBuf::from(value("--png")?)),
            "--by-kind" => by_kind = true,
            _ => file = Some(PathBuf::from(a)),
        }
    }
    let file =
        file.ok_or("usage: html-bench <file.html> [--size WxH] [--iters N] [--png out.png]")?;
    let src = std::fs::read(&file).map_err(|e| format!("{}: {e}", file.display()))?;
    let base = file.parent().map(PathBuf::from).unwrap_or_default();
    let loader: Arc<dyn ResourceLoader> = Arc::new(DirLoader { base });

    let mut times: [Vec<f64>; 5] = Default::default();
    let mut unported = Vec::new();
    let mut last = None;
    let mut last_page: Option<Page> = None;
    for _ in 0..iters.max(1) {
        let t0 = Instant::now();
        let doc = Document::parse(&src).map_err(|e| e.to_string())?;
        let t1 = Instant::now();
        let mut tree = build(&doc, Some(&*loader), Media::Screen, None);
        let canvas = propagate_canvas_background(&mut tree.root);
        let t2 = Instant::now();
        // The fonts of the document are loaded for each frame, as in Go.
        let faces = Arc::new(FaceCache::with_fonts(
            &tree.faces,
            Some(loader.clone()),
            Some(Arc::new(OsFontProvider::new())),
            None,
        ));
        let mut engine = Engine::new(faces, Some(&*loader), None);
        engine.set_author_sheets(tree.author_sheets.clone());
        let cfg = PagedConfig {
            paged: true,
            fallback_w: f64::from(size.0),
            fallback_h: f64::from(size.1),
            explicit_size: true,
            pages: tree.pages.clone(),
            running: Some(&tree.running),
        };
        let pages = engine.layout_paged_doc(&tree.root, &cfg);
        let t3 = Instant::now();
        let background = if canvas.a == 0 {
            Rgba8::new(255, 255, 255, 255)
        } else {
            canvas
        };
        let mut dev = RasterDevice::new(size.0, size.1, background).ok_or("bad size")?;
        paint_page(&mut dev, &pages.pages[0], Matrix::IDENTITY, None);
        let image = dev.finish();
        let t4 = Instant::now();
        let ms = |a: Instant, b: Instant| (b - a).as_secs_f64() * 1000.0;
        for (slot, v) in
            times
                .iter_mut()
                .zip([ms(t0, t1), ms(t1, t2), ms(t2, t3), ms(t3, t4), ms(t0, t4)])
        {
            slot.push(v);
        }
        unported = engine.unported.clone();
        last = Some((image, pages.pages.len(), pages.pages[0].items.len()));
        last_page = pages.pages.into_iter().next();
    }
    let (image, page_count, items) = last.expect("one iteration");
    let [parse, boxes, layout, raster, total] = times.map(median);
    println!(
        "{}: {}x{}, {page_count} pages, {items} items on page 1",
        file.display(),
        size.0,
        size.1
    );
    println!("parse {parse:.2} ms | boxes {boxes:.2} ms | layout {layout:.2} ms | paint+raster {raster:.2} ms | total {total:.2} ms");
    if !unported.is_empty() {
        println!("not ported, not drawn: {unported:?}");
    }
    if by_kind {
        // The time of each kind of item alone (with the clips, transforms
        // and filters around it), to find what is slow.
        let page = last_page.expect("one iteration");
        let structural = |it: &Item| {
            matches!(
                it,
                Item::ClipPush(_) | Item::ClipPop | Item::TransformPush(_) | Item::TransformPop
            )
        };
        type Kind = (&'static str, fn(&Item) -> bool);
        let kinds: [Kind; 8] = [
            ("glyph", |it| matches!(it, Item::Glyph(_))),
            ("rule+background", |it| {
                matches!(it, Item::Rule(_) | Item::Background(_))
            }),
            ("border", |it| matches!(it, Item::Border(_))),
            ("image", |it| matches!(it, Item::Image(_))),
            ("background image/gradient", |it| {
                matches!(it, Item::BackgroundImage(_))
            }),
            ("shadow", |it| matches!(it, Item::Shadow(_))),
            ("filter (with its content)", |it| {
                matches!(it, Item::FilterPush(_) | Item::FilterPop)
            }),
            ("clips only", |_| false),
        ];
        for (name, keep) in kinds {
            let filter_kind = name.starts_with("filter");
            let mut depth = 0usize;
            let items: Vec<Item> = page
                .items
                .iter()
                .filter(|it| {
                    // The content of a filter counts for the filter.
                    if matches!(it, Item::FilterPush(_)) {
                        depth += 1;
                        return filter_kind;
                    }
                    if matches!(it, Item::FilterPop) {
                        depth -= 1;
                        return filter_kind;
                    }
                    if filter_kind {
                        return depth > 0;
                    }
                    depth == 0 && (structural(it) || keep(it))
                })
                .cloned()
                .collect();
            let count = items.iter().filter(|it| !structural(it)).count();
            let subset = Page {
                width_pt: page.width_pt,
                height_pt: page.height_pt,
                items,
            };
            let runs: Vec<f64> = (0..iters.max(1))
                .map(|_| {
                    let t = Instant::now();
                    let mut dev = RasterDevice::new(size.0, size.1, Rgba8::new(255, 255, 255, 255))
                        .expect("size");
                    paint_page(&mut dev, &subset, Matrix::IDENTITY, None);
                    dev.finish();
                    t.elapsed().as_secs_f64() * 1000.0
                })
                .collect();
            println!("  {name:28} {count:4} items  {:7.2} ms", median(runs));
        }
    }
    if let Some(path) = png_out {
        let out = std::fs::File::create(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let mut enc = png::Encoder::new(std::io::BufWriter::new(out), image.width, image.height);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        // The page is opaque, so premultiplied is straight.
        enc.write_header()
            .and_then(|mut w| w.write_image_data(&image.data))
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}
