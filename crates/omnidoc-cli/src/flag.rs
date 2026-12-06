//! The part of Go `flag` that the command line uses: a set of flags with
//! the Go syntax, the Go error text and the Go `PrintDefaults` layout.
//!
//! A flag is `-name` or `--name`; a value is `-name=value`, or the next
//! argument for a flag that is not a bool. `--` stops the flags. The first
//! argument that is not a flag stops them too.

use std::collections::BTreeSet;
use std::io::Write;

use omnidoc_xml::number::format_g;

#[derive(Clone, Debug, PartialEq)]
enum Value {
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    /// Go `stringList` of the command: each use appends the items of a
    /// comma-separated list, trimmed, without empty items.
    List(Vec<String>),
}

impl Value {
    /// Go `Value.String`.
    fn text(&self) -> String {
        match self {
            Value::Bool(b) => b.to_string(),
            Value::Int(i) => i.to_string(),
            Value::Float(f) => format_g(*f),
            Value::Str(s) => s.clone(),
            Value::List(l) => l.join(","),
        }
    }

    /// The `String` of the zero value of the type (Go `isZeroValue`).
    fn zero_text(&self) -> &'static str {
        match self {
            Value::Bool(_) => "false",
            Value::Int(_) | Value::Float(_) => "0",
            Value::Str(_) | Value::List(_) => "",
        }
    }

    /// Go `Value.Set`; the error is the text after the colon.
    fn set(&mut self, s: &str) -> Result<(), &'static str> {
        match self {
            Value::Bool(b) => *b = parse_bool(s).ok_or(PARSE_ERROR)?,
            Value::Int(i) => *i = parse_int(s)?,
            Value::Float(f) => *f = parse_float(s)?,
            Value::Str(v) => *v = s.to_string(),
            Value::List(l) => l.extend(
                s.split(',')
                    .map(str::trim)
                    .filter(|p| !p.is_empty())
                    .map(String::from),
            ),
        }
        Ok(())
    }
}

const PARSE_ERROR: &str = "parse error";
const RANGE_ERROR: &str = "value out of range";

/// Go `strconv.ParseBool`.
fn parse_bool(s: &str) -> Option<bool> {
    match s {
        "1" | "t" | "T" | "TRUE" | "true" | "True" => Some(true),
        "0" | "f" | "F" | "FALSE" | "false" | "False" => Some(false),
        _ => None,
    }
}

/// Go `strconv.ParseInt(s, 0, 64)`, with the error of Go `numError`.
pub(crate) fn parse_int(s: &str) -> Result<i64, &'static str> {
    let (negative, body) = match s.as_bytes().first() {
        Some(b'+') => (false, &s[1..]),
        Some(b'-') => (true, &s[1..]),
        _ => (false, s),
    };
    let magnitude = parse_uint(body)?;
    let limit = 1u64 << 63;
    match (negative, magnitude) {
        (false, m) if m >= limit => Err(RANGE_ERROR),
        (true, m) if m > limit => Err(RANGE_ERROR),
        (true, m) => Ok(0i64.wrapping_sub_unsigned(m)),
        (false, m) => Ok(m as i64),
    }
}

/// Go `strconv.ParseUint(s, 0, 64)`: a base prefix (`0b`, `0o`, `0x`, or a
/// leading `0` for octal) and underscores between digits.
fn parse_uint(s: &str) -> Result<u64, &'static str> {
    let b = s.as_bytes();
    if b.is_empty() {
        return Err(PARSE_ERROR);
    }
    let (base, digits): (u64, &[u8]) = if b[0] == b'0' {
        match b.get(1).map(u8::to_ascii_lowercase) {
            Some(b'b') if b.len() >= 3 => (2, &b[2..]),
            Some(b'o') if b.len() >= 3 => (8, &b[2..]),
            Some(b'x') if b.len() >= 3 => (16, &b[2..]),
            _ => (8, &b[1..]),
        }
    } else {
        (10, b)
    };
    let mut n: u64 = 0;
    let mut underscores = false;
    for &c in digits {
        if c == b'_' {
            underscores = true;
            continue;
        }
        let d = match (c as char).to_digit(36) {
            Some(d) if u64::from(d) < base => u64::from(d),
            _ => return Err(PARSE_ERROR),
        };
        n = n
            .checked_mul(base)
            .and_then(|n| n.checked_add(d))
            .ok_or(RANGE_ERROR)?;
    }
    if underscores && !underscore_ok(s) {
        return Err(PARSE_ERROR);
    }
    Ok(n)
}

/// Go `underscoreOK` (the text has no sign here).
fn underscore_ok(s: &str) -> bool {
    let b = s.as_bytes();
    let (mut i, mut saw, mut hex) = (0, b'^', false);
    if b.len() >= 2 && b[0] == b'0' && matches!(b[1].to_ascii_lowercase(), b'b' | b'o' | b'x') {
        (i, saw, hex) = (2, b'0', b[1].eq_ignore_ascii_case(&b'x'));
    }
    for &c in &b[i..] {
        if c.is_ascii_digit() || (hex && c.is_ascii_hexdigit()) {
            saw = b'0';
        } else if c == b'_' {
            if saw != b'0' {
                return false;
            }
            saw = b'_';
        } else {
            if saw == b'_' {
                return false;
            }
            saw = b'!';
        }
    }
    saw != b'_'
}

/// A float in the grammar of [`omnidoc_xml::number::parse_float`], with
/// the error text of the flag set.
fn parse_float(s: &str) -> Result<f64, &'static str> {
    use omnidoc_xml::number;
    match (number::parse_float(s), number::parse_float_or_inf(s)) {
        (Some(v), _) => Ok(v),
        (None, Some(_)) => Err(RANGE_ERROR),
        (None, None) => Err(PARSE_ERROR),
    }
}

struct Flag {
    name: &'static str,
    usage: &'static str,
    value: Value,
    /// Go `DefValue`.
    default: String,
}

/// Why a parse stopped.
#[derive(Debug, PartialEq)]
pub(crate) enum ParseError {
    /// `-h` or `-help` (Go `ErrHelp`): the usage is written.
    Help,
    /// The Go error text; it and the usage are written.
    Failed(String),
}

/// Go `flag.FlagSet` with `ContinueOnError`. The usage is `head`, then
/// the defaults.
pub(crate) struct FlagSet {
    flags: Vec<Flag>,
    head: String,
    set: BTreeSet<&'static str>,
    args: Vec<String>,
}

impl FlagSet {
    pub(crate) fn new(head: impl Into<String>) -> FlagSet {
        FlagSet {
            flags: Vec::new(),
            head: head.into(),
            set: BTreeSet::new(),
            args: Vec::new(),
        }
    }

    fn define(&mut self, name: &'static str, value: Value, usage: &'static str) {
        let default = value.text();
        self.flags.push(Flag {
            name,
            usage,
            value,
            default,
        });
        self.flags.sort_by_key(|f| f.name);
    }

    pub(crate) fn bool(&mut self, name: &'static str, value: bool, usage: &'static str) {
        self.define(name, Value::Bool(value), usage);
    }

    pub(crate) fn int(&mut self, name: &'static str, value: i64, usage: &'static str) {
        self.define(name, Value::Int(value), usage);
    }

    pub(crate) fn float(&mut self, name: &'static str, value: f64, usage: &'static str) {
        self.define(name, Value::Float(value), usage);
    }

    pub(crate) fn string(&mut self, name: &'static str, value: &str, usage: &'static str) {
        self.define(name, Value::Str(value.to_string()), usage);
    }

    pub(crate) fn list(&mut self, name: &'static str, usage: &'static str) {
        self.define(name, Value::List(Vec::new()), usage);
    }

    fn value(&self, name: &str) -> &Value {
        match self.flags.iter().find(|f| f.name == name) {
            Some(f) => &f.value,
            None => panic!("flag -{name} is not defined"),
        }
    }

    pub(crate) fn get_bool(&self, name: &str) -> bool {
        match self.value(name) {
            Value::Bool(b) => *b,
            v => panic!("flag -{name} is not a bool: {v:?}"),
        }
    }

    pub(crate) fn get_int(&self, name: &str) -> i64 {
        match self.value(name) {
            Value::Int(i) => *i,
            v => panic!("flag -{name} is not an int: {v:?}"),
        }
    }

    pub(crate) fn get_float(&self, name: &str) -> f64 {
        match self.value(name) {
            Value::Float(f) => *f,
            v => panic!("flag -{name} is not a float: {v:?}"),
        }
    }

    pub(crate) fn get_str(&self, name: &str) -> &str {
        match self.value(name) {
            Value::Str(s) => s,
            v => panic!("flag -{name} is not a string: {v:?}"),
        }
    }

    pub(crate) fn get_list(&self, name: &str) -> &[String] {
        match self.value(name) {
            Value::List(l) => l,
            v => panic!("flag -{name} is not a list: {v:?}"),
        }
    }

    /// Go `Visit`: whether the parse set the flag.
    pub(crate) fn is_set(&self, name: &str) -> bool {
        self.set.contains(name)
    }

    /// The arguments after the flags (Go `Args`).
    pub(crate) fn args(&self) -> &[String] {
        &self.args
    }

    /// Go `Usage` of the command: the head, then `PrintDefaults`.
    pub(crate) fn usage(&self, w: &mut dyn Write) {
        let _ = w.write_all(self.head.as_bytes());
        for f in &self.flags {
            let mut b = format!("  -{}", f.name);
            let (name, usage) = unquote_usage(f);
            if !name.is_empty() {
                b.push(' ');
                b.push_str(&name);
            }
            // A bool flag of one letter has its usage on the same line.
            b.push_str(if b.len() <= 4 { "\t" } else { "\n    \t" });
            b.push_str(&usage.replace('\n', "\n    \t"));
            if f.default != f.value.zero_text() {
                if matches!(f.value, Value::Str(_)) {
                    b.push_str(&format!(" (default {:?})", f.default));
                } else {
                    b.push_str(&format!(" (default {})", f.default));
                }
            }
            let _ = writeln!(w, "{b}");
        }
    }

    /// Go `failf`: the message and the usage to `w`.
    fn fail(&self, w: &mut dyn Write, msg: String) -> ParseError {
        let _ = writeln!(w, "{msg}");
        self.usage(w);
        ParseError::Failed(msg)
    }

    /// Go `Parse`. Errors and the usage go to `w`.
    pub(crate) fn parse(&mut self, args: Vec<String>, w: &mut dyn Write) -> Result<(), ParseError> {
        let mut rest = args.into_iter().peekable();
        while let Some(s) = rest.peek() {
            if s.len() < 2 || !s.starts_with('-') {
                break;
            }
            let s = rest.next().unwrap_or_default();
            let minuses = if s.as_bytes()[1] == b'-' {
                if s.len() == 2 {
                    break;
                }
                2
            } else {
                1
            };
            let mut name = &s[minuses..];
            if name.is_empty() || name.starts_with(['-', '=']) {
                return Err(self.fail(w, format!("bad flag syntax: {s}")));
            }
            let mut value = None;
            if let Some(eq) = name.as_bytes()[1..].iter().position(|&c| c == b'=') {
                value = Some(&name[eq + 2..]);
                name = &name[..eq + 1];
            }
            let Some(at) = self.flags.iter().position(|f| f.name == name) else {
                if name == "help" || name == "h" {
                    self.usage(w);
                    return Err(ParseError::Help);
                }
                return Err(self.fail(w, format!("flag provided but not defined: -{name}")));
            };
            let flag_name = self.flags[at].name;
            if matches!(self.flags[at].value, Value::Bool(_)) {
                if let Err(e) = self.flags[at].value.set(value.unwrap_or("true")) {
                    let v = value.unwrap_or_default();
                    return Err(
                        self.fail(w, format!("invalid boolean value {v:?} for -{name}: {e}"))
                    );
                }
            } else {
                let next;
                let value = match value {
                    Some(v) => v,
                    None => match rest.next() {
                        Some(v) => {
                            next = v;
                            &next
                        }
                        None => {
                            return Err(self.fail(w, format!("flag needs an argument: -{name}")))
                        }
                    },
                };
                if let Err(e) = self.flags[at].value.set(value) {
                    let msg = format!("invalid value {value:?} for flag -{name}: {e}");
                    return Err(self.fail(w, msg));
                }
            }
            self.set.insert(flag_name);
        }
        self.args = rest.collect();
        Ok(())
    }
}

/// Go `UnquoteUsage`: a name in back quotes in the usage, else the name of
/// the type.
fn unquote_usage(f: &Flag) -> (String, String) {
    let usage = f.usage;
    if let Some(i) = usage.find('`') {
        if let Some(j) = usage[i + 1..].find('`') {
            let name = &usage[i + 1..i + 1 + j];
            return (
                name.to_string(),
                format!("{}{name}{}", &usage[..i], &usage[i + 2 + j..]),
            );
        }
    }
    let name = match f.value {
        Value::Bool(_) => "",
        Value::Int(_) => "int",
        Value::Float(_) => "float",
        Value::Str(_) => "string",
        Value::List(_) => "value",
    };
    (name.to_string(), usage.to_string())
}

/// Go `reorderArgs`: the flags first, then the other arguments, so that a
/// positional argument can come before the flags. `value_flags` are the
/// flags that take the next argument as their value. A bare `-` (stdout)
/// is not a flag.
pub(crate) fn reorder_args(args: &[String], value_flags: &[&str]) -> Vec<String> {
    let (mut flags, mut positional) = (Vec::new(), Vec::new());
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if a.len() > 1 && a.starts_with('-') {
            flags.push(a.clone());
            if value_flags.contains(&a.as_str()) {
                flags.extend(it.next().cloned());
            }
            continue;
        }
        positional.push(a.clone());
    }
    flags.extend(positional);
    flags
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ints() {
        let cases: &[(&str, Result<i64, &str>)] = &[
            ("0", Ok(0)),
            ("010", Ok(8)),
            ("0x1F", Ok(31)),
            ("0X1f", Ok(31)),
            ("0b101", Ok(5)),
            ("0o17", Ok(15)),
            ("1_000", Ok(1000)),
            ("0x_1", Ok(1)),
            ("-9223372036854775808", Ok(i64::MIN)),
            ("9223372036854775807", Ok(i64::MAX)),
            ("9223372036854775808", Err(RANGE_ERROR)),
            ("-9223372036854775809", Err(RANGE_ERROR)),
            ("18446744073709551616", Err(RANGE_ERROR)),
            ("99999999999999999999x", Err(RANGE_ERROR)),
            ("", Err(PARSE_ERROR)),
            ("-", Err(PARSE_ERROR)),
            ("0x", Err(PARSE_ERROR)),
            ("0b", Err(PARSE_ERROR)),
            ("0o", Err(PARSE_ERROR)),
            ("0b2", Err(PARSE_ERROR)),
            ("08", Err(PARSE_ERROR)),
            ("1__0", Err(PARSE_ERROR)),
            ("1_", Err(PARSE_ERROR)),
            ("_1", Err(PARSE_ERROR)),
            ("1e3", Err(PARSE_ERROR)),
            (" 1", Err(PARSE_ERROR)),
        ];
        for (s, want) in cases {
            assert_eq!(parse_int(s), *want, "{s}");
        }
    }

    #[test]
    fn bools_and_floats() {
        assert_eq!(parse_bool("T"), Some(true));
        assert_eq!(parse_bool("1"), Some(true));
        assert_eq!(parse_bool("0"), Some(false));
        assert_eq!(Value::Float(1e21).text(), "1e+21");
        assert_eq!(Value::Float(-1.0).text(), "-1");
        assert_eq!(parse_bool("tRUE"), None);
        assert_eq!(parse_float("1e400"), Err(RANGE_ERROR));
        assert_eq!(parse_float("x"), Err(PARSE_ERROR));
        assert_eq!(parse_float("0x1p-2"), Ok(0.25));
    }

    #[test]
    fn usage_names() {
        let f = Flag {
            name: "n",
            usage: "a `file` to read",
            value: Value::Str(String::new()),
            default: String::new(),
        };
        assert_eq!(
            unquote_usage(&f),
            ("file".to_string(), "a file to read".to_string())
        );
        let f = Flag {
            usage: "one ` quote",
            ..f
        };
        assert_eq!(
            unquote_usage(&f),
            ("string".to_string(), "one ` quote".to_string())
        );
    }

    #[test]
    fn usage_layout() {
        let mut fs = FlagSet::new("head\n");
        fs.bool("x", false, "one letter");
        fs.bool("long", true, "two\nlines");
        fs.string("s", "a\"b", "a `path` to read");
        fs.float("f", 0.5, "float");
        fs.int("n", 0, "zero");
        fs.list("l", "list");
        let mut out = Vec::new();
        fs.usage(&mut out);
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "head\n  -f float\n    \tfloat (default 0.5)\n  -l value\n    \tlist\n  -long\n    \ttwo\n    \tlines (default true)\n  -n int\n    \tzero\n  -s path\n    \ta path to read (default \"a\\\"b\")\n  -x\tone letter\n"
        );
    }

    #[test]
    fn reorder() {
        let args: Vec<String> = ["in", "-x", "--out", "o", "-", "--n=1", "--out"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert_eq!(
            reorder_args(&args, &["--out"]),
            ["-x", "--out", "o", "--n=1", "--out", "in", "-"]
        );
    }
}
