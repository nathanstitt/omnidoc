//! Case mapping of names and keywords in the document formats: each
//! character by its Unicode simple (one to one) mapping.
//!
//! `str::to_lowercase` and `str::to_uppercase` use the full mappings, so a
//! character can become two (`ß` to `SS`), and they apply the final sigma
//! rule. These functions keep the length in characters, so that a name
//! that the readers compare maps the same way in each place.

use crate::case_fold_table::SIMPLE_FOLD;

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

/// The Unicode simple case folding of one character (CaseFolding.txt,
/// status C and S).
fn simple_fold(c: char) -> char {
    if c.is_ascii() {
        return c.to_ascii_lowercase();
    }
    SIMPLE_FOLD
        .binary_search_by_key(&c, |&(from, _)| from)
        .map_or(c, |i| SIMPLE_FOLD[i].1)
}

/// Equal when each pair of characters has the same Unicode simple case
/// folding: `ſ` (U+017F) is `s`, the Kelvin sign (U+212A) is `k` and `ς`
/// is `σ`; `İ` (U+0130), which has only a full folding, is only itself.
pub fn equal_fold(a: &str, b: &str) -> bool {
    if a.is_ascii() && b.is_ascii() {
        return a.eq_ignore_ascii_case(b);
    }
    let (mut x, mut y) = (a.chars(), b.chars());
    loop {
        match (x.next(), y.next()) {
            (None, None) => return true,
            (Some(p), Some(q)) if p == q || simple_fold(p) == simple_fold(q) => {}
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

    // Unicode simple case folding (CaseFolding.txt, status C and S): two
    // strings are equal when each pair of characters folds to the same
    // character.
    #[test]
    fn equal_fold_is_simple_case_folding() {
        // U+0130 has only a full (F) and a Turkic (T) folding, so its simple
        // folding is itself: it does not match `i` or `I`.
        assert!(!equal_fold("\u{130}", "i") && !equal_fold("i", "\u{130}"));
        assert!(!equal_fold("\u{130}", "I"));
        // Final sigma folds to sigma.
        assert!(equal_fold("\u{3C2}", "\u{3C3}") && equal_fold("\u{3C2}", "\u{3A3}"));
        assert!(equal_fold("\u{3A3}\u{3C3}\u{3C2}", "\u{3C3}\u{3C3}\u{3C3}"));
        // Status S: capital sharp s folds to sharp s; U+1FD3 to U+0390.
        assert!(equal_fold("\u{1E9E}", "\u{DF}") && !equal_fold("\u{DF}", "ss"));
        assert!(equal_fold("\u{1FD3}", "\u{390}"));
        // Symbols that fold to letters, and Cherokee (lower to upper).
        assert!(equal_fold("\u{3D0}", "\u{392}") && equal_fold("\u{3D1}", "\u{398}"));
        assert!(equal_fold("\u{2126}", "\u{3C9}") && equal_fold("\u{212B}", "\u{E5}"));
        assert!(equal_fold("\u{AB70}", "\u{13A0}"));
        assert!(equal_fold("\u{10400}", "\u{10428}"));
        // A character with no folding matches only itself.
        assert!(equal_fold("\u{4E00}", "\u{4E00}") && !equal_fold("\u{4E00}", "\u{4E01}"));
    }
}
