//! Lengths.

use std::borrow::Cow;

use crate::token::{Token, TokenKind, Tokenizer};

/// The unit of a [`Length`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum LengthUnit {
    #[default]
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

/// A CSS length: a magnitude and its unit. Percentages and `auto` are
/// lengths too. The layout engine resolves em and percent.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Length {
    pub value: f64,
    pub unit: LengthUnit,
}

impl Length {
    pub const fn new(value: f64, unit: LengthUnit) -> Length {
        Length { value, unit }
    }

    pub const AUTO: Length = Length::new(0.0, LengthUnit::Auto);
    pub(crate) const ZERO: Length = Length::new(0.0, LengthUnit::Px);

    pub(crate) const fn percent(value: f64) -> Length {
        Length::new(value, LengthUnit::Percent)
    }
}

/// A token as a length. A zero with no unit is a length; `auto` gives
/// [`LengthUnit::Auto`]. A number that is not zero is not a length. A unit
/// and `auto` are ASCII case-insensitive (CSS Values 4 §2.2).
pub(crate) fn parse_length(tok: &Token) -> Option<Length> {
    match tok.kind {
        TokenKind::Dimension => match tok.unit.to_ascii_lowercase().as_str() {
            "em" => Some(Length::new(tok.num, LengthUnit::Em)),
            // `rem` is replaced before a value is parsed (`resolve_rem`).
            unit => absolute_unit_px(unit).map(|px| Length::new(tok.num * px, LengthUnit::Px)),
        },
        TokenKind::Percent => Some(Length::percent(tok.num)),
        TokenKind::Number if tok.num == 0.0 => Some(Length::ZERO),
        TokenKind::Ident if tok.text.eq_ignore_ascii_case("auto") => Some(Length::AUTO),
        _ => None,
    }
}

/// The size in px of one of an absolute length unit (CSS Values 4 §6.2:
/// 1in = 2.54cm = 96px = 72pt = 6pc = 101.6Q), given in ASCII lower case.
/// The layout reads px as its point, so a CSS `pt` is 4/3 of it. The
/// literals are the exact ratios rounded one time.
pub fn absolute_unit_px(unit: &str) -> Option<f64> {
    Some(match unit {
        "px" => 1.0,
        "in" => 96.0,
        "cm" => 37.79527559055118,
        "mm" => 3.779527559055118,
        "q" => 0.9448818897637795,
        "pt" => 1.3333333333333333,
        "pc" => 16.0,
        _ => return None,
    })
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

/// The one token of a value, with white space around it allowed; `None` if
/// the value has no token or more than one (a value with tokens after its
/// grammar is invalid: CSS Values 4 §2.1).
pub(crate) fn single_token(value: &str) -> Option<Token<'_>> {
    let mut tz = Tokenizer::new(value);
    let tok = tz.next_non_whitespace();
    (tok.kind != TokenKind::Eof && tz.next_non_whitespace().kind == TokenKind::Eof).then_some(tok)
}

/// A value that is one length.
pub(crate) fn length_value(value: &str) -> Option<Length> {
    parse_length(&single_token(value)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lengths() {
        assert_eq!(
            length_value("12px"),
            Some(Length::new(12.0, LengthUnit::Px))
        );
        assert_eq!(length_value("2rem"), None);
        assert_eq!(resolve_rem("1rem -2.5REM", 20.0), "20px -50px");
        assert_eq!(resolve_rem("url(1rem) 1rem", 10.0), "url(1rem) 10px");
        assert!(matches!(resolve_rem("1em", 10.0), Cow::Borrowed("1em")));
        assert_eq!(length_value("50%"), Some(Length::percent(50.0)));
        assert_eq!(length_value("0"), Some(Length::ZERO));
        assert_eq!(length_value("auto"), Some(Length::AUTO));
        assert_eq!(length_value("5"), None);
        assert_eq!(length_value("5vw"), None);
        assert_eq!(
            length_value(" 5px "),
            Some(Length::new(5.0, LengthUnit::Px))
        );
        // Rule `css-single-token`: tokens after the length make the value
        // invalid.
        for bad in ["5px 6px", "5px,", "auto auto", "0 x", "5px/**/6px", ""] {
            assert_eq!(length_value(bad), None, "{bad}");
        }
        let tok = Tokenizer::new("1.2").next();
        assert_eq!(
            parse_number_or_length(&tok),
            Some(Length::new(1.2, LengthUnit::Number))
        );
    }

    // CSS Values 4 §2.2: units and keywords are ASCII case-insensitive.
    #[test]
    fn units_are_ascii_case_insensitive() {
        assert_eq!(length_value("1PX"), Some(Length::new(1.0, LengthUnit::Px)));
        assert_eq!(length_value("2Em"), Some(Length::new(2.0, LengthUnit::Em)));
        assert_eq!(length_value("AUTO"), Some(Length::AUTO));
    }

    // CSS Values 4 §6.2: the absolute units are fixed ratios of px, and the
    // layout reads px as its unit.
    #[test]
    fn absolute_units_are_px() {
        let px = |s: &str| length_value(s).map(|l| (l.value, l.unit));
        assert_eq!(px("12pt"), Some((16.0, LengthUnit::Px)));
        assert_eq!(px("1in"), Some((96.0, LengthUnit::Px)));
        assert_eq!(px("2pc"), Some((32.0, LengthUnit::Px)));
        assert_eq!(px("2.54CM"), Some((96.0, LengthUnit::Px)));
        assert_eq!(px("25.4mm"), Some((96.0, LengthUnit::Px)));
        assert_eq!(px("101.6Q"), Some((96.0, LengthUnit::Px)));
    }
}
