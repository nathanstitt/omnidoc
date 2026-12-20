//! Legacy Excel workbooks (.xls): the BIFF8 format of Excel 97–2003, and
//! the BIFF5/BIFF7 format of Excel 5.0 and Excel 95, in a Compound File
//! Binary (OLE2) container.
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
pub use omnidoc_xlsx::Workbook;

/// The cap of the xlsx crate on the cells that a caller lays out (see
/// [`omnidoc_xlsx::MAX_GRID_CELLS`]). The reader does not use it: a full
/// BIFF8 sheet is 65536 × 256 cells, and the cells are sparse.
pub const MAX_GRID_CELLS: usize = omnidoc_xlsx::MAX_GRID_CELLS;

/// The cap on the size of a file that [`open`] reads.
pub const MAX_FILE_SIZE: u64 = 256 << 20;

/// The errors of the reader.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// The data is not a compound file.
    #[error("not an xls workbook")]
    NotCfb,
    /// The compound file holds an encrypted OOXML package (an encrypted
    /// .xlsx).
    #[error("not an xls workbook: compound file holds an encrypted OOXML package")]
    EncryptedPackage,
    /// The compound file has no Workbook or Book stream (a .doc, a .ppt).
    #[error("not an xls workbook: compound file has no Workbook or Book stream")]
    NoWorkbookStream,
    /// The compound file is broken.
    #[error("corrupt workbook")]
    Container(#[source] omnidoc_cfb::Error),
    /// A workbook with a password to open (a FILEPASS record). The reader
    /// does not decrypt.
    #[error("workbook is encrypted")]
    Encrypted,
    /// BIFF2, BIFF3 or BIFF4 (Excel 2.x–4.0). The number is the version.
    #[error("unsupported BIFF version {0}")]
    UnsupportedBiff(u8),
    /// A BOF record with a version that is not BIFF5 or BIFF8.
    #[error("unsupported BOF version {0:#06x}")]
    UnsupportedBof(u16),
    /// The record stream is broken.
    #[error("corrupt workbook")]
    Corrupt(#[source] Corrupt),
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
    /// The file is larger than [`MAX_FILE_SIZE`].
    #[error("{} is {size} bytes, more than the limit of {} bytes", path.display(), MAX_FILE_SIZE)]
    FileTooLarge { path: std::path::PathBuf, size: u64 },
    /// The file could not be read.
    #[error("{}", path.display())]
    Io {
        path: std::path::PathBuf,
        #[source]
        source: std::io::Error,
    },
    /// An error in the substream of one sheet.
    #[error("sheet {name:?}")]
    Sheet {
        name: String,
        #[source]
        source: Box<Error>,
    },
}

/// A broken record stream.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum Corrupt {
    /// The workbook stream is too short to hold a BOF record.
    #[error("workbook stream of {0} bytes is too short")]
    ShortStream(usize),
    /// The workbook stream does not start with a BOF record.
    #[error("workbook stream starts with record {0:#06x}, not BOF")]
    NoBof(u16),
    /// The globals substream has no EOF record.
    #[error("workbook globals have no EOF record")]
    NoGlobalsEof,
    /// A record is shorter than its fields. The text names the record.
    #[error("{0} record too short")]
    ShortRecord(&'static str),
    /// The offset of a sheet is not in the stream.
    #[error("sheet offset {offset} outside the {len}-byte stream")]
    SheetOffset { offset: u32, len: usize },
    /// The offset of a sheet does not point at a BOF record.
    #[error("sheet offset {0} does not point at a BOF record")]
    SheetNoBof(u32),
    /// A record runs past the end of the stream.
    #[error("record {id:#06x} at offset {offset} runs past the end of the stream")]
    Record { id: u16, offset: usize },
    /// A CONTINUE record runs past the end of the stream.
    #[error("CONTINUE at offset {0} runs past the end of the stream")]
    Continue(usize),
}

impl From<Corrupt> for Error {
    fn from(e: Corrupt) -> Error {
        Error::Corrupt(e)
    }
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

/// Reads and parses the .xls file at `path`.
pub fn open(path: impl AsRef<std::path::Path>) -> Result<Workbook, Error> {
    let path = path.as_ref();
    let io = |source| Error::Io {
        path: path.to_path_buf(),
        source,
    };
    let size = std::fs::metadata(path).map_err(io)?.len();
    if size > MAX_FILE_SIZE {
        return Err(Error::FileTooLarge {
            path: path.to_path_buf(),
            size,
        });
    }
    let data = std::fs::read(path).map_err(io)?;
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
        return Err(Error::NotCfb);
    }
    let f = omnidoc_cfb::File::open(data).map_err(|e| match e {
        omnidoc_cfb::Error::NotCfb => Error::NotCfb,
        e => Error::Container(e),
    })?;
    for name in ["Workbook", "Book"] {
        if f.has_stream(&[name]) {
            return f.read_stream(&[name]).map_err(Error::Container);
        }
    }
    if f.has_stream(&["EncryptedPackage"]) {
        return Err(Error::EncryptedPackage);
    }
    Err(Error::NoWorkbookStream)
}
