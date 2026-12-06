//! Media types.

/// A media type. Only the type is used: a media query with a feature test
/// matches if its type matches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Media {
    /// Each context; the value of a top-level rule and of `@media all`.
    #[default]
    All,
    Screen,
    Print,
}

impl Media {
    /// The media type of a media query list, as in the `media` attribute of
    /// a `<style>` or a `<link>`: as the text after `@media`.
    pub fn from_query(query: &str) -> Media {
        media_from_prelude(query)
    }
}

/// The media type of the text after `@media`: the first `print`, `screen` or
/// `all`, after `only`, `not` and `and`. Other text gives [`Media::All`], so
/// that the block applies.
pub(crate) fn media_from_prelude(rest: &str) -> Media {
    for f in rest.to_ascii_lowercase().split_whitespace() {
        match f {
            "print" => return Media::Print,
            "screen" => return Media::Screen,
            "only" | "not" | "and" => {}
            _ => return Media::All,
        }
    }
    Media::All
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prelude() {
        assert_eq!(media_from_prelude(" print"), Media::Print);
        assert_eq!(
            media_from_prelude("only SCREEN and (min-width: 4em)"),
            Media::Screen
        );
        assert_eq!(media_from_prelude("(min-width: 4em)"), Media::All);
        assert_eq!(media_from_prelude("tv, print"), Media::All);
        assert_eq!(media_from_prelude(""), Media::All);
    }
}
