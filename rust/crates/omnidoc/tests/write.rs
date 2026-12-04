//! The structure writers against Go: `TestRecordWriters`
//! (`pkg/omnidoc/portwrite_test.go`) opens each document with bundled fonts
//! and records the output and the log lines of each writer.

use std::fmt::Write as _;
use std::sync::{Arc, Mutex};

use std::sync::atomic::{AtomicUsize, Ordering};

use omnidoc::{CsvOptions, Document, Format, HtmlWriteOptions, MarkdownOptions, OpenOptions};
use omnidoc_gostd::quote;
use sha2::{Digest, Sha256};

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

fn md(logf: omnidoc::Logf) -> MarkdownOptions {
    MarkdownOptions {
        logf: Some(logf),
        ..Default::default()
    }
}

/// The files of an image directory: name, size and the start of the
/// SHA-256.
fn image_files(dir: &std::path::Path) -> String {
    let mut names: Vec<_> = std::fs::read_dir(dir)
        .map(|d| d.flatten().map(|e| e.file_name()).collect())
        .unwrap_or_default();
    names.sort();
    let mut out = String::new();
    for n in names {
        let b = std::fs::read(dir.join(&n)).unwrap();
        let sum = Sha256::digest(&b);
        let hex: String = sum[..4].iter().map(|x| format!("{x:02x}")).collect();
        let _ = writeln!(out, "file {} {} {hex}", n.to_string_lossy(), b.len());
    }
    out
}

fn md_img(d: &Document, out: &mut Vec<u8>, logf: omnidoc::Logf) -> Result<(), omnidoc::Error> {
    static N: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "portimg-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    let r = d.write_markdown(
        out,
        &MarkdownOptions {
            image_dir: dir.to_string_lossy().into_owned(),
            image_ref: "imgs/".into(),
            ..md(logf)
        },
    );
    out.extend_from_slice(image_files(&dir).as_bytes());
    let _ = std::fs::remove_dir_all(&dir);
    r
}

fn html(logf: omnidoc::Logf, fragment: bool) -> HtmlWriteOptions {
    HtmlWriteOptions {
        fragment,
        logf: Some(logf),
        ..Default::default()
    }
}

/// A fresh image directory.
fn image_dir() -> std::path::PathBuf {
    static N: AtomicUsize = AtomicUsize::new(0);
    std::env::temp_dir().join(format!(
        "portimg-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ))
}

fn html_img(d: &Document, out: &mut Vec<u8>, logf: omnidoc::Logf) -> Result<(), omnidoc::Error> {
    let dir = image_dir();
    let r = d.write_html(
        out,
        &HtmlWriteOptions {
            image_dir: dir.to_string_lossy().into_owned(),
            image_ref: "pics".into(),
            ..html(logf, true)
        },
    );
    out.extend_from_slice(image_files(&dir).as_bytes());
    let _ = std::fs::remove_dir_all(&dir);
    r
}

const WRITERS: [(&str, WriteFn); 9] = [
    ("csv", |d, out, logf| {
        d.write_csv(out, &CsvOptions { logf: Some(logf) })
    }),
    ("tsv", |d, out, logf| {
        d.write_tsv(out, &CsvOptions { logf: Some(logf) })
    }),
    ("md", |d, out, logf| d.write_markdown(out, &md(logf))),
    ("md60", |d, out, logf| {
        d.write_markdown(
            out,
            &MarkdownOptions {
                max_bytes: 60,
                ..md(logf)
            },
        )
    }),
    ("text", |d, out, logf| d.write_text(out, &md(logf))),
    ("html", |d, out, logf| d.write_html(out, &html(logf, false))),
    ("html-frag", |d, out, logf| {
        d.write_html(out, &html(logf, true))
    }),
    ("html-img", html_img),
    ("md-img", md_img),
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
        "fixed/huge-span" => Some(
            r#"csv "\ny\n"
tsv "\ny\n"
md "|  |\n| --- |\n| y |\n"
md log "markdown table: no header row; promoting first row to GFM header"
md60 "|  |\n| --- |\n| y |\n"
md60 log "markdown table: no header row; promoting first row to GFM header"
text " \ny\n"
html "<!DOCTYPE html>\n<html>\n<head>\n<meta charset=\"utf-8\">\n</head>\n<body>\n<table>\n  <tbody>\n    <tr>\n      <td colspan=\"1000\" rowspan=\"65534\">x</td>\n    </tr>\n    <tr>\n      <td>y</td>\n    </tr>\n  </tbody>\n</table>\n</body>\n</html>\n"
html-frag "<table>\n  <tbody>\n    <tr>\n      <td colspan=\"1000\" rowspan=\"65534\">x</td>\n    </tr>\n    <tr>\n      <td>y</td>\n    </tr>\n  </tbody>\n</table>\n"
html-img "<table>\n  <tbody>\n    <tr>\n      <td colspan=\"1000\" rowspan=\"65534\">x</td>\n    </tr>\n    <tr>\n      <td>y</td>\n    </tr>\n  </tbody>\n</table>\n"
md-img "|  |\n| --- |\n| y |\n"
md-img log "markdown table: no header row; promoting first row to GFM header"
"#,
        ),
        // Plain text has plain table cells and the alt text with no
        // Markdown escapes; Go writes Markdown there.
        "fixed/plain-text" => Some(
            r#"csv "H_1,wide header\na|b c,\n"
csv log "csvwrite: dropped 1 non-table block(s); CSV carries tables only"
tsv "H_1\twide header\na|b c\t\n"
tsv log "csvwrite: dropped 1 non-table block(s); CSV carries tables only"
md "**Cap **b****\n\n| H\\_1 | wide header |\n| --- | --- |\n| **a**\\|b <br> c |  |\n\n![a\\_b \\[c\\]](data:,x)\n"
md60 "**Cap **b****\n\n| H\\_1 | wide header |\n| --- | --- |\n| **a**\\"
text "Cap b\n\nH_1    wide header\na|b c\n\na_b [c]\n"
html "<!DOCTYPE html>\n<html>\n<head>\n<meta charset=\"utf-8\">\n</head>\n<body>\n<table>\n  <caption>Cap <strong>b</strong></caption>\n  <thead>\n    <tr>\n      <th>H_1</th>\n      <th>wide header</th>\n    </tr>\n  </thead>\n  <tbody>\n    <tr>\n      <td><strong>a</strong>|b<br>c</td>\n    </tr>\n  </tbody>\n</table>\n<p><img src=\"data:,x\" alt=\"a_b [c]\"></p>\n</body>\n</html>\n"
html-frag "<table>\n  <caption>Cap <strong>b</strong></caption>\n  <thead>\n    <tr>\n      <th>H_1</th>\n      <th>wide header</th>\n    </tr>\n  </thead>\n  <tbody>\n    <tr>\n      <td><strong>a</strong>|b<br>c</td>\n    </tr>\n  </tbody>\n</table>\n<p><img src=\"data:,x\" alt=\"a_b [c]\"></p>\n"
html-img "<table>\n  <caption>Cap <strong>b</strong></caption>\n  <thead>\n    <tr>\n      <th>H_1</th>\n      <th>wide header</th>\n    </tr>\n  </thead>\n  <tbody>\n    <tr>\n      <td><strong>a</strong>|b<br>c</td>\n    </tr>\n  </tbody>\n</table>\n<p><img src=\"pics/2d711642b726.img\" alt=\"a_b [c]\"></p>\nfile 2d711642b726.img 1 2d711642\n"
md-img "**Cap **b****\n\n| H\\_1 | wide header |\n| --- | --- |\n| **a**\\|b <br> c |  |\n\n![a\\_b \\[c\\]](imgs/2d711642b726.img)\nfile 2d711642b726.img 1 2d711642\n"
"#,
        ),
        // The data: image of a table cell goes to a file with
        // `image_dir`; Go keeps it inline.
        "fixed/cell-image-export" => Some(
            r#"csv "h\np\n"
tsv "h\np\n"
md "| h |\n| --- |\n| ![p](data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==) |\n"
md60 "| h |\n| --- |\n| ![p](data:image/png;base64,iVBORw0KGgoAAAANS"
text "h\np\n"
html "<!DOCTYPE html>\n<html>\n<head>\n<meta charset=\"utf-8\">\n</head>\n<body>\n<table>\n  <thead>\n    <tr>\n      <th>h</th>\n    </tr>\n  </thead>\n  <tbody>\n    <tr>\n      <td><img src=\"data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==\" alt=\"p\"></td>\n    </tr>\n  </tbody>\n</table>\n</body>\n</html>\n"
html-frag "<table>\n  <thead>\n    <tr>\n      <th>h</th>\n    </tr>\n  </thead>\n  <tbody>\n    <tr>\n      <td><img src=\"data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==\" alt=\"p\"></td>\n    </tr>\n  </tbody>\n</table>\n"
html-img "<table>\n  <thead>\n    <tr>\n      <th>h</th>\n    </tr>\n  </thead>\n  <tbody>\n    <tr>\n      <td><img src=\"pics/6b7fa434f92a.png\" alt=\"p\"></td>\n    </tr>\n  </tbody>\n</table>\nfile 6b7fa434f92a.png 70 6b7fa434\n"
md-img "| h |\n| --- |\n| ![p](imgs/6b7fa434f92a.png) |\nfile 6b7fa434f92a.png 70 6b7fa434\n"
"#,
        ),
        _ => None,
    }
}

/// A line `<writer> skipped <rule>`: the output of the writer is not
/// compared, by the rule.
fn skip_line(line: &str) -> Option<(&str, &str)> {
    let (writer, rest) = line.split_once(' ')?;
    let rule = rest.strip_prefix("skipped ")?;
    WRITERS
        .iter()
        .any(|(w, _)| *w == writer)
        .then_some((writer, rule))
}

/// The transcript with the lines of one writer replaced by `line`, in
/// the place of the first.
fn replace_writer(tr: &str, writer: &str, line: &str) -> String {
    let prefix = format!("{writer} ");
    let mut out = String::new();
    let mut done = false;
    for l in tr.lines() {
        if l.starts_with(&prefix) {
            if !done {
                out.push_str(line);
                out.push('\n');
                done = true;
            }
        } else {
            out.push_str(l);
            out.push('\n');
        }
    }
    out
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
    let mut skipped = std::collections::BTreeMap::<String, usize>::new();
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
        let mut got = transcript(format, input, &sheets);
        for line in want.lines() {
            let Some((writer, rule)) = skip_line(line) else {
                continue;
            };
            *skipped.entry(rule.to_string()).or_insert(0) += 1;
            got = replace_writer(&got, writer, line);
        }
        with_tables += usize::from(
            got.lines()
                .any(|l| l.starts_with("csv \"") && l != "csv \"\""),
        );
        if got != want && xml_error_text(&want, &got) {
            xml_texts += 1;
        } else if got != want {
            differences += 1;
            if name.starts_with("fixed/") {
                eprintln!("{name} Rust transcript:\n{got}");
            }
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
    eprintln!("not compared by rule: {skipped:?}");
    assert_eq!(differences, 0);
}
