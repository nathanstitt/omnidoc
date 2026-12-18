//! The XLSX and XLS frontends: the sheets of a workbook as HTML tables.

use std::collections::{HashMap, HashSet};
use std::fmt::Write;

use omnidoc_xlsx::{Cell, Sheet, Visibility, Workbook};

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
/// The count stops at that sheet and makes no HTML.
fn over_budget(sheets: &[&Sheet], budget: usize) -> Option<(usize, usize)> {
    first_over_budget(
        sheets.iter().map(|s| (s.cells.rows(), s.cells.cols())),
        budget,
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
    let mut covered: HashSet<(usize, usize)> = HashSet::new();
    for m in &s.merges {
        // Of two merges with the same origin, the later one wins.
        origin.insert((m.row, m.col), (m.row_span, m.col_span));
        for r in m.row..m.row + m.row_span {
            for c in m.col..m.col + m.col_span {
                if (r, c) != (m.row, m.col) {
                    covered.insert((r, c));
                }
            }
        }
    }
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
