//! Background values. Port of Go `background.go`.

use omnidoc_gostd::{equal_fold, to_lower};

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

/// One or two components: keywords (`left`, `center`, …) and lengths. A
/// keyword for an axis sets that axis; the other components fill x, then y.
pub(crate) fn parse_background_position(value: &str) -> Option<BackgroundPos> {
    let comps = split_components(value);
    if comps.is_empty() || comps.len() > 2 {
        return None;
    }
    let lower: Vec<String> = comps.iter().map(|c| to_lower(c)).collect();
    let mut pos = BackgroundPos {
        x: Length::percent(50.0),
        y: Length::percent(50.0),
    };
    let (mut x_set, mut y_set) = (false, false);
    for c in &lower {
        match c.as_str() {
            "left" => (pos.x, x_set) = (Length::percent(0.0), true),
            "right" => (pos.x, x_set) = (Length::percent(100.0), true),
            "top" => (pos.y, y_set) = (Length::percent(0.0), true),
            "bottom" => (pos.y, y_set) = (Length::percent(100.0), true),
            _ => {}
        }
    }
    for (c, original) in lower.iter().zip(&comps) {
        match c.as_str() {
            "left" | "right" | "top" | "bottom" => {}
            // `center` is 50 %, which the axis has already.
            "center" if !x_set => x_set = true,
            "center" => y_set = true,
            _ => {
                let l = first_length(original).filter(|l| l.unit != LengthUnit::Auto)?;
                if !x_set {
                    (pos.x, x_set) = (l, true);
                } else if !y_set {
                    (pos.y, y_set) = (l, true);
                } else {
                    return None;
                }
            }
        }
    }
    Some(pos)
}

pub(crate) fn parse_background_size(value: &str) -> Option<BackgroundSize> {
    let comps = split_components(value);
    if comps.is_empty() || comps.len() > 2 {
        return None;
    }
    if let [one] = comps.as_slice() {
        match to_lower(one).as_str() {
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
    if v.is_empty() || equal_fold(v, "none") {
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
        &to_lower(v.trim()),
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
        assert_eq!(pos("top 5px"), Some((5.0, Px, 0.0, Percent)));
        assert_eq!(pos("left 5px"), Some((0.0, Percent, 5.0, Px)));
        assert_eq!(pos("left right"), Some((100.0, Percent, 50.0, Percent)));
        assert_eq!(pos("left top 5px"), None);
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
