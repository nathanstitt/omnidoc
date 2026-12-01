//! `border-radius`. Port of Go `borderradius.go`.

use crate::port::go_struct;
use crate::token::{TokenKind, Tokenizer};
use crate::util::{expand_box, split_components};
use crate::value::{first_length, Length, LengthUnit};

go_struct! {
    /// The radii of one corner.
    #[derive(Debug, Clone, Copy, PartialEq, Default)]
    pub struct CornerRadius {
        pub h: Length = "H",
        pub v: Length = "V",
    }
}

impl CornerRadius {
    /// Reports whether the corner is square: one radius is zero.
    pub fn is_zero(&self) -> bool {
        self.h.value == 0.0 || self.v.value == 0.0
    }
}

/// A radius: a length or a percentage that is not negative.
fn parse_radius_component(s: &str) -> Option<Length> {
    first_length(s)
        .filter(|l| !matches!(l.unit, LengthUnit::Auto | LengthUnit::Content) && l.value >= 0.0)
}

/// The horizontal and vertical components of a `border-radius` value: the
/// groups before and after the `/`. With no `/` the two are the same.
fn split_radius_groups(value: &str) -> Option<(Vec<String>, Vec<String>)> {
    let mut tz = Tokenizer::new(value);
    let mut groups: Vec<Vec<String>> = vec![Vec::new()];
    let mut cur = String::new();
    let mut depth = 0u32;
    let flush = |cur: &mut String, groups: &mut Vec<Vec<String>>| {
        if !cur.is_empty() {
            groups
                .last_mut()
                .expect("one group")
                .push(std::mem::take(cur));
        }
    };
    loop {
        let tok = tz.next();
        match tok.kind {
            TokenKind::Eof => break,
            TokenKind::Whitespace if depth == 0 => flush(&mut cur, &mut groups),
            TokenKind::Whitespace => cur.push(' '),
            TokenKind::Delim if depth == 0 && tok.text == "/" => {
                flush(&mut cur, &mut groups);
                if groups.len() == 2 {
                    return None; // a second slash
                }
                groups.push(Vec::new());
            }
            TokenKind::LParen => {
                depth += 1;
                cur.push('(');
            }
            TokenKind::RParen => {
                depth = depth.saturating_sub(1);
                cur.push(')');
            }
            _ => cur.push_str(&tok.source()),
        }
    }
    flush(&mut cur, &mut groups);
    let vert = groups.pop()?;
    let horiz = groups.pop().unwrap_or_else(|| vert.clone());
    (!horiz.is_empty() && !vert.is_empty()).then_some((horiz, vert))
}

/// The four corners (top-left, top-right, bottom-right, bottom-left) of a
/// `border-radius` value. One component that is not valid makes the whole
/// value invalid.
pub(crate) fn parse_border_radius(value: &str) -> Option<[CornerRadius; 4]> {
    let (horiz, vert) = split_radius_groups(value)?;
    let (h, v) = (expand_box(&horiz)?, expand_box(&vert)?);
    let mut out = [CornerRadius::default(); 4];
    for (corner, (h, v)) in out.iter_mut().zip(h.iter().zip(&v)) {
        *corner = CornerRadius {
            h: parse_radius_component(h)?,
            v: parse_radius_component(v)?,
        };
    }
    Some(out)
}

/// A corner longhand: one or two radii, with no `/`.
pub(crate) fn parse_corner_radius(value: &str) -> Option<CornerRadius> {
    let comps = split_components(value);
    if comps.is_empty() || comps.len() > 2 || value.contains('/') {
        return None;
    }
    let h = parse_radius_component(&comps[0])?;
    let v = match comps.get(1) {
        Some(v) => parse_radius_component(v)?,
        None => h,
    };
    Some(CornerRadius { h, v })
}

#[cfg(test)]
mod tests {
    use super::*;

    // Go TestBorderRadius*.
    #[test]
    fn radius() {
        let px = |r: [CornerRadius; 4]| r.map(|c| (c.h.value, c.v.value));
        assert_eq!(parse_border_radius("10px").map(px), Some([(10.0, 10.0); 4]));
        assert_eq!(
            parse_border_radius("10px 20px 30px 40px / 1px 2px").map(px),
            Some([(10.0, 1.0), (20.0, 2.0), (30.0, 1.0), (40.0, 2.0)])
        );
        assert_eq!(
            parse_border_radius("10px/20px").map(px),
            Some([(10.0, 20.0); 4])
        );
        assert_eq!(
            parse_border_radius("50% / 25%").unwrap()[0].v,
            Length::percent(25.0)
        );
        for bad in [
            "",
            "/ 10px",
            "10px /",
            "10px / 20px / 30px",
            "10px 20px 30px 40px 50px",
            "-5px",
            "10px -5px",
            "auto",
        ] {
            assert!(parse_border_radius(bad).is_none(), "{bad}");
        }
        assert_eq!(
            parse_corner_radius("5px 10%").map(|c| (c.h.value, c.v.unit)),
            Some((5.0, LengthUnit::Percent))
        );
        assert!(
            parse_corner_radius("5px / 5px").is_none()
                && parse_corner_radius("1px 2px 3px").is_none()
        );
        assert!(CornerRadius::default().is_zero());
    }
}
