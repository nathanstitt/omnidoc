//! Tables, by the two strategies of pdfplumber and camelot:
//!
//! - lattice: a grid from the ruling lines. Close parallel rules snap
//!   together; a word goes to the cell that holds its centre; a missing
//!   inner rule joins two cells (a column or row span). It needs a grid of
//!   2×2 cells or more.
//! - stream: columns from whitespace gaps that recur on most lines, with no
//!   word across them. Each line is a row. Prose is not a table: it needs 2
//!   columns with text and 3 rows.

use omnidoc_content::FontStyle;

use super::words::{nearly, Line, Word};
use super::Rule;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Cell {
    /// The words joined by spaces.
    pub text: String,
    /// The words and the font style of each, for the bold and italic runs.
    pub words: Vec<(String, FontStyle)>,
    pub col_span: u32,
    pub row_span: u32,
    /// False for a cell that a spanning cell covers.
    pub occupied: bool,
}

impl Cell {
    fn new() -> Cell {
        Cell {
            text: String::new(),
            words: Vec::new(),
            col_span: 1,
            row_span: 1,
            occupied: true,
        }
    }

    /// Adds a word after the others, with a space. The spaces around the
    /// word are not kept: a word can end with the space glyph after it.
    fn push(&mut self, text: &str, style: FontStyle) {
        let text = text.trim();
        if text.is_empty() {
            return;
        }
        if !self.text.is_empty() {
            self.text.push(' ');
        }
        self.text.push_str(text);
        self.words.push((text.to_string(), style));
    }

    /// Adds the words of a cell that this cell spans over.
    fn absorb(&mut self, other: &Cell) {
        for (text, style) in &other.words {
            self.push(text, *style);
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Table {
    pub rows: Vec<Vec<Cell>>,
    pub cols: usize,
    /// The vertical extent, to take the lines of the table out of the flow.
    pub y_top: f64,
    pub y_bottom: f64,
}

/// Parallel rules nearer than this many points are one grid line.
const SNAP_TOL: f64 = 3.0;
const MIN_STREAM_COLS: usize = 2;
const MIN_STREAM_ROWS: usize = 3;

/// The most cells of a ruling grid. A larger grid is not a table: the
/// buckets of its cells would take memory in proportion to the product of
/// its row and column lines, which a small file can make very large.
pub(crate) const MAX_LATTICE_CELLS: usize = 100_000;

/// The table of a page: a lattice table if the rules make a grid, else a stream
/// table, else none.
pub(crate) fn detect(lines: &[Line], rules: &[Rule]) -> Option<Table> {
    if let Some(t) = detect_lattice(lines, rules) {
        tracing::warn!(
            "extract: table detected via lattice strategy ({}x{})",
            t.rows.len(),
            t.cols
        );
        return Some(t);
    }
    let t = detect_stream(lines)?;
    tracing::warn!(
        "extract: table detected via stream strategy ({}x{})",
        t.rows.len(),
        t.cols
    );
    Some(t)
}

/// The lattice table of the ruling lines: a grid of 3 or more snapped lines
/// each way, with at most `MAX_LATTICE_CELLS` cells.
fn detect_lattice(lines: &[Line], rules: &[Rule]) -> Option<Table> {
    let hys: Vec<f64> = rules.iter().filter(|r| r.horizontal).map(|r| r.a).collect();
    let vxs: Vec<f64> = rules
        .iter()
        .filter(|r| !r.horizontal)
        .map(|r| r.a)
        .collect();
    let row_lines = snap(&hys);
    let col_lines = snap(&vxs);
    if row_lines.len() < 3 || col_lines.len() < 3 {
        return None;
    }
    let (nrows, ncols) = (row_lines.len() - 1, col_lines.len() - 1);
    if nrows.saturating_mul(ncols) > MAX_LATTICE_CELLS {
        tracing::warn!(
            "extract: ruling grid {nrows}x{ncols} is over the limit of {MAX_LATTICE_CELLS} cells; not a table"
        );
        return None;
    }
    let (top, bottom) = (row_lines[0], row_lines[nrows]);
    let (left, right) = (col_lines[0], col_lines[ncols]);

    let mut grid: Vec<Vec<Cell>> = vec![vec![Cell::new(); ncols]; nrows];
    for w in words_in_region(lines, top, bottom, left, right) {
        let cx = (w.x0 + w.x1) / 2.0;
        if let (Some(ri), Some(ci)) = (track_index(&row_lines, w.y), track_index(&col_lines, cx)) {
            grid[ri][ci].push(&w.text, w.style);
        }
    }
    let cov = rule_coverage(rules, &row_lines, &col_lines);
    apply_spans(&mut grid, &cov);
    Some(Table {
        rows: grid,
        cols: ncols,
        y_top: top,
        y_bottom: bottom,
    })
}

/// Which inner grid segments a rule covers. `vert[row band][column line]`
/// and `horiz[row line][column band]`; a segment no rule covers joins two
/// cells.
struct Coverage {
    vert: Vec<Vec<bool>>,
    horiz: Vec<Vec<bool>>,
}

fn rule_coverage(rules: &[Rule], row_lines: &[f64], col_lines: &[f64]) -> Coverage {
    let (nrows, ncols) = (row_lines.len() - 1, col_lines.len() - 1);
    let mut cov = Coverage {
        vert: vec![vec![false; col_lines.len()]; nrows],
        horiz: vec![vec![false; ncols]; row_lines.len()],
    };
    for r in rules {
        if r.horizontal {
            let Some(ri) = nearest_index(row_lines, r.a) else {
                continue;
            };
            for ci in 0..ncols {
                if overlaps(r.b0, r.b1, col_lines[ci], col_lines[ci + 1]) {
                    cov.horiz[ri][ci] = true;
                }
            }
        } else {
            let Some(ci) = nearest_index(col_lines, r.a) else {
                continue;
            };
            for ri in 0..nrows {
                if overlaps(r.b0, r.b1, row_lines[ri], row_lines[ri + 1]) {
                    cov.vert[ri][ci] = true;
                }
            }
        }
    }
    cov
}

/// Sets the column spans over absent vertical rules, then row spans
/// over absent horizontal rules.
fn apply_spans(grid: &mut [Vec<Cell>], cov: &Coverage) {
    let nrows = grid.len();
    let ncols = grid.first().map_or(0, Vec::len);
    for ri in 0..nrows {
        let mut ci = 0;
        while ci < ncols {
            if !grid[ri][ci].occupied {
                ci += 1;
                continue;
            }
            let mut span = 1;
            while ci + span < ncols && !cov.vert[ri][ci + span] {
                let more = grid[ri][ci + span].clone();
                grid[ri][ci].absorb(&more);
                grid[ri][ci + span].occupied = false;
                span += 1;
            }
            grid[ri][ci].col_span = span as u32;
            ci += span;
        }
    }
    for ci in 0..ncols {
        let mut ri = 0;
        while ri < nrows {
            if !grid[ri][ci].occupied {
                ri += 1;
                continue;
            }
            let mut span = 1;
            while ri + span < nrows && !cov.horiz[ri + span][ci] && grid[ri + span][ci].occupied {
                let more = grid[ri + span][ci].clone();
                grid[ri][ci].absorb(&more);
                grid[ri + span][ci].occupied = false;
                span += 1;
            }
            grid[ri][ci].row_span = span as u32;
            ri += span;
        }
    }
}

/// The stream table of the lines: a row for each line, with columns at the
/// whitespace boundaries. It needs `MIN_STREAM_ROWS` lines with words and
/// `MIN_STREAM_COLS` columns with text.
fn detect_stream(lines: &[Line]) -> Option<Table> {
    if lines.len() < MIN_STREAM_ROWS {
        return None;
    }
    let mut ls = lines.to_vec();
    ls.sort_by(|a, b| a.y.total_cmp(&b.y));
    let bounds = column_boundaries(&ls);
    let ncols = bounds.len() + 1;
    if ncols < MIN_STREAM_COLS {
        return None;
    }
    let mut grid = Vec::with_capacity(ls.len());
    let mut non_empty_rows = 0;
    for l in &ls {
        let mut row = vec![Cell::new(); ncols];
        for w in &l.words {
            let cx = (w.x0 + w.x1) / 2.0;
            // The first boundary at or after cx.
            let ci = bounds.partition_point(|&b| b < cx);
            row[ci].push(&w.text, w.style);
        }
        if !l.words.is_empty() {
            non_empty_rows += 1;
        }
        grid.push(row);
    }
    if non_empty_rows < MIN_STREAM_ROWS || populated_columns(&grid) < MIN_STREAM_COLS {
        return None;
    }
    Some(Table {
        cols: ncols,
        y_top: ls[0].y,
        y_bottom: ls[ls.len() - 1].y,
        rows: grid,
    })
}

/// The column boundaries: the midpoints of wide gaps between words that
/// recur, within the snap distance, on half the lines or more, and that no
/// word crosses. Sorted, with near copies removed.
fn column_boundaries(lines: &[Line]) -> Vec<f64> {
    let mut cands: Vec<(f64, usize)> = Vec::new();
    for l in lines {
        for w in l.words.windows(2) {
            let gap = w[1].x0 - w[0].x1;
            if gap <= 0.0 || gap < 1.5 * w[0].size.max(w[1].size) {
                continue;
            }
            let mid = (w[0].x1 + w[1].x0) / 2.0;
            match cands.iter_mut().find(|c| nearly(c.0, mid, SNAP_TOL)) {
                Some(c) => c.1 += 1,
                None => cands.push((mid, 1)),
            }
        }
    }
    let majority = lines.len().div_ceil(2);
    let mut out: Vec<f64> = cands
        .into_iter()
        .filter(|&(x, n)| n >= majority && !crosses_any_word(lines, x))
        .map(|(x, _)| x)
        .collect();
    out.sort_by(f64::total_cmp);
    dedupe_sorted(&out, SNAP_TOL)
}

fn crosses_any_word(lines: &[Line], x: f64) -> bool {
    lines
        .iter()
        .flat_map(|l| &l.words)
        .any(|w| w.x0 < x - 0.01 && w.x1 > x + 0.01)
}

fn populated_columns(grid: &[Vec<Cell>]) -> usize {
    let ncols = grid.first().map_or(0, Vec::len);
    (0..ncols)
        .filter(|&ci| grid.iter().any(|row| !row[ci].text.trim().is_empty()))
        .count()
}

/// The words whose baseline and centre are in the rectangle, with the snap
/// distance.
fn words_in_region(
    lines: &[Line],
    y0: f64,
    y1: f64,
    x0: f64,
    x1: f64,
) -> impl Iterator<Item = &Word> {
    lines.iter().flat_map(|l| &l.words).filter(move |w| {
        let cx = (w.x0 + w.x1) / 2.0;
        w.y >= y0 - SNAP_TOL && w.y <= y1 + SNAP_TOL && cx >= x0 - SNAP_TOL && cx <= x1 + SNAP_TOL
    })
}

/// The sorted values, each run within the snap distance of the
/// mean of its run merged into that mean.
pub(crate) fn snap(vals: &[f64]) -> Vec<f64> {
    if vals.is_empty() {
        return Vec::new();
    }
    let mut cp = vals.to_vec();
    cp.sort_by(f64::total_cmp);
    let mut out = Vec::new();
    let (mut sum, mut count) = (cp[0], 1.0);
    for &v in &cp[1..] {
        if v - sum / count <= SNAP_TOL {
            sum += v;
            count += 1.0;
        } else {
            out.push(sum / count);
            (sum, count) = (v, 1.0);
        }
    }
    out.push(sum / count);
    out
}

/// The band between two grid lines that holds `v`.
fn track_index(lines: &[f64], v: f64) -> Option<usize> {
    let n = lines.len();
    if n < 2 || v < lines[0] - SNAP_TOL || v > lines[n - 1] + SNAP_TOL {
        return None;
    }
    Some((0..n - 1).find(|&i| v <= lines[i + 1]).unwrap_or(n - 2))
}

/// The nearest grid line within the snap distance; the
/// last one of equal distance.
fn nearest_index(lines: &[f64], v: f64) -> Option<usize> {
    let (mut best, mut best_d) = (None, SNAP_TOL);
    for (i, &l) in lines.iter().enumerate() {
        let d = (l - v).abs();
        if d <= best_d {
            (best, best_d) = (Some(i), d);
        }
    }
    best
}

/// The intervals overlap by more than the snap distance, so that a rule
/// that only touches a band does not cover it.
fn overlaps(a0: f64, a1: f64, b0: f64, b1: f64) -> bool {
    let (lo, hi) = (a0.min(a1), a0.max(a1));
    let (blo, bhi) = (b0.min(b1), b0.max(b1));
    hi.min(bhi) - lo.max(blo) > SNAP_TOL
}

fn dedupe_sorted(vals: &[f64], tol: f64) -> Vec<f64> {
    let mut out: Vec<f64> = Vec::new();
    for &v in vals {
        if out.last().is_none_or(|&last| v - last > tol) {
            out.push(v);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word_at(text: &str, cx: f64, y: f64) -> Word {
        Word {
            text: text.into(),
            x0: cx - 5.0,
            x1: cx + 5.0,
            y,
            size: 10.0,
            ..Word::default()
        }
    }

    fn line_of(words: Vec<Word>) -> Line {
        Line {
            y: words[0].y,
            x0: words[0].x0,
            x1: words[words.len() - 1].x1,
            size: 10.0,
            words,
        }
    }

    fn grid_rules(xs: &[f64], ys: &[f64]) -> Vec<Rule> {
        let mut rs = Vec::new();
        for &y in ys {
            rs.push(Rule {
                horizontal: true,
                a: y,
                b0: xs[0],
                b1: xs[xs.len() - 1],
            });
        }
        for &x in xs {
            rs.push(Rule {
                horizontal: false,
                a: x,
                b0: ys[0],
                b1: ys[ys.len() - 1],
            });
        }
        rs
    }

    fn texts(t: &Table) -> Vec<Vec<(&str, u32, u32, bool)>> {
        t.rows
            .iter()
            .map(|r| {
                r.iter()
                    .map(|c| (c.text.as_str(), c.col_span, c.row_span, c.occupied))
                    .collect()
            })
            .collect()
    }

    #[test]
    fn lattice_2x2() {
        let rules = grid_rules(&[0.0, 100.0, 200.0], &[0.0, 20.0, 40.0]);
        let lines = vec![
            line_of(vec![word_at("a", 50.0, 15.0), word_at("b", 150.0, 15.0)]),
            line_of(vec![word_at("c", 50.0, 35.0), word_at("d", 150.0, 35.0)]),
        ];
        let (t, log) = omnidoc_testlog::capture(|| detect(&lines, &rules).unwrap());
        assert_eq!(
            texts(&t),
            [
                [("a", 1, 1, true), ("b", 1, 1, true)],
                [("c", 1, 1, true), ("d", 1, 1, true)]
            ]
        );
        assert_eq!((t.y_top, t.y_bottom), (0.0, 40.0));
        assert_eq!(log, "extract: table detected via lattice strategy (2x2)\n");
    }

    #[test]
    fn lattice_spans() {
        // The middle vertical rule covers only the second row; the middle
        // horizontal rule only the first column.
        let rules = vec![
            Rule {
                horizontal: true,
                a: 0.0,
                b0: 0.0,
                b1: 200.0,
            },
            Rule {
                horizontal: true,
                a: 20.0,
                b0: 0.0,
                b1: 100.0,
            },
            Rule {
                horizontal: true,
                a: 40.0,
                b0: 0.0,
                b1: 200.0,
            },
            Rule {
                horizontal: false,
                a: 0.0,
                b0: 0.0,
                b1: 40.0,
            },
            Rule {
                horizontal: false,
                a: 100.0,
                b0: 20.0,
                b1: 40.0,
            },
            Rule {
                horizontal: false,
                a: 200.0,
                b0: 0.0,
                b1: 40.0,
            },
        ];
        let lines = vec![
            line_of(vec![word_at("wide", 50.0, 15.0), word_at("x", 150.0, 15.0)]),
            line_of(vec![word_at("c", 50.0, 35.0), word_at("d", 150.0, 35.0)]),
        ];
        let t = detect(&lines, &rules).unwrap();
        assert_eq!(
            texts(&t),
            [
                [("wide x", 2, 1, true), ("x", 1, 1, false)],
                [("c", 1, 1, true), ("d", 1, 1, true)]
            ]
        );
        // A row span.
        let rules = vec![
            Rule {
                horizontal: true,
                a: 0.0,
                b0: 0.0,
                b1: 200.0,
            },
            Rule {
                horizontal: true,
                a: 20.0,
                b0: 100.0,
                b1: 200.0,
            },
            Rule {
                horizontal: true,
                a: 40.0,
                b0: 0.0,
                b1: 200.0,
            },
            Rule {
                horizontal: false,
                a: 0.0,
                b0: 0.0,
                b1: 40.0,
            },
            Rule {
                horizontal: false,
                a: 100.0,
                b0: 0.0,
                b1: 40.0,
            },
            Rule {
                horizontal: false,
                a: 200.0,
                b0: 0.0,
                b1: 40.0,
            },
        ];
        let t = detect(&lines, &rules).unwrap();
        assert_eq!(
            texts(&t),
            [
                [("wide c", 1, 2, true), ("x", 1, 1, true)],
                [("c", 1, 1, false), ("d", 1, 1, true)]
            ]
        );
    }

    #[test]
    fn lattice_needs_a_grid_and_a_size_limit() {
        let rules = grid_rules(&[0.0, 100.0], &[0.0, 20.0, 40.0]);
        assert!(detect_lattice(&[], &rules).is_none());
        let xs: Vec<f64> = (0..400).map(|i| f64::from(i) * 10.0).collect();
        let ys: Vec<f64> = (0..400).map(|i| f64::from(i) * 10.0).collect();
        let (t, log) = omnidoc_testlog::capture(|| detect_lattice(&[], &grid_rules(&xs, &ys)));
        assert!(t.is_none());
        assert_eq!(
            log,
            "extract: ruling grid 399x399 is over the limit of 100000 cells; not a table\n"
        );
    }

    #[test]
    fn stream_columns() {
        let lines: Vec<Line> = (0..4)
            .map(|i| {
                let y = 100.0 + 12.0 * f64::from(i);
                line_of(vec![
                    word_at(&format!("n{i}"), 50.0, y),
                    word_at(&format!("q{i}"), 150.0, y),
                    word_at(&format!("p{i}"), 250.0, y),
                ])
            })
            .collect();
        let (t, log) = omnidoc_testlog::capture(|| detect(&lines, &[]).unwrap());
        assert_eq!(t.cols, 3);
        assert_eq!(t.rows[3][2].text, "p3");
        assert_eq!((t.y_top, t.y_bottom), (100.0, 136.0));
        assert_eq!(log, "extract: table detected via stream strategy (4x3)\n");
    }

    /// A word of the given size between x0 and x1.
    fn word_span(text: &str, x0: f64, x1: f64, y: f64, size: f64) -> Word {
        Word {
            text: text.into(),
            x0,
            x1,
            y,
            size,
            ..Word::default()
        }
    }

    #[test]
    fn stream_gaps_and_cells() {
        // Gaps of 10 points with a size of 5: wider than 1.5 sizes, so each
        // is a column boundary (at 100 and 160). The first word has its
        // centre 10 points before the boundary and stays in column 0.
        let lines: Vec<Line> = (0..4)
            .map(|i| {
                let y = 100.0 + 12.0 * f64::from(i);
                line_of(vec![
                    word_span(&format!("a{i}"), 85.0, 95.0, y, 5.0),
                    word_span(&format!("b{i}"), 105.0, 155.0, y, 5.0),
                    word_span(&format!("c{i}"), 165.0, 175.0, y, 5.0),
                ])
            })
            .collect();
        assert_eq!(column_boundaries(&lines), [100.0, 160.0]);
        let t = detect(&lines, &[]).unwrap();
        assert_eq!(t.rows[2][0].text, "a2");
        assert_eq!(t.rows[2][1].text, "b2");
        // With a size of 10 the gaps are less than 1.5 sizes (15 points).
        let big: Vec<Line> = lines
            .iter()
            .map(|l| {
                line_of(
                    l.words
                        .iter()
                        .map(|w| word_span(&w.text, w.x0, w.x1, w.y, 10.0))
                        .collect(),
                )
            })
            .collect();
        assert!(column_boundaries(&big).is_empty());
    }

    #[test]
    fn a_word_that_crosses_by_a_point_blocks_a_boundary() {
        let lines = [line_of(vec![word_span("w", 0.0, 50.0, 10.0, 10.0)])];
        assert!(crosses_any_word(&lines, 49.0));
        assert!(!crosses_any_word(&lines, 50.0));
    }

    #[test]
    fn stream_rejects_prose() {
        let lines: Vec<Line> = (0..4)
            .map(|i| {
                let y = 100.0 + 12.0 * f64::from(i);
                line_of(vec![word_at("some", 50.0, y), word_at("words", 62.0, y)])
            })
            .collect();
        assert!(detect_stream(&lines).is_none());
        assert!(detect_stream(&lines[..2]).is_none());
    }

    #[test]
    fn snapping() {
        assert_eq!(snap(&[10.0, 11.0, 12.0, 50.0]), [11.0, 50.0]);
        assert!(snap(&[]).is_empty());
        assert_eq!(nearest_index(&[0.0, 2.0, 4.0], 1.0), Some(1));
        assert_eq!(nearest_index(&[0.0, 10.0], 5.0), None);
        assert_eq!(track_index(&[0.0, 10.0, 20.0], 10.0), Some(0));
        assert_eq!(track_index(&[0.0, 10.0, 20.0], 22.0), Some(1));
        assert_eq!(track_index(&[0.0, 10.0, 20.0], 24.0), None);
        assert!(!overlaps(0.0, 10.0, 10.0, 20.0));
        assert!(overlaps(20.0, 0.0, 5.0, 15.0));
        assert_eq!(dedupe_sorted(&[1.0, 2.0, 9.0], 3.0), [1.0, 9.0]);
    }
}
