//! The number-format logic that the `.xlsx` and `.xls` readers share: the
//! builtin formats, the date test, the conversion of a serial to a time,
//! and the display text of a number. Port of Go `pkg/internal/numfmt`.

use omnidoc_gostd::time::Time;

/// The code of builtin format `id` (ECMA-376 §18.8.30; BIFF8 uses the same
/// ids). Id 0 (General) is `Some("")`; an id with no fixed code is `None`.
pub fn builtin(id: i64) -> Option<&'static str> {
    if id == 0 {
        return Some("");
    }
    Some(match id {
        1 => "0",
        2 => "0.00",
        3 => "#,##0",
        4 => "#,##0.00",
        11 => "0.00E+00",
        12 => "# ?/?",
        13 => "# ??/??",
        37 => "#,##0 ;(#,##0)",
        38 => "#,##0 ;[Red](#,##0)",
        39 => "#,##0.00;(#,##0.00)",
        40 => "#,##0.00;[Red](#,##0.00)",
        48 => "##0.0E+0",
        49 => "@",
        _ => return builtin_display(id),
    })
}

/// The code of a builtin format that the display text uses (dates, times
/// and percents); `None` for the others, which show as General.
pub fn builtin_display(id: i64) -> Option<&'static str> {
    Some(match id {
        9 => "0%",
        10 => "0.00%",
        14 => "mm-dd-yy",
        15 => "d-mmm-yy",
        16 => "d-mmm",
        17 => "mmm-yy",
        18 => "h:mm AM/PM",
        19 => "h:mm:ss AM/PM",
        20 => "h:mm",
        21 => "h:mm:ss",
        22 => "m/d/yy h:mm",
        45 => "mm:ss",
        46 => "[h]:mm:ss",
        47 => "mmss.0",
        _ => return None,
    })
}

/// Serial 0 of the date system: 1899-12-30 (so that each serial from
/// 1900-03-01 is correct, with the Lotus leap day of 1900) or 1904-01-01.
pub fn epoch(date1904: bool) -> Time {
    if date1904 {
        Time::date(1904, 1, 1, 0, 0, 0, 0)
    } else {
        Time::date(1899, 12, 30, 0, 0, 0, 0)
    }
}

/// A serial as a UTC time: whole days, then the fraction rounded to a
/// second. The conversions to an integer saturate (Go on arm64).
pub fn serial_to_time(serial: f64, date1904: bool) -> Time {
    let days = serial as i64;
    let frac = serial - days as f64;
    let secs = (frac * 86400.0 + 0.5) as i64;
    epoch(date1904).add_days(days).add_seconds(secs)
}

/// Excel General: an integer up to 1e15 in plain digits, else the
/// shortest text that gives the value again.
pub fn general(f: f64) -> String {
    if f == (f as i64) as f64 && (-1e15..=1e15).contains(&f) {
        return (f as i64).to_string();
    }
    omnidoc_gostd::format_g(f)
}

/// A number held as text through its format code. A value that is not a
/// number stays as it is.
pub fn format_raw(raw: &str, code: &str, date1904: bool) -> String {
    match omnidoc_gostd::parse_float(raw) {
        Some(f) => format(f, code, date1904),
        None => raw.to_string(),
    }
}

/// A number through its format code: a date or time code converts the
/// serial, a percent code multiplies by 100 and adds `%`, and another code
/// shows General.
pub fn format(f: f64, code: &str, date1904: bool) -> String {
    if is_date(code) {
        format_serial_date(f, code, date1904)
    } else if code.contains('%') {
        general(f * 100.0) + "%"
    } else {
        general(f)
    }
}

/// True when the code shows a date or a time: a letter y, d, h, s or m
/// outside quotes, escapes and brackets, or an elapsed-time bracket (`[h]`,
/// `[mm]`).
pub fn is_date(code: &str) -> bool {
    let b = code.as_bytes();
    let mut in_quote = false;
    let mut i = 0;
    while i < b.len() {
        let ch = b[i];
        if in_quote {
            if ch == b'"' {
                in_quote = false;
            }
        } else if ch == b'"' {
            in_quote = true;
        } else if ch == b'\\' {
            i += 1;
        } else if ch == b'[' {
            let Some(end) = b[i..].iter().position(|&c| c == b']') else {
                return false;
            };
            if is_elapsed_token(&b[i + 1..i + end]) {
                return true;
            }
            i += end;
        } else if matches!(
            ch,
            b'y' | b'd' | b'h' | b's' | b'm' | b'Y' | b'D' | b'H' | b'S' | b'M'
        ) {
            return true;
        }
        i += 1;
    }
    false
}

/// One or more of the same letter h, m or s, in either case.
fn is_elapsed_token(s: &[u8]) -> bool {
    let Some(&first) = s.first() else {
        return false;
    };
    let c = first | 0x20;
    matches!(c, b'h' | b'm' | b's') && s.iter().all(|&x| x | 0x20 == c)
}

/// A serial as `2006-01-02`, `2006-01-02 15:04` or `15:04:05`.
fn format_serial_date(serial: f64, code: &str, date1904: bool) -> String {
    let t = serial_to_time(serial, date1904);
    let stripped = strip_literals(code.as_bytes()).to_ascii_lowercase();
    let has = |c: u8| stripped.contains(&c);
    let has_date = has(b'y') || has(b'd');
    let has_time = has(b'h') || has(b's');
    if serial < 1.0 || (has_time && !has_date) {
        t.format_time()
    } else if has_time {
        t.format_date_minute()
    } else {
        t.format_date()
    }
}

/// The code without its quoted text and escaped characters.
fn strip_literals(code: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(code.len());
    let mut in_quote = false;
    let mut i = 0;
    while i < code.len() {
        let ch = code[i];
        if in_quote {
            if ch == b'"' {
                in_quote = false;
            }
        } else if ch == b'"' {
            in_quote = true;
        } else if ch == b'\\' {
            i += 1;
        } else {
            out.push(ch);
        }
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats() {
        assert_eq!(format(45000.5, "mm-dd-yy", false), "2023-03-15");
        assert_eq!(format(45000.5, "m/d/yy h:mm", false), "2023-03-15 12:00");
        assert_eq!(format(0.25, "h:mm", false), "06:00:00");
        assert_eq!(format(0.125, "0%", false), "12.5%");
        assert_eq!(format(1e16, "", false), "1e+16");
        assert!(is_date("[h]:mm"));
        assert!(!is_date("[Red]0"));
        assert!(!is_date("\"day\"0"));
    }
}
