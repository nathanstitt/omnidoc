//! The editor of one worksheet (Go `edit_sheet.go`).

use std::collections::HashMap;

use omnidoc_gostd::atoi;

use super::{found, found_mut, remove_children, File};
use crate::coords::{cell_ref, parse_range, Range};
use crate::dom::Element;
use crate::parse::{
    normalize_rgb, on_off, on_off_default, parse_ref, MAX_SHEET_COLS, MAX_SHEET_ROWS,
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

/// A typed read of one cell through the editor (Go `CellData`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CellData {
    pub value: Value,
    pub formula: String,
    pub style_id: i64,
}

/// The editor of one worksheet (Go `SheetEdit`), from [`File::sheet`].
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
        Err(Error::BadRef(format!("({row}, {col})")))
    }
}

/// A column of the sheet: 1 to 16384.
fn check_col(col: i64) -> Result<(), Error> {
    if (1..=MAX_SHEET_COLS).contains(&col) {
        Ok(())
    } else {
        Err(Error::Other(format!(
            "xlsx: column {col} is outside [1, {MAX_SHEET_COLS}]"
        )))
    }
}

/// Go `strconv.Atoi(v)` with the error ignored: 0 on a syntax error.
fn atoi0(v: &str) -> i64 {
    omnidoc_gostd::atoi_go(v).0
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

    /// Go `SetName`. A name that another sheet has is refused.
    pub fn set_name(&mut self, name: &str) -> Result<(), Error> {
        if name == self.name {
            return Ok(());
        }
        if self.file.sheet_element(name).is_ok() {
            return Err(Error::Other(format!(
                "xlsx: sheet {} already exists",
                omnidoc_gostd::quote(name)
            )));
        }
        self.file
            .sheet_element_mut(&self.name)?
            .create_attr("name", name);
        let old = std::mem::replace(&mut self.name, name.to_string());
        self.file.rename_local_builtin_names(&old, name);
        Ok(())
    }

    /// Go `Visibility`.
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

    /// Go `SetVisibility`. Hiding the last visible sheet is refused.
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

    /// Go `TabColorRGB`: "RRGGBB", or "".
    pub fn tab_color_rgb(&mut self) -> String {
        self.doc()
            .ok()
            .and_then(|r| r.child("sheetPr"))
            .and_then(|pr| pr.child("tabColor"))
            .map(|tc| normalize_rgb(tc.attr_or("rgb", "")))
            .unwrap_or_default()
    }

    /// Go `SetTabColor`: "RRGGBB"; "" removes the colour.
    pub fn set_tab_color(&mut self, rgb: &str) {
        let Ok(root) = self.doc_mut() else {
            return;
        };
        if rgb.is_empty() {
            if let Some(i) = root.index_of("sheetPr") {
                let pr = found_mut(root, i);
                pr.remove_child_named("tabColor");
                if pr.elements().next().is_none() && pr.attrs.is_empty() {
                    root.remove_at(i);
                }
            }
            return;
        }
        let pr = root.ensure_child_in_order("sheetPr", WORKSHEET_ORDER);
        let tc = match pr.index_of("tabColor") {
            Some(i) => found_mut(pr, i),
            // tabColor comes before the other children of sheetPr.
            None => pr.insert_child_at(0, Element::new("tabColor")),
        };
        tc.create_attr("rgb", &format!("FF{}", omnidoc_gostd::to_upper(rgb)));
    }

    /// Go `Frozen`: the frozen rows and columns.
    pub fn frozen(&mut self) -> (i64, i64) {
        let pane = self
            .doc()
            .ok()
            .and_then(|r| r.child("sheetViews"))
            .and_then(|v| v.child("sheetView"))
            .and_then(|v| v.child("pane"));
        match pane {
            Some(p) if matches!(p.attr_or("state", ""), "frozen" | "frozenSplit") => (
                atoi0(p.attr_or("ySplit", "0")),
                atoi0(p.attr_or("xSplit", "0")),
            ),
            _ => (0, 0),
        }
    }

    /// Go `SetFrozen`: the top rows and left columns frozen; (0, 0) removes
    /// the pane. The cell after the pane must be in the sheet: rows 0 to
    /// 1048575 and columns 0 to 16383, else an error.
    pub fn set_frozen(&mut self, rows: i64, cols: i64) -> Result<(), Error> {
        if !(0..MAX_SHEET_ROWS).contains(&rows) || !(0..MAX_SHEET_COLS).contains(&cols) {
            return Err(Error::Other(format!(
                "xlsx: frozen pane of {rows} rows and {cols} columns is outside the sheet"
            )));
        }
        let root = self.doc_mut()?;
        let views = root.ensure_child_in_order("sheetViews", WORKSHEET_ORDER);
        let view = match views.index_of("sheetView") {
            Some(i) => found_mut(views, i),
            None => {
                let v = views.create_element("sheetView");
                v.create_attr("workbookViewId", "0");
                v
            }
        };
        view.remove_child_named("pane");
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

    /// Go `ShowGridLines`.
    pub fn show_grid_lines(&mut self) -> bool {
        self.doc()
            .ok()
            .and_then(|r| r.child("sheetViews"))
            .and_then(|v| v.child("sheetView"))
            .is_none_or(|v| on_off_default(v.attr_or("showGridLines", ""), true))
    }

    /// Go `SetShowGridLines`: on each sheet view.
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

    /// Go `DefaultRowHeight`: the `defaultRowHeight` of `sheetFormatPr` in
    /// points, or 0.
    pub fn default_row_height(&mut self) -> f64 {
        self.doc()
            .ok()
            .and_then(|r| r.child("sheetFormatPr"))
            .and_then(|pr| omnidoc_gostd::parse_float(pr.attr_or("defaultRowHeight", "")))
            .unwrap_or(0.0)
    }

    /// Go `DefaultColWidth`: the declared width, else the width from
    /// `baseColWidth` and the default font.
    pub fn default_col_width(&mut self) -> f64 {
        let mut base = crate::colwidth::DEFAULT_BASE_COL_WIDTH;
        if let Ok(root) = self.doc() {
            if let Some(pr) = root.child("sheetFormatPr") {
                if let Some(w) = omnidoc_gostd::parse_float(pr.attr_or("defaultColWidth", "")) {
                    if w > 0.0 {
                        return w;
                    }
                }
                if let Some(n) = atoi(pr.attr_or("baseColWidth", "")) {
                    if (0..=255).contains(&n) {
                        base = n;
                    }
                }
            }
        }
        let font = self.file.default_font();
        crate::colwidth::derived_default_col_width(base, &font)
    }

    /// Go `SetDefaultRowHeight`: 0 < pt <= 409, with `customHeight="1"`.
    pub fn set_default_row_height(&mut self, pt: f64) -> Result<(), Error> {
        if !(pt > 0.0 && pt <= MAX_ROW_HEIGHT_PT) {
            return Err(Error::Other(format!(
                "xlsx: default row height {} pt is outside (0, 409]",
                omnidoc_gostd::format_g(pt)
            )));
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

    /// Go `SetDefaultColWidth`: 0 < chars <= 255.
    pub fn set_default_col_width(&mut self, chars: f64) -> Result<(), Error> {
        if !(chars > 0.0 && chars <= MAX_COL_WIDTH_CHARS) {
            return Err(Error::Other(format!(
                "xlsx: default column width {} is outside (0, 255]",
                omnidoc_gostd::format_g(chars)
            )));
        }
        let same = self
            .doc()
            .ok()
            .and_then(|r| r.child("sheetFormatPr"))
            .and_then(|pr| omnidoc_gostd::parse_float(pr.attr_or("defaultColWidth", "")))
            .is_some_and(|w| w == chars);
        if same {
            return Ok(());
        }
        let pr = self.sheet_format_pr()?;
        pr.create_attr("defaultColWidth", &numfmt::general(chars));
        Ok(())
    }

    /// Go `sheetFormatPr`: the element, for a change; a new one has the
    /// default row height of Excel for the default font.
    fn sheet_format_pr(&mut self) -> Result<&mut Element, Error> {
        let font = self.file.default_font();
        let root = self.doc_mut()?;
        if let Some(i) = root.index_of("sheetFormatPr") {
            return Ok(found_mut(root, i));
        }
        let pr = root.ensure_child_in_order("sheetFormatPr", WORKSHEET_ORDER);
        pr.create_attr(
            "defaultRowHeight",
            &numfmt::general(crate::colwidth::excel_default_row_height(&font)),
        );
        Ok(pr)
    }

    /// Go `Merges`: the merged ranges.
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

    /// Go `SetMerges`: these ranges in place of all the merges; none
    /// removes the element.
    pub fn set_merges(&mut self, ranges: &[Range]) {
        let Ok(root) = self.doc_mut() else {
            return;
        };
        root.remove_child_named("mergeCells");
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

    /// Go `Dimension`: the declared used range.
    pub fn dimension(&mut self) -> Option<Range> {
        self.doc()
            .ok()
            .and_then(|r| r.child("dimension"))
            .and_then(|d| parse_range(d.attr_or("ref", "")).ok())
    }

    /// Go `SetDimension`.
    pub fn set_dimension(&mut self, r: Range) {
        if let Ok(root) = self.doc_mut() {
            root.ensure_child_in_order("dimension", WORKSHEET_ORDER)
                .create_attr("ref", &r.to_string());
        }
    }

    /// Go `RowHeight`: the explicit height of a row in points.
    pub fn row_height(&mut self, row: i64) -> Option<f64> {
        let el = self.find_row(row)?;
        let ht = el.attr_or("ht", "");
        if ht.is_empty() {
            return None;
        }
        omnidoc_gostd::parse_float(ht)
    }

    /// Go `SetRowHeight`.
    pub fn set_row_height(&mut self, row: i64, pts: f64) {
        if let Some(el) = self.ensure_row(row) {
            el.create_attr("ht", &numfmt::general(pts));
            el.create_attr("customHeight", "1");
        }
    }

    /// Go `ClearRowHeight`.
    pub fn clear_row_height(&mut self, row: i64) {
        if self.find_row(row).is_some() {
            if let Some(el) = self.row_mut(row) {
                el.remove_attr("ht");
                el.remove_attr("customHeight");
            }
        }
    }

    /// Go `RowHidden`.
    pub fn row_hidden(&mut self, row: i64) -> bool {
        self.find_row(row)
            .is_some_and(|el| on_off(el.attr_or("hidden", "")))
    }

    /// Go `SetRowHidden` (1 <= row <= 1048576). Showing a row drops a row
    /// element that has nothing else.
    pub fn set_row_hidden(&mut self, row: i64, hidden: bool) -> Result<(), Error> {
        if !(1..=MAX_SHEET_ROWS).contains(&row) {
            return Err(Error::Other(format!(
                "xlsx: row {row} is outside [1, {MAX_SHEET_ROWS}]"
            )));
        }
        if self.row_hidden(row) == hidden {
            return Ok(());
        }
        self.doc_mut()?;
        if hidden {
            if let Some(el) = self.ensure_row(row) {
                el.create_attr("hidden", "1");
            }
            return Ok(());
        }
        let Some(sd) = self.sheet_data_mut() else {
            return Ok(());
        };
        if let Some(i) = row_index(sd, row) {
            let el = found_mut(sd, i);
            el.remove_attr("hidden");
            if is_bare_row(el) {
                sd.remove_at(i);
            }
        }
        Ok(())
    }

    /// Go `ColWidth`: the explicit width of a column in characters.
    pub fn col_width(&mut self, col: i64) -> Option<f64> {
        let cols = self.doc().ok()?.child("cols")?;
        for c in cols.children_named("col") {
            let (lo, hi) = col_span(c);
            if col >= lo && col <= hi {
                let w = c.attr_or("width", "");
                if !w.is_empty() {
                    return omnidoc_gostd::parse_float(w);
                }
            }
        }
        None
    }

    /// Go `SetColWidth`: a `col` range that covers the column is split.
    /// A column out of the sheet is an error.
    pub fn set_col_width(&mut self, col: i64, chars: f64) -> Result<(), Error> {
        check_col(col)?;
        let root = self.doc_mut()?;
        let cols = root.ensure_child_in_order("cols", WORKSHEET_ORDER);
        let el = match isolate_col(cols, col) {
            Some(i) => found_mut(cols, i),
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

    /// Go `ClearColWidth`. A column out of the sheet is an error.
    pub fn clear_col_width(&mut self, col: i64) -> Result<(), Error> {
        check_col(col)?;
        let root = self.doc_mut()?;
        let Some(ci) = root.index_of("cols") else {
            return Ok(());
        };
        let cols = found_mut(root, ci);
        if let Some(i) = isolate_col(cols, col) {
            let el = found_mut(cols, i);
            el.remove_attr("width");
            el.remove_attr("customWidth");
            if is_default_col(el, "") {
                cols.remove_at(i);
            }
        }
        if cols.elements().next().is_none() {
            root.remove_at(ci);
        }
        Ok(())
    }

    /// Go `ColHidden`.
    pub fn col_hidden(&mut self, col: i64) -> bool {
        self.doc()
            .ok()
            .and_then(|r| r.child("cols"))
            .and_then(|cols| find_col(cols, col).and_then(|i| cols.element_at(i)))
            .is_some_and(|c| on_off(c.attr_or("hidden", "")))
    }

    /// Go `SetColHidden` (1 <= col <= 16384).
    pub fn set_col_hidden(&mut self, col: i64, hidden: bool) -> Result<(), Error> {
        check_col(col)?;
        if self.col_hidden(col) == hidden {
            return Ok(());
        }
        let default_width = numfmt::general(self.default_col_width());
        let root = self.doc_mut()?;
        let ci = match root.index_of("cols") {
            Some(i) => i,
            None => {
                root.ensure_child_in_order("cols", WORKSHEET_ORDER);
                root.index_of("cols").expect("just added")
            }
        };
        let cols = found_mut(root, ci);
        let el = isolate_col(cols, col);
        if !hidden {
            // A shown column was hidden, so a range covers it.
            if let Some(i) = el {
                let c = found_mut(cols, i);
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
        let c = match el {
            Some(i) => found_mut(cols, i),
            None => {
                let mut c = Element::new("col");
                c.create_attr("min", &col.to_string());
                c.create_attr("max", &col.to_string());
                c.create_attr("width", &default_width);
                insert_col_sorted(cols, c)
            }
        };
        c.create_attr("hidden", "1");
        Ok(())
    }

    /// Go `sheetData(true)`: the element, for a change (created when a
    /// part has none).
    pub(super) fn sheet_data_mut(&mut self) -> Option<&mut Element> {
        Some(
            self.doc_mut()
                .ok()?
                .ensure_child_in_order("sheetData", WORKSHEET_ORDER),
        )
    }

    /// Go `findRow`: the row element of a one-based row.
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

    /// Go `ensureRow`: the row element, inserted in row order when absent.
    pub(super) fn ensure_row(&mut self, row: i64) -> Option<&mut Element> {
        let sd = self.sheet_data_mut()?;
        let mut before = None;
        for i in sd.indices_named("row") {
            let n = atoi0(found(sd, i).attr_or("r", "0"));
            if n == row {
                return sd.element_at_mut(i);
            }
            if n > row && before.is_none() {
                before = Some(i);
            }
        }
        let mut el = Element::new("row");
        el.create_attr("r", &row.to_string());
        Some(match before {
            Some(i) => sd.insert_child_at(i, el),
            None => sd.add_child(el),
        })
    }

    /// Go `cellFor`: the cell element, created and cleared of its value.
    fn cell_for(&mut self, row: i64, col: i64) -> Result<&mut Element, Error> {
        check_cell(row, col)?;
        if self.ensure_row(row).is_none() {
            return Err(Error::Other(format!(
                "xlsx: sheet {} has no sheetData",
                self.name
            )));
        }
        self.file.invalidate_calc();
        let row_el = self.ensure_row(row).expect("ensured above");
        let c = ensure_cell(row_el, row, col);
        reset_cell(c);
        Ok(c)
    }

    /// Go `SetString`: an inline string (the shared strings stay as they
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

    /// Go `SetNumber`.
    pub fn set_number(&mut self, row: i64, col: i64, v: f64) -> Result<(), Error> {
        let c = self.cell_for(row, col)?;
        c.create_element("v").set_text(&format_cell_number(v));
        Ok(())
    }

    /// Go `SetBool`.
    pub fn set_bool(&mut self, row: i64, col: i64, v: bool) -> Result<(), Error> {
        let c = self.cell_for(row, col)?;
        c.create_attr("t", "b");
        c.create_element("v").set_text(if v { "1" } else { "0" });
        Ok(())
    }

    /// Go `SetDate`: the serial of `t` (UTC) in the date system of the
    /// workbook, and a date format (builtin 14, or 22 with a time) unless
    /// the cell format already shows a date. A time out of the date range
    /// of the workbook (-9999-01-01 to 9999-12-31) is an error.
    pub fn set_date(&mut self, row: i64, col: i64, t: DateTime) -> Result<(), Error> {
        let date1904 = self.file.date1904();
        let Some(serial) = time_to_serial(&t, date1904) else {
            return Err(Error::Other(format!(
                "xlsx: date out of range: {}",
                t.format_date()
            )));
        };
        self.cell_for(row, col)?
            .create_element("v")
            .set_text(&numfmt::general(serial));
        self.ensure_date_num_fmt(row, col, &t)
    }

    /// Go `SetFormula`: the formula with its cached value (no cache for
    /// [`Value::Empty`]).
    pub fn set_formula(
        &mut self,
        row: i64,
        col: i64,
        src: &str,
        cached: &Value,
    ) -> Result<(), Error> {
        let c = self.cell_for(row, col)?;
        c.create_element("f")
            .set_text(src.strip_prefix('=').unwrap_or(src));
        match cached {
            Value::Number(f) => c.create_element("v").set_text(&format_cell_number(*f)),
            Value::String(s) => {
                c.create_attr("t", "str");
                c.create_element("v").set_text(s);
            }
            Value::Bool(b) => {
                c.create_attr("t", "b");
                c.create_element("v").set_text(if *b { "1" } else { "0" });
            }
            Value::Date { serial, .. } => c.create_element("v").set_text(&numfmt::general(*serial)),
            Value::Error(s) => {
                c.create_attr("t", "e");
                c.create_element("v").set_text(s);
            }
            Value::Empty => {}
        }
        Ok(())
    }

    /// Go `ClearCell`: the value and formula go; the style stays.
    pub fn clear_cell(&mut self, row: i64, col: i64) {
        let exists = self
            .find_row(row)
            .is_some_and(|r| find_cell(r, row, col).is_some());
        if !exists {
            return;
        }
        if let Some(r) = self.row_mut(row) {
            if let Some(i) = find_cell(r, row, col) {
                reset_cell(found_mut(r, i));
            }
        }
        self.file.invalidate_calc();
    }

    /// Go `Cell`: the typed value, formula and style index of a cell.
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

    /// Go `Cells`: the cells with a valid reference in document order,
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
            let (r0, c0) = parse_ref(c.attr_or("r", ""));
            if r0 < 0 || c0 < 0 {
                continue;
            }
            let data = self.cell_data(&c);
            out.push((r0 + 1, c0 + 1, data));
        }
        out
    }

    /// Go `cellData`.
    fn cell_data(&mut self, c: &Element) -> CellData {
        let mut out = CellData {
            style_id: atoi0(c.attr_or("s", "0")),
            ..Default::default()
        };
        let raw = c.child("v").map(Element::text).unwrap_or_default();
        if let Some(f) = c.child("f") {
            out.formula = f.text();
        }
        out.value = match c.attr_or("t", "") {
            "s" => match atoi(raw.trim()) {
                Some(idx) => Value::String(self.file.shared_string(idx)),
                None => Value::String(String::new()),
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
                match omnidoc_gostd::parse_float(raw) {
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

    /// Go `numFmtCodeFor`: the format code of an xf, from the styles tree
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
        let id = atoi0(x.attr_or("numFmtId", "0"));
        let mut custom = HashMap::new();
        if let Some(nfs) = root.child("numFmts") {
            for nf in nfs.children_named("numFmt") {
                custom.insert(
                    atoi0(nf.attr_or("numFmtId", "-1")),
                    nf.attr_or("formatCode", "").to_string(),
                );
            }
        }
        crate::value::resolve_num_fmt(id, &custom)
    }

    /// Go `ensureDateNumFmt`: a copy of the xf of the cell with the date
    /// format, unless the xf already shows a date.
    fn ensure_date_num_fmt(&mut self, row: i64, col: i64, t: &DateTime) -> Result<(), Error> {
        let xf = self.cell(row, col).style_id;
        if numfmt::is_date(&self.num_fmt_code_for(xf)) {
            return Ok(());
        }
        let (h, m, s) = t.hms();
        let want = if h != 0 || m != 0 || s != 0 { 22 } else { 14 };
        let root = self.file.root_mut("xl/styles.xml")?;
        let Some(cell_xfs) = root.child_mut("cellXfs") else {
            return Err(Error::Other("xlsx: styles part has no cellXfs".into()));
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
                found_mut(r, i).create_attr("s", &s.to_string());
            }
        }
        Ok(())
    }

    /// Go `selectTab`: `tabSelected="1"` on the first sheet view; a sheet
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
    /// Go `renameLocalBuiltinNames`: the sheet references in the built-in
    /// names of the renamed sheet (`_xlnm.…`) follow the new name.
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

/// Go `renameSheetRefs`: each reference to sheet `old` in a formula
/// ("old!A1", "'old name'!A1") to `new`, quoted as needed. A match starts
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
    let mut out: Vec<u8> = Vec::with_capacity(b.len());
    let mut in_string = false;
    let mut i = 0;
    while i < b.len() {
        let ch = b[i];
        if ch == b'"' {
            in_string = !in_string;
            out.push(ch);
            i += 1;
            continue;
        }
        if !in_string && (i == 0 || b",;( =+-*/&^<>:".contains(&b[i - 1])) {
            let hit = forms.iter().find(|form| {
                formula
                    .get(i..i + form.len())
                    .is_some_and(|w| omnidoc_gostd::equal_fold(w, form))
            });
            if let Some(form) = hit {
                out.extend_from_slice(repl.as_bytes());
                i += form.len();
                continue;
            }
        }
        out.push(ch);
        i += 1;
    }
    String::from_utf8(out).expect("bytes of a string with whole replacements")
}

/// Go `quoteSheetName`: bare for a plain name that cannot be read as a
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
    if plain && (parse_ref(&name.to_uppercase()).0 >= 0 || looks_like_r1c1(name)) {
        plain = false;
    }
    if plain {
        name.to_string()
    } else {
        format!("'{}'", name.replace('\'', "''"))
    }
}

/// Go `looksLikeR1C1`: "R", "C", "R1", "C2", "R1C2".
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

/// Go `activePane`.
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
    sd.indices_named("row")
        .into_iter()
        .find(|&i| atoi0(found(sd, i).attr_or("r", "0")) == row)
}

/// Go `isBareRow`: a row element with no cells and no attribute but `r`
/// and `spans`.
fn is_bare_row(el: &Element) -> bool {
    el.elements().next().is_none() && el.attrs.iter().all(|a| a.key == "r" || a.key == "spans")
}

/// Go `colSpan`.
fn col_span(c: &Element) -> (i64, i64) {
    (atoi0(c.attr_or("min", "0")), atoi0(c.attr_or("max", "0")))
}

/// Go `findCol`: the token index of the first `col` that covers `col`.
fn find_col(cols: &Element, col: i64) -> Option<usize> {
    cols.indices_named("col").into_iter().find(|&i| {
        let (lo, hi) = col_span(found(cols, i));
        col >= lo && col <= hi
    })
}

/// Go `isolateCol`: the range that covers `col` split so that `col` has
/// its own `col` element; its token index. `col` is a column of the sheet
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

/// Go `insertColSorted`: before the first range that starts after it.
fn insert_col_sorted(cols: &mut Element, el: Element) -> &mut Element {
    let (lo, _) = col_span(&el);
    match cols
        .indices_named("col")
        .into_iter()
        .find(|&i| col_span(found(cols, i)).0 > lo)
    {
        Some(i) => cols.insert_child_at(i, el),
        None => cols.add_child(el),
    }
}

/// Go `isDefaultCol`: a `col` with nothing but its range and, if it has
/// one, the default width.
fn is_default_col(el: &Element, default_width: &str) -> bool {
    el.attrs.iter().all(|a| match a.key.as_str() {
        "min" | "max" => true,
        "width" => a.value == default_width,
        _ => false,
    })
}

/// Go `findCell`: the token index of the cell with the reference.
pub(super) fn find_cell(row_el: &Element, row: i64, col: i64) -> Option<usize> {
    let want = cell_ref(row, col);
    row_el
        .indices_named("c")
        .into_iter()
        .find(|&i| found(row_el, i).attr_or("r", "") == want)
}

/// Go `ensureCell`: the cell element, inserted in column order.
pub(super) fn ensure_cell(row_el: &mut Element, row: i64, col: i64) -> &mut Element {
    if let Some(i) = find_cell(row_el, row, col) {
        return found_mut(row_el, i);
    }
    let before = row_el.indices_named("c").into_iter().find(|&i| {
        let (_, cc) = parse_ref(found(row_el, i).attr_or("r", ""));
        cc + 1 > col
    });
    let mut el = Element::new("c");
    el.create_attr("r", &cell_ref(row, col));
    match before {
        Some(i) => row_el.insert_child_at(i, el),
        None => row_el.add_child(el),
    }
}

/// Go `resetCell`: the `v`, `f` and `is` children and the type go.
fn reset_cell(c: &mut Element) {
    remove_children(c, |e| matches!(e.tag.as_str(), "v" | "f" | "is"));
    c.remove_attr("t");
}

/// Go `collectText`: the `t` descendants of an inline string.
fn collect_text(el: &Element, out: &mut String) {
    for ch in el.elements() {
        if ch.tag == "t" {
            out.push_str(&ch.text());
        } else {
            collect_text(ch, out);
        }
    }
}

/// Go `sameXfAttrs`: each attribute of `a` is in `b` with the same value
/// (by the etree key rules), and they have as many.
fn same_xf_attrs(a: &Element, b: &Element) -> bool {
    a.attrs.len() == b.attrs.len()
        && a.attrs
            .iter()
            .all(|at| b.attr(&at.key) == Some(at.value.as_str()))
}

/// Go `formatCellNumber`: plain decimal, or the shortest `%g` form when
/// the plain form is longer than 25 characters.
pub(crate) fn format_cell_number(v: f64) -> String {
    let s = omnidoc_gostd::format_f(v);
    if s.len() > 25 {
        omnidoc_gostd::format_g(v)
    } else {
        s
    }
}

/// Go `timeToSerial`: days since the epoch of the date system, or `None`
/// when the time is out of the date range (ECMA-376 Part 1 18.17.4.1).
/// (Go `Sub` stopped at about 292 years, so a later date got a wrong
/// serial.)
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
        DateTime::date(y, m, d, h, 0, 0, 0).unwrap()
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

    // A sheet has rows 1 to 1048576 and columns 1 to 16384. Go checked
    // only the lower limit, and added and multiplied with wrapping `int`
    // arithmetic (the column split, the cell under a frozen pane, the
    // place of a note).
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
}
