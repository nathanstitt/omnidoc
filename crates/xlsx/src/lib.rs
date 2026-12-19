//! SpreadsheetML (`.xlsx`) workbooks.
//!
//! The reader ([`Workbook::open_bytes`]) gives each sheet's cached cell
//! values, the last values that Excel computed and stored in the file, as
//! display text and typed values, with the presentation facts that a
//! document conversion needs: fonts, fills, alignment, borders, merged
//! ranges, conditional formats, comments, hyperlinks and the auto filter.
//! Formulas are not evaluated.
//!
//! A text field is a `String`, and an empty text means that the field is
//! absent. A field that can be absent and has no empty value is an `Option`.

// Input that is not valid is an error, never a panic.
#![cfg_attr(
    not(test),
    deny(
        clippy::expect_used,
        clippy::unwrap_used,
        clippy::panic,
        clippy::unreachable
    )
)]

pub mod coords;
pub use omnidoc_xml::dom;
pub mod numfmt;

pub use edit::{
    AlignmentPatch, BorderPatch, CellData, EdgePatch, File, FillPatch, FontPatch, PivotLocation,
    PivotTable, PivotValueField, SheetEdit, StylePatch,
};

mod autofilter;
mod cells;
mod cf;
mod colwidth;
mod comments;
mod edit;
mod formula;
mod hyperlinks;
mod package;
mod parse;
#[cfg(feature = "serde")]
mod serde_bytes_b64;
#[cfg(feature = "serde")]
mod serde_f64;
mod time;
use omnidoc_xml::unmarshal;
mod value;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

pub use cells::Cells;

/// A cap on the cells of the used ranges of the sheets that a caller lays
/// out (rows times columns): a full BIFF8 sheet is 65536 × 256 cells. The
/// reader does not use it, as [`Cells`] is sparse: a sheet of one cell at
/// XFD1048576 opens as one cell. A caller that makes a cell for each place
/// of a range (omnidoc lays out each as a table cell) caps the ranges with
/// it, and gives [`Error::GridTooLarge`] over the cap: a small hostile file
/// cannot make a conversion of millions of empty cells.
pub const MAX_GRID_CELLS: usize = 1 << 23;

pub use autofilter::{
    AutoFilter, ColorFilter, CustomFilter, CustomFilters, DateGroupItem, DynamicFilter,
    FilterColumn, IconFilter, Top10Filter,
};
pub use cf::{CfRule, ConditionalFormatting};
pub use colwidth::default_col_width_for;
pub use comments::Comment;
pub use coords::{cell_ref, column_name, parse_cell_ref, parse_range, BadRef, Range};
pub use hyperlinks::Hyperlink;
pub use time::DateTime;
pub use value::{serial_1900, serial_from_1900};

/// An error of the reader or the editor.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// The input is not a SpreadsheetML package.
    #[error("not an xlsx file")]
    NotXlsx(#[source] NotXlsx),
    /// The file could not be read.
    #[error("read {}", path.display())]
    Io {
        path: std::path::PathBuf,
        #[source]
        source: std::io::Error,
    },
    /// No sheet has this name.
    #[error("sheet {0:?} not found")]
    SheetNotFound(String),
    /// A sheet of this name exists.
    #[error("sheet {0:?} already exists")]
    SheetExists(String),
    /// A sheet name that Excel refuses, and why.
    #[error("sheet name {name:?} is not valid: {reason}")]
    SheetName { name: String, reason: &'static str },
    /// An error value that is not an error code of Excel.
    #[error("{0:?} is not an error code")]
    ErrorCode(String),
    /// An edit would leave no visible sheet.
    #[error("a workbook must keep at least one visible sheet")]
    LastVisibleSheet,
    /// A cell outside the sheet (rows 1 to 1048576, columns 1 to 16384).
    #[error("cell ({row}, {col}) outside the sheet")]
    CellOutOfRange { row: i64, col: i64 },
    /// A row outside the sheet.
    #[error("row {0} outside the sheet")]
    RowOutOfRange(i64),
    /// A column outside the sheet.
    #[error("column {0} outside the sheet")]
    ColumnOutOfRange(i64),
    /// A sheet position outside the sheet list.
    #[error("sheet index {index} outside the {count} sheets")]
    SheetIndex { index: i64, count: usize },
    /// The used range of a sheet (`rows` × `cols`) takes the cells of the
    /// sheets past `limit`, the cell budget of the caller (by default
    /// [`MAX_GRID_CELLS`]). The reader does not give it; a caller that caps
    /// the cells it lays out does.
    #[error("used range of {rows}x{cols} cells takes the sheets past the limit of {limit} cells")]
    GridTooLarge {
        rows: usize,
        cols: usize,
        limit: usize,
    },
    /// A cell reference or range that is not valid.
    #[error(transparent)]
    Ref(#[from] BadRef),
    /// A part that the package does not have.
    #[error("missing part {0}")]
    MissingPart(String),
    /// A part that is not well-formed XML.
    #[error("part {name}")]
    Part {
        name: String,
        #[source]
        source: omnidoc_xml::dom::XmlError,
    },
    /// A part with no root element.
    #[error("part {0} has no root element")]
    NoRoot(String),
    /// A part that is not UTF-8.
    #[error("part {0} is not UTF-8")]
    PartUtf8(String),
    /// A raw XML fragment of an edit that is not well-formed.
    #[error("XML fragment")]
    Fragment(#[source] omnidoc_xml::dom::XmlError),
    /// A raw XML fragment with no element.
    #[error("XML fragment has no root element")]
    FragmentNoRoot,
    /// The package could not be written: the operation (write, copy,
    /// close) and the entry name.
    #[error("{op} {name}")]
    Zip {
        op: &'static str,
        name: String,
        #[source]
        source: omnidoc_zip::Error,
    },
    /// The styles part has no `cellXfs` element.
    #[error("styles part has no cellXfs")]
    NoCellXfs,
    /// A stored child position of an XML tree that no longer holds an
    /// element. The editor does not give it for any input; it is the
    /// error in place of a panic.
    #[error("a stored XML child position holds no element")]
    StaleIndex,
    /// A date before 1900 or after 9999, which a cell cannot hold.
    #[error("date {0} out of range")]
    DateOutOfRange(String),
    /// A frozen pane larger than the sheet.
    #[error("frozen pane of {rows} rows and {cols} columns is outside the sheet")]
    FrozenPane { rows: i64, cols: i64 },
    /// A default row height outside (0, 409] points.
    #[error("default row height {0} pt is outside (0, 409]")]
    DefaultRowHeight(f64),
    /// A default column width outside (0, 255] characters.
    #[error("default column width {0} is outside (0, 255]")]
    DefaultColWidth(f64),
    /// A hyperlink of [`SheetEdit::set_hyperlinks`] that is not valid: its
    /// index and the cause.
    #[error("hyperlink {index}")]
    Hyperlink {
        index: usize,
        #[source]
        source: Box<Error>,
    },
    /// A hyperlink with no URL and no location.
    #[error("a hyperlink needs a URL or a location")]
    HyperlinkTarget,
    /// A hyperlink URL longer than the limit of Excel.
    #[error("URL of {len} characters is longer than the limit of {limit}")]
    HyperlinkLength { len: usize, limit: usize },
    /// A filter column of an auto filter that is not valid: its index and
    /// the cause.
    #[error("filter column {index}")]
    FilterColumn {
        index: usize,
        #[source]
        source: Box<Error>,
    },
    /// A filter column id outside the columns of the filter range.
    #[error("column id {col_id} is outside the {width} columns of {range}")]
    FilterColumnId {
        col_id: i64,
        width: i64,
        range: String,
    },
    /// Two filter columns with the same column id.
    #[error("column id {0} is already filtered")]
    FilterColumnRepeated(i64),
    /// A filter column that sets more than one kind of filter.
    #[error("a filter column sets more than one filter kind")]
    FilterKinds,
    /// A custom filter with a number of comparisons other than 1 or 2.
    #[error("custom filter has {0} comparisons; the schema allows 1 or 2")]
    CustomFilterCount(usize),
    /// A pivot table with no target location.
    #[error("pivot table {0:?} needs a target location")]
    PivotLocation(String),
    /// A pivot field that is not a column of the source range: the axis
    /// (row, column, value) and the name.
    #[error("pivot {axis} field {name:?} is not a source column")]
    PivotField { axis: &'static str, name: String },
    /// A pivot values axis other than "row" or "col".
    #[error("pivot values axis {0:?} is not \"row\" or \"col\"")]
    PivotValuesAxis(String),
    /// A pivot sort order other than "ascending" or "descending".
    #[error("pivot sort {order:?} for field {field:?} is not \"ascending\" or \"descending\"")]
    PivotSortOrder { order: String, field: String },
    /// A pivot sort on a field that is not a row or column field.
    #[error("pivot sort field {0:?} is not an axis field")]
    PivotSortField(String),
}

/// Why the input is not a SpreadsheetML package.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum NotXlsx {
    /// The data is not a ZIP archive.
    #[error("not a zip archive")]
    Zip(#[from] omnidoc_zip::Error),
    /// The package has no `[Content_Types].xml`.
    #[error("missing [Content_Types].xml")]
    NoContentTypes,
    /// The package has no workbook part.
    #[error("missing workbook part")]
    NoWorkbook,
    /// The workbook part is not well-formed XML.
    #[error("malformed workbook part")]
    Workbook(#[source] omnidoc_xml::dom::XmlError),
    /// The workbook part has no root element.
    #[error("workbook part has no root element")]
    WorkbookEmpty,
    /// A number of the workbook part does not parse.
    #[error("invalid number in the workbook part")]
    WorkbookNumber(#[source] omnidoc_xml::unmarshal::NumError),
    /// The workbook part has no `sheets` element.
    #[error("workbook has no sheets element")]
    NoSheets,
    /// A sheet element has no relationship id.
    #[error("sheet {0:?} has no relationship id")]
    SheetRelId(String),
    /// A sheet relationship that names no part.
    #[error("sheet relationship {0} unresolved")]
    SheetRel(String),
}

impl From<NotXlsx> for Error {
    fn from(e: NotXlsx) -> Error {
        Error::NotXlsx(e)
    }
}

/// A parsed workbook: its sheets in workbook order and the workbook facts.
///
/// With the feature `serde`, each public type has a JSON form: camelCase
/// field names, enums tagged with `"type"` (a variant with a value keeps it
/// in `"value"`), and byte fields as base64 text. A field that is missing
/// is an error, except an `Option` field, which reads as `None`; a key that
/// the type does not have is an error, in a struct and in an enum object.
/// A float that is not finite is the text `"NaN"`, `"Infinity"` or
/// `"-Infinity"`. A cell style that two cells share is written for each
/// cell, and read as one `Arc` for each cell. `tests/serde_golden.json`
/// pins the form.
///
/// A Rust reader of the form must turn on the feature `float_roundtrip` of
/// `serde_json`: without it, its parser is not correctly rounded and a float
/// can change by 1 ULP. `JSON.parse` of JavaScript is exact.
#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "camelCase", deny_unknown_fields)
)]
pub struct Workbook {
    /// Every sheet, the hidden ones included ([`Sheet::visibility`]).
    pub sheets: Vec<Sheet>,
    /// The 1904 date system (old Mac Excel). [`Value::Date`] already uses
    /// it; each serial in the file counts from 1904-01-01.
    pub date1904: bool,
    /// The defined names in file order.
    pub defined_names: Vec<DefinedName>,
    /// The font of the Normal cell style. A cell font with no size or name
    /// takes this font's size and name.
    pub default_font: Font,
}

/// A defined name (a named range or expression).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "camelCase", deny_unknown_fields)
)]
pub struct DefinedName {
    pub name: String,
    /// The definition text (`Sheet1!$A$1:$B$4`).
    pub refers_to: String,
    /// The zero-based index of the sheet that the name is local to, or
    /// `None` for a workbook name.
    pub local_sheet: Option<i64>,
    pub hidden: bool,
    /// Additional attributes by qualified XML name, including extension attributes.
    pub extra_attributes: BTreeMap<String, String>,
}

/// The view state of a sheet.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(
        tag = "type",
        content = "value",
        rename_all = "camelCase",
        deny_unknown_fields
    )
)]
pub enum Visibility {
    #[default]
    Visible,
    /// Hidden by the user.
    Hidden,
    /// Hidden past the user interface (`state="veryHidden"`).
    VeryHidden,
}

/// One worksheet: its used range, with the sheet facts.
#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "camelCase", deny_unknown_fields)
)]
pub struct Sheet {
    pub name: String,
    pub visibility: Visibility,
    /// The used range: the cells of the file, and the blank cells of the
    /// rest (see [`Cells`]).
    pub cells: Cells,
    /// The merged ranges in file order.
    pub merges: Vec<Merge>,
    /// The tab colour as `RRGGBB`, or "".
    pub tab_color_rgb: String,
    pub frozen_rows: i64,
    pub frozen_cols: i64,
    /// The first sheet view hides the grid lines.
    pub hide_grid_lines: bool,
    /// The explicit height in points of a row (zero-based index).
    #[cfg_attr(feature = "serde", serde(with = "crate::serde_f64::map"))]
    pub row_heights: BTreeMap<usize, f64>,
    /// The style of a row with a custom format (zero-based index).
    pub row_styles: BTreeMap<usize, Arc<Style>>,
    /// The explicit width of a column in character units (zero-based).
    #[cfg_attr(feature = "serde", serde(with = "crate::serde_f64::map"))]
    pub col_widths: BTreeMap<usize, f64>,
    /// The hidden rows (zero-based).
    pub hidden_rows: BTreeSet<usize>,
    /// The hidden columns (zero-based).
    pub hidden_cols: BTreeSet<usize>,
    /// `sheetFormatPr defaultRowHeight` in points, or 0.
    #[cfg_attr(feature = "serde", serde(with = "crate::serde_f64"))]
    pub default_row_height: f64,
    /// The default column width in character units. Never 0: when the
    /// sheet gives none, it comes from `baseColWidth` and the default font,
    /// as Excel calculates it.
    #[cfg_attr(feature = "serde", serde(with = "crate::serde_f64"))]
    pub default_col_width: f64,
    pub cond_fmts: Vec<ConditionalFormatting>,
    pub comments: Vec<Comment>,
    pub auto_filter: Option<AutoFilter>,
    pub hyperlinks: Vec<Hyperlink>,
}

/// One cell: the display text, the typed value, the formula and the style.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "camelCase", deny_unknown_fields)
)]
pub struct Cell {
    /// The cached value through the number format of the cell.
    pub text: String,
    pub value: Value,
    /// The formula with no leading `=`, or "". A member of a shared formula
    /// has the formula of the group with its relative references moved.
    pub formula: String,
    /// The index of the cell format (`xf`) in the styles part.
    pub style_id: i64,
    /// The resolved style, shared between the cells of one `xf`.
    pub style: Arc<Style>,
}

impl Default for Cell {
    fn default() -> Self {
        Cell {
            text: String::new(),
            value: Value::Empty,
            formula: String::new(),
            style_id: 0,
            style: Arc::default(),
        }
    }
}

impl Cell {
    /// An empty cell of the style `style`: no text, value or formula.
    pub fn styled(style_id: i64, style: Arc<Style>) -> Cell {
        Cell {
            text: String::new(),
            value: Value::Empty,
            formula: String::new(),
            style_id,
            style,
        }
    }
}

/// A typed cached value.
#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(
        tag = "type",
        content = "value",
        rename_all = "camelCase",
        deny_unknown_fields
    )
)]
pub enum Value {
    /// No value (a cell with a style only, or a padding cell).
    #[default]
    Empty,
    String(String),
    Number(#[cfg_attr(feature = "serde", serde(with = "crate::serde_f64"))] f64),
    Bool(bool),
    /// A number whose format is a date or a time: the serial as stored, and
    /// the time it converts to (UTC).
    Date {
        #[cfg_attr(feature = "serde", serde(with = "crate::serde_f64"))]
        serial: f64,
        time: DateTime,
    },
    /// A cached error (`#DIV/0!`).
    Error(String),
}

/// A resolved cell format.
#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "camelCase", deny_unknown_fields)
)]
pub struct Style {
    pub font: Font,
    pub fill: Fill,
    pub alignment: Alignment,
    pub border: Border,
    pub num_fmt_id: i64,
    /// The format code, or "" for General.
    pub num_fmt: String,
    pub protection: Option<Protection>,
}

#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "camelCase", deny_unknown_fields)
)]
pub struct Font {
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    /// The `u` value (`single`, `double`, …) or "" for none.
    pub underline: String,
    /// The size in points (0: not set).
    #[cfg_attr(feature = "serde", serde(with = "crate::serde_f64"))]
    pub size: f64,
    pub name: String,
    pub color: Color,
}

/// A fill: `pattern` is the pattern type (`solid`, `gray125`, …; "": none).
#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "camelCase", deny_unknown_fields)
)]
pub struct Fill {
    pub pattern: String,
    pub fg: Color,
    pub bg: Color,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "camelCase", deny_unknown_fields)
)]
pub struct Alignment {
    /// The declared alignments ("": default).
    pub horizontal: String,
    pub vertical: String,
    pub wrap_text: bool,
    pub indent: i64,
    pub text_rotation: i64,
    pub shrink_to_fit: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "camelCase", deny_unknown_fields)
)]
pub struct Border {
    pub top: Edge,
    pub right: Edge,
    pub bottom: Edge,
    pub left: Edge,
    pub diagonal: Edge,
    pub diagonal_up: bool,
    pub diagonal_down: bool,
}

/// A border edge: the style name (`thin`, `medium`, …; "": none) and the
/// colour.
#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "camelCase", deny_unknown_fields)
)]
pub struct Edge {
    pub style: String,
    pub color: Color,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "camelCase", deny_unknown_fields)
)]
pub struct Protection {
    pub locked: bool,
    pub hidden: bool,
}

/// A colour as the file gives it: an explicit RGB, an index of the legacy
/// palette, or a theme colour with a tint.
#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "camelCase", deny_unknown_fields)
)]
pub struct Color {
    /// `RRGGBB` for an explicit colour, else "".
    pub rgb: String,
    pub indexed: Option<i64>,
    pub theme: Option<i64>,
    /// The tint of a theme colour (-1 to 1).
    #[cfg_attr(feature = "serde", serde(with = "crate::serde_f64"))]
    pub tint: f64,
    pub auto: bool,
}

/// A merged range: the first cell (zero-based) and the size in cells.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "camelCase", deny_unknown_fields)
)]
pub struct Merge {
    pub row: usize,
    pub col: usize,
    pub row_span: usize,
    pub col_span: usize,
}

impl Workbook {
    /// Reads the workbook at `path`.
    pub fn open(path: impl AsRef<std::path::Path>) -> Result<Workbook, Error> {
        let path = path.as_ref();
        let data = std::fs::read(path).map_err(|source| Error::Io {
            path: path.to_path_buf(),
            source,
        })?;
        Workbook::open_bytes(&data)
    }

    /// Parses a workbook in memory.
    pub fn open_bytes(data: &[u8]) -> Result<Workbook, Error> {
        let archive = omnidoc_zip::Archive::new(data).map_err(NotXlsx::Zip)?;
        let pkg = package::Package::new(archive);
        if !pkg.has("[Content_Types].xml") {
            return Err(NotXlsx::NoContentTypes.into());
        }
        parse::parse_workbook(&pkg)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // A styled cell is a default cell with the style it is given, and holds
    // that style, not a copy.
    #[test]
    fn a_styled_cell_holds_its_style() {
        let style = Arc::new(Style::default());
        let cell = Cell::styled(7, Arc::clone(&style));
        assert!(Arc::ptr_eq(&cell.style, &style));
        let expected = Cell {
            style_id: 7,
            style: Arc::clone(&style),
            ..Cell::default()
        };
        assert_eq!(cell, expected);
    }
}
