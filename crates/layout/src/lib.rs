//! Laid-out pages: the positioned items that a layout engine (HTML, DOCX)
//! gives to the painter.
//!
//! Coordinates are in points, y down, from the top-left corner of the page.

mod image;
mod radii;

use std::sync::Arc;

use omnidoc_filtereffects::Function;
use omnidoc_font::Face;
pub use omnidoc_font::Runes;
use omnidoc_render::{Device, Matrix, Path, Rgba8};

pub use image::{DecodeImage, Image};
pub use radii::{append_rounded_rect, CornerRadii};

/// The pages of a document.
#[derive(Clone, Default)]
pub struct Pages {
    pub pages: Vec<Page>,
    /// The colour behind each page (the canvas); alpha 0 for none.
    pub canvas_background: Rgba8,
}

#[derive(Clone, Default)]
pub struct Page {
    pub width_pt: f64,
    pub height_pt: f64,
    pub items: Vec<Item>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BorderStyle {
    #[default]
    None,
    Solid,
    Dashed,
    Dotted,
    Double,
    Outset,
    Inset,
    Ridge,
    Groove,
}

/// CSS `object-fit`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ObjectFit {
    #[default]
    Fill,
    Contain,
    Cover,
    None,
    ScaleDown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EdgeSide {
    #[default]
    Top,
    Right,
    Bottom,
    Left,
}

/// One drawing primitive of a page, in paint order.
///
/// A push and its pop are in the same page: pagination splits fragments,
/// and each page flattens its own fragments. So a box that is split by a
/// page break has one pair on each page.
#[derive(Clone)]
pub enum Item {
    /// One positioned glyph.
    Glyph(GlyphItem),
    /// A filled rectangle: an underline, a border.
    Rule(RuleItem),
    /// A filled rectangle behind content. It is painted as a rule.
    Background(RuleItem),
    /// One styled border edge.
    Border(BorderItem),
    /// A raster image in a content box (`<img>`).
    Image(ImageItem),
    /// A CSS background image: positioned, tiled and clipped.
    BackgroundImage(Box<BackgroundImageItem>),
    /// Starts a clip to a rectangle (`overflow` that is not `visible`); the
    /// colour of the rule is not used. Items are clipped until the
    /// [`Item::ClipPop`].
    ClipPush(RuleItem),
    ClipPop,
    /// A vector scene (SVG) in a content box.
    Vector(VectorItem),
    /// Starts a CSS `transform`: the matrix, with its origin applied, in
    /// page space. A transform is a paint effect; the box keeps its space
    /// in the layout.
    TransformPush(Matrix),
    TransformPop,
    /// Starts an isolated group for a CSS `filter` box. The items up to the
    /// [`Item::FilterPop`] are composited into the group; the pop runs the
    /// filter chain on the pixels of the group.
    FilterPush(FilterItem),
    FilterPop,
    /// One CSS `box-shadow`. An outer shadow is before the background of
    /// its box; an inset shadow is between the background and the border.
    Shadow(ShadowItem),
}

/// One `box-shadow`. The rectangle is the shape of the shadow: the border
/// box for an outer shadow, the padding box for an inset shadow.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ShadowItem {
    pub x_pt: f64,
    pub y_pt: f64,
    pub w_pt: f64,
    pub h_pt: f64,
    pub offset_x: f64,
    pub offset_y: f64,
    /// Not negative.
    pub blur: f64,
    /// A negative spread makes the shadow smaller.
    pub spread: f64,
    pub color: Rgba8,
    pub inset: bool,
    /// The radii of the rectangle (the border box or the padding box) of a
    /// rounded box; `None` for square corners. (Boxed: an item is small.)
    pub radii: Option<Box<CornerRadii>>,
}

/// The standard deviation of the Gaussian blur of a `box-shadow` with the
/// given blur radius (CSS Backgrounds 3: half the radius).
pub fn shadow_sigma(blur_pt: f64) -> f64 {
    blur_pt / 2.0
}

/// A CSS filter chain and the border box of its element.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct FilterItem {
    pub funcs: Vec<Function>,
    /// The resolved colour of each `drop-shadow()` of `funcs`, in order.
    pub shadow_colors: Vec<Rgba8>,
    pub x_pt: f64,
    pub y_pt: f64,
    pub w_pt: f64,
    pub h_pt: f64,
}

impl FilterItem {
    /// Reports whether a function of the chain reads pixels around each
    /// pixel. Such a chain is an approximation at a page break.
    pub fn is_spatial(&self) -> bool {
        self.funcs.iter().any(Function::is_spatial)
    }
}

#[derive(Clone)]
pub struct GlyphItem {
    /// The outline in em units, y up; `None` for whitespace.
    pub outline: Option<Arc<Path>>,
    /// The pen origin on the baseline.
    pub x_pt: f64,
    pub y_pt: f64,
    /// The em size in points.
    pub size_pt: f64,
    pub color: Rgba8,
    /// The face and the glyph, for a backend that writes text (PDF) and
    /// for colour glyphs. `None` for a synthetic outline.
    pub face: Option<Arc<Face>>,
    pub gid: u16,
    pub runes: Runes,
    /// A rotation about the pen origin, in radians (vertical writing).
    pub rotate: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct RuleItem {
    pub x_pt: f64,
    pub y_pt: f64,
    pub w_pt: f64,
    pub h_pt: f64,
    pub color: Rgba8,
    pub radii: CornerRadii,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct BorderItem {
    pub x_pt: f64,
    pub y_pt: f64,
    pub w_pt: f64,
    pub h_pt: f64,
    pub color: Rgba8,
    pub style: BorderStyle,
    pub side: EdgeSide,
    /// Set for a box with rounded corners: the edge is one part of a ring.
    pub ring: Option<Box<BorderRing>>,
}

/// The border of a box with rounded corners: the outer and inner outlines,
/// and the four border widths.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct BorderRing {
    pub outer: CornerRadii,
    pub inner: CornerRadii,
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
    pub left: f64,
}

#[derive(Clone)]
pub struct ImageItem {
    pub img: Arc<Image>,
    pub x_pt: f64,
    pub y_pt: f64,
    pub w_pt: f64,
    pub h_pt: f64,
    pub fit: ObjectFit,
    /// `object-position`: the image is at a fraction (`pos_x`, `pos_y`) of
    /// the free space of the box, plus a length in points (`pos_x_px`,
    /// `pos_y_px`).
    pub pos_x: f64,
    pub pos_y: f64,
    pub pos_x_px: f64,
    pub pos_y_px: f64,
}

/// CSS `background-size`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum BgSizeKind {
    #[default]
    Auto,
    Cover,
    Contain,
    /// Pixels for each axis; `None` is `auto` for that axis.
    Explicit {
        w: Option<f64>,
        h: Option<f64>,
    },
}

/// The natural dimensions and the natural aspect ratio of an image (CSS
/// Images 3 §5.1), each if it has one. A raster image has all three; an
/// SVG image can have any of them; a gradient has none.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct NaturalSize {
    pub w: Option<f64>,
    pub h: Option<f64>,
    /// Width divided by height.
    pub ratio: Option<f64>,
}

impl NaturalSize {
    /// A source with a width and a height, above 0.
    pub fn fixed(w: f64, h: f64) -> NaturalSize {
        NaturalSize {
            w: Some(w),
            h: Some(h),
            ratio: Some(w / h),
        }
    }

    /// The concrete size in a default size `(dw, dh)` when the specified
    /// size gives `w`, `h` or neither (CSS Images 3 §5.3.2): an axis that is
    /// not given comes from the ratio, then from the natural size, then
    /// from the default size. With neither, an object with only a ratio
    /// is contained in the default size.
    pub fn concrete(&self, w: Option<f64>, h: Option<f64>, (dw, dh): (f64, f64)) -> (f64, f64) {
        match (w, h, self.ratio) {
            (Some(w), Some(h), _) => (w, h),
            (Some(w), None, Some(r)) => (w, w / r),
            (Some(w), None, None) => (w, self.h.unwrap_or(dh)),
            (None, Some(h), Some(r)) => (h * r, h),
            (None, Some(h), None) => (self.w.unwrap_or(dw), h),
            (None, None, _) => match (self.w, self.h, self.ratio) {
                (Some(w), Some(h), _) => (w, h),
                (Some(w), None, r) => (w, r.map_or(dh, |r| w / r)),
                (None, Some(h), r) => (r.map_or(dw, |r| h * r), h),
                (None, None, Some(r)) => contain(r, dw, dh),
                (None, None, None) => (dw, dh),
            },
        }
    }
}

/// The largest box of ratio `r` (width / height) in `w`×`h`.
fn contain(r: f64, w: f64, h: f64) -> (f64, f64) {
    if w / h > r {
        (h * r, h)
    } else {
        (w, w / r)
    }
}

/// The smallest box of ratio `r` (width / height) that covers `w`×`h`.
fn cover(r: f64, w: f64, h: f64) -> (f64, f64) {
    if w / h > r {
        (w, w / r)
    } else {
        (h * r, h)
    }
}

/// A CSS background image. One of `img`, `scene` and `gradient` is set.
#[derive(Clone, Default)]
pub struct BackgroundImageItem {
    pub img: Option<Arc<Image>>,
    /// A vector image (SVG), with its size.
    pub scene: Option<Arc<dyn VectorScene>>,
    pub scene_w: f64,
    pub scene_h: f64,
    pub gradient: Option<Box<BackgroundGradient>>,
    /// The natural size of the source in pixels.
    pub natural: NaturalSize,
    /// The positioning area (`background-origin`).
    pub origin_x: f64,
    pub origin_y: f64,
    pub origin_w: f64,
    pub origin_h: f64,
    /// The painting area (`background-clip`).
    pub clip_x: f64,
    pub clip_y: f64,
    pub clip_w: f64,
    pub clip_h: f64,
    pub size_kind: BgSizeKind,
    /// The position on each axis: a fraction of the free space plus pixels
    /// (`right 10px` is the fraction 1 and −10 pixels).
    pub pos_x_frac: f64,
    pub pos_y_frac: f64,
    pub pos_x_px: f64,
    pub pos_y_px: f64,
    pub repeat_x: TileRepeat,
    pub repeat_y: TileRepeat,
}

/// How a background image repeats on one axis (CSS Backgrounds 3 §2.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TileRepeat {
    #[default]
    Repeat,
    /// As many whole tiles as fit in the positioning area, with equal
    /// space between them; the first and the last touch its edges.
    Space,
    /// The tile is scaled so that a whole number of tiles fills the
    /// positioning area.
    Round,
    NoRepeat,
}

impl BackgroundImageItem {
    /// The size of one tile, after `round` (CSS Backgrounds 3 §3.9). (0, 0)
    /// if the source has no size.
    pub fn tile_size(&self) -> (f64, f64) {
        let (mut tw, mut th) = self.sized_tile();
        if tw <= 0.0 || th <= 0.0 {
            return (tw, th);
        }
        // A whole number of tiles, at least one, fills the area.
        let round = |tile: f64, area: f64| {
            if area <= 0.0 {
                return tile;
            }
            area / (area / tile).round().max(1.0)
        };
        let (rx, ry) = (
            self.repeat_x == TileRepeat::Round,
            self.repeat_y == TileRepeat::Round,
        );
        let (w0, h0) = (tw, th);
        if rx {
            tw = round(tw, self.origin_w);
        }
        if ry {
            th = round(th, self.origin_h);
        }
        // With `round` on one axis and an auto size on the other, the other
        // axis keeps the ratio.
        let (auto_w, auto_h) = match self.size_kind {
            BgSizeKind::Auto => (true, true),
            BgSizeKind::Explicit { w, h } => (w.is_none(), h.is_none()),
            BgSizeKind::Cover | BgSizeKind::Contain => (false, false),
        };
        if rx && !ry && auto_h {
            th = h0 * tw / w0;
        } else if ry && !rx && auto_w {
            tw = w0 * th / h0;
        }
        (tw, th)
    }

    /// The size of one tile from `background-size`; the default size is
    /// the positioning area (CSS Backgrounds 3 §3.9). (0, 0) for an empty
    /// tile.
    fn sized_tile(&self) -> (f64, f64) {
        let area = (self.origin_w, self.origin_h);
        let n = &self.natural;
        let (w, h) = match (self.size_kind, n.ratio) {
            (BgSizeKind::Cover, Some(r)) => cover(r, area.0, area.1),
            (BgSizeKind::Contain, Some(r)) => contain(r, area.0, area.1),
            (BgSizeKind::Cover | BgSizeKind::Contain, None) => area,
            (BgSizeKind::Explicit { w, h }, _) => n.concrete(w, h, area),
            (BgSizeKind::Auto, _) => n.concrete(None, None, area),
        };
        // A size of 0 or less is empty; a NaN size stays.
        if w <= 0.0 || h <= 0.0 {
            return (0.0, 0.0);
        }
        (w, h)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GradientKind {
    #[default]
    Linear,
    Radial,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct GradientStop {
    /// A fraction of the gradient line.
    pub pos: f64,
    pub color: Rgba8,
}

/// A CSS gradient with its geometry resolved for one tile, in tile space.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct BackgroundGradient {
    pub kind: GradientKind,
    /// Linear: the gradient line.
    pub x0: f64,
    pub y0: f64,
    pub x1: f64,
    pub y1: f64,
    /// Radial: the centre and the radii.
    pub cx: f64,
    pub cy: f64,
    pub rx: f64,
    pub ry: f64,
    pub stops: Vec<GradientStop>,
    pub repeating: bool,
}

impl BackgroundGradient {
    /// Changes the geometry so that the fractions `lo` and `hi` of the old
    /// gradient line are 0 and 1 of the new one: for a repeating gradient
    /// whose stops do not cover 0 to 1. For a radial gradient the radii
    /// are scaled by `hi`.
    pub fn reparameterize(&mut self, lo: f64, hi: f64) {
        match self.kind {
            GradientKind::Radial => {
                if hi != 0.0 {
                    self.rx *= hi;
                    self.ry *= hi;
                }
            }
            GradientKind::Linear => {
                let (dx, dy) = (self.x1 - self.x0, self.y1 - self.y0);
                let (x0, y0) = (self.x0 + dx * lo, self.y0 + dy * lo);
                (self.x1, self.y1) = (self.x0 + dx * hi, self.y0 + dy * hi);
                (self.x0, self.y0) = (x0, y0);
            }
        }
    }
}

/// A vector image that can draw itself on a device.
pub trait VectorScene: Send + Sync {
    /// Draws the scene with `ctm` from scene units to device pixels.
    fn draw_vector(&self, dev: &mut dyn Device, ctm: Matrix);
}

#[derive(Clone)]
pub struct VectorItem {
    pub scene: Arc<dyn VectorScene>,
    pub x_pt: f64,
    pub y_pt: f64,
    pub w_pt: f64,
    pub h_pt: f64,
}

#[cfg(test)]
mod tests {
    use super::*;

    // CSS Backgrounds 3 §3.9: with `round`, a whole number of tiles fills
    // the area; with `round` on one axis and an auto size on the other,
    // that axis keeps the ratio.
    #[test]
    fn round_tiles() {
        let item = |repeat_x, repeat_y, size_kind| BackgroundImageItem {
            natural: NaturalSize::fixed(30.0, 20.0),
            origin_w: 100.0,
            origin_h: 45.0,
            size_kind,
            repeat_x,
            repeat_y,
            ..Default::default()
        };
        use TileRepeat::{Repeat, Round};
        let auto = BgSizeKind::Auto;
        assert_eq!(item(Round, Round, auto).tile_size(), (100.0 / 3.0, 22.5));
        let (w, h) = item(Round, Repeat, auto).tile_size();
        assert_eq!(w, 100.0 / 3.0);
        assert!((h - 200.0 / 9.0).abs() < 1e-9, "{h}");
        let explicit = BgSizeKind::Explicit {
            w: Some(30.0),
            h: Some(20.0),
        };
        assert_eq!(
            item(Round, Repeat, explicit).tile_size(),
            (100.0 / 3.0, 20.0)
        );
        // An `auto` height keeps the ratio of the source.
        let auto_h = BgSizeKind::Explicit {
            w: Some(60.0),
            h: None,
        };
        assert_eq!(item(Repeat, Repeat, auto_h).tile_size(), (60.0, 40.0));
        assert_eq!(item(Repeat, Repeat, auto).tile_size(), (30.0, 20.0));
    }

    // Rule `bg-natural-size`: CSS Images 3 §5.3.2, CSS Backgrounds 3 §3.9:
    // an image with no natural width or height (an SVG image with no
    // `width` and `height`) takes them from the ratio, else from the
    // positioning area.
    #[test]
    fn missing_natural_sizes_come_from_the_area() {
        let item = |natural, size_kind| {
            BackgroundImageItem {
                natural,
                origin_w: 768.0,
                origin_h: 256.0,
                size_kind,
                repeat_x: TileRepeat::NoRepeat,
                repeat_y: TileRepeat::NoRepeat,
                ..Default::default()
            }
            .tile_size()
        };
        let none = NaturalSize::default();
        let w8 = NaturalSize {
            w: Some(8.0),
            ..Default::default()
        };
        let ratio = NaturalSize {
            ratio: Some(2.0),
            ..Default::default()
        };
        let auto = BgSizeKind::Auto;
        let w12 = BgSizeKind::Explicit {
            w: Some(12.0),
            h: None,
        };
        let h32 = BgSizeKind::Explicit {
            w: None,
            h: Some(32.0),
        };
        assert_eq!(item(none, auto), (768.0, 256.0));
        assert_eq!(item(none, w12), (12.0, 256.0));
        assert_eq!(item(w8, auto), (8.0, 256.0));
        assert_eq!(item(w8, h32), (8.0, 32.0));
        assert_eq!(item(ratio, auto), (512.0, 256.0));
        assert_eq!(item(ratio, h32), (64.0, 32.0));
        assert_eq!(item(none, BgSizeKind::Contain), (768.0, 256.0));
        assert_eq!(item(ratio, BgSizeKind::Cover), (768.0, 384.0));
    }

    #[test]
    fn runes() {
        assert_eq!("".chars().collect::<Runes>(), Runes::None);
        assert_eq!("a".chars().collect::<Runes>(), Runes::One('a'));
        assert_eq!("ffi".chars().collect::<Runes>().as_slice(), ['f', 'f', 'i']);
        // An item is small: a page has thousands.
        assert!(
            std::mem::size_of::<Item>() <= 112,
            "{}",
            std::mem::size_of::<Item>()
        );
    }

    #[test]
    fn filters_and_shadows() {
        let mut f = FilterItem {
            funcs: vec![Function::Sepia(1.0)],
            ..Default::default()
        };
        assert!(!f.is_spatial());
        f.funcs.push(Function::Blur(2.0));
        assert!(f.is_spatial());
        assert_eq!(shadow_sigma(8.0), 4.0);
    }
}
