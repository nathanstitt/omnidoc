//! A font program: glyph outlines, names, advances, metrics and the
//! character map of a TrueType/OpenType, standalone CFF or Type 1 font.
//!
//! `skrifa` reads the font. Where `skrifa` gives a value that differs from
//! the value of earlier versions, this module gives the earlier value, so
//! that the output does not change (see `docs/port/PORTING.md`).

use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;

use omnidoc_render::{Path, Point};
use skrifa::font::{Blob, Kind};
use skrifa::raw::ps::cff::CffFontRef;
use skrifa::raw::tables::os2::SelectionFlags;
use skrifa::raw::{FontRef, TableProvider};
use skrifa::{DrawMemory, Font, GlyphId, PathSink, ScalerFont, Tag};

use crate::glyf::{GlyfTables, Seg};
use crate::glyph_names::glyph_to_rune;

/// The format of a font program.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ProgramKind {
    /// SFNT: TrueType or OpenType, or the first face of a collection.
    TrueType,
    /// A bare CFF table (`FontFile3` Type1C / CIDFontType0C).
    Cff,
    /// A Type 1 font (`FontFile`).
    Type1,
}

/// The font program cannot be read.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("unsupported or malformed font program")]
pub struct UnsupportedFontProgram;

/// A parsed font program. It is read-only and safe to share between threads.
#[derive(Clone)]
pub struct Program {
    kind: ProgramKind,
    font: Font,
    /// The font file, for the raw SFNT tables. `font` reads the same
    /// buffer, so the program holds one copy of the file.
    data: Arc<Vec<u8>>,
    /// Units per em; always above 0.
    upm: f64,
    num_glyphs: u32,
    /// The character map of a Type 1 font, made from the glyph names.
    type1_cmap: HashMap<u32, u32>,
}

impl fmt::Debug for Program {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Program")
            .field("kind", &self.kind)
            .field("num_glyphs", &self.num_glyphs)
            .finish()
    }
}

/// Collects an outline of `skrifa` as segments in font units.
#[derive(Default)]
struct Collect {
    segs: Vec<Seg>,
    closes: Vec<usize>,
}

impl PathSink for Collect {
    fn move_to(&mut self, x: f32, y: f32) {
        self.segs.push(Seg::Move([x, y]));
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.segs.push(Seg::Line([x, y]));
    }
    fn quad_to(&mut self, cx0: f32, cy0: f32, x: f32, y: f32) {
        self.segs.push(Seg::Quad([cx0, cy0], [x, y]));
    }
    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        self.segs.push(Seg::Cube([cx0, cy0], [cx1, cy1], [x, y]));
    }
    fn close(&mut self) {
        self.closes.push(self.segs.len());
    }
}

impl Program {
    /// Parses a font program of the given kind.
    pub fn parse(data: &[u8], kind: ProgramKind) -> Result<Program, UnsupportedFontProgram> {
        Program::parse_vec(data.to_vec(), kind)
    }

    /// Parses a font program of the given kind, and keeps `data` with no
    /// copy.
    pub fn parse_vec(data: Vec<u8>, kind: ProgramKind) -> Result<Program, UnsupportedFontProgram> {
        let data = Arc::new(data);
        let shared: Arc<dyn AsRef<[u8]> + Send + Sync> = data.clone();
        let font = Font::new(Blob::Shared(shared), 0).ok_or(UnsupportedFontProgram)?;
        let matches = matches!(
            (kind, font.kind()),
            (ProgramKind::TrueType, Kind::Sfnt(..))
                | (ProgramKind::Cff, Kind::Cff(..))
                | (ProgramKind::Type1, Kind::Type1(..))
        );
        if !matches {
            return Err(UnsupportedFontProgram);
        }
        if kind == ProgramKind::TrueType {
            // An SFNT with no `maxp`, `cmap` or `head` table is rejected.
            // A malformed optional table is not.
            let sfnt = FontRef::from_index(&data, 0).map_err(|_| UnsupportedFontProgram)?;
            if sfnt.maxp().is_err() || sfnt.cmap().is_err() || sfnt.head().is_err() {
                return Err(UnsupportedFontProgram);
            }
        }
        let num_glyphs = font.num_glyphs();
        let upm = match kind {
            // CFF charstrings are in a 1000-unit space.
            ProgramKind::Cff => 1000.0,
            _ => f64::from(font.units_per_em()),
        };
        let mut type1_cmap = HashMap::new();
        if kind == ProgramKind::Type1 {
            // A name with a suffix (`dollar.oldstyle`) is a variant of the
            // glyph of its base name (Adobe Glyph List specification), so a
            // name with no suffix wins; else the first glyph wins. A name
            // with no character is not mapped.
            let mut variant = HashMap::new();
            for gid in 0..num_glyphs {
                let name = font.glyph_name(GlyphId::new(gid));
                let Some(name) = name.as_ref().filter(|n| !n.is_synthesized()) else {
                    continue;
                };
                let Some(r) = glyph_to_rune(name.as_str()).filter(|&r| r != 0) else {
                    continue;
                };
                let is_variant = name.as_str().contains('.');
                if !type1_cmap.contains_key(&r) || (variant[&r] && !is_variant) {
                    type1_cmap.insert(r, gid);
                    variant.insert(r, is_variant);
                }
            }
        }
        Ok(Program {
            kind,
            font,
            data,
            upm: if upm > 0.0 { upm } else { 1000.0 },
            num_glyphs,
            type1_cmap,
        })
    }

    pub fn kind(&self) -> ProgramKind {
        self.kind
    }

    pub fn units_per_em(&self) -> f64 {
        self.upm
    }

    pub fn num_glyphs(&self) -> u32 {
        self.num_glyphs
    }

    /// The glyph id of each CID of a CID-keyed CFF program (a bare CFF, or
    /// the `CFF ` table of an OpenType file), from its charset: the index is
    /// the CID. A CID that no glyph has gives glyph 0; of two glyphs with
    /// one CID, the first wins. `None` if the program is not a CID-keyed
    /// CFF.
    pub fn cff_cid_glyphs(&self) -> Option<Vec<u32>> {
        let cff_data = match self.kind {
            ProgramKind::Cff => &self.data[..],
            ProgramKind::TrueType => self.sfnt()?.table_data(Tag::new(b"CFF "))?.as_bytes(),
            ProgramKind::Type1 => return None,
        };
        let cff = CffFontRef::new_cff(cff_data, 0, None).ok()?;
        if !cff.is_cid() {
            return None;
        }
        let num_glyphs = cff.num_glyphs();
        let mut glyphs: Vec<u32> = Vec::new();
        for (gid, cid) in cff.charset()?.iter() {
            let (gid, cid) = (gid.to_u32(), usize::from(cid.to_u16()));
            if gid >= num_glyphs {
                break;
            }
            if cid >= glyphs.len() {
                glyphs.resize(cid + 1, 0);
            }
            if cid != 0 && glyphs[cid] == 0 {
                glyphs[cid] = gid;
            }
        }
        Some(glyphs)
    }

    /// The underlying font, for shaping and for the tables that this type
    /// does not read.
    pub fn font(&self) -> &Font {
        &self.font
    }

    /// The bytes of the font program.
    pub fn data(&self) -> &[u8] {
        &self.data
    }

    /// The bytes of the font program, to share with the tables that a face
    /// keeps.
    pub(crate) fn shared_data(&self) -> &Arc<Vec<u8>> {
        &self.data
    }

    /// The byte buffers that the program holds: its own, and the one that
    /// the shaper reads.
    #[cfg(test)]
    pub(crate) fn buffers(&self) -> Vec<&[u8]> {
        let mut out = vec![self.data()];
        if let skrifa::font::Source::Blob(blob) = self.font.source() {
            out.push(blob.as_ref());
        }
        out
    }

    fn sfnt(&self) -> Option<FontRef<'_>> {
        (self.kind == ProgramKind::TrueType)
            .then(|| FontRef::from_index(&self.data, 0).ok())
            .flatten()
    }

    /// The segments of a glyph in font units.
    fn segments(&self, gid: u32) -> Vec<Seg> {
        // SFNT: the CFF table first, then glyf.
        if let Some(sfnt) = self.sfnt() {
            if sfnt.cff().is_err() {
                let tables = sfnt
                    .glyf()
                    .ok()
                    .zip(sfnt.loca(None).ok())
                    .map(|(glyf, loca)| GlyfTables {
                        glyf,
                        loca,
                        hmtx: sfnt.hmtx().ok(),
                        vmtx: sfnt.vmtx().ok(),
                        num_glyphs: self.num_glyphs,
                        upem: self.font.units_per_em(),
                    });
                return tables.and_then(|t| t.segments(gid)).unwrap_or_default();
            }
        }
        // Charstrings (CFF, Type 1).
        let mut sink = Collect::default();
        let scaler = ScalerFont::unhinted(self.font.clone(), None);
        let drawn = scaler
            .outline(GlyphId::new(gid))
            .is_some_and(|o| o.draw(DrawMemory::Scratch, &mut sink).is_ok());
        if !drawn {
            return Vec::new();
        }
        self.close_contours(sink.segs)
    }

    /// Adds a closing line to each contour that does not end at its start.
    ///
    /// A contour ends with a line back to its start if the contour is not
    /// there already. In a Type 1 font, `closepath` adds that line and leaves
    /// the current point where it was, so the next `moveto` adds the line a
    /// second time. This keeps the segments of earlier versions.
    fn close_contours(&self, segs: Vec<Seg>) -> Vec<Seg> {
        let mut out = Vec::with_capacity(segs.len() + 8);
        let (mut start, mut cur) = ([0.0f32; 2], [0.0f32; 2]);
        let mut open = false;
        let type1 = self.kind == ProgramKind::Type1;
        let finish = |out: &mut Vec<Seg>, start: [f32; 2], cur: [f32; 2], last: bool| {
            if cur != start {
                out.push(Seg::Line(start));
                if type1 && !last {
                    out.push(Seg::Line(start));
                }
            }
        };
        for seg in segs {
            match seg {
                Seg::Move(p) => {
                    if open {
                        finish(&mut out, start, cur, false);
                    }
                    (start, cur, open) = (p, p, true);
                }
                Seg::Line(p) | Seg::Quad(_, p) | Seg::Cube(_, _, p) => cur = p,
            }
            out.push(seg);
        }
        if open {
            finish(&mut out, start, cur, true);
        }
        out
    }

    /// The outline of a glyph in em units (y up), or `None` if the glyph is
    /// empty or missing. A quadratic segment is raised to a cubic.
    pub fn outline(&self, gid: u32) -> Option<Path> {
        let em = |p: [f32; 2]| Point::new(f64::from(p[0]) / self.upm, f64::from(p[1]) / self.upm);
        let mut out = Path::new();
        let mut started = false;
        let mut cur = Point::default();
        for seg in self.segments(gid) {
            if !started && !matches!(seg, Seg::Move(_)) {
                continue;
            }
            match seg {
                Seg::Move(p) => {
                    if started {
                        out.close();
                    }
                    cur = em(p);
                    out.move_to(cur.x, cur.y);
                    started = true;
                }
                Seg::Line(p) => {
                    cur = em(p);
                    out.line_to(cur.x, cur.y);
                }
                Seg::Cube(c1, c2, p) => {
                    let (c1, c2) = (em(c1), em(c2));
                    cur = em(p);
                    out.cube_to(c1.x, c1.y, c2.x, c2.y, cur.x, cur.y);
                }
                Seg::Quad(q, p) => {
                    let (q, end) = (em(q), em(p));
                    let c1 = Point::new(
                        cur.x + (2.0 / 3.0) * (q.x - cur.x),
                        cur.y + (2.0 / 3.0) * (q.y - cur.y),
                    );
                    let c2 = Point::new(
                        end.x + (2.0 / 3.0) * (q.x - end.x),
                        end.y + (2.0 / 3.0) * (q.y - end.y),
                    );
                    out.cube_to(c1.x, c1.y, c2.x, c2.y, end.x, end.y);
                    cur = end;
                }
            }
        }
        if started {
            out.close();
        }
        (!out.is_empty()).then_some(out)
    }

    /// The name of a glyph; empty if the font has none for it.
    pub fn glyph_name(&self, gid: u32) -> String {
        let name = self.font.glyph_name(GlyphId::new(gid));
        name.filter(|n| !n.is_synthesized())
            .map(|n| n.as_str().to_string())
            .unwrap_or_default()
    }

    /// The first glyph of each name.
    pub fn name_to_gid(&self) -> HashMap<String, u32> {
        let mut map = HashMap::new();
        for gid in 0..self.num_glyphs {
            let name = self.glyph_name(gid);
            if !name.is_empty() {
                map.entry(name).or_insert(gid);
            }
        }
        map
    }

    /// The horizontal advance of a glyph in em units. A standalone CFF font
    /// gives 0: the PDF `/Widths` give its advances.
    pub fn advance_em(&self, gid: u32) -> f64 {
        let units = match self.kind {
            ProgramKind::Cff => 0.0,
            _ => f64::from(self.font.glyph_metrics().h_advance(GlyphId::new(gid))),
        };
        units / self.upm
    }

    /// Ascent, descent (positive down) and line gap in em units. A font
    /// with no usable metrics gives 0.8, 0.2, 0.
    pub fn metrics(&self) -> (f64, f64, f64) {
        const DEFAULT: (f64, f64, f64) = (0.8, 0.2, 0.0);
        let Some((asc, desc, gap)) = self.h_extents() else {
            return DEFAULT;
        };
        let (ascent, descent) = (asc / self.upm, -desc / self.upm);
        if ascent <= 0.0 && descent <= 0.0 {
            return DEFAULT;
        }
        (ascent, descent, gap / self.upm)
    }

    /// Ascender, descender (negative) and line gap in font units.
    fn h_extents(&self) -> Option<(f64, f64, f64)> {
        match self.font.kind() {
            Kind::Cff(..) => None,
            Kind::Type1(t1) => {
                // From the font bounding box, as FreeType does.
                let b = t1.bbox();
                let (y_min, y_max) = (b.y_min.to_f32(), b.y_max.to_f32());
                let gap = (self.upm as f32 * 1.2).max(y_max - y_min);
                Some((f64::from(y_max), f64::from(y_min), f64::from(gap)))
            }
            Kind::Sfnt(..) => {
                let sfnt = self.sfnt()?;
                // The OS/2 typographic values if the font asks for them (and
                // the table has data), else hhea. Apple TrueType fonts and
                // many embedded subsets have no OS/2 table; they use hhea. A
                // version above 5 has the fields of version 5.
                let os2 = sfnt.os2().ok().filter(|t| {
                    t.fs_selection().contains(SelectionFlags::USE_TYPO_METRICS)
                        && (t.us_weight_class() != 0
                            || t.us_width_class() != 0
                            || t.us_first_char_index() != 0
                            || t.us_last_char_index() != 0)
                });
                let (asc, desc, gap) = match os2 {
                    Some(t) => (
                        t.s_typo_ascender(),
                        t.s_typo_descender(),
                        t.s_typo_line_gap(),
                    ),
                    None => {
                        let hhea = sfnt.hhea().ok()?;
                        (
                            hhea.ascender().to_i16(),
                            hhea.descender().to_i16(),
                            hhea.line_gap().to_i16(),
                        )
                    }
                };
                Some((f64::from(asc).abs(), -f64::from(desc).abs(), f64::from(gap)))
            }
        }
    }

    /// The vertical advance of a glyph in em units. A font with no vertical
    /// metrics gives 1 (one em).
    pub fn v_advance_em(&self, gid: u32) -> f64 {
        let Some(sfnt) = self.sfnt() else { return 1.0 };
        // With no vmtx table the advance is the em; with a table and no
        // entry it is 0.
        let units = match sfnt.vmtx() {
            Ok(vmtx) => f64::from(vmtx.advance(GlyphId::new(gid)).unwrap_or(0) as i16),
            Err(_) => f64::from(self.font.units_per_em() as i16),
        };
        units / self.upm
    }

    /// The glyph of a character in the character map of the font. A
    /// standalone CFF font has no map.
    pub fn gid_for_rune(&self, r: u32) -> Option<u32> {
        match self.kind {
            ProgramKind::Cff => None,
            ProgramKind::Type1 => self.type1_cmap.get(&r).copied(),
            ProgramKind::TrueType => self.font.charmap().map_unicode(r).map(|g| g.to_u32()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Rule `type1-cmap-standard-names`.
    #[test]
    fn type1_cmap_takes_the_standard_glyph_name() {
        let data = include_bytes!("../assets/standard/TeXGyreTermes-Regular.pfb");
        let p = Program::parse(data, ProgramKind::Type1).unwrap();
        let names = p.name_to_gid();
        assert!(
            names.contains_key("dollar.oldstyle"),
            "the font has the variant"
        );
        for (ch, name) in [('$', "dollar"), ('1', "one"), ('-', "hyphen")] {
            assert_eq!(p.gid_for_rune(u32::from(ch)), Some(names[name]), "{ch}");
        }
        // A glyph name with no character is not in the map.
        assert_eq!(p.gid_for_rune(0), None);
    }

    // Rule `sfnt-no-os2-metrics`.
    #[test]
    fn sfnt_with_no_os2_table_uses_hhea() {
        let data = include_bytes!("../assets/gofont/Go-Regular.ttf");
        let (mut tables, flavor) = crate::parse_sfnt_tables(data).unwrap();
        let hhea = FontRef::new(data).unwrap().hhea().unwrap();
        let upm = 2048.0;
        let want = (
            f64::from(hhea.ascender().to_i16()) / upm,
            -f64::from(hhea.descender().to_i16()) / upm,
            f64::from(hhea.line_gap().to_i16()) / upm,
        );
        assert!(tables.remove(b"OS/2").is_some());
        let stripped = crate::build_sfnt(flavor, &tables);
        let p = Program::parse(&stripped, ProgramKind::TrueType).unwrap();
        assert_eq!(p.units_per_em(), upm);
        assert_eq!(p.metrics(), want);
        assert_ne!(want, (0.8, 0.2, 0.0));
    }
}
