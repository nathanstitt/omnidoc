//! Go standard library behaviour that the port must reproduce and that the
//! Rust standard library does differently: number syntax and case mapping.
//! It is used where a Go function decides what the input means, so that the
//! same input gives the same result.

pub mod path;

/// Go `strconv.ParseFloat(word, 64)`: a word is a number if this accepts it.
///
/// The Go syntax has forms that `f64::from_str` does not have (underscores
/// between digits, hexadecimal floats with a `p` exponent) and the reverse (a
/// sign on `nan`). A value that overflows is a range error in Go, so such a
/// word is an operator.
pub fn parse_float(word: &str) -> Option<f64> {
    parse_float_impl(word, false)
}

/// Go `strconv.ParseFloat(word, 64)` where the caller keeps the value of a
/// range error: a word that overflows gives ±Inf, as in Go. `None` for a
/// syntax error.
pub fn parse_float_lossy(word: &str) -> Option<f64> {
    parse_float_impl(word, true)
}

fn parse_float_impl(word: &str, keep_overflow: bool) -> Option<f64> {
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
        // Go `math.NaN()`: the payload is 1, not the 0 of `f64::NAN`.
        return Some(f64::from_bits(0x7FF8_0000_0000_0001));
    }
    // The prefix needs one byte after it (Go: `i+2 < len(s)`).
    let hex =
        body.len() > 2 && body.as_bytes()[0] == b'0' && matches!(body.as_bytes()[1], b'x' | b'X');
    if !underscores_ok(body, hex) {
        return None;
    }
    let digits: String = body.chars().filter(|&c| c != '_').collect();
    let value = if hex {
        parse_hex_float(&digits[2..])?
    } else {
        parse_decimal_float(&digits)?
    };
    (keep_overflow || value.is_finite()).then(|| signed(value))
}

/// Go `underscoreOK`: an underscore must be between two digits (the base
/// prefix counts as a digit).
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
/// optional exponent. `f64::from_str` has the same grammar and is correctly
/// rounded, as Go is.
fn parse_decimal_float(s: &str) -> Option<f64> {
    let (mantissa, exponent) = match s.find(['e', 'E']) {
        Some(i) => (&s[..i], Some(&s[i + 1..])),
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
/// or less, which is each value that a program has a reason to write.
fn parse_hex_float(s: &str) -> Option<f64> {
    let p = s.find(['p', 'P'])?;
    let (mantissa, exponent) = (&s[..p], &s[p + 1..]);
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

/// Go `strconv.Atoi`: an optional sign, then decimal digits. `None` for other
/// text and for a value out of the range of `i64`.
pub fn atoi(s: &str) -> Option<i64> {
    let digits = s.strip_prefix(['+', '-']).unwrap_or(s);
    if digits.is_empty() || !digits.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

/// Go `strconv.Atoi` with the value that Go gives with its error: 0 for a
/// syntax error, and the nearest limit of `i64` for a value out of range.
/// The flag is true when Go gives no error.
pub fn atoi_go(s: &str) -> (i64, bool) {
    let digits = s.strip_prefix(['+', '-']).unwrap_or(s);
    if digits.is_empty() || !digits.bytes().all(|c| c.is_ascii_digit()) {
        return (0, false);
    }
    match s.parse() {
        Ok(v) => (v, true),
        Err(_) if s.starts_with('-') => (i64::MIN, false),
        Err(_) => (i64::MAX, false),
    }
}

/// Go `unicode.ToLower` for one character: the simple (one to one) mapping.
fn lower_char(c: char) -> char {
    if c.is_ascii() {
        return c.to_ascii_lowercase();
    }
    let mut it = c.to_lowercase();
    match (it.next(), it.next()) {
        (Some(l), None) => l,
        // U+0130 is the one character with a longer mapping; its simple
        // mapping is `i`.
        _ => 'i',
    }
}

/// Go `strings.ToLower`: each character by its simple mapping. (Rust
/// `str::to_lowercase` uses the full mappings and the final sigma rule.)
pub fn to_lower(s: &str) -> String {
    if s.bytes().all(|c| !c.is_ascii_uppercase() && c.is_ascii()) {
        return s.to_string();
    }
    s.chars().map(lower_char).collect()
}

/// Go `strings.ToUpper`: each character by its simple mapping. A
/// character whose only upper case is longer than one character stays.
pub fn to_upper(s: &str) -> String {
    if s.is_ascii() {
        return s.to_ascii_uppercase();
    }
    s.chars()
        .map(|c| {
            let mut it = c.to_uppercase();
            match (it.next(), it.next()) {
                (Some(u), None) => u,
                _ => c,
            }
        })
        .collect()
}

/// Go `strings.EqualFold`: equal under simple Unicode case folding. With an
/// ASCII string, `s` (U+017F) and `k` (U+212A) are the only non-ASCII
/// characters that fold to an ASCII letter.
pub fn equal_fold(a: &str, b: &str) -> bool {
    if a.is_ascii() && b.is_ascii() {
        return a.eq_ignore_ascii_case(b);
    }
    let fold = |c: char| match c {
        '\u{17F}' => 's',
        '\u{212A}' => 'k',
        _ => lower_char(c),
    };
    let (mut x, mut y) = (a.chars(), b.chars());
    loop {
        match (x.next(), y.next()) {
            (None, None) => return true,
            (Some(p), Some(q)) if p == q || fold(p) == fold(q) => {}
            _ => return false,
        }
    }
}

/// Go `strconv.FormatFloat(f, 'f', -1, 64)`: the shortest digits, with no
/// exponent.
pub fn format_f(f: f64) -> String {
    if f.is_nan() {
        return "NaN".into();
    }
    if f.is_infinite() {
        return if f > 0.0 { "+Inf" } else { "-Inf" }.into();
    }
    format!("{f}")
}

/// Go `%g` (`strconv.FormatFloat(f, 'g', -1, 64)`): the shortest digits,
/// with an exponent when it is below -4 or 6 and above.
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

/// The text of an error and of each error in its `source()` chain, joined
/// with ": " (`a: b: c`), as Go prints an error wrapped with `%w`. Use it
/// where an error value goes into a log message or another text.
pub struct ErrorChain<'a>(pub &'a (dyn std::error::Error + 'a));

impl std::fmt::Display for ErrorChain<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)?;
        let mut cause = self.0.source();
        while let Some(e) = cause {
            write!(f, ": {e}")?;
            cause = e.source();
        }
        Ok(())
    }
}

/// Go `strconv.Quote` (the `%q` verb) for a valid UTF-8 string. Go
/// escapes each character that `unicode.IsPrint` rejects; this port escapes
/// the control characters, the separators other than the space, and the
/// unassigned and private-use code points that Rust can tell apart, which
/// is the same set for the text omnidoc quotes.
pub fn quote(s: &str) -> String {
    quote_bytes(s.as_bytes())
}

/// Go `strconv.Quote` of a Go string, which can hold bytes that are not
/// UTF-8: each such byte is written as `\xNN`.
pub fn quote_bytes(s: &[u8]) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for chunk in s.utf8_chunks() {
        quote_chars(&mut out, chunk.valid());
        for b in chunk.invalid() {
            let _ = write!(out, "\\x{b:02x}");
        }
    }
    out.push('"');
    out
}

fn quote_chars(out: &mut String, s: &str) {
    use std::fmt::Write;
    for c in s.chars() {
        match c {
            '\x07' => out.push_str("\\a"),
            '\x08' => out.push_str("\\b"),
            '\x0c' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\x0b' => out.push_str("\\v"),
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            c if (c as u32) < 0x20 || c == '\x7f' => {
                let _ = write!(out, "\\x{:02x}", c as u32);
            }
            c if !is_print(c) => {
                if (c as u32) < 0x10000 {
                    let _ = write!(out, "\\u{:04x}", c as u32);
                } else {
                    let _ = write!(out, "\\U{:08x}", c as u32);
                }
            }
            c => out.push(c),
        }
    }
}

fn is_print(c: char) -> bool {
    let u = c as u32;
    !(c.is_control()
        || (c.is_whitespace() && c != ' ')
        || (0xE000..=0xF8FF).contains(&u)
        || (0xF0000..).contains(&u)
        || (0xFDD0..=0xFDEF).contains(&u)
        || u & 0xFFFE == 0xFFFE
        || matches!(u, 0xAD | 0x200B..=0x200F | 0x2028..=0x202E | 0x2060..=0x206F | 0xFEFF))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_g_as_go() {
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
    fn quote_as_go() {
        assert_eq!(quote("a\"b\\c"), r#""a\"b\\c""#);
        assert_eq!(quote("\x05Summary\n"), r#""\x05Summary\n""#);
        assert_eq!(quote("Ünïcode \u{fffd}"), "\"Ünïcode \u{fffd}\"");
        assert_eq!(quote("\u{200b}\u{e000}"), r#""\u200b\ue000""#);
        assert_eq!(
            quote_bytes(b"a\xf1l\x8c\xbc\xc3\xbc"),
            r#""a\xf1l\x8c\xbcü""#
        );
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
        assert!(parse_float("NaN").unwrap().is_nan());
        for word in [
            "add", "1e999", "-1e999", "+nan", "-NaN", "", "--1", "1..2", "_1", "1_", "1__0",
            "1_.5", "1._5", "0x10", "0x", "0xp1", "0x1p", "0b1", "1e", "e1", ".", "+", "1e+",
            "0x1p1_", "infinit",
        ] {
            assert_eq!(parse_float(word), None, "{word}");
        }
    }

    #[test]
    fn integers() {
        assert_eq!(atoi("42"), Some(42));
        assert_eq!(atoi("+7"), Some(7));
        assert_eq!(atoi("-7"), Some(-7));
        assert_eq!(atoi("-9223372036854775808"), Some(i64::MIN));
        for bad in [
            "",
            "+",
            "-",
            "1_0",
            " 1",
            "1 ",
            "0x1",
            "9223372036854775808",
            "1.0",
            "--1",
        ] {
            assert_eq!(atoi(bad), None, "{bad}");
        }
    }

    #[test]
    fn case_mapping() {
        assert_eq!(to_lower("AbC-1"), "abc-1");
        assert_eq!(to_lower("\u{130}X"), "ix");
        // Go has no final sigma rule.
        assert_eq!(to_lower("\u{39F}\u{3A3}"), "\u{3BF}\u{3C3}");
        assert!(equal_fold("None", "nONE") && !equal_fold("none", "non"));
        assert!(equal_fold("in\u{17F}et", "inset") && equal_fold("\u{212A}", "k"));
        assert!(equal_fold("\u{C9}", "\u{E9}") && !equal_fold("a", "\u{E1}"));
    }

    #[test]
    fn error_chain_joins_the_sources() {
        #[derive(Debug)]
        struct Wrap(&'static str, Option<Box<Wrap>>);
        impl std::fmt::Display for Wrap {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(self.0)
            }
        }
        impl std::error::Error for Wrap {
            fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
                self.1.as_deref().map(|e| e as _)
            }
        }
        let e = Wrap(
            "a",
            Some(Box::new(Wrap("b", Some(Box::new(Wrap("c", None)))))),
        );
        assert_eq!(ErrorChain(&e).to_string(), "a: b: c");
        assert_eq!(ErrorChain(&Wrap("c", None)).to_string(), "c");
    }
}
