//! Background values. Port of Go `background.go`.

use crate::gradient::{parse_gradient, Gradient};
use crate::port::{go_enum, go_struct};
use crate::text::{shared, Text};
use crate::util::{has_fold_prefix, split_components, split_top_level_commas, take_func, unquote};
use crate::value::{first_length, Length, LengthUnit};

go_struct! {
    /// A position in a box. A percentage is of the free space on the axis.
    #[derive(Debug, Clone, Copy, PartialEq, Default)]
    pub struct BackgroundPos {
        pub x: Length = "X",
        pub y: Length = "Y",
    }
}

go_enum! {
    pub enum BackgroundSizeKind {
        Auto,
        Cover,
        Contain,
        /// `w` and `h` are set; each can be `auto`.
        Explicit,
    }
}

go_struct! {
    #[derive(Debug, Clone, Copy, PartialEq, Default)]
    pub struct BackgroundSize {
        pub kind: BackgroundSizeKind = "Kind",
        pub w: Length = "W",
        pub h: Length = "H",
    }
}

go_struct! {
    /// One layer of a background.
    #[derive(Debug, Clone, PartialEq, Default)]
    pub struct BackgroundLayer {
        /// The `url()` reference; empty if the layer has none.
        pub image: Text = "Image",
        pub gradient: Option<Box<Gradient>> = "Gradient",
        pub repeat: Text = "Repeat",
        pub position: BackgroundPos = "Position",
        pub size: BackgroundSize = "Size",
        pub origin: Text = "Origin",
        pub clip: Text = "Clip",
        pub attach: Text = "Attach",
    }
}

impl BackgroundLayer {
    pub fn has_image(&self) -> bool {
        !self.image.is_empty() || self.gradient.is_some()
    }
}

/// The initial position: `0% 0%`.
pub(crate) const INITIAL_POSITION: BackgroundPos = BackgroundPos {
    x: Length::percent(0.0),
    y: Length::percent(0.0),
};

/// One component of a position.
enum PositionPart {
    Left,
    Center,
    Right,
    Top,
    Bottom,
    Length(Length),
}

impl PositionPart {
    fn parse(comp: &str) -> Option<PositionPart> {
        Some(match comp.to_ascii_lowercase().as_str() {
            "left" => PositionPart::Left,
            "center" => PositionPart::Center,
            "right" => PositionPart::Right,
            "top" => PositionPart::Top,
            "bottom" => PositionPart::Bottom,
            _ => PositionPart::Length(
                first_length(comp)
                    .filter(|l| !matches!(l.unit, LengthUnit::Auto | LengthUnit::Content))?,
            ),
        })
    }

    /// The value as a horizontal component: `left`, `center`, `right` or a
    /// length.
    fn x(&self) -> Option<Length> {
        match self {
            PositionPart::Left => Some(Length::percent(0.0)),
            PositionPart::Center => Some(Length::percent(50.0)),
            PositionPart::Right => Some(Length::percent(100.0)),
            PositionPart::Length(l) => Some(*l),
            _ => None,
        }
    }

    /// The value as a vertical component: `top`, `center`, `bottom` or a
    /// length.
    fn y(&self) -> Option<Length> {
        match self {
            PositionPart::Top => Some(Length::percent(0.0)),
            PositionPart::Center => Some(Length::percent(50.0)),
            PositionPart::Bottom => Some(Length::percent(100.0)),
            PositionPart::Length(l) => Some(*l),
            _ => None,
        }
    }
}

/// Reports whether a component can be part of a position: a position
/// keyword or a length.
pub(crate) fn is_position_component(comp: &str) -> bool {
    PositionPart::parse(comp).is_some()
}

/// A `<position>` of one or two components (CSS Values 4 §9.1). One
/// keyword sets its axis, and the other axis is `center`; one length is x.
/// Of two components, the first is horizontal and the second vertical; two
/// keywords can be in the other order (`top left`). The three and four
/// component forms (offsets from an edge) are not supported.
pub(crate) fn parse_background_position(value: &str) -> Option<BackgroundPos> {
    let parts = split_components(value)
        .iter()
        .map(|c| PositionPart::parse(c))
        .collect::<Option<Vec<_>>>()?;
    let center = Length::percent(50.0);
    let (x, y) = match parts.as_slice() {
        [one @ (PositionPart::Top | PositionPart::Bottom)] => (center, one.y()?),
        [one] => (one.x()?, center),
        [a, b] => match (a.x(), b.y()) {
            (Some(x), Some(y)) => (x, y),
            _ if !matches!(a, PositionPart::Length(_)) && !matches!(b, PositionPart::Length(_)) => {
                (b.x()?, a.y()?)
            }
            _ => return None,
        },
        _ => return None,
    };
    Some(BackgroundPos { x, y })
}

pub(crate) fn parse_background_size(value: &str) -> Option<BackgroundSize> {
    let comps = split_components(value);
    if comps.is_empty() || comps.len() > 2 {
        return None;
    }
    if let [one] = comps.as_slice() {
        match one.to_ascii_lowercase().as_str() {
            "cover" => {
                return Some(BackgroundSize {
                    kind: BackgroundSizeKind::Cover,
                    ..Default::default()
                })
            }
            "contain" => {
                return Some(BackgroundSize {
                    kind: BackgroundSizeKind::Contain,
                    ..Default::default()
                })
            }
            _ => {}
        }
    }
    let mut size = BackgroundSize {
        kind: BackgroundSizeKind::Explicit,
        w: Length::AUTO,
        h: Length::AUTO,
    };
    size.w = first_length(&comps[0])?;
    if let Some(h) = comps.get(1) {
        size.h = first_length(h)?;
    }
    Some(size)
}

/// One background image: `none` (no image), `url(...)` or a gradient.
/// `None` for other text.
pub(crate) fn parse_background_image(value: &str) -> Option<(Text, Option<Box<Gradient>>)> {
    let v = value.trim();
    if v.is_empty() || v.eq_ignore_ascii_case("none") {
        return Some((Text::EMPTY, None));
    }
    if has_fold_prefix(v, "url(") {
        if let Some((url, _)) = take_func(&format!("url({}", &v[4..]), "url") {
            return Some((shared(unquote(url.trim())), None));
        }
    }
    parse_gradient(v).map(|g| (Text::EMPTY, Some(Box::new(g))))
}

/// `border-box`, `padding-box` or `content-box`, in each case.
pub(crate) fn normalize_box_value(v: &str) -> Option<Text> {
    crate::text::keyword(
        &v.trim().to_ascii_lowercase(),
        &["border-box", "padding-box", "content-box"],
    )
}

/// The value of `background-image`: a layer for each image of the list.
pub(crate) fn parse_background_image_list(value: &str) -> Option<Vec<BackgroundLayer>> {
    split_top_level_commas(value)
        .into_iter()
        .map(|part| {
            let (image, gradient) = parse_background_image(part.trim())?;
            Some(BackgroundLayer {
                image,
                gradient,
                ..Default::default()
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    // Go TestParseBackgroundPosition*, TestParseBackgroundSize*.
    #[test]
    fn positions_and_sizes() {
        let pos = |v: &str| {
            parse_background_position(v).map(|p| (p.x.value, p.x.unit, p.y.value, p.y.unit))
        };
        use LengthUnit::*;
        assert_eq!(pos("center"), Some((50.0, Percent, 50.0, Percent)));
        assert_eq!(pos("RIGHT"), Some((100.0, Percent, 50.0, Percent)));
        assert_eq!(pos("bottom left"), Some((0.0, Percent, 100.0, Percent)));
        assert_eq!(pos("10px 20%"), Some((10.0, Px, 20.0, Percent)));
        assert_eq!(pos("left 5px"), Some((0.0, Percent, 5.0, Px)));
        assert_eq!(pos("left top 5px"), None);
        // CSS Values 4 §9.1: with two values and a length, the first is
        // horizontal and the second vertical; two keywords can swap.
        assert_eq!(pos("right 25%"), Some((100.0, Percent, 25.0, Percent)));
        assert_eq!(pos("10px Bottom"), Some((10.0, Px, 100.0, Percent)));
        assert_eq!(pos("center top"), Some((50.0, Percent, 0.0, Percent)));
        assert_eq!(pos("top center"), Some((50.0, Percent, 0.0, Percent)));
        assert_eq!(pos("top"), Some((50.0, Percent, 0.0, Percent)));
        assert_eq!(pos("5px"), Some((5.0, Px, 50.0, Percent)));
        assert_eq!(pos("top 5px"), None);
        assert_eq!(pos("5px left"), None);
        assert_eq!(pos("left right"), None);
        assert_eq!(pos("top bottom"), None);
        assert_eq!(pos("auto"), None);
        assert_eq!(pos(""), None);
        let size = |v: &str| parse_background_size(v).map(|s| (s.kind, s.w.unit, s.h.unit));
        assert_eq!(size("Cover"), Some((BackgroundSizeKind::Cover, Px, Px)));
        assert_eq!(size("10px"), Some((BackgroundSizeKind::Explicit, Px, Auto)));
        assert_eq!(
            size("auto 50%"),
            Some((BackgroundSizeKind::Explicit, Auto, Percent))
        );
        assert_eq!(size("cover 10px"), None);
    }

    // Go TestParseBackgroundImage*.
    #[test]
    fn images() {
        let image =
            |v: &str| parse_background_image(v).map(|(url, g)| (url.to_string(), g.is_some()));
        assert_eq!(image("NONE"), Some((String::new(), false)));
        assert_eq!(image("URL( 'a b.png' )"), Some(("a b.png".into(), false)));
        assert_eq!(
            image("linear-gradient(red, blue)"),
            Some((String::new(), true))
        );
        assert_eq!(image("url(x.png"), None);
        assert_eq!(image("red"), None);
        let layers =
            parse_background_image_list("url(a.png), none, linear-gradient(red, blue)").unwrap();
        assert_eq!(layers.len(), 3);
        assert!(layers[0].has_image() && !layers[1].has_image() && layers[2].has_image());
        assert!(parse_background_image_list("url(a.png), red").is_none());
    }
}
