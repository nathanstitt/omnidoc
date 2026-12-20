//! A font face for reflow text: a character gives a glyph outline and an
//! advance, both independent of the point size.

use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use omnidoc_render::Path;

use crate::bitmap::{CbdtTable, ColorBitmap, SbixTable};
use crate::bullet::{notdef_box_path, synthetic_bullet, BULLET_ADVANCE_EM, NOTDEF_ADVANCE_EM};
use crate::colr::{ColorLayer, ColrTable, CpalTable};
use crate::encoding::rune_to_glyph_name;
use crate::glyph_names::glyph_to_rune;
use crate::sfnt::{
    first_face_table_ranges, first_face_tables, sfnt_has_table, signature, TableBytes, SIG_OTTO,
    SIG_TRUE, SIG_TRUETYPE, SIG_TTCF, SIG_WOFF, SIG_WOFF2,
};
use crate::standard::{self, Substitute};
use crate::woff::{decode_woff1, decode_woff2, InvalidWoff};
use crate::{Program, ProgramKind};

/// A weight and slant of a font family.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Style {
    pub bold: bool,
    pub italic: bool,
}

/// What a font program says of its face, for a PDF font descriptor (ISO
/// 32000-1 9.8). See [`Face::info`].
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FaceInfo {
    /// The PostScript name, if the program has one.
    pub postscript_name: Option<String>,
    /// Degrees counter-clockwise from the vertical: negative for glyphs
    /// that lean to the right.
    pub italic_angle: f64,
    /// All the glyphs have the same width.
    pub fixed_pitch: bool,
    /// The glyphs have serifs.
    pub serif: bool,
    pub bold: bool,
    pub italic: bool,
}

/// The [`FaceInfo`] of the tables of an SFNT. A table that is missing or
/// short gives the default of its values.
fn sfnt_info(tables: &crate::sfnt::SfntTables<'_>) -> FaceInfo {
    let table = |tag: &[u8; 4]| tables.get(tag).copied().unwrap_or_default();
    let u16_at = |t: &[u8], at: usize| t.get(at..at + 2).map(|b| u16::from_be_bytes([b[0], b[1]]));
    let (post, os2, head) = (table(b"post"), table(b"OS/2"), table(b"head"));
    // `post`: italicAngle is a 16.16 fixed number at 4, isFixedPitch a
    // 32-bit value at 12.
    let italic_angle = post.get(4..8).map_or(0.0, |b| {
        f64::from(i32::from_be_bytes([b[0], b[1], b[2], b[3]])) / 65536.0
    });
    let fixed_pitch = post.get(12..16).is_some_and(|b| b.iter().any(|&x| x != 0));
    // `OS/2`: usWeightClass at 4, sFamilyClass at 30, the PANOSE bytes at
    // 32 (family kind, then serif style), fsSelection at 62.
    let weight = u16_at(os2, 4).unwrap_or(400);
    let selection = u16_at(os2, 62).unwrap_or(0);
    let serif = match u16_at(os2, 30).map(|c| c >> 8) {
        // The IBM classes with serifs: oldstyle, transitional, modern,
        // Clarendon, slab and freeform serifs.
        Some(1..=5 | 7) => true,
        Some(0) | None => match os2.get(32..34) {
            // Latin text, with a serif style other than sans.
            Some(&[2, style]) => (2..=10).contains(&style),
            _ => false,
        },
        Some(_) => false,
    };
    // `head`: macStyle at 44, bit 0 bold, bit 1 italic.
    let mac_style = u16_at(head, 44).unwrap_or(0);
    FaceInfo {
        postscript_name: tables.get(b"name").and_then(|t| select_name(t, 6)),
        italic_angle,
        fixed_pitch,
        serif,
        bold: weight >= 600 || mac_style & 1 != 0 || selection & (1 << 5) != 0,
        // fsSelection bit 0 is italic, bit 9 oblique.
        italic: italic_angle != 0.0
            || mac_style & 2 != 0
            || selection & 1 != 0
            || selection & (1 << 9) != 0,
    }
}

/// The [`FaceInfo`] of a Type 1 program (PFA or PFB): the `def`s of the
/// clear text before `eexec`.
fn type1_info(data: &[u8]) -> FaceInfo {
    let end = data
        .windows(5)
        .position(|w| w == b"eexec")
        .unwrap_or(data.len());
    let text = String::from_utf8_lossy(&data[..end]);
    // The token after a key: `/FontName /Name def`, `/ItalicAngle -12 def`,
    // `/Weight (Bold) readonly def`.
    let value = |key: &str| -> Option<String> {
        let at = text.find(key)? + key.len();
        let rest = text[at..].trim_start();
        let rest = rest.strip_prefix('/').unwrap_or(rest);
        Some(match rest.strip_prefix('(') {
            Some(s) => s.split(')').next()?.to_string(),
            None => rest
                .split(|c: char| c.is_whitespace() || "/()[]{}<>%".contains(c))
                .next()?
                .to_string(),
        })
    };
    let name = value("/FontName").filter(|n| !n.is_empty());
    let italic_angle = value("/ItalicAngle")
        .and_then(|v| v.parse::<f64>().ok())
        .filter(|a| a.is_finite())
        .unwrap_or(0.0);
    let weight = value("/Weight").unwrap_or_default().to_ascii_lowercase();
    let lower_name = name.as_deref().unwrap_or_default().to_ascii_lowercase();
    FaceInfo {
        italic_angle,
        fixed_pitch: value("/isFixedPitch").as_deref() == Some("true"),
        serif: false,
        bold: ["bold", "black", "heavy", "demi"]
            .iter()
            .any(|w| weight.contains(w)),
        italic: italic_angle != 0.0
            || lower_name.contains("italic")
            || lower_name.contains("oblique"),
        postscript_name: name,
    }
}

/// A font file cannot become a [`Face`].
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum LoadError {
    /// A malformed WOFF or WOFF2 container. (Also data of less than 4
    /// bytes.)
    #[error("invalid WOFF container")]
    InvalidWoff(#[from] InvalidWoff),
    /// Not a font format that is known, or a font program that does not
    /// parse.
    #[error("unsupported font program")]
    UnsupportedFontProgram,
}

/// A font face. It is read-only and safe to share between threads. Parsing
/// is the expensive step: keep the face.
#[derive(Debug, Clone)]
pub struct Face {
    prog: Program,
    /// The format of the program bytes, for a PDF writer: `Cff` for an
    /// OpenType font with CFF outlines.
    embed_kind: ProgramKind,
    /// Glyph name to glyph.
    names: HashMap<String, u32>,
    /// Character to glyph, by plain Adobe Glyph List names (no suffix).
    agl_gids: HashMap<u32, u32>,
    color: Option<(ColrTable, CpalTable)>,
    sbix: Option<SbixTable>,
    cbdt: Option<CbdtTable>,
    /// The outline of each glyph, decoded at its first use. Text layout
    /// asks for the same glyphs again and again.
    outlines: Vec<OnceLock<Option<Arc<Path>>>>,
    notdef: OnceLock<(Arc<Path>, f64)>,
}

impl Face {
    fn from_program(prog: Program, embed_kind: ProgramKind) -> Face {
        let names = prog.name_to_gid();
        let agl_gids = agl_rune_gids(&names);
        let outlines = vec![OnceLock::new(); prog.num_glyphs() as usize];
        Face {
            outlines,
            notdef: OnceLock::new(),
            prog,
            embed_kind,
            names,
            agl_gids,
            color: None,
            sbix: None,
            cbdt: None,
        }
    }

    fn from_substitute(sub: Substitute) -> Option<Face> {
        Some(Face::from_program(
            Program::parse(sub.data, sub.kind).ok()?,
            sub.kind,
        ))
    }

    /// A face for a font family by name, from the bundled substitutes: the
    /// standard 14 names and common aliases (Arial, Times New Roman, Courier
    /// New, Calibri, Cambria). `None` if there is no substitute for the
    /// family (Symbol, Wingdings).
    pub fn load_standard(family: &str, style: Style) -> Option<Face> {
        Face::from_substitute(standard::lookup_styled(family, style.bold, style.italic)?)
    }

    /// A bundled face that has the character `r`, for a character that the
    /// requested family cannot map. Each bundled face has one script.
    pub fn load_script_fallback(r: u32, style: Style) -> Option<Face> {
        Face::from_substitute(standard::script_fallback(r, style.bold, style.italic)?)
    }

    /// Parses font file bytes: a TrueType or OpenType font, a collection
    /// (its first face), or a WOFF or WOFF2 container. The format comes from
    /// the signature.
    pub fn load_sfnt(data: &[u8]) -> Result<Face, LoadError> {
        let Some(sig) = signature(data) else {
            return Err(InvalidWoff::Malformed("data shorter than a signature").into());
        };
        let sfnt = match sig {
            SIG_TRUETYPE | SIG_TRUE | SIG_OTTO | SIG_TTCF => data.to_vec(),
            SIG_WOFF => decode_woff1(data)?,
            SIG_WOFF2 => decode_woff2(data)?,
            _ => return Err(LoadError::UnsupportedFontProgram),
        };
        Face::from_sfnt(sfnt)
    }

    /// [`Face::load_sfnt`] for bytes that the caller gives away: the face
    /// keeps the bytes of an SFNT with no copy. A font file can be hundreds
    /// of megabytes (an emoji font), so a copy is not free.
    pub fn load_sfnt_vec(data: Vec<u8>) -> Result<Face, LoadError> {
        match signature(&data) {
            Some(SIG_TRUETYPE | SIG_TRUE | SIG_OTTO | SIG_TTCF) => Face::from_sfnt(data),
            _ => Face::load_sfnt(&data),
        }
    }

    fn from_sfnt(sfnt: Vec<u8>) -> Result<Face, LoadError> {
        let embed_kind = if sfnt_has_table(&sfnt, b"CFF ") {
            ProgramKind::Cff
        } else {
            ProgramKind::TrueType
        };
        let prog = Program::parse_vec(sfnt, ProgramKind::TrueType)
            .map_err(|_| LoadError::UnsupportedFontProgram)?;
        let file = Arc::clone(prog.shared_data());
        let mut face = Face::from_program(prog, embed_kind);
        // The colour tables do not change how the face measures or draws
        // plain glyphs. A table that is missing or malformed gives a face
        // with no colour data. Each table is a range of the font file, not
        // a copy.
        if let Some(tables) = first_face_table_ranges(&file) {
            let table = |tag: &[u8; 4]| {
                tables
                    .get(tag)
                    .and_then(|r| TableBytes::new(&file, r.clone()))
            };
            if let (Some(colr), Some(cpal)) = (table(b"COLR"), table(b"CPAL")) {
                face.color = ColrTable::parse(colr).zip(CpalTable::parse(&cpal));
            }
            let num_glyphs = face.prog.num_glyphs() as usize;
            face.sbix = table(b"sbix").and_then(|raw| SbixTable::parse(raw, num_glyphs));
            if let (Some(cblc), Some(cbdt)) = (table(b"CBLC"), table(b"CBDT")) {
                face.cbdt = CbdtTable::parse(cblc, cbdt);
            }
        }
        Ok(face)
    }

    /// The glyph program of the face.
    pub fn program(&self) -> &Program {
        &self.prog
    }

    /// The outline (em units, y up) and the advance (em) of a character.
    /// The outline is `None` for an empty glyph, for example a space. The
    /// result is `None` if the face has no glyph for the character; a
    /// list-marker bullet then gets a synthetic outline.
    pub fn glyph(&self, r: u32) -> Option<(Option<Path>, f64)> {
        match self.gid(r) {
            Some(gid) => Some((self.prog.outline(gid), self.prog.advance_em(gid))),
            None => synthetic_bullet(r).map(|p| (Some(p), BULLET_ADVANCE_EM)),
        }
    }

    /// [`Face::glyph`] with a shared outline: the outline of a glyph is
    /// decoded one time for the face.
    pub fn glyph_shared(&self, r: u32) -> Option<(Option<Arc<Path>>, f64)> {
        match self.gid(r) {
            Some(gid) => Some((self.outline_shared(gid), self.prog.advance_em(gid))),
            None => synthetic_bullet(r).map(|p| (Some(Arc::new(p)), BULLET_ADVANCE_EM)),
        }
    }

    /// [`Face::outline`] with a shared outline.
    pub fn outline_shared(&self, gid: u32) -> Option<Arc<Path>> {
        match self.outlines.get(gid as usize) {
            Some(cell) => cell
                .get_or_init(|| self.prog.outline(gid).map(Arc::new))
                .clone(),
            None => self.prog.outline(gid).map(Arc::new),
        }
    }

    /// [`Face::notdef_glyph`] with a shared outline.
    pub fn notdef_glyph_shared(&self) -> (Arc<Path>, f64) {
        self.notdef
            .get_or_init(|| {
                let (outline, advance) = self.notdef_glyph();
                (Arc::new(outline), advance)
            })
            .clone()
    }

    /// The glyph of a character, in three steps: the standard Latin glyph
    /// name of the character; a plain Adobe Glyph List name in the font
    /// (`eacute`, `uni0151`; not `eacute.sc`); the character map of the
    /// font. The name steps are necessary for the bundled substitutes (TeX
    /// Gyre), whose character map gives small-cap alternates for lowercase
    /// and accented characters.
    pub fn gid(&self, r: u32) -> Option<u32> {
        let name = rune_to_glyph_name(r);
        if !name.is_empty() {
            if let Some(&gid) = self.names.get(name).filter(|&&gid| gid != 0) {
                return Some(gid);
            }
        }
        self.agl_gids
            .get(&r)
            .copied()
            .or_else(|| self.prog.gid_for_rune(r))
    }

    /// The mark for a character that the face cannot map: an outline (em
    /// units, y up) and an advance (em). It is glyph 0 of the font if that
    /// has an outline; if not, a hollow box. The bundled TeX Gyre faces
    /// have a blank glyph 0.
    pub(crate) fn notdef_glyph(&self) -> (Path, f64) {
        match self.prog.outline(0).filter(|o| !o.is_empty()) {
            Some(outline) => {
                let adv = self.prog.advance_em(0);
                (outline, if adv > 0.0 { adv } else { NOTDEF_ADVANCE_EM })
            }
            None => (notdef_box_path(), NOTDEF_ADVANCE_EM),
        }
    }

    /// The bytes of the font program, for embedding, and their format.
    pub fn program_bytes(&self) -> (&[u8], ProgramKind) {
        (self.prog.data(), self.embed_kind)
    }

    /// Reports whether the program is SFNT-based, and so can have OpenType
    /// layout tables. A Type 1 face (the bundled TeX Gyre faces) has none.
    pub fn is_open_type(&self) -> bool {
        self.prog.kind() == ProgramKind::TrueType
    }

    /// The family name from the `name` table: the typographic family (name
    /// ID 16) before the legacy family (ID 1). `None` for a face with no
    /// name that can be read. Use it to verify that a font found by name is
    /// the font that was requested.
    pub fn family_name(&self) -> Option<String> {
        if !self.is_open_type() {
            return None;
        }
        sfnt_family_name(self.prog.data())
    }

    /// The family name of SFNT bytes (an SFNT, or the first face of a
    /// collection), as [`Face::family_name`] gives it, read from the `name`
    /// table only. To make a face to read its name parses the whole font.
    pub fn sfnt_family_name(data: &[u8]) -> Option<String> {
        sfnt_family_name(data)
    }

    /// What the program says of the face for a PDF font descriptor (ISO
    /// 32000-1 9.8). An SFNT gives the PostScript name (name ID 6), the
    /// `post` italic angle and fixed pitch, the `OS/2` weight, selection
    /// flags and family class, and the `head` style bits. A Type 1 program
    /// gives `/FontName`, `/ItalicAngle`, `/isFixedPitch` and `/Weight`
    /// from its clear text; it has no serif data.
    pub fn info(&self) -> FaceInfo {
        let data = self.prog.data();
        if self.is_open_type() {
            first_face_tables(data).map_or_else(FaceInfo::default, |t| sfnt_info(&t))
        } else {
            type1_info(data)
        }
    }

    pub fn units_per_em(&self) -> f64 {
        self.prog.units_per_em()
    }

    /// The outline of a glyph in em units (y up); `None` if it is empty.
    pub fn outline(&self, gid: u32) -> Option<Path> {
        self.prog.outline(gid)
    }

    /// The horizontal advance of a glyph in em.
    pub fn glyph_advance(&self, gid: u32) -> f64 {
        self.prog.advance_em(gid)
    }

    /// The PostScript name of a glyph; empty if it has none.
    pub fn glyph_name(&self, gid: u32) -> String {
        self.prog.glyph_name(gid)
    }

    /// The ascent, the descent (positive) and the line gap, in em.
    pub fn metrics(&self) -> (f64, f64, f64) {
        self.prog.metrics()
    }

    /// The vertical advance of a glyph in em, positive down. One em if the
    /// font gives none.
    pub fn glyph_v_advance(&self, gid: u32) -> f64 {
        self.prog.v_advance_em(gid)
    }

    /// Reports whether the face has a COLR and CPAL pair that can be used.
    pub fn has_color_glyphs(&self) -> bool {
        self.color.is_some()
    }

    /// The colour layers of a glyph, bottom layer first. `None` for a glyph
    /// with no colour data and for a paint graph that layers cannot express
    /// (sweep gradients, composites); the caller then draws the plain
    /// outline.
    pub fn color_layers(&self, gid: u16) -> Option<Vec<ColorLayer>> {
        let (colr, cpal) = self.color.as_ref()?;
        colr.layers_for(gid, cpal)
    }

    /// The bytes of memory that the buffers of the face hold, each region
    /// counted once: a table that is a range of the font file adds nothing.
    #[cfg(test)]
    fn held_font_bytes(&self) -> usize {
        let mut regions: Vec<std::ops::Range<usize>> = self
            .prog
            .buffers()
            .into_iter()
            .chain(self.color.iter().flat_map(|(colr, _)| colr.buffers()))
            .chain(self.sbix.iter().flat_map(|t| t.buffers()))
            .chain(self.cbdt.iter().flat_map(|t| t.buffers()))
            .map(|b| {
                let r = b.as_ptr_range();
                r.start as usize..r.end as usize
            })
            .collect();
        regions.sort_by_key(|r| r.start);
        let mut total = 0;
        let mut end = 0;
        for r in regions {
            let start = r.start.max(end);
            if r.end > start {
                total += r.end - start;
                end = r.end;
            }
        }
        total
    }

    /// Reports whether the face has colour bitmap strikes.
    pub fn has_color_bitmaps(&self) -> bool {
        self.sbix.is_some() || self.cbdt.is_some()
    }

    /// The colour bitmap of a glyph for an em size: the nearest strike, and
    /// a larger one before a smaller one. Use [`Face::color_layers`] first:
    /// layers are outlines and scale.
    pub fn color_bitmap_for(&self, gid: u16, size_pt: f64) -> Option<ColorBitmap> {
        let num_glyphs = self.prog.num_glyphs() as usize;
        self.sbix
            .as_ref()
            .and_then(|t| t.bitmap_for(gid, num_glyphs, size_pt))
            .or_else(|| self.cbdt.as_ref().and_then(|t| t.bitmap_for(gid, size_pt)))
    }
}

/// The typographic family (name ID 16), else the legacy family (ID 1), of
/// the first face of SFNT bytes.
fn sfnt_family_name(data: &[u8]) -> Option<String> {
    let tables = first_face_tables(data)?;
    let name = tables.get(b"name")?;
    [16u16, 1].into_iter().find_map(|id| {
        let s = select_name(name, id)?;
        let s = s.trim();
        (!s.is_empty()).then(|| s.to_string())
    })
}

/// Each character to the glyph whose plain Adobe Glyph List name gives it.
/// A name with a suffix (`a.alt`) is an alternate and is not used. Of two
/// names for one character, the lower glyph wins.
fn agl_rune_gids(names: &HashMap<String, u32>) -> HashMap<u32, u32> {
    let mut out: HashMap<u32, u32> = HashMap::with_capacity(names.len());
    for (name, &gid) in names {
        if gid == 0 || name.contains('.') {
            continue;
        }
        let Some(r) = glyph_to_rune(name).filter(|&r| r != 0) else {
            continue;
        };
        out.entry(r)
            .and_modify(|prev| *prev = (*prev).min(gid))
            .or_insert(gid);
    }
    out
}

/// The entry of a `name` table for a name ID, as text. The selection is that
/// of FreeType: a Windows entry in English, then a Macintosh entry (English,
/// then Roman), then any Windows entry, then a Unicode-platform entry.
fn select_name(table: &[u8], name_id: u16) -> Option<String> {
    let be = |at: usize| {
        table
            .get(at..at + 2)
            .map(|w| usize::from(u16::from_be_bytes([w[0], w[1]])))
    };
    let (count, strings) = (be(2)?, be(4)?);
    struct Entry<'a> {
        platform: usize,
        encoding: usize,
        value: &'a [u8],
    }
    let (mut apple_roman, mut apple_english, mut win, mut unicode) = (None, None, None, None);
    let mut win_is_english = false;
    for i in 0..count {
        let rec = 6 + 12 * i;
        let (platform, encoding, language) = (be(rec)?, be(rec + 2)?, be(rec + 4)?);
        let start = strings + be(rec + 10)?;
        let value = table.get(start..start + be(rec + 8)?)?;
        if be(rec + 6)? != usize::from(name_id) || value.is_empty() {
            continue;
        }
        let entry = Some(Entry {
            platform,
            encoding,
            value,
        });
        match platform {
            0 | 2 => unicode = entry,
            1 if language == 0 => apple_english = entry,
            1 if encoding == 0 => apple_roman = entry,
            3 if (win.is_none() || language & 0x3FF == 9) && matches!(encoding, 0 | 1 | 10) => {
                win_is_english = language & 0x3FF == 9;
                win = entry;
            }
            _ => {}
        }
    }
    let apple = apple_english.or(apple_roman);
    let entry = if win.is_some() && !(apple.is_some() && !win_is_english) {
        win
    } else {
        apple.or(win).or(unicode)
    }?;
    Some(match (entry.platform, entry.encoding) {
        (0, _) | (3, 1) => {
            let units: Vec<u16> = entry
                .value
                .chunks(2)
                .map(|c| {
                    if c.len() == 2 {
                        u16::from_be_bytes([c[0], c[1]])
                    } else {
                        0xFFFD
                    }
                })
                .collect();
            String::from_utf16_lossy(&units)
        }
        (1, 0) => entry.value.iter().map(|&b| mac_roman(b)).collect(),
        _ => String::from_utf8_lossy(entry.value).into_owned(),
    })
}

/// A Mac OS Roman byte as a character.
fn mac_roman(b: u8) -> char {
    const HIGH: &str = "ÄÅÇÉÑÖÜáàâäãåçéèêëíìîïñóòôöõúùûü†°¢£§•¶ß®©™´¨≠ÆØ∞±≤≥¥µ∂∑∏π∫ªºΩæø¿¡¬√ƒ≈∆«»…\u{A0}ÀÃÕŒœ–—“”‘’÷◊ÿŸ⁄€‹›ﬁﬂ‡·‚„‰ÂÊÁËÈÍÎÏÌÓÔ\u{F8FF}ÒÚÛÙıˆ˜¯˘˙˚¸˝˛ˇ";
    match b {
        0..0x80 => char::from(b),
        _ => HIGH
            .chars()
            .nth(usize::from(b - 0x80))
            .unwrap_or('\u{FFFD}'),
    }
}

impl omnidoc_render::GlyphFace for Face {
    fn outline(&self, gid: u16) -> Option<Path> {
        Face::outline(self, u32::from(gid))
    }

    fn outline_shared(&self, gid: u16) -> Option<Arc<Path>> {
        Face::outline_shared(self, u32::from(gid))
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mac_roman_table() {
        assert_eq!(mac_roman(b'A'), 'A');
        assert_eq!(mac_roman(0x80), 'Ä');
        assert_eq!(mac_roman(0xCA), '\u{A0}');
        assert_eq!(mac_roman(0xDB), '€');
        assert_eq!(mac_roman(0xFF), 'ˇ');
    }

    // An unknown standard font and bytes that are not a font give no face.
    #[test]
    fn unsupported() {
        assert!(Face::load_standard("Wingdings", Style::default()).is_none());
        assert!(matches!(
            Face::load_sfnt(b"not a font"),
            Err(LoadError::UnsupportedFontProgram)
        ));
        assert!(matches!(
            Face::load_sfnt(b"ab"),
            Err(LoadError::InvalidWoff(_))
        ));
    }

    // A space has an advance and no outline; a missing bullet is made.
    #[test]
    fn standard_face() {
        let face = Face::load_standard("Arial", Style::default()).unwrap();
        let (outline, advance) = face.glyph(0x20).unwrap();
        assert!(outline.is_none() && advance > 0.0);
        assert!(face.glyph(0x41).unwrap().0.is_some());
        // The bundled face has no glyph for U+25AA; the square is made.
        assert_eq!(face.glyph(0x25AA).unwrap().1, BULLET_ADVANCE_EM);
        assert!(face.glyph(0x10FFFF).is_none());
        // Glyph 0 of the bundled face is blank: the box is made.
        assert_eq!(face.notdef_glyph().1, NOTDEF_ADVANCE_EM);
        assert!(!face.is_open_type() && face.family_name().is_none());
    }

    // Rule `pdfwrite-font-descriptor`: the descriptor values of a Type 1
    // program (the bundled faces) and of an SFNT.
    #[test]
    fn face_info() {
        let info = |family: &str, bold, italic| {
            Face::load_standard(family, Style { bold, italic })
                .unwrap()
                .info()
        };
        let plain = info("Helvetica", false, false);
        assert!(!plain.bold && !plain.italic && !plain.fixed_pitch);
        assert!(plain.postscript_name.is_some_and(|n| !n.is_empty()));
        let bold = info("Helvetica", true, false);
        assert!(bold.bold && !bold.italic);
        let slanted = info("Times", false, true);
        assert!(slanted.italic && slanted.italic_angle < 0.0 && !slanted.bold);
        // An SFNT (Inconsolata): fixed pitch from `post`.
        let mono = info("Courier", false, false);
        assert!(mono.fixed_pitch && !mono.italic && !mono.bold);

        let ttf = include_bytes!("../assets/gofont/Go-Bold-Italic.ttf");
        let go = Face::load_sfnt(ttf).unwrap().info();
        assert!(go.bold && go.italic && go.italic_angle < 0.0 && !go.fixed_pitch);
        assert_eq!(go.postscript_name.as_deref(), Some("Go-BoldItalic"));
    }

    /// Go Regular with an `sbix` table of one strike that has no images.
    fn font_with_sbix() -> Vec<u8> {
        let go = include_bytes!("../assets/gofont/Go-Regular.ttf");
        let num_glyphs = Face::load_sfnt(go).unwrap().prog.num_glyphs() as usize;
        // version 1, flags 1, one strike at 12; the strike: ppem 20, ppi
        // 72, then numGlyphs + 1 offsets that are all equal (no image).
        let mut sbix = vec![0, 1, 0, 1, 0, 0, 0, 1, 0, 0, 0, 12, 0, 20, 0, 72];
        let offsets = u32::try_from(4 + (num_glyphs + 1) * 4).unwrap();
        for _ in 0..=num_glyphs {
            sbix.extend_from_slice(&offsets.to_be_bytes());
        }
        let (mut tables, flavor) = crate::sfnt::parse_sfnt_tables(go).unwrap();
        tables.insert(*b"sbix", &sbix);
        crate::sfnt::build_sfnt(flavor, &tables)
    }

    // A face holds the bytes of its font file once. The outlines, the
    // shaper and the colour tables read one buffer: an emoji font is
    // mostly its colour tables (the sbix table of Apple Color Emoji is
    // 191 MB), so each copy is the size of the file.
    #[test]
    fn face_holds_its_font_bytes_once() {
        let cbdt = include_bytes!("../../../testdata/gen/fonts/NotoColorEmoji-CBDT.ttf");
        let colr = include_bytes!("../../../testdata/gen/fonts/NotoColorEmoji-COLRv1.ttf");
        let sbix = font_with_sbix();
        for (name, data) in [("CBDT", &cbdt[..]), ("COLR", &colr[..]), ("sbix", &sbix)] {
            let face = Face::load_sfnt(data).unwrap();
            assert!(
                face.has_color_bitmaps() || face.has_color_glyphs(),
                "{name}: no colour table"
            );
            assert_eq!(face.held_font_bytes(), data.len(), "{name}");
        }
    }
}
