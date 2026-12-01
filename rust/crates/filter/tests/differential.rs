//! Differential test against Go. Go
//! `pkg/internal/filter/portcases_test.go` records each case with the Go
//! result:
//!
//!     OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/internal/filter -run TestRecordFilterCases
//!     OMNIDOC_RECORD_DIR=/abs/dir cargo test -p omnidoc-filter --test differential -- --nocapture
//!
//! With no `OMNIDOC_RECORD_DIR` the test does nothing.

use omnidoc_filter::{decode_with_limit, ErrorKind, Params, Stage, MAX_DECODED_SIZE};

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
    let mut r = Reader(&file);
    assert_eq!(r.take(6), b"OFCV1\0");
    let total = r.u32();

    let mut by_kind = [0usize; 5];
    let mut differences = Vec::new();
    let mut known_truncation = 0usize;
    for index in 0..total {
        let stages: Vec<Stage> = (0..r.u32())
            .map(|_| {
                let name = String::from_utf8(r.bytes().to_vec()).unwrap();
                let (predictor, colors, bits_per_component, columns) =
                    (r.i64(), r.i64(), r.i64(), r.i64());
                let (has_ec, ec) = (r.u8(), r.i64());
                let early_change = (has_ec != 0).then_some(ec);
                Stage {
                    name,
                    params: Params {
                        predictor,
                        colors,
                        bits_per_component,
                        columns,
                        early_change,
                    },
                }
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
            // PENDING owner decision (PARITY-CONTRACT.md, "Open triage"). On a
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
            _ => false,
        };
        if !same {
            let names: Vec<&str> = stages.iter().map(|s| s.name.as_str()).collect();
            let rust = match &got {
                Ok(out) => format!("ok, {} bytes", out.len()),
                Err(e) => format!("{:?}: {e}", e.kind()),
            };
            differences.push(format!(
                "case {index} {names:?} params {:?} input {} bytes: go kind {go_kind} ({} bytes), rust {rust}",
                stages.iter().map(|s| &s.params).collect::<Vec<_>>(),
                input.len(),
                go_out.len(),
            ));
        }
    }
    eprintln!(
        "differential: {total} cases compared (go: ok {} unsupported {} too-large {} error {} panic {}), {} differences",
        by_kind[0], by_kind[1], by_kind[2], by_kind[3], by_kind[4],
        differences.len()
    );
    eprintln!("differential: {known_truncation} cases have the known truncated-match difference (pending decision)");
    for d in differences.iter().take(40) {
        eprintln!("  {d}");
    }
    assert!(
        differences.is_empty(),
        "{} of {total} cases differ from Go",
        differences.len()
    );
    eprintln!("differential: {known_truncation} cases have the known truncated-match difference (pending decision)");
}
