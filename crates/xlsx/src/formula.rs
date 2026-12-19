//! The relative references of a shared formula, moved to a member cell.

use crate::parse::{MAX_SHEET_COLS, MAX_SHEET_ROWS};

/// Moves each relative A1 reference of `src` by (`d_row`, `d_col`). The
/// text of string literals and quoted sheet names is kept. A reference
/// moved out of the sheet is `#REF!`.
pub(crate) fn shift_formula(src: &str, d_row: i64, d_col: i64) -> String {
    if d_row == 0 && d_col == 0 {
        return src.to_string();
    }
    let b = src.as_bytes();
    let n = b.len();
    let mut out = String::with_capacity(n);
    let mut i = 0;
    while i < n {
        let ch = b[i];
        if ch == b'"' || ch == b'\'' {
            // A literal; the quote doubled is an escape.
            let mut j = i + 1;
            while j < n {
                if b[j] == ch {
                    if j + 1 < n && b[j + 1] == ch {
                        j += 2;
                        continue;
                    }
                    j += 1;
                    break;
                }
                j += 1;
            }
            out.push_str(&src[i..j]);
            i = j;
            continue;
        }
        if let Some(next) = scan_ref(b, i) {
            out.push_str(&shift_ref(&src[i..next], d_row, d_col));
            i = next;
            continue;
        }
        // Whole chars, so `out` stays a String and needs no UTF-8 re-check.
        let len = src[i..].chars().next().map_or(1, char::len_utf8);
        out.push_str(&src[i..i + len]);
        i += len;
    }
    out
}

/// The end of an A1 reference that starts at `i`, if one does.
fn scan_ref(b: &[u8], i: usize) -> Option<usize> {
    if i > 0 && is_ident_char(b[i - 1]) {
        return None;
    }
    let n = b.len();
    let mut j = i;
    if j < n && b[j] == b'$' {
        j += 1;
    }
    let col_start = j;
    while j < n && b[j].is_ascii_alphabetic() {
        j += 1;
    }
    if j == col_start || j - col_start > 3 {
        return None;
    }
    if j < n && b[j] == b'$' {
        j += 1;
    }
    let row_start = j;
    while j < n && b[j].is_ascii_digit() {
        j += 1;
    }
    if j == row_start {
        return None;
    }
    if j < n && (is_ident_char(b[j]) || b[j] == b'(') {
        return None;
    }
    Some(j)
}

fn is_ident_char(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_' || c == b'.' || c == b'$'
}

fn shift_ref(r: &str, d_row: i64, d_col: i64) -> String {
    let (col_anchored, s) = match r.strip_prefix('$') {
        Some(s) => (true, s),
        None => (false, r),
    };
    let k = s.bytes().take_while(u8::is_ascii_alphabetic).count();
    let (col_part, s) = s.split_at(k);
    let (row_anchored, s) = match s.strip_prefix('$') {
        Some(s) => (true, s),
        None => (false, s),
    };
    let Ok((row, col)) = crate::coords::parse_cell_ref(&format!("{col_part}{s}")) else {
        // Not a cell of a sheet (a name such as `LOG10` past row 1048576).
        return r.to_string();
    };
    let shift = |v: i64, d: i64, anchored: bool, max: i64| {
        if anchored {
            return Some(v);
        }
        v.checked_add(d).filter(|v| (1..=max).contains(v))
    };
    let (Some(row), Some(col)) = (
        shift(row, d_row, row_anchored, MAX_SHEET_ROWS),
        shift(col, d_col, col_anchored, MAX_SHEET_COLS),
    ) else {
        return "#REF!".into();
    };
    let mut out = String::new();
    if col_anchored {
        out.push('$');
    }
    out.push_str(&crate::coords::column_name(col));
    if row_anchored {
        out.push('$');
    }
    out.push_str(&row.to_string());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    // The text is copied by whole characters: a multi-byte character next
    // to a reference stays as it was.
    #[test]
    fn multi_byte_text_stays() {
        assert_eq!(
            shift_formula("é+A1&\"日本\"&名前", 1, 1),
            "é+B2&\"日本\"&名前"
        );
    }

    #[test]
    fn relative_references_move() {
        assert_eq!(shift_formula("A1+$B$2+C$3", 1, 1), "B2+$B$2+D$3");
        assert_eq!(shift_formula("A1", -1, 0), "#REF!");
        assert_eq!(shift_formula("\"A1\"&'B2'!C3", 1, 0), "\"A1\"&'B2'!C4");
    }

    // A reference moved past row 1048576 or column XFD is `#REF!`, as one
    // moved before row 1 is; a cell text past the sheet is not a cell
    // reference. The addition does not wrap.
    #[test]
    fn references_moved_out_of_the_sheet_are_ref_errors() {
        assert_eq!(shift_formula("A1048576+1", 1, 0), "#REF!+1");
        assert_eq!(shift_formula("XFD1", 0, 1), "#REF!");
        assert_eq!(shift_formula("A1", i64::MAX, 0), "#REF!");
        assert_eq!(shift_formula("A1", 0, i64::MIN), "#REF!");
        assert_eq!(
            shift_formula("A9223372036854775807+XFE1", 1, 1),
            "A9223372036854775807+XFE1"
        );
    }
}
