//! The structure writers against Go: `TestRecordWriters`
//! (`pkg/omnidoc/portwrite_test.go`) opens each document with bundled fonts
//! and records the output and the log lines of each writer.

use std::fmt::Write as _;
use std::sync::{Arc, Mutex};

use omnidoc::{CsvOptions, Document, Format, OpenOptions};
use omnidoc_gostd::quote;

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn u32(&mut self) -> u32 {
        let (n, tail) = self.0.split_at(4);
        self.0 = tail;
        u32::from_le_bytes(n.try_into().unwrap())
    }
    fn bytes(&mut self) -> &'a [u8] {
        let n = self.u32() as usize;
        let (head, tail) = self.0.split_at(n);
        self.0 = tail;
        head
    }
    fn text(&mut self) -> String {
        String::from_utf8(self.bytes().to_vec()).unwrap()
    }
}

type WriteFn = fn(&Document, &mut Vec<u8>, omnidoc::Logf) -> Result<(), omnidoc::Error>;

const WRITERS: [(&str, WriteFn); 2] = [
    ("csv", |d, out, logf| {
        d.write_csv(out, &CsvOptions { logf: Some(logf) })
    }),
    ("tsv", |d, out, logf| {
        d.write_tsv(out, &CsvOptions { logf: Some(logf) })
    }),
];

fn transcript(format: Format, data: &[u8], sheets: &[String]) -> String {
    let mut tr = String::new();
    let opts = OpenOptions::new()
        .bundled_fonts()
        .logf(Arc::new(|_: &str| {}))
        .sheets(sheets.iter().cloned());
    let doc = match Document::open_bytes_as(format, data.to_vec(), opts) {
        Ok(d) => d,
        Err(e) => {
            let _ = writeln!(tr, "open: {e}");
            return tr;
        }
    };
    for (name, write) in WRITERS {
        let logs = Arc::new(Mutex::new(Vec::<String>::new()));
        let sink = logs.clone();
        let mut out = Vec::new();
        let r = write(
            &doc,
            &mut out,
            Arc::new(move |m: &str| sink.lock().unwrap().push(m.to_string())),
        );
        let _ = writeln!(tr, "{name} {}", quote(&String::from_utf8_lossy(&out)));
        for l in logs.lock().unwrap().iter() {
            let _ = writeln!(tr, "{name} log {}", quote(l));
        }
        if let Err(e) = r {
            let _ = writeln!(tr, "{name} error {}", quote(&e.to_string()));
        }
    }
    tr
}

/// The cases that Go does not run, with the Rust transcript.
fn fixed(name: &str) -> Option<&'static str> {
    match name {
        // The cell of 1000 x 65534 slots is over the grid budget and is
        // dropped; Go takes more than 4 GB.
        "fixed/huge-span" => Some("csv \"\\ny\\n\"\ntsv \"\\ny\\n\"\n"),
        _ => None,
    }
}

/// An open error where Go has a Go XML error and Rust has the text of its
/// own XML reader after the same context (the rule of `common/mod.rs`).
fn xml_error_text(want: &str, got: &str) -> bool {
    let (w, g) = (want.trim_end(), got.trim_end());
    if w.contains('\n') || g.contains('\n') || !w.starts_with("open: ") {
        return false;
    }
    let Some(i) = w.find("XML syntax error").or_else(|| w.find("xml: ")) else {
        return false;
    };
    g.len() > i && g.starts_with(&w[..i])
}

#[test]
fn writers() {
    let Ok(dir) = std::env::var("OMNIDOC_RECORD_DIR") else {
        return;
    };
    let data = std::fs::read(format!("{dir}/write.bin")).expect("write.bin");
    let mut r = Reader(&data);
    let n = r.u32();
    let (mut differences, mut fixed_count, mut xml_texts) = (0, 0, 0);
    let mut with_tables = 0;
    for _ in 0..n {
        let name = r.text();
        let format = Format::parse(&r.text()).unwrap();
        let joined = r.text();
        let count = r.u32() as usize;
        let sheets: Vec<String> = if count == 0 {
            Vec::new()
        } else {
            joined.split('\0').map(str::to_string).collect()
        };
        let input = r.bytes();
        let mut want = r.text();
        if let Some(rule) = fixed(&name) {
            assert_eq!(want, "fixed\n", "{name}");
            want = rule.to_string();
            fixed_count += 1;
        }
        let got = transcript(format, input, &sheets);
        with_tables += usize::from(
            got.lines()
                .any(|l| l.starts_with("csv \"") && l != "csv \"\""),
        );
        if got != want && xml_error_text(&want, &got) {
            xml_texts += 1;
        } else if got != want {
            differences += 1;
            let line = got
                .lines()
                .zip(want.lines())
                .find(|(g, w)| g != w)
                .map(|(g, w)| {
                    format!(
                        "got  {}\nwant {}",
                        &g[..g.len().min(400)],
                        &w[..w.len().min(400)]
                    )
                })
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
    eprintln!(
        "write.bin: {n} cases ({with_tables} with CSV output, {fixed_count} fixed, {xml_texts} XML error texts by rule), {differences} differ"
    );
    assert_eq!(differences, 0);
}
