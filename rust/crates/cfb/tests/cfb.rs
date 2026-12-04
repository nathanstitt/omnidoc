//! Differential test of the CFB reader against Go. Go
//! `pkg/internal/cfb/portcfb_test.go` records a text transcript of `Open`,
//! `List`, `ReadStream`, `Has` and `HasStream` for each input:
//!
//!     OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/internal/cfb -run TestRecordCFB
//!     OMNIDOC_RECORD_DIR=/abs/dir cargo test -p omnidoc-cfb --test cfb -- --nocapture
//!
//! With no `OMNIDOC_RECORD_DIR` the test does nothing.

use std::fmt::Write;

use omnidoc_cfb::File;
use omnidoc_gostd::quote;

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn bytes(&mut self) -> &'a [u8] {
        let (n, tail) = self.0.split_at(4);
        let n = u32::from_le_bytes(n.try_into().unwrap()) as usize;
        let (head, tail) = tail.split_at(n);
        self.0 = tail;
        head
    }
}

/// Go `%q` of a `[]string`.
fn quote_path(path: &[String]) -> String {
    let words: Vec<String> = path.iter().map(|p| quote(p)).collect();
    format!("[{}]", words.join(" "))
}

fn fnv64a(data: &[u8]) -> u64 {
    data.iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    })
}

fn result<T>(r: &Result<T, omnidoc_cfb::Error>) -> String {
    match r {
        Ok(_) => "<nil>".into(),
        Err(e) => e.to_string(),
    }
}

/// The Go `cfbTranscript`.
fn transcript(data: &[u8]) -> String {
    let mut b = String::new();
    let f = match File::open(data) {
        Ok(f) => f,
        Err(e) => {
            let _ = writeln!(b, "open: {e}");
            return b;
        }
    };
    fn walk(f: &File, b: &mut String, path: &[String], depth: usize) {
        let refs: Vec<&str> = path.iter().map(String::as_str).collect();
        let entries = match f.list(&refs) {
            Ok(e) => e,
            Err(e) => {
                let _ = writeln!(b, "list {}: {e}", quote_path(path));
                return;
            }
        };
        for e in entries {
            let mut p = path.to_vec();
            p.push(e.name.clone());
            let qp = quote_path(&p);
            let _ = writeln!(b, "entry {qp} storage={} size={}", e.is_storage, e.size);
            if e.is_storage {
                if depth < 4 {
                    walk(f, b, &p, depth + 1);
                }
                continue;
            }
            let refs: Vec<&str> = p.iter().map(String::as_str).collect();
            match f.read_stream(&refs) {
                Ok(got) => {
                    let _ = writeln!(b, "read {qp}: {} bytes {:016x}", got.len(), fnv64a(&got));
                }
                Err(e) => {
                    let _ = writeln!(b, "read {qp}: {e}");
                }
            }
        }
    }
    walk(&f, &mut b, &[], 0);
    let probes: [&[&str]; 7] = [
        &["Workbook"],
        &["workbook"],
        &["Book"],
        &["Store"],
        &["store", "inner"],
        &["Workbook", "X"],
        &["C"],
    ];
    for p in probes {
        let owned: Vec<String> = p.iter().map(|s| s.to_string()).collect();
        let _ = writeln!(
            b,
            "probe {}: has={} stream={} read={}",
            quote_path(&owned),
            f.has(p),
            f.has_stream(p),
            result(&f.read_stream(p))
        );
    }
    b
}

#[test]
fn cfb() {
    let Ok(dir) = std::env::var("OMNIDOC_RECORD_DIR") else {
        return;
    };
    let data = std::fs::read(format!("{dir}/cfb-cases.bin")).expect("cfb-cases.bin");
    let mut r = Reader(&data);
    let n = u32::from_le_bytes(r.0[..4].try_into().unwrap());
    r.0 = &r.0[4..];
    let (mut opened, mut differences) = (0, 0);
    for _ in 0..n {
        let name = String::from_utf8_lossy(r.bytes()).into_owned();
        let input = r.bytes();
        let want = std::str::from_utf8(r.bytes()).unwrap();
        let got = transcript(input);
        if !want.starts_with("open:") {
            opened += 1;
        }
        if got != want {
            differences += 1;
            if differences <= 5 {
                let line = got
                    .lines()
                    .zip(want.lines())
                    .find(|(g, w)| g != w)
                    .map(|(g, w)| format!("got  {g}\nwant {w}"))
                    .unwrap_or_else(|| {
                        format!(
                            "got {} lines, want {}",
                            got.lines().count(),
                            want.lines().count()
                        )
                    });
                eprintln!("{name}:\n{line}");
            }
        }
    }
    eprintln!("cfb: {n} inputs ({opened} opened by Go), {differences} differences");
    assert_eq!(differences, 0, "the CFB reads differ from Go");
}
