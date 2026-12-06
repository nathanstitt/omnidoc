# Request — xlsx features for tinycld calc

> **Note (v2.0.0, 2026-12-05).** This request was made against the Go package `pkg/xlsx`, and
> items 1–10 were released in the Go library (v1.1.0 and v1.1.2). In v2.0.0 the Rust crate
> `omnidoc-xlsx` (`crates/xlsx`) replaces `pkg/xlsx`, and it has each item. There is no Go
> library in v2.0.0. The proposals below keep the Go names of the request. The **Built:** notes
> give the Rust names. The Go types map to Rust as follows: `xlsx.Read` is `Workbook::open` or
> `Workbook::open_bytes`; `xlsx.Edit` is `File::edit`; `SheetEdit` is `SheetEdit`; a Go field or
> method `CamelCase` is the Rust `snake_case` name.

Requested by the tinycld `calc` package (`calc/server/bootstrap.go`, `pivot.go`, `persist.go`).
calc reads an xlsx with `xlsx.Read` / `xlsx.Edit` (Go) and writes it back with the `SheetEdit`
editor. Each item below is a fact that calc must read on import and keep on save. Before items
1–10, the xlsx package did not give it to calc, so the fact was lost on import, on save, or both.

The reference file is a Google Sheets export (`workers-comp.xlsx`, kept by the calc team). Items
found later are added at the end of this file.

Status legend: ☐ open · ◐ in progress · ☑ done (released in version …).

## Status (2026-10-29)

- Items 1–9 are done and released in v1.1.0 (merged in
  [PR #176](https://github.com/nathanstitt/omnidoc/pull/176)). calc uses v1.1.0.
- Item 10 (hidden rows and columns) is done and released in v1.1.2.
- Each item has a **Built:** note that gives the Rust API and tells where it differs from the
  proposal.
- In the Go library, the anonymized reference export was `testdata/xlsx/google-export.xlsx`
  (repository license), and `pkg/xlsx/reference_test.go` pinned items 1, 2, 4, and 5 against it.
  It also checked calc's save loop: writing back every fact as read leaves the file
  byte-identical, and both pivots survive remove-then-add unchanged. The file and the test were
  deleted at the cut-over to Rust (2026-12-05); no Rust test pins them yet. The Go test checked:
  - Gridlines are off on sheets 2 and 3.
  - The autoFilter is `A1:BY35` and the frozen pane is 1×2.
  - The default font is Arial 10, and no cell font is left without a size.
  - The `x="-2"` placeholder reads as `ValuesAxis "col"`.
  - `numFmtId="164"` resolves to `"$"#,##0.00`.
  - C34 is 7800.87, BC34 is 420323.55, and BG38 is 425717.05.
  - BD2 is cached as `0.0152330746`, because Google rounds caches to ten digits. BC2/BC34 in full
    precision is 0.015233074615971435.
  - The pivot sheets have no cached output cells, so the 420323.55 grand total is checked as
    SUM(BC2:BC33).
- The check found one more gap, now fixed. A pivot re-add wrote 20 cache fields all named `" "`,
  and it named date headers `FieldN`. `PivotTable::cache_fields` keeps the cache names on
  re-add.
- The file also showed that padding cells (cells with no `<c>` element) had no style. They
  now carry xf 0's style, so an unstyled cell draws in the default font (item 5).
- Added on the omnidoc side, which calc can use:
  - Writing back an unchanged fact (gridlines, autoFilter, hyperlinks) leaves the sheet part
    byte-identical. calc can push every sheet's facts on every save.
  - `File::move_sheet`/`delete_sheet` keep sheet-local defined names (such as `_FilterDatabase`)
    on their sheet.
- `SheetEdit::set_name` rewrites the sheet's own `_FilterDatabase` (and print) names. Known gap: it does not
  rewrite the old sheet name in cell formulas or other defined names (omnidoc backlog X1).
- A review pass (tinycld) found 13 issues; all are fixed in PR #176. They include: a pivot with a
  calculated cache field can be re-added; a typed edit of a filter column read with `Raw` is
  written; and `set_auto_filter(None)` on a sheet without a filter keeps an Advanced Filter's name.

---

## 1. Sheet view: gridlines

- ☑ v1.1.0 **Read and write `<sheetView showGridLines="0">`.**
  - Read: add `Sheet.ShowGridLines bool` (default `true` when the attribute is absent).
  - Write: add `SheetEdit.SetShowGridLines(bool)`. Keep all other `sheetView` attributes and
    children (`pane`, `selection`).
  - Reference file: sheets 2 and 3 set `showGridLines="0"`. calc shows gridlines on them.
  - **Built:** the read field is `Sheet::hide_grid_lines` (true for `showGridLines="0"`), so a
    default `Sheet` shows gridlines. The editor has `SheetEdit::show_grid_lines()` and
    `set_show_grid_lines(bool)`. The write changes every `sheetView` of the sheet.

## 2. AutoFilter

- ☑ v1.1.0 **Read and write the sheet `<autoFilter>`.**
  - Read: add `Sheet.AutoFilter *AutoFilter` with `Ref string` (for example `A1:BY35`) and the
    `<filterColumn>` children: `ColID int`, the `<filters>` value list, `blank="1"`, and
    `<customFilters>` (operator and value). Keep unknown children as raw XML for passthrough.
  - Read the hidden `_xlnm._FilterDatabase` defined name. It is already in `DefinedNames`; no
    change is necessary if `AutoFilter` is given.
  - Write: add `SheetEdit.SetAutoFilter(*AutoFilter)` (nil removes it and the
    `_xlnm._FilterDatabase` name).
  - Reference file: `detail` has `<autoFilter ref="$A$1:$BY$35"/>`. Note the absolute (`$`)
    references — return the ref without `$`, or document that it can contain `$`.
  - **Built:** `Sheet::auto_filter` is an `Option<AutoFilter>`. `AutoFilter::r#ref` never
    contains `$`. Columns (`FilterColumn`) are typed for every filter kind (values, blank, date
    groups, custom, top10, dynamic, color, icon), with `raw` per column and `extra` for
    `sortState`/`extLst`. The editor has `SheetEdit::auto_filter()` and
    `set_auto_filter(Option<&AutoFilter>)` (`None` removes the filter and its name).

## 3. Hyperlinks

- ☑ v1.1.0 **Read and write cell hyperlinks (`<hyperlinks>` + the sheet rels).**
  - Read: add `Sheet.Hyperlinks []Hyperlink` with `Ref string`, `URL string` (resolved from the
    external relationship `r:id`), `Location string` (internal target, for example `Sheet2!A1`),
    `Display string`, and `Tooltip string`.
  - Write: add `SheetEdit.SetHyperlinks([]Hyperlink)`. It replaces the sheet's hyperlinks and
    adds or removes the `TargetMode="External"` relationships.
  - calc now stores a link per cell. Until this ships, a saved link is lost on the next load.
  - **Built:** `Sheet::hyperlinks` (a `Vec<Hyperlink>` with `r#ref`, `url`, `location`,
    `display`, `tooltip`), `SheetEdit::set_hyperlinks(&[Hyperlink])` and
    `SheetEdit::hyperlinks()`. `r#ref` has `$` stripped.

## 4. Pivot tables

- ☑ v1.1.0 **Expose the "Values" placeholder on an axis.** In `<colFields><field x="-2"/></colFields>`
  (and in `rowFields`), `x="-2"` is not a cache field. It marks where the data-field captions go.
  Today `fieldName(-2)` returns `""` and calc gets an axis field with an empty name. Do not add
  it to `Rows`/`Cols`; add `PivotTable.ValuesAxis string` (`"col"` or `"row"`) and
  `ValuesPosition int`.
  - **Built:** `PivotTable::values_axis` and `values_position`. `values_position` is the number
    of axis fields before the placeholder. `File::add_pivot_table` writes it back.
- ☑ v1.1.0 **Data field number format.** Read `<dataField numFmtId="…">` and, when it is absent, the
  `numFmtId` on the matching `<pivotField>`. Add `PivotValueField.NumFmt string` (the format code,
  resolved through the styles part the same way as `Style.NumFmt`). Reference file: every pivot
  field has `numFmtId="164"` (`"$"#,##0.00`).
  - Today calc falls back to the format of the first number cell in the source column. A value
    field over a text column (reference file: "SUM of Employee") has no number cell, so calc
    shows `0` where Excel and Google show `$0.00`.
  - **Built:** `PivotValueField::num_fmt`. `File::add_pivot_table` writes it as the dataField
    `numFmtId`. "SUM of Employee" reads `"$"#,##0.00` from its pivotField (the Go test pinned
    this against the reference file).
- ☑ v1.1.0 **Axis item sort order.** Read `<pivotField sortType="ascending|descending">` for axis fields.
  Add a `Sort string` to an axis-field type (today axis fields are plain `[]string`, so this
  needs a small struct, for example `PivotAxisField{Name, Sort string}`).
  - **Built:** `PivotTable::axis_sort`, a `BTreeMap<String, String>` (field name →
    `"ascending"` / `"descending"`). This keeps `rows`/`cols`/`filters` as `Vec<String>`.
- ☑ v1.1.0 **Location metadata.** Read `<location firstHeaderRow firstDataRow firstDataCol>`. calc uses
  these to place the header band.
  - **Built:** `PivotTable::location_info`, an `Option<PivotLocation>` (also `row_page_count`/
    `col_page_count`).
- ☑ v1.1.0 **Show-empty / row header caption.** Read `rowHeaderCaption`, `colHeaderCaption`, and
  `dataCaption` from `<pivotTableDefinition>`.
  - **Built:** `data_caption`, `row_header_caption`, `col_header_caption`, plus
    `grand_total_caption`, `missing_caption`/`hide_missing` (the "for empty cells show" setting),
    and `error_caption`/`show_error`, on `PivotTable`. All are written back.

## 5. Workbook default font

- ☑ v1.1.0 **Expose the workbook default font.** Add `Workbook.DefaultFont Font` (the font of the
  `Normal` cell style, `<cellStyleXfs>` xf 0, normally `<fonts>` index 0).
  - When a cell font has no `<sz>` (reference file: fonts 5 has `name="Arial"` and no size), the
    resolved `Font.Size` is 0. Excel and Google show it at the default size (10pt in the
    reference file). Either resolve the missing size to the default in `Style.Font`, or give the
    default to calc so it can do it.
  - calc also needs the default font name and size to draw cells that have no style (xf 0).
  - **Built:** `Workbook::default_font` and `File::default_font()`. `Style::font` fills a missing
    size AND a missing name from the default font.

## 6. Sheet default column width

- ☑ v1.1.0 **Document the unit of `DefaultColWidth`.** It is the raw `defaultColWidth` attribute (character
  units). Confirm that a sheet with only `baseColWidth` returns the derived width
  (`baseColWidth + 5px padding` rule), not 0.
  - **Built:** the unit is characters (widths of the default font's widest digit). A sheet with
    only `baseColWidth`, or with no `sheetFormatPr`, now returns the derived width: the digits
    plus 5 px, rounded up to a multiple of 8 px as Excel does. Calibri 11 / Arial 10 → 9.140625.
    The field is `Sheet::default_col_width`; `default_col_width_for` gives the derived width.

## 7. Sheet reorder and sheet-scoped names

- ☑ v1.1.0 **`MoveSheet` must remap sheet indexes.** After a move, a defined name's `localSheetId` and
  `<workbookView activeTab>` still hold the old index, so a sheet-scoped name can point at the
  wrong sheet. calc now reorders sheets on save (it inserts a sheet for an imported pivot).
  - **Built:** `File::move_sheet` remaps `localSheetId`, `activeTab`, and `firstSheet`.
    `File::delete_sheet` does too: the deleted sheet's local names go, and a deleted active tab passes to the sheet that
    takes its place.

## 8. Sheet default sizes on write

- ☑ v1.1.0 **Add `SheetEdit.SetDefaultRowHeight(pt)` / `SetDefaultColWidth(chars)`** (writes
  `<sheetFormatPr>`). calc reads the defaults on import; it cannot save a change to them yet.
  - **Built:** `SheetEdit::set_default_row_height(pt)` and `set_default_col_width(chars)`, plus
    the readers `SheetEdit::default_row_height()`/`default_col_width()`.
    A height is (0, 409] pt and is written with `customHeight="1"`. A width is (0, 255]
    characters. A sheet with no `sheetFormatPr` gets one with the required `defaultRowHeight`:
    12.75 for an Arial 10 workbook, else 15.

## 9. 1904 date system

- ☑ v1.1.0 **Expose the date system per formula cache.** A `KindDate` cached value in a 1904 workbook is
  a 1904-system serial. calc's formula engine uses the 1900 system. Either give the serial in the
  1900 system, or keep `Workbook.Date1904` (already present) documented as the switch callers
  must apply to `Value.F`.
  - **Built:** the serial of `Value::Date { serial, time }` stays the stored serial (see
    `Workbook::date1904`). `omnidoc_xlsx::serial_1900(serial, date1904)` converts to the 1900
    system, and `serial_from_1900` converts back before `SheetEdit::set_number`. The offset is
    1462 days. The `time` of `Value::Date` is correct in both systems.

## 10. Hidden rows and columns

- ☑ v1.1.2 **Read and write the hidden flag on rows and columns.** A row is hidden by
  `<row r="5" hidden="1">`, and a column by `<col min="3" max="3" hidden="1">`. Google and Excel
  write `hidden="1"` for rows that a filter hides and for rows or columns that the user hid. Today
  `parseRowElement` reads only `ht`, `s`, and `customFormat`, and `parseColElement` reads only
  `min`, `max`, `width`, and `style`. The flag is lost on import, so calc shows every hidden row.
  The editor keeps the attribute on save, but calc cannot read it or set it.
  - Proposed read API: `Sheet.HiddenRows map[int]bool` and `Sheet.HiddenCols map[int]bool`
    (zero-based, like `RowHeights` and `ColWidths`). A hidden row with no `ht` must still show in
    `HiddenRows`.
  - Proposed write API: `SheetEdit.SetRowHidden(row int, hidden bool)` and
    `SheetEdit.SetColHidden(col int, hidden bool)`, plus the readers `RowHidden(row)` and
    `ColHidden(col)`. `SetColHidden` splits a `<col>` range the same way `SetColWidth` does.
    Unhiding removes the attribute. When nothing changes, the sheet part stays byte-identical.
  - The row's `ht` stays as it is, so unhiding a row gives back its height. Today calc saves a
    row that a filter hides as `ht="0" customHeight="1"`, which loses the height. calc will
    change to `SetRowHidden` when this item is released.
  - Reference file: the export has no hidden rows. A test file needs a filtered row
    (`hidden="1"` inside the autoFilter range), a hand-hidden row outside it, and a hidden column
    range `min..max` that is wider than one column.
  - **Built:** `Sheet::hidden_rows` and `Sheet::hidden_cols` (each a `BTreeSet<usize>`,
    zero-based, like `row_heights` and `col_widths`), and `SheetEdit::set_row_hidden(row, hidden)`,
    `set_col_hidden(col, hidden)`, `row_hidden(row)` and `col_hidden(col)`. `set_row_hidden` and
    `set_col_hidden` return an error for a row or column out of range (1..1048576, 1..16384).
    Showing a row or column drops an element left with nothing else to say. Hiding a column no
    range covers writes a `<col>` at the sheet's default width. `set_col_width`/`clear_col_width`
    split ranges the same way, so a width change keeps the hidden flag. The Go test
    `pkg/xlsx/hidden_test.go` used the test file described above; it was deleted at cut-over. Rows
    hidden by default (`sheetFormatPr zeroHeight="1"`) are not read (backlog X2).

---

## Notes for later items

Add new items above this line, with the section number, the XML that carries the fact, the
API you propose, and the reference file location.
