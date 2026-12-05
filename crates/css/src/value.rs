//! Lengths. Port of Go `value.go`.

use std::borrow::Cow;

use crate::port::{go_enum, go_struct};
use crate::token::{Token, TokenKind, Tokenizer};

go_enum! {
    /// The unit of a [`Length`].
    pub enum LengthUnit {
        Px,
        Pt,
        Em,
        Percent,
        /// The `auto` keyword, so that width and margin can have it.
        Auto,
        /// The `content` keyword of `flex-basis`.
        Content,
        /// A number with no unit. It is valid for a few properties only
        /// (`line-height`).
        Number,
    }
}

go_struct! {
    /// A CSS length: a magnitude and its unit. Percentages and `auto` are
    /// lengths too. The layout engine resolves em and percent.
    #[derive(Debug, Clone, Copy, PartialEq, Default)]
    pub struct Length {
        pub value: f64 = "Value",
        pub unit: LengthUnit = "Unit",
    }
}

impl Length {
    pub const fn new(value: f64, unit: LengthUnit) -> Length {
        Length { value, unit }
    }

    pub const AUTO: Length = Length::new(0.0, LengthUnit::Auto);
    pub const ZERO: Length = Length::new(0.0, LengthUnit::Px);

    pub(crate) const fn percent(value: f64) -> Length {
        Length::new(value, LengthUnit::Percent)
    }
}

/// The line of a `text-decoration` value: `underline` or `line-through` (the
/// first of the two in the value), else `none`. Overline, colour, style and
/// thickness are not modelled.
pub(crate) fn parse_text_decoration_line(value: &str) -> &'static str {
    for f in omnidoc_gostd::to_lower(value).split_whitespace() {
        match f {
            "underline" => return "underline",
            "line-through" => return "line-through",
            _ => {}
        }
    }
    "none"
}

/// A token as a length. A zero with no unit is a length; `auto` gives
/// [`LengthUnit::Auto`]. A number that is not zero is not a length.
pub(crate) fn parse_length(tok: &Token) -> Option<Length> {
    match tok.kind {
        TokenKind::Dimension => match tok.unit {
            "px" => Some(Length::new(tok.num, LengthUnit::Px)),
            "pt" => Some(Length::new(tok.num, LengthUnit::Pt)),
            "em" => Some(Length::new(tok.num, LengthUnit::Em)),
            // `rem` is replaced before a value is parsed (`resolve_rem`).
            _ => None,
        },
        TokenKind::Percent => Some(Length::percent(tok.num)),
        TokenKind::Number if tok.num == 0.0 => Some(Length::ZERO),
        TokenKind::Ident if tok.text == "auto" => Some(Length::AUTO),
        _ => None,
    }
}

/// [`parse_length`], and a number with no unit, for the properties that
/// accept one. A number inherits as a number, so the unit stays distinct.
pub(crate) fn parse_number_or_length(tok: &Token) -> Option<Length> {
    if tok.kind == TokenKind::Number && tok.num != 0.0 {
        return Some(Length::new(tok.num, LengthUnit::Number));
    }
    parse_length(tok)
}

/// The value with each `rem` dimension replaced by its length in px (CSS
/// Values 4 §6.1.1: `rem` is the font size of the root element, which the
/// cascade gives as `root_px`). The text of a `url(...)` is not changed.
pub(crate) fn resolve_rem(value: &str, root_px: f64) -> Cow<'_, str> {
    let mut tz = Tokenizer::new(value);
    let mut out = String::new();
    let mut copied = 0;
    // The parenthesis depth in a `url(`, and whether the last token is the
    // name `url`.
    let (mut url_depth, mut after_url) = (0u32, false);
    loop {
        let tok = tz.next();
        match tok.kind {
            TokenKind::Eof => break,
            TokenKind::LParen if after_url || url_depth > 0 => url_depth += 1,
            TokenKind::RParen if url_depth > 0 => url_depth -= 1,
            TokenKind::Dimension if url_depth == 0 && tok.unit.eq_ignore_ascii_case("rem") => {
                let start = tz.pos - tok.text.len();
                out.push_str(&value[copied..start]);
                out.push_str(&format!("{}px", tok.num * root_px));
                copied = tz.pos;
            }
            _ => {}
        }
        after_url = tok.kind == TokenKind::Ident && tok.text.eq_ignore_ascii_case("url");
    }
    if copied == 0 {
        return Cow::Borrowed(value);
    }
    out.push_str(&value[copied..]);
    Cow::Owned(out)
}

/// The first token of a value as a length.
pub(crate) fn first_length(value: &str) -> Option<Length> {
    parse_length(&Tokenizer::new(value).next())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lengths() {
        assert_eq!(
            first_length("12px"),
            Some(Length::new(12.0, LengthUnit::Px))
        );
        assert_eq!(first_length("2rem"), None);
        assert_eq!(resolve_rem("1rem -2.5REM", 20.0), "20px -50px");
        assert_eq!(resolve_rem("url(1rem) 1rem", 10.0), "url(1rem) 10px");
        assert!(matches!(resolve_rem("1em", 10.0), Cow::Borrowed("1em")));
        assert_eq!(first_length("50%"), Some(Length::percent(50.0)));
        assert_eq!(first_length("0"), Some(Length::ZERO));
        assert_eq!(first_length("auto"), Some(Length::AUTO));
        assert_eq!(first_length("5"), None);
        assert_eq!(first_length("5vw"), None);
        assert_eq!(first_length(" 5px"), None); // the first token is whitespace
        let tok = Tokenizer::new("1.2").next();
        assert_eq!(
            parse_number_or_length(&tok),
            Some(Length::new(1.2, LengthUnit::Number))
        );
        assert_eq!(
            parse_text_decoration_line("red LINE-THROUGH underline"),
            "line-through"
        );
        assert_eq!(parse_text_decoration_line("overline"), "none");
    }
}
