//! The relative references of a shared formula, moved to a member cell.
//! Port of Go `formula.go`.

/// Moves each relative A1 reference of `src` by (`d_row`, `d_col`). The
/// text of string literals and quoted sheet names is kept. A reference
/// moved before row 1 or column A is `#REF!`.
pub fn shift_formula(src: &str, d_row: i64, d_col: i64) -> String {
    if d_row == 0 && d_col == 0 {
        return src.to_string();
    }
    let b = src.as_bytes();
    let n = b.len();
    let mut out: Vec<u8> = Vec::with_capacity(n);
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
            out.extend_from_slice(&b[i..j]);
            i = j;
            continue;
        }
        if let Some(next) = scan_ref(b, i) {
            out.extend_from_slice(shift_ref(&src[i..next], d_row, d_col).as_bytes());
            i = next;
            continue;
        }
        out.push(ch);
        i += 1;
    }
    String::from_utf8(out).expect("the input was UTF-8 and only ASCII changed")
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
    let (mut row, true) = omnidoc_gostd::atoi_go(s) else {
        return r.to_string();
    };
    let mut col = col_part.bytes().fold(0i64, |col, c| {
        col * 26 + i64::from(c.to_ascii_uppercase() - b'A' + 1)
    });
    if !col_anchored {
        col = col.wrapping_add(d_col);
    }
    if !row_anchored {
        row = row.wrapping_add(d_row);
    }
    if col < 1 || row < 1 {
        return "#REF!".into();
    }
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
