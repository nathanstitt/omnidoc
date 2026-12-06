//! Documents built to use much memory or time. The input is user documents,
//! so each must open and raster within the limits of the layout.

use omnidoc::{Document, Format, OpenOptions, RasterOptions};

fn raster_first_page(format: Format, data: Vec<u8>) -> Document {
    let doc = Document::open_bytes_as(format, data, OpenOptions::new()).expect("it opens");
    let opts = RasterOptions {
        dpi: Some(20.0),
        ..Default::default()
    };
    doc.rasterize_page(0, &opts).expect("page 0 rasters");
    doc
}

/// A first row of 1000 cells that span 1000 columns, then 5000 short rows:
/// 10^9 grid slots with no limit. The table layout drops the cells past its
/// budget.
#[test]
fn wide_table_grid() {
    let mut html = String::from("<table><tr>");
    html.push_str(&"<td colspan=1000>w</td>".repeat(1000));
    html.push_str("</tr>");
    html.push_str(&"<tr><td>x</td></tr>".repeat(5000));
    html.push_str("</table>");
    raster_first_page(Format::Html, html.into_bytes());
}

/// `<col span>` makes columns with no cells.
#[test]
fn many_column_hints() {
    let html = format!(
        "<table>{}<tr><td>x</td></tr></table>",
        "<col span=1000>".repeat(20_000)
    );
    raster_first_page(Format::Html, html.into_bytes());
}
