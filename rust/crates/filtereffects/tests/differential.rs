//! Differential test against Go (parity unit 3). Go
//! `pkg/internal/html/portfx_test.go` parses each string literal of the Go
//! filter, CSS and layout tests as a filter value, with a fixed length
//! resolver. The recording is committed.

use omnidoc_filtereffects::{parse, Function};

/// The resolver of the Go recorder: `px`, `pt`, `em` (16 px), and `0`.
fn length(tok: &str) -> Option<f64> {
    let (num, scale) = if let Some(n) = tok.strip_suffix("px").or_else(|| tok.strip_suffix("pt")) {
        (n, 1.0)
    } else if let Some(n) = tok.strip_suffix("em") {
        (n, 16.0)
    } else {
        return (tok == "0").then_some(0.0);
    };
    omnidoc_gostd::parse_float(num)
        .filter(|v| v.is_finite())
        .map(|v| v * scale)
}

/// A function as the Go struct: kind, ref, (amount, angle, deviation, dx,
/// dy), colour.
fn flat(f: &Function) -> (u8, String, [f64; 5], String) {
    let amount = |kind, a: f64| (kind, String::new(), [a, 0.0, 0.0, 0.0, 0.0], String::new());
    match f {
        Function::Url(r) => (0, r.clone(), [0.0; 5], String::new()),
        Function::Blur(s) => (1, String::new(), [0.0, 0.0, *s, 0.0, 0.0], String::new()),
        Function::DropShadow {
            dx,
            dy,
            std_deviation,
            color,
        } => (
            2,
            String::new(),
            [0.0, 0.0, *std_deviation, *dx, *dy],
            color.clone(),
        ),
        Function::Brightness(a) => amount(3, *a),
        Function::Contrast(a) => amount(4, *a),
        Function::Grayscale(a) => amount(5, *a),
        Function::Sepia(a) => amount(6, *a),
        Function::Saturate(a) => amount(7, *a),
        Function::HueRotate(deg) => (8, String::new(), [0.0, *deg, 0.0, 0.0, 0.0], String::new()),
        Function::Invert(a) => amount(9, *a),
        Function::Opacity(a) => amount(10, *a),
    }
}

#[test]
fn differential() {
    let mut data: &[u8] = include_bytes!("data/filtereffects-cases.bin");
    let mut take = |n: usize| {
        let (head, tail) = data.split_at(n);
        data = tail;
        head
    };
    assert_eq!(take(6), b"OFXV1\0");
    let u32_of = |b: &[u8]| u32::from_le_bytes(b.try_into().unwrap()) as usize;
    let cases = u32_of(take(4));
    let (mut valid, mut differences) = (0, Vec::new());
    for _ in 0..cases {
        let n = u32_of(take(4));
        let value = String::from_utf8_lossy(take(n)).into_owned();
        let ok = take(1)[0] != 0;
        let mut go = Vec::new();
        for _ in 0..u32_of(take(4)) {
            let kind = take(1)[0];
            let n = u32_of(take(4));
            let reference = String::from_utf8_lossy(take(n)).into_owned();
            let nums: [f64; 5] =
                std::array::from_fn(|_| f64::from_le_bytes(take(8).try_into().unwrap()));
            let n = u32_of(take(4));
            go.push((
                kind,
                reference,
                nums,
                String::from_utf8_lossy(take(n)).into_owned(),
            ));
        }
        let rust = parse(&value, &length);
        valid += usize::from(ok && !go.is_empty());
        if rust.is_some() != ok
            || rust
                .as_ref()
                .is_some_and(|r| r.iter().map(flat).collect::<Vec<_>>() != go)
        {
            differences.push(format!("{value:?}: go {ok} {go:?}, rust {rust:?}"));
        }
    }
    assert!(data.is_empty());
    eprintln!(
        "filtereffects differential: {cases} values ({valid} give functions), {} differences",
        differences.len()
    );
    for d in differences.iter().take(20) {
        eprintln!("  {d:.300}");
    }
    assert!(differences.is_empty());
}
