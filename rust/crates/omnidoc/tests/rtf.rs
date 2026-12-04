//! Differential test of the RTF converter against Go. Go
//! `pkg/omnidoc/portrtf_test.go` records, for each document, the HTML or
//! the error of `rtf.ToHTML` and its log messages:
//!
//!     OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/omnidoc -run TestRecordRTF
//!     OMNIDOC_RECORD_DIR=/abs/dir cargo test --release -p omnidoc --test rtf -- --nocapture
//!
//! `rtf_frontend` replays `TestRecordRTFFrontend` with the harness of
//! `tests/common`. A case named `fixed/…` is a Go defect that the port
//! does not copy: `fixed` checks the Rust output of each.
//! `CASE=name` shows the transcripts of one case.

mod common;

use std::fmt::Write;

use omnidoc::differential::{rtf_html, rtf_to_html};
use omnidoc::Format;

#[test]
fn rtf_frontend() {
    common::frontend("rtf-frontend.bin", Format::Rtf, Some(rtf_html));
}

fn next<'a>(rest: &mut &'a [u8]) -> &'a [u8] {
    let n = u32::from_le_bytes(rest[..4].try_into().unwrap()) as usize;
    let b = &rest[4..4 + n];
    *rest = &rest[4 + n..];
    b
}

fn hex(b: &[u8]) -> String {
    let mut out = String::new();
    for c in b {
        write!(out, "{c:02x}").unwrap();
    }
    out
}

fn transcript(data: &[u8]) -> String {
    let mut logs = Vec::new();
    let res = rtf_to_html(data, &mut |m| logs.push(m));
    let mut tr = match res {
        Ok(html) => format!("html {}\n", hex(&html)),
        Err(e) => format!("error {}\n", hex(e.to_string().as_bytes())),
    };
    for l in logs {
        writeln!(tr, "log {}", hex(l.as_bytes())).unwrap();
    }
    tr
}

fn html_of(data: &[u8]) -> String {
    let mut logs = Vec::new();
    let html = rtf_to_html(data, &mut |m| logs.push(m)).expect("an RTF document");
    String::from_utf8_lossy(&html).into_owned()
}

fn unhex(s: &str) -> String {
    let b: Vec<u8> = (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect();
    String::from_utf8_lossy(&b).into_owned()
}

fn readable(tr: &str) -> String {
    tr.lines()
        .map(|l| match l.split_once(' ') {
            Some((k, v)) => format!("{k} {}", unhex(v)),
            None => l.to_string(),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The Rust output of each `fixed/` case.
fn fixed(name: &str, data: &[u8], go: &str) {
    let html = html_of(data);
    let body = html.split("<body>\n").nth(1).unwrap_or("");
    let go = readable(go);
    match name {
        // Go wraps the parameter to a negative size and a positive indent.
        "fixed/param-overflow" => {
            assert!(body.contains("margin-left:-461168601842738800pt"), "{body}");
            assert!(body.contains("font-size:4611686018427388000pt"), "{body}");
        }
        // Go truncates the code point to 32 bits ("A" and "A").
        "fixed/u-range" => {
            assert!(body.starts_with("<p>\u{fffd}\u{fffd}</p>"), "{body}");
            assert!(go.contains("<p>AB</p>") || go.contains("A"), "{go}");
        }
        // Go reads the binary data as RTF text.
        "fixed/bin" => {
            assert!(
                body.contains("<img src=\"data:image/png;base64,iVBORw0KGgo=\">"),
                "{body}"
            );
            assert!(body.contains("iVBORw0KGgo=\">after</p>"), "{body}");
        }
        // Go keeps the alternative characters in the tables and the marker.
        "fixed/fallback-dest" => {
            assert!(!body.contains('?') && !body.contains("—-"), "{body}");
            assert!(body.contains("font-family:'宋体 Song'"), "{body}");
            assert!(body.contains("<ul><li>item</li></ul>"), "{body}");
        }
        // Go writes the font name into the attribute as it is.
        "fixed/font-escape" => {
            assert!(
                body.contains("font-family:'a&#34;b&lt;c&gt;&amp;d'"),
                "{body}"
            );
        }
        // Go links to the bookmark name.
        "fixed/hyperlink-local" => {
            assert!(body.starts_with("<p>local</p>"), "{body}");
        }
        // Go takes the offset of HYPERLINK in the upper-case text, which is
        // longer than the text here.
        "fixed/hyperlink-unicode" => {
            assert!(
                body.starts_with("<p><a href=\"http://u\">u</a></p>"),
                "{body}"
            );
        }
        _ => panic!("no rule for {name}"),
    }
}

#[test]
fn rtf_reader() {
    let Some(dir) = std::env::var_os("OMNIDOC_RECORD_DIR") else {
        eprintln!("OMNIDOC_RECORD_DIR not set");
        return;
    };
    let path = std::path::Path::new(&dir).join("rtf.bin");
    let Ok(rec) = std::fs::read(&path) else {
        eprintln!("{} not found", path.display());
        return;
    };
    assert_eq!(&rec[..8], b"RTFR1\0\0\0");
    let mut rest = &rec[8..];
    let only = std::env::var("CASE").ok();
    let (mut cases, mut differ, mut fixed_n, mut errors) = (0, 0, 0, 0);
    while !rest.is_empty() {
        let name = String::from_utf8_lossy(next(&mut rest)).into_owned();
        let data = next(&mut rest).to_vec();
        let want = String::from_utf8_lossy(next(&mut rest)).into_owned();
        cases += 1;
        if want.starts_with("error") {
            errors += 1;
        }
        if name.starts_with("fixed/") {
            fixed(&name, &data, &want);
            fixed_n += 1;
            continue;
        }
        let got = transcript(&data);
        if only.as_deref() == Some(name.as_str()) {
            eprintln!("go:\n{}\nrust:\n{}", readable(&want), readable(&got));
        }
        if got != want {
            differ += 1;
            if differ <= 8 {
                eprintln!(
                    "DIFF {name}\n go: {}\n rs: {}",
                    readable(&want).chars().take(1500).collect::<String>(),
                    readable(&got).chars().take(1500).collect::<String>()
                );
            }
        }
    }
    eprintln!("rtf: {cases} cases ({errors} errors, {fixed_n} fixed), {differ} differ");
    assert_eq!(differ, 0);
}
