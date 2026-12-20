//! Layout tests from HTML: each lays out a small document and checks the
//! items of its pages.

use std::sync::Arc;

use omnidoc_css::Media;
use omnidoc_html::Document;
use omnidoc_layout::{BackgroundImageItem, BgSizeKind, Item, Page, RuleItem, TileRepeat};
use omnidoc_layout_css::{build, propagate_canvas_background, Engine, PagedConfig};
use omnidoc_layout_font::FaceCache;
use omnidoc_render::Rgba8;

/// The pages of `html` at a width of `w` points; one page of the height of
/// the content if `page_h` is 0, else pages of that height.
fn pages(html: &str, w: f64, page_h: f64) -> Vec<Page> {
    let doc = Document::parse(html.as_bytes()).expect("the HTML parses");
    let mut tree = build(&doc, None, Media::Screen);
    propagate_canvas_background(&mut tree.root);
    let mut engine = Engine::new(Arc::new(FaceCache::new()), None);
    engine.set_author_sheets(tree.author_sheets.clone());
    engine.layout_paged(&tree.root, w, page_h).pages
}

/// The pixels of a page, painted on a white raster of `w`×`h` pixels (one
/// pixel for each point).
fn raster(page: &Page, w: u32, h: u32) -> omnidoc_render::Pixmap {
    let mut dev = omnidoc_raster::RasterDevice::new(w, h, rgb(255, 255, 255)).expect("a raster");
    omnidoc_layout_paint::paint_page(&mut dev, page, omnidoc_render::Matrix::IDENTITY);
    dev.finish()
}

/// The RGB of the pixel at (x, y).
fn pixel(p: &omnidoc_render::Pixmap, x: u32, y: u32) -> [u8; 3] {
    let i = ((y * p.width + x) * 4) as usize;
    [p.data[i], p.data[i + 1], p.data[i + 2]]
}

fn rgb(r: u8, g: u8, b: u8) -> Rgba8 {
    Rgba8::new(r, g, b, 255)
}

/// The background rectangles of one colour, in paint order.
fn backgrounds(page: &Page, color: Rgba8) -> Vec<RuleItem> {
    page.items
        .iter()
        .filter_map(|it| match it {
            Item::Background(r) if r.color == color => Some(*r),
            _ => None,
        })
        .collect()
}

fn rect(r: &RuleItem) -> (f64, f64, f64, f64) {
    (r.x_pt, r.y_pt, r.w_pt, r.h_pt)
}

// CSS Grid 2 §9: an absolutely positioned child of a grid container is not a
// grid item. It takes no cell, and the items after it are placed as if it
// were not there; its containing block is the padding box of the positioned
// grid.
#[test]
fn grid_abspos_child_is_not_an_item() {
    let html = r#"<html><body style="margin:0"><div style="height:50px"></div>
        <div style="display:grid; position:relative; grid-template-columns:100px 100px; width:200px">
          <div style="position:absolute; left:10px; top:5px; width:30px; height:30px; background:rgb(255,0,0)"></div>
          <div style="height:20px; background:rgb(0,0,255)"></div>
          <div style="height:20px; background:rgb(0,255,0)"></div>
        </div></body></html>"#;
    let page = &pages(html, 400.0, 0.0)[0];
    let blue = backgrounds(page, rgb(0, 0, 255));
    let green = backgrounds(page, rgb(0, 255, 0));
    let red = backgrounds(page, rgb(255, 0, 0));
    assert_eq!(
        blue.iter().map(rect).collect::<Vec<_>>(),
        [(0.0, 50.0, 100.0, 20.0)]
    );
    assert_eq!(
        green.iter().map(rect).collect::<Vec<_>>(),
        [(100.0, 50.0, 100.0, 20.0)]
    );
    assert_eq!(
        red.iter().map(rect).collect::<Vec<_>>(),
        [(10.0, 55.0, 30.0, 30.0)]
    );
}

// CSS Grid 2 §8.3 and §8.4: `grid-area: d` sets the four lines to `d`, so a
// later `grid-row` changes the rows only; `grid-row: d` alone places the
// rows of the area `d`, and the column is placed by the flow.
#[test]
fn grid_area_name_is_four_lines() {
    let html = r#"<html><body style="margin:0">
        <div style="display:grid; grid-template-columns:100px 100px; grid-template-rows:20px 20px;
                    grid-template-areas:'a b' 'c d'; width:200px">
          <div style="grid-area:d; grid-row:1; background:rgb(255,0,0)"></div>
          <div style="grid-row:d; background:rgb(0,0,255)"></div>
        </div></body></html>"#;
    let page = &pages(html, 400.0, 0.0)[0];
    let red: Vec<_> = backgrounds(page, rgb(255, 0, 0)).iter().map(rect).collect();
    let blue: Vec<_> = backgrounds(page, rgb(0, 0, 255)).iter().map(rect).collect();
    assert_eq!(red, [(100.0, 0.0, 100.0, 20.0)]);
    assert_eq!(blue, [(0.0, 20.0, 100.0, 20.0)]);
}

/// The heights of the background rectangles of one colour.
fn heights(page: &Page, color: Rgba8) -> Vec<f64> {
    backgrounds(page, color).iter().map(|r| r.h_pt).collect()
}

// CSS 2.1 §10.5 and §10.7: a percentage `height`, `min-height` or
// `max-height` is of the height of the containing block. If that height
// depends on the content, `height` and `min-height` are `auto` and 0, and
// `max-height` is `none`. The containing block of the root is the page area.
#[test]
fn percentage_height_is_of_the_containing_block_height() {
    let red = rgb(255, 0, 0);
    let definite = r#"<html><body style="margin:0">
        <div style="width:400px; height:200px">
          <div style="height:50%; background:rgb(255,0,0)"></div>
          <div style="height:10px; min-height:25%; background:rgb(255,0,0)"></div>
          <div style="height:180px; max-height:75%; background:rgb(255,0,0)"></div>
          <div style="height:30px; max-height:5%; box-sizing:border-box; background:rgb(255,0,0)"></div>
        </div></body></html>"#;
    assert_eq!(
        heights(&pages(definite, 600.0, 0.0)[0], red),
        [100.0, 50.0, 150.0, 10.0]
    );
    let indefinite = r#"<html><body style="margin:0">
        <div style="width:400px">
          <div style="height:50%; background:rgb(255,0,0)"><div style="height:10px"></div></div>
          <div style="height:10px; min-height:25%; background:rgb(255,0,0)"></div>
          <div style="height:30px; max-height:5%; background:rgb(255,0,0)"></div>
        </div></body></html>"#;
    assert_eq!(
        heights(&pages(indefinite, 600.0, 0.0)[0], red),
        [10.0, 10.0, 30.0]
    );
    // An absolutely positioned box: of the height of its containing block.
    let abs = r#"<html><body style="margin:0">
        <div style="position:relative; width:400px; height:100px">
          <div style="position:absolute; top:0; height:50%; width:10px; background:rgb(255,0,0)"></div>
        </div></body></html>"#;
    assert_eq!(heights(&pages(abs, 600.0, 0.0)[0], red), [50.0]);
    // A grid item: of the height of its grid area.
    let grid = r#"<html><body style="margin:0">
        <div style="display:grid; grid-template-rows:80px; width:400px">
          <div style="height:50%; background:rgb(255,0,0)"></div>
        </div></body></html>"#;
    assert_eq!(heights(&pages(grid, 600.0, 0.0)[0], red), [40.0]);
    // The root and the body take the height of the page area.
    let root = r#"<html style="height:100%"><body style="margin:0; height:100%">
        <div style="height:50%; background:rgb(255,0,0)"></div></body></html>"#;
    assert_eq!(heights(&pages(root, 600.0, 300.0)[0], red), [150.0]);
}

/// The background image items of a page, in paint order (the bottom layer
/// first).
fn background_images(page: &Page) -> Vec<&BackgroundImageItem> {
    page.items
        .iter()
        .filter_map(|it| match it {
            Item::BackgroundImage(b) => Some(&**b),
            _ => None,
        })
        .collect()
}

/// The repeat, size, position (pixels) and origin and clip X of a layer.
type Layer = ((bool, bool), (f64, f64), (f64, f64), (f64, f64));

fn layer(b: &BackgroundImageItem) -> Layer {
    let repeats = |r| r != TileRepeat::NoRepeat;
    // An axis that is not set is 0, as the old fields gave it.
    let size = match b.size_kind {
        BgSizeKind::Explicit { w, h } => (w.unwrap_or(0.0), h.unwrap_or(0.0)),
        _ => (0.0, 0.0),
    };
    (
        (repeats(b.repeat_x), repeats(b.repeat_y)),
        size,
        (b.pos_x_px, b.pos_y_px),
        (b.origin_x, b.clip_x),
    )
}

// CSS Backgrounds 3 §2.2: each layer has its own repeat, position, size,
// origin and clip, from the comma lists of the longhands; a list that is
// shorter than the list of images repeats.
#[test]
fn background_layers_use_their_own_values() {
    let shorthand = r#"<html><body style="margin:0">
        <div style="width:100px; height:50px; padding:10px; background:
            linear-gradient(red, red) no-repeat 1px 2px / 10px 20px content-box,
            linear-gradient(blue, blue) repeat-x 3px 4px / 30px 40px border-box"></div>
        </body></html>"#;
    let page = &pages(shorthand, 400.0, 0.0)[0];
    assert_eq!(
        background_images(page)
            .into_iter()
            .map(layer)
            .collect::<Vec<_>>(),
        [
            ((true, false), (30.0, 40.0), (3.0, 4.0), (0.0, 0.0)),
            ((false, false), (10.0, 20.0), (1.0, 2.0), (10.0, 10.0)),
        ]
    );
    let longhands = r#"<html><body style="margin:0">
        <div style="width:100px; height:50px;
            background-image: linear-gradient(red, red), linear-gradient(blue, blue), linear-gradient(lime, lime);
            background-repeat: no-repeat, repeat-y;
            background-size: 10px 20px, 30px 40px;
            background-position: 1px 2px"></div>
        </body></html>"#;
    let page = &pages(longhands, 400.0, 0.0)[0];
    assert_eq!(
        background_images(page)
            .into_iter()
            .map(layer)
            .collect::<Vec<_>>(),
        [
            ((false, false), (10.0, 20.0), (1.0, 2.0), (0.0, 0.0)),
            ((false, true), (30.0, 40.0), (1.0, 2.0), (0.0, 0.0)),
            ((false, false), (10.0, 20.0), (1.0, 2.0), (0.0, 0.0)),
        ]
    );
}

// CSS Backgrounds 3 §7.1: an inset shadow is in the padding box, with the
// radii of the padding box; its hole has those radii less the spread.
#[test]
fn rounded_box_paints_its_inset_shadow() {
    for shadow in [
        "inset 0 0 0 20px rgb(255,0,0)",
        "inset 0 0 8px 20px rgb(255,0,0)",
    ] {
        let html = format!(
            r#"<html><body style="margin:0">
            <div style="width:100px; height:100px; border:2px solid rgb(0,0,0); border-radius:52px;
                background:rgb(0,0,255); box-shadow:{shadow}"></div></body></html>"#
        );
        let p = raster(&pages(&html, 104.0, 0.0)[0], 104, 104);
        let [r, _, b] = pixel(&p, 52, 6);
        assert!(
            r > 200 && b < 50,
            "{shadow}: the shadow at the top: {r} {b}"
        );
        let [r, _, b] = pixel(&p, 52, 52);
        assert!(r < 50 && b > 200, "{shadow}: the middle: {r} {b}");
        // Out of the round corner: the page.
        assert_eq!(pixel(&p, 8, 8), [255, 255, 255], "{shadow}");
        // In the corner of the padding box, out of the hole: the shadow.
        let [r, _, b] = pixel(&p, 22, 22);
        assert!(
            r > 200 && b < 50,
            "{shadow}: the shadow in the corner: {r} {b}"
        );
    }
}

// CSS Cascade 4 §2.1: an `@import` is read, and its rules come before the
// rules of the sheet, with the media type of the `@import`; a sheet that
// imports itself is not read again. CSS Values 4 §4.5.1: a URL in a linked
// sheet is relative to the sheet, not to the document.
#[test]
fn linked_sheets_import_and_resolve_urls() {
    let mut map = std::collections::HashMap::new();
    let mut add = |name: &str, css: &str| {
        let resource = omnidoc_resource::Resource {
            data: css.as_bytes().to_vec(),
            content_type: "text/css".into(),
        };
        map.insert(name.to_string(), resource);
    };
    add(
        "css/a.css",
        "@import 'b.css' print; @import url(a.css); p { background-image: url(img/x.png) }",
    );
    add("css/b.css", "@import '../css/b.css'; div { color: red }");
    let loader = omnidoc_resource::MapLoader(map);
    let html = r#"<html><head><link rel=stylesheet href="css/a.css">
        <style>@import "css/b.css"; q { color: blue }</style></head><body></body></html>"#;
    let doc = Document::parse(html.as_bytes()).expect("the HTML parses");
    let (tree, log) = omnidoc_testlog::messages(|| build(&doc, Some(&loader), Media::Print));
    let sheets: Vec<_> = tree
        .author_sheets
        .iter()
        .map(|s| {
            let r = &s.rules[0];
            (r.declarations[0].value.as_str(), r.media)
        })
        .collect();
    // The link is before the `<style>` in the document, so its sheets are
    // first (rule `html-sheet-order`).
    assert_eq!(
        sheets,
        [
            ("red", Media::Print),
            ("url(\"css/img/x.png\")", Media::All),
            ("red", Media::All),
            ("blue", Media::All),
        ]
    );
    let cycles = log.iter().filter(|m| m.contains("imports itself")).count();
    assert_eq!(cycles, 3, "{log:?}");
}

// Rule `html-sheet-order`: the `<style>` and `<link rel=stylesheet>` sheets
// are in document order (CSS Cascade 4 §6.1: the later declaration wins), and
// the `media` attribute of each limits its rules to that media type. An
// alternate stylesheet is off.
#[test]
fn style_and_link_sheets_are_in_document_order() {
    let mut map = std::collections::HashMap::new();
    for (name, css) in [
        ("blue.css", "div { background: blue }"),
        ("print.css", "div { background: red }"),
        ("alt.css", "div { background: red }"),
    ] {
        let resource = omnidoc_resource::Resource {
            data: css.as_bytes().to_vec(),
            content_type: "text/css".into(),
        };
        map.insert(name.to_string(), resource);
    }
    let loader = omnidoc_resource::MapLoader(map);
    let layout = |head: &str| {
        let html = format!(
            "<html><head>{head}</head><body style='margin:0'><div style='height:10px'></div></body></html>"
        );
        let doc = Document::parse(html.as_bytes()).expect("the HTML parses");
        let tree = build(&doc, Some(&loader), Media::Screen);
        let mut engine = Engine::new(Arc::new(FaceCache::new()), None);
        engine.layout_paged(&tree.root, 100.0, 0.0).pages
    };
    let colour = |head: &str| {
        let pages = layout(head);
        let found: Vec<Rgba8> = [rgb(0, 0, 255), rgb(0, 128, 0), rgb(255, 0, 0)]
            .into_iter()
            .filter(|c| !backgrounds(&pages[0], *c).is_empty())
            .collect();
        found
    };
    let green = "<style>div { background: green }</style>";
    let blue = "<link rel=stylesheet href=blue.css>";
    assert_eq!(colour(&format!("{green}{blue}")), [rgb(0, 0, 255)]);
    assert_eq!(colour(&format!("{blue}{green}")), [rgb(0, 128, 0)]);
    let print = "<link rel=stylesheet href=print.css media=print>";
    assert_eq!(colour(&format!("{green}{print}")), [rgb(0, 128, 0)]);
    let print_style = "<style media='PRINT'>div { background: red }</style>";
    assert_eq!(colour(&format!("{green}{print_style}")), [rgb(0, 128, 0)]);
    let alternate = "<link rel='alternate stylesheet' href=alt.css>";
    assert_eq!(colour(&format!("{green}{alternate}")), [rgb(0, 128, 0)]);
}

// CSS Grid 2 §9.1: the containing block of an absolutely positioned child
// of a grid container is its grid area; an `auto` line is the padding
// edge, and so is a line that is not in the grid.
#[test]
fn absolute_grid_child_uses_its_grid_area() {
    let html = r#"<html><body style="margin:0">
        <div style="display:grid; position:relative; width:300px; height:100px;
             padding:10px; grid-template-columns:100px 100px 100px;
             grid-template-rows:50px 50px">
          <div style="position:absolute; top:0; right:0; bottom:0; left:0; grid-column:2 / 4; grid-row:2;
               background:rgb(255,0,0)"></div>
          <div style="position:absolute; top:0; right:0; bottom:0; left:0; grid-column:auto / 2; grid-row:1 / 9;
               background:rgb(0,0,255)"></div>
        </div></body></html>"#;
    let page = &pages(html, 800.0, 0.0)[0];
    let rects = |c| -> Vec<_> { backgrounds(page, c).iter().map(rect).collect() };
    // `grid-row: 2` has the end line `auto`: the bottom padding edge.
    assert_eq!(rects(rgb(255, 0, 0)), [(110.0, 60.0, 200.0, 60.0)]);
    assert_eq!(rects(rgb(0, 0, 255)), [(0.0, 10.0, 110.0, 110.0)]);
}

// CSS Tables 3 §3.9.2: the width of a column box is the least width of its
// column, also when no cell is in the column.
#[test]
fn column_width_holds_with_no_cells() {
    let html = r#"<html><body style="margin:0">
        <table style="border-spacing:10px; background:rgb(255,0,0)">
          <colgroup><col style="width:100px"><col style="width:100px">
          <col style="width:100px"></colgroup>
          <tr><td style="padding:0">1</td></tr>
        </table></body></html>"#;
    let page = &pages(html, 800.0, 0.0)[0];
    let red: Vec<_> = backgrounds(page, rgb(255, 0, 0))
        .iter()
        .map(|r| rect(r).2)
        .collect();
    assert_eq!(red, [340.0]);
}

// CSS Backgrounds 3 §7.1 and §7.1.1: an outer shadow has the radii of the
// border box, grown by the spread; it is painted only outside the rounded
// border box.
#[test]
fn rounded_box_paints_a_rounded_outer_shadow() {
    for shadow in ["0 0 0 5px rgb(255,0,0)", "0 0 2px 5px rgb(255,0,0)"] {
        let html = format!(
            r#"<html><body style="margin:0"><div style="margin:10px; width:40px; height:40px;
                border-radius:20px; box-shadow:{shadow}"></div></body></html>"#
        );
        let p = raster(&pages(&html, 60.0, 0.0)[0], 60, 60);
        // Beside the side of the box: the shadow.
        let [r, g, _] = pixel(&p, 7, 30);
        assert!(r > 200 && g < 80, "{shadow}: the side: {r} {g}");
        // Out of the round corner of the shadow: the page.
        let [_, g, _] = pixel(&p, 5, 5);
        assert!(g > 200, "{shadow}: out of the corner: {g}");
        // In the corner of the shadow, out of the round border box.
        let [r, g, _] = pixel(&p, 14, 14);
        assert!(r > 200 && g < 120, "{shadow}: in the corner: {r} {g}");
    }
}

/// The X and Y of the first glyph and of each rule of a page.
fn glyph_and_rules(page: &Page) -> ((f64, f64), Vec<(f64, f64)>) {
    let glyph = page
        .items
        .iter()
        .find_map(|it| match it {
            Item::Glyph(g) => Some((g.x_pt, g.y_pt)),
            _ => None,
        })
        .expect("a glyph");
    let rules = page
        .items
        .iter()
        .filter_map(|it| match it {
            Item::Rule(r) => Some((r.x_pt, r.y_pt)),
            _ => None,
        })
        .collect();
    (glyph, rules)
}

// CSS 2.1 §9.4.3: a relatively positioned box moves with all its content:
// its text decorations, the borders of its inline boxes, and the origin of
// its transform.
#[test]
fn relative_offset_moves_rules_and_transforms() {
    let doc = |offset: &str| {
        format!(
            r#"<html><body style="margin:0"><p style="position:relative; {offset}">
            <span style="text-decoration:underline">Hello</span>
            <span style="border:2px solid rgb(0,0,0)">World</span></p></body></html>"#
        )
    };
    let (g0, r0) = glyph_and_rules(&pages(&doc(""), 400.0, 0.0)[0]);
    let (g1, r1) = glyph_and_rules(&pages(&doc("left:30px; top:10px"), 400.0, 0.0)[0]);
    let moved = |a: (f64, f64), b: (f64, f64)| {
        (b.0 - a.0 - 30.0).abs() < 1e-9 && (b.1 - a.1 - 10.0).abs() < 1e-9
    };
    assert!(moved(g0, g1), "{g0:?} {g1:?}");
    assert!(!r0.is_empty() && r0.len() == r1.len(), "{r0:?} {r1:?}");
    for (a, b) in r0.iter().zip(&r1) {
        assert!(moved(*a, *b), "{r0:?} {r1:?}");
    }
    // The box is at (30, 10) to (50, 30): a turn about its centre keeps the
    // centre in place.
    let html = r#"<html><body style="margin:0"><div style="position:relative; left:30px;
        top:10px; width:20px; height:20px; transform:rotate(90deg)"></div></body></html>"#;
    let page = &pages(html, 400.0, 0.0)[0];
    let centre = page
        .items
        .iter()
        .find_map(|it| match it {
            Item::TransformPush(m) => Some(m.apply(40.0, 20.0)),
            _ => None,
        })
        .expect("a transform");
    assert!(
        (centre.0 - 40.0).abs() < 1e-9 && (centre.1 - 20.0).abs() < 1e-9,
        "{centre:?}"
    );
}

// A relatively positioned box in a table caption is painted, as it is in a
// cell.
#[test]
fn table_caption_keeps_positioned_descendants() {
    let html = r#"<html><body style="margin:0"><table style="border-spacing:0">
        <caption><div style="position:relative; top:5px; height:10px; background:rgb(255,0,0)"></div></caption>
        <tr><td><div style="position:relative; top:5px; height:10px; width:10px; background:rgb(0,0,255)"></div></td></tr>
        </table></body></html>"#;
    let page = &pages(html, 400.0, 0.0)[0];
    let red: Vec<_> = backgrounds(page, rgb(255, 0, 0)).iter().map(rect).collect();
    assert_eq!(red.len(), 1, "{red:?}");
    assert_eq!(red[0].1, 5.0);
    assert_eq!(backgrounds(page, rgb(0, 0, 255)).len(), 1);
}

// An anonymous box (here the cell around the content of a table, CSS 2.1
// §17.2.1) has no transform: its fragment is painted with no matrix, not a
// zero matrix that collapses its content to a point.
#[test]
fn anonymous_fragment_has_the_identity_transform() {
    let html = r#"<html><body style="margin:0"><div style="display:table">
        <div style="width:40px; height:20px; background:rgb(255,0,0)"></div>
        </div></body></html>"#;
    let page = &pages(html, 400.0, 0.0)[0];
    let transforms = page
        .items
        .iter()
        .filter(|it| matches!(it, Item::TransformPush(_)))
        .count();
    assert_eq!(transforms, 0);
    let p = raster(page, 100, 40);
    assert_eq!(pixel(&p, 20, 10), [255, 0, 0]);
}

/// The pages of `html` with its `@page` rules, on pages of `w`×`h` points
/// if no rule gives a size.
fn doc_pages(html: &str, w: f64, h: f64) -> Vec<Page> {
    let doc = Document::parse(html.as_bytes()).expect("the HTML parses");
    let mut tree = build(&doc, None, Media::Print);
    propagate_canvas_background(&mut tree.root);
    let mut engine = Engine::new(Arc::new(FaceCache::new()), None);
    engine.set_author_sheets(tree.author_sheets.clone());
    let cfg = PagedConfig {
        paged: true,
        fallback_w: w,
        fallback_h: h,
        explicit_size: false,
        pages: tree.pages.clone(),
        running: Some(&tree.running),
        ..PagedConfig::default()
    };
    engine.layout_paged_doc(&tree.root, &cfg).pages
}

/// Four blocks of 40 points in a box with the style `style`: on pages of
/// 100 points the box splits after the second block.
fn split_box(page_style: &str, style: &str) -> String {
    let rows = r#"<div style="height:40px"></div>"#.repeat(4);
    format!(
        r#"<html><head><style>{page_style}</style></head><body style="margin:0">
        <div style="{style}">{rows}</div></body></html>"#
    )
}

// CSS Fragmentation 3 §5.4 (`box-decoration-break: slice`): the background
// of a split box is painted as if the box were not split, and each part
// shows its own slice of it.
#[test]
fn split_box_background_is_sliced() {
    let html = split_box(
        "@page { size: 200px 120px; margin: 10px }",
        "background-image: linear-gradient(rgb(255,0,0), rgb(0,0,255))",
    );
    let pages = doc_pages(&html, 200.0, 120.0);
    assert_eq!(pages.len(), 2);
    let geometry = |page: &Page| {
        let [b] = background_images(page)[..] else {
            panic!("one background layer");
        };
        (b.origin_y, b.origin_h, b.clip_y, b.clip_h)
    };
    assert_eq!(geometry(&pages[0]), (10.0, 160.0, 10.0, 80.0));
    assert_eq!(geometry(&pages[1]), (-70.0, 160.0, 10.0, 80.0));
}

// CSS Fragmentation 3 §4.4: a relatively positioned box that a page break
// splits is painted in parts, each on its page, with its offset. A
// relatively positioned box in it is painted one time, on its page.
#[test]
fn split_relative_box_is_painted_in_parts() {
    let (red, blue) = (rgb(255, 0, 0), rgb(0, 0, 255));
    let html = r#"<html><body style="margin:0">
        <div style="position:relative; left:5px; background:rgb(255,0,0)">
        <div style="height:40px"></div><div style="height:40px"></div>
        <div style="height:40px"></div>
        <div style="position:relative; top:2px; height:40px; background:rgb(0,0,255)"></div>
        </div></body></html>"#;
    let pages = pages(html, 200.0, 100.0);
    assert_eq!(pages.len(), 2);
    for page in &pages {
        let red: Vec<_> = backgrounds(page, red).iter().map(rect).collect();
        assert_eq!(red, [(5.0, 0.0, 200.0, 80.0)]);
    }
    assert!(backgrounds(&pages[0], blue).is_empty());
    let blue: Vec<_> = backgrounds(&pages[1], blue).iter().map(rect).collect();
    assert_eq!(blue, [(5.0, 42.0, 200.0, 40.0)]);
}

// CSS 2.1 §10.1: a relatively positioned body is the containing block of
// its absolutely positioned children; in pages they are on the page of
// their position, as the children of the initial containing block are,
// and the body is painted one time on each page (its copy), not whole on
// the first page.
#[test]
fn positioned_children_of_a_positioned_body_are_paged() {
    let (red, blue) = (rgb(255, 0, 0), rgb(0, 0, 255));
    let html = r#"<html><body style="margin:0; position:relative">
        <div style="height:100px"></div><div style="height:100px"></div>
        <div style="height:50px"></div>
        <div style="position:absolute; top:10px; width:20px; height:20px;
             background:rgb(255,0,0)"></div>
        <div style="position:absolute; top:150px; width:20px; height:20px;
             background:rgb(0,0,255)"></div>
        </body></html>"#;
    let pages = pages(html, 200.0, 100.0);
    assert_eq!(pages.len(), 3);
    let on = |page: &Page, c| -> Vec<_> { backgrounds(page, c).iter().map(rect).collect() };
    assert_eq!(on(&pages[0], red), [(0.0, 10.0, 20.0, 20.0)]);
    assert_eq!(on(&pages[1], blue), [(0.0, 50.0, 20.0, 20.0)]);
    assert!(on(&pages[0], blue).is_empty() && on(&pages[1], red).is_empty());
}

// A child of the root other than the body (here the `head`, made visible)
// is on the page of its position, and the page margin moves it one time.
// (The root has a background, so that the canvas takes it and not the one
// of the head.)
#[test]
fn root_child_is_on_its_page_once() {
    let red = rgb(255, 0, 0);
    let html = split_box(
        "@page { size: 200px 120px; margin: 10px }
        html { background: rgb(0,255,0) }
        head { display: block; height: 10px; background: rgb(255,0,0) }",
        "",
    );
    let pages = doc_pages(&html, 200.0, 120.0);
    let red: Vec<Vec<_>> = pages
        .iter()
        .map(|p| backgrounds(p, red).iter().map(rect).collect())
        .collect();
    assert!(red.len() > 1, "{red:?}");
    assert_eq!(red[0], [(10.0, 10.0, 180.0, 10.0)]);
    assert!(red[1..].iter().all(Vec::is_empty), "{red:?}");
}

/// The font size of the first text box with the text `text`.
fn text_font_size(node: &omnidoc_layout_css::BoxNode, text: &str) -> Option<f64> {
    if node.text == text {
        return Some(node.style.font_size_pt);
    }
    node.children.iter().find_map(|c| text_font_size(c, text))
}

// HTML §15.3.4: `small` is `font-size: smaller` and `big` is
// `font-size: larger` in the user-agent sheet.
#[test]
fn small_and_big_change_the_font_size() {
    let doc =
        Document::parse(b"<p style='font-size:24px'><small>s</small><big>b</big></p>").unwrap();
    let tree = build(&doc, None, Media::Screen);
    let size = |t| text_font_size(&tree.root, t).unwrap();
    assert!((size("s") - 20.0).abs() < 1e-9, "{}", size("s"));
    assert!((size("b") - 28.8).abs() < 1e-9, "{}", size("b"));
}

// CSS 2.1 §10.1: the containing block of an absolutely positioned box is
// the padding box of its positioned ancestor; offsets and percentages are
// of that box.
#[test]
fn absolute_box_uses_the_padding_box() {
    let html = r#"<html><body style="margin:0">
        <div style="position:relative; width:100px; height:60px; border:5px solid rgb(0,255,0);
                    padding:20px">
          <div style="position:absolute; left:0; top:0; width:50%; height:10px;
                      background:rgb(255,0,0)"></div>
          <div style="position:absolute; right:0; bottom:0; width:10px; height:10px;
                      background:rgb(0,0,255)"></div>
        </div></body></html>"#;
    let page = &pages(html, 400.0, 0.0)[0];
    let red: Vec<_> = backgrounds(page, rgb(255, 0, 0)).iter().map(rect).collect();
    let blue: Vec<_> = backgrounds(page, rgb(0, 0, 255)).iter().map(rect).collect();
    assert_eq!(red, [(5.0, 5.0, 70.0, 10.0)]);
    assert_eq!(blue, [(135.0, 95.0, 10.0, 10.0)]);
}

// CSS 2.1 §9.3.2: a `top` or `bottom` percentage of a relative box is of the
// containing block height; with no definite height it is `auto`.
#[test]
fn relative_percentage_offset_uses_a_definite_height() {
    let html = r#"<html><body style="margin:0">
        <div style="height:200px">
          <div style="position:relative; top:10%; height:10px; background:rgb(255,0,0)"></div>
          <div style="position:relative; bottom:25%; height:10px; background:rgb(0,0,255)"></div>
        </div>
        <div><div style="position:relative; top:50%; bottom:10px; height:10px;
                         background:rgb(0,255,0)"></div></div>
        </body></html>"#;
    let page = &pages(html, 400.0, 0.0)[0];
    let ys = |c| -> Vec<f64> { backgrounds(page, c).iter().map(|r| rect(r).1).collect() };
    assert_eq!(ys(rgb(255, 0, 0)), [20.0]);
    assert_eq!(ys(rgb(0, 0, 255)), [-40.0]);
    // `top` is `auto` here, so `bottom` gives the offset.
    assert_eq!(ys(rgb(0, 255, 0)), [190.0]);
}

// CSS Backgrounds 3 §2.11.2: if the root has no background, the canvas
// takes the background of the `body` element, not of another block child
// of the root.
#[test]
fn canvas_takes_the_body_background() {
    let doc = Document::parse(
        b"<html><head><style>head { display: block; background: rgb(255,0,0) }</style></head>\
          <body style='background: rgb(0,0,255)'>x</body></html>",
    )
    .unwrap();
    let mut tree = build(&doc, None, Media::Screen);
    assert_eq!(propagate_canvas_background(&mut tree.root), rgb(0, 0, 255));
}

// CSS Box Alignment 3 §8.1: a percentage gap is of the content box: the
// width for `column-gap`, the height for `row-gap`.
#[test]
fn percentage_gaps_use_the_content_box() {
    let item = r#"<div style="background:rgb(255,0,0)"></div>"#.repeat(4);
    let html = format!(
        r#"<html><body style="margin:0">
        <div style="display:grid; width:200px; height:100px; gap:10%;
             grid-template-columns:50px 50px; grid-template-rows:20px 20px">{item}</div>
        <div style="display:flex; flex-wrap:wrap; align-content:flex-start; width:200px;
             height:100px; gap:10% 5%">
          <div style="width:90px; height:20px; background:rgb(0,0,255)"></div>
          <div style="width:90px; height:20px; background:rgb(0,0,255)"></div>
          <div style="width:90px; height:20px; background:rgb(0,0,255)"></div></div>
        </body></html>"#
    );
    let page = &pages(&html, 800.0, 0.0)[0];
    let origins = |c| -> Vec<_> {
        backgrounds(page, c)
            .iter()
            .map(|r| (rect(r).0, rect(r).1))
            .collect()
    };
    assert_eq!(
        origins(rgb(255, 0, 0)),
        [(0.0, 0.0), (70.0, 0.0), (0.0, 30.0), (70.0, 30.0)]
    );
    // The flex lines are 10px apart, the items in a line 10px.
    assert_eq!(
        origins(rgb(0, 0, 255)),
        [(0.0, 100.0), (100.0, 100.0), (0.0, 130.0)]
    );
}

// CSS Sizing 3 §4 and CSS Flexbox 1 §9.8: the definite height of a flex or
// grid container is its content height after `box-sizing` and
// `min-height`/`max-height`; it is the size that the items fill.
#[test]
fn flex_and_grid_heights_use_box_sizing() {
    let html = r#"<html><body style="margin:0">
        <div style="display:flex; flex-direction:column; box-sizing:border-box; height:100px;
                    padding:10px; width:50px">
          <div style="flex:1; background:rgb(255,0,0)"></div>
        </div>
        <div style="display:grid; grid-template-rows:1fr; box-sizing:border-box; height:100px;
                    border-top:20px solid rgb(0,255,0); width:50px">
          <div style="background:rgb(0,0,255)"></div>
        </div>
        <div style="display:flex; align-items:stretch; height:100px; max-height:40px; width:50px">
          <div style="width:10px; background:rgb(255,255,0)"></div>
        </div></body></html>"#;
    let page = &pages(html, 400.0, 0.0)[0];
    assert_eq!(heights(page, rgb(255, 0, 0)), [80.0]);
    assert_eq!(heights(page, rgb(0, 0, 255)), [80.0]);
    assert_eq!(heights(page, rgb(255, 255, 0)), [40.0]);
}

// CSS 2.1 §10.6.4 and CSS Sizing 3 §4: an absolute box with `top`, `bottom`
// and an auto height has a definite height, which a percentage height of a
// child is of.
#[test]
fn stretched_absolute_box_has_a_definite_height() {
    let html = r#"<html><body style="margin:0">
        <div style="position:relative; height:200px">
          <div style="position:absolute; top:20px; bottom:80px; left:0; width:50px;
                      padding-top:10px">
            <div style="height:50%; background:rgb(255,0,0)"></div>
          </div>
        </div></body></html>"#;
    let page = &pages(html, 400.0, 0.0)[0];
    assert_eq!(heights(page, rgb(255, 0, 0)), [45.0]);
}

// CSS 2.1 §10.5: a percentage height with no definite containing block
// height behaves as `auto`. The `height` attribute is a presentational hint
// that the percentage won over in the cascade, so it does not apply.
#[test]
fn replaced_percentage_height_with_no_basis_is_auto() {
    const PNG: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==";
    let html = format!(
        r#"<html><body style="margin:0">
        <div style="background:rgb(255,0,0); line-height:0">
          <img src="{PNG}" height="100" style="display:block; width:30px; height:50%">
        </div></body></html>"#
    );
    let page = &pages(&html, 400.0, 0.0)[0];
    assert_eq!(heights(page, rgb(255, 0, 0)), [30.0]);
}

// The block extent of a vertical run is the used height of its box: a
// percentage or `em` height is resolved, not read as a number of points.
#[test]
fn vertical_run_overflow_uses_the_used_height() {
    let overflow_logs = |height: &str| {
        let html = format!(
            r#"<html><body style="margin:0"><div style="height:400px">
            <div style="writing-mode:vertical-rl; height:{height}; font-size:16px">abcd</div>
            </div></body></html>"#
        );
        let (_, log) = omnidoc_testlog::messages(|| pages(&html, 400.0, 0.0));
        log.iter().filter(|m| m.contains("overflows its")).count()
    };
    assert_eq!(overflow_logs("50%"), 0);
    assert_eq!(overflow_logs("10em"), 0);
    assert_eq!(overflow_logs("10px"), 1);
}

// Rule `css-clip`: CSS 2.1 §11.1.2. `clip: rect()` clips an absolutely
// positioned box, its own background too; `auto` is an edge of the border
// box. It does not apply to a box that is not absolutely positioned.
#[test]
fn clip_rect_clips_an_absolute_box() {
    let clip_of = |position: &str, clip: &str| {
        let html = format!(
            "<html><body style='margin:0'><div style='position:{position}; left:5px; top:5px; \
             width:100px; height:80px; background:red; clip:{clip}'></div></body></html>"
        );
        let pages = pages(&html, 200.0, 0.0);
        let clips: Vec<(f64, f64, f64, f64)> = pages[0]
            .items
            .iter()
            .filter_map(|it| match it {
                Item::ClipPush(r) => Some(rect(r)),
                _ => None,
            })
            .collect();
        clips
    };
    assert_eq!(
        clip_of("absolute", "rect(10px, 50px, 60px, 20px)"),
        [(25.0, 15.0, 30.0, 50.0)]
    );
    assert_eq!(
        clip_of("absolute", "rect(10px auto auto 20px)"),
        [(25.0, 15.0, 80.0, 70.0)]
    );
    assert_eq!(
        clip_of("absolute", "rect(50px, 1px, 10px, 2px)"),
        [(7.0, 55.0, 0.0, 0.0)]
    );
    assert!(clip_of("absolute", "auto").is_empty());
    assert!(clip_of("absolute", "rect(1px, 2px, 3px)").is_empty());
    assert!(clip_of("relative", "rect(10px, 50px, 60px, 20px)").is_empty());
    // An empty clip rectangle shows nothing of the box.
    let html = "<html><body style='margin:0'><div style='position:absolute; width:100px; \
                height:80px; background:red; clip:rect(0, 0, 0, 0)'></div></body></html>";
    let p = raster(&pages(html, 200.0, 100.0)[0], 200, 100);
    assert_eq!(pixel(&p, 50, 40), [255, 255, 255]);
    // So does an `overflow: hidden` box of no height around an absolutely
    // positioned child.
    let html = "<html><body style='margin:0'><div style='position:relative; overflow:hidden'>\
                <div style='position:absolute; width:100px; height:80px; background:red'>\
                </div></div></body></html>";
    let p = raster(&pages(html, 200.0, 100.0)[0], 200, 100);
    assert_eq!(pixel(&p, 50, 40), [255, 255, 255]);
}

// Rule `css-positioned-tree-order`: CSS 2.1 Appendix E, step 8: the
// positioned descendants with `z-index: auto` or 0 are painted in tree
// order, the relatively and the absolutely positioned ones together.
#[test]
fn positioned_boxes_paint_in_tree_order() {
    let top_colour = |body: &str| {
        let html = format!("<html><body style='margin:0'>{body}</body></html>");
        let p = raster(&pages(&html, 200.0, 100.0)[0], 200, 100);
        pixel(&p, 10, 10)
    };
    let abs = |c: &str| {
        format!(
            "<div style='position:absolute; top:0; width:50px; height:50px; background:{c}'></div>"
        )
    };
    let rel = |c: &str| {
        format!("<div style='position:relative; width:50px; height:50px; background:{c}'></div>")
    };
    let (red, blue) = ("rgb(255,0,0)", "rgb(0,0,255)");
    assert_eq!(top_colour(&(abs(red) + &rel(blue))), [0, 0, 255]);
    assert_eq!(top_colour(&(rel(red) + &abs(blue))), [0, 0, 255]);
    // A nested relative box after an absolute one is above it too.
    let nested = format!("<div>{}</div><div><div>{}</div></div>", abs(red), rel(blue));
    assert_eq!(top_colour(&nested), [0, 0, 255]);
    // z-index orders first.
    let z = format!(
        "<div style='position:absolute; top:0; width:50px; height:50px; background:{blue}; \
         z-index:1'></div>{}",
        rel(red)
    );
    assert_eq!(top_colour(&z), [0, 0, 255]);
}

// Rule `css-flex-column-max-height-wrap`: CSS Flexbox 1 §9.2 step 2, §9.3
// step 5: a multi-line column flex container with an `auto` height breaks
// its lines at its `max-height`.
#[test]
fn column_flex_wraps_at_its_max_height() {
    let layout = |container: &str| {
        let items = (1..=4)
            .map(|i| {
                format!("<div style='width:30px; height:40px; background:rgb({i},0,0)'></div>")
            })
            .collect::<String>();
        let html = format!(
            "<html><body style='margin:0'><div style='display:flex; flex-direction:column; \
             flex-wrap:wrap; align-content:flex-start; width:200px; {container}'>{items}</div>\
             <div style='height:5px; background:rgb(0,0,255)'></div></body></html>"
        );
        let page = &pages(&html, 200.0, 0.0)[0];
        let mut boxes: Vec<(f64, f64)> = (1..=4)
            .flat_map(|i| backgrounds(page, rgb(i, 0, 0)))
            .map(|r| (r.x_pt, r.y_pt))
            .collect();
        let after = backgrounds(page, rgb(0, 0, 255))[0].y_pt;
        boxes.push((0.0, after));
        boxes
    };
    assert_eq!(
        layout("max-height:100px"),
        [
            (0.0, 0.0),
            (0.0, 40.0),
            (30.0, 0.0),
            (30.0, 40.0),
            (0.0, 80.0)
        ]
    );
    assert_eq!(
        layout("max-height:90px; padding:5px; box-sizing:border-box"),
        [
            (5.0, 5.0),
            (5.0, 45.0),
            (35.0, 5.0),
            (35.0, 45.0),
            (0.0, 90.0)
        ]
    );
    // With no max-height, there is one line.
    assert_eq!(
        layout(""),
        [
            (0.0, 0.0),
            (0.0, 40.0),
            (0.0, 80.0),
            (0.0, 120.0),
            (0.0, 160.0)
        ]
    );
    // §9.3 step 4, §9.5: each line is aligned in the used height of the
    // container (the longest line, in the height limits), so a short line
    // of a column-reverse is at the bottom.
    let reverse = |container: &str, heights: &[u8]| {
        let items: String = heights
            .iter()
            .map(|h| {
                format!("<div style='width:30px; height:{h}px; background:rgb({h},0,0)'></div>")
            })
            .collect();
        let html = format!(
            "<html><body style='margin:0'><div style='display:flex; flex-flow:column-reverse \
             wrap; align-content:flex-start; width:200px; {container}'>{items}</div></body></html>"
        );
        let page = &pages(&html, 200.0, 0.0)[0];
        let tops: Vec<f64> = heights
            .iter()
            .map(|h| backgrounds(page, rgb(*h, 0, 0))[0].y_pt)
            .collect();
        tops
    };
    assert_eq!(reverse("max-height:100px", &[40, 80]), [40.0, 0.0]);
    assert_eq!(reverse("min-height:100px", &[40]), [60.0]);
}

// Rule `css-grid-percent-row-gap`: CSS Box Alignment 3 §8.1, CSS Grid 2
// §10.1: a percentage row gap of a grid with an `auto` height is 0 for the
// height of the grid, then is of that height for the layout of the rows.
#[test]
fn percentage_row_gap_resolves_against_the_used_height() {
    let tops = |container: &str| {
        let html = format!(
            "<html><body style='margin:0'><div style='display:grid; grid-template-rows:40px 40px; \
             row-gap:50%; {container}'><div style='background:rgb(1,0,0)'></div>\
             <div style='background:rgb(2,0,0)'></div></div>\
             <div style='height:5px; background:rgb(0,0,255)'></div></body></html>"
        );
        let page = &pages(&html, 200.0, 0.0)[0];
        [rgb(1, 0, 0), rgb(2, 0, 0), rgb(0, 0, 255)].map(|c| backgrounds(page, c)[0].y_pt)
    };
    assert_eq!(tops(""), [0.0, 80.0, 80.0]);
    assert_eq!(tops("min-height:100px"), [0.0, 90.0, 100.0]);
    assert_eq!(tops("height:100px"), [0.0, 90.0, 100.0]);
}

// Rule `css-grid-abspos-self-align`: CSS Grid 2 §10.1, CSS Box Alignment 3
// §6.1: an absolutely positioned child of a grid container that is its
// containing block, with `auto` insets in an axis, is aligned in its grid
// area by `justify-self` and `align-self` (`auto` takes the `*-items` of
// the container).
#[test]
fn absolute_grid_child_is_self_aligned_in_its_area() {
    let origin = |container: &str, child: &str| {
        let html = format!(
            "<html><body style='margin:0'><div style='display:grid; position:relative; \
             width:100px; height:100px; grid-template:20px 60px 20px / 20px 60px 20px; \
             {container}'><div style='position:absolute; grid-area:2/2/3/3; width:10px; \
             height:10px; background:rgb(255,0,0); {child}'></div></div></body></html>"
        );
        let page = &pages(&html, 200.0, 0.0)[0];
        let r = backgrounds(page, rgb(255, 0, 0))[0];
        (r.x_pt, r.y_pt)
    };
    assert_eq!(origin("", ""), (20.0, 20.0));
    assert_eq!(
        origin("", "align-self:center; justify-self:end"),
        (70.0, 45.0)
    );
    assert_eq!(
        origin("align-items:end; justify-items:center", ""),
        (45.0, 70.0)
    );
    assert_eq!(origin("align-items:end", "align-self:start"), (20.0, 20.0));
    assert_eq!(origin("direction:rtl", "justify-self:start"), (70.0, 20.0));
    assert_eq!(origin("direction:rtl", "justify-self:left"), (20.0, 20.0));
    // An inset in an axis places the box in that axis.
    assert_eq!(
        origin("", "align-self:end; top:5px; justify-self:end"),
        (70.0, 25.0)
    );
    // A box larger than its area overflows at both sides for `center`.
    assert_eq!(origin("", "align-self:center; height:80px"), (20.0, 10.0));
    // §10.2: when the grid is not the containing block, the box is aligned
    // in the content box of the grid.
    let html = "<html><body style='margin:0'><div style='display:grid; width:100px; \
                height:100px; padding:10px 20px; border:5px solid black; align-items:center; \
                justify-items:end'><div style='position:absolute; width:10px; height:10px; \
                background:rgb(255,0,0)'></div></div></body></html>";
    let r = backgrounds(&pages(html, 300.0, 0.0)[0], rgb(255, 0, 0))[0];
    assert_eq!((r.x_pt, r.y_pt), (115.0, 60.0));
}

// Rule `css-grid-item-margins`: CSS Grid 2 §6.2, §11.2, §12.3: the margins
// of a grid item are in its grid area, a stretched item keeps in its
// min-width and max-width, `auto` margins take the free space, and the
// tracks size to the margin boxes of the items.
#[test]
fn grid_item_margins_are_in_the_grid_area() {
    let html = "<html><body style='margin:0'><div style='display:grid; width:300px; \
                grid-template-columns:200px'><div style='margin:10px 5px 0 20px; height:10px; \
                background:rgb(1,0,0)'></div><div style='height:10px; max-width:30px; \
                background:rgb(2,0,0)'></div><div style='margin:0 auto; width:50px; \
                height:10px; background:rgb(3,0,0)'></div></div><div style='display:grid; \
                grid-template-columns:max-content; grid-template-rows:20px'><div \
                style='margin:0 7px 0 3px; padding:0 4px; background:rgb(4,0,0)'><div \
                style='width:10px'></div></div></div></body></html>";
    let page = &pages(html, 400.0, 0.0)[0];
    let at = |n: u8| rect(&backgrounds(page, rgb(n, 0, 0))[0]);
    assert_eq!(at(1), (20.0, 10.0, 175.0, 10.0));
    assert_eq!(at(2), (0.0, 20.0, 30.0, 10.0));
    assert_eq!(at(3), (75.0, 30.0, 50.0, 10.0));
    assert_eq!(at(4), (3.0, 40.0, 18.0, 20.0));
}

// Rule `css-content-distribution-normal`: CSS Box Alignment 3 §5.1: the
// initial `justify-content` and `align-content` is `normal`, which is
// `stretch` for a grid (its `auto` tracks share the free space) and for the
// lines of a flex container; an explicit `start` packs the lines. Only an
// `auto` track stretches (CSS Grid 2 §12.8), and the initial `normal`
// self-alignment of a replaced item is `start` (CSS Grid 2 §6.2).
#[test]
fn normal_content_distribution_stretches() {
    let grid = |style: &str| {
        let html = format!(
            "<html><body style='margin:0'><div style='display:grid; width:100px; height:100px; \
             align-items:center; justify-items:end; {style}'><div style='width:10px; \
             height:10px; background:rgb(255,0,0)'></div></div></body></html>"
        );
        let r = backgrounds(&pages(&html, 300.0, 0.0)[0], rgb(255, 0, 0))[0];
        (r.x_pt, r.y_pt)
    };
    assert_eq!(grid(""), (90.0, 45.0));
    assert_eq!(
        grid("align-content:start; justify-content:start"),
        (0.0, 0.0)
    );
    assert_eq!(grid("grid-template:max-content / max-content"), (0.0, 0.0));
    // An item with an `auto` width fills its stretched track.
    let fill = "<html><body style='margin:0'><div style='display:grid; width:100px'><div \
                style='height:10px; background:rgb(255,0,0)'></div></div></body></html>";
    let r = backgrounds(&pages(fill, 300.0, 0.0)[0], rgb(255, 0, 0))[0];
    assert_eq!(r.w_pt, 100.0);
    let input = "<html><body style='margin:0'><div style='display:grid; width:300px; \
                 height:100px'><input style='background:rgb(255,0,0)'></div></body></html>";
    let r = backgrounds(&pages(input, 400.0, 0.0)[0], rgb(255, 0, 0))[0];
    assert!(r.w_pt < 300.0 && r.h_pt < 100.0, "{:?}", rect(&r));
    let flex = |style: &str| {
        let html = format!(
            "<html><body style='margin:0'><div style='display:flex; flex-wrap:wrap; \
             width:100px; height:100px; {style}'><div style='width:60px; \
             background:rgb(1,0,0)'></div><div style='width:60px; height:10px; \
             background:rgb(2,0,0)'></div></div></body></html>"
        );
        let page = &pages(&html, 300.0, 0.0)[0];
        let r = backgrounds(page, rgb(1, 0, 0))[0];
        (r.h_pt, backgrounds(page, rgb(2, 0, 0))[0].y_pt)
    };
    assert_eq!(flex(""), (45.0, 45.0));
    assert_eq!(flex("align-content:start"), (0.0, 0.0));
    // In a flex container, `end` is the main end as `flex-end`.
    let html = "<html><body style='margin:0'><div style='display:flex; width:100px; \
                justify-content:end'><div style='width:10px; height:10px; \
                background:rgb(255,0,0)'></div></div></body></html>";
    let r = backgrounds(&pages(html, 300.0, 0.0)[0], rgb(255, 0, 0))[0];
    assert_eq!(r.x_pt, 90.0);
}

// Rule `min-content-empty-line`: a space at the start of the text gives an
// empty first line in the min-content measure; the word after it is still
// measured whole.
#[test]
fn min_content_measures_the_word_after_a_leading_space() {
    let item = |text: &str| {
        let html = format!(
            "<html><body style='margin:0'><table style='width:1px; border-spacing:0'><tr><td \
             style='padding:0; background:rgb(255,0,0)'>{text}</td></tr></table></body></html>"
        );
        backgrounds(&pages(&html, 400.0, 0.0)[0], rgb(255, 0, 0))[0].w_pt
    };
    let word = item("abcdef");
    assert!(word > 20.0, "{word}");
    assert_eq!(item(" abcdef"), word);
}

// Rule `split-bfc-floats`: when a page break splits a block formatting
// context root, each float goes to the part that it is in, and that part
// grows to contain it (CSS 2.1 §10.6.7): a float is painted one time and
// the clip of the part does not cut it.
#[test]
fn split_formatting_context_gives_each_float_to_its_part() {
    let html = "<html><body style='margin:0'><div style='overflow:hidden'><div \
                style='float:left; width:20px; height:20px; background:rgb(255,0,0)'></div><div \
                style='height:60px'></div><div style='height:60px; background:rgb(0,0,255)'></div>\
                <div style='float:left; width:20px; height:20px; background:rgb(0,255,0)'></div>\
                <div style='height:60px'></div></div></body></html>";
    let pages = pages(html, 200.0, 100.0);
    let count = |color| {
        pages
            .iter()
            .map(|p| backgrounds(p, color).len())
            .collect::<Vec<_>>()
    };
    assert_eq!(count(rgb(255, 0, 0)), [1, 0, 0]);
    assert_eq!(count(rgb(0, 255, 0)), [0, 1, 0]);
    let p = raster(&pages[1], 200, 100);
    assert_eq!(pixel(&p, 10, 70), [0, 255, 0]);
}

/// The text of the glyphs of a page, in paint order.
fn page_text(page: &Page) -> String {
    page.items
        .iter()
        .filter_map(|it| match it {
            Item::Glyph(g) => Some(g.runes.as_slice().iter().collect::<String>()),
            _ => None,
        })
        .collect()
}

// A paragraph with an atomic inline (an inline-block) that a page break
// splits keeps its lines in two parts: each line is on one page, and the
// atomic is on the page of its line. Before, the atomic made the paragraph
// split as a block of children, and both parts had all the lines.
#[test]
fn split_paragraph_with_an_atomic_inline_splits_its_lines() {
    let words: Vec<String> = (0..40).map(|i| format!("w{i:02}")).collect();
    let html = format!(
        "<html><body style='margin:0'><p style='margin:0; font-size:10px; line-height:20px'>\
         {} <span style='display:inline-block; width:4px; height:4px; \
         background:rgb(255,0,0)'></span> {}</p></body></html>",
        words[..20].join(" "),
        words[20..].join(" ")
    );
    let pages = pages(&html, 60.0, 100.0);
    assert!(pages.len() >= 2, "{}", pages.len());
    let texts: Vec<String> = pages.iter().map(page_text).collect();
    for w in &words {
        let on: Vec<usize> = (0..texts.len()).filter(|&i| texts[i].contains(w)).collect();
        assert_eq!(on.len(), 1, "{w} is on pages {on:?}: {texts:?}");
    }
    let red: usize = pages
        .iter()
        .map(|p| backgrounds(p, rgb(255, 0, 0)).len())
        .sum();
    assert_eq!(red, 1, "the inline-block is painted {red} times");
}

/// The body box of an HTML document.
fn body_box(html: &str) -> omnidoc_layout_css::BoxNode {
    let doc = Document::parse(html.as_bytes()).expect("the HTML parses");
    let tree = build(&doc, None, Media::Print);
    tree.root.children.last().cloned().expect("a body")
}

/// Gives the notes, in order, to the inline-block boxes of `node`.
fn attach_notes(node: &mut omnidoc_layout_css::BoxNode, notes: &mut Vec<String>) {
    for c in &mut node.children {
        if c.display == omnidoc_layout_css::DisplayKind::InlineBlock && !notes.is_empty() {
            c.footnote = Some(Arc::new(body_box(&notes.remove(0))));
        }
        attach_notes(c, notes);
    }
}

/// The pages of 200 by 100 points, with no margins, of a body whose
/// inline-blocks are the calls of `notes`; the separators have the
/// backgrounds green (2 points high) and blue (the continuation).
fn note_pages(body: &str, notes: &[&str]) -> Vec<Page> {
    let html = format!(
        "<html><head><style>@page {{ size: 200px 100px; margin: 0 }}</style></head>\
         <body style='margin:0'>{body}</body></html>"
    );
    let doc = Document::parse(html.as_bytes()).expect("the HTML parses");
    let mut tree = build(&doc, None, Media::Print);
    let mut notes: Vec<String> = notes
        .iter()
        .map(|n| format!("<html><body style='margin:0'>{n}</body></html>"))
        .collect();
    attach_notes(&mut tree.root, &mut notes);
    assert!(notes.is_empty(), "a note has no call");
    let sep = body_box(
        "<html><body style='margin:0'><div style='height:2px; background:rgb(0,255,0)'></div>\
         </body></html>",
    );
    let cont = body_box(
        "<html><body style='margin:0'><div style='height:2px; background:rgb(0,0,255)'></div>\
         </body></html>",
    );
    let mut engine = Engine::new(Arc::new(FaceCache::new()), None);
    let cfg = PagedConfig {
        paged: true,
        fallback_w: 200.0,
        fallback_h: 100.0,
        pages: tree.pages.clone(),
        footnotes: omnidoc_layout_css::FootnoteArea {
            separator: Some(&sep),
            continuation: Some(&cont),
        },
        ..PagedConfig::default()
    };
    engine.layout_paged_doc(&tree.root, &cfg).pages
}

const CALL: &str = "<span style='display:inline-block'></span>";

/// A paragraph of 10 point lines with the text `text`.
fn line_p(text: &str) -> String {
    format!("<p style='margin:0; font-size:10px; line-height:10px'>{text}</p>")
}

/// A block of `h` points with the background `rgb`.
fn colored(h: u32, rgb: &str) -> String {
    format!("<div style='height:{h}px; background:rgb({rgb})'></div>")
}

// A footnote is at the foot of the page of its call, under the separator,
// and not on the other pages.
#[test]
fn footnote_is_at_the_foot_of_the_page_of_its_call() {
    let body = format!(
        "{}{}{}",
        colored(60, "9,9,9"),
        colored(60, "9,9,9"),
        line_p(&format!("x{CALL}"))
    );
    let pages = note_pages(&body, &[&colored(20, "255,0,0")]);
    assert_eq!(pages.len(), 2);
    let on = |page: &Page, c| -> Vec<_> { backgrounds(page, c).iter().map(rect).collect() };
    assert!(on(&pages[0], rgb(255, 0, 0)).is_empty());
    assert_eq!(on(&pages[1], rgb(255, 0, 0)), [(0.0, 80.0, 200.0, 20.0)]);
    assert_eq!(on(&pages[1], rgb(0, 255, 0)), [(0.0, 78.0, 200.0, 2.0)]);
    assert!(on(&pages[0], rgb(0, 255, 0)).is_empty());
}

// Two notes of one page are in the order of their calls.
#[test]
fn two_footnotes_of_a_page_are_in_call_order() {
    let body = line_p(&format!("a{CALL} b{CALL}"));
    let pages = note_pages(&body, &[&colored(10, "255,0,0"), &colored(10, "0,0,200")]);
    assert_eq!(pages.len(), 1);
    let red = rect(&backgrounds(&pages[0], rgb(255, 0, 0))[0]);
    let blue = rect(&backgrounds(&pages[0], rgb(0, 0, 200))[0]);
    assert_eq!((red.1, blue.1), (80.0, 90.0));
}

// A note that cannot split (no lines) and does not fit under its call
// takes the line of its call to the next page.
#[test]
fn a_call_whose_whole_note_does_not_fit_moves_with_it() {
    let body = format!(
        "{}{}{}",
        colored(60, "9,9,9"),
        colored(60, "9,9,9"),
        line_p(&format!("x{CALL}"))
    );
    let pages = note_pages(&body, &[&colored(40, "255,0,0")]);
    assert_eq!(pages.len(), 3);
    assert!(!page_text(&pages[1]).contains('x'));
    assert!(page_text(&pages[2]).contains('x'));
    let red: Vec<_> = backgrounds(&pages[2], rgb(255, 0, 0))
        .iter()
        .map(rect)
        .collect();
    assert_eq!(red, [(0.0, 60.0, 200.0, 40.0)]);
}

// A note of lines that does not fit under its call splits: its first lines
// stay with the call, the rest is at the foot of the next page under the
// continuation separator. The text of the page ends above the notes.
#[test]
fn a_long_footnote_continues_on_the_next_page() {
    let body = format!(
        "{}{}{}",
        colored(60, "9,9,9"),
        colored(60, "9,9,9"),
        line_p(&format!("x{CALL}"))
    );
    let words: Vec<String> = (1..=6).map(|i| format!("n{i}")).collect();
    let pages = note_pages(&body, &[&line_p(&words.join("<br>"))]);
    assert_eq!(pages.len(), 3);
    let texts: Vec<String> = pages.iter().map(page_text).collect();
    assert!(texts[1].contains('x'));
    assert!(texts[1].contains("n1"), "{texts:?}");
    assert!(texts[2].contains("n6"), "{texts:?}");
    for w in &words {
        let on: Vec<usize> = (0..texts.len()).filter(|&i| texts[i].contains(w)).collect();
        assert_eq!(on.len(), 1, "{w} is on pages {on:?}: {texts:?}");
    }
    assert_eq!(backgrounds(&pages[1], rgb(0, 255, 0)).len(), 1);
    assert_eq!(backgrounds(&pages[2], rgb(0, 0, 255)).len(), 1);
    assert!(backgrounds(&pages[2], rgb(0, 255, 0)).is_empty());
}

// The rest of a long note goes on a page of notes only. That page has no
// flow, so a float of the last page of the text stays on that page.
#[test]
fn a_float_stays_on_its_page_when_the_notes_run_on() {
    let float = "<div style='float:right; width:10px; height:5px; background:rgb(255,0,0)'></div>";
    let body = format!("{float}{}", line_p(&format!("x{CALL}")));
    let words: Vec<String> = (1..=15).map(|i| format!("n{i}")).collect();
    let pages = note_pages(&body, &[&line_p(&words.join("<br>"))]);
    assert!(pages.len() >= 2, "{}", pages.len());
    assert!(page_text(&pages[0]).contains('x'));
    assert!(!page_text(&pages[1]).contains('x'));
    let red: Vec<usize> = pages
        .iter()
        .map(|p| backgrounds(p, rgb(255, 0, 0)).len())
        .collect();
    assert_eq!(red[0], 1, "the float is on pages {red:?}");
    assert_eq!(
        red.iter().sum::<usize>(),
        1,
        "the float is on pages {red:?}"
    );
}

// The copy of a repeated table header goes above the flow of the next page,
// but the page starts at the split line: a positioned box or a float whose
// top is just above the line stays on the page before it.
#[test]
fn a_box_just_above_a_table_split_stays_on_its_page() {
    // Rows of 20 pt from y=0 (the header is the first): the page of 300 pt
    // ends at the bottom of the row at 280, and the split line is at 300.
    let rows = "<tr><td></td></tr>".repeat(40);
    let html = format!(
        "<html><head><style>table {{ border-spacing: 0 }} td, th {{ padding: 0; height: 20px }}\
         </style></head><body style='margin:0'>\
         <div style='position:absolute; top:290px; left:300px; width:10px; height:5px; \
         background:rgb(255,0,0)'></div>\
         <div style='float:right; width:10px; height:5px; margin-top:285px; \
         background:rgb(0,0,255)'></div>\
         <table style='width:100px'><thead><tr><th></th></tr></thead><tbody>{rows}</tbody>\
         </table></body></html>"
    );
    let pages = pages(&html, 400.0, 300.0);
    let count = |color| {
        pages
            .iter()
            .map(|p| backgrounds(p, color).len())
            .collect::<Vec<_>>()
    };
    let first = |v: Vec<usize>| v.iter().position(|n| *n > 0);
    assert_eq!(first(count(rgb(255, 0, 0))), Some(0), "the positioned box");
    assert_eq!(first(count(rgb(0, 0, 255))), Some(0), "the float");
}

/// A lossless WebP file of 44 bytes with 13319 x 9633 pixels, from the fuzz
/// target open_webp. Its decode took 45 s in the fuzz build.
const WEBP_128_MPX: [u8; 44] = [
    0x52, 0x49, 0x46, 0x46, 0x3a, 0x01, 0x00, 0x00, 0x57, 0x45, 0x42, 0x50, 0x56, 0x50, 0x38, 0x4c,
    0x2d, 0x01, 0x00, 0x00, 0x2f, 0x06, 0x34, 0x68, 0x09, 0xcd, 0x55, 0x20, 0x22, 0x02, 0x99, 0x99,
    0x99, 0x99, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x34, 0x8f, 0x00,
];

// A layout reads the size of an image from the header of its file; the
// pixels are decoded only when a painter asks for them. A document that is
// opened and written as text does not decode its images.
#[test]
fn layout_reads_only_the_header_of_an_image() {
    let resource = omnidoc_resource::Resource {
        data: WEBP_128_MPX.to_vec(),
        content_type: "image/webp".into(),
    };
    let loader = omnidoc_resource::MapLoader([("a.webp".to_string(), resource)].into());
    let html =
        r#"<html><body style="margin:0"><img src="a.webp" style="width:100px"></body></html>"#;
    let doc = Document::parse(html.as_bytes()).expect("the HTML parses");
    let tree = build(&doc, Some(&loader), Media::Screen);
    let mut engine = Engine::new(Arc::new(FaceCache::new()), Some(&loader));
    engine.set_author_sheets(tree.author_sheets.clone());
    let pages = engine.layout_paged(&tree.root, 400.0, 0.0).pages;
    let images: Vec<_> = pages[0]
        .items
        .iter()
        .filter_map(|it| match it {
            Item::Image(i) => Some(i),
            _ => None,
        })
        .collect();
    assert_eq!(images.len(), 1);
    let image = &images[0];
    assert_eq!((image.img.width, image.img.height), (13319, 9633));
    // The height follows the ratio of the size in the header.
    assert!((image.h_pt - 100.0 * 9633.0 / 13319.0).abs() < 1e-6);
    assert!(!image.img.is_decoded());
}

/// A PNG chunk: its length, type, data and CRC-32.
fn png_chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut crc = !0u32;
    for &b in kind.iter().chain(data) {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    let len = u32::try_from(data.len()).expect("a short chunk");
    [&len.to_be_bytes()[..], kind, data, &(!crc).to_be_bytes()].concat()
}

/// The pages of an `<img>` of `src`, then a red block, with `png` as the
/// resource `a.png`.
fn image_then_block(png: Vec<u8>, src: &str) -> Vec<Page> {
    let resource = omnidoc_resource::Resource {
        data: png,
        content_type: "image/png".into(),
    };
    let loader = omnidoc_resource::MapLoader([("a.png".to_string(), resource)].into());
    let html = format!(
        "<html><body style='margin:0'><img src='{src}'>\
         <div style='height:10px; background:rgb(255,0,0)'></div></body></html>"
    );
    let doc = Document::parse(html.as_bytes()).expect("the HTML parses");
    let tree = build(&doc, Some(&loader), Media::Screen);
    let mut engine = Engine::new(Arc::new(FaceCache::new()), Some(&loader));
    engine.set_author_sheets(tree.author_sheets.clone());
    engine.layout_paged(&tree.root, 400.0, 0.0).pages
}

// A header that gives a size over the pixel cap of the decode is not used
// for the layout: the image lays out as one that failed to load, not as a
// box of 100000 x 100000 points with nothing painted in it.
#[test]
fn an_image_over_the_pixel_cap_lays_out_as_a_failed_image() {
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&100_000u32.to_be_bytes());
    ihdr.extend_from_slice(&100_000u32.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    let png = [
        &b"\x89PNG\r\n\x1a\n"[..],
        &png_chunk(b"IHDR", &ihdr),
        &png_chunk(b"IDAT", b"not zlib data"),
        &png_chunk(b"IEND", b""),
    ]
    .concat();
    let block = |pages: &[Page]| backgrounds(&pages[0], rgb(255, 0, 0)).first().map(rect);
    let huge = image_then_block(png, "a.png");
    let missing = image_then_block(Vec::new(), "missing.png");
    assert!(huge[0].items.iter().all(|it| !matches!(it, Item::Image(_))));
    assert_eq!(block(&huge), block(&missing));
}
