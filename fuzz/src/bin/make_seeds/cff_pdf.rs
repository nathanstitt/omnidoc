//! PDFs that embed a small CFF font program made here (no font file of a
//! third party): as a bare CFF of a simple font, as a CID-keyed CFF of a
//! Type 0 font, and in an OpenType file (name-keyed and CID-keyed).
//!
//! The font has four glyphs: `.notdef`, `A` (a triangle), `B` (a box) and
//! `C` (a curve). In the CID-keyed program, the CIDs of A, B and C are
//! [`CIDS`], not their glyph ids 1, 2 and 3: the charset maps a CID to its
//! glyph (ISO 32000-1, 9.7.4.2).

/// Type 2 charstring operators (Adobe TN 5177).
const HLINETO: u8 = 6;
const RLINETO: u8 = 5;
const RRCURVETO: u8 = 8;
const ENDCHAR: u8 = 14;
const RMOVETO: u8 = 21;

/// CFF DICT operators (Adobe TN 5176). A two-byte operator is 12 and the
/// second byte.
const FONT_BBOX: &[u8] = &[5];
const CHARSET: &[u8] = &[15];
const CHAR_STRINGS: &[u8] = &[17];
const PRIVATE: &[u8] = &[18];
const DEFAULT_WIDTH_X: &[u8] = &[20];
const NOMINAL_WIDTH_X: &[u8] = &[21];
const ROS: &[u8] = &[12, 30];
const CID_COUNT: &[u8] = &[12, 34];
const FD_ARRAY: &[u8] = &[12, 36];
const FD_SELECT: &[u8] = &[12, 37];

/// The standard-string ids of the glyph names `A`, `B` and `C`.
const SID_A: u16 = 34;
/// The first id of a string of the String INDEX (391 standard strings).
const FIRST_CUSTOM_SID: i32 = 391;

const GLYPHS: u16 = 4;
/// The CIDs of the glyphs A, B and C (glyph ids 1, 2 and 3) in the
/// CID-keyed program. CID 3 is the glyph id of C, so a reader that takes a
/// CID for a glyph id shows the wrong outline, not an empty one.
const CIDS: [u16; 3] = [3, 1, 2];
/// The CIDs of A, B and C in a name-keyed program: the glyph ids.
const GLYPH_IDS: [u16; 3] = [1, 2, 3];
/// The advance widths of the glyphs, in the 1000-unit charstring space.
const WIDTHS: [i32; 4] = [500, 600, 600, 800];

/// A charstring operand, in the shortest Type 2 form.
fn cs_number(out: &mut Vec<u8>, v: i32) {
    match v {
        -107..=107 => out.push((v + 139) as u8),
        108..=1131 => {
            let v = v - 108;
            out.extend([(v / 256 + 247) as u8, (v % 256) as u8]);
        }
        -1131..=-108 => {
            let v = -v - 108;
            out.extend([(v / 256 + 251) as u8, (v % 256) as u8]);
        }
        _ => {
            out.push(28);
            out.extend((v as i16).to_be_bytes());
        }
    }
}

/// A charstring of operands and operators.
fn charstring(ops: &[(&[i32], u8)]) -> Vec<u8> {
    let mut out = Vec::new();
    for (args, op) in ops {
        for &v in *args {
            cs_number(&mut out, v);
        }
        out.push(*op);
    }
    out
}

/// The charstrings. The first operand of each is the advance width
/// (nominalWidthX is 0).
fn charstrings() -> Vec<Vec<u8>> {
    vec![
        charstring(&[(&[WIDTHS[0]], ENDCHAR)]),
        // A: (50,0) (550,0) (300,700).
        charstring(&[
            (&[WIDTHS[1], 50, 0], RMOVETO),
            (&[500, 0, -250, 700], RLINETO),
            (&[], ENDCHAR),
        ]),
        // B: from (100,0), lines that alternate horizontal and vertical.
        charstring(&[
            (&[WIDTHS[2], 100, 0], RMOVETO),
            (&[400, 600, -400], HLINETO),
            (&[], ENDCHAR),
        ]),
        // C: from (300,0), a curve to (700,350) and a line back.
        charstring(&[
            (&[WIDTHS[3], 300, 0], RMOVETO),
            (&[150, 0, 250, 150, 0, 200], RRCURVETO),
            (&[-400, -350], RLINETO),
            (&[], ENDCHAR),
        ]),
    ]
}

/// A DICT operand in the shortest form.
fn dict_int(out: &mut Vec<u8>, v: i32) {
    match v {
        // The same forms as in a charstring, 28 included.
        -32768..=32767 => cs_number(out, v),
        _ => dict_int32(out, v),
    }
}

/// A DICT operand in the 5-byte form: an offset in this form does not
/// change the size of the DICT that holds it.
fn dict_int32(out: &mut Vec<u8>, v: i32) {
    out.push(29);
    out.extend(v.to_be_bytes());
}

/// An INDEX of `items`.
fn index(items: &[Vec<u8>]) -> Vec<u8> {
    let mut out = (items.len() as u16).to_be_bytes().to_vec();
    if items.is_empty() {
        return out;
    }
    let end = items.iter().map(Vec::len).sum::<usize>() + 1;
    let size = match end {
        0..=0xFF => 1,
        0x100..=0xFFFF => 2,
        0x1_0000..=0xFF_FFFF => 3,
        _ => 4,
    };
    out.push(size as u8);
    let mut offset = 1usize;
    let push = |out: &mut Vec<u8>, offset: usize| {
        out.extend(&(offset as u32).to_be_bytes()[4 - size..]);
    };
    push(&mut out, offset);
    for item in items {
        offset += item.len();
        push(&mut out, offset);
    }
    for item in items {
        out.extend(item);
    }
    out
}

/// The offsets of the parts after the Global Subr INDEX.
#[derive(Default, Clone, Copy)]
struct Offsets {
    charset: i32,
    fd_select: i32,
    char_strings: i32,
    fd_array: i32,
    private: i32,
    private_size: i32,
}

fn private_dict() -> Vec<u8> {
    let mut out = Vec::new();
    dict_int(&mut out, 0);
    out.extend(DEFAULT_WIDTH_X);
    dict_int(&mut out, 0);
    out.extend(NOMINAL_WIDTH_X);
    out
}

fn private_entry(out: &mut Vec<u8>, at: Offsets) {
    dict_int32(out, at.private_size);
    dict_int32(out, at.private);
    out.extend(PRIVATE);
}

fn top_dict(cid_keyed: bool, at: Offsets) -> Vec<u8> {
    let mut out = Vec::new();
    if cid_keyed {
        // ROS first: it marks a CID-keyed font.
        for v in [FIRST_CUSTOM_SID, FIRST_CUSTOM_SID + 1, 0] {
            dict_int(&mut out, v);
        }
        out.extend(ROS);
        dict_int(&mut out, i32::from(GLYPHS));
        out.extend(CID_COUNT);
    }
    for v in [0, 0, 800, 700] {
        dict_int(&mut out, v);
    }
    out.extend(FONT_BBOX);
    dict_int32(&mut out, at.charset);
    out.extend(CHARSET);
    dict_int32(&mut out, at.char_strings);
    out.extend(CHAR_STRINGS);
    if cid_keyed {
        dict_int32(&mut out, at.fd_array);
        out.extend(FD_ARRAY);
        dict_int32(&mut out, at.fd_select);
        out.extend(FD_SELECT);
    } else {
        private_entry(&mut out, at);
    }
    out
}

/// A CFF program of the four glyphs: name-keyed, or CID-keyed with one
/// Font DICT.
fn cff(cid_keyed: bool) -> Vec<u8> {
    let header = [1, 0, 4, 4];
    let names = index(&[b"Seed".to_vec()]);
    let strings = if cid_keyed {
        index(&[b"Adobe".to_vec(), b"Identity".to_vec()])
    } else {
        index(&[])
    };
    let global_subrs = index(&[]);
    let charset = if cid_keyed {
        // Format 0: the CID of each glyph after .notdef.
        let mut c = vec![0];
        for cid in CIDS {
            c.extend(cid.to_be_bytes());
        }
        c
    } else {
        // Format 0: a name id for each glyph after .notdef.
        let mut c = vec![0];
        for sid in SID_A..SID_A + GLYPHS - 1 {
            c.extend(sid.to_be_bytes());
        }
        c
    };
    // Format 3: one range, each glyph in Font DICT 0.
    let mut fd_select = vec![3];
    for v in [1, 0] {
        fd_select.extend(u16::to_be_bytes(v));
    }
    fd_select.push(0);
    fd_select.extend(GLYPHS.to_be_bytes());
    let char_strings = index(&charstrings());
    let private = private_dict();
    let font_dict = |at: Offsets| {
        let mut d = Vec::new();
        private_entry(&mut d, at);
        index(&[d])
    };

    let top_len = index(&[top_dict(cid_keyed, Offsets::default())]).len();
    let start = header.len() + names.len() + top_len + strings.len() + global_subrs.len();
    let mut at = Offsets {
        private_size: private.len() as i32,
        ..Offsets::default()
    };
    let mut offset = start;
    at.charset = offset as i32;
    offset += charset.len();
    if cid_keyed {
        at.fd_select = offset as i32;
        offset += fd_select.len();
    }
    at.char_strings = offset as i32;
    offset += char_strings.len();
    if cid_keyed {
        at.fd_array = offset as i32;
        offset += font_dict(at).len();
    }
    at.private = offset as i32;

    let mut out = header.to_vec();
    out.extend(names);
    out.extend(index(&[top_dict(cid_keyed, at)]));
    out.extend(strings);
    out.extend(global_subrs);
    out.extend(charset);
    if cid_keyed {
        out.extend(fd_select);
    }
    out.extend(char_strings);
    if cid_keyed {
        out.extend(font_dict(at));
    }
    out.extend(private);
    out
}

/// An OpenType file with the CFF program: head, hhea, maxp, hmtx and a
/// cmap of A, B and C. It has no name, OS/2 or post table.
fn otf(cid_keyed: bool) -> Vec<u8> {
    let mut head = Vec::new();
    head.extend(0x0001_0000u32.to_be_bytes()); // version
    head.extend(0x0001_0000u32.to_be_bytes()); // fontRevision
    head.extend(0u32.to_be_bytes()); // checksumAdjustment
    head.extend(0x5F0F_3CF5u32.to_be_bytes()); // magicNumber
    head.extend(0u16.to_be_bytes()); // flags
    head.extend(1000u16.to_be_bytes()); // unitsPerEm
    head.extend([0; 16]); // created, modified
    for v in [0i16, 0, 800, 700] {
        head.extend(v.to_be_bytes()); // xMin, yMin, xMax, yMax
    }
    head.extend([0, 0]); // macStyle
    head.extend(8u16.to_be_bytes()); // lowestRecPPEM
    head.extend(2i16.to_be_bytes()); // fontDirectionHint
    head.extend([0; 4]); // indexToLocFormat, glyphDataFormat

    let mut hhea = Vec::new();
    hhea.extend(0x0001_0000u32.to_be_bytes());
    for v in [700i16, 0, 0] {
        hhea.extend(v.to_be_bytes()); // ascender, descender, lineGap
    }
    hhea.extend(800u16.to_be_bytes()); // advanceWidthMax
    for v in [0i16, 0, 800, 1, 0, 0, 0, 0, 0, 0, 0] {
        // minLSB, minRSB, xMaxExtent, caret rise, run, offset, 4 reserved,
        // metricDataFormat
        hhea.extend(v.to_be_bytes());
    }
    hhea.extend(GLYPHS.to_be_bytes()); // numberOfHMetrics

    let mut maxp = 0x0000_5000u32.to_be_bytes().to_vec();
    maxp.extend(GLYPHS.to_be_bytes());

    let mut hmtx = Vec::new();
    for w in WIDTHS {
        hmtx.extend((w as u16).to_be_bytes());
        hmtx.extend(0i16.to_be_bytes());
    }

    // A format 4 subtable: one segment A..C to glyphs 1..3, and the end.
    let mut sub = Vec::new();
    for v in [4u16, 32, 0, 4, 4, 1, 0, 0x43, 0xFFFF, 0, 0x41, 0xFFFF] {
        // format, length, language, segCountX2, searchRange,
        // entrySelector, rangeShift, endCode[2], pad, startCode[2]
        sub.extend(v.to_be_bytes());
    }
    for v in [-64i16, 1, 0, 0] {
        sub.extend(v.to_be_bytes()); // idDelta[2], idRangeOffset[2]
    }
    let mut cmap = Vec::new();
    for v in [0u16, 1, 3, 1] {
        cmap.extend(v.to_be_bytes()); // version, numTables, platform, encoding
    }
    cmap.extend(12u32.to_be_bytes());
    cmap.extend(sub);

    sfnt(&[
        (*b"CFF ", cff(cid_keyed)),
        (*b"cmap", cmap),
        (*b"head", head),
        (*b"hhea", hhea),
        (*b"hmtx", hmtx),
        (*b"maxp", maxp),
    ])
}

/// An SFNT of `OTTO` flavor with `tables`, in tag order. The checksums are 0.
fn sfnt(tables: &[([u8; 4], Vec<u8>)]) -> Vec<u8> {
    let n = tables.len() as u16;
    let power = 1u16 << (15 - n.leading_zeros());
    let mut out = b"OTTO".to_vec();
    for v in [
        n,
        power * 16,
        power.trailing_zeros() as u16,
        (n - power) * 16,
    ] {
        out.extend(v.to_be_bytes());
    }
    let mut offset = 12 + 16 * tables.len();
    for (tag, data) in tables {
        out.extend(tag);
        out.extend(0u32.to_be_bytes());
        out.extend((offset as u32).to_be_bytes());
        out.extend((data.len() as u32).to_be_bytes());
        offset += data.len().next_multiple_of(4);
    }
    for (_, data) in tables {
        out.extend(data);
        out.resize(out.len().next_multiple_of(4), 0);
    }
    out
}

/// A PDF file of `objects` (object 1 is the catalog). A stream object is
/// its dictionary and its data.
fn pdf(objects: &[(String, Option<Vec<u8>>)]) -> Vec<u8> {
    let mut out = b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n".to_vec();
    let mut offsets = Vec::new();
    for (i, (dict, stream)) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend(format!("{} 0 obj\n", i + 1).bytes());
        match stream {
            Some(data) => {
                out.extend(format!("<< {dict} /Length {} >>\nstream\n", data.len()).bytes());
                out.extend(data);
                out.extend(b"\nendstream");
            }
            None => out.extend(dict.bytes()),
        }
        out.extend(b"\nendobj\n");
    }
    let xref = out.len();
    out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).bytes());
    for offset in offsets {
        out.extend(format!("{offset:010} 00000 n \n").bytes());
    }
    out.extend(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objects.len() + 1
        )
        .bytes(),
    );
    out
}

/// A page that shows `text` (a PDF string) in the font object 5; object
/// 6 is the font descriptor, object 7 the font file, and `more` the
/// objects from 8.
fn page_pdf(text: &str, font: String, file: (&str, Vec<u8>), more: &[String]) -> Vec<u8> {
    let content = format!("BT /F1 48 Tf 20 40 Td {text} Tj ET");
    let mut objects = vec![
        ("<< /Type /Catalog /Pages 2 0 R >>".to_string(), None),
        (
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
            None,
        ),
        (
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 120] \
             /Resources << /Font << /F1 5 0 R >> >> /Contents 4 0 R >>"
                .to_string(),
            None,
        ),
        (String::new(), Some(content.into_bytes())),
        (font, None),
        (
            "<< /Type /FontDescriptor /FontName /Seed /Flags 32 \
             /FontBBox [0 0 800 700] /ItalicAngle 0 /Ascent 700 /Descent 0 \
             /CapHeight 700 /StemV 80 /FontFile3 7 0 R >>"
                .to_string(),
            None,
        ),
        (format!("/Subtype /{}", file.0), Some(file.1)),
    ];
    objects.extend(more.iter().map(|o| (o.clone(), None)));
    pdf(&objects)
}

/// The Identity-H codes of A, B and C: their CIDs, two bytes each.
fn cid_codes(cids: [u16; 3]) -> Vec<u8> {
    cids.iter().flat_map(|c| c.to_be_bytes()).collect()
}

/// A Type 0 font of Identity-H codes, with the CIDFontType0 object 8 over
/// the font file `file`, whose glyphs A, B and C have the CIDs `cids`. The
/// page shows A, B and C.
fn type0_pdf(file: (&str, Vec<u8>), cids: [u16; 3]) -> Vec<u8> {
    let widths: String = cids
        .iter()
        .zip(&WIDTHS[1..])
        .map(|(cid, w)| format!("{cid} [{w}] "))
        .collect();
    let cid_font = format!(
        "<< /Type /Font /Subtype /CIDFontType0 /BaseFont /Seed \
         /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> \
         /FontDescriptor 6 0 R /DW {} /W [{widths}] >>",
        WIDTHS[0]
    );
    let text: String = cid_codes(cids).iter().map(|b| format!("{b:02X}")).collect();
    page_pdf(
        &format!("<{text}>"),
        "<< /Type /Font /Subtype /Type0 /BaseFont /Seed /Encoding /Identity-H \
         /DescendantFonts [8 0 R] >>"
            .to_string(),
        file,
        &[cid_font],
    )
}

/// A simple font, `/Type1` with `/FontFile3 /Subtype /Type1C`. The codes
/// are those of the standard encoding of the program.
pub fn type1c() -> Vec<u8> {
    let font = format!(
        "<< /Type /Font /Subtype /Type1 /BaseFont /Seed /FirstChar 65 /LastChar 67 \
         /Widths [{} {} {}] /FontDescriptor 6 0 R >>",
        WIDTHS[1], WIDTHS[2], WIDTHS[3]
    );
    page_pdf("(ABC)", font, ("Type1C", cff(false)), &[])
}

/// A Type 0 font, `/CIDFontType0` with `/FontFile3 /Subtype /CIDFontType0C`.
pub fn cid() -> Vec<u8> {
    type0_pdf(("CIDFontType0C", cff(true)), CIDS)
}

/// A Type 0 font, `/CIDFontType0` with `/FontFile3 /Subtype /OpenType`
/// over the name-keyed program.
pub fn opentype() -> Vec<u8> {
    type0_pdf(("OpenType", otf(false)), GLYPH_IDS)
}

/// A Type 0 font, `/CIDFontType0` with `/FontFile3 /Subtype /OpenType`
/// over the CID-keyed program.
pub fn opentype_cid() -> Vec<u8> {
    type0_pdf(("OpenType", otf(true)), CIDS)
}

#[cfg(test)]
mod tests {
    use super::*;
    use omnidoc_pdf::Document;
    use omnidoc_render::Segment;

    /// The glyphs of the three codes that the page shows, read by the
    /// font code of omnidoc from the font `F1` of the page.
    fn glyphs(pdf: Vec<u8>, codes: &[u8]) -> Vec<omnidoc_content::Glyph> {
        let doc = Document::parse(pdf).unwrap();
        let page = doc.page(0).unwrap();
        let fonts = doc.get_dict(page.resources.get("Font")).unwrap();
        let font = doc.get_dict(fonts.get("F1")).unwrap();
        let source = omnidoc_font::new(&doc, &font, None).unwrap();
        source.decode_string(codes)
    }

    fn bounds(glyph: &omnidoc_content::Glyph) -> [f64; 4] {
        let b = glyph.outline.as_ref().and_then(|o| o.bounds()).unwrap();
        [b.min_x, b.min_y, b.max_x, b.max_y].map(|v| (v * 1000.0).round())
    }

    /// The outlines are the ones of the charstrings, so the font code read
    /// the CFF program (a substitute font has other outlines).
    fn assert_seed_glyphs(glyphs: &[omnidoc_content::Glyph]) {
        assert_eq!(glyphs.len(), 3);
        assert_eq!(bounds(&glyphs[0]), [50.0, 0.0, 550.0, 700.0]);
        assert_eq!(bounds(&glyphs[1]), [100.0, 0.0, 500.0, 600.0]);
        let curve = glyphs[2].outline.as_ref().unwrap();
        assert!(curve
            .segments
            .iter()
            .any(|s| matches!(s, Segment::CubeTo { .. })));
        let widths: Vec<f64> = glyphs.iter().map(|g| g.width).collect();
        assert_eq!(widths, [0.6, 0.6, 0.8]);
    }

    #[test]
    fn a_simple_font_reads_the_bare_cff() {
        let pdf = type1c();
        assert!(contains(&pdf, b"/FontFile3") && contains(&pdf, b"/Type1C"));
        assert_seed_glyphs(&glyphs(pdf, b"ABC"));
    }

    // The charset of a CID-keyed CFF maps a CID to its glyph; a CID is not
    // a glyph id (ISO 32000-1, 9.7.4.2).
    #[test]
    fn a_type0_font_reads_the_cid_keyed_cff() {
        let pdf = cid();
        assert!(contains(&pdf, b"/CIDFontType0C"));
        assert_seed_glyphs(&glyphs(pdf, &cid_codes(CIDS)));
    }

    #[test]
    fn a_type0_font_reads_the_cff_of_an_opentype_file() {
        let pdf = opentype();
        assert!(contains(&pdf, b"/OpenType"));
        assert_seed_glyphs(&glyphs(pdf, &cid_codes(GLYPH_IDS)));
    }

    // The rule is the same for a CID-keyed CFF table in an OpenType file.
    #[test]
    fn a_type0_font_reads_the_cid_keyed_cff_of_an_opentype_file() {
        let pdf = opentype_cid();
        assert!(contains(&pdf, b"/OpenType"));
        assert_seed_glyphs(&glyphs(pdf, &cid_codes(CIDS)));
    }

    fn contains(data: &[u8], s: &[u8]) -> bool {
        data.windows(s.len()).any(|w| w == s)
    }
}
