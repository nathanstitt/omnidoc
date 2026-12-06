//! Background values. Port of Go `background.go`.

use crate::gradient::{parse_gradient, Gradient};
use crate::text::{shared, Text};
use crate::util::{has_fold_prefix, split_components, split_top_level_commas, take_func, unquote};
use crate::value::{first_length, Length, LengthUnit};

/// A position in a box. A percentage is of the free space on the axis. An
/// axis with `*_from_end` is an offset from the right or bottom edge
/// (`right 10px`); a percentage is never from the end (`right 10%` is
/// 90 %).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct BackgroundPos {
    pub x: Length,
    pub y: Length,
    pub x_from_end: bool,
    pub y_from_end: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum BackgroundSizeKind {
    #[default]
    Auto,
    Cover,
    Contain,
    /// `w` and `h` are set; each can be `auto`.
    Explicit,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct BackgroundSize {
    pub kind: BackgroundSizeKind,
    pub w: Length,
    pub h: Length,
}

/// How a background image repeats on one axis (CSS Backgrounds 3 §2.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum RepeatKind {
    #[default]
    Repeat,
    Space,
    Round,
    NoRepeat,
}

/// A `<repeat-style>`: the repeat of each axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct BackgroundRepeat {
    pub x: RepeatKind,
    pub y: RepeatKind,
}

impl RepeatKind {
    fn parse(keyword: &str) -> Option<RepeatKind> {
        Some(match keyword.to_ascii_lowercase().as_str() {
            "repeat" => RepeatKind::Repeat,
            "space" => RepeatKind::Space,
            "round" => RepeatKind::Round,
            "no-repeat" => RepeatKind::NoRepeat,
            _ => return None,
        })
    }
}

/// A `<repeat-style>` (CSS Backgrounds 3 §2.4): `repeat-x`, `repeat-y`, or
/// one or two of `repeat | space | round | no-repeat` (one value is for
/// both axes); keywords in ASCII case. `None` if it is not valid.
pub(crate) fn parse_repeat_style(comps: &[&str]) -> Option<BackgroundRepeat> {
    use RepeatKind::{NoRepeat, Repeat};
    let (x, y) = match comps {
        [one] if one.eq_ignore_ascii_case("repeat-x") => (Repeat, NoRepeat),
        [one] if one.eq_ignore_ascii_case("repeat-y") => (NoRepeat, Repeat),
        [one] => {
            let k = RepeatKind::parse(one)?;
            (k, k)
        }
        [x, y] => (RepeatKind::parse(x)?, RepeatKind::parse(y)?),
        _ => return None,
    };
    Some(BackgroundRepeat { x, y })
}

/// Reports whether a component can start or end a `<repeat-style>`.
pub(crate) fn is_repeat_component(comp: &str) -> bool {
    RepeatKind::parse(comp).is_some()
        || comp.eq_ignore_ascii_case("repeat-x")
        || comp.eq_ignore_ascii_case("repeat-y")
}

/// The image of one layer of a background: an item of the
/// `background-image` list. The other values of the layer are in the lists
/// of the other longhands ([`layer_value`]).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct BackgroundLayer {
    /// The `url()` reference; empty if the layer has none.
    pub image: Text,
    pub gradient: Option<Box<Gradient>>,
}

impl BackgroundLayer {
    pub fn has_image(&self) -> bool {
        !self.image.is_empty() || self.gradient.is_some()
    }
}

/// The comma list of a background longhand (`background-repeat`,
/// `background-position`, …): one value for each layer, shared by the
/// styles that inherit or copy it.
pub type BgList<T> = std::sync::Arc<[T]>;

/// The value of a background longhand for layer `i`. The list of images
/// gives the number of layers; a shorter list of another longhand repeats
/// (CSS Backgrounds 3 §2.2). `None` for an empty list.
pub fn layer_value<T>(list: &[T], i: usize) -> Option<&T> {
    (!list.is_empty()).then(|| &list[i % list.len()])
}

/// A comma list of a background longhand, with `item` for each value; `None`
/// if a value is not valid.
pub(crate) fn parse_bg_list<T>(value: &str, item: impl Fn(&str) -> Option<T>) -> Option<BgList<T>> {
    split_top_level_commas(value)
        .into_iter()
        .map(|part| item(part.trim()))
        .collect()
}

/// The initial position: `0% 0%`.
pub(crate) const INITIAL_POSITION: BackgroundPos = BackgroundPos {
    x: Length::percent(0.0),
    y: Length::percent(0.0),
    x_from_end: false,
    y_from_end: false,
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

/// A `<bg-position>` (CSS Backgrounds 3 §3.6): a `<position>`, or three
/// components (`left 10px top`).
pub(crate) fn parse_background_position(value: &str) -> Option<BackgroundPos> {
    parse_position_parts(value, true)
}

/// A `<position>` (CSS Values 4 §9.1) of one, two or four components. One
/// keyword sets its axis, and the other axis is `center`; one length is x.
/// Of two components, the first is horizontal and the second vertical; two
/// keywords can be in the other order (`top left`). Four components are
/// two edges, each with its offset, in any order (`right 10px bottom 20px`).
pub(crate) fn parse_position(value: &str) -> Option<BackgroundPos> {
    parse_position_parts(value, false)
}

fn parse_position_parts(value: &str, three: bool) -> Option<BackgroundPos> {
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
        [_, _, _] if three => return edge_offsets(&parts),
        [_, _, _, _] => return edge_offsets(&parts),
        _ => return None,
    };
    Some(BackgroundPos {
        x,
        y,
        ..Default::default()
    })
}

/// The three and four component forms: two groups in any order, each
/// `center` or an edge keyword with an optional offset (`[ center | [ left
/// | right ] <length-percentage>? ] && [ center | [ top | bottom ]
/// <length-percentage>? ]`). Four components give each edge its offset.
fn edge_offsets(parts: &[PositionPart]) -> Option<BackgroundPos> {
    // Each group: its edge (`None` for `center`), and the offset.
    let mut groups = Vec::new();
    let mut i = 0;
    while let Some(keyword) = parts.get(i) {
        let edge = keyword.edge();
        let offset = match (keyword, parts.get(i + 1)) {
            (PositionPart::Length(_), _) => return None,
            (_, Some(PositionPart::Length(l))) if edge.is_some() => Some(*l),
            _ => None,
        };
        i += 1 + usize::from(offset.is_some());
        groups.push((edge, offset));
    }
    let [a, b] = groups.as_slice() else {
        return None;
    };
    // A `center` group is on the axis that the other group does not have.
    let (x, y) = match (a.0.map(|e| e.axis), b.0.map(|e| e.axis)) {
        (Some(Axis::X), None | Some(Axis::Y)) | (None, Some(Axis::Y)) => (a, b),
        (Some(Axis::Y), None | Some(Axis::X)) | (None, Some(Axis::X)) => (b, a),
        _ => return None,
    };
    let (x, x_from_end) = offset_from_edge(x.0, x.1);
    let (y, y_from_end) = offset_from_edge(y.0, y.1);
    Some(BackgroundPos {
        x,
        y,
        x_from_end,
        y_from_end,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Axis {
    X,
    Y,
}

/// An edge keyword: its axis, and whether it is the end edge (`right`,
/// `bottom`).
#[derive(Debug, Clone, Copy)]
struct Edge {
    axis: Axis,
    end: bool,
}

impl PositionPart {
    /// The edge of `left`, `right`, `top` and `bottom`.
    fn edge(&self) -> Option<Edge> {
        let (axis, end) = match self {
            PositionPart::Left => (Axis::X, false),
            PositionPart::Right => (Axis::X, true),
            PositionPart::Top => (Axis::Y, false),
            PositionPart::Bottom => (Axis::Y, true),
            _ => return None,
        };
        Some(Edge { axis, end })
    }
}

/// One axis of an edge group (`None` for `center`), and whether it is from
/// the end edge. A percentage from the end edge is the percentage from the
/// start edge; a length from it stays from the end.
fn offset_from_edge(edge: Option<Edge>, offset: Option<Length>) -> (Length, bool) {
    let Some(edge) = edge else {
        return (Length::percent(50.0), false);
    };
    match (offset, edge.end) {
        (None, false) => (Length::percent(0.0), false),
        (None, true) => (Length::percent(100.0), false),
        (Some(l), false) => (l, false),
        (Some(l), true) if l.unit == LengthUnit::Percent => {
            (Length::percent(100.0 - l.value), false)
        }
        (Some(l), true) => (l, true),
    }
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
            return Some((shared(&unquote(url.trim())), None));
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
            Some(BackgroundLayer { image, gradient })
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
        // CSS Values 4 §9.1 and Backgrounds 3 §3.6: of three or four
        // components, each offset follows an edge keyword, in two groups in
        // any order. An offset from the right or bottom edge is kept as such;
        // a percentage one is the percentage from the other edge.
        let end = |v: &str| {
            parse_background_position(v).map(|p| {
                (
                    (p.x.value, p.x.unit, p.x_from_end),
                    (p.y.value, p.y.unit, p.y_from_end),
                )
            })
        };
        assert_eq!(
            end("right 10px bottom 20px"),
            Some(((10.0, Px, true), (20.0, Px, true)))
        );
        assert_eq!(
            end("bottom 20% RIGHT 10px"),
            Some(((10.0, Px, true), (80.0, Percent, false)))
        );
        assert_eq!(
            end("left 10px top"),
            Some(((10.0, Px, false), (0.0, Percent, false)))
        );
        assert_eq!(
            end("center bottom 5px"),
            Some(((50.0, Percent, false), (5.0, Px, true)))
        );
        assert_eq!(
            end("left top 5px"),
            Some(((0.0, Percent, false), (5.0, Px, false)))
        );
        for bad in [
            "center 10px top",
            "10px left top",
            "left 10px right 5px",
            "top 1px bottom 2px",
            "left 10px top 5px 1px",
            "left 1px 2px",
            "center top center",
        ] {
            assert_eq!(pos(bad), None, "{bad}");
        }
        // The three-component form is of `<bg-position>` only.
        assert_eq!(
            parse_position("right 10px bottom 20%").map(|p| (p.x_from_end, p.y.value)),
            Some((true, 80.0))
        );
        assert_eq!(parse_position("left 10px top"), None);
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
