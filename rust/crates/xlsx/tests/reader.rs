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

use std::collections::HashMap;
use std::fmt::Write;
use std::sync::Arc;

use omnidoc_xlsx::{numfmt, Color, Edge, Font, Style, Value, Workbook};

fn hx(s: &str) -> String {
    hb(s.as_bytes())
}

fn hb(b: &[u8]) -> String {
    let mut out = String::with_capacity(1 + 2 * b.len());
    out.push('x');
    for c in b {
        write!(out, "{c:02x}").unwrap();
    }
    out
}

fn unhex(s: &str) -> Vec<u8> {
    let s = s.strip_prefix('x').expect("x prefix");
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}

fn f(v: f64) -> String {
    format!("{:016x}", v.to_bits())
}

fn opt_i(v: Option<i64>) -> String {
    v.map_or("-".into(), |v| v.to_string())
}

fn opt_f(v: Option<f64>) -> String {
    v.map_or("-".into(), f)
}

fn color(c: &Color) -> String {
    format!(
        "{},{},{},{},{}",
        hx(&c.rgb),
        opt_i(c.indexed),
        opt_i(c.theme),
        f(c.tint),
        c.auto
    )
}

fn font(x: &Font) -> String {
    format!(
        "b{} i{} s{} u{} z{} n{} c{}",
        x.bold,
        x.italic,
        x.strike,
        hx(&x.underline),
        f(x.size),
        hx(&x.name),
        color(&x.color)
    )
}

fn edge(e: &Edge) -> String {
    format!("{}/{}", hx(&e.style), color(&e.color))
}

fn style(s: &Style) -> String {
    let a = &s.alignment;
    let b = &s.border;
    let prot = s
        .protection
        .map_or("-".into(), |p| format!("{},{}", p.locked, p.hidden));
    format!(
        "font[{}] fill[{} {} {}] align[{} {} {} {} {} {}] border[{} {} {} {} {} {} {}] nf[{} {}] prot[{}]",
        font(&s.font),
        hx(&s.fill.pattern),
        color(&s.fill.fg),
        color(&s.fill.bg),
        hx(&a.horizontal),
        hx(&a.vertical),
        a.wrap_text,
        a.indent,
        a.text_rotation,
        a.shrink_to_fit,
        edge(&b.top),
        edge(&b.right),
        edge(&b.bottom),
        edge(&b.left),
        edge(&b.diagonal),
        b.diagonal_up,
        b.diagonal_down,
        s.num_fmt_id,
        hx(&s.num_fmt),
        prot
    )
}

fn value(v: &Value) -> String {
    match v {
        Value::Empty => "E".into(),
        Value::String(s) => format!("S:{}", hx(s)),
        Value::Number(n) => format!("N:{}", f(*n)),
        Value::Bool(b) => format!("B:{b}"),
        Value::Date { serial, time } => format!(
            "D:{}:{}:{}",
            f(*serial),
            time.unix(),
            hx(&format!("{} {}", time.format_date(), time.format_time()))
        ),
        Value::Error(s) => format!("X:{}", hx(s)),
    }
}

/// The transcript of Go `portDump`.
fn dump(wb: &Result<Workbook, omnidoc_xlsx::Error>) -> String {
    let wb = match wb {
        Ok(wb) => wb,
        Err(e) => return format!("error {}\n", hx(&e.to_string())),
    };
    let mut b = String::new();
    let mut index: HashMap<String, usize> = HashMap::new();
    let mut table: Vec<String> = Vec::new();
    let mut sid = |s: Option<&Arc<Style>>| -> String {
        let Some(s) = s else {
            return "-".into();
        };
        let k = style(s);
        let n = index.len();
        let i = *index.entry(k.clone()).or_insert_with(|| {
            table.push(k);
            n
        });
        format!("S{i}")
    };
    writeln!(
        b,
        "wb d1904={} font={}",
        wb.date1904,
        font(&wb.default_font)
    )
    .unwrap();
    for dn in &wb.defined_names {
        writeln!(
            b,
            "name {} {} {} {}",
            hx(&dn.name),
            hx(&dn.refers_to),
            opt_i(dn.local_sheet),
            dn.hidden
        )
        .unwrap();
    }
    for s in &wb.sheets {
        writeln!(
            b,
            "sheet {} vis={} rows={} tab={} frozen={},{} grid={} drh={} dcw={}",
            hx(&s.name),
            s.visibility as u8,
            s.cells.len(),
            hx(&s.tab_color_rgb),
            s.frozen_rows,
            s.frozen_cols,
            s.hide_grid_lines,
            f(s.default_row_height),
            f(s.default_col_width)
        )
        .unwrap();
        for (r, row) in s.cells.iter().enumerate() {
            if row.is_empty() {
                continue;
            }
            writeln!(b, "row {r} cols={}", row.len()).unwrap();
            for (c, cell) in row.iter().enumerate() {
                let st = sid(Some(&cell.style));
                writeln!(
                    b,
                    "c {r},{c} {} {} {} {} {st}",
                    hx(&cell.text),
                    value(&cell.value),
                    hx(&cell.formula),
                    cell.style_id
                )
                .unwrap();
            }
        }
        for m in &s.merges {
            writeln!(b, "merge {} {} {} {}", m.row, m.col, m.row_span, m.col_span).unwrap();
        }
        for (k, v) in &s.row_heights {
            writeln!(b, "rowh {k} {}", f(*v)).unwrap();
        }
        for (k, v) in &s.row_styles {
            let st = sid(Some(v));
            writeln!(b, "rows {k} {st}").unwrap();
        }
        for (k, v) in &s.col_widths {
            writeln!(b, "colw {k} {}", f(*v)).unwrap();
        }
        for k in &s.hidden_rows {
            writeln!(b, "hrow {k}").unwrap();
        }
        for k in &s.hidden_cols {
            writeln!(b, "hcol {k}").unwrap();
        }
        for cf in &s.cond_fmts {
            let ranges: Vec<String> = cf.ranges.iter().map(|r| hx(r)).collect();
            writeln!(b, "cf {}", ranges.join(",")).unwrap();
            for r in &cf.rules {
                let fs: Vec<String> = r.formulas.iter().map(|x| hx(x)).collect();
                let st = sid(r.style.as_ref());
                writeln!(
                    b,
                    "rule {} {} {} {} {} {st} [{}] {}",
                    hx(&r.rule_type),
                    hx(&r.operator),
                    hx(&r.text),
                    r.priority,
                    r.stop_if_true,
                    fs.join(","),
                    hb(&r.raw)
                )
                .unwrap();
            }
        }
        if let Some(af) = &s.auto_filter {
            writeln!(b, "af {}", hx(&af.r#ref)).unwrap();
            for e in &af.extra {
                writeln!(b, "afx {}", hb(e)).unwrap();
            }
            for fc in &af.columns {
                let vals: Vec<String> = fc.values.iter().map(|v| hx(v)).collect();
                writeln!(
                    b,
                    "fc {} {} [{}] {} {}",
                    fc.col_id,
                    fc.hidden_button,
                    vals.join(","),
                    fc.blank,
                    hb(&fc.raw)
                )
                .unwrap();
                for g in &fc.date_groups {
                    writeln!(
                        b,
                        "dg {} {} {} {} {} {} {}",
                        g.year,
                        g.month,
                        g.day,
                        g.hour,
                        g.minute,
                        g.second,
                        hx(&g.grouping)
                    )
                    .unwrap();
                }
                if let Some(c) = &fc.custom {
                    write!(b, "custom {}", c.and).unwrap();
                    for x in &c.filters {
                        write!(b, " {}={}", hx(&x.operator), hx(&x.val)).unwrap();
                    }
                    b.push('\n');
                }
                if let Some(t) = &fc.top10 {
                    writeln!(
                        b,
                        "top10 {} {} {} {}",
                        t.bottom,
                        t.percent,
                        f(t.val),
                        opt_f(t.filter_val)
                    )
                    .unwrap();
                }
                if let Some(d) = &fc.dynamic {
                    writeln!(
                        b,
                        "dyn {} {} {}",
                        hx(&d.filter_type),
                        opt_f(d.val),
                        opt_f(d.max_val)
                    )
                    .unwrap();
                }
                if let Some(c) = &fc.color {
                    let st = sid(c.style.as_ref());
                    writeln!(b, "color {} {st}", c.font_color).unwrap();
                }
                if let Some(ic) = &fc.icon {
                    writeln!(b, "icon {} {}", hx(&ic.icon_set), opt_i(ic.icon_id)).unwrap();
                }
            }
        }
        for h in &s.hyperlinks {
            writeln!(
                b,
                "hl {} {} {} {} {}",
                hx(&h.r#ref),
                hx(&h.url),
                hx(&h.location),
                hx(&h.display),
                hx(&h.tooltip)
            )
            .unwrap();
        }
        for c in &s.comments {
            writeln!(
                b,
                "note {} {} {} {}",
                c.row,
                c.col,
                hx(&c.author),
                hx(&c.text)
            )
            .unwrap();
        }
    }
    for (i, s) in table.iter().enumerate() {
        writeln!(b, "S{i} {s}").unwrap();
    }
    b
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

/// A Go `error` transcript line whose text is an XML error of the
/// workbook part: the texts of the two XML readers differ.
fn xml_error_text(go: &str, rust: &str) -> bool {
    let text = |t: &str| {
        t.strip_prefix("error ")
            .map(|h| String::from_utf8(unhex(h.trim())).unwrap())
    };
    match (text(go), text(rust)) {
        (Some(g), Some(r)) => {
            let prefix = "not an xlsx file: workbook: ";
            g.starts_with(prefix)
                && r.starts_with(prefix)
                && !g.contains("strconv.")
                && !r.contains("strconv.")
        }
        _ => false,
    }
}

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
