//! Case mapping of names and keywords in the document formats: each
//! character by its Unicode simple (one to one) mapping.
//!
//! `str::to_lowercase` and `str::to_uppercase` use the full mappings, so a
//! character can become two (`ß` to `SS`), and they apply the final sigma
//! rule. These functions keep the length in characters, so that a name
//! that the readers compare maps the same way in each place.

/// The simple lower case of one character.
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

/// Each character by its simple lower case, with no final sigma rule.
pub fn to_lower(s: &str) -> String {
    if s.bytes().all(|c| !c.is_ascii_uppercase() && c.is_ascii()) {
        return s.to_string();
    }
    s.chars().map(lower_char).collect()
}

/// Each character by its simple upper case. A character whose only upper
/// case is longer than one character stays.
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

/// Equal when each pair of characters has the same simple lower case, or
/// folds to the same ASCII letter: `ſ` (U+017F) is `s` and the Kelvin sign
/// (U+212A) is `k`.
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn case_mapping() {
        assert_eq!(to_lower("AbC-1"), "abc-1");
        assert_eq!(to_lower("\u{130}X"), "ix");
        // No final sigma rule.
        assert_eq!(to_lower("\u{39F}\u{3A3}"), "\u{3BF}\u{3C3}");
        assert_eq!(to_upper("a\u{DF}"), "A\u{DF}");
        assert!(equal_fold("None", "nONE") && !equal_fold("none", "non"));
        assert!(equal_fold("in\u{17F}et", "inset") && equal_fold("\u{212A}", "k"));
        assert!(equal_fold("\u{C9}", "\u{E9}") && !equal_fold("a", "\u{E1}"));
    }
}
