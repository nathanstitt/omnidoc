//! `var()` substitution (CSS Variables 1). Port of Go `varsubst.go`.

use std::collections::HashSet;

use crate::customprop::{is_custom_property, CustomProps};

/// The limit of nested references. A value above it is invalid.
const MAX_DEPTH: usize = 32;

/// Reports whether a value has a `var(` in it, in each case.
pub(crate) fn contains_var(value: &str) -> bool {
    value.as_bytes().windows(4).any(is_var_open)
}

fn is_var_open(w: &[u8]) -> bool {
    w.len() >= 4 && w[..3].eq_ignore_ascii_case(b"var") && w[3] == b'('
}

/// The value with each `var()` replaced. `None` if the value is invalid at
/// computed-value time: a reference to a property that is not declared and
/// has no fallback, a cycle, or a `var(` with no end.
pub(crate) fn substitute_vars(value: &str, props: &CustomProps) -> Option<String> {
    if !contains_var(value) {
        return Some(value.to_string());
    }
    substitute(value, props, &mut HashSet::new(), 0)
}

fn substitute(
    value: &str,
    props: &CustomProps,
    active: &mut HashSet<String>,
    depth: usize,
) -> Option<String> {
    if depth > MAX_DEPTH {
        return None;
    }
    let mut out = String::new();
    let mut i = 0;
    loop {
        let Some(start) = index_var_func(&value[i..]) else {
            out.push_str(&value[i..]);
            return Some(out);
        };
        let start = start + i;
        out.push_str(&value[i..start]);
        let open = start + "var(".len();
        let end = match_paren(value, open)?;
        out.push_str(&resolve_var_ref(&value[open..end], props, active, depth)?);
        i = end + 1;
    }
}

/// The arguments of one `var()`: a name and an optional fallback.
fn resolve_var_ref(
    args: &str,
    props: &CustomProps,
    active: &mut HashSet<String>,
    depth: usize,
) -> Option<String> {
    let (name, fallback) = split_var_args(args);
    let name = name.trim();
    if !is_custom_property(name) || active.contains(name) {
        return None;
    }
    if let Some(raw) = props.get(name) {
        // A property that is declared as empty text gives nothing; its
        // fallback is not used.
        if raw.is_empty() {
            return Some(String::new());
        }
        active.insert(name.to_string());
        let out = substitute(raw, props, active, depth + 1);
        active.remove(name);
        return out;
    }
    substitute(fallback?, props, active, depth + 1)
}

/// Splits at the first comma that is not in parentheses and not in quotes.
fn split_var_args(args: &str) -> (&str, Option<&str>) {
    let b = args.as_bytes();
    let (mut depth, mut quote) = (0i64, 0u8);
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if quote != 0 {
            (i, quote) = scan_quoted(i, c, quote);
        } else {
            match c {
                b'"' | b'\'' => quote = c,
                b'(' => depth += 1,
                b')' => depth -= 1,
                b',' if depth == 0 => return (&args[..i], Some(args[i + 1..].trim())),
                _ => {}
            }
        }
        i += 1;
    }
    (args, None)
}

/// One byte in a quoted string: a backslash skips the next byte, the quote
/// closes the string.
fn scan_quoted(i: usize, c: u8, quote: u8) -> (usize, u8) {
    match c {
        b'\\' => (i + 1, quote),
        _ if c == quote => (i, 0),
        _ => (i, quote),
    }
}

/// The index of the first `var(` that is not in quotes.
fn index_var_func(s: &str) -> Option<usize> {
    let b = s.as_bytes();
    let mut quote = 0u8;
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if quote != 0 {
            (i, quote) = scan_quoted(i, c, quote);
        } else if c == b'"' || c == b'\'' {
            quote = c;
        } else if is_var_open(&b[i..]) {
            return Some(i);
        }
        i += 1;
    }
    None
}

/// The index of the `)` that closes the parenthesis whose content starts at
/// `open`. Quotes and nested parentheses are skipped.
pub(crate) fn match_paren(s: &str, open: usize) -> Option<usize> {
    let b = s.as_bytes();
    let (mut depth, mut quote) = (0u32, 0u8);
    let mut i = open;
    while i < b.len() {
        let c = b[i];
        if quote != 0 {
            (i, quote) = scan_quoted(i, c, quote);
        } else {
            match c {
                b'"' | b'\'' => quote = c,
                b'(' => depth += 1,
                b')' if depth == 0 => return Some(i),
                b')' => depth -= 1,
                _ => {}
            }
        }
        i += 1;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn props(pairs: &[(&str, &str)]) -> CustomProps {
        let mut p = CustomProps::default();
        for (k, v) in pairs {
            p.set(k, v);
        }
        p
    }

    // Go TestSubstituteVars*.
    #[test]
    fn substitution() {
        let p = props(&[
            ("--a", "1px"),
            ("--b", "var(--a) solid"),
            ("--empty", ""),
            ("--x", "var(--y)"),
            ("--y", "var(--x)"),
        ]);
        let sub = |v: &str| substitute_vars(v, &p);
        assert_eq!(sub("red"), Some("red".into()));
        assert_eq!(sub("VAR(--a) var( --b )"), Some("1px 1px solid".into()));
        assert_eq!(sub("var(--none, 2px)"), Some("2px".into()));
        assert_eq!(sub("var(--none, var(--a))"), Some("1px".into()));
        assert_eq!(sub("var(--none, a, b)"), Some("a, b".into()));
        assert_eq!(sub("x var(--empty, 9px) y"), Some("x  y".into()));
        assert_eq!(sub("var(--none)"), None);
        assert_eq!(sub("var(--x)"), None);
        assert_eq!(sub("var(a)"), None);
        assert_eq!(sub("var(--a"), None);
        // A `var(` in quotes is text.
        assert_eq!(sub("'var(--a)' var(--a)"), Some("'var(--a)' 1px".into()));
        assert_eq!(sub("var(--none, ')')"), Some("')'".into()));
    }

    #[test]
    fn depth_limit() {
        let mut p = CustomProps::default();
        for i in 0..40 {
            p.set(&format!("--v{i}"), &format!("var(--v{})", i + 1));
        }
        p.set("--v40", "end");
        assert_eq!(substitute_vars("var(--v0)", &p), None);
        assert_eq!(substitute_vars("var(--v10)", &p), Some("end".into()));
    }
}
