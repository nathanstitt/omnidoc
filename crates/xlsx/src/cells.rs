//! The used range of a sheet, sparse.

use std::collections::BTreeMap;

use crate::Cell;

/// The cells of the used range of a sheet, row-major.
///
/// It keeps the cells that the file has. Each other cell of the range is
/// blank, with the style of its row (a custom row format), else of its
/// column, else the default; the blank cells of a row or a column are one
/// cell. So a sheet of a few cells far apart is a few cells, not one for
/// each place of its range: a file of 11 KB had a used range of 6 million
/// cells.
#[derive(Clone, Debug, Default)]
pub struct Cells {
    rows: usize,
    cols: usize,
    stored: BTreeMap<(usize, usize), Cell>,
    row_blanks: BTreeMap<usize, Cell>,
    col_blanks: BTreeMap<usize, Cell>,
    blank: Cell,
}

impl Cells {
    /// A range of `rows` × `cols` blank cells like `blank`.
    pub fn new(rows: usize, cols: usize, blank: Cell) -> Cells {
        Cells {
            rows,
            cols,
            blank,
            ..Cells::default()
        }
    }

    /// The cells of `rows`, each a row of the range. A row shorter than the
    /// longest is padded with default cells, so the range is a rectangle
    /// and a ragged input writes back (`Serialize`) at the full width; a
    /// ragged input is not an error.
    pub fn from_rows(rows: Vec<Vec<Cell>>) -> Cells {
        let cols = rows.iter().map(Vec::len).max().unwrap_or(0);
        let mut cells = Cells::new(rows.len(), cols, Cell::default());
        for (r, row) in rows.into_iter().enumerate() {
            for (c, cell) in row.into_iter().enumerate() {
                cells.stored.insert((r, c), cell);
            }
        }
        cells
    }

    pub fn rows(&self) -> usize {
        self.rows
    }

    pub fn cols(&self) -> usize {
        self.cols
    }

    /// The range has no cell.
    pub fn is_empty(&self) -> bool {
        self.rows == 0 || self.cols == 0
    }

    /// Puts a cell of the file in the range; the range grows to hold it.
    pub fn insert(&mut self, row: usize, col: usize, cell: Cell) {
        self.rows = self.rows.max(row + 1);
        self.cols = self.cols.max(col + 1);
        self.stored.insert((row, col), cell);
    }

    /// Sets the blank cell of a row: the cells of the row that the file
    /// does not have.
    pub fn set_row_blank(&mut self, row: usize, blank: Cell) {
        self.row_blanks.insert(row, blank);
    }

    /// Sets the blank cell of a column, below the blank cell of a row.
    pub fn set_col_blank(&mut self, col: usize, blank: Cell) {
        self.col_blanks.insert(col, blank);
    }

    /// The cell at (`row`, `col`); `None` outside the range.
    pub fn get(&self, row: usize, col: usize) -> Option<&Cell> {
        if row >= self.rows || col >= self.cols {
            return None;
        }
        Some(
            self.stored
                .get(&(row, col))
                .unwrap_or_else(|| self.blank_at(row, col)),
        )
    }

    /// The cell at (`row`, `col`) to change; `None` outside the range. A
    /// blank place becomes a cell of its own, a copy of its blank cell.
    pub fn get_mut(&mut self, row: usize, col: usize) -> Option<&mut Cell> {
        if row >= self.rows || col >= self.cols {
            return None;
        }
        if !self.stored.contains_key(&(row, col)) {
            let blank = self.blank_at(row, col).clone();
            self.stored.insert((row, col), blank);
        }
        self.stored.get_mut(&(row, col))
    }

    /// Makes the range at most `rows` × `cols`; the cells outside it go.
    pub fn truncate(&mut self, rows: usize, cols: usize) {
        self.rows = self.rows.min(rows);
        self.cols = self.cols.min(cols);
        let (rows, cols) = (self.rows, self.cols);
        self.stored.retain(|&(r, c), _| r < rows && c < cols);
        self.row_blanks.retain(|&r, _| r < rows);
        self.col_blanks.retain(|&c, _| c < cols);
    }

    /// The blank cell of each row that has one, by row.
    pub fn row_blanks(&self) -> impl Iterator<Item = (usize, &Cell)> + '_ {
        self.row_blanks.iter().map(|(&r, cell)| (r, cell))
    }

    /// The blank cell of each column that has one, by column.
    pub fn col_blanks(&self) -> impl Iterator<Item = (usize, &Cell)> + '_ {
        self.col_blanks.iter().map(|(&c, cell)| (c, cell))
    }

    /// The blank cell of the places that neither a row nor a column gives
    /// one.
    pub fn default_blank(&self) -> &Cell {
        &self.blank
    }

    /// Each cell that the range keeps, to change: the cells of the file,
    /// then the blank cell of each row and column, then the default blank
    /// cell. A change of a blank cell changes each place of the model that
    /// takes it. `File::apply_workbook` writes the blank cell of a column as
    /// the style of the column; it does not write the blank cell of a row
    /// (the row style is `Sheet::row_styles`) or the default blank cell, and
    /// logs a WARN line when one of them has a style that the file would
    /// not give.
    pub fn cells_mut(&mut self) -> impl Iterator<Item = &mut Cell> + '_ {
        self.stored
            .values_mut()
            .chain(self.row_blanks.values_mut())
            .chain(self.col_blanks.values_mut())
            .chain(std::iter::once(&mut self.blank))
    }

    fn blank_at(&self, row: usize, col: usize) -> &Cell {
        self.row_blanks
            .get(&row)
            .or_else(|| self.col_blanks.get(&col))
            .unwrap_or(&self.blank)
    }

    /// The cells of a row, one for each column; none outside the range.
    pub fn row(&self, row: usize) -> impl Iterator<Item = &Cell> + '_ {
        let cols = if row < self.rows { self.cols } else { 0 };
        let mut stored = self.stored.range((row, 0)..(row, cols)).peekable();
        (0..cols).map(move |col| match stored.next_if(|((_, c), _)| *c == col) {
            Some((_, cell)) => cell,
            None => self.blank_at(row, col),
        })
    }

    /// The rows of the range, each with one cell for each column.
    pub fn iter_rows(&self) -> impl Iterator<Item = impl Iterator<Item = &Cell> + '_> + '_ {
        (0..self.rows).map(move |r| self.row(r))
    }

    /// The cells that the file has, with their (row, column), row-major.
    pub fn stored(&self) -> impl Iterator<Item = (usize, usize, &Cell)> + '_ {
        self.stored.iter().map(|(&(r, c), cell)| (r, c, cell))
    }

    /// The count of the cells that the file has.
    pub fn stored_len(&self) -> usize {
        self.stored.len()
    }
}

/// Two ranges are equal if they have the same cells, whether the file has
/// a cell or it is blank. A range over [`MAX_GRID_CELLS`](crate::MAX_GRID_CELLS)
/// places is not walked place by place (a cell at XFD1048576 is 2^34
/// places): its cells are compared as the file has them, so there equal
/// means the same stored cells and the same blank cells.
impl PartialEq for Cells {
    fn eq(&self, other: &Cells) -> bool {
        if self.rows != other.rows || self.cols != other.cols {
            return false;
        }
        if self.rows.saturating_mul(self.cols) > crate::MAX_GRID_CELLS {
            return self.stored == other.stored
                && self.row_blanks == other.row_blanks
                && self.col_blanks == other.col_blanks
                && self.blank == other.blank;
        }
        self.iter_rows()
            .zip(other.iter_rows())
            .all(|(a, b)| a.eq(b))
    }
}

/// The JSON form is the dense grid: an array of rows of cells, one cell for
/// each place of the range. A large sparse range writes a large form (a
/// cell at XFD1048576 gives 2^34 cells), so a range over
/// [`MAX_GRID_CELLS`](crate::MAX_GRID_CELLS) places is an error and not a
/// form of that size.
#[cfg(feature = "serde")]
impl serde::Serialize for Cells {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        if self.rows.saturating_mul(self.cols) > crate::MAX_GRID_CELLS {
            return Err(serde::ser::Error::custom(format_args!(
                "a used range of {}x{} cells is too large for the dense JSON form",
                self.rows, self.cols
            )));
        }
        struct Row<'a>(&'a Cells, usize);
        impl serde::Serialize for Row<'_> {
            fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                s.collect_seq(self.0.row(self.1))
            }
        }
        s.collect_seq((0..self.rows).map(|r| Row(self, r)))
    }
}

#[cfg(feature = "serde")]
impl<'de> serde::Deserialize<'de> for Cells {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Cells, D::Error> {
        Vec::<Vec<Cell>>::deserialize(d).map(Cells::from_rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Value;

    fn text(t: &str) -> Cell {
        Cell {
            text: t.into(),
            value: Value::String(t.into()),
            ..Cell::default()
        }
    }

    fn styled(id: i64) -> Cell {
        Cell {
            style_id: id,
            ..Cell::default()
        }
    }

    // A blank cell has the style of its row, else of its column, else the
    // default; a stored cell has its own.
    #[test]
    fn a_blank_cell_takes_the_style_of_its_row_then_its_column() {
        let mut cells = Cells::new(3, 3, styled(1));
        cells.set_row_blank(1, styled(2));
        cells.set_col_blank(2, styled(3));
        cells.insert(1, 1, text("x"));
        let ids: Vec<Vec<i64>> = cells
            .iter_rows()
            .map(|row| row.map(|c| c.style_id).collect())
            .collect();
        assert_eq!(ids, [[1, 1, 3], [2, 0, 2], [1, 1, 3]]);
        assert_eq!(cells.get(1, 1).map(|c| c.text.as_str()), Some("x"));
        assert!(cells.get(3, 0).is_none() && cells.get(0, 3).is_none());
        assert_eq!(cells.row(3).count(), 0);
    }

    #[test]
    fn insert_grows_the_range() {
        let mut cells = Cells::default();
        assert!(cells.is_empty());
        cells.insert(4, 2, text("x"));
        assert_eq!((cells.rows(), cells.cols(), cells.stored_len()), (5, 3, 1));
    }

    // The same cells are equal, stored or blank.
    #[test]
    fn equal_whether_stored_or_blank() {
        let sparse = Cells::new(2, 2, Cell::default());
        let dense = Cells::from_rows(vec![vec![Cell::default(); 2]; 2]);
        assert_eq!(sparse, dense);
        assert_ne!(sparse, Cells::from_rows(vec![vec![Cell::default(); 2]; 3]));
    }

    // A range over the cap is compared as the file has it: a cell at the
    // last place is not 2^34 places to walk.
    #[test]
    fn a_far_cell_is_compared_without_a_walk_of_the_range() {
        let far = |t: &str| {
            let mut cells = Cells::new(0, 0, Cell::default());
            cells.insert(1_048_575, 16_383, text(t));
            cells
        };
        assert_eq!(far("a"), far("a"));
        assert_ne!(far("a"), far("b"));
    }

    #[cfg(feature = "serde")]
    #[test]
    fn a_range_over_the_cap_has_no_dense_form() {
        let mut cells = Cells::new(0, 0, Cell::default());
        cells.insert(1_048_575, 16_383, text("a"));
        let err = serde_json::to_string(&cells).unwrap_err();
        assert!(err.to_string().contains("too large"), "{err}");
        let small = Cells::from_rows(vec![vec![text("a")]]);
        assert!(serde_json::to_string(&small).is_ok());
    }
}
