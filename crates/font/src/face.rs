//! A font face for reflow text: a character gives a glyph outline and an
//! advance, both independent of the point size. Port of Go `family.go`,
//! `notdef.go` and the loader of `sfnt.go`.

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, OnceLock};

use omnidoc_render::Path;

use crate::bitmap::{CbdtTable, ColorBitmap, SbixTable};
use crate::bullet::{notdef_box_path, synthetic_bullet, BULLET_ADVANCE_EM, NOTDEF_ADVANCE_EM};
use crate::colr::{ColorLayer, ColrTable, CpalTable};
use crate::encoding::rune_to_glyph_name;
use crate::glyph_names::glyph_to_rune;
use crate::sfnt::{
    first_face_tables, sfnt_has_table, signature, SIG_OTTO, SIG_TRUE, SIG_TRUETYPE, SIG_TTCF,
    SIG_WOFF, SIG_WOFF2,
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

/// A font file cannot become a [`Face`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoadError {
    /// A malformed WOFF or WOFF2 container. (As in Go, also data of less
    /// than 4 bytes.)
    InvalidWoff(InvalidWoff),
    /// Not a font format that is known, or a font program that does not
    /// parse.
    UnsupportedFontProgram,
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LoadError::InvalidWoff(e) => e.fmt(f),
            LoadError::UnsupportedFontProgram => {
                f.write_str("font: unsupported embedded font program")
            }
        }
    }
}

impl std::error::Error for LoadError {}

impl From<InvalidWoff> for LoadError {
    fn from(e: InvalidWoff) -> Self {
        LoadError::InvalidWoff(e)
    }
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
            return Err(InvalidWoff("too short".into()).into());
        };
        let decoded;
        let sfnt: &[u8] = match sig {
            SIG_TRUETYPE | SIG_TRUE | SIG_OTTO | SIG_TTCF => data,
            SIG_WOFF => {
                decoded = decode_woff1(data)?;
                &decoded
            }
            SIG_WOFF2 => {
                decoded = decode_woff2(data)?;
                &decoded
            }
            _ => return Err(LoadError::UnsupportedFontProgram),
        };
        let prog = Program::parse(sfnt, ProgramKind::TrueType)
            .map_err(|_| LoadError::UnsupportedFontProgram)?;
        let embed_kind = if sfnt_has_table(sfnt, b"CFF ") {
            ProgramKind::Cff
        } else {
            ProgramKind::TrueType
        };
        let mut face = Face::from_program(prog, embed_kind);
        // The colour tables do not change how the face measures or draws
        // plain glyphs. A table that is missing or malformed gives a face
        // with no colour data.
        if let Some(tables) = first_face_tables(sfnt) {
            let table = |tag: &[u8; 4]| tables.get(tag).copied();
            if let (Some(colr), Some(cpal)) = (table(b"COLR"), table(b"CPAL")) {
                face.color = ColrTable::parse(colr).zip(CpalTable::parse(cpal));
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
    pub fn notdef_glyph(&self) -> (Path, f64) {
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
        let tables = first_face_tables(self.prog.data())?;
        let name = tables.get(b"name")?;
        [16u16, 1].into_iter().find_map(|id| {
            let s = select_name(name, id)?;
            let s = s.trim();
            (!s.is_empty()).then(|| s.to_string())
        })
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

    /// The vertical-writing metrics in em; `None` if the face has no `vhea`
    /// table.
    pub fn v_metrics(&self) -> Option<(f64, f64, f64)> {
        self.prog.v_metrics()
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
/// of the Go font library (and of FreeType): a Windows entry in English, then
/// a Macintosh entry (English, then Roman), then any Windows entry, then a
/// Unicode-platform entry.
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

    // Go TestLoadStandardUnsupported and TestLoadSFNTRejectsGarbage.
    #[test]
    fn unsupported() {
        assert!(Face::load_standard("Wingdings", Style::default()).is_none());
        assert_eq!(
            Face::load_sfnt(b"not a font").unwrap_err(),
            LoadError::UnsupportedFontProgram
        );
        assert!(matches!(
            Face::load_sfnt(b"ab"),
            Err(LoadError::InvalidWoff(_))
        ));
    }

    // Go TestLoadStandardSpaceHasAdvanceNoOutline and the bullet fallback.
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
}
