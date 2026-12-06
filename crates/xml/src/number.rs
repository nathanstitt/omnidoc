//! The number text of the document formats: a float grammar that is wider
//! than `f64::from_str` (underscores between digits, hexadecimal floats),
//! and the shortest `%g` form that the writers put in a part.

/// A float in the number grammar of the readers, or `None`. A value that
/// is too large for `f64` is `None`; see [`parse_float_or_inf`].
///
/// The grammar is an optional sign, then `inf`, `infinity` or `nan` (any
/// case; `nan` takes no sign), or a decimal float, or a hexadecimal float
/// `0x<hex digits>[.<hex digits>]p<exponent>`. An underscore can stand
/// between two digits, and after the `0x` prefix.
pub fn parse_float(word: &str) -> Option<f64> {
    parse(word, false)
}

/// As [`parse_float`], but a value too large for `f64` is ±infinity, not
/// `None`. `None` only for text outside the grammar.
pub fn parse_float_or_inf(word: &str) -> Option<f64> {
    parse(word, true)
}

fn parse(word: &str, keep_overflow: bool) -> Option<f64> {
    let (negative, body) = match word.as_bytes().first()? {
        b'+' => (false, &word[1..]),
        b'-' => (true, &word[1..]),
        _ => (false, word),
    };
    let signed = |v: f64| if negative { -v } else { v };
    if body.eq_ignore_ascii_case("inf") || body.eq_ignore_ascii_case("infinity") {
        return Some(signed(f64::INFINITY));
    }
    if word.eq_ignore_ascii_case("nan") {
        return Some(f64::NAN);
    }
    // The prefix needs at least one byte after it.
    let hex = body.len() > 2
        && body.as_bytes().first() == Some(&b'0')
        && matches!(body.as_bytes().get(1), Some(b'x' | b'X'));
    if !underscores_ok(body, hex) {
        return None;
    }
    let digits: String = body.chars().filter(|&c| c != '_').collect();
    let value = if hex {
        parse_hex_float(digits.get(2..)?)?
    } else {
        parse_decimal_float(&digits)?
    };
    (keep_overflow || value.is_finite()).then(|| signed(value))
}

/// An underscore must be between two digits (the base prefix counts as a
/// digit).
fn underscores_ok(body: &str, hex: bool) -> bool {
    let bytes = body.as_bytes();
    let has_prefix = bytes.len() >= 2
        && bytes[0] == b'0'
        && matches!(bytes[1].to_ascii_lowercase(), b'b' | b'o' | b'x');
    let (mut last_digit, mut last_underscore) = (has_prefix, false);
    for &c in &bytes[if has_prefix { 2 } else { 0 }..] {
        if c.is_ascii_digit() || (hex && c.is_ascii_hexdigit()) {
            (last_digit, last_underscore) = (true, false);
        } else if c == b'_' {
            if !last_digit {
                return false;
            }
            (last_digit, last_underscore) = (false, true);
        } else {
            if last_underscore {
                return false;
            }
            (last_digit, last_underscore) = (false, false);
        }
    }
    !last_underscore
}

/// A decimal float with no sign: digits with one optional point, then an
/// optional exponent. `f64::from_str` reads that grammar, correctly
/// rounded.
fn parse_decimal_float(s: &str) -> Option<f64> {
    let (mantissa, exponent) = match s.split_once(['e', 'E']) {
        Some((m, e)) => (m, Some(e)),
        None => (s, None),
    };
    let mantissa_ok = mantissa.bytes().all(|c| c.is_ascii_digit() || c == b'.')
        && mantissa.bytes().filter(|&c| c == b'.').count() <= 1
        && mantissa.bytes().any(|c| c.is_ascii_digit());
    let exponent_ok = exponent.is_none_or(|e| {
        let e = e.strip_prefix(['+', '-']).unwrap_or(e);
        !e.is_empty() && e.bytes().all(|c| c.is_ascii_digit())
    });
    if !(mantissa_ok && exponent_ok) {
        return None;
    }
    s.parse().ok()
}

/// A hexadecimal float after its `0x`: hex digits with one optional point,
/// then the binary exponent `p[+-]digits`, which is not optional.
///
/// The mantissa keeps 64 bits; the value is exact for a mantissa of 53 bits
/// or less.
fn parse_hex_float(s: &str) -> Option<f64> {
    let (mantissa, exponent) = s.split_once(['p', 'P'])?;
    let exponent: i32 = {
        let digits = exponent.strip_prefix(['+', '-']).unwrap_or(exponent);
        if digits.is_empty() || !digits.bytes().all(|c| c.is_ascii_digit()) {
            return None;
        }
        // An exponent too large for i32 is a value out of range in each case.
        exponent
            .strip_prefix('+')
            .unwrap_or(exponent)
            .parse()
            .unwrap_or(if exponent.starts_with('-') {
                i32::MIN / 2
            } else {
                i32::MAX / 2
            })
    };
    let (mut value, mut scale, mut seen_point, mut any_digit) = (0u64, 0i32, false, false);
    for c in mantissa.chars() {
        match c.to_digit(16) {
            Some(d) => {
                any_digit = true;
                if value >> 60 == 0 {
                    value = value << 4 | u64::from(d);
                    scale -= 4 * i32::from(seen_point);
                } else {
                    // No room: drop the digit and keep the magnitude.
                    scale += 4 * i32::from(!seen_point);
                }
            }
            None if c == '.' && !seen_point => seen_point = true,
            None => return None,
        }
    }
    if !any_digit {
        return None;
    }
    Some(libm::scalbn(value as f64, exponent.saturating_add(scale)))
}

/// The shortest digits that give `f` again, as C `%g` writes them with no
/// precision: an exponent of two or more digits (`1e+06`, `1e-05`) when
/// the decimal exponent is below -4 or is 6 or more, else plain decimal.
/// `NaN`, `+Inf` and `-Inf` for the values that are not finite.
pub fn format_g(f: f64) -> String {
    if f.is_nan() {
        return "NaN".into();
    }
    if f.is_infinite() {
        return if f > 0.0 { "+Inf" } else { "-Inf" }.into();
    }
    let e = format!("{f:e}");
    let (mantissa, exp) = e.split_once('e').unwrap_or((&e, "0"));
    let exp: i32 = exp.parse().unwrap_or(0);
    if (-4..6).contains(&exp) {
        return format!("{f}");
    }
    let sign = if exp < 0 { '-' } else { '+' };
    format!("{mantissa}e{sign}{:02}", exp.abs())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_g_forms() {
        for (v, want) in [
            (0.0, "0"),
            (-0.0, "-0"),
            (1.5, "1.5"),
            (612.0, "612"),
            (1e6, "1e+06"),
            (1234567.0, "1.234567e+06"),
            (123456.0, "123456"),
            (1e21, "1e+21"),
            (1e20, "1e+20"),
            (0.0001, "0.0001"),
            (0.00001, "1e-05"),
            (-2.5e-7, "-2.5e-07"),
            (1.7976931348623157e308, "1.7976931348623157e+308"),
            (f64::INFINITY, "+Inf"),
        ] {
            assert_eq!(format_g(v), want, "{v}");
        }
    }

    #[test]
    fn words_that_are_numbers() {
        for (word, want) in [
            ("1", 1.0),
            ("-2.5", -2.5),
            (".5", 0.5),
            ("5.", 5.0),
            ("1e3", 1000.0),
            ("+7", 7.0),
            ("1_0", 10.0),
            ("1_000.2_5", 1000.25),
            ("1e1_0", 1e10),
            ("0x1p3", 8.0),
            ("0X1.8p1", 3.0),
            ("-0x.8p0", -0.5),
            ("0x_1p-1", 0.5),
            ("0x10P0", 16.0),
            ("1e-999", 0.0),
        ] {
            assert_eq!(parse_float(word), Some(want), "{word}");
        }
        assert_eq!(parse_float("Inf"), Some(f64::INFINITY));
        assert_eq!(parse_float("-infinity"), Some(f64::NEG_INFINITY));
        assert!(parse_float("NaN").is_some_and(f64::is_nan));
        assert_eq!(parse_float_or_inf("-1e999"), Some(f64::NEG_INFINITY));
        for word in [
            "add", "1e999", "-1e999", "+nan", "-NaN", "", "--1", "1..2", "_1", "1_", "1__0",
            "1_.5", "1._5", "0x10", "0x", "0xp1", "0x1p", "0b1", "1e", "e1", ".", "+", "1e+",
            "0x1p1_", "infinit",
        ] {
            assert_eq!(parse_float(word), None, "{word}");
        }
    }
}
