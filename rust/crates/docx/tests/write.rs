//! Differential test of the DOCX package writer against Go. Go
//! `pkg/omnidoc/portdocx_test.go` (`TestRecordDOCXWrite`) records, for each
//! package of the reader corpus that Go reads, the parts of `docx.Bytes`
//! or its error; this test reads the package and writes the same
//! transcript of [`Document::package_parts`].
//!
//!     OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/omnidoc -run TestRecordDOCXWrite
//!     OMNIDOC_RECORD_DIR=/abs/dir cargo test --release -p omnidoc-docx --test write -- --nocapture
//!
//! Rule rels-order: see [`rels_order`]. Each written package must also
//! read again. `CASE=name` shows the
//! transcripts of one case.

use std::fmt::Write;

use omnidoc_docx::*;

fn fnv(b: &[u8]) -> u64 {
    let mut h: u64 = 14695981039346656037;
    for &c in b {
        h ^= u64::from(c);
        h = h.wrapping_mul(1099511628211);
    }
    h
}

fn transcript(parts: &[(String, Vec<u8>)]) -> String {
    let mut b = String::new();
    for (name, data) in parts {
        if name.ends_with(".xml") || name.ends_with(".rels") {
            let _ = write!(b, "part {name}\n{}\n", String::from_utf8_lossy(data));
        } else {
            let _ = writeln!(b, "part {name} {} {:x}", data.len(), fnv(data));
        }
    }
    b
}

const REL_NS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/";

fn text(s: &str) -> ParaChild {
    ParaChild::Run(Run {
        content: RunContent::Text(s.into()),
        ..Run::default()
    })
}

fn para(cs: Vec<ParaChild>) -> Block {
    Block::Paragraph(Paragraph {
        content: cs,
        ..Paragraph::default()
    })
}

fn link(target: &str, anchor: &str, s: &str) -> ParaChild {
    ParaChild::Hyperlink(Hyperlink {
        target: target.into(),
        anchor: anchor.into(),
        runs: vec![Run {
            content: RunContent::Text(s.into()),
            ..Run::default()
        }],
        ..Hyperlink::default()
    })
}

fn rgb(r: u8, g: u8, b: u8) -> Option<Color> {
    Some(Color { r, g, b })
}

fn hl(name: &str, c: Option<Color>) -> ParaChild {
    ParaChild::Run(Run {
        props: RunProps {
            highlight: c,
            highlight_name: name.into(),
            ..RunProps::default()
        },
        content: RunContent::Text("h".into()),
    })
}

fn rel(id: &str, target: &str, kind: &str) -> (String, Relationship) {
    (
        id.into(),
        Relationship {
            id: id.into(),
            target: target.into(),
            external: false,
            kind: format!("{REL_NS}{kind}"),
        },
    )
}

fn drawing(rel_id: &str) -> Drawing {
    Drawing {
        rel_id: rel_id.into(),
        ..Drawing::default()
    }
}

/// The documents of Go `portDocxBuilt`.
fn built(name: &str) -> Document {
    let zero = SectionProps {
        page_w: Twips(0),
        page_h: Twips(0),
        margin_top: Twips(0),
        margin_bottom: Twips(0),
        margin_left: Twips(0),
        margin_right: Twips(0),
        header: Twips(0),
        footer: Twips(0),
        gutter: Twips(0),
        header_ref_default: String::new(),
        footer_ref_default: String::new(),
    };
    let bad = |child: ParaChild, with_rel: bool| Document {
        rels: if with_rel {
            [rel("rId1", "word/media/x.png", "image")].into()
        } else {
            Default::default()
        },
        body: vec![para(vec![child])],
        section: zero.clone(),
        ..Document::default()
    };
    match name {
        "empty" => Document {
            section: zero,
            ..Document::default()
        },
        "drawing-no-rel" => bad(ParaChild::Drawing(drawing("")), false),
        "drawing-unknown-rel" => bad(ParaChild::Drawing(drawing("rId7")), false),
        "drawing-no-media" => bad(ParaChild::Drawing(drawing("rId1")), true),
        "link-unknown-rel" => bad(
            ParaChild::Hyperlink(Hyperlink {
                rel_id: "rId4".into(),
                runs: vec![Run {
                    content: RunContent::Text("x".into()),
                    ..Run::default()
                }],
                ..Hyperlink::default()
            }),
            true,
        ),
        "hand" => hand(zero),
        _ => panic!("no built document {name}"),
    }
}

fn hand(zero: SectionProps) -> Document {
    let mut doc = Document {
        styles: Some(default_styles()),
        comments: Some(Default::default()),
        section: zero,
        ..Document::default()
    };
    let img = doc.add_image("pic.png", b"png bytes".to_vec());
    let again = doc.add_image("pic.png", b"other bytes".to_vec());
    let jpg = doc.add_image("b.JPG", b"jpeg bytes".to_vec());
    doc.rels.extend([
        rel("custom", "word/../customXml/item1.xml", "customXml"),
        rel("zz", "word/foo.xml", "footer"),
        rel("odd", "customXml/./x//y.xml", "customXml"),
    ]);
    doc.styles.as_mut().unwrap().default_para_id = "CodeChar".into();
    doc.extra_parts = [
        ("customXml/item1.xml".into(), b"<a/>".to_vec()),
        ("customXml/item2.xml".into(), b"<b/>".to_vec()),
    ]
    .into();
    let hf = |s: &str| HeaderFooter {
        blocks: vec![para(vec![text(s)])],
    };
    doc.headers = [("h1".into(), hf("head")), ("zz".into(), hf("second"))].into();
    doc.footers = [("f9".into(), hf("foot"))].into();
    doc.numbering = Some(Numbering {
        abstract_nums: [(
            1,
            [(
                0,
                NumLevel {
                    format: NumFmt::UpperLetter,
                    text: "%1)".into(),
                    hanging: Some(Twips(360)),
                    ..NumLevel::default()
                },
            )]
            .into(),
        )]
        .into(),
        instances: [(
            5,
            NumInstance {
                abstract_id: 1,
                overrides: [
                    (0, LevelOverride { start: Some(3) }),
                    (1, LevelOverride::default()),
                ]
                .into(),
            },
        )]
        .into(),
    });
    doc.footnotes = Some(Notes {
        by_id: [(1, vec![para(vec![text("note")])])].into(),
    });
    doc.endnotes = Some(Notes::default());
    let run = |content| {
        ParaChild::Run(Run {
            content,
            ..Run::default()
        })
    };
    let a = "https://a.example/?x=1&y=2";
    doc.body = vec![
        para(vec![
            link(a, "", "one"),
            link(a, "", "two"),
            link("https://b.example/", "frag", "three"),
            link("", "top", "four"),
            hl("", rgb(0xFF, 0xFF, 0)),
            hl("none", rgb(1, 2, 3)),
            hl("", rgb(1, 2, 3)),
            hl("hex", rgb(0, 0xFF, 0)),
            run(RunContent::CommentRef(0)),
            run(RunContent::FootnoteRef(1)),
            ParaChild::Drawing(Drawing {
                width_emu: 9144,
                height_emu: 4572,
                description: "a \"q\" <b> & c\u{1f}".into(),
                title: "t&".into(),
                ..drawing(&img)
            }),
            ParaChild::Drawing(Drawing {
                anchored: true,
                ..drawing(&again)
            }),
            ParaChild::Drawing(Drawing {
                anchored: true,
                align_h: "<r>".into(),
                wrap: Some(Wrap::Through),
                ..drawing(&jpg)
            }),
            text("\tx\t"),
            text("  "),
            text("\u{a0}nb"),
            text("c\u{1}t\u{b}l \u{fffe}\u{ffff}"),
            ParaChild::Revision(Revision {
                kind: RevisionKind::Delete,
                id: 3,
                author: String::new(),
                date: String::new(),
                content: vec![link(a, "", "gone")],
            }),
        ]),
        Block::Paragraph(Paragraph {
            props: ParagraphProps {
                ilvl: 2,
                num_id: Some(5),
                first_line: Some(Twips(-720)),
                change: Some(Box::new(ParaPropsChange {
                    mark: RevisionMark {
                        id: 8,
                        author: "A&B".into(),
                        date: String::new(),
                    },
                    previous: ParagraphProps::default(),
                })),
                ..ParagraphProps::default()
            },
            content: vec![ParaChild::Run(Run {
                props: RunProps {
                    family: Some("Mono".into()),
                    change: Some(Box::new(RunPropsChange {
                        mark: RevisionMark {
                            id: 9,
                            ..RevisionMark::default()
                        },
                        previous: RunProps::default(),
                    })),
                    ..RunProps::default()
                },
                content: RunContent::Text("r".into()),
            })],
        }),
        Block::Table(Table {
            props: TableProps {
                width_pct: 5000,
                justify: Justify::Center,
                ..TableProps::default()
            },
            rows: vec![TableRow {
                props: RowProps {
                    is_header: false,
                    height: Twips(400),
                },
                cells: vec![
                    TableCell {
                        grid_span: 0,
                        ..TableCell::default()
                    },
                    TableCell {
                        grid_span: 2,
                        props: CellProps {
                            width_dxa: Twips(100),
                            v_align: CellVAlign::Bottom,
                            change: Some(Box::new(CellPropsChange {
                                mark: RevisionMark {
                                    id: 1,
                                    author: String::new(),
                                    date: "d".into(),
                                },
                                previous: CellProps {
                                    width_dxa: Twips(50),
                                    shading: rgb(1, 2, 3),
                                    v_align: CellVAlign::Center,
                                    ..CellProps::default()
                                },
                            })),
                            ..CellProps::default()
                        },
                        blocks: vec![para(vec![text("cell")])],
                        ..TableCell::default()
                    },
                ],
            }],
            ..Table::default()
        }),
    ];
    doc
}

/// Rule xml-chars: Go writes the characters that XML 1.0 does not allow
/// (a control character of a text), and a consumer cannot read the part.
/// The port drops them; the transcripts are equal without them.
fn xml_chars(t: &str) -> String {
    t.chars()
        .filter(|&c| {
            matches!(c, '\t' | '\n' | '\r' | '\u{20}'..='\u{D7FF}' | '\u{E000}'..='\u{FFFD}' | '\u{10000}'..)
        })
        .collect()
}

/// The lines of the relationships part of the main part.
fn rels_lines(t: &str) -> Option<(usize, Vec<&str>)> {
    let start = t.find("part word/_rels/document.xml.rels\n")?;
    let body = &t[start..];
    let end = body.find("</Relationships>")?;
    Some((start, body[..end].lines().collect()))
}

/// Rule rels-order: Go sorts the relationship ids "rIdN" by number and
/// other pairs as text. That is not a total order when an id that starts
/// with "rId" is not a number ("rId1x"), and the Go order then depends on
/// the sort algorithm. The port uses a total order (see `rel_order` in
/// src/write.rs). The transcripts are equal when the lines of the part are
/// sorted, and the numbered ids of the port are in ascending order.
fn rels_order(want: &str, got: &str) -> bool {
    let (Some((ws, mut w)), Some((gs, g))) = (rels_lines(want), rels_lines(got)) else {
        return false;
    };
    let id = |l: &str| {
        l.strip_prefix("<Relationship Id=\"")
            .and_then(|r| r.split('"').next())
            .map(str::to_string)
    };
    let ids: Vec<String> = g.iter().filter_map(|l| id(l)).collect();
    let odd = ids.iter().any(|i| {
        i.strip_prefix("rId")
            .is_some_and(|n| n.parse::<i64>().is_err())
    });
    let nums: Vec<i64> = ids
        .iter()
        .filter_map(|i| i.strip_prefix("rId")?.parse().ok())
        .collect();
    if !odd || !nums.is_sorted() {
        return false;
    }
    let mut g2 = g.clone();
    w.sort_unstable();
    g2.sort_unstable();
    let rest = |t: &str, s: usize, n: usize| {
        let body = &t[s..];
        (t[..s].to_string(), body[n..].to_string())
    };
    let wn = w.iter().map(|l| l.len() + 1).sum::<usize>();
    let gn = g.iter().map(|l| l.len() + 1).sum::<usize>();
    w == g2 && rest(want, ws, wn) == rest(got, gs, gn)
}

fn next<'a>(rest: &mut &'a [u8]) -> &'a [u8] {
    let n = u32::from_le_bytes(rest[..4].try_into().unwrap()) as usize;
    let b = &rest[4..4 + n];
    *rest = &rest[4 + n..];
    b
}

#[test]
fn docx_writer() {
    let Some(dir) = std::env::var_os("OMNIDOC_RECORD_DIR") else {
        eprintln!("OMNIDOC_RECORD_DIR not set");
        return;
    };
    let path = std::path::Path::new(&dir).join("docxw.bin");
    let Ok(rec) = std::fs::read(&path) else {
        eprintln!("{} not found", path.display());
        return;
    };
    assert_eq!(&rec[..8], b"DOCXW1\0\0");
    let mut rest = &rec[8..];
    let only = std::env::var("CASE").ok();
    let (mut cases, mut errors, mut by_rule, mut xml_rule, mut differ) = (0, 0, 0, 0, 0);
    while !rest.is_empty() {
        let name = String::from_utf8_lossy(next(&mut rest)).into_owned();
        let data = next(&mut rest);
        let mut want = String::from_utf8_lossy(next(&mut rest)).into_owned();
        cases += 1;
        let doc = match name.strip_prefix("built/") {
            Some(b) => built(b),
            None => Document::open_bytes(data).unwrap_or_else(|e| panic!("{name}: {e}")),
        };
        let got = match doc.package_parts() {
            Ok(parts) => transcript(&parts),
            Err(e) => format!("error {e}\n"),
        };
        if want.starts_with("error ") {
            errors += 1;
        } else {
            let out = doc.to_bytes().unwrap_or_else(|e| panic!("{name}: {e}"));
            if let Err(e) = Document::open_bytes(&out) {
                panic!("{name}: the written package does not read: {e}");
            }
        }
        if only.as_deref() == Some(name.as_str()) {
            eprintln!("go:\n{want}\nrust:\n{got}");
        }
        let clean = xml_chars(&want);
        if clean != want {
            xml_rule += 1;
            want = clean;
        }
        if got == want {
            continue;
        }
        if rels_order(&want, &got) {
            by_rule += 1;
            continue;
        }
        differ += 1;
        if differ <= 6 {
            let at = want
                .bytes()
                .zip(got.bytes())
                .position(|(a, b)| a != b)
                .unwrap_or(want.len().min(got.len()));
            let from = at.saturating_sub(150);
            let from = (0..=from)
                .rev()
                .find(|&i| want.is_char_boundary(i) && got.is_char_boundary(i))
                .unwrap_or(0);
            let end = |s: &str| {
                (0..=(at + 150).min(s.len()))
                    .rev()
                    .find(|&i| s.is_char_boundary(i))
                    .unwrap_or(0)
            };
            eprintln!(
                "DIFF {name}\n go: {}\n rs: {}",
                &want[from..end(&want)],
                &got[from..end(&got)]
            );
        }
    }
    eprintln!(
        "docx writer: {cases} cases ({errors} errors, {by_rule} by rule rels-order, {xml_rule} by rule xml-chars), {differ} differ"
    );
    assert_eq!(differ, 0);
}
