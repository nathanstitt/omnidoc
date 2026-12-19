//! An emoji sequence (a ZWJ sequence, a flag, a skin tone, a keycap, an
//! emoji presentation selector) is one grapheme cluster, and its font
//! draws it as one glyph through a ligature. The font fallback chooses one
//! font for the whole cluster and shapes it there.
//!
//! The fonts are built here: TrueType fonts with empty glyphs, a character
//! map, and a GSUB `ccmp` ligature for each sequence.

use std::sync::Arc;

use omnidoc_font::{build_sfnt, Provider, SfntTables};
use omnidoc_layout_font::{FaceCache, SystemFontProvider};

use crate::{shape, work, Run};

const MAN: u32 = 0x1F468;
const WOMAN: u32 = 0x1F469;
const GIRL: u32 = 0x1F467;
const BOY: u32 = 0x1F466;
const ZWJ: u32 = 0x200D;
const RI_J: u32 = 0x1F1EF;
const RI_P: u32 = 0x1F1F5;
const THUMB: u32 = 0x1F44D;
const TONE: u32 = 0x1F3FD;
const HEART: u32 = 0x2764;
const VS16: u32 = 0xFE0F;
const ONE: u32 = 0x31;
const KEYCAP: u32 = 0x20E3;

/// The characters of the emoji fonts, in glyph order from glyph 1.
const EMOJI_CHARS: [u32; 12] = [
    MAN, WOMAN, GIRL, ZWJ, RI_J, RI_P, THUMB, TONE, HEART, VS16, ONE, KEYCAP,
];

/// The sequences of the emoji fonts. The ligature glyphs follow the glyphs
/// of the characters, in this order.
fn sequences() -> [Vec<u32>; 5] {
    [
        vec![MAN, ZWJ, WOMAN, ZWJ, GIRL],
        vec![RI_J, RI_P],
        vec![THUMB, TONE],
        vec![HEART, VS16],
        vec![ONE, VS16, KEYCAP],
    ]
}

/// The ligature glyph of sequence `i` of [`sequences`].
fn ligature(i: usize) -> u16 {
    (EMOJI_CHARS.len() + 1 + i) as u16
}

/// The glyph of a character of the emoji fonts.
fn gid(r: u32) -> u16 {
    EMOJI_CHARS
        .iter()
        .position(|&c| c == r)
        .map_or(0, |i| i as u16 + 1)
}

fn be16(v: u16) -> [u8; 2] {
    v.to_be_bytes()
}

fn be32(v: u32) -> [u8; 4] {
    v.to_be_bytes()
}

/// A GSUB table with one `ccmp` feature of one ligature lookup:
/// (first glyph, the other glyphs, the ligature glyph), the first glyphs
/// all different.
fn gsub(mut ligs: Vec<(u16, Vec<u16>, u16)>) -> Vec<u8> {
    // The coverage lists the first glyphs in order.
    ligs.sort_by_key(|l| l.0);
    let mut sets: Vec<Vec<u8>> = Vec::new();
    for (_, rest, lig) in &ligs {
        // One ligature in the set, at offset 4.
        let mut set = Vec::new();
        set.extend(be16(1));
        set.extend(be16(4));
        set.extend(be16(*lig));
        set.extend(be16(rest.len() as u16 + 1));
        for g in rest {
            set.extend(be16(*g));
        }
        sets.push(set);
    }
    // The subtable: format, coverage offset, set count, set offsets; then
    // the sets; then the coverage (format 1).
    let head_len = 6 + 2 * ligs.len();
    let sets_len: usize = sets.iter().map(Vec::len).sum();
    let mut sub = Vec::new();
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
    sub.extend(be16(1));
    sub.extend(be16(ligs.len() as u16));
    for (first, _, _) in &ligs {
        sub.extend(be16(*first));
    }
    // Lookup: type 4, flag 0, one subtable at offset 8; the lookup list
    // has it at offset 4.
    let mut lookup_list = Vec::new();
    lookup_list.extend(be16(1));
    lookup_list.extend(be16(4));
    for v in [4, 0, 1, 8] {
        lookup_list.extend(be16(v));
    }
    lookup_list.extend(sub);
    // Feature list: `ccmp` at offset 8, a feature of lookup 0.
    let mut feature_list = Vec::new();
    feature_list.extend(be16(1));
    feature_list.extend(*b"ccmp");
    for v in [8, 0, 1, 0] {
        feature_list.extend(be16(v));
    }
    // Script list: `DFLT` at offset 8; its default language system at 4,
    // with feature 0.
    let mut script_list = Vec::new();
    script_list.extend(be16(1));
    script_list.extend(*b"DFLT");
    for v in [8, 4, 0, 0, 0xFFFF, 1, 0] {
        script_list.extend(be16(v));
    }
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

/// A TrueType font with empty glyphs of advance `advance` (of 1000) for
/// `chars` (glyph 1 on), then `ligatures` more glyphs and the GSUB of
/// `ligs`. A colour font has an `sbix` table with one strike and no
/// images.
fn font(
    chars: &[u32],
    ligatures: usize,
    ligs: Vec<(u16, Vec<u16>, u16)>,
    advance: u16,
    colour: bool,
) -> Vec<u8> {
    let num_glyphs = (chars.len() + 1 + ligatures) as u16;
    let mut head = vec![0u8; 54];
    head[0..4].copy_from_slice(&be32(0x0001_0000));
    head[12..16].copy_from_slice(&be32(0x5F0F_3CF5));
    head[18..20].copy_from_slice(&be16(1000));
    let mut hhea = vec![0u8; 36];
    hhea[0..4].copy_from_slice(&be32(0x0001_0000));
    hhea[4..6].copy_from_slice(&be16(800));
    hhea[6..8].copy_from_slice(&(-200i16).to_be_bytes());
    hhea[10..12].copy_from_slice(&be16(advance));
    hhea[34..36].copy_from_slice(&be16(num_glyphs));
    let mut maxp = vec![0u8; 32];
    maxp[0..4].copy_from_slice(&be32(0x0001_0000));
    maxp[4..6].copy_from_slice(&be16(num_glyphs));
    let hmtx: Vec<u8> = (0..num_glyphs)
        .flat_map(|_| [be16(advance), be16(0)].concat())
        .collect();
    let loca = vec![0u8; 2 * (usize::from(num_glyphs) + 1)];
    // cmap: one (3, 10) subtable of format 12, one group per character.
    let mut groups: Vec<(u32, u16)> = chars
        .iter()
        .enumerate()
        .map(|(i, &c)| (c, i as u16 + 1))
        .collect();
    groups.sort();
    let mut cmap = Vec::new();
    for v in [0, 1, 3, 10] {
        cmap.extend(be16(v));
    }
    cmap.extend(be32(12));
    cmap.extend(be16(12));
    cmap.extend(be16(0));
    cmap.extend(be32(16 + 12 * groups.len() as u32));
    cmap.extend(be32(0));
    cmap.extend(be32(groups.len() as u32));
    for (c, g) in &groups {
        cmap.extend(be32(*c));
        cmap.extend(be32(*c));
        cmap.extend(be32(u32::from(*g)));
    }
    // sbix: version 1, flags 1, one strike at 12; the strike: ppem 20,
    // ppi 72, then numGlyphs + 1 equal offsets (no image).
    let mut sbix = vec![0, 1, 0, 1, 0, 0, 0, 1, 0, 0, 0, 12, 0, 20, 0, 72];
    let offsets = 4 + (u32::from(num_glyphs) + 1) * 4;
    for _ in 0..=num_glyphs {
        sbix.extend(be32(offsets));
    }
    let gsub = gsub(ligs);
    let mut tables = SfntTables::new();
    tables.insert(*b"head", &head);
    tables.insert(*b"hhea", &hhea);
    tables.insert(*b"maxp", &maxp);
    tables.insert(*b"hmtx", &hmtx);
    tables.insert(*b"loca", &loca);
    tables.insert(*b"glyf", &[]);
    tables.insert(*b"cmap", &cmap);
    tables.insert(*b"GSUB", &gsub);
    if colour {
        tables.insert(*b"sbix", &sbix);
    }
    build_sfnt(0x0001_0000, &tables)
}

/// A colour emoji font with the sequences of [`sequences`], whose glyphs
/// have the advance `advance`.
fn emoji_font(advance: u16) -> Vec<u8> {
    let ligs = sequences()
        .iter()
        .enumerate()
        .map(|(i, s)| {
            (
                gid(s[0]),
                s[1..].iter().map(|&r| gid(r)).collect(),
                ligature(i),
            )
        })
        .collect();
    font(&EMOJI_CHARS, sequences().len(), ligs, advance, true)
}

/// The installed fonts: the system emoji font ("Noto Color Emoji", which
/// the fallback asks for an emoji), an emoji font of an author ("Author
/// Emoji"), and a text font with a heart and a thumb and no sequence
/// ("Plain", as DejaVu Sans is).
struct Fonts {
    system: Vec<u8>,
    author: Vec<u8>,
    plain: Vec<u8>,
}

impl Provider for Fonts {
    fn load_styled(&self, family: &str, _: bool, _: bool) -> Option<Vec<u8>> {
        match family {
            "Noto Color Emoji" => Some(self.system.clone()),
            "Author Emoji" => Some(self.author.clone()),
            "Plain" => Some(self.plain.clone()),
            _ => None,
        }
    }
}

impl SystemFontProvider for Fonts {
    fn load_local(&self, _: &str) -> Option<Vec<u8>> {
        None
    }
    fn as_provider(&self) -> Option<&dyn Provider> {
        Some(self)
    }
}

fn faces() -> FaceCache {
    let fonts = Fonts {
        system: emoji_font(1000),
        author: emoji_font(900),
        plain: font(&[HEART, THUMB], 0, Vec::new(), 500, false),
    };
    FaceCache::with_fonts(&[], None, Some(Arc::new(fonts)))
}

/// The glyphs of `text` in `family`: (glyph, characters, font). The font
/// is `E` for the system emoji font, `A` for the author emoji font, `P` for
/// the plain font, and `-` for another.
fn glyphs(family: &str, text: &[u32]) -> Vec<(u16, String, char)> {
    let run = Run {
        text: text.iter().filter_map(|&r| char::from_u32(r)).collect(),
        family: family.into(),
        size_pt: 10.0,
        ..Run::default()
    };
    shape(&faces(), &[run])
        .iter()
        .map(|g| {
            // The fonts of the test: the emoji fonts have a keycap, and the
            // plain font has the heart as glyph 1. The advance tells them
            // apart.
            let ours =
                |f: &&Arc<omnidoc_font::Face>| f.gid(KEYCAP).is_some() || f.gid(HEART) == Some(1);
            let advance = g.face.as_ref().filter(ours).map(|f| f.glyph_advance(1));
            let font = match advance {
                Some(a) if (a - 1.0).abs() < 1e-9 => 'E',
                Some(a) if (a - 0.9).abs() < 1e-9 => 'A',
                Some(a) if (a - 0.5).abs() < 1e-9 => 'P',
                _ => '-',
            };
            (g.gid, g.runes.as_slice().iter().collect(), font)
        })
        .collect()
}

fn text(rs: &[u32]) -> String {
    rs.iter().filter_map(|&r| char::from_u32(r)).collect()
}

#[test]
fn an_emoji_sequence_is_one_glyph() {
    for (i, seq) in sequences().iter().enumerate() {
        assert_eq!(
            glyphs("", seq),
            [(ligature(i), text(seq), 'E')],
            "{}",
            text(seq)
        );
    }
}

// In a line of text, each sequence is one glyph of the emoji font, and the
// letters around it keep their font.
#[test]
fn sequences_in_a_line() {
    let seqs = sequences();
    let line: Vec<u32> = std::iter::once(u32::from('a'))
        .chain(seqs[0].iter().copied())
        .chain([0x20])
        .chain(seqs[1].iter().copied())
        .chain([0x62])
        .collect();
    let got = glyphs("", &line);
    let emoji: Vec<_> = got
        .iter()
        .filter(|g| g.2 == 'E')
        .map(|g| (g.0, g.1.clone()))
        .collect();
    assert_eq!(
        emoji,
        [(ligature(0), text(&seqs[0])), (ligature(1), text(&seqs[1]))]
    );
    let all: String = got.iter().map(|g| g.1.as_str()).collect();
    assert_eq!(all, text(&line));
}

// A text font with the first character of a sequence and no ligature for
// it (DejaVu Sans has U+1F44D) does not keep the sequence from the emoji
// fonts.
#[test]
fn a_text_font_with_the_base_does_not_block_the_emoji_font() {
    // With U+FE0F and no colour glyph in the run font (sequence 3), the
    // emoji fonts come first.
    let seqs = sequences();
    for i in [2, 3] {
        let want = [(ligature(i), text(&seqs[i]), 'E')];
        assert_eq!(glyphs("Plain", &seqs[i]), want);
    }
}

// With U+FE0F, the colour emoji font of the author wins over the emoji
// font of the system.
#[test]
fn an_author_colour_font_wins() {
    let seqs = sequences();
    for i in [3, 4] {
        assert_eq!(
            glyphs("Author Emoji", &seqs[i]),
            [(ligature(i), text(&seqs[i]), 'A')],
            "{}",
            text(&seqs[i])
        );
    }
}

// A sequence that the font cannot shape whole (a character with no glyph)
// falls back to a font for each character.
#[test]
fn a_partial_sequence_takes_a_font_for_each_character() {
    let got = glyphs("", &[MAN, ZWJ, BOY]);
    assert_eq!(got[0], (gid(MAN), text(&[MAN]), 'E'), "{got:?}");
    assert!(got.iter().all(|g| g.1.chars().count() <= 1), "{got:?}");
    assert!(got.iter().any(|g| g.1 == text(&[BOY])), "{got:?}");
}

// A cluster that is not an emoji sequence keeps a glyph for each
// character: a Devanagari conjunct, a Hangul syllable of jamo, a letter
// with two marks.
#[test]
fn other_clusters_are_unchanged() {
    let clusters = [
        "\u{915}\u{94D}\u{937}",
        "\u{1100}\u{1161}\u{11A8}",
        "e\u{301}\u{302}",
    ];
    for s in clusters {
        let rs: Vec<u32> = s.chars().map(u32::from).collect();
        let got = glyphs("", &rs);
        let one_each = got.iter().all(|g| g.1.chars().count() <= 1 && g.2 != 'E');
        assert!(one_each, "{s}: {got:?}");
    }
}

// The clusters cost linear work in the length of the text: a letter with
// many marks is one cluster scan, and a long ZWJ chain that cannot be
// shaped whole is not shaped once for each of its characters.
#[test]
fn clusters_cost_linear_work() {
    let n = 2000;
    let marks: Vec<u32> = std::iter::once(u32::from('a'))
        .chain(std::iter::repeat_n(0x301, n))
        .collect();
    work::take();
    glyphs("", &marks);
    let (steps, _) = work::take();
    assert!(steps <= 3 * n, "{steps} steps for {n} marks");

    let mut chain = vec![MAN];
    for _ in 0..n / 2 {
        chain.extend([ZWJ, MAN]);
    }
    chain.extend([ZWJ, BOY]);
    work::take();
    glyphs("", &chain);
    let (steps, shapings) = work::take();
    let len = chain.len();
    assert!(steps <= 3 * len, "{steps} steps for {len}");
    assert!(shapings <= 1, "{shapings} shapings");
}

// The shaper output is read in linear work: an Arabic run of n letters.
#[test]
fn shaping_output_costs_linear_work() {
    let n = 2000;
    let arabic: Vec<u32> = (0..n).map(|i| [0x628, 0x627, 0x644][i % 3]).collect();
    work::take();
    let got = glyphs("", &arabic);
    let (steps, _) = work::take();
    assert!(got.len() >= n / 2);
    assert!(steps <= 8 * n, "{steps} steps for {n} letters");
}
