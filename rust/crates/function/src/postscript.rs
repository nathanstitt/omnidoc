use std::sync::Arc;

use omnidoc_pdf::{Document, Object};

use crate::{clamp, clamp_to_range, err, require_float_array, Error};

/// Type 4: a PostScript calculator program.
#[derive(Debug, Clone)]
pub struct PostScript {
    domain: Vec<f64>,
    range: Vec<f64>,
    program: Arc<[Token]>,
}

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Number(f64),
    Operator(Box<str>),
    /// A nested procedure `{ ... }`, the operand of `if` and `ifelse`.
    Procedure(Vec<Token>),
}

/// The words of the program text, before the braces are matched.
enum Word {
    Number(f64),
    Operator(Box<str>),
    LeftBrace,
    RightBrace,
}

impl PostScript {
    pub(crate) fn parse(doc: &Document, obj: &Object) -> Result<Self, Error> {
        let Object::Stream(stream) = doc.resolve(obj) else {
            return err("Type 4 must be a stream");
        };
        let dict = &stream.dict;
        let domain = require_float_array(doc, dict, "Domain")?;
        let range = require_float_array(doc, dict, "Range")?;
        if range.len() % 2 != 0 {
            return err("Type 4 /Range malformed");
        }
        let (data, _) = doc
            .decoded_stream(&stream)
            .map_err(|e| Error::stream("Type 4 decode stream", e))?;

        let words = tokenize(&data);
        let mut words = words.iter();
        if !matches!(words.next(), Some(Word::LeftBrace)) {
            return err("Type 4 parse: expected '{'");
        }
        let program = parse_block(&mut words)?;
        if words.next().is_some() {
            return err("Type 4 trailing tokens after program");
        }
        Ok(PostScript {
            domain,
            range,
            program: program.into(),
        })
    }

    pub(crate) fn num_outputs(&self) -> usize {
        self.range.len() / 2
    }

    pub(crate) fn eval(&self, input: &[f64]) -> Vec<f64> {
        let n = self.num_outputs();
        // The inputs, each clamped to its domain; a missing input is the low
        // end of its domain.
        let mut stack: Vec<f64> = self
            .domain
            .chunks_exact(2)
            .enumerate()
            .map(|(i, d)| clamp(input.get(i).copied().unwrap_or(d[0]), d[0], d[1]))
            .collect();
        // A program error gives zeros, and they are not clamped to the range.
        if exec_body(&self.program, &mut stack, &mut Vec::new()).is_err() {
            return vec![0.0; n];
        }
        // The outputs are the top n values. A short stack is right-aligned.
        let mut out = vec![0.0; n];
        let take = stack.len().min(n);
        out[n - take..].copy_from_slice(&stack[stack.len() - take..]);
        clamp_to_range(&mut out, Some(&self.range));
        out
    }
}

fn is_space(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\r' | b'\n' | 0x0C | 0)
}

fn tokenize(data: &[u8]) -> Vec<Word> {
    let mut words = Vec::new();
    let mut i = 0;
    while i < data.len() {
        match data[i] {
            b'%' => {
                i += data[i..]
                    .iter()
                    .take_while(|&&c| c != b'\n' && c != b'\r')
                    .count()
            }
            c if is_space(c) => i += 1,
            b'{' => {
                words.push(Word::LeftBrace);
                i += 1;
            }
            b'}' => {
                words.push(Word::RightBrace);
                i += 1;
            }
            _ => {
                let len = data[i..]
                    .iter()
                    .take_while(|&&c| !is_space(c) && !matches!(c, b'{' | b'}' | b'%'))
                    .count();
                let word = String::from_utf8_lossy(&data[i..i + len]);
                i += len;
                words.push(match parse_float(&word) {
                    Some(v) => Word::Number(v),
                    None => Word::Operator(word.into()),
                });
            }
        }
    }
    words
}

/// Go `strconv.ParseFloat(word, 64)`: a word is a number if this accepts it.
///
/// The Go syntax has forms that `f64::from_str` does not have (underscores
/// between digits, hexadecimal floats with a `p` exponent) and the reverse (a
/// sign on `nan`). A value that overflows is a range error in Go, so such a
/// word is an operator.
fn parse_float(word: &str) -> Option<f64> {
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
    value.is_finite().then(|| signed(value))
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

/// Parses the body of a block; the `{` is consumed already.
fn parse_block<'a>(words: &mut impl Iterator<Item = &'a Word>) -> Result<Vec<Token>, Error> {
    let mut body = Vec::new();
    loop {
        body.push(match words.next() {
            None => return err("Type 4 parse: unbalanced braces: missing '}'"),
            Some(Word::RightBrace) => return Ok(body),
            Some(Word::LeftBrace) => Token::Procedure(parse_block(words)?),
            Some(Word::Number(v)) => Token::Number(*v),
            Some(Word::Operator(op)) => Token::Operator(op.clone()),
        });
    }
}

/// A run-time error of the program (stack underflow, a bad operand, an
/// unknown operator). The function then gives zeros.
struct ExecError;

type Exec<T = ()> = Result<T, ExecError>;

fn pop(st: &mut Vec<f64>) -> Exec<f64> {
    st.pop().ok_or(ExecError)
}

/// Pops `b`, then `a`.
fn pop2(st: &mut Vec<f64>) -> Exec<(f64, f64)> {
    let b = pop(st)?;
    Ok((pop(st)?, b))
}

/// The procedures that wait for an `if` or `ifelse`.
type Procs<'a> = Vec<&'a [Token]>;

fn exec_body<'a>(program: &'a [Token], st: &mut Vec<f64>, procs: &mut Procs<'a>) -> Exec {
    for token in program {
        match token {
            Token::Number(v) => st.push(*v),
            Token::Procedure(p) => procs.push(p),
            Token::Operator(op) => exec_op(op, st, procs)?,
        }
    }
    Ok(())
}

/// A float as a 64-bit integer. Out of range saturates and NaN is 0 (in Go
/// that conversion depends on the CPU).
fn int(v: f64) -> i64 {
    v as i64
}

fn boolean(b: bool) -> f64 {
    if b {
        1.0
    } else {
        0.0
    }
}

fn exec_op<'a>(op: &str, st: &mut Vec<f64>, procs: &mut Procs<'a>) -> Exec {
    let unary = |st: &mut Vec<f64>, f: fn(f64) -> f64| -> Exec {
        let a = pop(st)?;
        st.push(f(a));
        Ok(())
    };
    let binary = |st: &mut Vec<f64>, f: fn(f64, f64) -> f64| -> Exec {
        let (a, b) = pop2(st)?;
        st.push(f(a, b));
        Ok(())
    };
    match op {
        "add" => binary(st, |a, b| a + b)?,
        "sub" => binary(st, |a, b| a - b)?,
        "mul" => binary(st, |a, b| a * b)?,
        // A division by zero gives 0.
        "div" => binary(st, |a, b| if b == 0.0 { 0.0 } else { a / b })?,
        "idiv" => binary(st, |a, b| match int(b) {
            0 => 0.0,
            ib => int(a).wrapping_div(ib) as f64,
        })?,
        "mod" => binary(st, |a, b| match int(b) {
            0 => 0.0,
            ib => int(a).wrapping_rem(ib) as f64,
        })?,
        "neg" => unary(st, |a| -a)?,
        "abs" => unary(st, f64::abs)?,
        "sqrt" => unary(st, |a| if a < 0.0 { 0.0 } else { a.sqrt() })?,
        // Angles are in degrees.
        "sin" => unary(st, |a| libm::sin(a * std::f64::consts::PI / 180.0))?,
        "cos" => unary(st, |a| libm::cos(a * std::f64::consts::PI / 180.0))?,
        "atan" => binary(st, |num, den| {
            let deg = libm::atan2(num, den) * 180.0 / std::f64::consts::PI;
            if deg < 0.0 {
                deg + 360.0
            } else {
                deg
            }
        })?,
        "exp" => binary(st, |base, e| {
            let v = libm::pow(base, e);
            if v.is_finite() {
                v
            } else {
                0.0
            }
        })?,
        "ln" => unary(st, |a| if a <= 0.0 { 0.0 } else { libm::log(a) })?,
        "log" => unary(st, |a| if a <= 0.0 { 0.0 } else { libm::log10(a) })?,
        "cvi" | "truncate" => unary(st, f64::trunc)?,
        "cvr" => {}
        "floor" => unary(st, f64::floor)?,
        "ceiling" => unary(st, f64::ceil)?,
        // Half away from zero, as Go `math.Round`.
        "round" => unary(st, f64::round)?,

        "dup" => {
            let a = pop(st)?;
            st.extend([a, a]);
        }
        "pop" => {
            pop(st)?;
        }
        "exch" => {
            let (a, b) = pop2(st)?;
            st.extend([b, a]);
        }
        "copy" => {
            let n = usize::try_from(int(pop(st)?))
                .ok()
                .filter(|&n| n <= st.len())
                .ok_or(ExecError)?;
            st.extend_from_within(st.len() - n..);
        }
        "index" => {
            let n = usize::try_from(int(pop(st)?))
                .ok()
                .filter(|&n| n < st.len())
                .ok_or(ExecError)?;
            st.push(st[st.len() - 1 - n]);
        }
        "roll" => {
            let j = int(pop(st)?);
            let n = usize::try_from(int(pop(st)?))
                .ok()
                .filter(|&n| n <= st.len())
                .ok_or(ExecError)?;
            if n > 0 {
                let start = st.len() - n;
                // Go converts j to `int` and reduces it to [0, n).
                st[start..].rotate_right(j.rem_euclid(n as i64) as usize);
            }
        }

        "eq" => binary(st, |a, b| boolean(a == b))?,
        "ne" => binary(st, |a, b| boolean(a != b))?,
        "gt" => binary(st, |a, b| boolean(a > b))?,
        "ge" => binary(st, |a, b| boolean(a >= b))?,
        "lt" => binary(st, |a, b| boolean(a < b))?,
        "le" => binary(st, |a, b| boolean(a <= b))?,

        // Booleans are 0 and 1, so the bitwise operators are also the
        // logical ones.
        "and" => binary(st, |a, b| (int(a) & int(b)) as f64)?,
        "or" => binary(st, |a, b| (int(a) | int(b)) as f64)?,
        "xor" => binary(st, |a, b| (int(a) ^ int(b)) as f64)?,
        "not" => unary(st, |a| {
            if a == 0.0 {
                1.0
            } else if a == 1.0 {
                0.0
            } else {
                !int(a) as f64
            }
        })?,
        "bitshift" => binary(st, |a, shift| {
            let (v, s) = (int(a), int(shift));
            // A Go shift of 64 or more gives 0, or the sign for a right
            // shift.
            let amount = u32::try_from(s.unsigned_abs()).ok().filter(|&n| n < 64);
            (match (s >= 0, amount) {
                (true, Some(n)) => v << n,
                (true, None) => 0,
                (false, Some(n)) => v >> n,
                (false, None) => v >> 63,
            }) as f64
        })?,
        "true" => st.push(1.0),
        "false" => st.push(0.0),

        "if" => {
            let proc = procs.pop().ok_or(ExecError)?;
            if pop(st)? != 0.0 {
                exec_body(proc, st, procs)?;
            }
        }
        "ifelse" => {
            let proc_false = procs.pop().ok_or(ExecError)?;
            let proc_true = procs.pop().ok_or(ExecError)?;
            let proc = if pop(st)? != 0.0 {
                proc_true
            } else {
                proc_false
            };
            exec_body(proc, st, procs)?;
        }
        _ => return Err(ExecError),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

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

    fn run(program: &str, input: &[f64]) -> Option<Vec<f64>> {
        let words = tokenize(program.as_bytes());
        let mut words = words.iter();
        assert!(matches!(words.next(), Some(Word::LeftBrace)));
        let program = parse_block(&mut words).ok()?;
        let mut stack = input.to_vec();
        exec_body(&program, &mut stack, &mut Vec::new()).ok()?;
        Some(stack)
    }

    #[test]
    fn stack_operators() {
        assert_eq!(run("{ 1 2 3 3 1 roll }", &[]), Some(vec![3.0, 1.0, 2.0]));
        assert_eq!(run("{ 1 2 3 3 -1 roll }", &[]), Some(vec![2.0, 3.0, 1.0]));
        assert_eq!(run("{ 1 2 2 copy }", &[]), Some(vec![1.0, 2.0, 1.0, 2.0]));
        assert_eq!(run("{ 1 2 1 index }", &[]), Some(vec![1.0, 2.0, 1.0]));
        assert_eq!(run("{ 5 copy }", &[]), None);
        assert_eq!(run("{ add }", &[1.0]), None);
        assert_eq!(run("{ bogus }", &[]), None);
        assert_eq!(run("{ 1 if }", &[]), None, "no procedure");
    }

    #[test]
    fn integer_edges_do_not_panic() {
        // i64::MIN / -1 wraps in Go.
        assert_eq!(
            run("{ -9223372036854775808 -1 idiv }", &[]),
            Some(vec![i64::MIN as f64])
        );
        assert_eq!(run("{ -9223372036854775808 -1 mod }", &[]), Some(vec![0.0]));
        assert_eq!(run("{ 1 64 bitshift }", &[]), Some(vec![0.0]));
        assert_eq!(run("{ -8 -100 bitshift }", &[]), Some(vec![-1.0]));
        assert_eq!(run("{ 1 4 bitshift }", &[]), Some(vec![16.0]));
        assert_eq!(run("{ -16 -2 bitshift }", &[]), Some(vec![-4.0]));
        assert_eq!(
            run("{ 5 0 idiv 5 0 mod 5 0 div }", &[]),
            Some(vec![0.0, 0.0, 0.0])
        );
    }

    #[test]
    fn procedures() {
        assert_eq!(
            run("{ 0.5 gt { 1 } { 0 } ifelse }", &[0.7]),
            Some(vec![1.0])
        );
        assert_eq!(
            run("{ 0.5 gt { 1 } { 0 } ifelse }", &[0.2]),
            Some(vec![0.0])
        );
        assert_eq!(run("{ dup 0.5 gt { 2 mul } if }", &[0.75]), Some(vec![1.5]));
        assert!(run("{ { 1 }", &[]).is_none(), "missing brace");
    }
}
