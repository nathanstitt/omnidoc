//! Differential test of format detection and the format words against Go.
//! Go `pkg/omnidoc/portdetect_test.go` records `DetectFormat` on each test
//! file (with five hints), built inputs and damaged variants, then
//! `ParseFormat`, `FormatFromMIME`, `FormatFromPath`, `MIME` and
//! `CanConvert` on lists of words:
//!
//!     OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/omnidoc -run TestRecordDetect
//!     OMNIDOC_RECORD_DIR=/abs/dir cargo test -p omnidoc --test detect -- --nocapture
//!
//! With no `OMNIDOC_RECORD_DIR` the test does nothing.

use std::fmt::Write;

use omnidoc::{can_convert, detect_format, Format};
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

fn q(f: Format) -> String {
    quote(f.as_str())
}

fn go_err<E: std::fmt::Display>(r: Result<(), E>) -> String {
    match r {
        Ok(()) => "<nil>".into(),
        Err(e) => e.to_string(),
    }
}

/// Go `filepath.Base` of a slash path.
fn base(name: &str) -> &str {
    let name = name.trim_end_matches('/');
    match name.rfind('/') {
        Some(i) => &name[i + 1..],
        None if name.is_empty() => ".",
        None => name,
    }
}

fn transcript(data: &[u8], name: &str) -> String {
    let mut b = String::new();
    for h in ["", "x.pdf", "photo.bin", "notes.TXT", base(name)] {
        let _ = writeln!(b, "{}: {}", quote(h), q(detect_format(data, h)));
    }
    b
}

fn words() -> String {
    let mut w = String::new();
    for s in [
        "pdf",
        "PDF",
        " .Docx ",
        "html",
        "htm",
        "XHTML",
        "markdown",
        "md",
        "text",
        "txt",
        "plain",
        "csv",
        "tsv",
        "tab",
        "xlsx",
        "xlsm",
        "xls",
        "rtf",
        "pptx",
        "pptm",
        "epub",
        "png",
        "jpeg",
        "jpg",
        "heic",
        "heif",
        "webp",
        "svg",
        "svgz",
        "",
        "doc",
        "..pdf",
        "\u{a0}pdf\u{2003}",
        "PDF\u{130}",
        "ﬀ",
        "jpéG",
    ] {
        let (f, e) = match Format::parse(s) {
            Ok(f) => (f, "<nil>".to_string()),
            Err(e) => (Format::Unknown, e.to_string()),
        };
        let _ = writeln!(w, "parse {}: {} {e}", quote(s), q(f));
    }
    for s in [
        "application/pdf",
        "application/x-pdf",
        "Application/PDF",
        "text/html; charset=utf-8",
        "text/html;",
        "text/html ;x",
        " TEXT/PLAIN ",
        "text/plain;charset=\"",
        "text/x-unknown",
        "text/",
        "text",
        "application/xhtml+xml",
        "text/markdown",
        "text/x-markdown",
        "text/csv",
        "application/csv",
        "text/tab-separated-values",
        "application/rtf",
        "text/rtf",
        "application/epub+zip",
        "image/png",
        "image/jpeg",
        "image/jpg",
        "image/heic",
        "image/heif",
        "image/webp",
        "image/svg+xml",
        "application/vnd.ms-excel",
        "application/msword",
        "application/vnd.ms-word",
        "application/vnd.ms-powerpoint",
        "image/heic-sequence",
        "image/heif-sequence",
        "application/zip",
        "application/octet-stream",
        "application/json",
        "",
        ";",
        "image/png;;",
        "TEXT/Ｈtml",
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        "\u{a0}text/csv",
        "text/csv\u{2028}",
    ] {
        let _ = writeln!(w, "mime {}: {}", quote(s), q(Format::from_mime(s)));
    }
    for s in [
        "a.pdf",
        "A.PDF",
        "dir/x.docx",
        "x.htm",
        "x.html",
        "x.xhtml",
        "x.md",
        "x.markdown",
        "x.txt",
        "x.text",
        "x.csv",
        "x.tsv",
        "x.tab",
        "x.xlsx",
        "x.xlsm",
        "x.xls",
        "x.rtf",
        "x.pptx",
        "x.pptm",
        "x.epub",
        "x.png",
        "x.jpg",
        "x.jpeg",
        "x.heic",
        "x.heif",
        "x.webp",
        "x.svg",
        "x.svgz",
        "x",
        "x.",
        ".pdf",
        "dir.pdf/x",
        "x.tar.gz",
        "",
        "x.PDF\u{130}",
        "dir/.svg",
        "x.Ｐdf",
    ] {
        let _ = writeln!(w, "path {}: {}", quote(s), q(Format::from_path(s)));
    }
    let all: Vec<Format> = std::iter::once(Format::Unknown)
        .chain(Format::all().iter().copied())
        .collect();
    for &from in &all {
        let _ = writeln!(
            w,
            "mime-of {}: {} in={} out={}",
            q(from),
            quote(from.mime()),
            from.valid_input(),
            from.valid_output()
        );
        for &to in &all {
            let _ = writeln!(
                w,
                "convert {} {}: {}",
                q(from),
                q(to),
                go_err(can_convert(from, to))
            );
        }
    }
    w
}

#[test]
fn detect() {
    let Ok(dir) = std::env::var("OMNIDOC_RECORD_DIR") else {
        return;
    };
    let data = std::fs::read(format!("{dir}/detect-cases.bin")).expect("detect-cases.bin");
    let n = u32::from_le_bytes(data[..4].try_into().unwrap());
    let mut r = Reader(&data[4..]);
    let mut differences = 0;
    let mut detected = std::collections::BTreeMap::<String, usize>::new();
    for _ in 0..n {
        let name = String::from_utf8_lossy(r.bytes()).into_owned();
        let input = r.bytes();
        let want = std::str::from_utf8(r.bytes()).unwrap();
        let got = transcript(input, &name);
        let first = want.lines().next().unwrap_or("").to_string();
        *detected
            .entry(first.rsplit(": ").next().unwrap_or("").to_string())
            .or_default() += 1;
        if got != want {
            differences += 1;
            if differences <= 8 {
                let line = got
                    .lines()
                    .zip(want.lines())
                    .find(|(g, w)| g != w)
                    .map(|(g, w)| format!("got  {g}\nwant {w}"))
                    .unwrap_or_default();
                eprintln!("{name}:\n{line}");
            }
        }
    }
    let want_words = std::str::from_utf8(r.bytes()).unwrap();
    let got_words = words();
    let mut word_differences = 0;
    for (g, w) in got_words.lines().zip(want_words.lines()) {
        if g != w {
            word_differences += 1;
            eprintln!("got  {g}\nwant {w}");
        }
    }
    if got_words.lines().count() != want_words.lines().count() {
        word_differences += 1;
        eprintln!(
            "word lines: got {}, want {}",
            got_words.lines().count(),
            want_words.lines().count()
        );
    }
    eprintln!(
        "detect: {n} inputs, {differences} differences (with no hint, Go gives {detected:?}); words: {} lines, {word_differences} differences",
        want_words.lines().count()
    );
    assert_eq!(
        differences + word_differences,
        0,
        "the detection differs from Go"
    );
}
