use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use omnidoc_pdf::{Document, Object};

use super::{clamp, clamp_to_range, require_float_array, Error};

/// Type 4: a PostScript calculator program.
#[derive(Debug, Clone)]
pub(crate) struct PostScript {
    domain: Vec<f64>,
    range: Vec<f64>,
    program: Arc<[Token]>,
    /// A program error was logged. A shading evaluates its function for
    /// each pixel, so the error is logged one time for each function.
    reported: Arc<AtomicBool>,
}

/// A value of the operand stack. ISO 32000-1 7.10.5.1: the language has
/// integers, reals and booleans, with the types of the PostScript language.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Value {
    Int(i64),
    Real(f64),
    Bool(bool),
}

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Value(Value),
    Operator(Box<str>),
    /// A nested procedure `{ ... }`, the operand of `if` and `ifelse`.
    Procedure(Vec<Token>),
}

/// The words of the program text, before the braces are matched.
enum Word {
    Value(Value),
    Operator(Box<str>),
    LeftBrace,
    RightBrace,
}

impl PostScript {
    pub(crate) fn parse(doc: &Document, obj: &Object) -> Result<Self, Error> {
        let Object::Stream(stream) = doc.resolve(obj) else {
            return Err(Error::NotStream(4));
        };
        let dict = &stream.dict;
        let domain = require_float_array(doc, dict, "Domain")?;
        let range = require_float_array(doc, dict, "Range")?;
        if range.len() % 2 != 0 {
            return Err(Error::OddRange);
        }
        let (data, _) = doc
            .decoded_stream(&stream)
            .map_err(|source| Error::Stream { kind: 4, source })?;

        let words = tokenize(&data);
        let mut words = words.iter();
        if !matches!(words.next(), Some(Word::LeftBrace)) {
            return Err(Error::NoBrace);
        }
        let program = parse_block(&mut words)?;
        if words.next().is_some() {
            return Err(Error::Trailing);
        }
        Ok(PostScript {
            domain,
            range,
            program: program.into(),
            reported: Arc::default(),
        })
    }

    pub(crate) fn num_outputs(&self) -> usize {
        self.range.len() / 2
    }

    pub(crate) fn eval(&self, input: &[f64]) -> Vec<f64> {
        let n = self.num_outputs();
        // The inputs, each clamped to its domain; a missing input is the low
        // end of its domain.
        let mut stack: Vec<Value> = self
            .domain
            .chunks_exact(2)
            .enumerate()
            .map(|(i, d)| Value::Real(clamp(input.get(i).copied().unwrap_or(d[0]), d[0], d[1])))
            .collect();
        let mut out = vec![0.0; n];
        let result = exec_body(&self.program, &mut stack, &mut Vec::new()).and_then(|()| {
            // The outputs are the top n values. A short stack is
            // right-aligned.
            let take = stack.len().min(n);
            for (slot, v) in out[n - take..].iter_mut().zip(&stack[stack.len() - take..]) {
                *slot = num(*v)?;
            }
            Ok(())
        });
        if let Err(ExecError(reason)) = result {
            // ISO 32000-1 7.10.5 defines no result for a program error. The
            // result is zeros, clamped to /Range as each output is.
            out.fill(0.0);
            if !self.reported.swap(true, Ordering::Relaxed) {
                tracing::warn!(
                    "function: Type 4 program error ({reason}); the outputs are 0 clamped to /Range"
                );
            }
        }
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
                words.push(match number(&word) {
                    Some(v) => Word::Value(v),
                    None => Word::Operator(word.into()),
                });
            }
        }
    }
    words
}

/// A number in the syntax of ISO 32000-1 7.3.3: an optional sign, then
/// digits with at most one decimal point and at least one digit. With no
/// decimal point it is an integer; an integer above the range of `i64` is a
/// real (PLRM 3.2.2). Other forms (an exponent, a radix, `inf`, `nan`,
/// underscores) are not numbers.
fn number(word: &str) -> Option<Value> {
    let digits = word.strip_prefix(['+', '-']).unwrap_or(word);
    let (int_part, frac_part) = match digits.split_once('.') {
        Some((i, f)) => (i, Some(f)),
        None => (digits, None),
    };
    let all_digits = |s: &str| s.bytes().all(|c| c.is_ascii_digit());
    if !all_digits(int_part)
        || !frac_part.is_none_or(all_digits)
        || int_part.len() + frac_part.map_or(0, str::len) == 0
    {
        return None;
    }
    if frac_part.is_none() {
        if let Ok(v) = word.parse::<i64>() {
            return Some(Value::Int(v));
        }
    }
    // The text is digits, a sign and a point only, which `f64` parses.
    word.parse::<f64>().ok().map(Value::Real)
}

/// The operators of ISO 32000-1 Table 42.
const OPERATORS: &[&str] = &[
    "abs", "add", "atan", "ceiling", "cos", "cvi", "cvr", "div", "exp", "floor", "idiv", "ln",
    "log", "mod", "mul", "neg", "round", "sin", "sqrt", "sub", "truncate", "and", "bitshift", "eq",
    "false", "ge", "gt", "le", "lt", "ne", "not", "or", "true", "xor", "if", "ifelse", "copy",
    "dup", "exch", "index", "pop", "roll",
];

/// Parses the body of a block; the `{` is consumed already. A word that is
/// not a number and not an operator of Table 42 is an error.
fn parse_block<'a>(words: &mut impl Iterator<Item = &'a Word>) -> Result<Vec<Token>, Error> {
    let mut body = Vec::new();
    loop {
        body.push(match words.next() {
            None => return Err(Error::Unbalanced),
            Some(Word::RightBrace) => return Ok(body),
            Some(Word::LeftBrace) => Token::Procedure(parse_block(words)?),
            Some(Word::Value(v)) => Token::Value(*v),
            Some(Word::Operator(op)) if OPERATORS.contains(&&**op) => Token::Operator(op.clone()),
            Some(Word::Operator(op)) => return Err(Error::Word(op.to_string())),
        });
    }
}

/// A run-time error of the program (stack underflow, an operand of the
/// wrong type or out of range, a result with no value, an unknown
/// operator), with the PostScript error name. The
/// function then gives zeros.
struct ExecError(&'static str);

type Exec<T = ()> = Result<T, ExecError>;

const UNDERFLOW: ExecError = ExecError("stackunderflow");
const TYPECHECK: ExecError = ExecError("typecheck");
const RANGECHECK: ExecError = ExecError("rangecheck");
const UNDEFINED_RESULT: ExecError = ExecError("undefinedresult");

/// 2^63, the first real above the range of `i64`.
const TWO_63: f64 = (1u64 << 63) as f64;

fn pop(st: &mut Vec<Value>) -> Exec<Value> {
    st.pop().ok_or(UNDERFLOW)
}

/// Pops `b`, then `a`.
fn pop2(st: &mut Vec<Value>) -> Exec<(Value, Value)> {
    let b = pop(st)?;
    Ok((pop(st)?, b))
}

/// A number as a real. A boolean is a type error.
fn num(v: Value) -> Exec<f64> {
    match v {
        Value::Int(i) => Ok(i as f64),
        Value::Real(r) => Ok(r),
        Value::Bool(_) => Err(TYPECHECK),
    }
}

fn int(v: Value) -> Exec<i64> {
    match v {
        Value::Int(i) => Ok(i),
        _ => Err(TYPECHECK),
    }
}

/// A count or an index operand: an integer of 0 or more.
fn count(v: Value) -> Exec<usize> {
    usize::try_from(int(v)?).map_err(|_| RANGECHECK)
}

/// The procedures that wait for an `if` or `ifelse`.
type Procs<'a> = Vec<&'a [Token]>;

fn exec_body<'a>(program: &'a [Token], st: &mut Vec<Value>, procs: &mut Procs<'a>) -> Exec {
    for token in program {
        match token {
            Token::Value(v) => st.push(*v),
            Token::Procedure(p) => procs.push(p),
            Token::Operator(op) => exec_op(op, st, procs)?,
        }
    }
    Ok(())
}

/// `add`, `sub` and `mul`: an integer if the two operands are integers and
/// the result is in range, else a real (PLRM 8.2).
fn arith(
    st: &mut Vec<Value>,
    ints: fn(i64, i64) -> Option<i64>,
    reals: fn(f64, f64) -> f64,
) -> Exec {
    let (a, b) = pop2(st)?;
    let v = match (a, b) {
        (Value::Int(x), Value::Int(y)) => match ints(x, y) {
            Some(v) => Value::Int(v),
            None => Value::Real(reals(x as f64, y as f64)),
        },
        _ => Value::Real(reals(num(a)?, num(b)?)),
    };
    st.push(v);
    Ok(())
}

/// An operator of one number that gives a real, or an error.
fn real1(st: &mut Vec<Value>, f: fn(f64) -> Exec<f64>) -> Exec {
    let a = num(pop(st)?)?;
    st.push(Value::Real(f(a)?));
    Ok(())
}

/// An operator of two numbers that gives a real, or an error.
fn real2(st: &mut Vec<Value>, f: fn(f64, f64) -> Exec<f64>) -> Exec {
    let (a, b) = pop2(st)?;
    st.push(Value::Real(f(num(a)?, num(b)?)?));
    Ok(())
}

/// A real result; one that is not finite (an overflow, or a power with no
/// real value) is `undefinedresult` (PLRM 8.2 `div`, `exp`).
fn finite(v: f64) -> Exec<f64> {
    if v.is_finite() {
        Ok(v)
    } else {
        Err(UNDEFINED_RESULT)
    }
}

/// The operand of `ln` and `log`: above 0, or `rangecheck` (PLRM 8.2).
fn positive(v: f64) -> Exec<f64> {
    if v > 0.0 {
        Ok(v)
    } else {
        Err(RANGECHECK)
    }
}

/// The nearest integer; a number halfway between two integers rounds to the
/// greater (PLRM 8.2 `round`). `x + 0.5` is not exact (0.49999999999999994
/// gives 1), so the fraction is compared with one half.
fn round_half_up(x: f64) -> f64 {
    let floor = x.floor();
    if x - floor >= 0.5 {
        floor + 1.0
    } else {
        floor
    }
}

/// `floor`, `ceiling`, `round` and `truncate`: an integer stays as it is; a
/// real gives a real.
fn rounding(st: &mut Vec<Value>, f: fn(f64) -> f64) -> Exec {
    let v = match pop(st)? {
        Value::Real(r) => Value::Real(f(r)),
        Value::Int(i) => Value::Int(i),
        Value::Bool(_) => return Err(TYPECHECK),
    };
    st.push(v);
    Ok(())
}

/// `gt`, `ge`, `lt` and `le`: two numbers give a boolean.
fn compare(st: &mut Vec<Value>, f: fn(f64, f64) -> bool) -> Exec {
    let (a, b) = pop2(st)?;
    st.push(Value::Bool(f(num(a)?, num(b)?)));
    Ok(())
}

/// `eq` and `ne`: numbers are equal by value (an integer can equal a real);
/// a boolean equals only a boolean.
fn equal(a: Value, b: Value) -> bool {
    match (a, b) {
        (Value::Bool(x), Value::Bool(y)) => x == y,
        (Value::Bool(_), _) | (_, Value::Bool(_)) => false,
        _ => num(a).ok() == num(b).ok(),
    }
}

/// `and`, `or` and `xor`: logical for two booleans, bitwise for two
/// integers (PLRM 8.2).
fn logic(st: &mut Vec<Value>, bools: fn(bool, bool) -> bool, ints: fn(i64, i64) -> i64) -> Exec {
    let (a, b) = pop2(st)?;
    let v = match (a, b) {
        (Value::Bool(x), Value::Bool(y)) => Value::Bool(bools(x, y)),
        (Value::Int(x), Value::Int(y)) => Value::Int(ints(x, y)),
        _ => return Err(TYPECHECK),
    };
    st.push(v);
    Ok(())
}

fn condition(v: Value) -> Exec<bool> {
    match v {
        Value::Bool(b) => Ok(b),
        _ => Err(TYPECHECK),
    }
}

fn exec_op<'a>(op: &str, st: &mut Vec<Value>, procs: &mut Procs<'a>) -> Exec {
    match op {
        "add" => arith(st, i64::checked_add, |a, b| a + b)?,
        "sub" => arith(st, i64::checked_sub, |a, b| a - b)?,
        "mul" => arith(st, i64::checked_mul, |a, b| a * b)?,
        // A division by zero is `undefinedresult` (PLRM 8.2 `div`, `idiv`,
        // `mod`).
        "div" => real2(st, |a, b| {
            if b == 0.0 {
                Err(UNDEFINED_RESULT)
            } else {
                finite(a / b)
            }
        })?,
        "idiv" => {
            let (a, b) = pop2(st)?;
            let (a, b) = (int(a)?, int(b)?);
            if b == 0 {
                return Err(UNDEFINED_RESULT);
            }
            st.push(match a.checked_div(b) {
                Some(q) => Value::Int(q),
                // i64::MIN / -1 is above the integer range.
                None => Value::Real(-(a as f64)),
            });
        }
        "mod" => {
            let (a, b) = pop2(st)?;
            let (a, b) = (int(a)?, int(b)?);
            if b == 0 {
                return Err(UNDEFINED_RESULT);
            }
            // i64::MIN % -1 is 0, which `checked_rem` cannot give.
            st.push(Value::Int(a.checked_rem(b).unwrap_or(0)));
        }
        "neg" => {
            let v = match pop(st)? {
                Value::Int(i) => i.checked_neg().map_or(Value::Real(-(i as f64)), Value::Int),
                v => Value::Real(-num(v)?),
            };
            st.push(v);
        }
        "abs" => {
            let v = match pop(st)? {
                Value::Int(i) => i
                    .checked_abs()
                    .map_or(Value::Real((i as f64).abs()), Value::Int),
                v => Value::Real(num(v)?.abs()),
            };
            st.push(v);
        }
        // The root of a negative number is `rangecheck` (PLRM 8.2).
        "sqrt" => real1(st, |a| {
            if a < 0.0 {
                Err(RANGECHECK)
            } else {
                Ok(a.sqrt())
            }
        })?,
        // Angles are in degrees.
        "sin" => real1(st, |a| Ok(libm::sin(a * std::f64::consts::PI / 180.0)))?,
        "cos" => real1(st, |a| Ok(libm::cos(a * std::f64::consts::PI / 180.0)))?,
        "atan" => real2(st, |num, den| {
            let deg = libm::atan2(num, den) * 180.0 / std::f64::consts::PI;
            Ok(if deg < 0.0 { deg + 360.0 } else { deg })
        })?,
        // An overflow, 0 to a negative power, and a negative base with an
        // exponent that is not an integer are `undefinedresult`.
        "exp" => real2(st, |base, e| finite(libm::pow(base, e)))?,
        "ln" => real1(st, |a| Ok(libm::log(positive(a)?)))?,
        "log" => real1(st, |a| Ok(libm::log10(positive(a)?)))?,
        "cvi" => {
            let v = num(pop(st)?)?.trunc();
            // The integer range of `i64` is [-2^63, 2^63).
            if !(-TWO_63..TWO_63).contains(&v) {
                return Err(RANGECHECK);
            }
            st.push(Value::Int(v as i64));
        }
        "cvr" => {
            let v = num(pop(st)?)?;
            st.push(Value::Real(v));
        }
        "truncate" => rounding(st, f64::trunc)?,
        "floor" => rounding(st, f64::floor)?,
        "ceiling" => rounding(st, f64::ceil)?,
        "round" => rounding(st, round_half_up)?,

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
            let n = count(pop(st)?)?;
            if n > st.len() {
                return Err(RANGECHECK);
            }
            st.extend_from_within(st.len() - n..);
        }
        "index" => {
            let n = count(pop(st)?)?;
            if n >= st.len() {
                return Err(RANGECHECK);
            }
            st.push(st[st.len() - 1 - n]);
        }
        "roll" => {
            let j = int(pop(st)?)?;
            let n = count(pop(st)?)?;
            if n > st.len() {
                return Err(RANGECHECK);
            }
            if n > 0 {
                let start = st.len() - n;
                // `n` is at most the stack size, so it fits in `i64`, and the
                // remainder is in [0, n).
                st[start..].rotate_right(j.rem_euclid(n as i64) as usize);
            }
        }

        "eq" => {
            let (a, b) = pop2(st)?;
            st.push(Value::Bool(equal(a, b)));
        }
        "ne" => {
            let (a, b) = pop2(st)?;
            st.push(Value::Bool(!equal(a, b)));
        }
        "gt" => compare(st, |a, b| a > b)?,
        "ge" => compare(st, |a, b| a >= b)?,
        "lt" => compare(st, |a, b| a < b)?,
        "le" => compare(st, |a, b| a <= b)?,

        "and" => logic(st, |a, b| a & b, |a, b| a & b)?,
        "or" => logic(st, |a, b| a | b, |a, b| a | b)?,
        "xor" => logic(st, |a, b| a ^ b, |a, b| a ^ b)?,
        // Logical for a boolean, bitwise for an integer (PLRM 8.2).
        "not" => {
            let v = match pop(st)? {
                Value::Bool(b) => Value::Bool(!b),
                Value::Int(i) => Value::Int(!i),
                Value::Real(_) => return Err(TYPECHECK),
            };
            st.push(v);
        }
        "bitshift" => {
            let (a, shift) = pop2(st)?;
            let (v, s) = (int(a)?, int(shift)?);
            // A shift of 64 or more gives 0, or the sign for a right shift.
            let amount = u32::try_from(s.unsigned_abs()).ok().filter(|&n| n < 64);
            st.push(Value::Int(match (s >= 0, amount) {
                (true, Some(n)) => v << n,
                (true, None) => 0,
                (false, Some(n)) => v >> n,
                (false, None) => v >> 63,
            }));
        }
        "true" => st.push(Value::Bool(true)),
        "false" => st.push(Value::Bool(false)),

        "if" => {
            let proc = procs.pop().ok_or(UNDERFLOW)?;
            if condition(pop(st)?)? {
                exec_body(proc, st, procs)?;
            }
        }
        "ifelse" => {
            let proc_false = procs.pop().ok_or(UNDERFLOW)?;
            let proc_true = procs.pop().ok_or(UNDERFLOW)?;
            let proc = if condition(pop(st)?)? {
                proc_true
            } else {
                proc_false
            };
            exec_body(proc, st, procs)?;
        }
        _ => return Err(ExecError("undefined")),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use Value::{Bool, Int, Real};

    fn run(program: &str, input: &[f64]) -> Option<Vec<Value>> {
        let words = tokenize(program.as_bytes());
        let mut words = words.iter();
        assert!(matches!(words.next(), Some(Word::LeftBrace)));
        let program = parse_block(&mut words).ok()?;
        let mut stack = input.iter().map(|&v| Real(v)).collect();
        exec_body(&program, &mut stack, &mut Vec::new()).ok()?;
        Some(stack)
    }

    #[test]
    fn stack_operators() {
        assert_eq!(
            run("{ 1 2 3 3 1 roll }", &[]),
            Some(vec![Int(3), Int(1), Int(2)])
        );
        assert_eq!(
            run("{ 1 2 3 3 -1 roll }", &[]),
            Some(vec![Int(2), Int(3), Int(1)])
        );
        assert_eq!(
            run("{ 1 2 2 copy }", &[]),
            Some(vec![Int(1), Int(2), Int(1), Int(2)])
        );
        assert_eq!(
            run("{ 1 2 1 index }", &[]),
            Some(vec![Int(1), Int(2), Int(1)])
        );
        assert_eq!(run("{ 5 copy }", &[]), None);
        assert_eq!(run("{ 1 2 1.0 index }", &[]), None, "a real count");
        assert_eq!(run("{ add }", &[1.0]), None);
        assert_eq!(run("{ bogus }", &[]), None);
        assert_eq!(run("{ 1 if }", &[]), None, "no procedure");
    }

    #[test]
    fn integer_edges_do_not_panic() {
        // i64::MIN / -1 is above the integer range: a real, as for `add`.
        assert_eq!(
            run("{ -9223372036854775808 -1 idiv }", &[]),
            Some(vec![Real(TWO_63)])
        );
        assert_eq!(
            run("{ -9223372036854775808 -1 mod }", &[]),
            Some(vec![Int(0)])
        );
        assert_eq!(
            run("{ 9223372036854775807 1 add }", &[]),
            Some(vec![Real(TWO_63)])
        );
        assert_eq!(run("{ 1 64 bitshift }", &[]), Some(vec![Int(0)]));
        assert_eq!(run("{ -8 -100 bitshift }", &[]), Some(vec![Int(-1)]));
        assert_eq!(run("{ 1 4 bitshift }", &[]), Some(vec![Int(16)]));
        assert_eq!(run("{ -16 -2 bitshift }", &[]), Some(vec![Int(-4)]));
        assert_eq!(run("{ 99999999999999999999 cvi }", &[]), None, "rangecheck");
    }

    // Rule `postscript-plrm-errors`: the operators follow PLRM 8.2. A
    // division by zero, the root or logarithm of a number out of the domain,
    // and a result that is not finite are errors (`undefinedresult`,
    // `rangecheck`); the function then gives zeros clamped to /Range.
    #[test]
    fn arithmetic_errors_follow_the_plrm() {
        for program in [
            "{ 5 0 div }",
            "{ 5.0 0.0 div }",
            "{ 5 0 idiv }",
            "{ 5 0 mod }",
            "{ -1 sqrt }",
            "{ -0.5 sqrt }",
            "{ 10 400 exp }",
            "{ 0 -1 exp }",
            "{ -8 0.5 exp }",
            "{ 0 ln }",
            "{ -1 ln }",
            "{ 0 log }",
            "{ -1 log }",
        ] {
            assert_eq!(run(program, &[]), None, "{program}");
        }
        assert_eq!(
            run("{ 0 sqrt -8 3 exp 1 ln }", &[]),
            Some(vec![Real(0.0), Real(-512.0), Real(0.0)])
        );
        let f = function("[0.25 1]", "{ pop -1 sqrt }");
        assert_eq!(f.eval(&[0.5]), [0.25], "zeros clamped to /Range");
    }

    // Rule `postscript-round-half-up`: a number halfway between two integers
    // rounds to the greater (PLRM 8.2 `round`).
    #[test]
    fn round_halves_go_up() {
        assert_eq!(
            run(
                "{ 2.5 round -2.5 round -0.5 round 0.5 round -2.6 round 2.4 round }",
                &[]
            ),
            Some(vec![
                Real(3.0),
                Real(-2.0),
                Real(0.0),
                Real(1.0),
                Real(-3.0),
                Real(2.0)
            ])
        );
        // 0.49999999999999994 + 0.5 is 1.0 in `f64`; the result is still 0.
        assert_eq!(
            run(
                "{ 0.49999999999999994 round 4503599627370497.0 round }",
                &[]
            ),
            Some(vec![Real(0.0), Real(4503599627370497.0)])
        );
    }

    fn parses(program: &str) -> bool {
        let words = tokenize(program.as_bytes());
        let mut words = words.iter();
        matches!(words.next(), Some(Word::LeftBrace)) && parse_block(&mut words).is_ok()
    }

    // Rule `postscript-number-syntax`.
    #[test]
    fn numbers_follow_the_pdf_syntax() {
        assert_eq!(
            run("{ +1 -2 007 1. -.5 +3.25 0.0 }", &[]),
            Some(vec![
                Int(1),
                Int(-2),
                Int(7),
                Real(1.0),
                Real(-0.5),
                Real(3.25),
                Real(0.0)
            ])
        );
        // An integer above the range of `i64` is a real (PLRM 3.2.2).
        assert_eq!(run("{ 99999999999999999999 }", &[]), Some(vec![Real(1e20)]));
        for word in [
            "1_000", "0x1p3", "0x10", "inf", "+Inf", "nan", "NaN", "1e5", "1E-5", "8#17", "1.2.3",
            "+", "-", ".", "-.", "1-",
        ] {
            assert!(!parses(&format!("{{ {word} }}")), "{word} is not a number");
        }
    }

    #[test]
    fn an_unknown_word_is_a_parse_error() {
        assert!(!parses("{ bogus }"));
        assert!(!parses("{ 1 { 2 Add } if }"), "in a procedure also");
        assert!(parses("{ 1 { 2 add } if }"));
    }

    #[test]
    fn each_operator_is_known_to_the_interpreter() {
        for &op in OPERATORS {
            let mut st = Vec::new();
            let result = exec_op(op, &mut st, &mut Vec::new());
            assert!(
                !matches!(result, Err(ExecError("undefined"))),
                "{op} is not executed"
            );
        }
    }

    // Rule `function-not`.
    #[test]
    fn not_is_logical_for_booleans_and_bitwise_for_integers() {
        assert_eq!(run("{ 1 not }", &[]), Some(vec![Int(-2)]));
        assert_eq!(run("{ 0 not }", &[]), Some(vec![Int(-1)]));
        assert_eq!(run("{ 5 not }", &[]), Some(vec![Int(-6)]));
        assert_eq!(run("{ true not }", &[]), Some(vec![Bool(false)]));
        assert_eq!(run("{ 1 2 eq not }", &[]), Some(vec![Bool(true)]));
        assert_eq!(run("{ 0.5 not }", &[]), None, "a real is a type error");
    }

    #[test]
    fn logic_operators_keep_the_operand_type() {
        assert_eq!(
            run("{ 3 5 and 3 5 or 3 5 xor }", &[]),
            Some(vec![Int(1), Int(7), Int(6)])
        );
        assert_eq!(
            run("{ true false and true false or true true xor }", &[]),
            Some(vec![Bool(false), Bool(true), Bool(false)])
        );
        assert_eq!(run("{ 1 true and }", &[]), None, "mixed types");
        assert_eq!(run("{ 1 { 2 } if }", &[]), None, "`if` needs a boolean");
        assert_eq!(
            run("{ true 1 add }", &[]),
            None,
            "a boolean is not a number"
        );
        assert_eq!(
            run("{ 1 1.0 eq 1 true eq }", &[]),
            Some(vec![Bool(true), Bool(false)])
        );
        assert_eq!(
            run("{ 2.5 floor 3 floor }", &[]),
            Some(vec![Real(2.0), Int(3)])
        );
    }

    /// A type 4 function with the domain [0 1] and the given range.
    fn function(range: &str, program: &str) -> PostScript {
        use omnidoc_pdf::{ContentItem, ContentScanner, Stream};
        let text = format!("<< /FunctionType 4 /Domain [0 1] /Range {range} >>");
        let Ok(Some(ContentItem::Operand(Object::Dict(dict)))) =
            ContentScanner::new(text.as_bytes()).next_item()
        else {
            panic!("not a dictionary: {text}");
        };
        let stream = Object::Stream(Arc::new(Stream {
            dict,
            raw: program.as_bytes().to_vec(),
        }));
        PostScript::parse(&Document::empty(), &stream).unwrap()
    }

    // Rule `function-error-range`.
    #[test]
    fn program_error_gives_zeros_clamped_to_the_range() {
        let f = function("[0.25 1 -1 -0.5 -1 1]", "{ pop add }");
        assert_eq!(f.eval(&[0.5]), [0.25, -0.5, 0.0]);
    }

    #[test]
    fn a_boolean_output_is_a_program_error() {
        let f = function("[0.25 1 0.25 1]", "{ 0.5 gt 0.5 }");
        assert_eq!(f.eval(&[0.75]), [0.25, 0.25]);
        let f = function("[0 1]", "{ 0.5 gt { 1 } { 0 } ifelse }");
        assert_eq!(f.eval(&[0.75]), [1.0]);
    }

    #[test]
    fn procedures() {
        assert_eq!(
            run("{ 0.5 gt { 1 } { 0 } ifelse }", &[0.7]),
            Some(vec![Int(1)])
        );
        assert_eq!(
            run("{ 0.5 gt { 1 } { 0 } ifelse }", &[0.2]),
            Some(vec![Int(0)])
        );
        assert_eq!(
            run("{ dup 0.5 gt { 2 mul } if }", &[0.75]),
            Some(vec![Real(1.5)])
        );
        assert!(run("{ { 1 }", &[]).is_none(), "missing brace");
    }
}
