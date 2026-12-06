use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use omnidoc_pdf::{Document, Object};

use crate::{clamp, clamp_to_range, err, require_float_array, Error};

/// Type 4: a PostScript calculator program.
#[derive(Debug, Clone)]
pub struct PostScript {
    domain: Vec<f64>,
    range: Vec<f64>,
    program: Arc<[Token]>,
    /// A program error was logged. A shading evaluates its function for
    /// each pixel, so the error is logged one time for each function.
    reported: Arc<AtomicBool>,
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
        let mut stack: Vec<f64> = self
            .domain
            .chunks_exact(2)
            .enumerate()
            .map(|(i, d)| clamp(input.get(i).copied().unwrap_or(d[0]), d[0], d[1]))
            .collect();
        let mut out = vec![0.0; n];
        if exec_body(&self.program, &mut stack, &mut Vec::new()).is_ok() {
            // The outputs are the top n values. A short stack is
            // right-aligned.
            let take = stack.len().min(n);
            out[n - take..].copy_from_slice(&stack[stack.len() - take..]);
        } else if !self.reported.swap(true, Ordering::Relaxed) {
            // ISO 32000-1 7.10.5 defines no result for a program error. The
            // result is zeros, clamped to /Range as each output is.
            tracing::warn!("function: Type 4 program error; the outputs are 0 clamped to /Range");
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
                words.push(match omnidoc_gostd::parse_float(&word) {
                    Some(v) => Word::Number(v),
                    None => Word::Operator(word.into()),
                });
            }
        }
    }
    words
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
        let f = function("[0.25 1 -1 -0.5 -1 1]", "{ pop bogus }");
        assert_eq!(f.eval(&[0.5]), [0.25, -0.5, 0.0]);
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
