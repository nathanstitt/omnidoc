//! Differential test of the PPTX reader against Go. Go
//! `pkg/internal/pptx/portpptx_test.go` records, for each package, the
//! fields of the presentation or the error:
//!
//!     OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/internal/pptx -run TestRecordPPTX
//!     OMNIDOC_RECORD_DIR=/abs/dir cargo test --release -p omnidoc --test pptx -- --nocapture
//!
//! An error of the XML reader is compared up to the XML text: the two XML
//! readers give other texts (and can stop at another place in a part that
//! is not well-formed). `CASE=name` shows the transcripts of one case.

mod common;

use std::fmt::Write;

use omnidoc::differential::pptx::{Align, Bullet, Paragraph};
use omnidoc::differential::{pptx_html, Presentation};
use omnidoc::Format;
use omnidoc_gostd::{format_g, quote};

#[test]
fn pptx_frontend() {
    common::frontend("pptx-frontend.bin", Format::Pptx, Some(pptx_html));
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

fn hb(b: &[u8]) -> String {
    let mut out = String::from("x");
    for c in b {
        write!(out, "{c:02x}").unwrap();
    }
    out
}

fn paras(b: &mut String, indent: &str, paras: &[Paragraph]) {
    for p in paras {
        let bullet = match p.bullet {
            Bullet::None => "",
            Bullet::Char => "char",
            Bullet::Auto => "auto",
        };
        let align = match p.align {
            None => "",
            Some(Align::Center) => "center",
            Some(Align::Right) => "right",
            Some(Align::Justify) => "justify",
        };
        writeln!(
            b,
            "{indent}para {} {} {}",
            p.level,
            quote(bullet),
            quote(align)
        )
        .unwrap();
        for r in &p.runs {
            writeln!(
                b,
                "{indent} run {} {} {} {} {}",
                hb(r.text.as_bytes()),
                r.bold,
                r.italic,
                format_g(r.size_pt),
                quote(&r.color_rgb)
            )
            .unwrap();
        }
    }
}

fn transcript(data: &[u8]) -> String {
    let mut b = String::new();
    let p = match Presentation::open_bytes(data) {
        Ok(p) => p,
        Err(e) => {
            writeln!(b, "error {}", hb(e.to_string().as_bytes())).unwrap();
            return b;
        }
    };
    writeln!(
        b,
        "size {} {}",
        format_g(p.slide_w_pt),
        format_g(p.slide_h_pt)
    )
    .unwrap();
    for s in &p.slides {
        b.push_str("slide\n");
        for sh in &s.shapes {
            writeln!(
                b,
                " shape {} {} {} {} {} {}",
                sh.kind as u8,
                format_g(sh.x_pt),
                format_g(sh.y_pt),
                format_g(sh.w_pt),
                format_g(sh.h_pt),
                sh.is_title
            )
            .unwrap();
            paras(&mut b, "  ", &sh.paragraphs);
            if let Some(img) = &sh.image {
                writeln!(b, "  image {} {}", quote(&img.name), hb(&img.data)).unwrap();
            }
            for row in &sh.table {
                b.push_str("  row\n");
                for c in row {
                    writeln!(b, "   cell {} {} {}", c.grid_span, c.row_span, c.merged).unwrap();
                    paras(&mut b, "    ", &c.paragraphs);
                }
            }
        }
    }
    if b.len() > 1 << 20 {
        let h = b.bytes().fold(14_695_981_039_346_656_037_u64, |h, c| {
            (h ^ u64::from(c)).wrapping_mul(1_099_511_628_211)
        });
        b = format!("big {} {h:016x}\n", b.len());
    }
    b
}

/// Both texts are XML errors after the same context: the Go text has a Go
/// XML error where the Rust text has another.
fn xml_error_text(want: &str, got: &str) -> bool {
    let (Some(w), Some(g)) = (want.strip_prefix("error x"), got.strip_prefix("error x")) else {
        return false;
    };
    let unhex = |h: &str| -> String {
        let b: Vec<u8> = (0..h.trim_end().len() / 2)
            .map(|i| u8::from_str_radix(&h[2 * i..2 * i + 2], 16).unwrap())
            .collect();
        String::from_utf8_lossy(&b).into_owned()
    };
    let (w, g) = (unhex(w), unhex(g));
    let Some(i) = w.find("XML syntax error").or_else(|| w.find("xml: ")) else {
        return false;
    };
    g.len() > i && g.starts_with(&w[..i])
}

#[test]
fn presentations() {
    let Some(dir) = std::env::var_os("OMNIDOC_RECORD_DIR") else {
        return;
    };
    let file = std::fs::read(std::path::Path::new(&dir).join("pptx.bin")).expect("pptx.bin");
    assert_eq!(&file[..8], b"PPTXR1\0\0");
    let only = std::env::var("CASE").ok();
    let mut r = Reader(&file[8..]);
    let (mut n, mut same, mut xml_text, mut errors) = (0, 0, 0, 0);
    let mut differ = Vec::new();
    while !r.0.is_empty() {
        let name = String::from_utf8(r.bytes().to_vec()).unwrap();
        let data = r.bytes();
        let want = String::from_utf8(r.bytes().to_vec()).unwrap();
        if only.as_ref().is_some_and(|o| *o != name) {
            continue;
        }
        n += 1;
        let got = transcript(data);
        if only.is_some() {
            eprintln!("--- go\n{want}--- rust\n{got}");
        }
        if want.starts_with("error ") {
            errors += 1;
        }
        if got == want {
            same += 1;
        } else if xml_error_text(&want, &got) {
            xml_text += 1;
            eprintln!("XML error text: {name}");
        } else {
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
            differ.push(format!(
                "{name}: line {line}\n  go   {}\n  rust {}",
                show(&want),
                show(&got)
            ));
        }
    }
    eprintln!(
        "pptx: {n} cases ({errors} errors), {same} equal, {} differ; rules: {xml_text} XML error texts",
        differ.len()
    );
    for d in differ.iter().take(30) {
        eprintln!("{d}");
    }
    assert!(
        differ.is_empty(),
        "{} presentations differ from Go",
        differ.len()
    );
}
