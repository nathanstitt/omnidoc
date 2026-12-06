//! The DPI of `render_page`: 0 or less is 72; a DPI that gives a size that
//! is not finite and positive is an error.

use std::sync::Arc;

use omnidoc_pdf::Document;
use omnidoc_raster::{render_page, Options, RasterError};

fn doc() -> Arc<Document> {
    let pdf = b"%PDF-1.4\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n2 0 obj<</Type/Pages/Kids[3 0 R]/Count 1>>endobj\n3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 72 36]>>endobj\ntrailer<</Root 1 0 R>>\n%%EOF\n";
    Arc::new(Document::parse(pdf.to_vec()).unwrap())
}

fn render(dpi: f64) -> Result<(u32, u32), RasterError> {
    let doc = doc();
    let page = doc.page(0).unwrap();
    render_page(
        &doc,
        page,
        &Options {
            dpi: Some(dpi),
            ..Default::default()
        },
    )
    .map(|p| (p.width, p.height))
}

#[test]
fn dpi() {
    assert_eq!(render(144.0), Ok((144, 72)));
    let page = doc();
    let unset = render_page(&page, page.page(0).unwrap(), &Options::default());
    assert_eq!(unset.map(|p| (p.width, p.height)), Ok((72, 36)));
    assert_eq!(render(0.0), Ok((72, 36)));
    assert_eq!(render(-5.0), Ok((72, 36)));
    assert!(matches!(
        render(f64::NAN),
        Err(RasterError::ScaledSize { width, height }) if width.is_nan() && height.is_nan()
    ));
    let e = render(f64::INFINITY).unwrap_err();
    assert_eq!(
        e,
        RasterError::ScaledSize {
            width: f64::INFINITY,
            height: f64::INFINITY
        }
    );
    assert_eq!(
        e.to_string(),
        "page size infxinf at the resolution is not positive"
    );
}
