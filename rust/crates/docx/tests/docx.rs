//! Differential test of the DOCX reader against Go. Go
//! `pkg/omnidoc/portdocx_test.go` records, for each package, a canonical
//! dump of the model or the error of `docx.OpenBytes`; this test writes the
//! same dump.
//!
//!     OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/omnidoc -run TestRecordDOCX
//!     OMNIDOC_RECORD_DIR=/abs/dir cargo test --release -p omnidoc-docx --test docx -- --nocapture
//!
//! Rules: an error of the XML tokenizer is compared to the context of the
//! reader (`docx: malformed XML: p: `): the two tokenizers give other texts
//! and can stop in other elements of one malformed part, so a malformed part
//! is compared by its kind. A case named `fixed/…` is a Go defect that the
//! port does not copy; `fixed` checks the Rust result of each. `CASE=name`
//! shows the dumps of one case.

use std::fmt::Write;

use omnidoc_docx::*;
use omnidoc_gostd::quote;

fn q(s: &str) -> String {
    quote(s)
}

fn color(c: Option<Color>) -> String {
    c.map_or("-".into(), |c| format!("{:02x}{:02x}{:02x}", c.r, c.g, c.b))
}

fn opt<T: std::fmt::Display>(v: Option<T>) -> String {
    v.map_or("-".into(), |v| v.to_string())
}

fn fnv(b: &[u8]) -> u64 {
    let mut h: u64 = 14695981039346656037;
    for &c in b {
        h ^= u64::from(c);
        h = h.wrapping_mul(1099511628211);
    }
    h
}

fn justify(j: Justify) -> i64 {
    match j {
        Justify::Left => 0,
        Justify::Center => 1,
        Justify::Right => 2,
        Justify::Both => 3,
    }
}

struct D(String);

impl D {
    fn mark(&mut self, m: &RevisionMark) {
        writeln!(self.0, "mark {} {} {}", m.id, q(&m.author), q(&m.date)).unwrap();
    }

    fn borders(&mut self, b: &BoxBorders) {
        for e in [&b.top, &b.bottom, &b.left, &b.right] {
            write!(
                self.0,
                " [{} {} {} {}]",
                e.none,
                q(&e.style),
                e.size_eighth_pt,
                color(e.color)
            )
            .unwrap();
        }
    }

    fn section(&mut self, s: &SectionProps) {
        writeln!(
            self.0,
            "section {} {} {} {} {} {} {} {} {} {} {}",
            s.page_w.0,
            s.page_h.0,
            s.margin_top.0,
            s.margin_bottom.0,
            s.margin_left.0,
            s.margin_right.0,
            s.header.0,
            s.footer.0,
            s.gutter.0,
            q(&s.header_ref_default),
            q(&s.footer_ref_default)
        )
        .unwrap();
    }

    fn pprops(&mut self, p: &ParagraphProps) {
        let tw = |t: Option<Twips>| opt(t.map(|t| t.0));
        let rule = match p.line_rule {
            LineRule::Auto => 0,
            LineRule::Exact => 1,
            LineRule::AtLeast => 2,
        };
        write!(
            self.0,
            "ppr {} {} {} {} {} {} {} {} {} {}",
            q(&p.style_id),
            opt(p.justify.map(justify)),
            tw(p.spacing_before),
            tw(p.spacing_after),
            tw(p.line),
            rule,
            tw(p.indent_left),
            tw(p.indent_right),
            tw(p.first_line),
            p.page_break_before
        )
        .unwrap();
        write!(self.0, " num {} {}", opt(p.num_id), p.ilvl).unwrap();
        if let Some(b) = &p.borders {
            self.0.push_str(" borders");
            self.borders(b);
        }
        for ts in &p.tab_stops {
            write!(self.0, " tab {} {}", ts.pos.0, q(&ts.align)).unwrap();
        }
        if let Some(f) = &p.frame {
            write!(
                self.0,
                " frame {} {} {} {} {} {} {} {}",
                q(&f.drop_cap),
                f.lines,
                q(&f.wrap),
                q(&f.h_anchor),
                q(&f.v_anchor),
                f.w.0,
                f.h.0,
                f.h_space.0
            )
            .unwrap();
        }
        self.0.push('\n');
        if let Some(ch) = &p.change {
            self.0.push_str("pprchange ");
            self.mark(&ch.mark);
            self.pprops(&ch.previous);
        }
        if let Some(s) = &p.sect_pr {
            self.0.push('p');
            self.section(s);
        }
    }

    fn rprops(&mut self, p: &RunProps) {
        let vert = match p.vert_align {
            VertAlign::Baseline => 0,
            VertAlign::Superscript => 1,
            VertAlign::Subscript => 2,
        };
        writeln!(
            self.0,
            "rpr {} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {}",
            opt(p.bold),
            opt(p.italic),
            opt(p.underline),
            opt(p.size_half_pts),
            color(p.color),
            p.family.as_deref().map_or("-".into(), q),
            opt(p.strike),
            vert,
            color(p.highlight),
            q(&p.highlight_name),
            opt(p.caps),
            opt(p.small_caps),
            q(&p.underline_style),
            color(p.underline_color),
            q(&p.style_id),
            color(p.shading)
        )
        .unwrap();
        if let Some(ch) = &p.change {
            self.0.push_str("rprchange ");
            self.mark(&ch.mark);
            self.rprops(&ch.previous);
        }
    }

    fn run(&mut self, r: &Run) {
        // Go keeps a reference id 0 as no reference: the run dumps as text.
        match &r.content {
            RunContent::NoteSep(s) => {
                let k = match s {
                    NoteSep::Separator => 1,
                    NoteSep::Continuation => 2,
                };
                writeln!(self.0, "sep {k}").unwrap();
            }
            RunContent::CommentRef(id) => writeln!(self.0, "cref {id}").unwrap(),
            RunContent::Break(b) => {
                let k = match b {
                    BreakKind::Line => 1,
                    BreakKind::Page => 2,
                    BreakKind::Column => 3,
                };
                writeln!(self.0, "br {k}").unwrap();
            }
            RunContent::FootnoteRef(id) if *id != 0 => writeln!(self.0, "fref {id}").unwrap(),
            RunContent::EndnoteRef(id) if *id != 0 => writeln!(self.0, "eref {id}").unwrap(),
            RunContent::FootnoteRef(_) | RunContent::EndnoteRef(_) => {
                writeln!(self.0, "text \"\"").unwrap()
            }
            RunContent::Text(t) => writeln!(self.0, "text {}", q(t)).unwrap(),
        }
        self.rprops(&r.props);
    }

    fn children(&mut self, cs: &[ParaChild]) {
        for c in cs {
            match c {
                ParaChild::Run(r) => self.run(r),
                ParaChild::Hyperlink(h) => {
                    writeln!(
                        self.0,
                        "link {} {} {} {}",
                        q(&h.rel_id),
                        q(&h.anchor),
                        q(&h.target),
                        h.runs.len()
                    )
                    .unwrap();
                    for r in &h.runs {
                        self.run(r);
                    }
                }
                ParaChild::Drawing(x) => {
                    let wrap = match x.wrap {
                        None => "",
                        Some(Wrap::Square) => "square",
                        Some(Wrap::TopAndBottom) => "topAndBottom",
                        Some(Wrap::Tight) => "tight",
                        Some(Wrap::Through) => "through",
                        Some(Wrap::None) => "none",
                    };
                    writeln!(
                        self.0,
                        "drawing {} {} {} {} {} {} {} {}",
                        q(&x.rel_id),
                        x.width_emu,
                        x.height_emu,
                        x.anchored,
                        q(wrap),
                        q(&x.align_h),
                        q(&x.description),
                        q(&x.title)
                    )
                    .unwrap();
                }
                ParaChild::Revision(v) => {
                    let k = match v.kind {
                        RevisionKind::Insert => 0,
                        RevisionKind::Delete => 1,
                    };
                    writeln!(
                        self.0,
                        "rev {k} {} {} {} {}",
                        v.id,
                        q(&v.author),
                        q(&v.date),
                        v.content.len()
                    )
                    .unwrap();
                    self.children(&v.content);
                }
                ParaChild::CommentStart(id) => writeln!(self.0, "cstart {id}").unwrap(),
                ParaChild::CommentEnd(id) => writeln!(self.0, "cend {id}").unwrap(),
            }
        }
    }

    fn cprops(&mut self, p: &CellProps) {
        self.0.push_str("cpr");
        self.borders(&p.borders);
        let va = match p.v_align {
            CellVAlign::Top => 0,
            CellVAlign::Center => 1,
            CellVAlign::Bottom => 2,
        };
        writeln!(self.0, " {} {} {va}", color(p.shading), p.width_dxa.0).unwrap();
        if let Some(ch) = &p.change {
            self.0.push_str("tcprchange ");
            self.mark(&ch.mark);
            self.cprops(&ch.previous);
        }
    }

    fn blocks(&mut self, bs: &[Block]) {
        for b in bs {
            match b {
                Block::Paragraph(p) => {
                    writeln!(self.0, "p {}", p.content.len()).unwrap();
                    self.pprops(&p.props);
                    self.children(&p.content);
                }
                Block::Table(t) => {
                    let grid: Vec<String> = t.grid.iter().map(|g| g.0.to_string()).collect();
                    write!(
                        self.0,
                        "tbl [{}] {} {} {} {}",
                        grid.join(" "),
                        t.props.width_pct,
                        t.props.width_dxa.0,
                        justify(t.props.justify),
                        t.props.layout_fixed
                    )
                    .unwrap();
                    self.borders(&t.props.borders);
                    writeln!(self.0, " {} {}", color(t.props.shading), t.rows.len()).unwrap();
                    for row in &t.rows {
                        writeln!(
                            self.0,
                            "tr {} {} {}",
                            row.props.is_header,
                            row.props.height.0,
                            row.cells.len()
                        )
                        .unwrap();
                        for c in &row.cells {
                            let vm = match c.v_merge {
                                VMerge::None => 0,
                                VMerge::Restart => 1,
                                VMerge::Continue => 2,
                            };
                            writeln!(self.0, "tc {} {vm} {}", c.grid_span, c.blocks.len()).unwrap();
                            self.cprops(&c.props);
                            if let Some(m) = &c.ins {
                                self.0.push_str("ins ");
                                self.mark(m);
                            }
                            if let Some(m) = &c.del {
                                self.0.push_str("del ");
                                self.mark(m);
                            }
                            self.blocks(&c.blocks);
                        }
                    }
                }
            }
        }
    }
}

fn dump(doc: &Document) -> String {
    let mut d = D(String::new());
    d.section(&doc.section);
    writeln!(d.0, "sections {}", doc.sections.len()).unwrap();
    for s in &doc.sections {
        d.section(s);
    }
    writeln!(d.0, "body {}", doc.body.len()).unwrap();
    d.blocks(&doc.body);
    if let Some(s) = &doc.styles {
        writeln!(d.0, "styles {} {}", q(&s.default_para_id), s.by_id.len()).unwrap();
        d.rprops(&s.doc_default_run);
        d.pprops(&s.doc_default_para);
        for (id, st) in &s.by_id {
            writeln!(
                d.0,
                "style {} {} {} {} {}",
                q(id),
                q(&st.id),
                q(&st.name),
                q(&st.kind),
                q(&st.based_on)
            )
            .unwrap();
            d.rprops(&st.run);
            d.pprops(&st.para);
        }
    }
    if let Some(n) = &doc.numbering {
        writeln!(
            d.0,
            "numbering {} {}",
            n.abstract_nums.len(),
            n.instances.len()
        )
        .unwrap();
        for (id, levels) in &n.abstract_nums {
            writeln!(d.0, "abstract {id} {}", levels.len()).unwrap();
            for (l, x) in levels {
                let fmt = match x.format {
                    NumFmt::Decimal => 0,
                    NumFmt::Bullet => 1,
                    NumFmt::LowerRoman => 2,
                    NumFmt::UpperRoman => 3,
                    NumFmt::LowerLetter => 4,
                    NumFmt::UpperLetter => 5,
                    NumFmt::None => 6,
                };
                writeln!(
                    d.0,
                    "lvl {l} {fmt} {} {} {} {}",
                    q(&x.text),
                    opt(x.start),
                    opt(x.indent_left.map(|t| t.0)),
                    opt(x.hanging.map(|t| t.0))
                )
                .unwrap();
            }
        }
        for (id, inst) in &n.instances {
            write!(d.0, "num {id} {}", inst.abstract_id).unwrap();
            for (l, ov) in &inst.overrides {
                write!(d.0, " [{l} {}]", opt(ov.start)).unwrap();
            }
            d.0.push('\n');
        }
    }
    for (k, r) in &doc.rels {
        writeln!(
            d.0,
            "rel {} {} {} {} {}",
            q(k),
            q(&r.id),
            q(&r.target),
            r.external,
            q(&r.kind)
        )
        .unwrap();
    }
    for m in [&doc.media, &doc.extra_parts] {
        writeln!(d.0, "parts {}", m.len()).unwrap();
        for (k, v) in m {
            writeln!(d.0, "part {} {} {:x}", q(k), v.len(), fnv(v)).unwrap();
        }
    }
    for hf in [&doc.headers, &doc.footers] {
        writeln!(d.0, "hf {}", hf.len()).unwrap();
        for (k, v) in hf {
            writeln!(d.0, "hf {} {}", q(k), v.blocks.len()).unwrap();
            d.blocks(&v.blocks);
        }
    }
    for n in [&doc.footnotes, &doc.endnotes] {
        let Some(n) = n else {
            d.0.push_str("notes -\n");
            continue;
        };
        writeln!(d.0, "notes {}", n.by_id.len()).unwrap();
        for (id, blocks) in &n.by_id {
            writeln!(d.0, "note {id} {}", blocks.len()).unwrap();
            d.blocks(blocks);
        }
    }
    match &doc.comments {
        None => d.0.push_str("comments -\n"),
        Some(cs) => {
            writeln!(d.0, "comments {}", cs.len()).unwrap();
            for (id, c) in cs {
                writeln!(
                    d.0,
                    "comment {id} {} {} {} {} {}",
                    c.id,
                    q(&c.author),
                    q(&c.initials),
                    q(&c.date),
                    c.body.len()
                )
                .unwrap();
                d.blocks(&c.body);
            }
        }
    }
    d.0
}

/// The text of a malformed-XML error to its context (`docx: malformed XML:
/// p: `).
fn xml_context(e: &str) -> Option<&str> {
    let rest = e.strip_prefix("docx: malformed XML: ")?;
    let ctx = rest.split(": ").next()?;
    Some(&e[.."docx: malformed XML: ".len() + ctx.len()])
}

fn fixed(name: &str, got: &Result<Document, Error>) {
    match name {
        "fixed/absolute-targets" => {
            let doc = got.as_ref().expect("a document");
            let st = &doc.styles.as_ref().expect("the styles part").by_id["S"];
            assert_eq!(st.name, "absolute");
            assert_eq!(doc.rels["img"].target, "word/media/pic.png");
        }
        "fixed/deep-tables" | "fixed/deep-revisions" | "fixed/seed-deep-tables" => {
            assert_eq!(
                got.as_ref().err().map(|e| e.kind),
                Some(ErrorKind::TooDeeplyNested)
            );
        }
        // The reader keeps the span; the lowering caps it (omnidoc
        // tests/docx_boxes.rs).
        "fixed/seed-gridspan" => {
            let doc = got.as_ref().expect("a document");
            let Block::Table(t) = &doc.body[0] else {
                panic!("a table")
            };
            assert_eq!(t.rows[0].cells[0].grid_span, 2_000_000_000);
        }
        // Go accepts an element with a repeated attribute; it is not XML.
        "fixed/repeated-attribute" => {
            assert_eq!(
                got.as_ref().err().map(|e| e.kind),
                Some(ErrorKind::MalformedXml)
            );
        }
        _ => panic!("no rule for {name}"),
    }
}

fn next<'a>(rest: &mut &'a [u8]) -> &'a [u8] {
    let n = u32::from_le_bytes(rest[..4].try_into().unwrap()) as usize;
    let b = &rest[4..4 + n];
    *rest = &rest[4 + n..];
    b
}

#[test]
fn docx_reader() {
    let Some(dir) = std::env::var_os("OMNIDOC_RECORD_DIR") else {
        eprintln!("OMNIDOC_RECORD_DIR not set");
        return;
    };
    let path = std::path::Path::new(&dir).join("docx.bin");
    let Ok(rec) = std::fs::read(&path) else {
        eprintln!("{} not found", path.display());
        return;
    };
    assert_eq!(&rec[..8], b"DOCXR1\0\0");
    let mut rest = &rec[8..];
    let only = std::env::var("CASE").ok();
    let (mut cases, mut errors, mut by_rule, mut fixed_n, mut differ) = (0, 0, 0, 0, 0);
    while !rest.is_empty() {
        let name = String::from_utf8_lossy(next(&mut rest)).into_owned();
        let data = next(&mut rest).to_vec();
        let want = String::from_utf8_lossy(next(&mut rest)).into_owned();
        cases += 1;
        // A thread with a large stack: the drop of a deep model recurses.
        let got = std::thread::Builder::new()
            .stack_size(64 << 20)
            .spawn(move || Document::open_bytes(&data))
            .unwrap()
            .join()
            .unwrap();
        if name.starts_with("fixed/") {
            fixed(&name, &got);
            fixed_n += 1;
            continue;
        }
        let got_text = match &got {
            Ok(doc) => dump(doc),
            Err(e) => format!("error {e}\n"),
        };
        if want.starts_with("error ") {
            errors += 1;
        }
        if only.as_deref() == Some(name.as_str()) {
            eprintln!("go:\n{want}\nrust:\n{got_text}");
        }
        if got_text == want {
            continue;
        }
        let (w, g) = (
            want.trim_end().trim_start_matches("error "),
            got_text.trim_end().trim_start_matches("error "),
        );
        if want.starts_with("error ") && got_text.starts_with("error ") {
            if let (Some(a), Some(b)) = (xml_context(w), xml_context(g)) {
                if a == b || (w.contains("XML syntax error") || w.contains("xml: ")) {
                    by_rule += 1;
                    continue;
                }
            }
        }
        differ += 1;
        if differ <= 6 {
            let at = want
                .bytes()
                .zip(got_text.bytes())
                .position(|(a, b)| a != b)
                .unwrap_or(want.len().min(got_text.len()));
            let from = want[..at].rfind('\n').map_or(0, |i| i + 1);
            eprintln!(
                "DIFF {name}\n go: {}\n rs: {}",
                &want[from..(at + 200).min(want.len())],
                &got_text[from.min(got_text.len())..(at + 200).min(got_text.len())]
            );
        }
    }
    eprintln!(
        "docx: {cases} cases ({errors} errors, {by_rule} XML error texts by rule, {fixed_n} fixed), {differ} differ"
    );
    assert_eq!(differ, 0);
}
