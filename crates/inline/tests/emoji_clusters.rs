//! An emoji sequence (a ZWJ sequence, a flag, a skin tone, an emoji
//! presentation selector) is one grapheme cluster, and its font draws it
//! as one glyph through a ligature. The font fallback chooses one font for
//! the whole cluster and shapes it there, so the sequence is one glyph and
//! not one glyph for each character.

use std::sync::Arc;

use omnidoc_font::{build_sfnt, Provider, SfntTables};
use omnidoc_inline::{shape, Run};
use omnidoc_layout_font::{FaceCache, SystemFontProvider};

const MAN: u32 = 0x1F468;
const WOMAN: u32 = 0x1F469;
const GIRL: u32 = 0x1F467;
const ZWJ: u32 = 0x200D;
const RI_J: u32 = 0x1F1EF;
const RI_P: u32 = 0x1F1F5;
const THUMB: u32 = 0x1F44D;
const TONE: u32 = 0x1F3FD;
const HEART: u32 = 0x2764;
const VS16: u32 = 0xFE0F;

/// The characters of the font, in glyph order from glyph 1.
const CHARS: [u32; 10] = [MAN, WOMAN, GIRL, ZWJ, RI_J, RI_P, THUMB, TONE, HEART, VS16];

/// The glyph of a character of the font.
fn gid(r: u32) -> u16 {
    CHARS
        .iter()
        .position(|&c| c == r)
        .map_or(0, |i| i as u16 + 1)
}

/// The ligatures of the font: the first glyph, the other glyphs, and the
/// ligature glyph. The ligature glyphs follow the glyphs of `CHARS`.
fn ligatures() -> Vec<(u16, Vec<u16>, u16)> {
    let first_lig = CHARS.len() as u16 + 1;
    vec![
        (
            gid(MAN),
            vec![gid(ZWJ), gid(WOMAN), gid(ZWJ), gid(GIRL)],
            first_lig,
        ),
        (gid(RI_J), vec![gid(RI_P)], first_lig + 1),
        (gid(THUMB), vec![gid(TONE)], first_lig + 2),
        (gid(HEART), vec![gid(VS16)], first_lig + 3),
    ]
}

fn be16(v: u16) -> [u8; 2] {
    v.to_be_bytes()
}

fn be32(v: u32) -> [u8; 4] {
    v.to_be_bytes()
}

/// A GSUB table with one `ccmp` feature of one ligature lookup.
fn gsub() -> Vec<u8> {
    let ligs = ligatures();
    // The ligature substitution subtable: format, coverage offset, set
    // count, set offsets; then the sets; then the coverage.
    let mut sets: Vec<Vec<u8>> = Vec::new();
    for (_, rest, lig) in &ligs {
        let mut ligature = Vec::new();
        ligature.extend(be16(*lig));
        ligature.extend(be16(rest.len() as u16 + 1));
        for g in rest {
            ligature.extend(be16(*g));
        }
        // One ligature in the set, at offset 4.
        let mut set = Vec::new();
        set.extend(be16(1));
        set.extend(be16(4));
        set.extend(ligature);
        sets.push(set);
    }
    let head_len = 6 + 2 * ligs.len();
    let mut sub = Vec::new();
    let sets_len: usize = sets.iter().map(Vec::len).sum();
    sub.extend(be16(1));
    sub.extend(be16((head_len + sets_len) as u16));
    sub.extend(be16(ligs.len() as u16));
    let mut at = head_len;
    for s in &sets {
        sub.extend(be16(at as u16));
        at += s.len();
    }
    for s in &sets {
        sub.extend(s);
    }
    // Coverage format 1, the first glyphs in order (they are sorted).
    sub.extend(be16(1));
    sub.extend(be16(ligs.len() as u16));
    for (first, _, _) in &ligs {
        sub.extend(be16(*first));
    }
    // Lookup: type 4, flag 0, one subtable at offset 8.
    let mut lookup = Vec::new();
    lookup.extend(be16(4));
    lookup.extend(be16(0));
    lookup.extend(be16(1));
    lookup.extend(be16(8));
    lookup.extend(sub);
    // Lookup list: one lookup at offset 4.
    let mut lookup_list = Vec::new();
    lookup_list.extend(be16(1));
    lookup_list.extend(be16(4));
    lookup_list.extend(lookup);
    // Feature list: `ccmp` at offset 8, a feature of lookup 0.
    let mut feature_list = Vec::new();
    feature_list.extend(be16(1));
    feature_list.extend(*b"ccmp");
    feature_list.extend(be16(8));
    feature_list.extend(be16(0));
    feature_list.extend(be16(1));
    feature_list.extend(be16(0));
    // Script list: `DFLT` at offset 8; its default language system at 4,
    // with feature 0.
    let mut script_list = Vec::new();
    script_list.extend(be16(1));
    script_list.extend(*b"DFLT");
    script_list.extend(be16(8));
    script_list.extend(be16(4));
    script_list.extend(be16(0));
    script_list.extend(be16(0));
    script_list.extend(be16(0xFFFF));
    script_list.extend(be16(1));
    script_list.extend(be16(0));
    let mut out = Vec::new();
    out.extend(be16(1));
    out.extend(be16(0));
    out.extend(be16(10));
    out.extend(be16((10 + script_list.len()) as u16));
    out.extend(be16((10 + script_list.len() + feature_list.len()) as u16));
    out.extend(script_list);
    out.extend(feature_list);
    out.extend(lookup_list);
    out
}

/// A TrueType font with empty glyphs for `CHARS`, the ligature glyphs, and
/// the GSUB of [`gsub`].
fn emoji_font() -> Vec<u8> {
    let num_glyphs = CHARS.len() as u16 + 1 + ligatures().len() as u16;
    let mut head = vec![0u8; 54];
    head[0..4].copy_from_slice(&be32(0x0001_0000));
    head[12..16].copy_from_slice(&be32(0x5F0F_3CF5));
    head[18..20].copy_from_slice(&be16(1000));
    let mut hhea = vec![0u8; 36];
    hhea[0..4].copy_from_slice(&be32(0x0001_0000));
    hhea[4..6].copy_from_slice(&be16(800));
    hhea[6..8].copy_from_slice(&(-200i16).to_be_bytes());
    hhea[10..12].copy_from_slice(&be16(1000));
    hhea[34..36].copy_from_slice(&be16(num_glyphs));
    let mut maxp = vec![0u8; 32];
    maxp[0..4].copy_from_slice(&be32(0x0001_0000));
    maxp[4..6].copy_from_slice(&be16(num_glyphs));
    let hmtx: Vec<u8> = (0..num_glyphs)
        .flat_map(|_| [be16(1000), be16(0)].concat())
        .collect();
    let loca = vec![0u8; 2 * (usize::from(num_glyphs) + 1)];
    // cmap: one (3, 10) subtable of format 12, one group per character.
    let mut groups: Vec<(u32, u16)> = CHARS.iter().map(|&c| (c, gid(c))).collect();
    groups.sort();
    let mut sub = Vec::new();
    sub.extend(be16(12));
    sub.extend(be16(0));
    sub.extend(be32(16 + 12 * groups.len() as u32));
    sub.extend(be32(0));
    sub.extend(be32(groups.len() as u32));
    for (c, g) in &groups {
        sub.extend(be32(*c));
        sub.extend(be32(*c));
        sub.extend(be32(u32::from(*g)));
    }
    let mut cmap = Vec::new();
    cmap.extend(be16(0));
    cmap.extend(be16(1));
    cmap.extend(be16(3));
    cmap.extend(be16(10));
    cmap.extend(be32(12));
    cmap.extend(sub);
    let gsub = gsub();
    let mut tables = SfntTables::new();
    tables.insert(*b"head", &head);
    tables.insert(*b"hhea", &hhea);
    tables.insert(*b"maxp", &maxp);
    tables.insert(*b"hmtx", &hmtx);
    tables.insert(*b"loca", &loca);
    tables.insert(*b"glyf", &[]);
    tables.insert(*b"cmap", &cmap);
    tables.insert(*b"GSUB", &gsub);
    build_sfnt(0x0001_0000, &tables)
}

/// The installed fonts: the emoji font as "Noto Color Emoji", which the
/// fallback asks for an emoji.
struct Emoji(Vec<u8>);

impl Provider for Emoji {
    fn load_styled(&self, family: &str, _: bool, _: bool) -> Option<Vec<u8>> {
        (family == "Noto Color Emoji").then(|| self.0.clone())
    }
}

impl SystemFontProvider for Emoji {
    fn load_local(&self, _: &str) -> Option<Vec<u8>> {
        None
    }
    fn as_provider(&self) -> Option<&dyn Provider> {
        Some(self)
    }
}

/// The glyphs of `text` with no font family: (glyph, characters, the face
/// is the emoji font).
fn glyphs(text: &[u32]) -> Vec<(u16, String, bool)> {
    let faces = FaceCache::with_fonts(&[], None, Some(Arc::new(Emoji(emoji_font()))));
    let run = Run {
        text: text.iter().filter_map(|&r| char::from_u32(r)).collect(),
        size_pt: 12.0,
        ..Run::default()
    };
    shape(&faces, &[run])
        .iter()
        .map(|g| {
            let emoji = g
                .face
                .as_ref()
                .is_some_and(|f| f.gid(MAN) == Some(u32::from(gid(MAN))));
            (g.gid, g.runes.as_slice().iter().collect(), emoji)
        })
        .collect()
}

fn text(rs: &[u32]) -> String {
    rs.iter().filter_map(|&r| char::from_u32(r)).collect()
}

#[test]
fn an_emoji_sequence_is_one_glyph() {
    for (lig, seq) in ligatures().iter().zip([
        vec![MAN, ZWJ, WOMAN, ZWJ, GIRL],
        vec![RI_J, RI_P],
        vec![THUMB, TONE],
        vec![HEART, VS16],
    ]) {
        assert_eq!(glyphs(&seq), [(lig.2, text(&seq), true)], "{}", text(&seq));
    }
}

// In a line of text, each sequence is one glyph of the emoji font, and the
// letters around it keep their font.
#[test]
fn sequences_in_a_line() {
    let line: Vec<u32> = "a"
        .chars()
        .map(u32::from)
        .chain([MAN, ZWJ, WOMAN, ZWJ, GIRL, 0x20, RI_J, RI_P, 0x62])
        .collect();
    let got = glyphs(&line);
    let emoji: Vec<_> = got.iter().filter(|g| g.2).collect();
    let ligs = ligatures();
    assert_eq!(
        emoji.iter().map(|g| (g.0, g.1.clone())).collect::<Vec<_>>(),
        [
            (ligs[0].2, text(&[MAN, ZWJ, WOMAN, ZWJ, GIRL])),
            (ligs[1].2, text(&[RI_J, RI_P])),
        ]
    );
    let all: String = got.iter().map(|g| g.1.as_str()).collect();
    assert_eq!(all, text(&line));
}
