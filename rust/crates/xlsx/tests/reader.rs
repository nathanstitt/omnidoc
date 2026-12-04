//! Differential test of the reader against Go. Go
//! `pkg/xlsx/portxlsx_test.go` records, for each input workbook, a
//! transcript of every field of the parsed workbook (or the error), and
//! the results of the helper functions:
//!
//!     OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/xlsx -run TestRecordXLSX
//!     OMNIDOC_RECORD_DIR=/abs/dir cargo test --release -p omnidoc-xlsx --test reader -- --nocapture
//!
//! With no `OMNIDOC_RECORD_DIR` the test does nothing. `CASE=name` shows the
//! transcripts of one case.

mod common;

use common::*;
use omnidoc_xlsx::{numfmt, Font, Workbook};

#[test]
fn workbooks() {
    let Some(dir) = std::env::var_os("OMNIDOC_RECORD_DIR") else {
        return;
    };
    let path = std::path::Path::new(&dir).join("xlsx-reader.bin");
    let file = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    assert_eq!(&file[..8], b"XLSXR1\0\0");
    let only = std::env::var("CASE").ok();
    let mut r = Reader(&file[8..]);
    let (mut n, mut same, mut xml_text, mut malformed) = (0, 0, 0, 0);
    let mut differ = Vec::new();
    while !r.0.is_empty() {
        let name = String::from_utf8(r.bytes().to_vec()).unwrap();
        let data = r.bytes();
        let want = String::from_utf8(r.bytes().to_vec()).unwrap();
        if only.as_ref().is_some_and(|o| *o != name) {
            continue;
        }
        n += 1;
        let got = dump(&Workbook::open_bytes(data));
        if only.is_some() {
            eprintln!("--- go\n{want}--- rust\n{got}");
        }
        if got == want {
            same += 1;
            continue;
        }
        if xml_error_text(&want, &got) {
            xml_text += 1;
            continue;
        }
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
        let report = format!(
            "{name}: line {line}\n  go   {}\n  rust {}",
            show(&want),
            show(&got)
        );
        if name.contains("/cut:") || name.contains("malformed") {
            malformed += 1;
            eprintln!("malformed (rule): {report}");
            continue;
        }
        differ.push(report);
    }
    eprintln!(
        "workbooks: {n} cases, {same} equal, {} differ; rules: {xml_text} XML error texts, {malformed} malformed parts",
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
fn functions() {
    let Some(dir) = std::env::var_os("OMNIDOC_RECORD_DIR") else {
        return;
    };
    let path = std::path::Path::new(&dir).join("xlsx-functions.txt");
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let fl = |s: &str| f64::from_bits(u64::from_str_radix(s, 16).unwrap());
    let st = |s: &str| String::from_utf8(unhex(s)).unwrap();
    let bo = |s: &str| s == "true";
    let (mut n, mut differ) = (0, Vec::new());
    for line in text.lines() {
        let w: Vec<&str> = line.split(' ').collect();
        let got = match w[0] {
            "format" => format!(
                "format {} {} {} {}",
                w[1],
                w[2],
                w[3],
                hx(&numfmt::format(fl(w[1]), &st(w[2]), bo(w[3])))
            ),
            "general" => format!("general {} {}", w[1], hx(&numfmt::general(fl(w[1])))),
            "serial" => {
                let t = numfmt::serial_to_time(fl(w[1]), bo(w[2]));
                format!(
                    "serial {} {} {} {}",
                    w[1],
                    w[2],
                    t.unix(),
                    hx(&format!("{} {}", t.format_date(), t.format_time()))
                )
            }
            "isdate" => format!("isdate {} {}", w[1], numfmt::is_date(&st(w[1]))),
            "formatraw" => format!(
                "formatraw {} {}",
                w[1],
                hx(&numfmt::format_raw(&st(w[1]), "0%", false))
            ),
            "builtin" => {
                let id: i64 = w[1].parse().unwrap();
                let (code, display) = (numfmt::builtin(id), numfmt::builtin_display(id));
                format!(
                    "builtin {id} {} {} {} {}",
                    code.is_some(),
                    hx(code.unwrap_or_default()),
                    display.is_some(),
                    hx(display.unwrap_or_default())
                )
            }
            "colname" => {
                let col: i64 = w[1].parse().unwrap();
                format!("colname {col} {}", omnidoc_xlsx::column_name(col))
            }
            "cellref" => {
                let col: i64 = w[1].parse().unwrap();
                format!("cellref {col} {}", omnidoc_xlsx::cell_ref(col, col))
            }
            "cellparse" => {
                let (r, c, e) = match omnidoc_xlsx::parse_cell_ref(&st(w[1])) {
                    Ok((r, c)) => (r, c, String::new()),
                    Err(e) => (0, 0, e.to_string()),
                };
                format!("cellparse {} {r} {c} {}", w[1], hx(&e))
            }
            "range" => {
                let (rg, e) = match omnidoc_xlsx::parse_range(&st(w[1])) {
                    Ok(rg) => (rg, String::new()),
                    Err(e) => (Default::default(), e.to_string()),
                };
                format!(
                    "range {} {} {} {} {} {} {}",
                    w[1],
                    rg.start_row,
                    rg.start_col,
                    rg.end_row,
                    rg.end_col,
                    hx(&rg.to_string()),
                    hx(&e)
                )
            }
            "parseref" => {
                let (r, c) = omnidoc_xlsx::differential::parse_ref(&st(w[1]));
                format!("parseref {} {r} {c}", w[1])
            }
            "shift" => {
                let (dr, dc): (i64, i64) = (w[2].parse().unwrap(), w[3].parse().unwrap());
                format!(
                    "shift {} {dr} {dc} {}",
                    w[1],
                    hx(&omnidoc_xlsx::differential::shift_formula(
                        &st(w[1]),
                        dr,
                        dc
                    ))
                )
            }
            "colwidth" => {
                let base: i64 = w[1].parse().unwrap();
                let font = Font {
                    name: st(w[2]),
                    size: fl(w[3]),
                    ..Default::default()
                };
                format!(
                    "colwidth {base} {} {} {}",
                    w[2],
                    w[3],
                    f(omnidoc_xlsx::default_col_width_for(base, &font))
                )
            }
            "serial1900" => {
                let (v, d) = (fl(w[1]), bo(w[2]));
                format!(
                    "serial1900 {} {} {} {}",
                    w[1],
                    w[2],
                    f(omnidoc_xlsx::serial_1900(v, d)),
                    f(omnidoc_xlsx::serial_from_1900(v, d))
                )
            }
            other => panic!("unknown function {other}"),
        };
        n += 1;
        if got != line {
            differ.push(format!("go   {line}\nrust {got}"));
        }
    }
    eprintln!("functions: {n} calls, {} differ", differ.len());
    for d in differ.iter().take(30) {
        eprintln!("{d}");
    }
    assert!(differ.is_empty());
}
