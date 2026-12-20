use std::sync::Arc;

use omnidoc_render::Path;

/// A font that the interpreter can show text with: it decodes the bytes of a
/// string operand to glyphs.
pub trait GlyphSource: Send + Sync {
    fn decode_string(&self, s: &[u8]) -> Vec<Glyph>;

    /// The weight and slant of the font, for text extraction.
    fn style(&self) -> FontStyle {
        FontStyle::default()
    }
}

/// The weight and slant of a font.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FontStyle {
    pub bold: bool,
    pub italic: bool,
}

/// One glyph of a shown string.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Glyph {
    /// The character code (a simple font) or the CID (a Type 0 font).
    pub code: u32,
    /// The advance in em units.
    pub width: f64,
    /// The character for text extraction; 0 if it is not known. It is a
    /// `u32`, not a `char`: a font can name a value that is not a Unicode
    /// scalar value.
    pub rune: u32,
    /// The characters after `rune`, for a glyph that is more than one
    /// character (a ligature `fi`, an emoji sequence): the text of a
    /// `/ToUnicode` code that maps to a string. Empty for one character.
    pub more_runes: Arc<[u32]>,
    /// The code is the single-byte space (word spacing applies to it).
    pub is_space: bool,
    /// The outline in em units (y up); `None` for an empty or missing glyph.
    pub outline: Option<Path>,
}
