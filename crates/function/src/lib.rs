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

use std::sync::Arc;

use omnidoc_pdf::{int_value, number, Dict, Document, Object};

use postscript::PostScript;
use sampled::Sampled;

/// A function that cannot be parsed. `kind` is the `/FunctionType`.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// Functions nested deeper than the limit, as a `/Functions` entry that
    /// refers to its own function makes them.
    #[error("functions nested deeper than {0}")]
    TooDeep(usize),
    #[error("empty function array")]
    EmptyArray,
    /// An element of a function array that is not a valid function.
    #[error("function array element {index}")]
    Element {
        index: usize,
        #[source]
        source: Box<Error>,
    },
    #[error("object is not a dictionary, stream or array")]
    NotFunction,
    #[error("missing or invalid /FunctionType")]
    NoType,
    #[error("unsupported /FunctionType {0}")]
    UnsupportedType(i64),
    #[error("missing or invalid /{0} array")]
    MissingArray(&'static str),
    #[error("type {0} function is not a stream")]
    NotStream(u8),
    /// An array of the wrong length.
    #[error("type {kind} /{key} has {len} values, want {want}")]
    Length {
        kind: u8,
        key: &'static str,
        len: usize,
        want: usize,
    },
    #[error("type 0 /Domain ({domain}) or /Range ({range}) has an odd length")]
    OddDomainRange { domain: usize, range: usize },
    #[error("type 0 /Size[{0}] invalid")]
    Size(usize),
    #[error("type 0 invalid /BitsPerSample")]
    BitsPerSample,
    #[error("type 0 sample data too short for the samples at {0} bits")]
    ShortSamples(usize),
    #[error("type 2 missing or invalid /N")]
    Exponent,
    #[error("type 2 /C0 ({c0}) and /C1 ({c1}) lengths differ")]
    C0C1 { c0: usize, c1: usize },
    #[error("type 3 missing /Functions")]
    NoFunctions,
    /// A subfunction of a stitching function that is not valid.
    #[error("type 3 subfunction {index}")]
    Subfunction {
        index: usize,
        #[source]
        source: Box<Error>,
    },
    #[error("type 4 /Range has an odd length")]
    OddRange,
    /// The stream of a sampled or PostScript function does not decode.
    #[error("type {kind} function stream")]
    Stream {
        kind: u8,
        #[source]
        source: omnidoc_pdf::Error,
    },
    #[error("type 4 program does not start with '{{'")]
    NoBrace,
    #[error("type 4 program has tokens after its end")]
    Trailing,
    #[error("type 4 program has unbalanced braces")]
    Unbalanced,
    #[error("type 4 program word {0:?} is not a number or an operator")]
    Word(String),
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
        return Err(Error::TooDeep(MAX_FUNCTION_DEPTH));
    }
    let resolved = doc.resolve(obj);
    let dict = match &resolved {
        // An empty array is a nil slice in Go, and so is "not a function".
        Object::Array(arr) if arr.is_empty() => return Err(Error::EmptyArray),
        Object::Array(arr) => {
            let members = arr
                .iter()
                .enumerate()
                .map(|(index, e)| {
                    parse_depth(doc, e, depth + 1).map_err(|e| Error::Element {
                        index,
                        source: Box::new(e),
                    })
                })
                .collect::<Result<_, _>>()?;
            return Ok(Function::Array(members));
        }
        Object::Dict(d) => d.clone(),
        Object::Stream(s) => s.dict.clone(),
        _ => return Err(Error::NotFunction),
    };
    let Some(function_type) = doc.get_int(dict.get("FunctionType")) else {
        return Err(Error::NoType);
    };
    match function_type {
        0 => Sampled::parse(doc, &resolved).map(Function::Sampled),
        2 => Exponential::parse(doc, &dict).map(Function::Exponential),
        3 => Stitching::parse(doc, &dict, depth).map(Function::Stitching),
        4 => PostScript::parse(doc, &resolved).map(Function::PostScript),
        other => Err(Error::UnsupportedType(other)),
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
    key: &'static str,
) -> Result<Vec<f64>, Error> {
    float_array(doc, dict.get(key)).ok_or(Error::MissingArray(key))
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
            return Err(Error::Length {
                kind: 2,
                key: "Domain",
                len: domain.len(),
                want: 2,
            });
        }
        let Some(n) = doc.resolve_opt(dict.get("N")).as_ref().and_then(number) else {
            return Err(Error::Exponent);
        };
        let c0 = float_array(doc, dict.get("C0")).unwrap_or_else(|| vec![0.0]);
        let c1 = float_array(doc, dict.get("C1")).unwrap_or_else(|| vec![1.0]);
        if c0.len() != c1.len() {
            return Err(Error::C0C1 {
                c0: c0.len(),
                c1: c1.len(),
            });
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
            return Err(Error::Length {
                kind: 3,
                key: "Domain",
                len: domain.len(),
                want: 2,
            });
        }
        let Some(fn_arr) = doc
            .get_array(dict.get("Functions"))
            .filter(|a| !a.is_empty())
        else {
            return Err(Error::NoFunctions);
        };
        let k = fn_arr.len();
        let functions: Vec<Function> = fn_arr
            .iter()
            .enumerate()
            .map(|(index, fo)| {
                parse_depth(doc, fo, depth + 1).map_err(|e| Error::Subfunction {
                    index,
                    source: Box::new(e),
                })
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
            return Err(Error::Length {
                kind: 3,
                key: "Bounds",
                len: bounds.len(),
                want: k - 1,
            });
        }
        let encode = require_float_array(doc, dict, "Encode")?;
        if encode.len() != 2 * k {
            return Err(Error::Length {
                kind: 3,
                key: "Encode",
                len: encode.len(),
                want: 2 * k,
            });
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
