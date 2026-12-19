//! The XLSX and XLS frontends: the sheets of a workbook as HTML tables.

use std::collections::{HashMap, HashSet};
use std::fmt::Write;

use omnidoc_xlsx::{Cell, Merge, Sheet, Visibility, Workbook};

use crate::error::{Error, Repr};
use crate::frontends::escape_into;

/// The HTML of a workbook, before the HTML pipeline. `names` selects the
/// sheets (see `select_sheets`); `budget` is the most cells that the sheets
/// may lay out (see `OpenOptions::sheet_cell_budget`).
pub(crate) fn workbook_html(
    data: &[u8],
    names: &[String],
    budget: usize,
) -> Result<Vec<u8>, Error> {
    let wb = Workbook::open_bytes(data).map_err(Repr::Xlsx)?;
    let sheets = select_sheets(&wb, names)?;
    if let Some((rows, cols)) = over_budget(&sheets, budget) {
        let limit = budget;
        return Err(Repr::Xlsx(omnidoc_xlsx::Error::GridTooLarge { rows, cols, limit }).into());
    }
    Ok(workbook_to_html(&sheets))
}

/// The HTML of a legacy workbook, before the HTML pipeline. The .xls reader
/// gives the model of the .xlsx reader, so the rest is the XLSX frontend.
pub(crate) fn xls_workbook_html(
    data: &[u8],
    names: &[String],
    budget: usize,
) -> Result<Vec<u8>, Error> {
    let wb = omnidoc_xls::open_bytes(data).map_err(Repr::Xls)?;
    let sheets = select_sheets(&wb, names)?;
    if let Some((rows, cols)) = over_budget(&sheets, budget) {
        let limit = budget;
        return Err(Repr::Xls(omnidoc_xls::Error::GridTooLarge { rows, cols, limit }).into());
    }
    Ok(workbook_to_html(&sheets))
}

/// The used range (rows, columns) of the sheet at which the laid-out cells
/// of `sheets`, summed in order, pass `budget`; `None` within the budget.
/// Each place of a used range is a table cell of the layout, blank or not.
/// The areas of the merges (clipped to the range) are a second sum against
/// the same budget: the frontend writes each place of each merge, and the
/// merges of a valid sheet cover its range once at most, so only a sheet
/// with overlapping merges costs more than its range. The count stops at
/// that sheet and makes no HTML.
fn over_budget(sheets: &[&Sheet], budget: usize) -> Option<(usize, usize)> {
    let cells = first_over_budget(
        sheets.iter().map(|s| (s.cells.rows(), s.cells.cols())),
        budget,
    );
    cells.or_else(|| {
        let mut total: usize = 0;
        for s in sheets {
            let (rows, cols) = (s.cells.rows(), s.cells.cols());
            total = total.saturating_add(clipped_merge_area(&s.merges, rows, cols));
            if total > budget {
                return Some((rows, cols));
            }
        }
        None
    })
}

/// The sum of the areas of `merges`, each clipped to the range of `rows` ×
/// `cols` places; a merge with its first place outside the range has none.
fn clipped_merge_area(merges: &[Merge], rows: usize, cols: usize) -> usize {
    merges.iter().fold(0, |sum, m| {
        let (row_end, col_end) = clipped_end(m, rows, cols);
        let area = row_end
            .saturating_sub(m.row)
            .saturating_mul(col_end.saturating_sub(m.col));
        sum.saturating_add(area)
    })
}

/// The row and column after the last place of a merge in the range.
fn clipped_end(m: &Merge, rows: usize, cols: usize) -> (usize, usize) {
    (
        m.row.saturating_add(m.row_span).min(rows),
        m.col.saturating_add(m.col_span).min(cols),
    )
}

fn first_over_budget(
    sizes: impl IntoIterator<Item = (usize, usize)>,
    budget: usize,
) -> Option<(usize, usize)> {
    let mut total: usize = 0;
    for (rows, cols) in sizes {
        total = total.saturating_add(rows.saturating_mul(cols));
        if total > budget {
            return Some((rows, cols));
        }
    }
    None
}

/// The visible sheets, or the named sheets in the order
/// of the names (a hidden sheet too). A name that no sheet has is an error.
fn select_sheets<'a>(wb: &'a Workbook, names: &[String]) -> Result<Vec<&'a Sheet>, Error> {
    if names.is_empty() {
        return Ok(wb
            .sheets
            .iter()
            .filter(|s| s.visibility == Visibility::Visible)
            .collect());
    }
    // A later sheet with the same name wins.
    let by_name: HashMap<&str, &Sheet> = wb.sheets.iter().map(|s| (s.name.as_str(), s)).collect();
    names
        .iter()
        .map(|name| {
            by_name
                .get(name.as_str())
                .copied()
                .ok_or_else(|| Repr::SheetNotFound(name.clone()).into())
        })
        .collect()
}

/// An HTML document with a table for each sheet. A sheet has a heading only when there is more than
/// one sheet.
fn workbook_to_html(sheets: &[&Sheet]) -> Vec<u8> {
    let mut b = Vec::new();
    b.extend_from_slice(
        b"<!DOCTYPE html>\n<html>\n<head>\n<meta charset=\"utf-8\">\n<style>\n\
body { font-family: sans-serif; margin: 32px; }\n\
table { border-collapse: collapse; margin-bottom: 16px; }\n\
th, td { border: 1px solid #d0d7de; padding: 6px 13px; }\n\
</style>\n</head>\n<body>\n",
    );
    for s in sheets {
        if sheets.len() > 1 {
            b.extend_from_slice(b"<h2>");
            escape_into(&mut b, s.name.as_bytes());
            b.extend_from_slice(b"</h2>\n");
        }
        sheet_to_html(&mut b, s);
    }
    b.extend_from_slice(b"</body>\n</html>\n");
    b
}

/// Writes the table of a sheet. A merge is a colspan and a rowspan on its first cell;
/// the cells that it covers are not written.
fn sheet_to_html(b: &mut Vec<u8>, s: &Sheet) {
    if s.cells.is_empty() {
        return;
    }
    let mut origin: HashMap<(usize, usize), (usize, usize)> = HashMap::new();
    for m in &s.merges {
        // Of two merges with the same origin, the later one wins.
        origin.insert((m.row, m.col), (m.row_span, m.col_span));
    }
    let covered = covered_places(&s.merges, s.cells.rows(), s.cells.cols());
    b.extend_from_slice(b"<table>\n");
    for (r, row) in s.cells.iter_rows().enumerate() {
        b.extend_from_slice(b"<tr>");
        for (c, cell) in row.enumerate() {
            if covered.contains(&(r, c)) {
                continue;
            }
            let mut open = String::from("<td");
            if let Some(&(rows, cols)) = origin.get(&(r, c)) {
                if cols > 1 {
                    let _ = write!(open, " colspan=\"{cols}\"");
                }
                if rows > 1 {
                    let _ = write!(open, " rowspan=\"{rows}\"");
                }
            }
            let style = cell_style_attr(cell);
            if !style.is_empty() {
                // A caller can build a cell by hand, so the style values
                // are not known to be safe in an attribute.
                let style = omnidoc_xml::escape::Escape::MARKUP_ATTR.escape(&style);
                let _ = write!(open, " style=\"{style}\"");
            }
            open.push('>');
            b.extend_from_slice(open.as_bytes());
            escape_into(b, cell.text.as_bytes());
            b.extend_from_slice(b"</td>");
        }
        b.extend_from_slice(b"</tr>\n");
    }
    b.extend_from_slice(b"</table>\n");
}

/// The places of the used range (`rows` × `cols`) that a merge covers, but
/// its first place. A span in the file can reach past the range (a merge of
/// 2^34 places on a sheet of one cell), so each span is clipped to the
/// range: the set has at most as many places as the range, which the cell
/// budget has already capped. The caller has also checked the sum of the
/// clipped areas against the budget (`over_budget`), so the work is at
/// most the budget.
fn covered_places(merges: &[Merge], rows: usize, cols: usize) -> HashSet<(usize, usize)> {
    let mut covered = HashSet::new();
    for m in merges {
        let (row_end, col_end) = clipped_end(m, rows, cols);
        for r in m.row..row_end {
            for c in m.col..col_end {
                if (r, c) != (m.row, m.col) {
                    covered.insert((r, c));
                }
            }
        }
    }
    covered
}

/// The `style` attribute of a cell: bold, italic, a solid fill with an RGB
/// colour, and a left, center or right alignment. The caller escapes it.
fn cell_style_attr(c: &Cell) -> String {
    let st = &c.style;
    let mut parts: Vec<String> = Vec::new();
    if st.font.bold {
        parts.push("font-weight: bold".into());
    }
    if st.font.italic {
        parts.push("font-style: italic".into());
    }
    if st.fill.pattern == "solid" && !st.fill.fg.rgb.is_empty() {
        parts.push(format!("background-color: #{}", st.fill.fg.rgb));
    }
    if matches!(
        st.alignment.horizontal.as_str(),
        "left" | "center" | "right"
    ) {
        parts.push(format!("text-align: {}", st.alignment.horizontal));
    }
    parts.join("; ")
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use omnidoc_xlsx::Style;

    use super::*;

    // The count sums the sheets and stops at the sheet that passes the
    // budget: it reads no sheet after it.
    #[test]
    fn the_cell_count_stops_at_the_budget() {
        let sizes = [(10, 10), (5, 30), (1, 1)];
        assert_eq!(first_over_budget(sizes, 251), None);
        assert_eq!(first_over_budget(sizes, 250), Some((1, 1)));
        let mut read = 0;
        let counted = sizes.iter().map(|&s| {
            read += 1;
            s
        });
        assert_eq!(first_over_budget(counted, 249), Some((5, 30)));
        assert_eq!(read, 2);
        assert_eq!(
            first_over_budget([(usize::MAX, 2)], usize::MAX - 1),
            Some((usize::MAX, 2))
        );
    }

    // A merge span that reaches past the range covers only the places of
    // the range: the set never has more places than the range.
    #[test]
    fn a_merge_is_clipped_to_the_used_range() {
        let huge = Merge {
            row: 0,
            col: 1,
            row_span: 1 << 20,
            col_span: usize::MAX,
        };
        let covered = covered_places(&[huge], 3, 4);
        assert_eq!(covered.len(), 3 * 3 - 1);
        assert!(!covered.contains(&(0, 1)));
        let outside = Merge {
            row: 5,
            col: 0,
            row_span: 1 << 20,
            col_span: 1 << 20,
        };
        assert!(covered_places(&[outside], 3, 4).is_empty());
    }

    // The areas of the merges, clipped, are summed with no walk of a place.
    #[test]
    fn the_merge_area_is_the_clipped_sum() {
        let m = |row, col, row_span, col_span| Merge {
            row,
            col,
            row_span,
            col_span,
        };
        let merges = [
            m(0, 0, 2, 2),
            m(0, 0, 2, 2),
            m(1, 1, usize::MAX, usize::MAX),
        ];
        assert_eq!(clipped_merge_area(&merges, 3, 3), 4 + 4 + 4);
        assert_eq!(clipped_merge_area(&[m(5, 0, 9, 9)], 3, 3), 0);
        assert_eq!(
            clipped_merge_area(
                &[m(0, 0, usize::MAX, usize::MAX); 3],
                usize::MAX,
                usize::MAX
            ),
            usize::MAX
        );
    }

    #[test]
    fn style_attribute_is_escaped() {
        let mut style = Style::default();
        style.fill.pattern = "solid".into();
        style.fill.fg.rgb = "000000\"><script>x</script>".into();
        let sheet = Sheet {
            cells: omnidoc_xlsx::Cells::from_rows(vec![vec![Cell {
                text: "a".into(),
                style: Arc::new(style),
                ..Cell::default()
            }]]),
            ..Sheet::default()
        };
        let mut html = Vec::new();
        sheet_to_html(&mut html, &sheet);
        let html = String::from_utf8(html).unwrap();
        assert!(!html.contains("<script>"), "{html}");
        assert!(html.contains("&quot;&gt;&lt;script&gt;"), "{html}");
    }
}
