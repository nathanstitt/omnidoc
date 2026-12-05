//! The characters of a glyph.

/// The characters of one glyph, for a PDF text layer and text extraction.
/// A glyph has one character in the common case; that needs no allocation.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Runes {
    #[default]
    None,
    One(char),
    Many(Box<[char]>),
}

impl Runes {
    pub fn as_slice(&self) -> &[char] {
        match self {
            Runes::None => &[],
            Runes::One(c) => std::slice::from_ref(c),
            Runes::Many(cs) => cs,
        }
    }
}

impl FromIterator<char> for Runes {
    fn from_iter<I: IntoIterator<Item = char>>(iter: I) -> Runes {
        let mut iter = iter.into_iter();
        match (iter.next(), iter.next()) {
            (None, _) => Runes::None,
            (Some(c), None) => Runes::One(c),
            (Some(a), Some(b)) => Runes::Many([a, b].into_iter().chain(iter).collect()),
        }
    }
}
