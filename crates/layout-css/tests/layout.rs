//! Layout tests from HTML: each lays out a small document and checks the
//! items of its pages.

use std::sync::Arc;

use omnidoc_css::Media;
use omnidoc_html::Document;
use omnidoc_layout::{Item, Page, RuleItem};
use omnidoc_layout_css::{build, propagate_canvas_background, Engine};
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
