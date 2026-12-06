//! The CSS number and integer grammar (CSS Syntax 3 §4.3.12, "consume a
//! number").

/// The length in bytes of the number at the start of `s`: `[+-]? digits?
/// (. digits)? ([eE] [+-]? digits)?`, with a digit before or after the
/// point. 0 if `s` does not start with a number.
pub(crate) fn number_len(s: &[u8]) -> usize {
    let digits = |from: usize| {
        s[from.min(s.len())..]
            .iter()
            .take_while(|c| c.is_ascii_digit())
            .count()
    };
    let mut i = usize::from(matches!(s.first(), Some(b'+' | b'-')));
    let int = digits(i);
    i += int;
    if s.get(i) == Some(&b'.') {
        let frac = digits(i + 1);
        if frac > 0 {
            i += 1 + frac;
        } else if int == 0 {
            return 0;
        }
    } else if int == 0 {
        return 0;
    }
    if matches!(s.get(i), Some(b'e' | b'E')) {
        let sign = usize::from(matches!(s.get(i + 1), Some(b'+' | b'-')));
        let exp = digits(i + 1 + sign);
        if exp > 0 {
            i += 1 + sign + exp;
        }
    }
    i
}

/// `s` as a CSS number, if all of it is one and its value is finite.
pub fn parse_number(s: &str) -> Option<f64> {
    if s.is_empty() || number_len(s.as_bytes()) != s.len() {
        return None;
    }
    s.parse::<f64>().ok().filter(|v| v.is_finite())
}

/// `s` as a CSS integer (`[+-]? digits`), if all of it is one. A value out
/// of the range of `i64` is clamped to it (CSS Values 4 §5.2).
pub(crate) fn parse_integer(s: &str) -> Option<i64> {
    let digits = s.strip_prefix(['+', '-']).unwrap_or(s);
    if digits.is_empty() || !digits.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let negative = s.starts_with('-');
    let clamped = if negative { i64::MIN } else { i64::MAX };
    Some(s.strip_prefix('+').unwrap_or(s).parse().unwrap_or(clamped))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grammar() {
        for (s, len) in [
            ("1", 1),
            ("-1.5e+3px", 7),
            ("+.5", 3),
            ("1.", 1),
            ("1.2.3", 3),
            ("1e", 1),
            ("1e+", 1),
            ("2E-1", 4),
            (".", 0),
            ("-.", 0),
            ("+", 0),
            ("e1", 0),
        ] {
            assert_eq!(number_len(s.as_bytes()), len, "{s}");
        }
        assert_eq!(parse_number("-1.5e+3"), Some(-1500.0));
        assert_eq!(parse_number("1e999"), None);
        for bad in ["", "1_000", "0x1p3", "inf", "nan", "1.", " 1"] {
            assert_eq!(parse_number(bad), None, "{bad}");
        }
        assert_eq!(parse_integer("+12"), Some(12));
        assert_eq!(parse_integer("-0"), Some(0));
        assert_eq!(parse_integer("99999999999999999999"), Some(i64::MAX));
        assert_eq!(parse_integer("-9223372036854775808"), Some(i64::MIN));
        assert_eq!(parse_integer("-9223372036854775809"), Some(i64::MIN));
        for bad in ["", "+", "1.0", "1e2", "+-1", " 1"] {
            assert_eq!(parse_integer(bad), None, "{bad}");
        }
    }
}
