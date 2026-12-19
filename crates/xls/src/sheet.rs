//! A worksheet substream: its cells and the facts of the sheet.

use std::collections::HashMap;

use omnidoc_xlsx::{numfmt, Cell, Cells, Merge, Sheet, Value};

use crate::record::{self as rec, le16, le32, le64, Cursor, Record, RecordReader};
use crate::workbook::{BoundSheet, WbParser};
use crate::{Corrupt, Error};

/// The BIFF8 and BIFF5 sheet limits.
const MAX_ROWS: usize = 65536;
const MAX_COLS: usize = 256;

/// The XF of a cell with no format of its own: the default cell format.
const DEFAULT_XF: usize = 15;

/// The value of a cell record.
enum Raw {
    /// A BLANK: a format and no value.
    Blank,
    Number {
        num: f64,
        date: bool,
    },
    Str(String),
    Bool(bool),
    Error(String),
}

/// One cell record before the grid is built.
struct RawCell {
    row: usize,
    col: usize,
    xf: usize,
    value: Raw,
}

/// The text of a BOOLERR or FORMULA error byte.
fn error_text(b: u8) -> &'static str {
    match b {
        0x00 => "#NULL!",
        0x07 => "#DIV/0!",
        0x0F => "#VALUE!",
        0x17 => "#REF!",
        0x1D => "#NAME?",
        0x24 => "#NUM!",
        0x2B => "#GETTING_DATA",
        _ => "#N/A",
    }
}

/// An RK number ([MS-XLS] §2.5.217): a 30-bit integer or the high 30 bits
/// of an IEEE double, divided by 100 when bit 0 is set.
fn decode_rk(rk: u32) -> f64 {
    let f = if rk & 0x02 != 0 {
        f64::from(rk.cast_signed() >> 2)
    } else {
        f64::from_bits(u64::from(rk & 0xFFFF_FFFC) << 32)
    };
    if rk & 0x01 != 0 {
        f / 100.0
    } else {
        f
    }
}

/// The cells and the sheet facts of one sheet substream.
struct SheetParser<'w, 'a> {
    w: &'w WbParser<'a>,
    sheet: &'w mut Sheet,
    cells: Vec<RawCell>,
    row_xfs: HashMap<usize, usize>,
    col_xfs: HashMap<usize, usize>,
    frozen: bool,
    pane_x: u16,
    pane_y: u16,
    /// The index in `cells` of a FORMULA that waits for its STRING.
    pend_str: Option<usize>,
    /// The DEFCOLWIDTH base width in characters, or 0.
    def_width: u16,
}

impl WbParser<'_> {
    pub(crate) fn parse_sheet(&self, bs: &BoundSheet, sheet: &mut Sheet) -> Result<(), Error> {
        let offset = bs.offset as usize;
        if offset >= self.stream.len() {
            return Err(Corrupt::SheetOffset {
                offset: bs.offset,
                len: self.stream.len(),
            }
            .into());
        }
        let mut rr = RecordReader::new(self.stream, offset);
        if !rr.next_record()?.is_some_and(|r| r.id == rec::BOF) {
            return Err(Corrupt::SheetNoBof(bs.offset).into());
        }
        let mut p = SheetParser {
            w: self,
            sheet,
            cells: Vec::new(),
            row_xfs: HashMap::new(),
            col_xfs: HashMap::new(),
            frozen: false,
            pane_x: 0,
            pane_y: 0,
            pend_str: None,
            def_width: 0,
        };
        // The embedded substreams (charts in a worksheet) to skip.
        let mut depth = 0;
        // A sheet with no EOF keeps what was read.
        while let Some(r) = rr.next_record()? {
            match r.id {
                rec::BOF => depth += 1,
                rec::EOF if depth == 0 => break,
                rec::EOF => depth -= 1,
                _ if depth > 0 => {}
                _ => p.record(&r),
            }
        }
        p.finish()
    }
}

impl SheetParser<'_, '_> {
    fn add(&mut self, c: RawCell) {
        if c.row < MAX_ROWS && c.col < MAX_COLS {
            self.cells.push(c);
        }
    }

    /// The cell of a numeric value: a date when the number format of the XF
    /// is a date or time code.
    fn number(&self, row: usize, col: usize, xf: usize, num: f64) -> RawCell {
        let st = &self.w.styles;
        RawCell {
            row,
            col,
            xf,
            value: Raw::Number {
                num,
                date: numfmt::is_date(st.structured_code(st.num_fmt_of(xf))),
            },
        }
    }

    fn record(&mut self, r: &Record<'_>) {
        if rec::CELLS.contains(&r.id) {
            // A STRING has no cell address: it belongs to the string
            // formula before it, up to the next cell.
            self.pend_str = None;
        }
        let d: &[u8] = &r.data;
        let u = |at: usize| usize::from(le16(d, at));
        match r.id {
            rec::NUMBER if d.len() >= 14 => {
                let c = self.number(u(0), u(2), u(4), f64::from_bits(le64(d, 6)));
                self.add(c);
            }
            rec::RK if d.len() >= 10 => {
                let c = self.number(u(0), u(2), u(4), decode_rk(le32(d, 6)));
                self.add(c);
            }
            rec::MUL_RK if d.len() >= 6 => {
                let (row, col) = (u(0), u(2));
                let mut off = 4;
                let mut i = 0;
                while off + 6 <= d.len() - 2 {
                    let c = self.number(row, col + i, u(off), decode_rk(le32(d, off + 2)));
                    self.add(c);
                    i += 1;
                    off += 6;
                }
            }
            rec::BLANK if d.len() >= 6 => self.add(RawCell {
                row: u(0),
                col: u(2),
                xf: u(4),
                value: Raw::Blank,
            }),
            rec::MUL_BLANK if d.len() >= 6 => {
                let (row, col) = (u(0), u(2));
                let mut off = 4;
                let mut i = 0;
                while off + 2 <= d.len() - 2 {
                    self.add(RawCell {
                        row,
                        col: col + i,
                        xf: u(off),
                        value: Raw::Blank,
                    });
                    i += 1;
                    off += 2;
                }
            }
            rec::LABEL_SST if d.len() >= 10 => {
                let s = self
                    .w
                    .sst
                    .get(le32(d, 6) as usize)
                    .cloned()
                    .unwrap_or_default();
                self.add(RawCell {
                    row: u(0),
                    col: u(2),
                    xf: u(4),
                    value: Raw::Str(s),
                });
            }
            rec::LABEL | rec::RSTRING if d.len() >= 6 => {
                let mut c = Cursor::new(r);
                let (row, col, xf) = (c.u16(), c.u16(), c.u16());
                let s = self.w.cell_string(&mut c);
                self.add(RawCell {
                    row: usize::from(row),
                    col: usize::from(col),
                    xf: usize::from(xf),
                    value: Raw::Str(s),
                });
            }
            rec::BOOL_ERR if d.len() >= 8 => {
                let value = if d[7] != 0 {
                    Raw::Error(error_text(d[6]).into())
                } else {
                    Raw::Bool(d[6] != 0)
                };
                self.add(RawCell {
                    row: u(0),
                    col: u(2),
                    xf: u(4),
                    value,
                });
            }
            rec::FORMULA => self.formula(d),
            rec::STRING => {
                if let Some(i) = self.pend_str.take() {
                    let s = self.w.cell_string(&mut Cursor::new(r));
                    self.cells[i].value = Raw::Str(s);
                }
            }
            rec::ROW => self.row(d),
            rec::COL_INFO => self.col_info(d),
            rec::MERGED_CELLS => self.merges(d),
            rec::DEF_ROW_HEIGHT if d.len() >= 4 => {
                self.sheet.default_row_height = f64::from(le16(d, 2)) / 20.0;
            }
            rec::DEF_COL_WIDTH if d.len() >= 2 => self.def_width = le16(d, 0),
            rec::STD_WIDTH if d.len() >= 2 => {
                self.sheet.default_col_width = f64::from(le16(d, 0)) / 256.0;
            }
            rec::WINDOW2 if d.len() >= 2 => {
                let g = le16(d, 0);
                self.sheet.hide_grid_lines = g & 0x0002 == 0;
                self.frozen = g & 0x0008 != 0;
            }
            rec::PANE if d.len() >= 4 => (self.pane_x, self.pane_y) = (le16(d, 0), le16(d, 2)),
            // FrtHeader (12 bytes), cb, then the tab colour index in the
            // low 7 bits.
            rec::SHEET_EXT if d.len() >= 20 => {
                let icv = (le32(d, 16) & 0x7F) as u16;
                let c = self.w.styles.color(icv);
                if !c.rgb.is_empty() && icv != 0x7F {
                    self.sheet.tab_color_rgb = c.rgb;
                }
            }
            _ => {}
        }
    }

    /// The cached value of a FORMULA record. A string result comes in the
    /// STRING record that follows.
    fn formula(&mut self, d: &[u8]) {
        if d.len() < 14 {
            return;
        }
        let (row, col, xf) = (
            usize::from(le16(d, 0)),
            usize::from(le16(d, 2)),
            usize::from(le16(d, 4)),
        );
        let v = &d[6..14];
        if le16(v, 6) != 0xFFFF {
            let c = self.number(row, col, xf, f64::from_bits(le64(v, 0)));
            self.add(c);
            return;
        }
        let value = match v[0] {
            // A string, in the next STRING record.
            0x00 => {
                self.add(RawCell {
                    row,
                    col,
                    xf,
                    value: Raw::Str(String::new()),
                });
                if self
                    .cells
                    .last()
                    .is_some_and(|c| c.row == row && c.col == col)
                {
                    self.pend_str = Some(self.cells.len() - 1);
                }
                return;
            }
            0x01 => Raw::Bool(v[2] != 0),
            0x02 => Raw::Error(error_text(v[2]).into()),
            // An empty string.
            0x03 => Raw::Str(String::new()),
            _ => return,
        };
        self.add(RawCell {
            row,
            col,
            xf,
            value,
        });
    }

    /// A ROW record: the height, the hidden flag and the row format.
    fn row(&mut self, d: &[u8]) {
        if d.len() < 16 {
            return;
        }
        let r = usize::from(le16(d, 0));
        let ht = le16(d, 6) & 0x7FFF;
        let flags = le16(d, 12);
        self.sheet.row_heights.insert(r, f64::from(ht) / 20.0);
        if flags & 0x20 != 0 {
            self.sheet.hidden_rows.insert(r);
        }
        if flags & 0x80 != 0 {
            let xf = usize::from(le16(d, 14) & 0x0FFF);
            self.row_xfs.insert(r, xf);
            self.sheet.row_styles.insert(r, self.w.styles.style_for(xf));
        }
    }

    /// A COLINFO record: the width, format and hidden flag of a range of
    /// columns.
    fn col_info(&mut self, d: &[u8]) {
        if d.len() < 10 {
            return;
        }
        let first = usize::from(le16(d, 0));
        let last = usize::from(le16(d, 2)).min(MAX_COLS - 1);
        let width = f64::from(le16(d, 4)) / 256.0;
        let xf = usize::from(le16(d, 6));
        let hidden = le16(d, 8) & 0x01 != 0;
        for c in first..=last {
            self.sheet.col_widths.insert(c, width);
            if hidden {
                self.sheet.hidden_cols.insert(c);
            }
            // Only a column with a format other than the default styles its
            // empty cells.
            if xf != DEFAULT_XF && xf != 0 {
                self.col_xfs.insert(c, xf);
            }
        }
    }

    /// A MERGEDCELLS record.
    fn merges(&mut self, d: &[u8]) {
        if d.len() < 2 {
            return;
        }
        let n = usize::from(le16(d, 0));
        for at in (2..).step_by(8).take(n).take_while(|at| at + 8 <= d.len()) {
            let (r1, r2) = (usize::from(le16(d, at)), usize::from(le16(d, at + 2)));
            let (c1, c2) = (usize::from(le16(d, at + 4)), usize::from(le16(d, at + 6)));
            if r2 < r1 || c2 < c1 || c2 >= MAX_COLS || (r1 == r2 && c1 == c2) {
                continue;
            }
            self.sheet.merges.push(Merge {
                row: r1,
                col: c1,
                row_span: r2 - r1 + 1,
                col_span: c2 - c1 + 1,
            });
        }
    }

    /// Builds the sparse grid from the cell records. The used range has no
    /// cap: a cell far from the others is one cell.
    fn finish(self) -> Result<(), Error> {
        let st = &self.w.styles;
        let s = self.sheet;
        if self.frozen {
            s.frozen_cols = i64::from(self.pane_x);
            s.frozen_rows = i64::from(self.pane_y);
        }
        if s.default_col_width == 0.0 {
            let base = if self.def_width == 0 {
                8
            } else {
                self.def_width
            };
            s.default_col_width =
                omnidoc_xlsx::default_col_width_for(i64::from(base), &st.default_font());
        }
        let Some(max_row) = self.cells.iter().map(|c| c.row).max() else {
            return Ok(());
        };
        let max_col = self.cells.iter().map(|c| c.col).max().unwrap_or(0);
        // A cell with no record has the style of its row, else of its
        // column, else the default xf.
        let blank = |xf: usize| {
            let xf = if xf < st.resolved.len() { xf } else { 0 };
            Cell::styled(xf as i64, st.style_for(xf))
        };
        let mut grid = Cells::new(max_row + 1, max_col + 1, blank(DEFAULT_XF));
        for (&j, &xf) in self.col_xfs.iter().filter(|(j, _)| **j <= max_col) {
            grid.set_col_blank(j, blank(xf));
        }
        for (&i, &xf) in self.row_xfs.iter().filter(|(i, _)| **i <= max_row) {
            grid.set_row_blank(i, blank(xf));
        }
        for c in self.cells {
            let (value, text) = self.w.value(c.xf, c.value);
            let cell = Cell {
                text,
                value,
                ..Cell::styled(c.xf as i64, st.style_for(c.xf))
            };
            grid.insert(c.row, c.col, cell);
        }
        s.cells = grid;
        Ok(())
    }
}

impl WbParser<'_> {
    /// The typed value and the display text of a cell, as pkg/xlsx derives
    /// them from the same facts.
    fn value(&self, xf: usize, raw: Raw) -> (Value, String) {
        match raw {
            Raw::Blank => (Value::Empty, String::new()),
            Raw::Str(s) => (Value::String(s.clone()), s),
            Raw::Bool(true) => (Value::Bool(true), "TRUE".into()),
            Raw::Bool(false) => (Value::Bool(false), "FALSE".into()),
            Raw::Error(s) => (Value::Error(s.clone()), s),
            Raw::Number { num, date } => {
                let text = numfmt::format(num, self.styles.display_code(xf), self.date1904);
                let value = if date {
                    numfmt::date_value(num, self.date1904)
                } else {
                    Value::Number(num)
                };
                (value, text)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(id: u16, data: &[u8]) -> Vec<u8> {
        let mut out = id.to_le_bytes().to_vec();
        out.extend_from_slice(&u16::try_from(data.len()).unwrap().to_le_bytes());
        out.extend_from_slice(data);
        out
    }

    /// A BIFF8 stream with one sheet whose substream holds `cells`.
    fn workbook(cells: &[Vec<u8>]) -> Vec<u8> {
        let bof = record(rec::BOF, &[0x00, 0x06, 0x05, 0x00, 0, 0, 0, 0]);
        let bound = |offset: u32| {
            let mut d = offset.to_le_bytes().to_vec();
            d.extend_from_slice(&[0, 0, 1, 0, b'S']);
            record(rec::BOUND_SHEET, &d)
        };
        let eof = record(rec::EOF, &[]);
        let globals = bof.len() + bound(0).len() + eof.len();
        let mut out = [bof.clone(), bound(globals as u32), eof.clone(), bof].concat();
        for c in cells {
            out.extend_from_slice(c);
        }
        out.extend_from_slice(&eof);
        out
    }

    /// A FORMULA at A1 whose cached result is a string.
    fn string_formula() -> Vec<u8> {
        let mut d = vec![0; 6];
        d.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0xFF, 0xFF]);
        d.extend_from_slice(&[0; 8]);
        record(rec::FORMULA, &d)
    }

    fn string_record(s: &str) -> Vec<u8> {
        let mut d = u16::try_from(s.len()).unwrap().to_le_bytes().to_vec();
        d.push(0);
        d.extend_from_slice(s.as_bytes());
        record(rec::STRING, &d)
    }

    fn a1(cells: &[Vec<u8>]) -> String {
        let wb = crate::workbook::parse_workbook(&workbook(cells)).unwrap();
        wb.sheets[0].cells.get(0, 0).unwrap().text.clone()
    }

    #[test]
    fn formula_string_follows() {
        assert_eq!(a1(&[string_formula(), string_record("hi")]), "hi");
    }

    // [MS-XLS] String record: it holds the string result of the formula
    // before it, and has no cell address. A record that is not a cell (here
    // a DBCELL and an unknown record) does not end the wait for it.
    #[test]
    fn formula_string_after_other_records() {
        let other = [
            string_formula(),
            record(0x00D7, &[0; 4]),
            record(0x1234, &[1, 2]),
            string_record("hi"),
        ];
        assert_eq!(a1(&other), "hi");
    }

    // A STRING after another cell does not belong to the formula.
    #[test]
    fn formula_string_after_a_cell() {
        let blank = record(rec::BLANK, &[1, 0, 0, 0, 0, 0]);
        let wb = crate::workbook::parse_workbook(&workbook(&[
            string_formula(),
            blank,
            string_record("hi"),
        ]))
        .unwrap();
        let cells = &wb.sheets[0].cells;
        assert_eq!(cells.get(0, 0).unwrap().text, "");
        assert_eq!(cells.get(1, 0).unwrap().text, "");
    }

    /// A BLANK record at (`row`, `col`).
    fn blank_at(row: u16, col: u16) -> Vec<u8> {
        let [r0, r1] = row.to_le_bytes();
        let [c0, c1] = col.to_le_bytes();
        record(rec::BLANK, &[r0, r1, c0, c1, 0, 0])
    }

    // The reader keeps the cells of the file and one blank cell for the
    // rest, not a cell for each place of the used range. A file of 11 KB
    // (the fuzz target xls_reader) had a range of 6.2 million cells.
    #[test]
    fn a_sparse_sheet_keeps_its_cells_and_one_blank() {
        let wb = crate::workbook::parse_workbook(&workbook(&[blank_at(0, 0), blank_at(2999, 199)]))
            .unwrap();
        let cells = &wb.sheets[0].cells;
        assert_eq!((cells.rows(), cells.cols()), (3000, 200));
        assert!(
            cells.stored_len() <= 2,
            "{} cells stored",
            cells.stored_len()
        );
        // Not a count of the `Arc<Style>` of the blank cell: the zero style
        // is a process-wide static that the tests in parallel clone too.
        let (a, b) = (cells.get(1, 1), cells.get(2, 5));
        assert!(
            matches!((a, b), (Some(a), Some(b)) if std::ptr::eq(a, b)),
            "the blank places are not one cell"
        );
    }

    // The reader has no cap on the used range: a cell at the last place
    // of a BIFF8 sheet is one cell. The caller caps the range that it lays
    // out (`OpenOptions::sheet_cell_budget` of omnidoc).
    #[test]
    fn a_cell_at_the_last_place_of_a_sheet_is_one_cell() {
        let wb = crate::workbook::parse_workbook(&workbook(&[blank_at(65_535, 255)])).unwrap();
        let cells = &wb.sheets[0].cells;
        assert_eq!((cells.rows(), cells.cols()), (65_536, 256));
        assert_eq!(cells.stored_len(), 1);
    }
}
