//! Differential test of the reader against Go. Go `pkg/xls/portxls_test.go`
//! records, for each input, `IsXLS` and a transcript of every field of the
//! parsed workbook (or the error), and the code-page decoder on byte
//! strings:
//!
//!     OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/xls -run 'TestRecordXLS|TestRecordXLSCodePages'
//!     OMNIDOC_RECORD_DIR=/abs/dir cargo test --release -p omnidoc-xls --test reader -- --nocapture
//!
//! With no `OMNIDOC_RECORD_DIR` the test does nothing. `CASE=name` shows the
//! transcripts of one case.

#[path = "../../xlsx/tests/common/mod.rs"]
mod common;

use common::{dump, hb, hx, Reader};

fn record_file(name: &str, magic: &[u8]) -> Option<Vec<u8>> {
    let dir = std::env::var_os("OMNIDOC_RECORD_DIR")?;
    let path = std::path::Path::new(&dir).join(name);
    let file = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    assert_eq!(&file[..8], magic);
    Some(file)
}

/// Go `xlsTranscript`: a dump past 1 MiB is its length and FNV-1a hash.
fn transcript(data: &[u8]) -> String {
    let mut d = dump(&omnidoc_xls::open_bytes(data));
    if d.len() > 1 << 20 {
        let h = d.bytes().fold(14_695_981_039_346_656_037_u64, |h, c| {
            (h ^ u64::from(c)).wrapping_mul(1_099_511_628_211)
        });
        d = format!("big {} {h:016x}\n", d.len());
    }
    format!("isxls={}\n{d}", omnidoc_xls::is_xls(data))
}

fn first_difference(name: &str, want: &str, got: &str) -> String {
    let line = want
        .lines()
        .zip(got.lines())
        .position(|(a, b)| a != b)
        .unwrap_or(want.lines().count().min(got.lines().count()));
    let show = |t: &str| {
        t.lines()
            .nth(line)
            .unwrap_or("<end>")
            .chars()
            .take(300)
            .collect::<String>()
    };
    format!(
        "{name}: line {line}\n  go   {}\n  rust {}",
        show(want),
        show(got)
    )
}

#[test]
fn workbooks() {
    let Some(file) = record_file("xls.bin", b"XLSR1\0\0\0") else {
        return;
    };
    let only = std::env::var("CASE").ok();
    let mut r = Reader(&file[8..]);
    let (mut n, mut same, mut errors) = (0, 0, 0);
    let mut differ = Vec::new();
    while !r.0.is_empty() {
        let name = String::from_utf8(r.bytes().to_vec()).unwrap();
        let data = r.bytes();
        let want = String::from_utf8(r.bytes().to_vec()).unwrap();
        if only.as_ref().is_some_and(|o| *o != name) {
            continue;
        }
        n += 1;
        let got = transcript(data);
        if only.is_some() {
            eprintln!("--- go\n{want}--- rust\n{got}");
        }
        if want.lines().nth(1).is_some_and(|l| l.starts_with("error ")) {
            errors += 1;
        }
        if got == want {
            same += 1;
        } else {
            differ.push(first_difference(&name, &want, &got));
        }
    }
    eprintln!(
        "workbooks: {n} cases ({errors} errors), {same} equal, {} differ",
        differ.len()
    );
    for d in differ.iter().take(30) {
        eprintln!("{d}");
    }
    assert!(
        differ.is_empty(),
        "{} workbooks differ from Go",
        differ.len()
    );
}

#[test]
fn code_pages() {
    let Some(file) = record_file("xls-cp.bin", b"XLSCP1\0\0") else {
        return;
    };
    let mut r = Reader(&file[8..]);
    let (mut n, mut same) = (0, 0);
    let mut differ = Vec::new();
    while !r.0.is_empty() {
        let cp = r.bytes();
        let cp = u16::from_le_bytes([cp[0], cp[1]]);
        let input = r.bytes();
        let want = String::from_utf8(r.bytes().to_vec()).unwrap();
        n += 1;
        let got = omnidoc_xls::decode_code_page(cp, input);
        if got == want {
            same += 1;
        } else {
            differ.push(format!(
                "cp {cp} {}: go {} rust {}",
                hb(input),
                hx(&want),
                hx(&got)
            ));
        }
    }
    eprintln!(
        "code pages: {n} inputs, {same} equal, {} differ",
        differ.len()
    );
    for d in differ.iter().take(40) {
        eprintln!("{d}");
    }
    assert!(differ.is_empty(), "{} inputs differ from Go", differ.len());
}
