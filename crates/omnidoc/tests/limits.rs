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

/// The `GridTooLarge` error in the source chain of `err`, as (rows, cols,
/// limit).
fn grid_too_large(err: &omnidoc::Error) -> Option<(usize, usize, usize)> {
    let mut cause: Option<&(dyn std::error::Error + 'static)> = Some(err);
    while let Some(e) = cause {
        match e.downcast_ref::<omnidoc_xlsx::Error>() {
            Some(omnidoc_xlsx::Error::GridTooLarge { rows, cols, limit }) => {
                return Some((*rows, *cols, *limit))
            }
            _ => cause = e.source(),
        }
    }
    None
}

/// A sheet of two cells far apart: its used range is 100 x 20 cells, and
/// each is a bordered table cell of the layout.
fn far_apart_xlsx() -> Vec<u8> {
    let mut file = omnidoc_xlsx::File::new();
    let mut sheet = file.sheet("Sheet1").unwrap();
    sheet.set_string(1, 1, "a").unwrap();
    sheet.set_string(100, 20, "b").unwrap();
    file.save().unwrap()
}

/// The sheet cell budget counts the laid-out cells of a sheet, not its
/// cells with content: over the budget, the open fails with the error of
/// the reader cap, and the layout does not run.
#[test]
fn a_sheet_over_the_cell_budget_does_not_open() {
    let open = |budget| {
        Document::open_bytes_as(
            Format::Xlsx,
            far_apart_xlsx(),
            OpenOptions::new().sheet_cell_budget(budget),
        )
    };
    let err = open(1999).err().expect("over the budget");
    assert_eq!(grid_too_large(&err), Some((100, 20, 1999)), "{err:?}");
    assert!(open(2000).is_ok());
}
