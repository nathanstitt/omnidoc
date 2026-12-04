//! Differential test of the editor against Go. Go
//! `pkg/xlsx/portedit_test.go` opens each workbook with `Edit` (or `New`),
//! runs a script of edit operations, and records the result of each
//! operation, the parts of each saved package and the reader dump of it:
//!
//!     OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/xlsx -run TestRecordXLSXEdit
//!     OMNIDOC_RECORD_DIR=/abs/dir cargo test --release -p omnidoc-xlsx --test edit -- --nocapture
//!
//! With no `OMNIDOC_RECORD_DIR` the test does nothing. `CASE=name` shows the
//! transcripts of one case. Two rules: a Go panic (a part with no root
//! element) matches any Rust result, as the Rust editor gives the zero
//! value or an error; and the error texts of the two XML parsers for the
//! same part match when they are equal up to "xmlpart: ".

mod common;

use common::*;
use omnidoc_gostd::parse_float;
use omnidoc_xlsx::{
    parse_range, AlignmentPatch, BorderPatch, CellData, Color, DateTime, Edge, EdgePatch, File,
    FillPatch, FontPatch, Protection, Range, Style, StylePatch, Value, Visibility, Workbook,
};

fn int(s: &str) -> i64 {
    s.parse().unwrap_or_else(|_| panic!("int {s:?}"))
}

fn float(s: &str) -> f64 {
    parse_float(s).unwrap_or_else(|| panic!("float {s:?}"))
}

/// Go `editPatch`.
fn patch(spec: &str) -> StylePatch {
    let mut p = StylePatch::default();
    let edge = |v: &str| -> EdgePatch {
        if v == "clear" {
            return EdgePatch {
                clear: true,
                ..Default::default()
            };
        }
        let (st, col) = v.split_once('/').unwrap_or((v, ""));
        EdgePatch {
            style: (st != "-").then(|| st.to_string()),
            color: match col {
                "" | "-" => None,
                "~" => Some(String::new()),
                c => Some(c.to_string()),
            },
            clear: false,
        }
    };
    for kv in spec.split(';').filter(|kv| !kv.is_empty()) {
        let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
        let b = v == "1";
        let s = Some(v.to_string());
        let font = || FontPatch::default();
        match k {
            "font" => {
                p.font.get_or_insert_with(font);
            }
            "bold" => p.font.get_or_insert_with(font).bold = Some(b),
            "italic" => p.font.get_or_insert_with(font).italic = Some(b),
            "strike" => p.font.get_or_insert_with(font).strike = Some(b),
            "u" => p.font.get_or_insert_with(font).underline = s,
            "size" => p.font.get_or_insert_with(font).size = Some(float(v)),
            "name" => p.font.get_or_insert_with(font).name = s,
            "color" => p.font.get_or_insert_with(font).color = s,
            "fill" => {
                p.fill.get_or_insert_with(FillPatch::default);
            }
            "pattern" => p.fill.get_or_insert_with(FillPatch::default).pattern = s,
            "fg" => p.fill.get_or_insert_with(FillPatch::default).fg = s,
            "bg" => p.fill.get_or_insert_with(FillPatch::default).bg = s,
            "align" => {
                p.alignment.get_or_insert_with(AlignmentPatch::default);
            }
            "h" => {
                p.alignment
                    .get_or_insert_with(AlignmentPatch::default)
                    .horizontal = s
            }
            "v" => {
                p.alignment
                    .get_or_insert_with(AlignmentPatch::default)
                    .vertical = s
            }
            "wrap" => {
                p.alignment
                    .get_or_insert_with(AlignmentPatch::default)
                    .wrap_text = Some(b)
            }
            "border" => {
                p.border.get_or_insert_with(BorderPatch::default);
            }
            "top" => p.border.get_or_insert_with(BorderPatch::default).top = Some(edge(v)),
            "right" => p.border.get_or_insert_with(BorderPatch::default).right = Some(edge(v)),
            "bottom" => p.border.get_or_insert_with(BorderPatch::default).bottom = Some(edge(v)),
            "left" => p.border.get_or_insert_with(BorderPatch::default).left = Some(edge(v)),
            "numfmt" => p.num_fmt = s,
            _ => panic!("patch key {k}"),
        }
    }
    p
}

/// Go `editStyle`.
fn style_spec(spec: &str) -> Style {
    let mut st = Style::default();
    let color = |v: &str| -> Color {
        let mut c = Color::default();
        if let Some(n) = v.strip_prefix('i') {
            c.indexed = Some(int(n));
        } else if let Some(t) = v.strip_prefix('t') {
            let (th, tint) = t.split_once(',').unwrap_or((t, ""));
            c.theme = Some(int(th));
            if !tint.is_empty() {
                c.tint = float(tint);
            }
        } else if v == "auto" {
            c.auto = true;
        } else {
            c.rgb = v.to_string();
        }
        c
    };
    let edge = |v: &str| -> Edge {
        let (s, c) = v.split_once('/').unwrap_or((v, ""));
        Edge {
            style: s.to_string(),
            color: if c.is_empty() {
                Color::default()
            } else {
                color(c)
            },
        }
    };
    for kv in spec.split(';').filter(|kv| !kv.is_empty()) {
        let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
        let b = v == "1";
        match k {
            "bold" => st.font.bold = b,
            "italic" => st.font.italic = b,
            "strike" => st.font.strike = b,
            "u" => st.font.underline = v.to_string(),
            "size" => st.font.size = float(v),
            "name" => st.font.name = v.to_string(),
            "color" => st.font.color = color(v),
            "pattern" => st.fill.pattern = v.to_string(),
            "fg" => st.fill.fg = color(v),
            "bg" => st.fill.bg = color(v),
            "h" => st.alignment.horizontal = v.to_string(),
            "v" => st.alignment.vertical = v.to_string(),
            "wrap" => st.alignment.wrap_text = b,
            "indent" => st.alignment.indent = int(v),
            "rot" => st.alignment.text_rotation = int(v),
            "shrink" => st.alignment.shrink_to_fit = b,
            "top" => st.border.top = edge(v),
            "right" => st.border.right = edge(v),
            "bottom" => st.border.bottom = edge(v),
            "left" => st.border.left = edge(v),
            "diag" => st.border.diagonal = edge(v),
            "up" => st.border.diagonal_up = b,
            "down" => st.border.diagonal_down = b,
            "numfmtid" => st.num_fmt_id = int(v),
            "numfmt" => st.num_fmt = v.to_string(),
            "prot" => {
                let (l, h) = v.split_once('/').unwrap_or((v, ""));
                st.protection = Some(Protection {
                    locked: l == "1",
                    hidden: h == "1",
                });
            }
            _ => panic!("style key {k}"),
        }
    }
    st
}

/// Go `editValue`.
fn cached(kind: &str, v: &str) -> Value {
    match kind {
        "n" => Value::Number(float(v)),
        "s" => Value::String(v.to_string()),
        "b" => Value::Bool(v == "1"),
        "d" => Value::Date {
            serial: float(v),
            time: DateTime::date(1970, 1, 1, 0, 0, 0, 0),
        },
        "e" => Value::Error(v.to_string()),
        _ => Value::Empty,
    }
}

fn ranges(spec: &str) -> Vec<Range> {
    spec.split(',')
        .filter(|r| !r.is_empty())
        .map(|r| parse_range(r).expect("range"))
        .collect()
}

fn range(r: &Range) -> String {
    format!(
        "{r}({},{},{},{})",
        r.start_row, r.start_col, r.end_row, r.end_col
    )
}

fn cell_data(c: &CellData) -> String {
    format!("{} f={} s={}", value(&c.value), hx(&c.formula), c.style_id)
}

fn res(r: Result<(), omnidoc_xlsx::Error>) -> String {
    match r {
        Ok(()) => "ok".into(),
        Err(e) => format!("err {}", hx(&e.to_string())),
    }
}

/// Go `editSaved`.
fn saved(f: &File) -> String {
    let data = match f.save() {
        Ok(d) => d,
        Err(e) => return format!("err {}", hx(&e.to_string())),
    };
    let zip = omnidoc_zip::Archive::new(&data).expect("saved zip");
    let mut b = String::new();
    for zf in &zip.files {
        let body = zip.read(zf, u64::MAX).expect("saved part");
        b.push_str(&format!("\n part {} {}", hb(&zf.name), hb(&body)));
    }
    b.push_str(&format!("\n dump {}", dump(&Workbook::open_bytes(&data))));
    b
}

/// Go `editParts`.
fn parts(f: &File, sub: &str) -> String {
    let data = match f.save() {
        Ok(d) => d,
        Err(e) => return format!("err {}", hx(&e.to_string())),
    };
    let zip = omnidoc_zip::Archive::new(&data).expect("saved zip");
    let mut b = String::new();
    for zf in &zip.files {
        if !String::from_utf8_lossy(&zf.name).contains(sub) {
            continue;
        }
        let body = zip.read(zf, u64::MAX).expect("saved part");
        b.push_str(&format!(" [{} {}]", hb(&zf.name), hb(&body)));
    }
    b
}

/// Go `editRun`.
fn run(f: &mut File, cur: &mut String, op: &[&str]) -> String {
    let a = &op[1..];
    let i = |k: usize| int(a[k]);
    let fl = |k: usize| float(a[k]);
    let bo = |k: usize| a[k] == "1";
    match op[0] {
        "names" => return hx(&f.sheet_names().join("\0")),
        "date1904" => return f.date1904().to_string(),
        "font" => return font(&f.default_font()),
        "sheet" => {
            *cur = a[0].to_string();
            return res(f.sheet(a[0]).map(|_| ()));
        }
        "add" => {
            return res(f.add_sheet(a[0]).map(|s| {
                *cur = s.name().to_string();
            }));
        }
        "delete" => return res(f.delete_sheet(a[0])),
        "move" => return res(f.move_sheet(a[0], i(1))),
        "save" => return saved(f),
        "parts" => return parts(f, a[0]),
        _ => {}
    }
    let mut s = match f.sheet(cur) {
        Ok(s) => s,
        Err(e) => return format!("no sheet err {}", hx(&e.to_string())),
    };
    match op[0] {
        "setname" => {
            let r = s.set_name(a[0]);
            if r.is_ok() {
                *cur = a[0].to_string();
            }
            return res(r);
        }
        "vis" => {
            return match s.visibility() {
                Visibility::Visible => "0",
                Visibility::Hidden => "1",
                Visibility::VeryHidden => "2",
            }
            .into()
        }
        "setvis" => {
            let v = match i(0) {
                0 => Visibility::Visible,
                1 => Visibility::Hidden,
                _ => Visibility::VeryHidden,
            };
            return res(s.set_visibility(v));
        }
        "tab" => return hx(&s.tab_color_rgb()),
        "settab" => s.set_tab_color(a[0]),
        "frozen" => {
            let (r, c) = s.frozen();
            return format!("{r} {c}");
        }
        "setfrozen" => s.set_frozen(i(0), i(1)),
        "grid" => return s.show_grid_lines().to_string(),
        "setgrid" => s.set_show_grid_lines(bo(0)),
        "drh" => return f64s(s.default_row_height()),
        "dcw" => return f64s(s.default_col_width()),
        "setdrh" => return res(s.set_default_row_height(fl(0))),
        "setdcw" => return res(s.set_default_col_width(fl(0))),
        "merges" => return s.merges().iter().map(range).collect::<Vec<_>>().join(" "),
        "setmerges" => s.set_merges(&ranges(a[0])),
        "dim" => return s.dimension().map_or("none".into(), |r| range(&r)),
        "setdim" => s.set_dimension(ranges(a[0])[0]),
        "rowh" => {
            let h = s.row_height(i(0));
            return format!("{} {}", f64s(h.unwrap_or(0.0)), h.is_some());
        }
        "setrowh" => s.set_row_height(i(0), fl(1)),
        "clrrowh" => s.clear_row_height(i(0)),
        "rowhid" => return s.row_hidden(i(0)).to_string(),
        "setrowhid" => return res(s.set_row_hidden(i(0), bo(1))),
        "colw" => {
            let w = s.col_width(i(0));
            return format!("{} {}", f64s(w.unwrap_or(0.0)), w.is_some());
        }
        "setcolw" => s.set_col_width(i(0), fl(1)),
        "clrcolw" => s.clear_col_width(i(0)),
        "colhid" => return s.col_hidden(i(0)).to_string(),
        "setcolhid" => return res(s.set_col_hidden(i(0), bo(1))),
        "str" => return res(s.set_string(i(0), i(1), a[2])),
        "num" => return res(s.set_number(i(0), i(1), fl(2))),
        "bool" => return res(s.set_bool(i(0), i(1), bo(2))),
        "date" => {
            let t = DateTime::date(i(2), i(3), i(4), i(5), i(6), i(7), i(8));
            return res(s.set_date(i(0), i(1), t));
        }
        "formula" => return res(s.set_formula(i(0), i(1), a[2], &cached(a[3], a[4]))),
        "clear" => s.clear_cell(i(0), i(1)),
        "cell" => return cell_data(&s.cell(i(0), i(1))),
        "cells" => {
            return s
                .cells()
                .iter()
                .map(|(r, c, d)| format!(" [{r},{c} {}]", cell_data(d)))
                .collect()
        }
        "cellstyle" => return style(&s.cell_style(i(0), i(1))),
        "patch" => return res(s.patch_cell_style(i(0), i(1), &patch(a[2]))),
        "setstyle" => return res(s.set_cell_style(i(0), i(1), &style_spec(a[2]))),
        "rowstyle" => return s.row_style(i(0)).map_or("none".into(), |st| style(&st)),
        "patchrow" => return res(s.patch_row_style(i(0), &patch(a[1]))),
        "setrowstyle" => return res(s.set_row_style(i(0), &style_spec(a[1]))),
        "clrrowstyle" => s.clear_row_style(i(0)),
        other => panic!("op {other}"),
    }
    "-".into()
}

/// Two error results whose texts are errors of the two XML parsers for
/// the same part: the same text up to "xmlpart: ", and no DOCTYPE refusal
/// (that text is the same in both).
fn xml_error_texts(got: &str, want: &str) -> bool {
    let text = |r: &str| {
        r.rsplit_once("err ")
            .map(|(head, h)| (head.to_string(), String::from_utf8(unhex(h)).unwrap()))
    };
    let (Some((gh, g)), Some((wh, w))) = (text(got), text(want)) else {
        return false;
    };
    let cut = |t: &str| t.find("xmlpart: ").map(|i| t[..i + 9].to_string());
    gh == wh
        && cut(&g).is_some()
        && cut(&g) == cut(&w)
        && !g.contains("DOCTYPE")
        && !w.contains("DOCTYPE")
}

/// Go `portF` (common `f`; `f` names the file here).
fn f64s(v: f64) -> String {
    common::f(v)
}

#[test]
fn edits() {
    let Some(dir) = std::env::var_os("OMNIDOC_RECORD_DIR") else {
        return;
    };
    let path = std::path::Path::new(&dir).join("xlsx-edit.bin");
    let data = std::fs::read(&path).expect("xlsx-edit.bin");
    let only = std::env::var("CASE").ok();
    assert_eq!(&data[..8], b"XLSXE1\0\0");
    let mut r = Reader(&data[8..]);
    let (mut cases, mut ops, mut differ, mut panics, mut xml_errors) = (0, 0, 0, 0, 0);
    while !r.0.is_empty() {
        let name = String::from_utf8(r.bytes().to_vec()).unwrap();
        let is_new = r.bytes() == [0];
        let input = r.bytes().to_vec();
        let script = String::from_utf8(r.bytes().to_vec()).unwrap();
        let want = String::from_utf8(r.bytes().to_vec()).unwrap();
        if only.as_deref().is_some_and(|o| o != name) {
            continue;
        }
        cases += 1;
        let mut got = String::new();
        let file = if is_new {
            Some(File::new())
        } else {
            match File::edit(input) {
                Ok(f) => Some(f),
                Err(e) => {
                    got.push_str(&format!("edit err {}\n", hx(&e.to_string())));
                    None
                }
            }
        };
        if let Some(mut f) = file {
            let mut cur = String::new();
            for line in script.lines() {
                let op: Vec<&str> = line.split('|').collect();
                got.push_str(&format!("{line} => {}\n", run(&mut f, &mut cur, &op)));
                ops += 1;
            }
        }
        if got == want {
            continue;
        }
        // A Go panic is an error of the Rust editor.
        let (gl, wl): (Vec<&str>, Vec<&str>) = (got.lines().collect(), want.lines().collect());
        let mut same = gl.len() == wl.len();
        let mut first = None;
        for (k, (g, w)) in gl.iter().zip(&wl).enumerate() {
            if g == w {
                continue;
            }
            let (gop, gres) = g.split_once(" => ").unwrap_or((g, ""));
            let (wop, wres) = w.split_once(" => ").unwrap_or((w, ""));
            if gop == wop && wres == "panic" {
                panics += 1;
                continue;
            }
            if gop == wop && xml_error_texts(gres, wres) {
                xml_errors += 1;
                continue;
            }
            same = false;
            first.get_or_insert(k);
        }
        if same {
            continue;
        }
        differ += 1;
        let k = first.unwrap_or(gl.len().min(wl.len()));
        let cut =
            |s: Option<&&str>| s.map_or(String::from("<none>"), |s| s.chars().take(1500).collect());
        eprintln!(
            "{name}: line {k}\n got  {}\n want {}",
            cut(gl.get(k)),
            cut(wl.get(k))
        );
        if only.is_some() {
            std::fs::write(std::path::Path::new(&dir).join("edit-got.txt"), &got).unwrap();
            std::fs::write(std::path::Path::new(&dir).join("edit-want.txt"), &want).unwrap();
        }
    }
    eprintln!("xlsx edit: {cases} cases, {ops} operations, {differ} differ, {panics} Go panics, {xml_errors} XML error texts");
    assert_eq!(differ, 0, "the editor differs from Go");
}
