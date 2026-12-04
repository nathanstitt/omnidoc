//! The display text and the typed value of a cell. Port of Go `value.go`.

use crate::numfmt;
use crate::parse::{RawCell, StyleTable};
use crate::Value;

/// Go `strconv.Atoi(strings.TrimSpace(v))` as an index of `shared`.
fn shared_string<'a>(c: &RawCell, shared: &'a [String]) -> Option<&'a str> {
    let (idx, ok) = omnidoc_gostd::atoi_go(c.value.trim());
    if !ok || idx < 0 {
        return None;
    }
    shared.get(usize::try_from(idx).ok()?).map(String::as_str)
}

/// The display text: the cached value through the number format.
pub(crate) fn display_value(
    c: &RawCell,
    shared: &[String],
    styles: &StyleTable,
    date1904: bool,
) -> String {
    match c.typ.as_str() {
        "s" => shared_string(c, shared).unwrap_or_default().to_string(),
        "str" | "inlineStr" | "e" => c.value.clone(),
        "b" => if c.value.trim() == "1" {
            "TRUE"
        } else {
            "FALSE"
        }
        .to_string(),
        _ => numfmt::format_raw(
            c.value.trim(),
            &styles.format_code(styles.num_fmt_id(c.style_idx)),
            date1904,
        ),
    }
}

/// The typed value.
pub(crate) fn typed_value(
    c: &RawCell,
    shared: &[String],
    styles: &StyleTable,
    date1904: bool,
) -> Value {
    match c.typ.as_str() {
        "s" => Value::String(shared_string(c, shared).unwrap_or_default().to_string()),
        "str" | "inlineStr" => Value::String(c.value.clone()),
        "b" => Value::Bool(c.value.trim() == "1"),
        "e" => Value::Error(c.value.clone()),
        _ => {
            let raw = c.value.trim();
            if raw.is_empty() {
                return Value::Empty;
            }
            let Some(f) = omnidoc_gostd::parse_float(raw) else {
                return Value::String(c.value.clone());
            };
            let code = resolve_num_fmt(styles.num_fmt_id(c.style_idx), &styles.custom_fmt);
            if numfmt::is_date(&code) {
                Value::Date {
                    serial: f,
                    time: numfmt::serial_to_time(f, date1904),
                }
            } else {
                Value::Number(f)
            }
        }
    }
}

/// The code of a format id: a custom code, else the full builtin table,
/// else General.
pub(crate) fn resolve_num_fmt(id: i64, custom: &std::collections::HashMap<i64, String>) -> String {
    match custom.get(&id) {
        Some(code) => code.clone(),
        None => numfmt::builtin(id).unwrap_or_default().to_string(),
    }
}

const DATE1904_OFFSET: f64 = 1462.0;

/// A serial of the workbook's date system as a 1900-system serial.
pub fn serial_1900(serial: f64, date1904: bool) -> f64 {
    if date1904 {
        serial + DATE1904_OFFSET
    } else {
        serial
    }
}

/// A 1900-system serial as a serial of the workbook's date system.
pub fn serial_from_1900(serial: f64, date1904: bool) -> f64 {
    if date1904 {
        serial - DATE1904_OFFSET
    } else {
        serial
    }
}
