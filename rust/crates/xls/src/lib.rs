//! Legacy Excel workbooks (.xls): the BIFF8 format of Excel 97–2003, and
//! the BIFF5/BIFF7 format of Excel 5.0 and Excel 95, in a Compound File
//! Binary (OLE2) container. Port of Go `pkg/xls`.
//!
//! [`open_bytes`] returns the model of `omnidoc-xlsx`, so one code path
//! reads .xls and .xlsx files: the sheet names and visibility, the dense
//! grid with the display text and typed value of each cell, merged ranges,
//! row heights, column widths, hidden rows and columns, frozen panes, grid
//! lines, tab colours, the date system, and the resolved style of each
//! cell.
//!
//! The text of a cell is its cached value through its number format, with
//! the formatter of `omnidoc-xlsx`. A formula cell has its cached value;
//! [`Cell::formula`](omnidoc_xlsx::Cell::formula) stays "" because the
//! reader does not decode formula tokens. Defined names, hyperlinks, notes,
//! conditional formats, autofilters, charts, pictures and VBA are not read.

mod charmap;
mod codepage;
mod record;
mod sheet;
mod styles;
mod workbook;

pub use codepage::decode_code_page;
pub use omnidoc_xlsx::Workbook;

/// The cap on the cells (rows × columns of the used range) of the grid of
/// one sheet. A full BIFF8 sheet is 65536 × 256 cells; a larger used range
/// gives [`Error::TooLarge`], so a small hostile file cannot make the
/// reader allocate gigabytes.
pub const MAX_GRID_CELLS: usize = 1 << 23;

/// The cap on the size of a file that [`open`] reads.
pub const MAX_FILE_SIZE: u64 = 256 << 20;

/// The errors of the reader. The text is the Go error text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// Not a compound file, or a compound file with no Workbook or Book
    /// stream (a .doc, a .ppt, an encrypted .xlsx). The text is the detail,
    /// or "".
    NotXls(String),
    /// A workbook with a password to open (a FILEPASS record). The reader
    /// does not decrypt.
    Encrypted,
    /// BIFF2, BIFF3, BIFF4 (Excel 2.x–4.0) or an unknown BOF version.
    UnsupportedVersion(String),
    /// A broken container or record stream: a truncated record, a sheet
    /// offset outside the stream, a broken compound file.
    Corrupt(String),
    /// A sheet whose used range is more than [`MAX_GRID_CELLS`], or a file
    /// larger than [`MAX_FILE_SIZE`].
    TooLarge(String),
    /// The file could not be read.
    Io(String),
    /// An error in the substream of one sheet.
    Sheet { name: String, source: Box<Error> },
}

impl Error {
    /// The error past the [`Error::Sheet`] wrappers: the kind that a caller
    /// matches on.
    pub fn root(&self) -> &Error {
        match self {
            Error::Sheet { source, .. } => source.root(),
            e => e,
        }
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let detail = |f: &mut std::fmt::Formatter<'_>, what: &str, d: &str| {
            if d.is_empty() {
                f.write_str(what)
            } else {
                write!(f, "{what}: {d}")
            }
        };
        match self {
            Error::NotXls(d) => detail(f, "xls: not an xls workbook", d),
            Error::Encrypted => f.write_str("xls: workbook is encrypted"),
            Error::UnsupportedVersion(d) => detail(f, "xls: unsupported BIFF version", d),
            Error::Corrupt(d) => detail(f, "xls: corrupt workbook", d),
            Error::TooLarge(d) => detail(f, "xls: sheet too large", d),
            Error::Io(d) => write!(f, "xls: {d}"),
            Error::Sheet { name, source } => {
                write!(f, "sheet {}: {source}", omnidoc_gostd::quote(name))
            }
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Sheet { source, .. } => Some(source.as_ref()),
            _ => None,
        }
    }
}

/// Reads and parses the .xls file at `path`.
pub fn open(path: impl AsRef<std::path::Path>) -> Result<Workbook, Error> {
    let path = path.as_ref();
    let size = std::fs::metadata(path)
        .map_err(|e| Error::Io(e.to_string()))?
        .len();
    if size > MAX_FILE_SIZE {
        return Err(Error::TooLarge(format!(
            "{} is {size} bytes (cap {MAX_FILE_SIZE})",
            path.display()
        )));
    }
    let data = std::fs::read(path).map_err(|e| Error::Io(e.to_string()))?;
    open_bytes(&data)
}

/// Parses a BIFF8 (or BIFF5/BIFF7) workbook into the model of
/// `omnidoc-xlsx`. It keeps no reference to `data`.
pub fn open_bytes(data: &[u8]) -> Result<Workbook, Error> {
    let stream = workbook_stream(data)?;
    workbook::parse_workbook(&stream)
}

/// True when `data` is a compound file that holds a Workbook or Book
/// stream. It reads only the container.
pub fn is_xls(data: &[u8]) -> bool {
    omnidoc_cfb::is_cfb(data)
        && omnidoc_cfb::File::open(data)
            .is_ok_and(|f| f.has_stream(&["Workbook"]) || f.has_stream(&["Book"]))
}

/// The BIFF record stream of the container: "Workbook" (BIFF8, and BIFF7
/// from some writers) or "Book" (BIFF5).
fn workbook_stream(data: &[u8]) -> Result<Vec<u8>, Error> {
    if !omnidoc_cfb::is_cfb(data) {
        return Err(Error::NotXls(String::new()));
    }
    let f = omnidoc_cfb::File::open(data).map_err(|e| match e {
        omnidoc_cfb::Error::NotCfb => Error::NotXls(String::new()),
        e => Error::Corrupt(e.to_string()),
    })?;
    for name in ["Workbook", "Book"] {
        if f.has_stream(&[name]) {
            return f
                .read_stream(&[name])
                .map_err(|e| Error::Corrupt(e.to_string()));
        }
    }
    if f.has_stream(&["EncryptedPackage"]) {
        return Err(Error::NotXls(
            "compound file holds an encrypted OOXML package".into(),
        ));
    }
    Err(Error::NotXls(
        "compound file has no Workbook or Book stream".into(),
    ))
}
