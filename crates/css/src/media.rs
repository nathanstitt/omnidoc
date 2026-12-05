//! Media types. Port of Go `media.go`.

use crate::port::go_enum;

go_enum! {
    /// A media type. Only the type is used: a media query with a feature
    /// test matches if its type matches.
    pub enum Media {
        /// Each context; the value of a top-level rule and of `@media all`.
        All,
        Screen,
        Print,
    }
}

/// The media type of the text after `@media`: the first `print`, `screen` or
/// `all`, after `only`, `not` and `and`. Other text gives [`Media::All`], so
/// that the block applies.
pub(crate) fn media_from_prelude(rest: &str) -> Media {
    for f in omnidoc_gostd::to_lower(rest).split_whitespace() {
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
