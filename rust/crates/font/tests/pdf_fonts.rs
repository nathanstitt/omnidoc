//! Differential test of the PDF font types against Go. Go
//! `pkg/internal/font/portfonts_test.go` makes the glyph source of each font
//! in the page resources of each fixture PDF, decodes four byte strings, and
//! records a summary of each glyph:
//!
//!     OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/internal/font -run TestRecordPDFFonts
//!     OMNIDOC_RECORD_DIR=/abs/dir cargo test -p omnidoc-font --test pdf_fonts -- --nocapture
//!
//! With no `OMNIDOC_RECORD_DIR` the test does nothing.

use omnidoc_content::Glyph;
use omnidoc_font::FontError;
use omnidoc_pdf::Document;
use omnidoc_render::Segment;

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> &'a [u8] {
        let (head, tail) = self.0.split_at(n);
        self.0 = tail;
        head
    }
    fn u8(&mut self) -> u8 {
        self.take(1)[0]
    }
    fn u32(&mut self) -> u32 {
        u32::from_le_bytes(self.take(4).try_into().unwrap())
    }
    fn f64(&mut self) -> f64 {
        f64::from_le_bytes(self.take(8).try_into().unwrap())
    }
    fn bytes(&mut self) -> &'a [u8] {
        let n = self.u32() as usize;
        self.take(n)
    }
}

/// The strings of Go `portStrings`.
fn port_strings() -> Vec<Vec<u8>> {
    let one: Vec<u8> = (0..=255).collect();
    let two: Vec<u8> = (0..400u32)
        .chain(0x2000..0x2020)
        .chain(0xFFF0..0x10000)
        .flat_map(|c| [(c >> 8) as u8, c as u8])
        .collect();
    vec![one, two, vec![0x41], vec![]]
}

/// The outline summary of Go `putGlyphSummary`: segment count (-1 for no
/// outline), FNV-1a of the segment kinds, and a weighted sum of coordinates.
fn summary(g: &Glyph) -> (i32, u32, f64) {
    let Some(outline) = &g.outline else {
        return (-1, 0, 0.0);
    };
    let mut hash = 0x811C_9DC5u32;
    let mut sum = 0.0;
    for s in &outline.segments {
        let kind = match *s {
            Segment::MoveTo(p) | Segment::LineTo(p) => {
                sum += p.x.abs() + 2.0 * p.y.abs();
                u8::from(matches!(s, Segment::LineTo(_)))
            }
            Segment::CubeTo { c1, c2, to, .. } => {
                sum += c1.x.abs()
                    + 2.0 * c1.y.abs()
                    + 3.0 * c2.x.abs()
                    + 4.0 * c2.y.abs()
                    + 5.0 * to.x.abs()
                    + 6.0 * to.y.abs();
                2
            }
            Segment::Close => 3,
        };
        hash = (hash ^ u32::from(kind)).wrapping_mul(0x0100_0193);
    }
    (outline.segments.len() as i32, hash, sum)
}

fn error_class(e: &FontError) -> u8 {
    match e {
        FontError::UnsupportedFontType(_) => 1,
        FontError::UnsupportedFontProgram => 2,
        FontError::UnsupportedCMap => 3,
        FontError::NoEmbeddedProgram => 4,
        _ => 5,
    }
}

#[test]
fn pdf_fonts() {
    let Some(dir) = std::env::var_os("OMNIDOC_RECORD_DIR") else {
        eprintln!("pdf_fonts: skipped (OMNIDOC_RECORD_DIR is not set)");
        return;
    };
    let path = std::path::Path::new(&dir).join("pdf-fonts.bin");
    let file = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let mut r = Reader(&file);
    assert_eq!(r.take(6), b"OPFV1\0");
    let strings = port_strings();

    let mut differences: Vec<String> = Vec::new();
    let (mut fonts, mut errors, mut glyphs, mut go_empty_type1) = (0u32, 0u32, 0u64, 0u64);
    let mut max_sum = 0.0f64;
    let mut pending: std::collections::BTreeMap<(String, u32), u32> = Default::default();
    for _ in 0..r.u32() {
        let name = String::from_utf8_lossy(r.bytes()).into_owned();
        let doc = Document::parse(r.bytes().to_vec()).unwrap_or_else(|e| panic!("{name}: {e}"));
        for _ in 0..r.u32() {
            let page = r.u32() as usize;
            let key = String::from_utf8_lossy(r.bytes()).into_owned();
            let label = format!("{name} page {page} /{key}");
            let mut diff = |what: String| {
                if differences.len() < 50 {
                    differences.push(format!("{label}: {what}"));
                }
            };
            fonts += 1;
            let resources = &doc.page(page).unwrap().resources;
            let font_dicts = doc.get_dict(resources.get("Font")).unwrap();
            let dict = doc.get_dict(font_dicts.get(&key)).unwrap();
            let rust = omnidoc_font::new(&doc, &dict, None, None);

            let go_class = r.u8();
            if go_class != 0 {
                errors += 1;
                match &rust {
                    Err(e) if error_class(e) == go_class => {}
                    Err(e) => diff(format!(
                        "error class go {go_class} rust {} ({e})",
                        error_class(e)
                    )),
                    Ok(_) => diff(format!(
                        "go gives error class {go_class}, rust makes the font"
                    )),
                }
                continue;
            }
            for s in &strings {
                let got = rust.as_ref().ok().map(|f| f.decode_string(s));
                let n = r.u32() as usize;
                if let Some(got) = &got {
                    if got.len() != n {
                        diff(format!("glyph count go {n} rust {}", got.len()));
                    }
                }
                for i in 0..n {
                    glyphs += 1;
                    let (code, width, rune, is_space) = (r.u32(), r.f64(), r.u32(), r.u8() != 0);
                    let segs = r.u32() as i32;
                    let (hash, sum) = if segs >= 0 {
                        (r.u32(), r.f64())
                    } else {
                        (0, 0.0)
                    };
                    let Some(g) = got.as_ref().and_then(|g| g.get(i)) else {
                        continue;
                    };
                    let (rs, rh, rsum) = summary(g);
                    // Accepted Go defect (PARITY-CONTRACT.md, 2026-12-01): Type 1 glyphs
                    // that the Go charstring interpreter cannot load have no
                    // outline and no advance in Go.
                    if segs == -1 && rs > 0 && width == 0.0 && g.width > 0.0 {
                        go_empty_type1 += 1;
                        *pending.entry((label.clone(), code)).or_insert(0u32) += 1;
                        continue;
                    }
                    if (g.code, g.rune, g.is_space) != (code, rune, is_space) {
                        diff(format!("glyph {i}: code/rune/space go ({code}, {rune:#x}, {is_space}) rust ({}, {:#x}, {})", g.code, g.rune, g.is_space));
                    }
                    if g.width != width {
                        diff(format!(
                            "glyph {i} code {code}: width go {width} rust {}",
                            g.width
                        ));
                    }
                    if (rs, rh) != (segs, hash) {
                        diff(format!("glyph {i} code {code}: outline structure go {segs} segments, rust {rs}"));
                    } else if (rsum - sum).abs() > 1e-9 * sum.abs().max(1.0) {
                        diff(format!(
                            "glyph {i} code {code}: outline coordinates go sum {sum} rust {rsum}"
                        ));
                    } else {
                        max_sum = max_sum.max((rsum - sum).abs());
                    }
                }
            }
            if let Err(e) = &rust {
                diff(format!("go makes the font, rust gives an error: {e}"));
            }
        }
    }
    eprintln!(
        "pdf_fonts: {fonts} fonts ({errors} with an error in Go), {glyphs} glyphs compared; the largest coordinate-sum difference is {max_sum:.2e}; {go_empty_type1} Type 1 glyphs that Go cannot load (accepted); {} differences",
        differences.len()
    );
    let codes: std::collections::BTreeSet<u32> = pending.keys().map(|k| k.1).collect();
    let fonts_with: std::collections::BTreeSet<&String> = pending.keys().map(|k| &k.0).collect();
    eprintln!(
        "    pending codes {codes:?} in {} fonts, for example {:?}",
        fonts_with.len(),
        fonts_with.iter().next()
    );
    for d in &differences {
        eprintln!("  {d}");
    }
    assert!(
        differences.is_empty(),
        "{} differences from Go",
        differences.len()
    );
}
