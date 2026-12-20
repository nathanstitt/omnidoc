//! The inputs that the fuzz target `xls_reader` found, replayed with the
//! call of the target. A file is `<target>-<n>.bin`; each must give `Ok`
//! or `Err`, never a panic.

use std::path::Path;

/// The regression files of `target`, in name order.
fn inputs(target: &str) -> Vec<std::path::PathBuf> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fuzz_regressions");
    let prefix = format!("{target}-");
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with(&prefix) && n.ends_with(".bin"))
        })
        .collect();
    files.sort();
    files
}

// Seven .xls files of 11 KB whose used range is 1.4 million to 6.2 million
// cells (a cell far from the others). Each padding cell made and dropped a
// new style; see `omnidoc_xlsx::Cell::default`.
#[test]
fn xls_reader_inputs_open() {
    let files = inputs("xls_reader");
    assert_eq!(files.len(), 7);
    for file in files {
        let data = std::fs::read(&file).unwrap();
        let wb = omnidoc_xls::open_bytes(&data);
        assert!(wb.is_ok(), "{}: {:?}", file.display(), wb.err());
    }
}
