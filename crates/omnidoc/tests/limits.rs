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
/// cells with content: over the budget, the open fails with the
/// `GridTooLarge` error of the reader, and the layout does not run.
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

/// A sheet of one cell at XFD1048576, the last place of a sheet.
fn last_place_xlsx() -> Vec<u8> {
    let mut file = omnidoc_xlsx::File::new();
    let mut sheet = file.sheet("Sheet1").unwrap();
    sheet.set_string(1_048_576, 16_384, "z").unwrap();
    file.save().unwrap()
}

/// The reader opens a sheet of one cell at the last place (it is sparse),
/// and the omnidoc open fails it under the default budget: its range is
/// 2^34 cells to lay out.
#[test]
fn a_cell_at_the_last_place_opens_in_the_reader_but_not_in_omnidoc() {
    let data = last_place_xlsx();
    let wb = omnidoc_xlsx::Workbook::open_bytes(&data).expect("the reader opens it");
    assert_eq!(wb.sheets[0].cells.stored_len(), 1);
    let err = Document::open_bytes_as(Format::Xlsx, data, OpenOptions::new())
        .err()
        .expect("over the default budget");
    let limit = omnidoc_xlsx::MAX_GRID_CELLS;
    assert_eq!(
        grid_too_large(&err),
        Some((1_048_576, 16_384, limit)),
        "{err:?}"
    );
}

/// A sheet of 10 x 10 cells and 200 merges of the whole range: the merges
/// overlap (no valid file has that), and the work to write them is the sum
/// of their areas, 20 000 places.
fn overlapping_merges_xlsx() -> Vec<u8> {
    let mut file = omnidoc_xlsx::File::new();
    let mut sheet = file.sheet("Sheet1").unwrap();
    sheet.set_string(1, 1, "a").unwrap();
    sheet.set_string(10, 10, "b").unwrap();
    let all = omnidoc_xlsx::parse_range("A1:J10").unwrap();
    sheet.set_merges(&vec![all; 200]);
    file.save().unwrap()
}

/// The sum of the merge areas counts against the sheet cell budget, and
/// the count is made before a place of a merge is written.
#[test]
fn overlapping_merges_over_the_cell_budget_do_not_open() {
    let open = |budget| {
        Document::open_bytes_as(
            Format::Xlsx,
            overlapping_merges_xlsx(),
            OpenOptions::new().sheet_cell_budget(budget),
        )
    };
    let err = open(5000).err().expect("the merges are over the budget");
    assert_eq!(grid_too_large(&err), Some((10, 10, 5000)), "{err:?}");
    assert!(open(20_000).is_ok());
}

/// Rows of `sep`-separated text: a first row of `cols` fields, then
/// `rows - 1` rows of one field.
fn ragged_rows(sep: u8, rows: usize, cols: usize) -> Vec<u8> {
    let mut data = vec![b'a'];
    data.extend(std::iter::repeat_n([sep, b'a'], cols - 1).flatten());
    data.push(b'\n');
    data.extend(std::iter::repeat_n(*b"a\n", rows - 1).flatten());
    data
}

/// The CSV and TSV readers pad each row to the widest, and each place is a
/// bordered table cell: a ragged CSV of 100 rows, one of them 20 fields
/// wide, lays out 2000 cells. The sheet cell budget counts them, as for a
/// sheet (a fuzz input of 30 KB made 24 800 such cells: 11 s in the fuzz
/// build).
#[test]
fn a_csv_over_the_cell_budget_does_not_open() {
    for (format, sep) in [(Format::Csv, b','), (Format::Tsv, b'\t')] {
        let open = |budget| {
            Document::open_bytes_as(
                format,
                ragged_rows(sep, 100, 20),
                OpenOptions::new().sheet_cell_budget(budget),
            )
        };
        let res = open(1999);
        let over = res.as_ref().err().and_then(grid_too_large);
        assert_eq!(over, Some((100, 20, 1999)), "{format}: {:?}", res.err());
        let text = res.err().map(|e| e.to_string());
        let want = format!("read {}", format.as_str().to_ascii_uppercase());
        assert_eq!(text, Some(want));
        assert!(open(2000).is_ok(), "{format}");
    }
}

/// One row of 100 000 fields and 100 000 short rows: 10^10 places to pad.
/// The budget is checked before the padding.
#[test]
fn a_ragged_csv_of_ten_billion_cells_fails_before_its_padding() {
    let data = ragged_rows(b',', 100_000, 100_000);
    let err = Document::open_bytes_as(Format::Csv, data, OpenOptions::new())
        .err()
        .expect("over the default budget");
    let limit = omnidoc_xlsx::MAX_GRID_CELLS;
    assert_eq!(
        grid_too_large(&err),
        Some((100_000, 100_000, limit)),
        "{err:?}"
    );
}
