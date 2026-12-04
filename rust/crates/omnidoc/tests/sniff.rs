//! Differential test of `omnidoc_gostd::sniff::detect_content_type`
//! against Go `http.DetectContentType`. Go `TestRecordSniff`
//! (`pkg/omnidoc/portpptxfront_test.go`) records each signature with its
//! variants (case, white space before it, a short copy, a long tail) and
//! random inputs:
//!
//!     OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/omnidoc -run TestRecordSniff
//!     OMNIDOC_RECORD_DIR=/abs/dir cargo test --release -p omnidoc --test sniff -- --nocapture

use omnidoc_gostd::sniff::detect_content_type;

#[test]
fn sniff() {
    let Some(dir) = std::env::var_os("OMNIDOC_RECORD_DIR") else {
        return;
    };
    let file: &'static [u8] = std::fs::read(std::path::Path::new(&dir).join("sniff.bin"))
        .expect("sniff.bin")
        .leak();
    assert_eq!(&file[..8], b"SNIFF1\0\0");
    let mut rest = &file[8..];
    let next = |rest: &mut &'static [u8]| {
        let n = u32::from_le_bytes(rest[..4].try_into().unwrap()) as usize;
        let b = &rest[4..4 + n];
        *rest = &rest[4 + n..];
        b
    };
    let (mut n, mut differ) = (0, Vec::new());
    while !rest.is_empty() {
        let input = next(&mut rest);
        let want = std::str::from_utf8(next(&mut rest)).unwrap();
        n += 1;
        let got = detect_content_type(input);
        if got != want {
            differ.push(format!(
                "{:?}: go {want} rust {got}",
                String::from_utf8_lossy(&input[..input.len().min(40)])
            ));
        }
    }
    eprintln!("sniff: {n} inputs, {} differ", differ.len());
    for d in differ.iter().take(20) {
        eprintln!("{d}");
    }
    assert!(differ.is_empty());
}
