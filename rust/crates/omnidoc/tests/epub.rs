//! Differential test of the EPUB reader against Go. Go
//! `pkg/internal/epub/portepub_test.go` records, for each book, the fields
//! of the book or the error, and `Resource` on a list of references:
//!
//!     OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/internal/epub -run TestRecordEPUB
//!     OMNIDOC_RECORD_DIR=/abs/dir cargo test --release -p omnidoc --test epub -- --nocapture
//!
//! `epub_frontend` replays Go `TestRecordEPUBFrontend`
//! (`pkg/omnidoc/portepubfront_test.go`) with the harness of
//! `tests/common`.
//!
//! An error from the XML reader of the package document is compared to the
//! end of `malformed package document: `: the two XML readers give other
//! texts. `CASE=name` shows the transcripts of one case.

mod common;

use std::fmt::Write;

use omnidoc::differential::{epub_html, Book};
use omnidoc::Format;

#[test]
fn epub_frontend() {
    common::frontend("epub-frontend.bin", Format::Epub, Some(epub_html));
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn bytes(&mut self) -> &'a [u8] {
        let (n, tail) = self.0.split_at(4);
        let n = u32::from_le_bytes(n.try_into().unwrap()) as usize;
        let (b, tail) = tail.split_at(n);
        self.0 = tail;
        b
    }
}

fn hb(b: &[u8]) -> String {
    let mut out = String::from("x");
    for c in b {
        write!(out, "{c:02x}").unwrap();
    }
    out
}

fn transcript(data: &[u8], budget: usize, probes: &[String]) -> String {
    let book = if budget > 0 {
        Book::open_with_budget(data, budget)
    } else {
        Book::open_bytes(data)
    };
    let mut b = String::new();
    match book {
        Err(e) => writeln!(b, "error {}", hb(e.to_string().as_bytes())).unwrap(),
        Ok(book) => {
            writeln!(b, "title {}", hb(book.title.as_bytes())).unwrap();
            for c in &book.chapters {
                writeln!(b, "chapter {}", hb(c)).unwrap();
            }
            for s in &book.stylesheet_refs {
                writeln!(b, "css {}", hb(s)).unwrap();
            }
            for s in &book.inline_css {
                writeln!(b, "style {}", hb(s)).unwrap();
            }
            writeln!(
                b,
                "cover {} {} {}",
                hb(book.cover_href.as_bytes()),
                hb(book.cover_media_type.as_bytes()),
                book.cover_in_spine
            )
            .unwrap();
            // Go converts each byte string to a string; a reference that is
            // not UTF-8 is not in a recorded probe list.
            let mut refs: Vec<Vec<u8>> = vec![book.cover_href.clone().into_bytes()];
            refs.extend(book.stylesheet_refs.iter().cloned());
            refs.extend(probes.iter().map(|p| p.clone().into_bytes()));
            for r in refs {
                let found = std::str::from_utf8(&r).ok().and_then(|s| book.resource(s));
                writeln!(
                    b,
                    "res {} {} {}",
                    hb(&r),
                    found.is_some(),
                    hb(found.unwrap_or_default())
                )
                .unwrap();
            }
        }
    }
    if b.len() > 1 << 20 {
        let h = b.bytes().fold(14_695_981_039_346_656_037_u64, |h, c| {
            (h ^ u64::from(c)).wrapping_mul(1_099_511_628_211)
        });
        b = format!("big {} {h:016x}\n", b.len());
    }
    b
}

/// An error line from the XML reader of the package document: the texts
/// are equal to the end of the prefix.
fn xml_error_text(want: &str, got: &str) -> bool {
    let prefix = hb(b"epub: not an epub file: malformed package document: ");
    let prefix = prefix.trim_end_matches('\n');
    want.starts_with(&format!("error {prefix}")) && got.starts_with(&format!("error {prefix}"))
}

#[test]
fn books() {
    let Some(dir) = std::env::var_os("OMNIDOC_RECORD_DIR") else {
        return;
    };
    let file = std::fs::read(std::path::Path::new(&dir).join("epub.bin")).expect("epub.bin");
    assert_eq!(&file[..8], b"EPUBR1\0\0");
    let only = std::env::var("CASE").ok();
    let mut r = Reader(&file[8..]);
    let (mut n, mut same, mut xml_text, mut errors) = (0, 0, 0, 0);
    let mut differ = Vec::new();
    while !r.0.is_empty() {
        let name = String::from_utf8(r.bytes().to_vec()).unwrap();
        let data = r.bytes();
        let budget = u32::from_le_bytes(r.bytes().try_into().unwrap()) as usize;
        let joined = String::from_utf8(r.bytes().to_vec()).unwrap();
        let probes: Vec<String> = if joined.is_empty() {
            Vec::new()
        } else {
            joined.split('\0').map(str::to_string).collect()
        };
        let want = String::from_utf8(r.bytes().to_vec()).unwrap();
        if only.as_ref().is_some_and(|o| *o != name) {
            continue;
        }
        n += 1;
        let got = transcript(data, budget, &probes);
        if only.is_some() {
            eprintln!("--- go\n{want}--- rust\n{got}");
        }
        if want.starts_with("error ") {
            errors += 1;
        }
        if got == want {
            same += 1;
        } else if xml_error_text(&want, &got) {
            xml_text += 1;
        } else {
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
            differ.push(format!(
                "{name}: line {line}\n  go   {}\n  rust {}",
                show(&want),
                show(&got)
            ));
        }
    }
    eprintln!(
        "epub: {n} cases ({errors} errors), {same} equal, {} differ; rules: {xml_text} XML error texts",
        differ.len()
    );
    for d in differ.iter().take(30) {
        eprintln!("{d}");
    }
    assert!(differ.is_empty(), "{} books differ from Go", differ.len());
}
