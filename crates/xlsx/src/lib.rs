//! SpreadsheetML (`.xlsx`) workbooks. Port of Go `pkg/xlsx`.
//!
//! The reader ([`Workbook::open_bytes`]) gives each sheet's cached cell
//! values, the last values that Excel computed and stored in the file, as
//! display text and typed values, with the presentation facts that a
//! document conversion needs: fonts, fills, alignment, borders, merged
//! ranges, conditional formats, comments, hyperlinks and the auto filter.
//! Formulas are not evaluated.
//!
//! A text field that Go keeps as `""` when it is absent is a `String` here
//! too (empty means absent); a Go pointer that can be nil is an `Option`.

pub mod coords;
pub use omnidoc_xml::dom;
pub mod numfmt;

pub use edit::{
    AlignmentPatch, BorderPatch, CellData, EdgePatch, File, FillPatch, FontPatch, PivotLocation,
    PivotTable, PivotValueField, SheetEdit, StylePatch,
};

mod autofilter;
mod cf;
mod colwidth;
mod comments;
mod edit;
mod formula;
mod hyperlinks;
mod package;
mod parse;
use omnidoc_xml::unmarshal;
mod value;

/// Functions that the differential tests call. Not a public API.
#[doc(hidden)]
pub mod differential {
    pub use crate::formula::shift_formula;
    pub use crate::parse::parse_ref;
}

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

pub use autofilter::{
    AutoFilter, ColorFilter, CustomFilter, CustomFilters, DateGroupItem, DynamicFilter,
    FilterColumn, IconFilter, Top10Filter,
};
pub use cf::{CfRule, ConditionalFormatting};
pub use colwidth::default_col_width_for;
pub use comments::Comment;
pub use coords::{cell_ref, column_name, parse_cell_ref, parse_range, Range};
pub use hyperlinks::Hyperlink;
pub use omnidoc_gostd::time::Time as DateTime;
pub use value::{serial_1900, serial_from_1900};

/// The errors of the reader.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// The input is not a SpreadsheetML package (Go `ErrNotXLSX`). The text
    /// is the reason after "not an xlsx file: ".
    NotXlsx(String),
    /// The file could not be read (Go `os.ReadFile`).
    Io(String),
    /// A sheet name that no sheet has (Go `ErrSheetNotFound`). The text is
    /// the detail after "xlsx: sheet not found: ", or empty.
    SheetNotFound(String),
    /// An edit would leave no visible sheet (Go `ErrLastVisibleSheet`).
    LastVisibleSheet,
    /// A row or column out of range (Go `ErrBadRef`). The text is the
    /// detail after "xlsx: bad cell reference: ".
    BadRef(String),
    /// Another error of the editor, with the Go text.
    Other(String),
}

impl Error {
    pub(crate) fn sheet_not_found(name: &str) -> Error {
        Error::SheetNotFound(omnidoc_gostd::quote(name))
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::NotXlsx(why) => write!(f, "not an xlsx file: {why}"),
            Error::Io(why) | Error::Other(why) => f.write_str(why),
            Error::SheetNotFound(d) if d.is_empty() => f.write_str("xlsx: sheet not found"),
            Error::SheetNotFound(d) => write!(f, "xlsx: sheet not found: {d}"),
            Error::LastVisibleSheet => {
                f.write_str("xlsx: a workbook must keep at least one visible sheet")
            }
            Error::BadRef(d) => write!(f, "xlsx: bad cell reference: {d}"),
        }
    }
}

impl std::error::Error for Error {}

/// A parsed workbook: its sheets in workbook order and the workbook facts.
#[derive(Clone, Debug, Default, PartialEq)]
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
pub struct DefinedName {
    pub name: String,
    /// The definition text (`Sheet1!$A$1:$B$4`).
    pub refers_to: String,
    /// The zero-based index of the sheet that the name is local to, or
    /// `None` for a workbook name.
    pub local_sheet: Option<i64>,
    pub hidden: bool,
}

/// The view state of a sheet.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Visibility {
    #[default]
    Visible,
    /// Hidden by the user.
    Hidden,
    /// Hidden past the user interface (`state="veryHidden"`).
    VeryHidden,
}

/// One worksheet: its used range as a dense grid.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sheet {
    pub name: String,
    pub visibility: Visibility,
    /// The used range, row-major, each row of the same length.
    pub cells: Vec<Vec<Cell>>,
    /// The merged ranges in file order.
    pub merges: Vec<Merge>,
    /// The tab colour as `RRGGBB`, or "".
    pub tab_color_rgb: String,
    pub frozen_rows: i64,
    pub frozen_cols: i64,
    /// The first sheet view hides the grid lines.
    pub hide_grid_lines: bool,
    /// The explicit height in points of a row (zero-based index).
    pub row_heights: BTreeMap<usize, f64>,
    /// The style of a row with a custom format (zero-based index).
    pub row_styles: BTreeMap<usize, Arc<Style>>,
    /// The explicit width of a column in character units (zero-based).
    pub col_widths: BTreeMap<usize, f64>,
    /// The hidden rows (zero-based).
    pub hidden_rows: BTreeSet<usize>,
    /// The hidden columns (zero-based).
    pub hidden_cols: BTreeSet<usize>,
    /// `sheetFormatPr defaultRowHeight` in points, or 0.
    pub default_row_height: f64,
    /// The default column width in character units. Never 0: when the
    /// sheet gives none, it comes from `baseColWidth` and the default font,
    /// as Excel calculates it.
    pub default_col_width: f64,
    pub cond_fmts: Vec<ConditionalFormatting>,
    pub comments: Vec<Comment>,
    pub auto_filter: Option<AutoFilter>,
    pub hyperlinks: Vec<Hyperlink>,
}

/// One cell: the display text, the typed value, the formula and the style.
#[derive(Clone, Debug, PartialEq)]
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

/// A typed cached value.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Value {
    /// No value (a cell with a style only, or a padding cell).
    #[default]
    Empty,
    String(String),
    Number(f64),
    Bool(bool),
    /// A number whose format is a date or a time: the serial as stored, and
    /// the time it converts to (UTC).
    Date {
        serial: f64,
        time: DateTime,
    },
    /// A cached error (`#DIV/0!`).
    Error(String),
}

/// A resolved cell format.
#[derive(Clone, Debug, Default, PartialEq)]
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
pub struct Font {
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    /// The `u` value (`single`, `double`, …) or "" for none.
    pub underline: String,
    /// The size in points (0: not set).
    pub size: f64,
    pub name: String,
    pub color: Color,
}

/// A fill: `pattern` is the pattern type (`solid`, `gray125`, …; "": none).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Fill {
    pub pattern: String,
    pub fg: Color,
    pub bg: Color,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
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
pub struct Edge {
    pub style: String,
    pub color: Color,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Protection {
    pub locked: bool,
    pub hidden: bool,
}

/// A colour as the file gives it: an explicit RGB, an index of the legacy
/// palette, or a theme colour with a tint.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Color {
    /// `RRGGBB` for an explicit colour, else "".
    pub rgb: String,
    pub indexed: Option<i64>,
    pub theme: Option<i64>,
    /// The tint of a theme colour (-1 to 1).
    pub tint: f64,
    pub auto: bool,
}

/// A merged range: the first cell (zero-based) and the size in cells.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Merge {
    pub row: usize,
    pub col: usize,
    pub row_span: usize,
    pub col_span: usize,
}

impl Workbook {
    /// Reads the workbook at `path`.
    pub fn open(path: impl AsRef<std::path::Path>) -> Result<Workbook, Error> {
        let data = std::fs::read(path).map_err(|e| Error::Io(e.to_string()))?;
        Workbook::open_bytes(&data)
    }

    /// Parses a workbook in memory.
    pub fn open_bytes(data: &[u8]) -> Result<Workbook, Error> {
        let archive = omnidoc_zip::Archive::new(data).map_err(|e| Error::NotXlsx(e.to_string()))?;
        let pkg = package::Package::new(archive);
        if !pkg.has("[Content_Types].xml") {
            return Err(Error::NotXlsx("missing [Content_Types].xml".into()));
        }
        parse::parse_workbook(&pkg)
    }
}
