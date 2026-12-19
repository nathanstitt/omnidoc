//! `File::apply_workbook`: the editor file holds a whole `Workbook` model.
//!
//! Each item is read from the file first and a setter runs only when the
//! item differs, because a setter of the editor makes its part dirty even
//! when it writes the value that the part holds. A host that patches a
//! source file with a model that came from it so changes only the parts that
//! the model changes, and the other parts keep their stored bytes.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use omnidoc_xml::number::parse_float;

use super::features::WORKBOOK_ORDER;
use super::sheet::{CellData, SheetEdit};
use super::{File, WORKBOOK};
use crate::parse::{int_or_limit, on_off, parse_ref, MAX_SHEET_COLS};
use crate::{Cell, Error, Merge, Range, Sheet, Value, Visibility, Workbook};

impl File {
    /// Makes the file hold `workbook`: each sheet, cell, size, style and
    /// feature of the model. It reads each item first and changes only what
    /// differs, so a sheet that the model does not change keeps its stored
    /// bytes at `save`.
    ///
    /// A sheet of the model matches the sheet of the file with the same name;
    /// the sheets left over on both sides match by position, and such a
    /// sheet is renamed. A sheet that only the file has is deleted, a sheet
    /// that only the model has is added, and the order of the file follows
    /// the model. So the data that the model does not hold (tables, pivot
    /// tables, drawings, charts, images, data validation, protection, page
    /// setup) stays with the sheet of its name.
    ///
    /// The cells that the model stores ([`crate::Cells`]) are written; a
    /// cell of the file that the model does not store gets the blank cell of
    /// its place, and a cell of the file outside the range is removed. A
    /// blank place where the file has no cell gets no cell: the blank cell
    /// of a column is written as the style of the column (in the range of
    /// the model), and the blank cell of a row comes from `row_styles`. So
    /// the work follows the cells, not the used range.
    ///
    /// A case that the editor cannot write is logged as a `tracing` WARN
    /// event and skipped: a model with no sheet, a default font that
    /// differs, a default row height of 0 on a sheet that has one, a
    /// default column width of 0, a blank cell of a row whose style
    /// `row_styles` does not give, and a default blank cell whose style is
    /// not xf 0 of the file.
    ///
    /// A sheet list that a file cannot hold (a name that is not valid, two
    /// names that differ only in case, no visible sheet) is an error before
    /// the first change. After another error, the file can be partly
    /// changed: the caller must drop it.
    pub fn apply_workbook(&mut self, workbook: &Workbook) -> Result<(), Error> {
        if workbook.sheets.is_empty() {
            tracing::warn!("apply_workbook: the model has no sheet, so the file is left as it is");
            return Ok(());
        }
        check_sheet_list(&workbook.sheets)?;
        self.apply_date_system(workbook.date1904)?;
        self.apply_sheet_list(&workbook.sheets)?;
        for sheet in &workbook.sheets {
            apply_sheet(&mut self.sheet(&sheet.name)?, sheet)?;
        }
        if self.defined_names() != workbook.defined_names {
            self.set_defined_names(&workbook.defined_names)?;
        }
        if self.default_font() != workbook.default_font {
            tracing::warn!(
                "apply_workbook: the default font of the model differs from the file, and the editor cannot change it"
            );
        }
        Ok(())
    }

    fn apply_date_system(&mut self, date1904: bool) -> Result<(), Error> {
        if self.date1904() == date1904 {
            return Ok(());
        }
        let pr = self
            .root_mut(WORKBOOK)?
            .ensure_child_in_order("workbookPr", WORKBOOK_ORDER);
        if date1904 {
            pr.create_attr("date1904", "1");
        } else {
            pr.remove_attr("date1904");
        }
        Ok(())
    }

    /// The sheets of the file become the sheets of the model. A sheet keeps
    /// its part (and with it the tables, drawings and pivot tables that the
    /// model does not hold) when the model has a sheet of its name; the
    /// sheets left over on both sides match by position, as renames.
    fn apply_sheet_list(&mut self, sheets: &[Sheet]) -> Result<(), Error> {
        let current = self.sheet_names();
        let matched = match_sheets(&current, sheets);
        let is_shown = |s: &Sheet| s.visibility == Visibility::Visible;
        // A sheet is shown and a sheet is added before a sheet is deleted or
        // hidden, so the file always keeps a visible sheet.
        for (sheet, file) in sheets.iter().zip(&matched) {
            if let Some(f) = file {
                let mut edit = self.sheet(&current[*f])?;
                if is_shown(sheet) && edit.visibility() != Visibility::Visible {
                    edit.set_visibility(Visibility::Visible)?;
                }
            }
        }
        for (sheet, file) in sheets.iter().zip(&matched) {
            if file.is_none() {
                self.add_sheet(&sheet.name)?;
            }
        }
        // The extra sheets go before a rename, so a rename never meets the
        // name of a sheet that goes.
        for (i, name) in current.iter().enumerate() {
            if !matched.contains(&Some(i)) {
                self.delete_sheet(name)?;
            }
        }
        for (sheet, file) in sheets.iter().zip(&matched) {
            if let Some(f) = file {
                self.sheet(&current[*f])?.set_name(&sheet.name)?;
            }
        }
        for sheet in sheets.iter().filter(|s| !is_shown(s)) {
            let mut edit = self.sheet(&sheet.name)?;
            if edit.visibility() != sheet.visibility {
                edit.set_visibility(sheet.visibility)?;
            }
        }
        for (i, sheet) in sheets.iter().enumerate() {
            if self.sheet_names().get(i) != Some(&sheet.name) {
                self.move_sheet(&sheet.name, i as i64)?;
            }
        }
        Ok(())
    }
}

/// For each sheet of the model, the position of the file sheet that it
/// matches: the sheet of the same name, else of the same name in another
/// case, else the next sheet of the file that has no match (a rename).
fn match_sheets(current: &[String], sheets: &[Sheet]) -> Vec<Option<usize>> {
    let mut matched: Vec<Option<usize>> = vec![None; sheets.len()];
    let mut used = vec![false; current.len()];
    let exact = |a: &str, b: &str| a == b;
    let any_case = |a: &str, b: &str| a.to_lowercase() == b.to_lowercase();
    for same in [&exact as &dyn Fn(&str, &str) -> bool, &any_case] {
        for (m, sheet) in sheets.iter().enumerate() {
            if matched[m].is_some() {
                continue;
            }
            if let Some(f) =
                (0..current.len()).find(|&f| !used[f] && same(&current[f], &sheet.name))
            {
                (matched[m], used[f]) = (Some(f), true);
            }
        }
    }
    let mut rest = (0..current.len()).filter(|&f| !used[f]);
    for slot in matched.iter_mut().filter(|m| m.is_none()) {
        *slot = rest.next();
    }
    matched
}

/// The characters that a sheet name cannot hold.
const SHEET_NAME_FORBIDDEN: &[char] = &['[', ']', ':', '*', '?', '/', '\\'];

/// The sheet list of a model is one that a file can hold: each name is a
/// valid name, no two names differ only in case, and a sheet is visible.
fn check_sheet_list(sheets: &[Sheet]) -> Result<(), Error> {
    let mut seen: HashSet<String> = HashSet::new();
    for sheet in sheets {
        let name = &sheet.name;
        let refuse = |reason| {
            Err(Error::SheetName {
                name: name.clone(),
                reason,
            })
        };
        if name.is_empty() {
            return refuse("it is empty");
        }
        if name.chars().count() > 31 {
            return refuse("it is longer than 31 characters");
        }
        if name.contains(SHEET_NAME_FORBIDDEN) {
            return refuse("it holds one of [ ] : * ? / \\");
        }
        if name.starts_with('\'') || name.ends_with('\'') {
            return refuse("it starts or ends with an apostrophe");
        }
        let lower = name.to_lowercase();
        if lower == "history" {
            return refuse("Excel keeps the name History");
        }
        if !seen.insert(lower) {
            return Err(Error::SheetExists(name.clone()));
        }
    }
    if !sheets.iter().any(|s| s.visibility == Visibility::Visible) {
        return Err(Error::LastVisibleSheet);
    }
    Ok(())
}

fn apply_sheet(se: &mut SheetEdit<'_>, sheet: &Sheet) -> Result<(), Error> {
    apply_view(se, sheet)?;
    apply_sizes(se, sheet)?;
    apply_cells(se, sheet)?;
    warn_unwritten_blanks(se, sheet);
    apply_features(se, sheet)
}

/// Two numbers are the same when they are equal, or both are not a number
/// (a model can hold NaN, which is not equal to itself).
fn same_f64(a: f64, b: f64) -> bool {
    a == b || (a.is_nan() && b.is_nan())
}

/// A date is the same when its time is: the serial follows the date system of
/// the file.
fn same_value(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => same_f64(*x, *y),
        (Value::Date { time: x, .. }, Value::Date { time: y, .. }) => x == y,
        _ => a == b,
    }
}

fn apply_view(se: &mut SheetEdit<'_>, sheet: &Sheet) -> Result<(), Error> {
    if !sheet
        .tab_color_rgb
        .eq_ignore_ascii_case(&se.tab_color_rgb())
    {
        se.set_tab_color(&sheet.tab_color_rgb);
    }
    if se.frozen() != (sheet.frozen_rows, sheet.frozen_cols) {
        se.set_frozen(sheet.frozen_rows, sheet.frozen_cols)?;
    }
    if se.show_grid_lines() == sheet.hide_grid_lines {
        se.set_show_grid_lines(!sheet.hide_grid_lines);
    }
    Ok(())
}

/// What a row element says.
struct RowFacts {
    height: Option<f64>,
    hidden: bool,
    /// The xf of a row with a custom format.
    style: Option<i64>,
}

/// What a `col` element says about one column.
struct ColFacts {
    width: Option<f64>,
    hidden: bool,
    style: Option<i64>,
}

/// The rows and columns of the file, by one-based number.
#[derive(Default)]
struct Layout {
    rows: BTreeMap<i64, RowFacts>,
    cols: BTreeMap<i64, ColFacts>,
}

fn read_layout(se: &mut SheetEdit<'_>) -> Layout {
    let mut layout = Layout::default();
    let Ok(root) = se.doc() else {
        return layout;
    };
    if let Some(data) = root.child("sheetData") {
        for row in data.children_named("row") {
            let number = int_or_limit(row.attr_or("r", "0"));
            if number < 1 {
                continue;
            }
            // As the reader: a row style needs a custom format and an `s`.
            let custom = on_off(row.attr_or("customFormat", ""));
            layout.rows.entry(number).or_insert_with(|| RowFacts {
                height: parse_float(row.attr_or("ht", "")),
                hidden: on_off(row.attr_or("hidden", "")),
                style: row
                    .attr("s")
                    .map(int_or_limit)
                    .filter(|s| custom && *s >= 0),
            });
        }
    }
    if let Some(cols) = root.child("cols") {
        for col in cols.children_named("col") {
            let low = int_or_limit(col.attr_or("min", "0")).max(1);
            let high = int_or_limit(col.attr_or("max", "0")).min(MAX_SHEET_COLS);
            for number in low..=high {
                layout.cols.entry(number).or_insert_with(|| ColFacts {
                    width: parse_float(col.attr_or("width", "")),
                    hidden: on_off(col.attr_or("hidden", "")),
                    style: Some(int_or_limit(col.attr_or("style", "0"))).filter(|s| *s > 0),
                });
            }
        }
    }
    layout
}

fn apply_sizes(se: &mut SheetEdit<'_>, sheet: &Sheet) -> Result<(), Error> {
    if !same_f64(se.default_row_height(), sheet.default_row_height) {
        if sheet.default_row_height > 0.0 {
            se.set_default_row_height(sheet.default_row_height)?;
        } else {
            tracing::warn!(
                "apply_workbook: sheet {}: the editor cannot remove the default row height",
                se.name()
            );
        }
    }
    // A file always has a default column width (declared, or from the
    // default font), so a model width of 0 cannot be written.
    if sheet.default_col_width <= 0.0 {
        tracing::warn!(
            "apply_workbook: sheet {}: the default column width {} cannot be written",
            se.name(),
            sheet.default_col_width
        );
    } else if !same_f64(se.default_col_width(), sheet.default_col_width) {
        se.set_default_col_width(sheet.default_col_width)?;
    }
    let merges: Vec<Range> = sheet.merges.iter().map(merge_range).collect();
    if se.merges() != merges {
        se.set_merges(&merges);
    }
    let layout = read_layout(se);
    apply_rows(se, sheet, &layout)?;
    apply_cols(se, sheet, &layout)
}

/// A merge is zero-based with spans; a range is one-based with its corners.
fn merge_range(m: &Merge) -> Range {
    Range {
        start_row: m.row as i64 + 1,
        start_col: m.col as i64 + 1,
        end_row: (m.row + m.row_span) as i64,
        end_col: (m.col + m.col_span) as i64,
    }
}

fn apply_rows(se: &mut SheetEdit<'_>, sheet: &Sheet, layout: &Layout) -> Result<(), Error> {
    let mut rows: BTreeSet<i64> = layout.rows.keys().copied().collect();
    let model_rows = sheet
        .row_heights
        .keys()
        .chain(sheet.row_styles.keys())
        .chain(sheet.hidden_rows.iter());
    rows.extend(model_rows.map(|r| *r as i64 + 1));
    for row in rows {
        let index = (row - 1) as usize;
        let facts = layout.rows.get(&row);
        let cur_height = facts.and_then(|f| f.height);
        match (sheet.row_heights.get(&index), cur_height) {
            (Some(w), Some(c)) if same_f64(*w, c) => {}
            (Some(w), _) => se.set_row_height(row, *w)?,
            (None, Some(_)) => se.clear_row_height(row)?,
            (None, None) => {}
        }
        let hidden = sheet.hidden_rows.contains(&index);
        if facts.is_some_and(|f| f.hidden) != hidden {
            se.set_row_hidden(row, hidden)?;
        }
        let cur_style = facts.and_then(|f| f.style).map(|xf| style_of(se, xf));
        match (sheet.row_styles.get(&index), cur_style) {
            (Some(w), Some(c)) if **w == *c => {}
            (Some(w), _) => se.set_row_style(row, w)?,
            (None, Some(_)) => se.clear_row_style(row)?,
            (None, None) => {}
        }
    }
    Ok(())
}

fn apply_cols(se: &mut SheetEdit<'_>, sheet: &Sheet, layout: &Layout) -> Result<(), Error> {
    let mut cols: BTreeSet<i64> = layout.cols.keys().copied().collect();
    let model_cols = sheet.col_widths.keys().chain(sheet.hidden_cols.iter());
    cols.extend(model_cols.map(|c| *c as i64 + 1));
    for col in cols {
        let index = (col - 1) as usize;
        let facts = layout.cols.get(&col);
        match (sheet.col_widths.get(&index), facts.and_then(|f| f.width)) {
            (Some(w), Some(c)) if same_f64(*w, c) => {}
            (Some(w), _) => se.set_col_width(col, *w)?,
            (None, Some(_)) => se.clear_col_width(col)?,
            (None, None) => {}
        }
        let hidden = sheet.hidden_cols.contains(&index);
        if facts.is_some_and(|f| f.hidden) != hidden {
            se.set_col_hidden(col, hidden)?;
            // A newly hidden column gets the default width; the model has none.
            if hidden && !sheet.col_widths.contains_key(&index) {
                se.clear_col_width(col)?;
            }
        }
    }
    apply_col_styles(se, sheet, layout)
}

/// The blank cell of a column of the model is the style of the column. The
/// model states the columns of its range only: a column style of the file
/// past the range stays (the reader gives no blank cell there).
fn apply_col_styles(se: &mut SheetEdit<'_>, sheet: &Sheet, layout: &Layout) -> Result<(), Error> {
    let range = sheet.cells.cols();
    let wanted: BTreeMap<i64, &Cell> = sheet
        .cells
        .col_blanks()
        .filter(|(c, _)| *c < range)
        .map(|(c, cell)| (c as i64 + 1, cell))
        .collect();
    let mut cols: BTreeSet<i64> = layout
        .cols
        .iter()
        .filter(|(c, f)| f.style.is_some() && **c <= range as i64)
        .map(|(c, _)| *c)
        .collect();
    cols.extend(wanted.keys());
    let base = style_of(se, 0);
    for col in cols {
        let cur = layout
            .cols
            .get(&col)
            .and_then(|f| f.style)
            .map_or_else(|| base.clone(), |xf| style_of(se, xf));
        let want = wanted.get(&col).map_or(&base, |cell| &cell.style);
        if **want == *cur {
            continue;
        }
        if **want == *base {
            se.clear_col_style(col)?;
        } else {
            se.set_col_style(col, want)?;
            // A new `col` gets the default width; the model has none.
            if !sheet.col_widths.contains_key(&((col - 1) as usize)) {
                se.clear_col_width(col)?;
            }
        }
    }
    Ok(())
}

/// Logs the blank cells of the model that the file cannot hold: a blank
/// cell of a row is the row style, which is `Sheet::row_styles`, and the
/// default blank cell is xf 0 of the file. The blank places keep the style
/// of their row or column.
/// A blank cell with no style (`Style::default()`, as `Cells::from_rows`
/// gives) states nothing.
fn warn_unwritten_blanks(se: &mut SheetEdit<'_>, sheet: &Sheet) {
    let base = style_of(se, 0);
    let unstated = crate::Style::default();
    let odd = |style: &crate::Style| *style != *base && *style != unstated;
    let odd_rows: Vec<usize> = sheet
        .cells
        .row_blanks()
        .filter(|(r, cell)| match sheet.row_styles.get(r) {
            Some(style) => **style != *cell.style,
            None => odd(&cell.style),
        })
        .map(|(r, _)| r)
        .collect();
    if let Some(first) = odd_rows.first() {
        tracing::warn!(
            "apply_workbook: sheet {}: the blank cell of row {} ({} rows in all) has a style that row_styles does not give, so it is not written",
            se.name(),
            first + 1,
            odd_rows.len()
        );
    }
    if odd(&sheet.cells.default_blank().style) {
        tracing::warn!(
            "apply_workbook: sheet {}: the default blank cell has a style that differs from xf 0 of the file, so it is not written",
            se.name()
        );
    }
}

fn style_of(se: &mut SheetEdit<'_>, xf: i64) -> std::sync::Arc<crate::Style> {
    se.file.resolved_styles().style_for(xf)
}

/// The shared formulas of a sheet: the master of each group, and the cells
/// that belong to a group.
#[derive(Default)]
struct Shared {
    /// `si` to the position and the text of the master.
    masters: HashMap<i64, (i64, i64, String)>,
    /// The position of each cell with an `si` to its `si`.
    groups: HashMap<(i64, i64), i64>,
}

fn read_shared(se: &mut SheetEdit<'_>) -> Shared {
    let mut shared = Shared::default();
    let Some(data) = se.doc().ok().and_then(|r| r.child("sheetData")) else {
        return shared;
    };
    for cell in data
        .children_named("row")
        .flat_map(|r| r.children_named("c"))
    {
        let Some((row, col)) = parse_ref(cell.attr_or("r", "")) else {
            continue;
        };
        let Some(f) = cell.child("f") else {
            continue;
        };
        let Some(si) = f
            .attr_or("si", "")
            .parse::<i64>()
            .ok()
            .filter(|si| *si >= 0)
        else {
            continue;
        };
        let (row, col) = (row as i64 + 1, col as i64 + 1);
        shared.groups.insert((row, col), si);
        let text = f.text();
        if !text.is_empty() {
            shared.masters.entry(si).or_insert((row, col, text));
        }
    }
    shared
}

/// Writes the cells of the model that differ from the file.
fn apply_cells(se: &mut SheetEdit<'_>, sheet: &Sheet) -> Result<(), Error> {
    let layout = read_layout(se);
    let shared = read_shared(se);
    let mut current: HashMap<(i64, i64), CellData> = se
        .cells()
        .into_iter()
        .map(|(r, c, data)| ((r, c), data))
        .collect();
    // A member of a shared formula reads with no formula text; its formula is
    // the master's, moved.
    for (pos, si) in &shared.groups {
        let Some((m_row, m_col, text)) = shared.masters.get(si) else {
            continue;
        };
        if let Some(data) = current.get_mut(pos).filter(|d| d.formula.is_empty()) {
            let (dr, dc) = (pos.0 - m_row, pos.1 - m_col);
            data.formula = crate::formula::shift_formula(text, dr, dc);
        }
    }

    let empty = CellData::default();
    let wanted = |pos: (i64, i64)| {
        let cell = usize::try_from(pos.0 - 1)
            .ok()
            .zip(usize::try_from(pos.1 - 1).ok())
            .and_then(|(r, c)| sheet.cells.get(r, c));
        (cell, current.get(&pos).unwrap_or(&empty))
    };

    // The cells of the model and the cells of the file in its range, then
    // the cells of the file outside it. A blank place of the model that the
    // file has no cell at is not visited: it takes the style of its row or
    // column, and the range can hold 2^34 places.
    let mut inside: BTreeSet<(i64, i64)> = sheet
        .cells
        .stored()
        .map(|(r, c, _)| (r as i64 + 1, c as i64 + 1))
        .collect();
    let mut outside: Vec<(i64, i64)> = Vec::new();
    for pos in current.keys().copied() {
        if wanted(pos).0.is_some() {
            inside.insert(pos);
        } else {
            outside.push(pos);
        }
    }
    outside.sort_unstable();
    let mut positions: Vec<(i64, i64)> = inside.into_iter().collect();
    positions.extend(outside);

    // A change of the formula of a shared formula master leaves its members
    // with no master, so each member becomes a formula of its own first. A
    // change of the cached value only keeps the master.
    let mut unshare: HashSet<i64> = HashSet::new();
    for pos in &positions {
        let (cell, cur) = wanted(*pos);
        let formula = cell.map_or("", |c| c.formula.as_str());
        let is_master = shared
            .groups
            .get(pos)
            .is_some_and(|si| shared.masters.get(si).is_some_and(|m| (m.0, m.1) == *pos));
        if is_master && formula_differs(formula, cur) {
            unshare.extend(shared.groups.get(pos));
        }
    }
    for (pos, si) in &shared.groups {
        let is_master = shared.masters.get(si).is_some_and(|m| (m.0, m.1) == *pos);
        if is_master || !unshare.contains(si) {
            continue;
        }
        if let Some(data) = current.get(pos) {
            se.set_formula(pos.0, pos.1, &data.formula, &data.value)?;
        }
    }

    let mut touched: Option<Range> = None;
    for pos in positions {
        let (cell, cur) = wanted(pos);
        // A cell outside the model goes with its style: the reader then
        // gives it the style of its row or column, as the model has it.
        let Some(cell) = cell else {
            se.remove_cell(pos.0, pos.1);
            continue;
        };
        let cur_xf = match current.get(&pos) {
            Some(data) => data.style_id,
            None => implicit_xf(&layout, pos),
        };
        let mut wrote = apply_style(se, pos, cell, cur_xf)?;
        if value_differs(&cell.value, &cell.formula, cur) {
            write_value(se, pos, cell, cur)?;
            wrote = true;
        }
        if wrote {
            touched = Some(grow(touched, pos));
        }
    }
    if let Some(used) = touched {
        let declared = se.dimension();
        let bounds = declared.map_or(used, |d| union(d, used));
        if declared != Some(bounds) {
            se.set_dimension(bounds);
        }
    }
    Ok(())
}

fn grow(range: Option<Range>, pos: (i64, i64)) -> Range {
    let cell = Range {
        start_row: pos.0,
        start_col: pos.1,
        end_row: pos.0,
        end_col: pos.1,
    };
    range.map_or(cell, |r| union(r, cell))
}

fn union(a: Range, b: Range) -> Range {
    Range {
        start_row: a.start_row.min(b.start_row),
        start_col: a.start_col.min(b.start_col),
        end_row: a.end_row.max(b.end_row),
        end_col: a.end_col.max(b.end_col),
    }
}

/// The xf of a cell that has no element: the row's, else the column's, else
/// the first.
fn implicit_xf(layout: &Layout, pos: (i64, i64)) -> i64 {
    layout
        .rows
        .get(&pos.0)
        .and_then(|r| r.style)
        .or_else(|| layout.cols.get(&pos.1).and_then(|c| c.style))
        .unwrap_or(0)
}

fn formula_differs(formula: &str, cur: &CellData) -> bool {
    cur.formula != formula.strip_prefix('=').unwrap_or(formula)
}

fn value_differs(value: &Value, formula: &str, cur: &CellData) -> bool {
    formula_differs(formula, cur) || !same_value(&cur.value, value)
}

/// Gives the cell the style of the model. The xf that the model names stays
/// when it exists in the file and has the style; else the style gets an xf.
fn apply_style(
    se: &mut SheetEdit<'_>,
    pos: (i64, i64),
    cell: &Cell,
    cur_xf: i64,
) -> Result<bool, Error> {
    let table = se.file.resolved_styles();
    if *table.style_for(cur_xf) == *cell.style {
        return Ok(false);
    }
    let named = usize::try_from(cell.style_id)
        .is_ok_and(|i| i < table.xf_count() && *table.style_for(cell.style_id) == *cell.style);
    if named {
        se.cell_style_index(pos.0, pos.1)?;
        se.set_cell_s(pos.0, pos.1, cell.style_id)?;
    } else {
        se.set_cell_style(pos.0, pos.1, &cell.style)?;
    }
    Ok(true)
}

/// Writes the value and the formula of a cell. A formula that the cell
/// already has keeps its element, so an array or shared formula stays one;
/// only its cached value changes.
fn write_value(
    se: &mut SheetEdit<'_>,
    pos: (i64, i64),
    cell: &Cell,
    cur: &CellData,
) -> Result<(), Error> {
    let (row, col) = pos;
    let (value, formula) = (&cell.value, cell.formula.as_str());
    if !formula.is_empty() {
        if !formula_differs(formula, cur) {
            return se.set_cached_value(row, col, value);
        }
        return se.set_formula(row, col, formula, value);
    }
    match value {
        Value::Empty => {
            se.clear_cell(row, col);
            Ok(())
        }
        Value::String(s) => se.set_string(row, col, s),
        Value::Number(n) => se.set_number(row, col, *n),
        Value::Bool(b) => se.set_bool(row, col, *b),
        Value::Date { time, .. } => se.set_date(row, col, *time),
        Value::Error(text) => se.set_error(row, col, text),
    }
}

fn apply_features(se: &mut SheetEdit<'_>, sheet: &Sheet) -> Result<(), Error> {
    let comments = se.comments();
    if comments != sheet.comments {
        for old in &comments {
            let kept = sheet
                .comments
                .iter()
                .any(|c| c.row == old.row && c.col == old.col);
            if !kept {
                se.remove_comment(old.row, old.col)?;
            }
        }
        for new in sheet.comments.iter().filter(|c| !comments.contains(c)) {
            se.set_comment(new.clone())?;
        }
    }
    if se.hyperlinks() != sheet.hyperlinks {
        se.set_hyperlinks(&sheet.hyperlinks)?;
    }
    if se.conditional_formats() != sheet.cond_fmts {
        se.set_conditional_formats(&sheet.cond_fmts)?;
    }
    if se.auto_filter() != sheet.auto_filter {
        se.set_auto_filter(sheet.auto_filter.as_ref())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nan_is_the_same_as_nan() {
        assert!(same_f64(f64::NAN, f64::NAN));
        assert!(!same_f64(f64::NAN, 1.0));
        assert!(same_value(
            &Value::Number(f64::NAN),
            &Value::Number(f64::NAN)
        ));
        assert!(!same_value(&Value::Number(f64::NAN), &Value::Number(0.0)));
    }
}
