//! Differential test against Go. Go
//! `pkg/internal/function/portcases_test.go` parses function objects that are
//! written as PDF syntax, evaluates each at a list of inputs, and records the
//! results in `data/function-cases.bin` (committed):
//!
//!     OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/internal/function -run TestRecordFunctionCases
//!
//! This covers the Go tests of `function_test.go`: each of their functions is
//! in the cases, with more inputs.
//!
//! A value must have the same bits as the Go value, or be near it: Go has its
//! own `pow`, `sin`, `cos`, `atan2` and `log`, and the Rust port uses the
//! `libm` crate, so a result of those can differ in the last bits.

use std::sync::Arc;

use omnidoc_function::Function;
use omnidoc_pdf::{ContentItem, ContentScanner, Document, Object, Stream};

/// The relative difference that counts as "near" (the last few bits).
const NEAR: f64 = 1e-12;

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> &'a [u8] {
        let (head, tail) = self.0.split_at(n);
        self.0 = tail;
        head
    }
    fn u8(&mut self) -> u8 {
        self.take(1)[0]
    }
    fn u32(&mut self) -> usize {
        u32::from_le_bytes(self.take(4).try_into().unwrap()) as usize
    }
    fn bytes(&mut self) -> &'a [u8] {
        let n = self.u32();
        self.take(n)
    }
    fn floats(&mut self) -> Vec<f64> {
        (0..self.u32())
            .map(|_| f64::from_le_bytes(self.take(8).try_into().unwrap()))
            .collect()
    }
}

fn near(a: f64, b: f64) -> bool {
    a == b || (a - b).abs() <= NEAR * a.abs().max(b.abs()).max(1.0) || (a.is_nan() && b.is_nan())
}

#[test]
fn differential() {
    let mut r = Reader(include_bytes!("data/function-cases.bin"));
    assert_eq!(r.take(6), b"OFNV1\0");
    let total = r.u32();
    let doc = Document::empty();

    let (mut parsed, mut evals, mut exact, mut go_panics) = (0, 0, 0, 0);
    let mut differences = Vec::new();
    let mut accepted_bounds = 0;
    for _ in 0..total {
        let text = r.bytes();
        let is_stream = r.u8() != 0;
        let raw = r.bytes();
        let inputs: Vec<Vec<f64>> = (0..r.u32()).map(|_| r.floats()).collect();
        let label = format!(
            "{} {:?}",
            String::from_utf8_lossy(text),
            String::from_utf8_lossy(raw)
        );

        let Ok(Some(ContentItem::Operand(mut obj))) = ContentScanner::new(text).next() else {
            panic!("case is not one object: {label}");
        };
        if is_stream {
            let Object::Dict(dict) = obj else {
                panic!("stream case with no dictionary: {label}")
            };
            obj = Object::Stream(Arc::new(Stream {
                dict,
                raw: raw.to_vec(),
            }));
        }
        let rust = Function::parse(&doc, &obj);

        if r.u8() == 0 {
            // Accepted Go defect (PARITY-CONTRACT.md, 2026-12-01): Go rejects
            // a stitching function with one sub-function, because its empty
            // /Bounds array reads as "missing". The values of that function
            // are tested in `lib.rs`.
            let one_sub_function =
                String::from_utf8_lossy(text).contains("] /Bounds [] /Encode [0 1] >>");
            if rust.is_ok() && one_sub_function {
                accepted_bounds += 1;
            } else if rust.is_ok() {
                differences.push(format!("go does not parse, rust does: {label}"));
            }
            continue;
        }
        parsed += 1;
        let go_outputs = i32::from_le_bytes(r.take(4).try_into().unwrap());
        let go_results: Vec<(bool, Vec<f64>)> =
            inputs.iter().map(|_| (r.u8() != 0, r.floats())).collect();
        evals += go_results.len();
        let all_panic = go_results.iter().all(|(panicked, _)| *panicked);
        go_panics += go_results.iter().filter(|(panicked, _)| *panicked).count();

        let rust = match rust {
            Ok(f) => f,
            // Go parses a table whose sample count wraps around, and then
            // each evaluation indexes out of range and panics. Rust gives a
            // parse error for that table.
            Err(_) if all_panic => continue,
            Err(e) => {
                differences.push(format!("go parses, rust does not ({e}): {label}"));
                continue;
            }
        };
        if rust.num_outputs() as i64 != i64::from(go_outputs) {
            differences.push(format!(
                "num_outputs go {go_outputs} rust {}: {label}",
                rust.num_outputs()
            ));
        }
        for (input, (panicked, want)) in inputs.iter().zip(&go_results) {
            if *panicked {
                differences.push(format!("go panics at {input:?} and rust parses: {label}"));
                continue;
            }
            let got = rust.eval(input);
            let same_bits = got.len() == want.len()
                && got
                    .iter()
                    .zip(want)
                    .all(|(a, b)| a.to_bits() == b.to_bits());
            exact += usize::from(same_bits);
            if !(got.len() == want.len() && got.iter().zip(want).all(|(&a, &b)| near(a, b))) {
                differences.push(format!("at {input:?} go {want:?} rust {got:?}: {label}"));
            }
        }
    }
    eprintln!(
        "differential: {total} functions compared ({parsed} parse in Go), {evals} evaluations: {exact} bit-exact, {} near, {go_panics} Go panics, {} differences",
        evals - exact - go_panics - differences.len().min(evals - exact - go_panics),
        differences.len()
    );
    eprintln!(
        "differential: {accepted_bounds} functions with the accepted empty-/Bounds difference"
    );
    assert_eq!(
        accepted_bounds, 1,
        "the empty-/Bounds rule must apply to its one case only"
    );
    for d in differences.iter().take(40) {
        eprintln!("  {d:.400}");
    }
    assert!(
        differences.is_empty(),
        "{} differences from Go",
        differences.len()
    );
}
