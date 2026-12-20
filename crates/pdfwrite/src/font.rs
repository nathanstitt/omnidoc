//! Font embedding: the glyphs that each face draws, and the font objects
//! that hold them.
//!
//! A TrueType face is a Type0 font (Identity-H, the code is the glyph id)
//! with a subset `/FontFile2`. An OpenType face with CFF outlines is a Type0
//! font with the whole program in `/FontFile3 /OpenType`. A Type 1 face is
//! a simple font: one-byte codes in first-use order, at most 256 glyphs,
//! with a `/Differences` encoding. Each font has a ToUnicode CMap so that
//! the text can be found and copied.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::Arc;

use omnidoc_font::{
    build_sfnt, is_standard_latin, parse_sfnt_tables, Face, FaceInfo, ProgramKind, SfntTables,
};

use crate::object::{dict, Dict, Obj, Ref, Writer};

/// How a face is embedded.
enum Model {
    /// A TrueType (glyf) SFNT: a CIDFontType2 with `/FontFile2`.
    TrueType(Vec<u8>),
    /// An SFNT with CFF outlines: a CIDFontType0 with `/FontFile3
    /// /OpenType`.
    OpenType(Vec<u8>),
    /// A Type 1 program as a PDF holds it, and its three lengths.
    Type1 { prog: Vec<u8>, lengths: [usize; 3] },
}

/// The glyphs drawn from one face and the code of each.
struct FaceUse {
    face: Arc<Face>,
    model: Model,
    /// The resource name (`F0`, `F1`, ...), in first-use order.
    name: String,
    code: HashMap<u16, u16>,
    runes: HashMap<u16, Vec<char>>,
    /// The glyphs in first-use order.
    order: Vec<u16>,
    /// The next Type 1 code.
    next: usize,
}

/// The code of a glyph in a content stream.
pub(crate) struct GlyphCode<'a> {
    pub(crate) font: &'a str,
    pub(crate) code: u16,
    /// A Type 1 code is one byte; an Identity-H code is two.
    pub(crate) one_byte: bool,
    /// The advance that the font dictionary gives the glyph (`/W` or
    /// `/Widths`), in 1000 units of the em. A reader moves the pen by this
    /// value, not by the advance in the font program.
    pub(crate) width: i64,
    /// The characters that the ToUnicode CMap gives the code (none: U+FFFD).
    pub(crate) runes: &'a [char],
}

/// The faces that the pages draw, and the code of each glyph. The codes
/// are given in one pass over the pages before they are painted
/// ([`FontEmbedder::use_glyph`]); painting only reads them
/// ([`FontEmbedder::code`]), so the pages can paint at the same time.
#[derive(Default)]
pub(crate) struct FontEmbedder {
    uses: Vec<FaceUse>,
    /// The index in `uses` of each face, by address; `None` for a face that
    /// cannot be embedded.
    by_face: HashMap<usize, Option<usize>>,
}

fn face_key(face: &Face) -> usize {
    face as *const Face as usize
}

impl FontEmbedder {
    /// Records that `gid` of `face` is drawn for `runes`, and gives it a
    /// code. A glyph that cannot be text (a face that cannot be
    /// embedded, or a Type 1 face with 256 codes) gets none; the device
    /// paints its outline.
    pub(crate) fn use_glyph(&mut self, face: &Arc<Face>, gid: u16, runes: &[char]) {
        let key = face_key(face);
        let idx = match self.by_face.get(&key) {
            Some(&idx) => idx,
            None => {
                // A face that cannot be embedded keeps its number, so that
                // the names of the other fonts do not change from earlier
                // versions.
                let name = format!("F{}", self.by_face.len());
                let idx = model(face).map(|model| {
                    self.uses.push(FaceUse {
                        face: face.clone(),
                        model,
                        name,
                        code: HashMap::new(),
                        runes: HashMap::new(),
                        order: Vec::new(),
                        next: 0,
                    });
                    self.uses.len() - 1
                });
                self.by_face.insert(key, idx);
                idx
            }
        };
        let Some(fu) = idx.map(|i| &mut self.uses[i]) else {
            return;
        };
        if fu.code.contains_key(&gid) {
            // A glyph that a cluster drew with no characters (a mark, or
            // the second glyph of a letter) maps to the characters of a
            // later use that has some.
            if let Some(r) = fu.runes.get_mut(&gid).filter(|r| r.is_empty()) {
                r.extend_from_slice(runes);
            }
            return;
        }
        let code = match fu.model {
            Model::Type1 { .. } => {
                if fu.next >= 256 {
                    return;
                }
                fu.next += 1;
                (fu.next - 1) as u16
            }
            Model::TrueType(_) | Model::OpenType(_) => gid,
        };
        fu.code.insert(gid, code);
        fu.order.push(gid);
        fu.runes.insert(gid, runes.to_vec());
    }

    /// The code of a glyph that [`FontEmbedder::use_glyph`] recorded;
    /// `None` if it has none.
    pub(crate) fn code(&self, face: &Face, gid: u16) -> Option<GlyphCode<'_>> {
        let fu = &self.uses[(*self.by_face.get(&face_key(face))?)?];
        Some(GlyphCode {
            font: &fu.name,
            code: *fu.code.get(&gid)?,
            one_byte: matches!(fu.model, Model::Type1 { .. }),
            width: width(&fu.face, gid),
            runes: fu.runes.get(&gid).map_or(&[], Vec::as_slice),
        })
    }

    /// Writes each face that has glyphs, in first-use order, and gives the
    /// `/Font` resource dictionary.
    pub(crate) fn emit_all(&self, w: &mut Writer) -> Dict {
        let mut fonts = Dict::new();
        for (i, fu) in self.uses.iter().enumerate() {
            if fu.order.is_empty() {
                continue;
            }
            let r = match &fu.model {
                Model::TrueType(sfnt) => emit_type0(w, fu, i, sfnt, false),
                Model::OpenType(sfnt) => emit_type0(w, fu, i, sfnt, true),
                Model::Type1 { prog, lengths } => emit_type1(w, fu, i, prog, *lengths),
            };
            fonts.insert(fu.name.clone(), Obj::Ref(r));
        }
        fonts
    }
}

/// Tables of colour glyphs and bitmap strikes. A PDF reader draws only the
/// outlines of an embedded font (ISO 32000-1 9.9), and the writer draws a
/// colour glyph as an image or as layers of outlines. In an emoji font
/// these tables are almost the whole file (191 MB of the 192 MB of Apple
/// Color Emoji), so they are not embedded.
const COLOUR_TABLES: [&[u8; 4]; 11] = [
    b"sbix", b"CBDT", b"CBLC", b"COLR", b"CPAL", b"SVG ", b"EBDT", b"EBLC", b"EBSC", b"bdat",
    b"bloc",
];

/// How `face` is embedded; `None` if it cannot be (a Type 1 program that
/// cannot be decoded, data that is not an SFNT, or an SFNT with no glyf or
/// CFF outlines). Such a face paints outlines (rule pdf-font-model).
fn model(face: &Face) -> Option<Model> {
    let (data, kind) = face.program_bytes();
    match kind {
        ProgramKind::Type1 => {
            let (prog, lengths) = pfb_to_type1(data).ok()?;
            Some(Model::Type1 { prog, lengths })
        }
        ProgramKind::TrueType | ProgramKind::Cff => {
            let (mut tables, flavor, collection) = first_face(data)?;
            let model = if tables.contains_key(b"glyf") {
                Model::TrueType
            } else if tables.contains_key(b"CFF ") || tables.contains_key(b"CFF2") {
                Model::OpenType
            } else {
                return bitmap_only(tables, flavor);
            };
            // The face is built one time, from the tables of the data, with
            // no colour table. A single font with no colour table is kept
            // as it is, so that its output does not change.
            if !drop_colour_tables(&mut tables) && !collection {
                return Some(model(data.to_vec()));
            }
            Some(model(build_sfnt(flavor, &tables)))
        }
    }
}

/// A TrueType font for a face that has colour bitmaps (CBDT, sbix) and no
/// outlines, such as Noto Color Emoji: each glyph is empty. The writer
/// draws the bitmap as an image and writes the glyph as text that is not
/// seen, so that the emoji extracts; the font gives the text its codes and
/// its ToUnicode map. `None` for a face with no colour bitmaps, or with no
/// metrics.
fn bitmap_only(source: SfntTables<'_>, flavor: u32) -> Option<Model> {
    if !(source.contains_key(b"CBDT") || source.contains_key(b"sbix")) {
        return None;
    }
    for tag in [b"hhea", b"hmtx", b"cmap"] {
        source.get(tag)?;
    }
    let num_glyphs = u16::from_be_bytes(*source.get(b"maxp")?.get(4..)?.first_chunk()?);
    // The short loca format: each glyph starts and ends at 0.
    let mut head = source.get(b"head")?.get(..54)?.to_vec();
    head[50..52].fill(0);
    let loca = vec![0u8; 2 * (usize::from(num_glyphs) + 1)];
    // TrueType needs maxp version 1.0; a bitmap font often has 0.5, which
    // is the glyph count alone. The other fields are 0 for empty glyphs.
    let mut maxp = vec![0u8; 32];
    maxp[..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    maxp[4..6].copy_from_slice(&num_glyphs.to_be_bytes());
    // The map borrows the new tables, so it is made after them.
    let mut tables: SfntTables<'_> = source;
    drop_colour_tables(&mut tables);
    tables.insert(*b"head", &head);
    tables.insert(*b"maxp", &maxp);
    tables.insert(*b"loca", &loca);
    tables.insert(*b"glyf", &[]);
    Some(Model::TrueType(build_sfnt(flavor, &tables)))
}

/// Removes the colour and bitmap tables, and `bhed` beside a `head` (with
/// no `head`, `bhed` is the header of the font); true if it removed one.
fn drop_colour_tables(tables: &mut SfntTables<'_>) -> bool {
    let before = tables.len();
    let has_head = tables.contains_key(b"head");
    tables.retain(|tag, _| !COLOUR_TABLES.contains(&tag) && !(has_head && tag == b"bhed"));
    tables.len() != before
}

const SIG_TTCF: &[u8; 4] = b"ttcf";

/// The tables of a face, borrowed from the data, its flavor, and whether
/// the data is a collection: the data itself, or the first face of a
/// collection. `None` if it is not an SFNT.
fn first_face(data: &[u8]) -> Option<(SfntTables<'_>, u32, bool)> {
    if data.get(..4)? != SIG_TTCF {
        let (tables, flavor) = parse_sfnt_tables(data)?;
        return Some((tables, flavor, false));
    }
    let be16 = |at: usize| {
        Some(usize::from(u16::from_be_bytes(
            *data.get(at..)?.first_chunk()?,
        )))
    };
    let be32 = |at: usize| Some(u32::from_be_bytes(*data.get(at..)?.first_chunk()?) as usize);
    if be32(8)? == 0 {
        return None;
    }
    let dir = be32(12)?;
    let flavor = be32(dir)? as u32;
    let mut tables = SfntTables::new();
    for i in 0..be16(dir.checked_add(4)?)? {
        let rec = dir.checked_add(12 + 16 * i)?;
        let tag = *data.get(rec..)?.first_chunk::<4>()?;
        let (off, len) = (be32(rec + 8)?, be32(rec + 12)?);
        tables.insert(tag, data.get(off..off.checked_add(len)?)?);
    }
    Some((tables, flavor, true))
}

/// The font descriptor: the name, the flags and the italic angle of the
/// face (ISO 32000-1 9.8). The other metrics are fixed values that are
/// always valid; a reader takes the real ones from the program.
fn descriptor(w: &mut Writer, fu: &FaceUse, base_font: &str, file_key: &str, file: Ref) -> Ref {
    let info = fu.face.info();
    let mut d = dict([
        ("Type", Obj::name("FontDescriptor")),
        ("FontName", Obj::name(base_font)),
        ("Flags", Obj::Int(flags(&info, fu))),
        (
            "FontBBox",
            Obj::Array(vec![
                Obj::Int(-1000),
                Obj::Int(-1000),
                Obj::Int(2000),
                Obj::Int(2000),
            ]),
        ),
        ("ItalicAngle", Obj::Real(info.italic_angle)),
        ("Ascent", Obj::Int(800)),
        ("Descent", Obj::Int(-200)),
        ("CapHeight", Obj::Int(700)),
        ("StemV", Obj::Int(80)),
    ]);
    d.insert(file_key.into(), Obj::Ref(file));
    w.put1(Obj::Dict(d))
}

/// The descriptor flags (ISO 32000-1 Table 123): FixedPitch, Serif,
/// Italic and ForceBold from the face. Symbolic or Nonsymbolic, exactly one:
/// the font is symbolic if it draws a character outside the standard Latin
/// character set (9.8.2).
fn flags(info: &FaceInfo, fu: &FaceUse) -> i64 {
    const FIXED_PITCH: i64 = 1;
    const SERIF: i64 = 1 << 1;
    const SYMBOLIC: i64 = 1 << 2;
    const NONSYMBOLIC: i64 = 1 << 5;
    const ITALIC: i64 = 1 << 6;
    const FORCE_BOLD: i64 = 1 << 18;
    let latin = fu.runes.values().flatten().all(|&r| is_standard_latin(r));
    [
        (info.fixed_pitch, FIXED_PITCH),
        (info.serif, SERIF),
        (!latin, SYMBOLIC),
        (latin, NONSYMBOLIC),
        (info.italic, ITALIC),
        (info.bold, FORCE_BOLD),
    ]
    .into_iter()
    .filter(|&(on, _)| on)
    .map(|(_, bit)| bit)
    .sum()
}

/// The base font name: the PostScript name of the face, or its family
/// name, or `Font<n>`, with only the characters that a PostScript name may
/// have. A subset gets a tag of six capital letters and `+` (ISO 32000-1
/// 9.6.4), different for each font of the file: the index `n` in base 26.
fn base_font(fu: &FaceUse, n: usize, subset: bool) -> String {
    let clean = |s: String| -> Option<String> {
        let s: String = s
            .chars()
            .filter(|c| c.is_ascii_graphic() && !"()<>[]{}/%#".contains(*c))
            .take(120)
            .collect();
        (!s.is_empty()).then_some(s)
    };
    let info = fu.face.info();
    let name = info
        .postscript_name
        .and_then(clean)
        .or_else(|| fu.face.family_name().and_then(clean))
        .unwrap_or_else(|| format!("Font{n}"));
    if !subset {
        return name;
    }
    let mut tag = [b'A'; 6];
    let mut rest = n;
    for slot in tag.iter_mut().rev() {
        *slot = b'A' + (rest % 26) as u8;
        rest /= 26;
    }
    format!("{}+{name}", String::from_utf8_lossy(&tag))
}

/// An advance in 1000 units of the em: plus 0.5, then truncated toward 0.
fn width(face: &Face, gid: u16) -> i64 {
    (face.glyph_advance(u32::from(gid)) * 1000.0 + 0.5) as i64
}

/// Writes a Type0 font with Identity-H codes (the glyph ids). `n` is the
/// index of the font, for its subset tag.
fn emit_type0(w: &mut Writer, fu: &FaceUse, n: usize, sfnt: &[u8], cff: bool) -> Ref {
    let mut gids = fu.order.clone();
    gids.sort_unstable();
    let (file_key, descendant, subset) = if cff {
        let file = w.add_stream(dict([("Subtype", Obj::name("OpenType"))]), sfnt);
        ("FontFile3", (file, "CIDFontType0"), false)
    } else {
        // A program that cannot be subset is embedded whole.
        let prog = subset_true_type(sfnt, &gids);
        let subset = prog.is_some();
        let prog = prog.as_deref().unwrap_or(sfnt);
        let file = w.add_stream(dict([("Length1", Obj::Int(prog.len() as i64))]), prog);
        ("FontFile2", (file, "CIDFontType2"), subset)
    };
    let (file, subtype) = descendant;
    let name = base_font(fu, n, subset);
    let desc = descriptor(w, fu, &name, file_key, file);
    let mut cid = dict([
        ("Type", Obj::name("Font")),
        ("Subtype", Obj::name(subtype)),
        ("BaseFont", Obj::name(&name)),
        (
            "CIDSystemInfo",
            Obj::Dict(dict([
                ("Registry", Obj::Str(b"Adobe".to_vec())),
                ("Ordering", Obj::Str(b"Identity".to_vec())),
                ("Supplement", Obj::Int(0)),
            ])),
        ),
        ("FontDescriptor", Obj::Ref(desc)),
        (
            "W",
            Obj::Array(
                gids.iter()
                    .flat_map(|&g| {
                        [
                            Obj::Int(i64::from(g)),
                            Obj::Array(vec![Obj::Int(width(&fu.face, g))]),
                        ]
                    })
                    .collect(),
            ),
        ),
    ]);
    if !cff {
        cid.insert("CIDToGIDMap".into(), Obj::name("Identity"));
    }
    let cid = w.put1(Obj::Dict(cid));
    let to_uni = w.add_stream(Dict::new(), to_unicode_cmap(fu, true).as_bytes());
    // ISO 32000-1 Table 121: the name of a CIDFontType0 descendant, a
    // hyphen and the CMap name; the name of a CIDFontType2 descendant.
    let type0_name = if cff {
        format!("{name}-Identity-H")
    } else {
        name
    };
    w.put1(Obj::Dict(dict([
        ("Type", Obj::name("Font")),
        ("Subtype", Obj::name("Type0")),
        ("BaseFont", Obj::name(&type0_name)),
        ("Encoding", Obj::name("Identity-H")),
        ("DescendantFonts", Obj::Array(vec![Obj::Ref(cid)])),
        ("ToUnicode", Obj::Ref(to_uni)),
    ])))
}

/// Writes a simple Type 1 font, the codes in a `/Differences`
/// encoding. The whole program is embedded, so the name has no subset tag.
fn emit_type1(w: &mut Writer, fu: &FaceUse, n: usize, prog: &[u8], lengths: [usize; 3]) -> Ref {
    let file = w.add_stream(
        dict([
            ("Length1", Obj::Int(lengths[0] as i64)),
            ("Length2", Obj::Int(lengths[1] as i64)),
            ("Length3", Obj::Int(lengths[2] as i64)),
        ]),
        prog,
    );
    let mut by_code: Vec<(u16, u16)> = fu.order.iter().map(|&g| (fu.code[&g], g)).collect();
    by_code.sort_unstable();
    let gid_of: HashMap<u16, u16> = by_code.iter().copied().collect();
    let (first, last) = (by_code[0].0, by_code[by_code.len() - 1].0);
    let mut diffs = Vec::new();
    let mut widths = Vec::new();
    let mut prev: i32 = -2;
    for c in first..=last {
        let (name, adv) = match gid_of.get(&c) {
            Some(&g) => {
                let n = fu.face.glyph_name(u32::from(g));
                let n = if n.is_empty() { ".notdef".into() } else { n };
                (n, Obj::Int(width(&fu.face, g)))
            }
            None => (".notdef".into(), Obj::Int(0)),
        };
        if i32::from(c) != prev + 1 {
            diffs.push(Obj::Int(i64::from(c)));
        }
        diffs.push(Obj::Name(name));
        prev = i32::from(c);
        widths.push(adv);
    }
    let name = base_font(fu, n, false);
    let desc = descriptor(w, fu, &name, "FontFile", file);
    let to_uni = w.add_stream(Dict::new(), to_unicode_cmap(fu, false).as_bytes());
    w.put1(Obj::Dict(dict([
        ("Type", Obj::name("Font")),
        ("Subtype", Obj::name("Type1")),
        ("BaseFont", Obj::name(&name)),
        ("FirstChar", Obj::Int(i64::from(first))),
        ("LastChar", Obj::Int(i64::from(last))),
        ("Widths", Obj::Array(widths)),
        ("FontDescriptor", Obj::Ref(desc)),
        (
            "Encoding",
            Obj::Dict(dict([
                ("Type", Obj::name("Encoding")),
                ("Differences", Obj::Array(diffs)),
            ])),
        ),
        ("ToUnicode", Obj::Ref(to_uni)),
    ])))
}

/// The ToUnicode CMap: each code to the UTF-16BE of its characters.
/// `wide` selects two-byte codes.
fn to_unicode_cmap(fu: &FaceUse, wide: bool) -> String {
    let mut b = String::from(
        "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n/CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n",
    );
    b.push_str(if wide {
        "1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n"
    } else {
        "1 begincodespacerange\n<00> <FF>\nendcodespacerange\n"
    });
    let mut codes: Vec<(u16, u16)> = fu.code.iter().map(|(&g, &c)| (c, g)).collect();
    codes.sort_unstable();
    let _ = writeln!(b, "{} beginbfchar", codes.len());
    for (c, g) in codes {
        let hex = utf16_be_hex(&fu.runes[&g]);
        if wide {
            let _ = writeln!(b, "<{c:04X}> <{hex}>");
        } else {
            let _ = writeln!(b, "<{c:02X}> <{hex}>");
        }
    }
    b.push_str("endbfchar\nendcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n");
    b
}

/// The UTF-16BE of the characters in hex. U+FFFD for no characters, so that
/// no entry is empty.
fn utf16_be_hex(runes: &[char]) -> String {
    if runes.is_empty() {
        return "FFFD".into();
    }
    let mut s = String::new();
    for &r in runes {
        let mut buf = [0u16; 2];
        for u in r.encode_utf16(&mut buf) {
            let _ = write!(s, "{u:04X}");
        }
    }
    s
}

/// The Type 1 program that `/FontFile` holds, and its
/// clear-text, binary and trailer lengths. A PFB container is unwrapped;
/// a raw program is split at `eexec` and at the trailing zeros.
fn pfb_to_type1(data: &[u8]) -> Result<(Vec<u8>, [usize; 3]), PfbError> {
    if data.len() >= 2 && data[0] == 0x80 {
        decode_pfb_segments(data)
    } else {
        split_raw_type1(data)
    }
}

/// A Type 1 program that cannot be split into its three parts. The offsets
/// are byte offsets in the data.
#[derive(Debug, thiserror::Error)]
enum PfbError {
    #[error("bad PFB segment marker at {0}")]
    Marker(usize),
    #[error("cut PFB segment header at {0}")]
    Header(usize),
    #[error("PFB segment of {len} bytes at {start} runs past the end of the {total}-byte data")]
    Overrun {
        start: usize,
        len: usize,
        total: usize,
    },
    #[error("unknown PFB segment type {0}")]
    SegmentType(u8),
    #[error("PFB has no header or eexec segment")]
    MissingSegment,
    #[error("Type 1 program has no eexec marker")]
    NoEexec,
}

/// Unwraps the segments of a PFB container. Gives the program and the
/// clear-text, binary and trailer lengths; with no trailer segment, a
/// standard trailer is added.
fn decode_pfb_segments(data: &[u8]) -> Result<(Vec<u8>, [usize; 3]), PfbError> {
    let mut out = Vec::with_capacity(data.len());
    let (mut l1, mut l2, mut l3) = (0, 0, 0);
    // 0: the clear-text header, 1: the binary part, 2: the trailer.
    let mut phase = 0;
    let mut i = 0;
    while i + 2 <= data.len() {
        if data[i] != 0x80 {
            return Err(PfbError::Marker(i));
        }
        let seg_type = data[i + 1];
        if seg_type == 3 {
            break;
        }
        let Some(head) = data.get(i + 2..i + 6) else {
            return Err(PfbError::Header(i));
        };
        let n = u32::from_le_bytes([head[0], head[1], head[2], head[3]]) as usize;
        let start = i + 6;
        let Some(seg) = start.checked_add(n).and_then(|end| data.get(start..end)) else {
            return Err(PfbError::Overrun {
                start,
                len: n,
                total: data.len(),
            });
        };
        match seg_type {
            1 => {
                if phase == 1 {
                    phase = 2;
                }
                if phase == 0 {
                    l1 += n;
                } else {
                    l3 += n;
                }
            }
            2 => {
                phase = 1;
                l2 += n;
            }
            t => return Err(PfbError::SegmentType(t)),
        }
        out.extend_from_slice(seg);
        i = start + n;
    }
    if l1 == 0 || l2 == 0 {
        return Err(PfbError::MissingSegment);
    }
    if l3 == 0 {
        let t = type1_trailer();
        out.extend_from_slice(&t);
        l3 = t.len();
    }
    Ok((out, [l1, l2, l3]))
}

/// Splits a raw Type 1 program after `eexec` and at the trailing zeros.
/// With no trailing zeros, a standard trailer is added.
fn split_raw_type1(data: &[u8]) -> Result<(Vec<u8>, [usize; 3]), PfbError> {
    let Some(idx) = find(data, b"eexec") else {
        return Err(PfbError::NoEexec);
    };
    let mut h = idx + 5;
    while h < data.len() && matches!(data[h], b'\r' | b'\n' | b' ' | b'\t') {
        h += 1;
    }
    let l1 = h;
    let zeros = b"0000000000000000";
    match rfind(data, zeros).filter(|&t| t > l1) {
        Some(t) => {
            let mut start = t;
            while start > l1 && data[start - 1] == b'0' {
                start -= 1;
            }
            Ok((data.to_vec(), [l1, start - l1, data.len() - start]))
        }
        None => {
            let t = type1_trailer();
            let mut out = data.to_vec();
            out.extend_from_slice(&t);
            Ok((out, [l1, data.len() - l1, t.len()]))
        }
    }
}

fn find(h: &[u8], n: &[u8]) -> Option<usize> {
    h.windows(n.len()).position(|w| w == n)
}

fn rfind(h: &[u8], n: &[u8]) -> Option<usize> {
    h.windows(n.len()).rposition(|w| w == n)
}

/// The standard Type 1 trailer: 512 zeros on 8 lines and `cleartomark`.
fn type1_trailer() -> Vec<u8> {
    let mut b = Vec::new();
    for _ in 0..8 {
        b.extend_from_slice(&[b'0'; 64]);
        b.push(b'\n');
    }
    b.extend_from_slice(b"cleartomark\n");
    b
}

/// The SFNT with only the glyph programs of `keep`,
/// their composite components and glyph 0. The glyph ids do not change, so
/// the Identity CIDToGIDMap stays valid; the other glyphs are empty. `None`
/// if the data is not a glyf SFNT that can be read.
fn subset_true_type(data: &[u8], keep: &[u16]) -> Option<Vec<u8>> {
    let (mut tables, flavor) = parse_sfnt_tables(data)?;
    let head = tables.get(b"head")?;
    let glyf = *tables.get(b"glyf")?;
    let loca = tables.get(b"loca")?;
    let long = u16::from_be_bytes(*head.get(50..)?.first_chunk()?) == 1;
    let loca = parse_loca(loca, long)?;
    let num_glyphs = loca.len().checked_sub(1).filter(|&n| n > 0)?;
    let mut retained = vec![false; num_glyphs];
    retained[0] = true;
    let mut stack = Vec::new();
    let add = |g: usize, retained: &mut Vec<bool>, stack: &mut Vec<usize>| {
        if g < num_glyphs && !retained[g] {
            retained[g] = true;
            stack.push(g);
        }
    };
    for &g in keep {
        add(usize::from(g), &mut retained, &mut stack);
    }
    while let Some(g) = stack.pop() {
        for c in composite_components(glyf, &loca, g) {
            add(c, &mut retained, &mut stack);
        }
    }
    let mut new_glyf = Vec::new();
    let mut new_loca = Vec::with_capacity(num_glyphs + 1);
    for (g, &keep) in retained.iter().enumerate() {
        new_loca.push(new_glyf.len() as u32);
        let (start, end) = (loca[g] as usize, loca[g + 1] as usize);
        if keep && end > start && end <= glyf.len() {
            new_glyf.extend_from_slice(&glyf[start..end]);
        }
    }
    new_loca.push(new_glyf.len() as u32);
    let loca_bytes = encode_loca(&new_loca, long);
    tables.insert(*b"glyf", &new_glyf);
    tables.insert(*b"loca", &loca_bytes);
    Some(build_sfnt(flavor, &tables))
}

/// Reads the `num_glyphs + 1` offsets into glyf from a loca table.
fn parse_loca(b: &[u8], long: bool) -> Option<Vec<u32>> {
    if long {
        b.len().is_multiple_of(4).then(|| {
            b.chunks_exact(4)
                .map(|c| u32::from_be_bytes([c[0], c[1], c[2], c[3]]))
                .collect()
        })
    } else {
        // The short form holds half the offset.
        b.len().is_multiple_of(2).then(|| {
            b.chunks_exact(2)
                .map(|c| u32::from(u16::from_be_bytes([c[0], c[1]])) * 2)
                .collect()
        })
    }
}

/// Writes a loca table, in the long or the short format.
fn encode_loca(loca: &[u32], long: bool) -> Vec<u8> {
    if long {
        loca.iter().flat_map(|v| v.to_be_bytes()).collect()
    } else {
        loca.iter()
            .flat_map(|v| ((v / 2) as u16).to_be_bytes())
            .collect()
    }
}

/// The glyphs that composite glyph `g` refers
/// to; none for a simple or empty glyph.
fn composite_components(glyf: &[u8], loca: &[u32], g: usize) -> Vec<usize> {
    const ARGS_ARE_WORDS: u16 = 0x0001;
    const WE_HAVE_SCALE: u16 = 0x0008;
    const MORE_COMPONENTS: u16 = 0x0020;
    const XY_SCALE: u16 = 0x0040;
    const TWO_BY_TWO: u16 = 0x0080;
    let (Some(&start), Some(&end)) = (loca.get(g), loca.get(g + 1)) else {
        return Vec::new();
    };
    let (start, end) = (start as usize, end as usize);
    if end <= start || end > glyf.len() || end - start < 10 {
        return Vec::new();
    }
    let gd = &glyf[start..end];
    let be16 = |at: usize| u16::from_be_bytes([gd[at], gd[at + 1]]);
    if be16(0) as i16 >= 0 {
        return Vec::new();
    }
    let mut comps = Vec::new();
    let mut pos = 10;
    while pos + 4 <= gd.len() {
        let flags = be16(pos);
        comps.push(usize::from(be16(pos + 2)));
        pos += 4;
        pos += if flags & ARGS_ARE_WORDS != 0 { 4 } else { 2 };
        if flags & WE_HAVE_SCALE != 0 {
            pos += 2;
        } else if flags & XY_SCALE != 0 {
            pos += 4;
        } else if flags & TWO_BY_TWO != 0 {
            pos += 8;
        }
        if flags & MORE_COMPONENTS == 0 {
            break;
        }
    }
    comps
}

#[cfg(test)]
mod tests {
    use super::*;

    // An emoji font with glyf outlines (Apple Color Emoji) is mostly its
    // colour bitmaps: 191 MB of sbix in a 192 MB file. A PDF reader draws
    // only the outlines of an embedded TrueType font (ISO 32000-1 9.9), and
    // the writer draws a colour glyph as an image, so the colour tables are
    // not embedded and not copied.
    #[test]
    fn colour_tables_are_not_embedded() {
        let go = include_bytes!("../../font/assets/gofont/Go-Regular.ttf");
        let (mut tables, flavor) = parse_sfnt_tables(go).unwrap();
        let big = vec![0u8; 1 << 20];
        for tag in [
            b"sbix", b"CBDT", b"CBLC", b"COLR", b"CPAL", b"SVG ", b"EBDT",
        ] {
            tables.insert(*tag, &big);
        }
        let font = build_sfnt(flavor, &tables);
        let face = Face::load_sfnt(&font).unwrap();
        let Some(Model::TrueType(sfnt)) = model(&face) else {
            panic!("not a TrueType model");
        };
        let kept = parse_sfnt_tables(&sfnt).unwrap().0;
        let colour: Vec<_> = kept
            .keys()
            .filter(|tag| COLOUR_TABLES.contains(tag))
            .map(|tag| String::from_utf8_lossy(tag).into_owned())
            .collect();
        assert_eq!(colour, Vec::<String>::new());
        assert!(sfnt.len() < go.len() + 1024, "{} bytes", sfnt.len());
        let subset = subset_true_type(&sfnt, &[1]).unwrap();
        assert!(subset.len() < go.len(), "{} bytes", subset.len());
    }

    /// The tags of a model's SFNT.
    fn embedded_tags(m: &Model) -> Vec<String> {
        let (Model::TrueType(sfnt) | Model::OpenType(sfnt)) = m else {
            panic!("not an SFNT model");
        };
        parse_sfnt_tables(sfnt)
            .unwrap()
            .0
            .keys()
            .map(|t| String::from_utf8_lossy(t).into_owned())
            .collect()
    }

    // `bloc` is the bitmap location table of Apple bitmap fonts, and
    // `bhed` their header. `bhed` is dropped only beside a `head`: with no
    // `head`, it is the header of the font.
    #[test]
    fn apple_bitmap_tables() {
        let go = include_bytes!("../../font/assets/gofont/Go-Regular.ttf");
        let (mut tables, flavor) = parse_sfnt_tables(go).unwrap();
        let bhed = tables[b"head"].to_vec();
        tables.insert(*b"bloc", &[0; 64]);
        tables.insert(*b"bhed", &bhed);
        let face = Face::load_sfnt(&build_sfnt(flavor, &tables)).unwrap();
        let tags = embedded_tags(&model(&face).unwrap());
        assert!(!tags.iter().any(|t| t == "bloc" || t == "bhed"), "{tags:?}");
        let mut only_bhed: SfntTables = tables.clone();
        only_bhed.remove(b"head");
        drop_colour_tables(&mut only_bhed);
        assert!(only_bhed.contains_key(b"bhed") && !only_bhed.contains_key(b"bloc"));
    }

    // The face of a collection is embedded with no colour tables too.
    #[test]
    fn collection_face_with_colour_tables() {
        let go = include_bytes!("../../font/assets/gofont/Go-Regular.ttf");
        let (mut tables, flavor) = parse_sfnt_tables(go).unwrap();
        let sbix = vec![0u8; 4096];
        tables.insert(*b"sbix", &sbix);
        let single = build_sfnt(flavor, &tables);
        // A collection of the one face: the header, then the face with its
        // table offsets moved by the header length.
        let mut ttc = b"ttcf\x00\x01\x00\x00\x00\x00\x00\x01\x00\x00\x00\x10".to_vec();
        let mut face = single.clone();
        for i in 0..tables.len() {
            let at = 12 + 16 * i + 8;
            let off = u32::from_be_bytes(face[at..at + 4].try_into().unwrap()) + 16;
            face[at..at + 4].copy_from_slice(&off.to_be_bytes());
        }
        ttc.extend_from_slice(&face);
        let from_ttc = model(&Face::load_sfnt(&ttc).unwrap()).unwrap();
        let from_single = model(&Face::load_sfnt(&single).unwrap()).unwrap();
        assert!(!embedded_tags(&from_ttc).contains(&"sbix".to_string()));
        let (Model::TrueType(a), Model::TrueType(b)) = (&from_ttc, &from_single) else {
            panic!("not TrueType");
        };
        assert_eq!(a, b);
    }

    // An OpenType font with CFF outlines and colour tables is embedded as
    // `/FontFile3 /OpenType` with its `CFF ` and no colour table, and the
    // program still parses.
    #[test]
    fn cff_font_with_colour_tables() {
        let otf = include_bytes!("../../../testdata/gen/fonts/SourceSans3-Regular.otf");
        let (mut tables, flavor) = parse_sfnt_tables(otf).unwrap();
        let big = vec![0u8; 1 << 16];
        tables.insert(*b"COLR", &big);
        tables.insert(*b"CPAL", &big);
        tables.insert(*b"sbix", &big);
        let face = Face::load_sfnt(&build_sfnt(flavor, &tables)).unwrap();
        let m = model(&face).unwrap();
        let tags = embedded_tags(&m);
        assert!(tags.contains(&"CFF ".to_string()), "{tags:?}");
        assert!(
            !tags
                .iter()
                .any(|t| COLOUR_TABLES.iter().any(|c| c[..] == *t.as_bytes())),
            "{tags:?}"
        );
        let Model::OpenType(sfnt) = &m else {
            panic!("not OpenType");
        };
        assert!(Face::load_sfnt(sfnt).is_ok());
        assert!(sfnt.len() < otf.len() + 1024);
    }

    #[test]
    fn utf16() {
        assert_eq!(utf16_be_hex(&[]), "FFFD");
        assert_eq!(utf16_be_hex(&['A', '\u{1F600}']), "0041D83DDE00");
    }

    #[test]
    fn pfb_segments() {
        let mut pfb = vec![0x80, 1, 3, 0, 0, 0];
        pfb.extend_from_slice(b"abc");
        pfb.extend_from_slice(&[0x80, 2, 2, 0, 0, 0, 9, 9]);
        pfb.extend_from_slice(&[0x80, 3]);
        let (prog, l) = pfb_to_type1(&pfb).unwrap();
        assert_eq!(l[..2], [3, 2]);
        assert_eq!(l[2], type1_trailer().len());
        assert_eq!(&prog[..5], b"abc\x09\x09");
        assert!(matches!(
            pfb_to_type1(&[0x80, 1, 9, 0, 0, 0]),
            Err(PfbError::Overrun {
                start: 6,
                len: 9,
                total: 6
            })
        ));
        assert!(matches!(
            pfb_to_type1(&[0x80, 7, 0, 0, 0, 0]),
            Err(PfbError::SegmentType(7))
        ));
    }

    #[test]
    fn raw_type1() {
        let mut raw = b"head eexec\r\nBIN".to_vec();
        raw.extend_from_slice(&[b'0'; 32]);
        raw.extend_from_slice(b"cleartomark");
        let (_, l) = pfb_to_type1(&raw).unwrap();
        assert_eq!(l, [12, 3, 43]);
        assert!(matches!(pfb_to_type1(b"no marker"), Err(PfbError::NoEexec)));
    }

    #[test]
    fn loca_round_trip() {
        for long in [false, true] {
            let loca = vec![0, 4, 4, 10];
            assert_eq!(parse_loca(&encode_loca(&loca, long), long).unwrap(), loca);
        }
        assert!(parse_loca(&[0; 3], false).is_none());
    }

    #[test]
    fn composite() {
        // A composite glyph (contours -1) with two components.
        let mut g = vec![0xFF, 0xFF, 0, 0, 0, 0, 0, 0, 0, 0];
        g.extend_from_slice(&[0, 0x21, 0, 5, 0, 0, 0, 0]);
        g.extend_from_slice(&[0, 0x08, 0, 7, 0, 0, 0, 0]);
        let loca = [0, g.len() as u32];
        assert_eq!(composite_components(&g, &loca, 0), vec![5, 7]);
        assert!(composite_components(&g, &loca, 1).is_empty());
    }
}
