//! The editor of one worksheet.

use std::collections::HashMap;

use omnidoc_xml::number::{format_g, parse_float};

use super::{found_mut, indexed, remove_children, File};
use crate::coords::{cell_ref, parse_range, Range};
use crate::dom::Element;
use crate::parse::{
    int_or_limit, normalize_rgb, on_off, on_off_default, parse_ref, MAX_SHEET_COLS, MAX_SHEET_ROWS,
};
use crate::{numfmt, DateTime, Error, Value, Visibility};

/// The child sequence of `CT_Worksheet` (ECMA-376): an element that a part
/// does not have is inserted at its place in it.
pub(crate) const WORKSHEET_ORDER: &[&str] = &[
    "sheetPr",
    "dimension",
    "sheetViews",
    "sheetFormatPr",
    "cols",
    "sheetData",
    "sheetCalcPr",
    "sheetProtection",
    "protectedRanges",
    "scenarios",
    "autoFilter",
    "sortState",
    "dataConsolidate",
    "customSheetViews",
    "mergeCells",
    "phoneticPr",
    "conditionalFormatting",
    "dataValidations",
    "hyperlinks",
    "printOptions",
    "pageMargins",
    "pageSetup",
    "headerFooter",
    "rowBreaks",
    "colBreaks",
    "customProperties",
    "cellWatches",
    "ignoredErrors",
    "smartTags",
    "drawing",
    "legacyDrawing",
    "legacyDrawingHF",
    "picture",
    "oleObjects",
    "controls",
    "webPublishItems",
    "tableParts",
    "extLst",
];

/// The limits of Excel for the default sizes of a sheet.
const MAX_ROW_HEIGHT_PT: f64 = 409.0;
const MAX_COL_WIDTH_CHARS: f64 = 255.0;

/// A typed read of one cell through the editor.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CellData {
    pub value: Value,
    pub formula: String,
    pub style_id: i64,
}

/// The editor of one worksheet, from [`File::sheet`].
/// Rows and columns are one-based.
pub struct SheetEdit<'a> {
    pub(super) file: &'a mut File,
    pub(super) part: String,
    name: String,
}

/// A cell of the sheet: row 1 to 1048576, column 1 to 16384.
pub(super) fn check_cell(row: i64, col: i64) -> Result<(), Error> {
    if (1..=MAX_SHEET_ROWS).contains(&row) && (1..=MAX_SHEET_COLS).contains(&col) {
        Ok(())
    } else {
        Err(Error::CellOutOfRange { row, col })
    }
}

/// A row of the sheet: 1 to 1048576.
pub(super) fn check_row(row: i64) -> Result<(), Error> {
    if (1..=MAX_SHEET_ROWS).contains(&row) {
        Ok(())
    } else {
        Err(Error::RowOutOfRange(row))
    }
}

/// A column of the sheet: 1 to 16384.
pub(super) fn check_col(col: i64) -> Result<(), Error> {
    if (1..=MAX_SHEET_COLS).contains(&col) {
        Ok(())
    } else {
        Err(Error::ColumnOutOfRange(col))
    }
}

impl<'a> SheetEdit<'a> {
    pub(super) fn new(file: &'a mut File, part: String, name: String) -> Self {
        SheetEdit { file, part, name }
    }

    /// The name of the sheet.
    pub fn name(&self) -> &str {
        &self.name
    }

    pub(super) fn doc(&mut self) -> Result<&Element, Error> {
        self.file.root(&self.part)
    }

    pub(super) fn doc_mut(&mut self) -> Result<&mut Element, Error> {
        self.file.root_mut(&self.part)
    }

    /// Renames the sheet, and the sheet references in its built-in names.
    /// A name that another sheet has is refused.
    pub fn set_name(&mut self, name: &str) -> Result<(), Error> {
        if name == self.name {
            return Ok(());
        }
        if self.file.sheet_element(name).is_ok() {
            return Err(Error::SheetExists(name.to_string()));
        }
        self.file
            .sheet_element_mut(&self.name)?
            .create_attr("name", name);
        let old = std::mem::replace(&mut self.name, name.to_string());
        self.file.rename_local_builtin_names(&old, name);
        Ok(())
    }

    /// The visibility of the sheet from its `state`; visible when the
    /// sheet element is not found.
    pub fn visibility(&mut self) -> Visibility {
        let Ok(el) = self.file.sheet_element(&self.name) else {
            return Visibility::Visible;
        };
        match el.attr_or("state", "") {
            "hidden" => Visibility::Hidden,
            "veryHidden" => Visibility::VeryHidden,
            _ => Visibility::Visible,
        }
    }

    /// Sets the visibility of the sheet. Hiding the last visible sheet is
    /// refused.
    pub fn set_visibility(&mut self, v: Visibility) -> Result<(), Error> {
        let el = self.file.sheet_element(&self.name)?;
        let visible = super::is_visible(&el);
        if v != Visibility::Visible && visible && self.file.visible_count() <= 1 {
            return Err(Error::LastVisibleSheet);
        }
        let el = self.file.sheet_element_mut(&self.name)?;
        match v {
            Visibility::Visible => el.remove_attr("state"),
            Visibility::Hidden => el.create_attr("state", "hidden"),
            Visibility::VeryHidden => el.create_attr("state", "veryHidden"),
        }
        Ok(())
    }

    /// The tab colour: "RRGGBB", or "".
    pub fn tab_color_rgb(&mut self) -> String {
        self.doc()
            .ok()
            .and_then(|r| r.child("sheetPr"))
            .and_then(|pr| pr.child("tabColor"))
            .map(|tc| normalize_rgb(tc.attr_or("rgb", "")))
            .unwrap_or_default()
    }

    /// Sets the tab colour: "RRGGBB"; "" removes the colour.
    pub fn set_tab_color(&mut self, rgb: &str) {
        let Ok(root) = self.doc_mut() else {
            return;
        };
        if rgb.is_empty() {
            if let Some(pr) = root.child_mut("sheetPr") {
                remove_children(pr, |e| e.tag == "tabColor");
                if pr.elements().next().is_none() && pr.attrs.is_empty() {
                    root.remove_child_named("sheetPr");
                }
            }
            return;
        }
        let pr = root.ensure_child_in_order("sheetPr", WORKSHEET_ORDER);
        let tc = pr.ensure_child_in_order("tabColor", &["tabColor", "outlinePr", "pageSetUpPr"]);
        tc.create_attr("rgb", &format!("FF{}", omnidoc_xml::case::to_upper(rgb)));
    }

    /// The frozen rows and columns; (0, 0) when no pane is frozen. A split
    /// is a `double` in the schema, so `2.0` is 2, as the reader reads it.
    pub fn frozen(&mut self) -> (i64, i64) {
        let pane = self
            .doc()
            .ok()
            .and_then(|r| r.child("sheetViews"))
            .and_then(|v| v.child("sheetView"))
            .and_then(|v| v.child("pane"));
        let split =
            |p: &Element, key: &str| parse_float(p.attr_or(key, "")).map_or(0, |f| f as i64);
        match pane {
            Some(p) if matches!(p.attr_or("state", ""), "frozen" | "frozenSplit") => {
                (split(p, "ySplit"), split(p, "xSplit"))
            }
            _ => (0, 0),
        }
    }

    /// Freezes the top rows and left columns; (0, 0) removes
    /// the pane. The cell after the pane must be in the sheet: rows 0 to
    /// 1048575 and columns 0 to 16383, else an error.
    pub fn set_frozen(&mut self, rows: i64, cols: i64) -> Result<(), Error> {
        if !(0..MAX_SHEET_ROWS).contains(&rows) || !(0..MAX_SHEET_COLS).contains(&cols) {
            return Err(Error::FrozenPane { rows, cols });
        }
        let root = self.doc_mut()?;
        let views = root.ensure_child_in_order("sheetViews", WORKSHEET_ORDER);
        let created = views.index_of("sheetView").is_none();
        let view = views.ensure_child_in_order("sheetView", &["sheetView", "extLst"]);
        if created {
            view.create_attr("workbookViewId", "0");
        }
        remove_children(view, |e| e.tag == "pane");
        if rows == 0 && cols == 0 {
            return Ok(());
        }
        let mut pane = Element::new("pane");
        if cols > 0 {
            pane.create_attr("xSplit", &cols.to_string());
        }
        if rows > 0 {
            pane.create_attr("ySplit", &rows.to_string());
        }
        pane.create_attr("topLeftCell", &cell_ref(rows + 1, cols + 1));
        pane.create_attr("activePane", active_pane(rows, cols));
        pane.create_attr("state", "frozen");
        // pane is the first child element of sheetView.
        view.insert_child_at(0, pane);
        Ok(())
    }

    /// True when the first sheet view shows grid lines, or when there is
    /// no view.
    pub fn show_grid_lines(&mut self) -> bool {
        self.doc()
            .ok()
            .and_then(|r| r.child("sheetViews"))
            .and_then(|v| v.child("sheetView"))
            .is_none_or(|v| on_off_default(v.attr_or("showGridLines", ""), true))
    }

    /// Shows or hides the grid lines on each sheet view.
    pub fn set_show_grid_lines(&mut self, show: bool) {
        if self.grid_lines_uniform(show) {
            return;
        }
        let Ok(root) = self.doc_mut() else {
            return;
        };
        let views = root.ensure_child_in_order("sheetViews", WORKSHEET_ORDER);
        if views.index_of("sheetView").is_none() {
            views
                .create_element("sheetView")
                .create_attr("workbookViewId", "0");
        }
        for view in views.elements_mut().filter(|e| e.tag == "sheetView") {
            if show {
                view.remove_attr("showGridLines");
            } else {
                view.create_attr("showGridLines", "0");
            }
        }
    }

    fn grid_lines_uniform(&mut self, show: bool) -> bool {
        let Ok(root) = self.doc() else {
            return false;
        };
        let list: Vec<&Element> = root
            .child("sheetViews")
            .map(|v| v.children_named("sheetView").collect())
            .unwrap_or_default();
        if list.is_empty() {
            return show;
        }
        list.iter()
            .all(|v| on_off_default(v.attr_or("showGridLines", ""), true) == show)
    }

    /// The `defaultRowHeight` of `sheetFormatPr` in
    /// points, or 0.
    pub fn default_row_height(&mut self) -> f64 {
        self.doc()
            .ok()
            .and_then(|r| r.child("sheetFormatPr"))
            .and_then(|pr| parse_float(pr.attr_or("defaultRowHeight", "")))
            .unwrap_or(0.0)
    }

    /// The default column width: the declared width, else the width from
    /// `baseColWidth` and the default font.
    pub fn default_col_width(&mut self) -> f64 {
        let mut base = crate::colwidth::DEFAULT_BASE_COL_WIDTH;
        if let Ok(root) = self.doc() {
            if let Some(pr) = root.child("sheetFormatPr") {
                if let Some(w) = parse_float(pr.attr_or("defaultColWidth", "")) {
                    if w > 0.0 {
                        return w;
                    }
                }
                if let Ok(n) = pr.attr_or("baseColWidth", "").parse::<i64>() {
                    if (0..=255).contains(&n) {
                        base = n;
                    }
                }
            }
        }
        let font = self.file.default_font();
        crate::colwidth::derived_default_col_width(base, &font)
    }

    /// Sets the default row height, with `customHeight="1"`. A height out
    /// of 0 < pt <= 409 is an error.
    pub fn set_default_row_height(&mut self, pt: f64) -> Result<(), Error> {
        if !(pt > 0.0 && pt <= MAX_ROW_HEIGHT_PT) {
            return Err(Error::DefaultRowHeight(pt));
        }
        if self.default_row_height() == pt {
            let custom = self
                .doc()
                .ok()
                .and_then(|r| r.child("sheetFormatPr"))
                .is_some_and(|pr| on_off(pr.attr_or("customHeight", "")));
            if custom {
                return Ok(());
            }
        }
        let pr = self.sheet_format_pr()?;
        pr.create_attr("defaultRowHeight", &numfmt::general(pt));
        pr.create_attr("customHeight", "1");
        Ok(())
    }

    /// Sets the default column width. A width out of 0 < chars <= 255 is
    /// an error.
    pub fn set_default_col_width(&mut self, chars: f64) -> Result<(), Error> {
        if !(chars > 0.0 && chars <= MAX_COL_WIDTH_CHARS) {
            return Err(Error::DefaultColWidth(chars));
        }
        let same = self
            .doc()
            .ok()
            .and_then(|r| r.child("sheetFormatPr"))
            .and_then(|pr| parse_float(pr.attr_or("defaultColWidth", "")))
            .is_some_and(|w| w == chars);
        if same {
            return Ok(());
        }
        let pr = self.sheet_format_pr()?;
        pr.create_attr("defaultColWidth", &numfmt::general(chars));
        Ok(())
    }

    /// The `sheetFormatPr` element, for a change; a new one has the
    /// default row height of Excel for the default font.
    fn sheet_format_pr(&mut self) -> Result<&mut Element, Error> {
        let font = self.file.default_font();
        let root = self.doc_mut()?;
        let created = root.index_of("sheetFormatPr").is_none();
        let pr = root.ensure_child_in_order("sheetFormatPr", WORKSHEET_ORDER);
        if created {
            pr.create_attr(
                "defaultRowHeight",
                &numfmt::general(crate::colwidth::excel_default_row_height(&font)),
            );
        }
        Ok(pr)
    }

    /// The merged ranges. A range that does not parse is skipped.
    pub fn merges(&mut self) -> Vec<Range> {
        self.doc()
            .ok()
            .and_then(|r| r.child("mergeCells"))
            .map(|mc| {
                mc.children_named("mergeCell")
                    .filter_map(|m| parse_range(m.attr_or("ref", "")).ok())
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Puts these ranges in place of all the merges; none
    /// removes the element.
    pub fn set_merges(&mut self, ranges: &[Range]) {
        let Ok(root) = self.doc_mut() else {
            return;
        };
        remove_children(root, |e| e.tag == "mergeCells");
        if ranges.is_empty() {
            return;
        }
        let mc = root.ensure_child_in_order("mergeCells", WORKSHEET_ORDER);
        mc.create_attr("count", &ranges.len().to_string());
        for r in ranges {
            mc.create_element("mergeCell")
                .create_attr("ref", &r.to_string());
        }
    }

    /// The declared used range.
    pub fn dimension(&mut self) -> Option<Range> {
        self.doc()
            .ok()
            .and_then(|r| r.child("dimension"))
            .and_then(|d| parse_range(d.attr_or("ref", "")).ok())
    }

    /// Sets the declared used range.
    pub fn set_dimension(&mut self, r: Range) {
        if let Ok(root) = self.doc_mut() {
            root.ensure_child_in_order("dimension", WORKSHEET_ORDER)
                .create_attr("ref", &r.to_string());
        }
    }

    /// The explicit height of a row in points.
    pub fn row_height(&mut self, row: i64) -> Option<f64> {
        let el = self.find_row(row)?;
        let ht = el.attr_or("ht", "");
        if ht.is_empty() {
            return None;
        }
        parse_float(ht)
    }

    /// Sets the explicit height of a row in points. A row out of the sheet
    /// is an error.
    pub fn set_row_height(&mut self, row: i64, pts: f64) -> Result<(), Error> {
        let el = self.ensure_row(row)?;
        el.create_attr("ht", &numfmt::general(pts));
        el.create_attr("customHeight", "1");
        Ok(())
    }

    /// Removes the explicit height of a row. A row out of the sheet is an
    /// error.
    pub fn clear_row_height(&mut self, row: i64) -> Result<(), Error> {
        check_row(row)?;
        if self.find_row(row).is_some() {
            if let Some(el) = self.row_mut(row) {
                el.remove_attr("ht");
                el.remove_attr("customHeight");
            }
        }
        Ok(())
    }

    /// True when the row is hidden.
    pub fn row_hidden(&mut self, row: i64) -> bool {
        self.find_row(row)
            .is_some_and(|el| on_off(el.attr_or("hidden", "")))
    }

    /// Hides or shows a row (1 <= row <= 1048576). Showing a row drops a row
    /// element that has nothing else.
    pub fn set_row_hidden(&mut self, row: i64, hidden: bool) -> Result<(), Error> {
        check_row(row)?;
        if self.row_hidden(row) == hidden {
            return Ok(());
        }
        self.doc_mut()?;
        if hidden {
            self.ensure_row(row)?.create_attr("hidden", "1");
            return Ok(());
        }
        let Some(sd) = self.sheet_data_mut() else {
            return Ok(());
        };
        if let Some(i) = row_index(sd, row) {
            let el = found_mut(sd, i)?;
            el.remove_attr("hidden");
            if is_bare_row(el) {
                sd.remove_at(i);
            }
        }
        Ok(())
    }

    /// The explicit width of a column in characters.
    pub fn col_width(&mut self, col: i64) -> Option<f64> {
        let cols = self.doc().ok()?.child("cols")?;
        for c in cols.children_named("col") {
            let (lo, hi) = col_span(c);
            if col >= lo && col <= hi {
                let w = c.attr_or("width", "");
                if !w.is_empty() {
                    return parse_float(w);
                }
            }
        }
        None
    }

    /// Sets the explicit width of a column in characters. A `col` range
    /// that covers the column is split.
    /// A column out of the sheet is an error.
    pub fn set_col_width(&mut self, col: i64, chars: f64) -> Result<(), Error> {
        check_col(col)?;
        let root = self.doc_mut()?;
        let cols = root.ensure_child_in_order("cols", WORKSHEET_ORDER);
        let el = match isolate_col(cols, col) {
            Some(i) => found_mut(cols, i)?,
            None => {
                let mut el = Element::new("col");
                el.create_attr("min", &col.to_string());
                el.create_attr("max", &col.to_string());
                insert_col_sorted(cols, el)
            }
        };
        el.create_attr("width", &numfmt::general(chars));
        el.create_attr("customWidth", "1");
        Ok(())
    }

    /// Removes the explicit width of a column. A `col` that stays (for a
    /// style or a hidden flag) gets the default width with no
    /// `customWidth`, which reads as no width. A column out of the sheet is
    /// an error.
    pub fn clear_col_width(&mut self, col: i64) -> Result<(), Error> {
        check_col(col)?;
        let default_width = numfmt::general(self.default_col_width());
        let root = self.doc_mut()?;
        let Some(ci) = root.index_of("cols") else {
            return Ok(());
        };
        let cols = found_mut(root, ci)?;
        if let Some(i) = isolate_col(cols, col) {
            let el = found_mut(cols, i)?;
            el.remove_attr("width");
            el.remove_attr("customWidth");
            if is_default_col(el, "") {
                cols.remove_at(i);
            } else {
                el.create_attr("width", &default_width);
            }
        }
        if cols.elements().next().is_none() {
            root.remove_at(ci);
        }
        Ok(())
    }

    /// Gives a column the xf `idx`. A `col` range that covers the column
    /// is split (see `col_with_width` for its width).
    pub(super) fn set_col_style_index(&mut self, col: i64, idx: i64) -> Result<(), Error> {
        check_col(col)?;
        let default_width = numfmt::general(self.default_col_width());
        let root = self.doc_mut()?;
        let cols = root.ensure_child_in_order("cols", WORKSHEET_ORDER);
        let el = col_with_width(cols, col, &default_width)?;
        el.create_attr("style", &idx.to_string());
        Ok(())
    }

    /// Removes the style of a column. A column out of the sheet is an
    /// error.
    pub fn clear_col_style(&mut self, col: i64) -> Result<(), Error> {
        check_col(col)?;
        let default_width = numfmt::general(self.default_col_width());
        let root = self.doc_mut()?;
        let Some(ci) = root.index_of("cols") else {
            return Ok(());
        };
        let cols = found_mut(root, ci)?;
        if let Some(i) = isolate_col(cols, col) {
            let el = found_mut(cols, i)?;
            el.remove_attr("style");
            if is_default_col(el, &default_width) {
                cols.remove_at(i);
            }
        }
        if cols.elements().next().is_none() {
            root.remove_at(ci);
        }
        Ok(())
    }

    /// True when the column is hidden.
    pub fn col_hidden(&mut self, col: i64) -> bool {
        self.doc()
            .ok()
            .and_then(|r| r.child("cols"))
            .and_then(|cols| find_col(cols, col).and_then(|i| cols.element_at(i)))
            .is_some_and(|c| on_off(c.attr_or("hidden", "")))
    }

    /// Hides or shows a column (1 <= col <= 16384).
    pub fn set_col_hidden(&mut self, col: i64, hidden: bool) -> Result<(), Error> {
        check_col(col)?;
        if self.col_hidden(col) == hidden {
            return Ok(());
        }
        let default_width = numfmt::general(self.default_col_width());
        let root = self.doc_mut()?;
        if !hidden {
            // A shown column was hidden, so a range covers it.
            let Some(ci) = root.index_of("cols") else {
                return Ok(());
            };
            let cols = found_mut(root, ci)?;
            if let Some(i) = isolate_col(cols, col) {
                let c = found_mut(cols, i)?;
                c.remove_attr("hidden");
                if is_default_col(c, &default_width) {
                    cols.remove_at(i);
                }
            }
            if cols.elements().next().is_none() {
                root.remove_at(ci);
            }
            return Ok(());
        }
        let cols = root.ensure_child_in_order("cols", WORKSHEET_ORDER);
        let c = col_with_width(cols, col, &default_width)?;
        c.create_attr("hidden", "1");
        Ok(())
    }

    /// The `sheetData` element, for a change (created when a
    /// part has none).
    pub(super) fn sheet_data_mut(&mut self) -> Option<&mut Element> {
        Some(
            self.doc_mut()
                .ok()?
                .ensure_child_in_order("sheetData", WORKSHEET_ORDER),
        )
    }

    /// The row element of a one-based row.
    pub(super) fn find_row(&mut self, row: i64) -> Option<&Element> {
        let sd = self.doc().ok()?.child("sheetData")?;
        row_index(sd, row).and_then(|i| sd.element_at(i))
    }

    /// The row element of a row that exists, for a change.
    fn row_mut(&mut self, row: i64) -> Option<&mut Element> {
        let sd = self.sheet_data_mut()?;
        let i = row_index(sd, row)?;
        sd.element_at_mut(i)
    }

    /// The row element, inserted in row order when absent. A row out of the
    /// sheet is an error, and so is a sheet part that does not parse.
    pub(super) fn ensure_row(&mut self, row: i64) -> Result<&mut Element, Error> {
        check_row(row)?;
        let sd = self
            .doc_mut()?
            .ensure_child_in_order("sheetData", WORKSHEET_ORDER);
        let mut before = None;
        let mut hit = None;
        for (i, el) in indexed(sd, "row") {
            let n = int_or_limit(el.attr_or("r", "0"));
            if n == row {
                hit = Some(i);
                break;
            }
            if n > row && before.is_none() {
                before = Some(i);
            }
        }
        if let Some(i) = hit {
            return found_mut(sd, i);
        }
        let mut el = Element::new("row");
        el.create_attr("r", &row.to_string());
        Ok(match before {
            Some(i) => sd.insert_child_at(i, el),
            None => sd.add_child(el),
        })
    }

    /// The cell element, created and cleared of its value.
    fn cell_for(&mut self, row: i64, col: i64) -> Result<&mut Element, Error> {
        check_cell(row, col)?;
        self.ensure_row(row)?;
        self.file.invalidate_calc();
        let row_el = self.ensure_row(row)?;
        let c = ensure_cell(row_el, row, col)?;
        reset_cell(c);
        Ok(c)
    }

    /// Sets the cell to an inline string (the shared strings stay as they
    /// are).
    pub fn set_string(&mut self, row: i64, col: i64, v: &str) -> Result<(), Error> {
        let c = self.cell_for(row, col)?;
        c.create_attr("t", "inlineStr");
        let t = c.create_element("is").create_element("t");
        if v.trim() != v {
            t.create_attr("xml:space", "preserve");
        }
        t.set_text(v);
        Ok(())
    }

    /// Sets the cell to a number.
    pub fn set_number(&mut self, row: i64, col: i64, v: f64) -> Result<(), Error> {
        let c = self.cell_for(row, col)?;
        c.create_element("v").set_text(&format_cell_number(v));
        Ok(())
    }

    /// Sets the cell to a boolean.
    pub fn set_bool(&mut self, row: i64, col: i64, v: bool) -> Result<(), Error> {
        let c = self.cell_for(row, col)?;
        c.create_attr("t", "b");
        c.create_element("v").set_text(if v { "1" } else { "0" });
        Ok(())
    }

    /// Sets the cell to a cached error (`#DIV/0!`) with no formula. A text
    /// that is not an error code of Excel is an error.
    pub fn set_error(&mut self, row: i64, col: i64, text: &str) -> Result<(), Error> {
        check_error_code(text)?;
        let c = self.cell_for(row, col)?;
        c.create_attr("t", "e");
        c.create_element("v").set_text(text);
        Ok(())
    }

    /// Sets the cell to the serial of `t` (UTC) in the date system of the
    /// workbook, and a date format (builtin 14, or 22 with a time) unless
    /// the cell format already shows a date. A time out of the date range
    /// of the workbook (-9999-01-01 to 9999-12-31) is an error.
    pub fn set_date(&mut self, row: i64, col: i64, t: DateTime) -> Result<(), Error> {
        let date1904 = self.file.date1904();
        let Some(serial) = time_to_serial(&t, date1904) else {
            return Err(Error::DateOutOfRange(t.format_date()));
        };
        self.cell_for(row, col)?
            .create_element("v")
            .set_text(&numfmt::general(serial));
        self.ensure_date_num_fmt(row, col, &t)
    }

    /// Sets the formula with its cached value (no cache for
    /// [`Value::Empty`]). A leading `=` is dropped. A cached date is the
    /// serial of its time in the date system of the workbook. An error value
    /// that is not an error code of Excel, or a date out of the date range,
    /// is an error, and the cell stays as it was.
    pub fn set_formula(
        &mut self,
        row: i64,
        col: i64,
        src: &str,
        cached: &Value,
    ) -> Result<(), Error> {
        let form = cached_form(cached, self.file.date1904())?;
        let c = self.cell_for(row, col)?;
        c.create_element("f")
            .set_text(src.strip_prefix('=').unwrap_or(src));
        put_cached(c, form);
        Ok(())
    }

    /// Replaces the cached value of a formula cell and keeps its `f`
    /// element with each attribute, so an array or shared formula stays
    /// one. The checks are those of [`SheetEdit::set_formula`].
    pub(super) fn set_cached_value(
        &mut self,
        row: i64,
        col: i64,
        cached: &Value,
    ) -> Result<(), Error> {
        let form = cached_form(cached, self.file.date1904())?;
        check_cell(row, col)?;
        let c = ensure_cell(self.ensure_row(row)?, row, col)?;
        remove_children(c, |e| matches!(e.tag.as_str(), "v" | "is"));
        c.remove_attr("t");
        put_cached(c, form);
        Ok(())
    }

    /// Removes the element of a cell, so the cell takes the style of its
    /// row or column; a row left with no cell and no attribute goes too.
    pub(super) fn remove_cell(&mut self, row: i64, col: i64) {
        let exists = self
            .find_row(row)
            .is_some_and(|r| find_cell(r, row, col).is_some());
        if !exists {
            return;
        }
        self.file.invalidate_calc();
        let Some(sd) = self.sheet_data_mut() else {
            return;
        };
        let Some(r) = row_element_mut(sd, row) else {
            return;
        };
        if let Some(ci) = find_cell(r, row, col) {
            r.remove_at(ci);
        }
        if is_bare_row(r) {
            if let Some(ri) = row_index(sd, row) {
                sd.remove_at(ri);
            }
        }
    }

    /// Clears a cell: the value and formula go; the style stays.
    pub fn clear_cell(&mut self, row: i64, col: i64) {
        let exists = self
            .find_row(row)
            .is_some_and(|r| find_cell(r, row, col).is_some());
        if !exists {
            return;
        }
        if let Some(c) = self.row_mut(row).and_then(|r| find_cell_mut(r, row, col)) {
            reset_cell(c);
        }
        self.file.invalidate_calc();
    }

    /// The typed value, formula and style index of a cell.
    pub fn cell(&mut self, row: i64, col: i64) -> CellData {
        let Some(r) = self.find_row(row) else {
            return CellData::default();
        };
        let Some(c) = find_cell(r, row, col)
            .and_then(|i| r.element_at(i))
            .cloned()
        else {
            return CellData::default();
        };
        self.cell_data(&c)
    }

    /// The cells with a valid reference in document order,
    /// one-based.
    pub fn cells(&mut self) -> Vec<(i64, i64, CellData)> {
        let Some(sd) = self.doc().ok().and_then(|r| r.child("sheetData")) else {
            return Vec::new();
        };
        let cells: Vec<Element> = sd
            .children_named("row")
            .flat_map(|r| r.children_named("c"))
            .cloned()
            .collect();
        let mut out = Vec::new();
        for c in cells {
            let Some((r0, c0)) = parse_ref(c.attr_or("r", "")) else {
                continue;
            };
            let data = self.cell_data(&c);
            // A row or column of the sheet fits in an i64.
            out.push((r0 as i64 + 1, c0 as i64 + 1, data));
        }
        out
    }

    /// The typed value, formula and style index of a cell element. A number
    /// with a date format is a date.
    fn cell_data(&mut self, c: &Element) -> CellData {
        let mut out = CellData {
            style_id: int_or_limit(c.attr_or("s", "0")),
            ..Default::default()
        };
        let raw = c.child("v").map(Element::text).unwrap_or_default();
        if let Some(f) = c.child("f") {
            out.formula = f.text();
        }
        out.value = match c.attr_or("t", "") {
            "s" => match raw.trim().parse() {
                Ok(idx) => Value::String(self.file.shared_string(idx)),
                Err(_) => Value::String(String::new()),
            },
            "str" => Value::String(raw),
            "inlineStr" => match c.child("is") {
                Some(is) => {
                    let mut text = String::new();
                    collect_text(is, &mut text);
                    Value::String(text)
                }
                None => Value::Empty,
            },
            "b" => Value::Bool(raw.trim() == "1"),
            "e" => Value::Error(raw),
            _ => {
                let raw = raw.trim();
                if raw.is_empty() {
                    return out;
                }
                match parse_float(raw) {
                    None => Value::String(raw.to_string()),
                    Some(f) if numfmt::is_date(&self.num_fmt_code_for(out.style_id)) => {
                        numfmt::date_value(f, self.file.date1904())
                    }
                    Some(f) => Value::Number(f),
                }
            }
        };
        out
    }

    /// The format code of an xf, from the styles tree
    /// (with the edits of this session).
    pub(super) fn num_fmt_code_for(&mut self, xf: i64) -> String {
        let Ok(root) = self.file.root("xl/styles.xml") else {
            return String::new();
        };
        let Some(cell_xfs) = root.child("cellXfs") else {
            return String::new();
        };
        let xfs: Vec<&Element> = cell_xfs.children_named("xf").collect();
        let Some(x) = usize::try_from(xf).ok().and_then(|i| xfs.get(i)) else {
            return String::new();
        };
        let id = int_or_limit(x.attr_or("numFmtId", "0"));
        let mut custom = HashMap::new();
        if let Some(nfs) = root.child("numFmts") {
            for nf in nfs.children_named("numFmt") {
                custom.insert(
                    int_or_limit(nf.attr_or("numFmtId", "-1")),
                    nf.attr_or("formatCode", "").to_string(),
                );
            }
        }
        crate::value::resolve_num_fmt(id, &custom)
    }

    /// Gives the cell a copy of its xf with the date format, unless the xf
    /// already shows a date. An equal xf is used again.
    fn ensure_date_num_fmt(&mut self, row: i64, col: i64, t: &DateTime) -> Result<(), Error> {
        let xf = self.cell(row, col).style_id;
        if numfmt::is_date(&self.num_fmt_code_for(xf)) {
            return Ok(());
        }
        let (h, m, s) = t.hms();
        let want = if h != 0 || m != 0 || s != 0 { 22 } else { 14 };
        let root = self.file.root_mut("xl/styles.xml")?;
        let Some(cell_xfs) = root.child_mut("cellXfs") else {
            return Err(Error::NoCellXfs);
        };
        let xfs: Vec<Element> = cell_xfs.children_named("xf").cloned().collect();
        let mut clone = match usize::try_from(xf).ok().and_then(|i| xfs.get(i)) {
            Some(x) => x.clone(),
            None => {
                let mut x = Element::new("xf");
                x.create_attr("fontId", "0");
                x.create_attr("fillId", "0");
                x.create_attr("borderId", "0");
                x
            }
        };
        clone.create_attr("numFmtId", &want.to_string());
        clone.create_attr("applyNumberFormat", "1");
        let reuse = xfs.iter().position(|e| {
            same_xf_attrs(e, &clone) && e.elements().count() == clone.elements().count()
        });
        let s = match reuse {
            Some(i) => i,
            None => {
                cell_xfs.add_child(clone);
                cell_xfs.create_attr("count", &(xfs.len() + 1).to_string());
                xfs.len()
            }
        };
        if let Some(r) = self.row_mut(row) {
            if let Some(i) = find_cell(r, row, col) {
                found_mut(r, i)?.create_attr("s", &s.to_string());
            }
        }
        Ok(())
    }

    /// Sets `tabSelected="1"` on the first sheet view; a sheet
    /// with no view is left as it is.
    pub(super) fn select_tab(&mut self) {
        let selected = self
            .doc()
            .ok()
            .and_then(|r| r.child("sheetViews"))
            .and_then(|v| v.child("sheetView"))
            .map(|v| on_off(v.attr_or("tabSelected", "")));
        if selected != Some(false) {
            return;
        }
        if let Ok(root) = self.doc_mut() {
            if let Some(v) = root
                .child_mut("sheetViews")
                .and_then(|v| v.child_mut("sheetView"))
            {
                v.create_attr("tabSelected", "1");
            }
        }
    }
}

impl File {
    /// Changes the sheet references in the built-in names of the renamed
    /// sheet (`_xlnm.…`) to the new name.
    pub(super) fn rename_local_builtin_names(&mut self, old: &str, new: &str) {
        let Ok(idx) = self.sheet_index(new) else {
            return;
        };
        let Ok(root) = self.root_mut(super::WORKBOOK) else {
            return;
        };
        let Some(dn) = root.child_mut("definedNames") else {
            return;
        };
        let local = idx.to_string();
        for el in dn.elements_mut().filter(|e| e.tag == "definedName") {
            if !el.attr_or("name", "").starts_with("_xlnm.")
                || el.attr_or("localSheetId", "") != local
            {
                continue;
            }
            let text = el.text();
            if !text.is_empty() {
                let renamed = rename_sheet_refs(&text, old, new);
                if renamed != text {
                    el.set_text(&renamed);
                }
            }
        }
    }
}

/// The formula with each reference to sheet `old` ("old!A1",
/// "'old name'!A1") changed to `new`, quoted as needed. A match starts
/// a reference (at the start, or after an operator, comma, parenthesis or
/// space), and text in string literals stays.
pub(crate) fn rename_sheet_refs(formula: &str, old: &str, new: &str) -> String {
    let mut forms = vec![format!("'{}'!", old.replace('\'', "''"))];
    let q = quote_sheet_name(old);
    if !q.starts_with('\'') {
        forms.push(format!("{q}!"));
    }
    let repl = format!("{}!", quote_sheet_name(new));
    let b = formula.as_bytes();
    let mut out = String::with_capacity(formula.len());
    // `formula[..copied]` is in `out`; each copy ends at a reference, which
    // starts at a character boundary.
    let mut copied = 0;
    let mut in_string = false;
    let mut i = 0;
    while i < b.len() {
        let ch = b[i];
        if ch == b'"' {
            in_string = !in_string;
        } else if !in_string && (i == 0 || b",;( =+-*/&^<>:".contains(&b[i - 1])) {
            let hit = forms.iter().find(|form| {
                formula
                    .get(i..i + form.len())
                    .is_some_and(|w| omnidoc_xml::case::equal_fold(w, form))
            });
            if let Some((form, before)) =
                hit.and_then(|form| formula.get(copied..i).map(|before| (form, before)))
            {
                out.push_str(before);
                out.push_str(&repl);
                i += form.len();
                copied = i;
                continue;
            }
        }
        i += 1;
    }
    out.push_str(formula.get(copied..).unwrap_or_default());
    out
}

/// A sheet name for a reference: bare for a plain name that cannot be read as a
/// reference, else single-quoted with each quote doubled.
pub(crate) fn quote_sheet_name(name: &str) -> String {
    let mut plain = !name.is_empty();
    for (i, r) in name.chars().enumerate() {
        let letter = r == '_' || r.is_ascii_alphabetic();
        let digit = r.is_ascii_digit();
        if !letter && (i == 0 || (!digit && r != '.')) {
            plain = false;
            break;
        }
    }
    if plain && (parse_ref(&name.to_uppercase()).is_some() || looks_like_r1c1(name)) {
        plain = false;
    }
    if plain {
        name.to_string()
    } else {
        format!("'{}'", name.replace('\'', "''"))
    }
}

/// True for a name that reads as an R1C1 reference, in any case: "R",
/// "C", "R1", "C2", "R1C2".
fn looks_like_r1c1(name: &str) -> bool {
    let s = name.to_uppercase();
    let digits = |t: &str| t.bytes().all(|b| b.is_ascii_digit());
    if let Some(rest) = s.strip_prefix('R') {
        return match rest.split_once('C') {
            Some((r, c)) => digits(r) && digits(c),
            None => digits(rest),
        };
    }
    s.strip_prefix('C').is_some_and(digits)
}

/// The active pane of a frozen pane with these rows and columns.
fn active_pane(rows: i64, cols: i64) -> &'static str {
    if rows > 0 && cols > 0 {
        "bottomRight"
    } else if rows > 0 {
        "bottomLeft"
    } else {
        "topRight"
    }
}

/// The token index of the row element of a one-based row.
fn row_index(sd: &Element, row: i64) -> Option<usize> {
    indexed(sd, "row")
        .find(|(_, el)| int_or_limit(el.attr_or("r", "0")) == row)
        .map(|(i, _)| i)
}

/// The row element of a one-based row, for a change.
fn row_element_mut(sd: &mut Element, row: i64) -> Option<&mut Element> {
    sd.elements_mut()
        .find(|e| e.tag == "row" && int_or_limit(e.attr_or("r", "0")) == row)
}

/// The cell element with the reference, for a change.
fn find_cell_mut(row_el: &mut Element, row: i64, col: i64) -> Option<&mut Element> {
    let want = cell_ref(row, col);
    row_el
        .elements_mut()
        .find(|e| e.tag == "c" && e.attr_or("r", "") == want)
}

/// True for a row element with no cells and no attribute but `r`
/// and `spans`.
fn is_bare_row(el: &Element) -> bool {
    el.elements().next().is_none() && el.attrs.iter().all(|a| a.key == "r" || a.key == "spans")
}

/// The `min` and `max` of a `col` element (see `int_or_limit`).
fn col_span(c: &Element) -> (i64, i64) {
    (
        int_or_limit(c.attr_or("min", "0")),
        int_or_limit(c.attr_or("max", "0")),
    )
}

/// The token index of the first `col` that covers `col`.
fn find_col(cols: &Element, col: i64) -> Option<usize> {
    indexed(cols, "col")
        .find(|(_, c)| {
            let (lo, hi) = col_span(c);
            col >= lo && col <= hi
        })
        .map(|(i, _)| i)
}

/// Splits the range that covers `col` so that `col` has its own `col`
/// element, and gives its token index. `col` is a column of the sheet
/// (`check_col`).
fn isolate_col(cols: &mut Element, col: i64) -> Option<usize> {
    let at = find_col(cols, col)?;
    let c = cols.element_at(at)?.clone();
    let (lo, hi) = col_span(&c);
    if lo == hi {
        return Some(at);
    }
    let mut pos = at;
    let mut own = None;
    for (a, b) in [(lo, col - 1), (col, col), (col + 1, hi)] {
        if a > b {
            continue;
        }
        let mut el = c.clone();
        el.create_attr("min", &a.to_string());
        el.create_attr("max", &b.to_string());
        cols.insert_child_at(pos, el);
        if a == col {
            own = Some(pos);
        }
        pos += 1;
    }
    cols.remove_at(pos);
    own
}

/// Inserts a `col` element before the first range that starts after it.
fn insert_col_sorted(cols: &mut Element, el: Element) -> &mut Element {
    let (lo, _) = col_span(&el);
    let before = indexed(cols, "col")
        .find(|(_, c)| col_span(c).0 > lo)
        .map(|(i, _)| i);
    match before {
        Some(i) => cols.insert_child_at(i, el),
        None => cols.add_child(el),
    }
}

/// The `col` of one column, split out of a range or new. A `col` with no
/// width gets the default width with no `customWidth`: some readers take a
/// `col` with no width for width 0, and the reader of omnidoc reads it as
/// no width.
fn col_with_width<'e>(
    cols: &'e mut Element,
    col: i64,
    default_width: &str,
) -> Result<&'e mut Element, Error> {
    let el = match isolate_col(cols, col) {
        Some(i) => found_mut(cols, i)?,
        None => {
            let mut el = Element::new("col");
            el.create_attr("min", &col.to_string());
            el.create_attr("max", &col.to_string());
            insert_col_sorted(cols, el)
        }
    };
    if el.attr("width").is_none() {
        el.create_attr("width", default_width);
    }
    Ok(el)
}

/// True for a `col` with nothing but its range and, if it has
/// one, the default width.
fn is_default_col(el: &Element, default_width: &str) -> bool {
    el.attrs.iter().all(|a| match a.key.as_str() {
        "min" | "max" => true,
        "width" => a.value == default_width,
        _ => false,
    })
}

/// The token index of the cell with the reference.
pub(super) fn find_cell(row_el: &Element, row: i64, col: i64) -> Option<usize> {
    let want = cell_ref(row, col);
    indexed(row_el, "c")
        .find(|(_, c)| c.attr_or("r", "") == want)
        .map(|(i, _)| i)
}

/// The cell element, inserted in column order.
pub(super) fn ensure_cell(row_el: &mut Element, row: i64, col: i64) -> Result<&mut Element, Error> {
    if let Some(i) = find_cell(row_el, row, col) {
        return found_mut(row_el, i);
    }
    let before = indexed(row_el, "c")
        .find(|(_, c)| {
            // A cell with no reference is column 0.
            let cc = parse_ref(c.attr_or("r", "")).map_or(0, |(_, cc)| cc as i64 + 1);
            cc > col
        })
        .map(|(i, _)| i);
    let mut el = Element::new("c");
    el.create_attr("r", &cell_ref(row, col));
    Ok(match before {
        Some(i) => row_el.insert_child_at(i, el),
        None => row_el.add_child(el),
    })
}

/// The error codes of Excel: the codes of ECMA-376 (18.17.3) and the newer
/// codes of dynamic arrays and data types.
const ERROR_CODES: &[&str] = &[
    "#NULL!",
    "#DIV/0!",
    "#VALUE!",
    "#REF!",
    "#NAME?",
    "#NUM!",
    "#N/A",
    "#GETTING_DATA",
    "#SPILL!",
    "#CALC!",
    "#FIELD!",
    "#BLOCKED!",
    "#UNKNOWN!",
    "#CONNECT!",
    "#BUSY!",
    "#EXTERNAL!",
];

fn check_error_code(text: &str) -> Result<(), Error> {
    if ERROR_CODES.contains(&text) {
        Ok(())
    } else {
        Err(Error::ErrorCode(text.to_string()))
    }
}

/// The type and the text of the cached value of a formula; `None` for no
/// cache.
fn cached_form(
    cached: &Value,
    date1904: bool,
) -> Result<Option<(Option<&'static str>, String)>, Error> {
    Ok(match cached {
        Value::Number(f) => Some((None, format_cell_number(*f))),
        Value::String(s) => Some((Some("str"), s.clone())),
        Value::Bool(b) => Some((Some("b"), if *b { "1" } else { "0" }.to_string())),
        Value::Date { time, .. } => {
            let serial = time_to_serial(time, date1904)
                .ok_or_else(|| Error::DateOutOfRange(time.format_date()))?;
            Some((None, numfmt::general(serial)))
        }
        Value::Error(s) => {
            check_error_code(s)?;
            Some((Some("e"), s.clone()))
        }
        Value::Empty => None,
    })
}

/// Writes a cached value from [`cached_form`] into a cell.
fn put_cached(c: &mut Element, form: Option<(Option<&'static str>, String)>) {
    let Some((typ, text)) = form else {
        return;
    };
    if let Some(typ) = typ {
        c.create_attr("t", typ);
    }
    c.create_element("v").set_text(&text);
}

/// Removes the `v`, `f` and `is` children and the type of a cell.
fn reset_cell(c: &mut Element) {
    remove_children(c, |e| matches!(e.tag.as_str(), "v" | "f" | "is"));
    c.remove_attr("t");
}

/// Appends the text of the `t` descendants of an inline string.
fn collect_text(el: &Element, out: &mut String) {
    for ch in el.elements() {
        if ch.tag == "t" {
            out.push_str(&ch.text());
        } else {
            collect_text(ch, out);
        }
    }
}

/// True when each attribute of `a` is in `b` with the same value (by the
/// key rules of `Element::attr`), and they have as many.
fn same_xf_attrs(a: &Element, b: &Element) -> bool {
    a.attrs.len() == b.attrs.len()
        && a.attrs
            .iter()
            .all(|at| b.attr(&at.key) == Some(at.value.as_str()))
}

/// Plain decimal, or the shortest `%g` form when the plain form is longer
/// than 25 characters (or the value is not finite).
pub(crate) fn format_cell_number(v: f64) -> String {
    let s = v.to_string();
    if s.len() > 25 || !v.is_finite() {
        format_g(v)
    } else {
        s
    }
}

/// Days since the epoch of the date system, or `None` when the time is
/// out of the date range (ECMA-376 Part 1 18.17.4.1).
pub(crate) fn time_to_serial(t: &DateTime, date1904: bool) -> Option<f64> {
    let d = t.sub(&numfmt::epoch(date1904));
    const HOUR: i128 = 3_600_000_000_000;
    let hours = (d / HOUR) as f64 + (d % HOUR) as f64 / (60.0 * 60.0 * 1e9);
    let serial = hours / 24.0;
    numfmt::date_serials(date1904)
        .contains(&serial)
        .then_some(serial)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date(y: i64, m: i64, d: i64, h: i64) -> DateTime {
        DateTime::new(y, m, d, h, 0, 0, 0).unwrap()
    }

    #[test]
    fn sheet_refs_are_renamed_around_other_text() {
        assert_eq!(
            rename_sheet_refs("'Ä'!A1+é&\"'Ä'!C3\"&SUM('ä'!D4)", "Ä", "Größe 1"),
            "'Größe 1'!A1+é&\"'Ä'!C3\"&SUM('Größe 1'!D4)"
        );
        assert_eq!(
            rename_sheet_refs("Data!A1*Daten!B2", "Data", "Neu"),
            "Neu!A1*Daten!B2"
        );
        assert_eq!(rename_sheet_refs("1+€!A1", "Data", "New"), "1+€!A1");
        assert_eq!(rename_sheet_refs("", "Data", "New"), "");
    }

    #[test]
    fn date_serials() {
        let mut f = File::new();
        let mut sh = f.sheet("Sheet1").unwrap();
        sh.set_date(1, 1, date(2023, 3, 15, 12)).unwrap();
        assert_eq!(
            sh.cell(1, 1).value,
            Value::Date {
                serial: 45000.5,
                time: date(2023, 3, 15, 12)
            }
        );
        // More than 292 years after the epoch.
        sh.set_date(1, 2, date(9999, 12, 31, 0)).unwrap();
        assert_eq!(
            sh.cell(1, 2).value,
            Value::Date {
                serial: 2_958_465.0,
                time: date(9999, 12, 31, 0)
            }
        );
    }

    // A time out of the date range has no serial: it is an error, not a
    // serial that no reader shows as a date.
    #[test]
    fn date_out_of_the_range_is_an_error() {
        let mut f = File::new();
        let mut sh = f.sheet("Sheet1").unwrap();
        assert!(sh.set_date(1, 1, date(10000, 1, 1, 0)).is_err());
        assert!(sh.set_date(1, 1, date(-10000, 12, 31, 0)).is_err());
        assert_eq!(sh.cell(1, 1).value, Value::Empty);
    }

    // A sheet has rows 1 to 1048576 and columns 1 to 16384. A cell,
    // column or frozen pane out of the sheet is an error, so the column
    // split, the cell under a frozen pane and the place of a note do not
    // wrap.
    #[test]
    fn cells_out_of_the_sheet_are_errors() {
        let mut f = File::new();
        let mut sh = f.sheet("Sheet1").unwrap();
        assert!(sh.set_string(1_048_576, 16_384, "x").is_ok());
        assert!(sh.set_string(1_048_577, 1, "x").is_err());
        assert!(sh.set_number(1, 16_385, 1.0).is_err());
        assert!(sh.set_col_width(16_384, 5.0).is_ok());
        assert_eq!(sh.col_width(16_384), Some(5.0));
        for col in [0, 16_385, i64::MIN, i64::MAX] {
            assert!(sh.set_col_width(col, 5.0).is_err(), "{col}");
            assert!(sh.clear_col_width(col).is_err(), "{col}");
        }
        assert!(sh.set_frozen(1_048_575, 16_383).is_ok());
        assert_eq!(sh.frozen(), (1_048_575, 16_383));
        assert!(sh.set_frozen(1_048_576, 0).is_err());
        assert!(sh.set_frozen(0, 16_384).is_err());
        assert!(sh.set_frozen(i64::MAX, i64::MAX).is_err());
        assert_eq!(sh.frozen(), (1_048_575, 16_383));
        assert!(sh.set_frozen(-1, 0).is_err());
        assert!(sh.set_frozen(0, 0).is_ok());
        assert_eq!(sh.frozen(), (0, 0));
        let note = |row, col| crate::Comment {
            row,
            col,
            author: "a".into(),
            text: "t".into(),
        };
        assert!(sh.set_comment(note(1_048_576, 16_384)).is_ok());
        assert!(sh.set_comment(note(i64::MAX, 1)).is_err());
        assert!(sh.set_comment(note(1, 16_385)).is_err());
    }

    // The row setters and the style setters check the same limits as the
    // cell setters: a row or column out of the sheet is an error, and no
    // row element is written for it.
    #[test]
    fn row_and_style_setters_check_the_sheet_limits() {
        use crate::edit::{FontPatch, StylePatch};
        let mut f = File::new();
        let mut sh = f.sheet("Sheet1").unwrap();
        let patch = StylePatch {
            font: Some(FontPatch {
                bold: Some(true),
                ..FontPatch::default()
            }),
            ..StylePatch::default()
        };
        let style = crate::Style::default();
        for row in [0, -1, 1_048_577, i64::MIN, i64::MAX] {
            assert!(sh.set_row_height(row, 20.0).is_err(), "{row}");
            assert!(sh.clear_row_height(row).is_err(), "{row}");
            assert!(sh.patch_row_style(row, &patch).is_err(), "{row}");
            assert!(sh.set_row_style(row, &style).is_err(), "{row}");
            assert!(sh.clear_row_style(row).is_err(), "{row}");
            assert!(sh.patch_cell_style(row, 1, &patch).is_err(), "{row}");
            assert!(sh.set_cell_style(row, 1, &style).is_err(), "{row}");
            assert!(sh.find_row(row).is_none(), "{row}");
        }
        for col in [0, -1, 16_385, i64::MAX] {
            assert!(sh.patch_cell_style(1, col, &patch).is_err(), "{col}");
            assert!(sh.set_cell_style(1, col, &style).is_err(), "{col}");
        }
        assert!(sh.find_row(1).is_none());
        assert!(sh.set_row_height(1_048_576, 20.0).is_ok());
        assert_eq!(sh.row_height(1_048_576), Some(20.0));
        assert!(sh.clear_row_height(1_048_576).is_ok());
        assert_eq!(sh.row_height(1_048_576), None);
        assert!(sh.patch_cell_style(1_048_576, 16_384, &patch).is_ok());
        assert!(sh.cell_style(1_048_576, 16_384).font.bold);
    }
}
