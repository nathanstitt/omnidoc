//! Differential test against Go. Go
//! `pkg/internal/filter/portcases_test.go` records each case with the Go
//! result:
//!
//!     OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/internal/filter -run TestRecordFilterCases
//!     OMNIDOC_RECORD_DIR=/abs/dir cargo test -p omnidoc-filter --test differential -- --nocapture
//!
//! With no `OMNIDOC_RECORD_DIR` the test `differential` does nothing.
//!
//! The CCITT cases are also committed (`tests/data/ccitt-cases.bin`, written
//! by the same Go test), so `ccitt_cases` runs with no Go toolchain. It covers
//! the Go tests of `ccitt_test.go`: those are round trips through a test
//! encoder, and the recorded cases hold the encoder output and the Go result.

use omnidoc_filter::{decode_with_limit, CcittParams, ErrorKind, Params, Stage, MAX_DECODED_SIZE};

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
    fn u32(&mut self) -> u32 {
        u32::from_le_bytes(self.take(4).try_into().unwrap())
    }
    fn i64(&mut self) -> i64 {
        i64::from_le_bytes(self.take(8).try_into().unwrap())
    }
    fn bytes(&mut self) -> &'a [u8] {
        let n = self.u32() as usize;
        self.take(n)
    }
}

#[test]
fn differential() {
    let Some(dir) = std::env::var_os("OMNIDOC_RECORD_DIR") else {
        eprintln!("differential: skipped (OMNIDOC_RECORD_DIR is not set)");
        return;
    };
    let path = std::path::Path::new(&dir).join("filter-cases.bin");
    let file = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    compare("differential", &file);
}

#[test]
fn ccitt_cases() {
    compare("ccitt_cases", include_bytes!("data/ccitt-cases.bin"));
}

fn compare(label: &str, file: &[u8]) {
    let mut r = Reader(file);
    assert_eq!(r.take(6), b"OFCV2\0");
    let total = r.u32();

    let mut by_kind = [0usize; 6];
    let mut differences = Vec::new();
    let mut known_truncation = 0usize;
    for index in 0..total {
        let stages: Vec<Stage> = (0..r.u32())
            .map(|_| {
                let name = String::from_utf8(r.bytes().to_vec()).unwrap();
                let (predictor, colors, bits_per_component, columns) =
                    (r.i64(), r.i64(), r.i64(), r.i64());
                let (has_ec, ec) = (r.u8(), r.i64());
                let has_ccitt = r.u8() != 0;
                let ccitt = CcittParams {
                    k: r.i64(),
                    columns: r.i64(),
                    rows: r.i64(),
                    black_is_1: r.u8() != 0,
                    encoded_byte_align: r.u8() != 0,
                    end_of_block: r.u8() != 0,
                };
                let params = Params {
                    predictor,
                    colors,
                    bits_per_component,
                    columns,
                    early_change: (has_ec != 0).then_some(ec),
                    ccitt: has_ccitt.then_some(ccitt),
                };
                Stage { name, params }
            })
            .collect();
        let limit = match r.i64() {
            0 => MAX_DECODED_SIZE,
            n => n as u64,
        };
        let input = r.bytes();
        let go_kind = r.u8();
        let go_out = r.bytes();
        by_kind[usize::from(go_kind)] += 1;

        let got = decode_with_limit(input, &stages, limit);
        let same = match (&got, go_kind) {
            (Ok(out), 0) if **out == *go_out => true,
            // Accepted Go defect (PARITY-CONTRACT.md, 2026-12-01). On a
            // truncated deflate stream, Go `compress/flate` drops a last match
            // whose bits end exactly at the end of the data. The Rust decoder
            // emits it. The Rust output is the Go output and then the bytes
            // of that one match (258 at most).
            (Ok(out), 0) => {
                let last = stages.last().map(|s| s.name.as_str());
                let known = matches!(last, Some("FlateDecode" | "Fl"))
                    && out.len() > go_out.len()
                    && out.len() - go_out.len() <= 258
                    && out.starts_with(go_out);
                known_truncation += usize::from(known);
                known
            }
            (Err(e), 1) => e.kind() == ErrorKind::Unsupported,
            (Err(e), 2) => e.kind() == ErrorKind::TooLarge,
            // 4: Go panics (index out of range) and the page-level recover
            // catches it. Rust returns an error.
            (Err(e), 3 | 4) => e.kind() == ErrorKind::Malformed,
            (Err(e), 5) => e.kind() == ErrorKind::Ccitt,
            _ => false,
        };
        if !same {
            let rust = match &got {
                Ok(out) => format!("ok, {} bytes", out.len()),
                Err(e) => format!("{:?}: {e}", e.kind()),
            };
            differences.push(format!(
                "case {index} {stages:?} input {} bytes: go kind {go_kind} ({} bytes), rust {rust}",
                input.len(),
                go_out.len(),
            ));
        }
    }
    eprintln!(
        "{label}: {total} cases compared (go: ok {} unsupported {} too-large {} error {} panic {} ccitt-error {}), {} differences, {known_truncation} with the accepted truncated-match difference",
        by_kind[0],
        by_kind[1],
        by_kind[2],
        by_kind[3],
        by_kind[4],
        by_kind[5],
        differences.len()
    );
    for d in differences.iter().take(30) {
        eprintln!("  {d}");
    }
    assert!(
        differences.is_empty(),
        "{} of {total} cases differ from Go",
        differences.len()
    );
}
