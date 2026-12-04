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
use std::sync::Arc;

use omnidoc_xlsx::{
    parse_range, AlignmentPatch, AutoFilter, BorderPatch, CellData, CfRule, Color, ColorFilter,
    Comment, ConditionalFormatting, CustomFilter, CustomFilters, DateGroupItem, DateTime,
    DefinedName, DynamicFilter, Edge, EdgePatch, File, FillPatch, FilterColumn, FontPatch,
    Hyperlink, IconFilter, PivotLocation, PivotTable, PivotValueField, Protection, Range, Style,
    StylePatch, Top10Filter, Value, Visibility, Workbook,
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

/// Go `editPivotOpt`.
fn pivot_opt(pt: &mut PivotTable, key: &str, v: &str) {
    match key {
        "rgt" => pt.row_grand_totals = v == "1",
        "cgt" => pt.col_grand_totals = v == "1",
        "style" => pt.style_name = v.into(),
        "vaxis" => pt.values_axis = v.into(),
        "vpos" => pt.values_position = int(v),
        "sort" => {
            pt.axis_sort.clear();
            if !v.is_empty() {
                for kv in v.split(';') {
                    let (k, o) = kv.split_once(':').unwrap_or((kv, ""));
                    pt.axis_sort.insert(k.into(), o.into());
                }
            }
        }
        "loc" => {
            pt.location_info = (v != "-").then(|| {
                let n: Vec<i64> = v.split(',').map(int).collect();
                PivotLocation {
                    first_header_row: n[0],
                    first_data_row: n[1],
                    first_data_col: n[2],
                    row_page_count: n[3],
                    col_page_count: n[4],
                }
            })
        }
        "dcap" => pt.data_caption = v.into(),
        "rcap" => pt.row_header_caption = v.into(),
        "ccap" => pt.col_header_caption = v.into(),
        "gcap" => pt.grand_total_caption = v.into(),
        "mcap" => pt.missing_caption = v.into(),
        "hmiss" => pt.hide_missing = v == "1",
        "ecap" => pt.error_caption = v.into(),
        "serr" => pt.show_error = v == "1",
        _ => {}
    }
}

fn hex_list(l: &[String]) -> String {
    l.iter().map(|s| hx(s)).collect::<Vec<_>>().join(",")
}

/// Go `editPivot`.
fn pivot(pt: &PivotTable) -> String {
    let mut b = format!(
        "{{pt {} {} {} {} {} cf[{}] r[{}] c[{}] f[{}]",
        hx(&pt.name),
        hx(&pt.source_sheet),
        hx(&pt.source_range),
        hx(&pt.target_sheet),
        hx(&pt.location),
        hex_list(&pt.cache_fields),
        hex_list(&pt.rows),
        hex_list(&pt.cols),
        hex_list(&pt.filters)
    );
    for v in &pt.values {
        b.push_str(&format!(
            " (v {} {} {} {})",
            hx(&v.field),
            hx(&v.aggregation),
            hx(&v.display_name),
            hx(&v.num_fmt)
        ));
    }
    b.push_str(&format!(
        " {} {} {} {} {} s[",
        pt.row_grand_totals,
        pt.col_grand_totals,
        hx(&pt.style_name),
        hx(&pt.values_axis),
        pt.values_position
    ));
    for (k, v) in &pt.axis_sort {
        b.push_str(&format!("{}={},", hx(k), hx(v)));
    }
    b.push_str("] loc ");
    match &pt.location_info {
        None => b.push('-'),
        Some(l) => b.push_str(&format!(
            "{},{},{},{},{}",
            l.first_header_row,
            l.first_data_row,
            l.first_data_col,
            l.row_page_count,
            l.col_page_count
        )),
    }
    b.push_str(&format!(
        " {} {} {} {} {} {} {} {}}}",
        hx(&pt.data_caption),
        hx(&pt.row_header_caption),
        hx(&pt.col_header_caption),
        hx(&pt.grand_total_caption),
        hx(&pt.missing_caption),
        pt.hide_missing,
        hx(&pt.error_caption),
        pt.show_error
    ));
    b
}

/// Go `editFilterColumn`.
fn filter_column(a: &[&str]) -> FilterColumn {
    let mut fc = FilterColumn {
        col_id: int(a[0]),
        hidden_button: a[1] == "1",
        ..Default::default()
    };
    let opt = |v: &str| (!v.is_empty()).then(|| float(v));
    match a[2] {
        "filters" | "multi" => {
            if !a[3].is_empty() {
                fc.values = a[3].split('~').map(String::from).collect();
            }
            fc.blank = a[4] == "1";
            if !a[5].is_empty() {
                for g in a[5].split(';') {
                    let p: Vec<&str> = g.split(',').collect();
                    fc.date_groups.push(DateGroupItem {
                        year: int(p[0]),
                        month: int(p[1]),
                        day: int(p[2]),
                        hour: int(p[3]),
                        minute: int(p[4]),
                        second: int(p[5]),
                        grouping: p[6].into(),
                    });
                }
            }
            if a[2] == "multi" {
                fc.top10 = Some(Top10Filter {
                    val: 10.0,
                    ..Default::default()
                });
            }
        }
        "custom" => {
            let mut c = CustomFilters {
                and: a[3] == "1",
                filters: Vec::new(),
            };
            if !a[4].is_empty() {
                for x in a[4].split('~') {
                    let (op, v) = x.split_once(':').unwrap_or((x, ""));
                    c.filters.push(CustomFilter {
                        operator: op.into(),
                        val: v.into(),
                    });
                }
            }
            fc.custom = Some(c);
        }
        "top10" => {
            fc.top10 = Some(Top10Filter {
                bottom: a[3] == "1",
                percent: a[4] == "1",
                val: float(a[5]),
                filter_val: opt(a[6]),
            })
        }
        "dynamic" => {
            fc.dynamic = Some(DynamicFilter {
                filter_type: a[3].into(),
                val: opt(a[4]),
                max_val: opt(a[5]),
            })
        }
        "color" => {
            fc.color = Some(ColorFilter {
                font_color: a[3] == "1",
                style: (!a[4].is_empty()).then(|| Arc::new(style_spec(a[4]))),
            })
        }
        "icon" => {
            fc.icon = Some(IconFilter {
                icon_set: a[3].into(),
                icon_id: (!a[4].is_empty()).then(|| int(a[4])),
            })
        }
        _ => {}
    }
    if a.len() > 7 && !a[7].is_empty() {
        fc.raw = a[7].as_bytes().to_vec();
    }
    fc
}

fn style_opt(s: Option<&Arc<Style>>) -> String {
    s.map_or("-".into(), |s| style(s))
}

fn notes(cs: &[Comment]) -> String {
    cs.iter()
        .map(|c| format!(" [{},{} {} {}]", c.row, c.col, hx(&c.author), hx(&c.text)))
        .collect()
}

fn links(hs: &[Hyperlink]) -> String {
    hs.iter()
        .map(|h| {
            format!(
                " [{} {} {} {} {}]",
                hx(&h.r#ref),
                hx(&h.url),
                hx(&h.location),
                hx(&h.display),
                hx(&h.tooltip)
            )
        })
        .collect()
}

fn cfs(cfs: &[ConditionalFormatting]) -> String {
    let mut b = String::new();
    for cf in cfs {
        let ranges: Vec<String> = cf.ranges.iter().map(|r| hx(r)).collect();
        b.push_str(&format!(" {{cf {}", ranges.join(",")));
        for r in &cf.rules {
            let fs: Vec<String> = r.formulas.iter().map(|f| hx(f)).collect();
            b.push_str(&format!(
                " (rule {} {} {} {} {} {} [{}] {})",
                hx(&r.rule_type),
                hx(&r.operator),
                hx(&r.text),
                r.priority,
                r.stop_if_true,
                style_opt(r.style.as_ref()),
                fs.join(","),
                hb(&r.raw)
            ));
        }
        b.push('}');
    }
    b
}

fn auto_filter(af: Option<&AutoFilter>) -> String {
    let Some(af) = af else {
        return "none".into();
    };
    let mut b = format!("af {}", hx(&af.r#ref));
    for e in &af.extra {
        b.push_str(&format!(" (x {})", hb(e)));
    }
    for fc in &af.columns {
        let vals: Vec<String> = fc.values.iter().map(|v| hx(v)).collect();
        b.push_str(&format!(
            " (fc {} {} [{}] {} {}",
            fc.col_id,
            fc.hidden_button,
            vals.join(","),
            fc.blank,
            hb(&fc.raw)
        ));
        for g in &fc.date_groups {
            b.push_str(&format!(
                " dg {} {} {} {} {} {} {}",
                g.year,
                g.month,
                g.day,
                g.hour,
                g.minute,
                g.second,
                hx(&g.grouping)
            ));
        }
        if let Some(c) = &fc.custom {
            b.push_str(&format!(" custom {}", c.and));
            for f in &c.filters {
                b.push_str(&format!(" {}={}", hx(&f.operator), hx(&f.val)));
            }
        }
        if let Some(t) = &fc.top10 {
            b.push_str(&format!(
                " top10 {} {} {} {}",
                t.bottom,
                t.percent,
                common::f(t.val),
                opt_f(t.filter_val)
            ));
        }
        if let Some(d) = &fc.dynamic {
            b.push_str(&format!(
                " dyn {} {} {}",
                hx(&d.filter_type),
                opt_f(d.val),
                opt_f(d.max_val)
            ));
        }
        if let Some(c) = &fc.color {
            b.push_str(&format!(
                " color {} {}",
                c.font_color,
                style_opt(c.style.as_ref())
            ));
        }
        if let Some(ic) = &fc.icon {
            b.push_str(&format!(" icon {} {}", hx(&ic.icon_set), opt_i(ic.icon_id)));
        }
        b.push(')');
    }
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
/// Go `editState`.
#[derive(Default)]
struct State {
    cur: String,
    cfs: Vec<ConditionalFormatting>,
    af: Option<AutoFilter>,
    links: Vec<Hyperlink>,
    pt: Option<PivotTable>,
    dns: Vec<DefinedName>,
}

fn run(f: &mut File, st: &mut State, op: &[&str]) -> String {
    let a = &op[1..];
    let i = |k: usize| int(a[k]);
    let fl = |k: usize| float(a[k]);
    let bo = |k: usize| a[k] == "1";
    match op[0] {
        "names" => return hx(&f.sheet_names().join("\0")),
        "date1904" => return f.date1904().to_string(),
        "font" => return font(&f.default_font()),
        "sheet" => {
            st.cur = a[0].to_string();
            return res(f.sheet(a[0]).map(|_| ()));
        }
        "add" => {
            return res(f.add_sheet(a[0]).map(|s| {
                st.cur = s.name().to_string();
            }));
        }
        "delete" => return res(f.delete_sheet(a[0])),
        "move" => return res(f.move_sheet(a[0], i(1))),
        "save" => return saved(f),
        "parts" => return parts(f, a[0]),
        "pivots" => {
            return f
                .pivot_tables()
                .iter()
                .map(|p| format!(" {}", pivot(p)))
                .collect()
        }
        "pv.new" => {
            st.pt = Some(PivotTable {
                name: a[0].into(),
                source_sheet: a[1].into(),
                source_range: a[2].into(),
                target_sheet: a[3].into(),
                location: a[4].into(),
                ..Default::default()
            });
            return "-".into();
        }
        "pv.copy" => {
            let mut pts = f.pivot_tables();
            let k = int(a[0]) as usize;
            if k >= pts.len() {
                st.pt = None;
                return "none".into();
            }
            st.pt = Some(pts.swap_remove(k));
            return "-".into();
        }
        "pv.list" => {
            let l: Vec<String> = if a[1].is_empty() {
                Vec::new()
            } else {
                a[1].split('~').map(String::from).collect()
            };
            let pt = st.pt.as_mut().expect("pv.new");
            match a[0] {
                "cache" => pt.cache_fields = l,
                "rows" => pt.rows = l,
                "cols" => pt.cols = l,
                "filters" => pt.filters = l,
                _ => {}
            }
            return "-".into();
        }
        "pv.val" => {
            st.pt
                .as_mut()
                .expect("pv.new")
                .values
                .push(PivotValueField {
                    field: a[0].into(),
                    aggregation: a[1].into(),
                    display_name: a[2].into(),
                    num_fmt: a[3].into(),
                });
            return "-".into();
        }
        "pv.clrval" => {
            st.pt.as_mut().expect("pv.new").values.clear();
            return "-".into();
        }
        "pv.opt" => {
            pivot_opt(st.pt.as_mut().expect("pv.new"), a[0], a[1]);
            return "-".into();
        }
        "pv.add" => {
            let pt = st.pt.take().expect("pv.new");
            return res(f.add_pivot_table(&pt));
        }
        "pv.readd" => {
            let pts = f.pivot_tables();
            let mut out = format!("rm {}", res(f.remove_pivot_tables()));
            for pt in &pts {
                out.push_str(&format!(" {}", res(f.add_pivot_table(pt))));
            }
            return out;
        }
        "pvrm" => return res(f.remove_pivot_tables()),
        "dnames" => {
            return f
                .defined_names()
                .iter()
                .map(|d| {
                    format!(
                        " [{} {} {} {}]",
                        hx(&d.name),
                        hx(&d.refers_to),
                        opt_i(d.local_sheet),
                        d.hidden
                    )
                })
                .collect()
        }
        "dn.add" => {
            st.dns.push(DefinedName {
                name: a[0].into(),
                refers_to: a[1].into(),
                local_sheet: (a[2] != "-").then(|| int(a[2])),
                hidden: a[3] == "1",
            });
            return "-".into();
        }
        "dn.copy" => {
            st.dns = f.defined_names();
            return "-".into();
        }
        "dn.set" => {
            let dns = std::mem::take(&mut st.dns);
            return res(f.set_defined_names(&dns));
        }
        _ => {}
    }
    if let "hl.copy" | "cf.copy" | "af.copy" = op[0] {
        if let Err(e) = f.sheet(&st.cur) {
            return format!("no sheet err {}", hx(&e.to_string()));
        }
        let mut o = match f.sheet(a[0]) {
            Ok(o) => o,
            Err(e) => return res(Err(e)),
        };
        match op[0] {
            "hl.copy" => st.links = o.hyperlinks(),
            "cf.copy" => st.cfs = o.conditional_formats(),
            _ => st.af = o.auto_filter(),
        }
        return "-".into();
    }
    let mut s = match f.sheet(&st.cur) {
        Ok(s) => s,
        Err(e) => return format!("no sheet err {}", hx(&e.to_string())),
    };
    match op[0] {
        "setname" => {
            let r = s.set_name(a[0]);
            if r.is_ok() {
                st.cur = a[0].to_string();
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
        "comments" => return notes(&s.comments()),
        "setcomment" => {
            return res(s.set_comment(Comment {
                row: i(0),
                col: i(1),
                author: a[2].into(),
                text: a[3].into(),
            }))
        }
        "rmcomment" => return res(s.remove_comment(i(0), i(1))),
        "links" => return links(&s.hyperlinks()),
        "hl.add" => st.links.push(Hyperlink {
            r#ref: a[0].into(),
            url: a[1].into(),
            location: a[2].into(),
            display: a[3].into(),
            tooltip: a[4].into(),
        }),
        "hl.set" => {
            let links = std::mem::take(&mut st.links);
            return res(s.set_hyperlinks(&links));
        }
        "cfs" => return cfs(&s.conditional_formats()),
        "cf.block" => st.cfs.push(ConditionalFormatting {
            ranges: if a[0].is_empty() {
                Vec::new()
            } else {
                a[0].split(' ').map(String::from).collect()
            },
            rules: Vec::new(),
        }),
        "cf.rule" => {
            let rule = CfRule {
                rule_type: a[0].into(),
                operator: a[1].into(),
                text: a[2].into(),
                stop_if_true: bo(3),
                formulas: if a[4].is_empty() {
                    Vec::new()
                } else {
                    a[4].split('~').map(String::from).collect()
                },
                style: (!a[5].is_empty()).then(|| Arc::new(style_spec(a[5]))),
                raw: a[6].as_bytes().to_vec(),
                priority: 0,
            };
            st.cfs.last_mut().expect("a block").rules.push(rule);
        }
        "cf.set" => {
            let cfs = std::mem::take(&mut st.cfs);
            return res(s.set_conditional_formats(&cfs));
        }
        "af" => return auto_filter(s.auto_filter().as_ref()),
        "af.new" => {
            st.af = Some(AutoFilter {
                r#ref: a[0].into(),
                ..Default::default()
            })
        }
        "af.col" => st
            .af
            .as_mut()
            .expect("af.new")
            .columns
            .push(filter_column(a)),
        "af.extra" => st
            .af
            .as_mut()
            .expect("af.new")
            .extra
            .push(a[0].as_bytes().to_vec()),
        "af.set" => {
            let af = st.af.take();
            return res(s.set_auto_filter(af.as_ref()));
        }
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
            let mut st = State::default();
            for line in script.lines() {
                let op: Vec<&str> = line.split('|').collect();
                got.push_str(&format!("{line} => {}\n", run(&mut f, &mut st, &op)));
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
