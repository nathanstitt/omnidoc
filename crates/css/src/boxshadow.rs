//! `box-shadow`. Port of Go `boxshadow.go`.

use omnidoc_gostd::equal_fold;
use omnidoc_render::Rgba8;

use crate::color::parse_color_token;
use crate::port::go_struct;
use crate::token::{TokenKind, Tokenizer};
use crate::value::{parse_length, Length, LengthUnit};

go_struct! {
    #[derive(Debug, Clone, Copy, PartialEq, Default)]
    pub struct BoxShadow {
        pub offset_x: Length = "OffsetX",
        pub offset_y: Length = "OffsetY",
        pub blur: Length = "Blur",
        pub spread: Length = "Spread",
        pub color: Rgba8 = "Color",
        /// The shadow has a colour; if not, it uses the text colour.
        pub has_color: bool = "HasColor",
        pub inset: bool = "Inset",
    }
}

/// The shadows of a `box-shadow` value. `None` for `none` and for a value
/// that is not valid.
pub(crate) fn parse_box_shadow(value: &str) -> Option<Vec<BoxShadow>> {
    if equal_fold(value.trim(), "none") {
        return None;
    }
    let mut tz = Tokenizer::new(value);
    let mut out = Vec::new();
    loop {
        let (shadow, more) = parse_one(&mut tz)?;
        out.push(shadow);
        if !more {
            return Some(out);
        }
    }
}

/// One shadow: two to four lengths (offsets, blur, spread), `inset` and a
/// colour, in any order. The second result reports a comma after it.
fn parse_one(tz: &mut Tokenizer) -> Option<(BoxShadow, bool)> {
    let mut shadow = BoxShadow::default();
    let mut lens: Vec<Length> = Vec::new();
    let (mut saw_inset, mut saw_color) = (false, false);
    let more = loop {
        let save = *tz;
        let tok = tz.next();
        match tok.kind {
            TokenKind::Eof => break false,
            TokenKind::Comma => break true,
            TokenKind::Whitespace => continue,
            TokenKind::Number | TokenKind::Dimension | TokenKind::Percent => {
                let l = parse_length(&tok)?;
                if matches!(
                    l.unit,
                    LengthUnit::Percent | LengthUnit::Auto | LengthUnit::Content
                ) || lens.len() >= 4
                {
                    return None;
                }
                lens.push(l);
                continue;
            }
            TokenKind::Ident if equal_fold(tok.text, "inset") => {
                if saw_inset {
                    return None;
                }
                saw_inset = true;
                continue;
            }
            // The text colour: the shadow has no colour of its own.
            TokenKind::Ident if equal_fold(tok.text, "currentcolor") => {
                if saw_color {
                    return None;
                }
                saw_color = true;
                continue;
            }
            _ => {}
        }
        if saw_color {
            return None;
        }
        *tz = save;
        shadow.color = parse_color_token(tz)?;
        (shadow.has_color, saw_color) = (true, true);
    };
    let [x, y, rest @ ..] = lens.as_slice() else {
        return None;
    };
    (shadow.offset_x, shadow.offset_y, shadow.inset) = (*x, *y, saw_inset);
    if let Some(blur) = rest.first() {
        if blur.value < 0.0 {
            return None;
        }
        shadow.blur = *blur;
    }
    if let Some(spread) = rest.get(1) {
        shadow.spread = *spread;
    }
    Some((shadow, more))
}

#[cfg(test)]
mod tests {
    use super::*;

    // Go TestParseBoxShadow*.
    #[test]
    fn shadows() {
        let s =
            parse_box_shadow("inset 1px 2px 3px 4px rgb(1, 2, 3), 0 0 red, 1em -1em currentColor")
                .unwrap();
        assert_eq!(s.len(), 3);
        assert!(s[0].inset && s[0].has_color);
        assert_eq!(
            (s[0].blur.value, s[0].spread.value, s[0].color),
            (3.0, 4.0, Rgba8::new(1, 2, 3, 255))
        );
        assert_eq!(
            (s[1].offset_x, s[1].color),
            (Length::ZERO, Rgba8::new(255, 0, 0, 255))
        );
        assert_eq!(
            (s[2].offset_y, s[2].has_color),
            (Length::new(-1.0, LengthUnit::Em), false)
        );
        assert_eq!(parse_box_shadow("#000 1px 1px").unwrap()[0].color.a, 255);
        for bad in [
            "none",
            "NONE",
            "1px",
            "1px 2px -3px",
            "1px 2px 3px 4px 5px",
            "1px 50%",
            "1px 2px red blue",
            "inset inset 1px 1px",
            "1px 1px bogus",
            "1px 1px,",
            "5 5",
            "1px 1px auto",
        ] {
            assert!(parse_box_shadow(bad).is_none(), "{bad}");
        }
    }
}
