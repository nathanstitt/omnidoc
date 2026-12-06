//! A1 references. Port of Go `coords.go`. Rows and columns are one-based.

/// The letters of a one-based column (1 is `A`, 27 is `AA`); "" below 1.
pub fn column_name(col: i64) -> String {
    if col < 1 {
        return String::new();
    }
    let mut col = col;
    let mut out = Vec::new();
    while col > 0 {
        col -= 1;
        out.push(b'A' + (col % 26) as u8);
        col /= 26;
    }
    out.reverse();
    String::from_utf8(out).expect("ASCII")
}

/// The A1 text of a one-based cell; "" when one is below 1.
pub fn cell_ref(row: i64, col: i64) -> String {
    if row < 1 || col < 1 {
        return String::new();
    }
    format!("{}{row}", column_name(col))
}

/// The error of a reference that is not valid.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BadRef(pub String);

impl std::fmt::Display for BadRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "xlsx: bad cell reference {}",
            omnidoc_gostd::quote(&self.0)
        )
    }
}

impl std::error::Error for BadRef {}

/// The one-based (row, column) of an A1 reference. `$` anchors and the
/// case of the letters are ignored. The column number wraps as in Go.
pub fn parse_cell_ref(r: &str) -> Result<(i64, i64), BadRef> {
    let s = r.trim().replace('$', "");
    let b = s.as_bytes();
    let mut col = 0i64;
    let mut i = 0;
    while i < b.len() {
        let ch = b[i].to_ascii_uppercase();
        if !ch.is_ascii_uppercase() {
            break;
        }
        col = col.wrapping_mul(26).wrapping_add(i64::from(ch - b'A' + 1));
        i += 1;
    }
    let bad = || BadRef(r.to_string());
    if i == 0 || i == b.len() {
        return Err(bad());
    }
    match omnidoc_gostd::atoi_go(&s[i..]) {
        (row, true) if row >= 1 => Ok((row, col)),
        _ => Err(bad()),
    }
}

/// A rectangle of cells, one-based and inclusive.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Range {
    pub start_row: i64,
    pub start_col: i64,
    pub end_row: i64,
    pub end_col: i64,
}

/// An `A1:B2` range (or one cell), corners in either order.
pub fn parse_range(r: &str) -> Result<Range, BadRef> {
    let t = r.trim();
    let (from, to) = t.split_once(':').unwrap_or((t, t));
    let (r1, c1) = parse_cell_ref(from)?;
    let (r2, c2) = parse_cell_ref(to)?;
    Ok(Range {
        start_row: r1.min(r2),
        start_col: c1.min(c2),
        end_row: r1.max(r2),
        end_col: c1.max(c2),
    })
}

impl std::fmt::Display for Range {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let start = cell_ref(self.start_row, self.start_col);
        if self.start_row == self.end_row && self.start_col == self.end_col {
            return f.write_str(&start);
        }
        write!(f, "{start}:{}", cell_ref(self.end_row, self.end_col))
    }
}
