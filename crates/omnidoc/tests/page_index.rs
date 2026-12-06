//! A page index past the last page is `ErrorKind::PageOutOfRange` for each
//! format, a PDF also (rule `pdf-page-out-of-range`).

use omnidoc::{Document, ErrorKind, Format, OpenOptions, PdfOptions, RasterOptions, SvgOptions};

fn pdf_document() -> Document {
    let html = Document::open_bytes_as(
        Format::Html,
        b"<p>one page</p>".to_vec(),
        OpenOptions::new(),
    )
    .expect("the HTML opens");
    let mut pdf = Vec::new();
    html.write_pdf(&mut pdf, &PdfOptions::default())
        .expect("the PDF is written");
    Document::open_bytes(pdf, OpenOptions::new()).expect("the PDF opens")
}

#[test]
fn pdf_page_past_the_end_is_page_out_of_range() {
    let doc = pdf_document();
    assert_eq!(doc.format(), Format::Pdf);
    let index = doc.page_count();
    let kinds = [
        doc.page_size(index).map(|_| ()).unwrap_err().kind(),
        doc.rasterize_page(index, &RasterOptions::default())
            .map(|_| ())
            .unwrap_err()
            .kind(),
        doc.write_svg(&mut Vec::new(), index, &SvgOptions::default())
            .unwrap_err()
            .kind(),
    ];
    assert_eq!(kinds, [ErrorKind::PageOutOfRange; 3]);
}
