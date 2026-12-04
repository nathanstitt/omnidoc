//! The transcript helpers that the differential tests share (Go
//! `portDump` and the field formats of `pkg/xlsx/portxlsx_test.go`).
#![allow(dead_code)]

use std::collections::HashMap;
use std::fmt::Write;
use std::sync::Arc;

use omnidoc_xlsx::{Color, Edge, Font, Style, Value, Workbook};

pub fn hx(s: &str) -> String {
    hb(s.as_bytes())
}

pub fn hb(b: &[u8]) -> String {
    let mut out = String::with_capacity(1 + 2 * b.len());
    out.push('x');
    for c in b {
        write!(out, "{c:02x}").unwrap();
    }
    out
}

pub fn unhex(s: &str) -> Vec<u8> {
    let s = s.strip_prefix('x').expect("x prefix");
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}

pub fn f(v: f64) -> String {
    format!("{:016x}", v.to_bits())
}

pub fn opt_i(v: Option<i64>) -> String {
    v.map_or("-".into(), |v| v.to_string())
}

pub fn opt_f(v: Option<f64>) -> String {
    v.map_or("-".into(), f)
}

pub fn color(c: &Color) -> String {
    format!(
        "{},{},{},{},{}",
        hx(&c.rgb),
        opt_i(c.indexed),
        opt_i(c.theme),
        f(c.tint),
        c.auto
    )
}

pub fn font(x: &Font) -> String {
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

pub fn edge(e: &Edge) -> String {
    format!("{}/{}", hx(&e.style), color(&e.color))
}

pub fn style(s: &Style) -> String {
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

pub fn value(v: &Value) -> String {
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
pub fn dump<E: std::fmt::Display>(wb: &Result<Workbook, E>) -> String {
    match wb {
        Ok(wb) => dump_workbook(wb),
        Err(e) => format!("error {}\n", hx(&e.to_string())),
    }
}

/// The transcript of Go `portDump` for a workbook.
pub fn dump_workbook(wb: &Workbook) -> String {
    let mut b = String::new();
    let mut index: HashMap<String, usize> = HashMap::new();
    let mut table: Vec<String> = Vec::new();
    // The styles are shared, so most cells hit this cache; the Arc of each
    // pointer stays alive in the workbook.
    let mut by_ptr: HashMap<*const Style, usize> = HashMap::new();
    let mut sid = |s: Option<&Arc<Style>>| -> String {
        let Some(s) = s else {
            return "-".into();
        };
        if let Some(i) = by_ptr.get(&Arc::as_ptr(s)) {
            return format!("S{i}");
        }
        let k = style(s);
        let n = index.len();
        let i = *index.entry(k.clone()).or_insert_with(|| {
            table.push(k);
            n
        });
        by_ptr.insert(Arc::as_ptr(s), i);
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

pub struct Reader<'a>(pub &'a [u8]);

impl<'a> Reader<'a> {
    pub fn bytes(&mut self) -> &'a [u8] {
        let (n, tail) = self.0.split_at(4);
        let n = u32::from_le_bytes(n.try_into().unwrap()) as usize;
        let (b, tail) = tail.split_at(n);
        self.0 = tail;
        b
    }
}

/// A Go `error` transcript line whose text is an XML error of the
/// workbook part: the texts of the two XML readers differ.
pub fn xml_error_text(go: &str, rust: &str) -> bool {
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
