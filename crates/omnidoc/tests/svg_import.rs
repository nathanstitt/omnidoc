//! The `@import` rules of an SVG `<style>` (CSS Cascade 4 §2.1, rule
//! `svg-style-import`): an SVG file and an inline `<svg>` read them with the
//! loader of the document; an SVG image (`<img>`) loads no other resource
//! (HTML, "SVG images": secure static mode).

use std::sync::Arc;

use omnidoc::{Document, OpenOptions, Pixmap, RasterOptions};
use omnidoc_resource::{LoadError, Resource, ResourceLoader};

/// `lime.css` gives a rect a lime fill; `deep.css` imports it.
struct Sheets;

impl ResourceLoader for Sheets {
    fn load(&self, reference: &str) -> Result<Resource, LoadError> {
        let (data, content_type) = match reference {
            "lime.css" => ("rect { fill: lime }", "text/css"),
            "deep.css" => ("@import 'lime.css';", "text/css"),
            "image.svg" => (IMPORTING_SVG, "image/svg+xml"),
            _ => return Err(LoadError::NotFound(reference.to_string())),
        };
        Ok(Resource {
            data: data.as_bytes().to_vec(),
            content_type: content_type.to_string(),
        })
    }
}

const IMPORTING_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="20"><style>@import url(deep.css); rect { stroke: none }</style><rect width="20" height="20" fill="red"/></svg>"#;

fn options() -> OpenOptions {
    OpenOptions::new()
        .bundled_fonts()
        .resource_loader(Arc::new(Sheets))
}

fn first_page(doc: &Document) -> Pixmap {
    let raster = RasterOptions {
        dpi: Some(72.0),
        bundled_fonts: true,
        ..Default::default()
    };
    doc.rasterize_page(0, &raster).expect("a raster")
}

/// The colour at (x, y), without alpha.
fn rgb(p: &Pixmap, x: u32, y: u32) -> [u8; 3] {
    let i = ((y * p.width + x) * 4) as usize;
    [p.data[i], p.data[i + 1], p.data[i + 2]]
}

#[test]
fn an_svg_file_reads_its_imports() {
    let doc = Document::open_bytes(IMPORTING_SVG.as_bytes().to_vec(), options()).expect("open");
    assert_eq!(rgb(&first_page(&doc), 10, 10), [0, 255, 0]);
}

#[test]
fn an_inline_svg_reads_its_imports() {
    let html = format!("<!doctype html><body style='margin:0'>{IMPORTING_SVG}</body>");
    let doc = Document::open_html_bytes(html.as_bytes(), options()).expect("open");
    assert_eq!(rgb(&first_page(&doc), 10, 10), [0, 255, 0]);
}

#[test]
fn an_svg_image_reads_no_import() {
    let html =
        "<!doctype html><body style='margin:0'><img src='image.svg' style='display:block'></body>";
    let doc = Document::open_html_bytes(html.as_bytes(), options()).expect("open");
    assert_eq!(rgb(&first_page(&doc), 10, 10), [255, 0, 0]);
}
