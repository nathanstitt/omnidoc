//! The DPI of `render_page` (Go `raster.RenderPage`): 0 or less is 72; a
//! DPI that gives a size that is not finite and positive is an error.

use std::sync::Arc;

use omnidoc_pdf::Document;
use omnidoc_raster::{render_page, Options};

fn doc() -> Arc<Document> {
    let pdf = b"%PDF-1.4\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n2 0 obj<</Type/Pages/Kids[3 0 R]/Count 1>>endobj\n3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 72 36]>>endobj\ntrailer<</Root 1 0 R>>\n%%EOF\n";
    Arc::new(Document::parse(pdf.to_vec()).unwrap())
}

fn render(dpi: f64) -> Result<(u32, u32), String> {
    let doc = doc();
    let page = doc.page(0).unwrap();
    render_page(
        &doc,
        page,
        &Options {
            dpi,
            ..Default::default()
        },
    )
    .map(|p| (p.width, p.height))
    .map_err(|e| e.to_string())
}

#[test]
fn dpi() {
    assert_eq!(render(144.0), Ok((144, 72)));
    assert_eq!(render(0.0), Ok((72, 36)));
    assert_eq!(render(-5.0), Ok((72, 36)));
    assert_eq!(
        render(f64::NAN),
        Err("raster: degenerate scaled size NaNxNaN".into())
    );
    assert_eq!(
        render(f64::INFINITY),
        Err("raster: degenerate scaled size +Infx+Inf".into())
    );
}
