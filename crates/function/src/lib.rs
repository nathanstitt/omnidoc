//! PDF function objects (ISO 32000-1 §7.10): sampled (type 0), exponential
//! (type 2), stitching (type 3) and PostScript calculator (type 4), and an
//! array of single-output functions.
//!
//! Port of Go `pkg/internal/function`.
//!
//! The transcendental functions come from the `libm` crate, not from the
//! platform C library, so a result is the same on each platform. Go has its
//! own implementations; a result can differ from Go in the last bits.

mod postscript;
mod sampled;

use std::fmt;
use std::sync::Arc;

use omnidoc_pdf::{int_value, number, Dict, Document, Object};

use postscript::PostScript;
use sampled::Sampled;

/// A function cannot be parsed.
#[derive(Debug)]
pub struct Error {
    message: String,
    source: Option<omnidoc_pdf::Error>,
}

impl Error {
    pub(crate) fn new(message: impl Into<String>) -> Self {
        Error {
            message: message.into(),
            source: None,
        }
    }

    pub(crate) fn stream(context: &str, source: omnidoc_pdf::Error) -> Self {
        Error {
            message: format!("{context}: {source}"),
            source: Some(source),
        }
    }

    fn within(self, context: String) -> Self {
        Error {
            message: format!("{context}: {}", self.message),
            source: self.source,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "function: {}", self.message)
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        self.source.as_ref().map(|e| e as _)
    }
}

pub(crate) fn err<T>(message: impl Into<String>) -> Result<T, Error> {
    Err(Error::new(message))
}

/// The limit on the nesting of stitching functions and arrays. A
/// `/Functions` entry that refers to its own function has no end.
const MAX_FUNCTION_DEPTH: usize = 32;

/// A parsed function. It is read-only and safe to share between threads.
#[derive(Debug, Clone)]
pub enum Function {
    /// An array of functions; each gives one output (its first).
    Array(Vec<Function>),
    Sampled(Sampled),
    Exponential(Exponential),
    Stitching(Stitching),
    PostScript(PostScript),
}

impl Function {
    /// Parses a function object: a dictionary, a stream, or an array of
    /// functions. References are resolved through `doc`.
    pub fn parse(doc: &Document, obj: &Object) -> Result<Function, Error> {
        parse_depth(doc, obj, 0)
    }

    /// Evaluates the function. An input that is missing takes the low end of
    /// its domain; an extra input is ignored.
    pub fn eval(&self, input: &[f64]) -> Vec<f64> {
        match self {
            Function::Array(members) => members
                .iter()
                .map(|m| m.eval(input).first().copied().unwrap_or(0.0))
                .collect(),
            Function::Sampled(f) => f.eval(input),
            Function::Exponential(f) => f.eval(input),
            Function::Stitching(f) => f.eval(input),
            Function::PostScript(f) => f.eval(input),
        }
    }

    /// The number of output values.
    pub fn num_outputs(&self) -> usize {
        match self {
            Function::Array(members) => members.len(),
            Function::Sampled(f) => f.num_outputs(),
            Function::Exponential(f) => f.c0.len(),
            Function::Stitching(f) => match &f.range {
                Some(r) => r.len() / 2,
                None => f.functions[0].num_outputs(),
            },
            Function::PostScript(f) => f.num_outputs(),
        }
    }
}

fn parse_depth(doc: &Document, obj: &Object, depth: usize) -> Result<Function, Error> {
    if depth > MAX_FUNCTION_DEPTH {
        return err(format!(
            "nesting too deep (>{MAX_FUNCTION_DEPTH}); cyclic /Functions reference?"
        ));
    }
    let resolved = doc.resolve(obj);
    let dict = match &resolved {
        // An empty array is a nil slice in Go, and so is "not a function".
        Object::Array(arr) if arr.is_empty() => return err("empty function array"),
        Object::Array(arr) => {
            let members = arr
                .iter()
                .enumerate()
                .map(|(i, e)| {
                    parse_depth(doc, e, depth + 1)
                        .map_err(|e| e.within(format!("array element {i}")))
                })
                .collect::<Result<_, _>>()?;
            return Ok(Function::Array(members));
        }
        Object::Dict(d) => d.clone(),
        Object::Stream(s) => s.dict.clone(),
        _ => return err("object is not a dict, stream, or array"),
    };
    let Some(function_type) = doc.get_int(dict.get("FunctionType")) else {
        return err("missing or invalid /FunctionType");
    };
    match function_type {
        0 => Sampled::parse(doc, &resolved).map(Function::Sampled),
        2 => Exponential::parse(doc, &dict).map(Function::Exponential),
        3 => Stitching::parse(doc, &dict, depth).map(Function::Stitching),
        4 => PostScript::parse(doc, &resolved).map(Function::PostScript),
        other => err(format!("unsupported /FunctionType {other}")),
    }
}

/// Resolves to a list of numbers. `None` if the object is absent, is not an
/// array, is an empty array (a nil slice in Go), or has an element that is
/// not a number.
pub(crate) fn float_array(doc: &Document, o: Option<&Object>) -> Option<Vec<f64>> {
    let arr = doc.get_array(o).filter(|a| !a.is_empty())?;
    arr.iter().map(|e| number(&doc.resolve(e))).collect()
}

pub(crate) fn require_float_array(
    doc: &Document,
    dict: &Dict,
    key: &str,
) -> Result<Vec<f64>, Error> {
    float_array(doc, dict.get(key))
        .ok_or_else(|| Error::new(format!("missing or invalid /{key} array")))
}

/// Clamps to an interval. The ends can be in the other order.
pub(crate) fn clamp(x: f64, lo: f64, hi: f64) -> f64 {
    let (lo, hi) = if lo > hi { (hi, lo) } else { (lo, hi) };
    if x < lo {
        lo
    } else if x > hi {
        hi
    } else {
        x
    }
}

/// Linear interpolation of `x` from `[xmin, xmax]` to `[ymin, ymax]`.
pub(crate) fn interp(x: f64, xmin: f64, xmax: f64, ymin: f64, ymax: f64) -> f64 {
    if xmax == xmin {
        return ymin;
    }
    ymin + (x - xmin) * (ymax - ymin) / (xmax - xmin)
}

/// Clamps each output to its `/Range` pair, if it has one.
pub(crate) fn clamp_to_range(out: &mut [f64], range: Option<&[f64]>) {
    let Some(range) = range else { return };
    for (v, pair) in out.iter_mut().zip(range.chunks_exact(2)) {
        *v = clamp(*v, pair[0], pair[1]);
    }
}

/// The first input clamped to a `[x0 x1]` domain. With no input it is `x0`.
fn first_input(input: &[f64], domain: [f64; 2]) -> f64 {
    clamp(
        input.first().copied().unwrap_or(domain[0]),
        domain[0],
        domain[1],
    )
}

/// Type 2: `C0 + x^N * (C1 - C0)`.
#[derive(Debug, Clone)]
pub struct Exponential {
    domain: [f64; 2],
    range: Option<Vec<f64>>,
    c0: Vec<f64>,
    c1: Vec<f64>,
    n: f64,
}

impl Exponential {
    fn parse(doc: &Document, dict: &Dict) -> Result<Self, Error> {
        let domain = require_float_array(doc, dict, "Domain")?;
        if domain.len() < 2 {
            return err(format!(
                "Type 2 /Domain needs 2 values, got {}",
                domain.len()
            ));
        }
        let Some(n) = doc.resolve_opt(dict.get("N")).as_ref().and_then(number) else {
            return err("Type 2 missing or invalid /N");
        };
        let c0 = float_array(doc, dict.get("C0")).unwrap_or_else(|| vec![0.0]);
        let c1 = float_array(doc, dict.get("C1")).unwrap_or_else(|| vec![1.0]);
        if c0.len() != c1.len() {
            return err(format!(
                "Type 2 /C0 ({}) and /C1 ({}) length mismatch",
                c0.len(),
                c1.len()
            ));
        }
        Ok(Exponential {
            domain: [domain[0], domain[1]],
            range: float_array(doc, dict.get("Range")),
            c0,
            c1,
            n,
        })
    }

    fn eval(&self, input: &[f64]) -> Vec<f64> {
        let xn = pow_n(first_input(input, self.domain), self.n);
        let mut out: Vec<f64> = self
            .c0
            .iter()
            .zip(&self.c1)
            .map(|(c0, c1)| c0 + xn * (c1 - c0))
            .collect();
        clamp_to_range(&mut out, self.range.as_deref());
        out
    }
}

/// `x^n`. A result that is not finite (a negative base with a fractional
/// exponent, 0 to a negative power) is 0.
fn pow_n(x: f64, n: f64) -> f64 {
    if n == 1.0 {
        return x;
    }
    let v = libm::pow(x, n);
    if v.is_finite() {
        v
    } else {
        0.0
    }
}

/// Type 3: sub-functions on intervals of the domain.
#[derive(Debug, Clone)]
pub struct Stitching {
    domain: [f64; 2],
    range: Option<Vec<f64>>,
    /// k sub-functions of one input.
    functions: Arc<[Function]>,
    /// k-1 values.
    bounds: Vec<f64>,
    /// 2k values.
    encode: Vec<f64>,
}

impl Stitching {
    fn parse(doc: &Document, dict: &Dict, depth: usize) -> Result<Self, Error> {
        let domain = require_float_array(doc, dict, "Domain")?;
        if domain.len() < 2 {
            return err(format!(
                "Type 3 /Domain needs 2 values, got {}",
                domain.len()
            ));
        }
        let Some(fn_arr) = doc
            .get_array(dict.get("Functions"))
            .filter(|a| !a.is_empty())
        else {
            return err("Type 3 missing /Functions");
        };
        let k = fn_arr.len();
        let functions: Vec<Function> = fn_arr
            .iter()
            .enumerate()
            .map(|(i, fo)| {
                parse_depth(doc, fo, depth + 1)
                    .map_err(|e| e.within(format!("Type 3 subfunction {i}")))
            })
            .collect::<Result<_, _>>()?;

        // With one sub-function `/Bounds` is an empty array. Go reads an empty
        // array as "missing" (a nil slice) and rejects the function; that is
        // an accepted Go defect (docs/port/PARITY-CONTRACT.md, 2026-12-01), and here
        // the function parses.
        let empty_bounds = doc
            .get_array(dict.get("Bounds"))
            .is_some_and(|b| b.is_empty());
        let bounds = if k == 1 && empty_bounds {
            Vec::new()
        } else {
            require_float_array(doc, dict, "Bounds")?
        };
        if bounds.len() != k - 1 {
            return err(format!(
                "Type 3 /Bounds has {} values, want k-1={}",
                bounds.len(),
                k - 1
            ));
        }
        let encode = require_float_array(doc, dict, "Encode")?;
        if encode.len() != 2 * k {
            return err(format!(
                "Type 3 /Encode has {} values, want 2k={}",
                encode.len(),
                2 * k
            ));
        }
        Ok(Stitching {
            domain: [domain[0], domain[1]],
            range: float_array(doc, dict.get("Range")),
            functions: functions.into(),
            bounds,
            encode,
        })
    }

    fn eval(&self, input: &[f64]) -> Vec<f64> {
        let x = first_input(input, self.domain);
        // The first interval whose upper bound is above x. NaN compares
        // false, so it selects the first interval.
        let i = self
            .bounds
            .iter()
            .take_while(|&&b| x >= b)
            .count()
            .min(self.functions.len() - 1);
        let lo = if i > 0 {
            self.bounds[i - 1]
        } else {
            self.domain[0]
        };
        let hi = self.bounds.get(i).copied().unwrap_or(self.domain[1]);
        let e = interp(x, lo, hi, self.encode[2 * i], self.encode[2 * i + 1]);
        let mut out = self.functions[i].eval(&[e]);
        clamp_to_range(&mut out, self.range.as_deref());
        out
    }
}

pub(crate) fn dict_int(doc: &Document, dict: &Dict, key: &str) -> Option<i64> {
    doc.get_int(dict.get(key))
}

pub(crate) fn object_int(doc: &Document, o: &Object) -> Option<i64> {
    int_value(&doc.resolve(o))
}

#[cfg(test)]
mod tests {
    use super::*;
    use omnidoc_pdf::{ContentItem, ContentScanner};

    fn parse(text: &str) -> Result<Function, Error> {
        let Ok(Some(ContentItem::Operand(obj))) = ContentScanner::new(text.as_bytes()).next_item()
        else {
            panic!("not one object: {text}");
        };
        Function::parse(&Document::empty(), &obj)
    }

    const SUB: &str = "<< /FunctionType 2 /Domain [0 1] /N 1 /C0 [0.2 1] /C1 [0.8 0] >>";

    // Accepted Go defect: Go rejects this function (docs/port/PARITY-CONTRACT.md).
    #[test]
    fn stitching_with_one_sub_function_and_empty_bounds() {
        let text = format!(
            "<< /FunctionType 3 /Domain [0 2] /Functions [{SUB}] /Bounds [] /Encode [1 0] >>"
        );
        let f = parse(&text).unwrap();
        assert_eq!(f.num_outputs(), 2);
        // The domain [0 2] maps to the encode interval [1 0].
        assert_eq!(f.eval(&[0.0]), [0.8, 0.0]);
        assert_eq!(f.eval(&[2.0]), [0.2, 1.0]);
        assert_eq!(f.eval(&[1.0]), [0.5, 0.5]);
        assert_eq!(
            f.eval(&[9.0]),
            [0.2, 1.0],
            "the input is clamped to the domain"
        );
    }

    #[test]
    fn stitching_bounds_that_stay_errors() {
        // No /Bounds key.
        assert!(parse(&format!(
            "<< /FunctionType 3 /Domain [0 1] /Functions [{SUB}] /Encode [0 1] >>"
        ))
        .is_err());
        // An empty /Bounds with two sub-functions.
        let two = format!("<< /FunctionType 3 /Domain [0 1] /Functions [{SUB} {SUB}] /Bounds [] /Encode [0 1 0 1] >>");
        assert!(parse(&two).is_err());
        // A /Bounds that is not an array.
        assert!(parse(&format!(
            "<< /FunctionType 3 /Domain [0 1] /Functions [{SUB}] /Bounds 3 /Encode [0 1] >>"
        ))
        .is_err());
    }
}
