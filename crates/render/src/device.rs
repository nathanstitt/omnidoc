use std::any::Any;
use std::sync::Arc;

use crate::{BlendMode, FillPaint, FillRule, Matrix, Path, Rgba8, StrokePaint};

/// The backend-agnostic drawing target that every frontend drives: the PDF
/// content interpreter, the reflow paint layer and the SVG painter.
///
/// All geometry is already in device space (origin top-left, y down); the
/// caller applies the CTM first.
///
/// # Contract
///
/// - Methods must accept degenerate input (empty paths, zero-area images) and
///   must not panic.
/// - `begin_group`/`end_group` calls nest, and nest consistently with
///   `save`/`restore`: a `restore` must not pop past the save depth of an open
///   group. A backend clamps such a `restore`; it does not panic.
/// - An `end_group` or `restore` with no matching open call is a no-op.
/// - A backend that cannot composite offscreen groups treats
///   `begin_group`/`end_group` as pass-through. It must not drop the content.
///
/// # Types at the boundary
///
/// - Blend modes are a [`BlendMode`], parsed one time at the boundary.
/// - A shader describes its shading through the provided method
///   [`Shader::describe`].
/// - No group mask is `None`. A mask is an `Arc` so that a backend can
///   recognize a mask that it built by identity (`Arc::ptr_eq`), as `pdfwrite`
///   does for its soft-mask fast path.
/// - An image is a [`Pixmap`] (RGBA8). Other pixel layouts (gray, CMYK,
///   encoded passthrough) are not modelled yet.
pub trait Device {
    /// The device dimensions in pixels.
    fn size(&self) -> (u32, u32);

    /// Paints the interior of `path`, intersected with the current clip.
    fn fill(&mut self, path: &Path, paint: &FillPaint);

    /// Paints the outline of `path`, intersected with the current clip.
    fn stroke(&mut self, path: &Path, paint: &StrokePaint);

    /// Draws `img`. `ctm` maps the unit square `[0,1]×[0,1]` into device space
    /// (PDF image space: y up, the top row of the image at `v = 1`). `alpha`
    /// in `[0,1]` is the constant opacity.
    fn draw_image(&mut self, img: &Pixmap, ctm: Matrix, alpha: f64, blend: BlendMode);

    /// Fills one glyph outline (device space, nonzero rule).
    fn fill_glyph(&mut self, outline: &Path, color: Rgba8, blend: BlendMode);

    /// Paints one shaped glyph. A raster backend fills the outline of
    /// `g.face` for `g.gid` through `g.transform` and can ignore `g.chars` and
    /// `g.advance`; a text-emitting backend uses them.
    fn draw_glyph(&mut self, g: &GlyphRef<'_>);

    /// Records a glyph that the caller painted in other ways (as colour
    /// layers or as an image), so that a text-emitting backend can write
    /// it as text that is not seen: the text of an emoji then extracts.
    /// It paints nothing. The default does nothing.
    fn draw_hidden_glyph(&mut self, g: &GlyphRef<'_>) {
        let _ = g;
    }

    /// Draws the image of a glyph (a colour bitmap), placed by `place`:
    /// the image of `decode` maps through its own `local` matrix and then
    /// `place`. `key` names the image: a backend may keep the image that
    /// `decode` gives for a key, and not call `decode` again for it. The
    /// default decodes it each time. False if there is no image.
    fn draw_glyph_image(
        &mut self,
        key: GlyphImageKey,
        place: Matrix,
        decode: &mut dyn FnMut() -> Option<GlyphImage>,
    ) -> bool {
        let _ = key;
        let Some(gi) = decode() else {
            return false;
        };
        self.draw_image(&gi.img, gi.local.then(place), 1.0, BlendMode::Normal);
        true
    }

    /// Fills the active clip region (the full device if there is no clip)
    /// with `shader`. The device maps each pixel center through the inverse of
    /// `ctm` into shading space and calls [`Shader::color_at`]; a pixel where
    /// it returns `None` is not touched.
    fn fill_shading(&mut self, shader: &dyn Shader, ctm: Matrix, blend: BlendMode);

    /// Intersects the current clip with `path`.
    fn push_clip(&mut self, path: &Path, rule: FillRule);

    /// Starts an isolated offscreen group. Paint calls until the matching
    /// [`Device::end_group`] composite against transparent black, not against
    /// the content that is already painted.
    ///
    /// The arguments say how the group composites when it closes. They are
    /// given when the group starts, so that a backend can open a native
    /// layer; the caller builds the masks before it paints the content.
    /// `alpha` in `[0,1]` scales the group coverage. `clip_mask` (a flattened
    /// clip-path union from [`Device::build_clip_mask`]) and `soft_mask` (a
    /// rendered mask from [`Device::build_luminance_mask`]) are two separate,
    /// optional per-pixel restrictions. If the two are present, their product
    /// applies. They are not combined by the caller, because a vector backend
    /// writes them as two different constructs.
    fn begin_group(
        &mut self,
        alpha: f64,
        blend: BlendMode,
        clip_mask: Option<&GroupMask>,
        soft_mask: Option<&GroupMask>,
    );

    /// Closes the most recent open group and composites its result onto the
    /// surface that was active before it, as its [`Device::begin_group`]
    /// said.
    fn end_group(&mut self);

    /// Pushes the clip state.
    fn save(&mut self);

    /// Pops the clip state.
    fn restore(&mut self);

    /// Rasterizes the UNION of `paths` (each with its own fill rule) into one
    /// mask. An empty slice gives a mask that covers nothing; it does not give
    /// "no restriction". (`push_clip` only intersects, so a clip-path with
    /// more than one child needs this.)
    fn build_clip_mask(&mut self, paths: &[MaskPath<'_>]) -> GroupMask;

    /// Renders the content of `paint` into a transparent scratch surface of
    /// `size` and converts it to a mask.
    ///
    /// `alpha_only = false` (luminance) uses the Rec. 709 luminance of the
    /// sRGB color (`0.2126 R + 0.7152 G + 0.0722 B`) multiplied by the pixel
    /// alpha. `alpha_only = true` uses the pixel alpha.
    ///
    /// `paint` gets a device to draw into, which is not necessarily `self`.
    /// A backend that cannot rasterize returns `None`, which the caller
    /// treats as "no mask".
    fn build_luminance_mask(
        &mut self,
        size: (u32, u32),
        alpha_only: bool,
        paint: &mut dyn FnMut(&mut dyn Device),
    ) -> Option<GroupMask>;

    /// Renders the content of `paint` into a transparent surface of `size`
    /// and returns its pixels (premultiplied), or `None` if this backend
    /// cannot rasterize. On `None` the caller renders the source unfiltered;
    /// it does not drop it.
    fn render_offscreen(
        &mut self,
        size: (u32, u32),
        paint: &mut dyn FnMut(&mut dyn Device),
    ) -> Option<Pixmap>;
}

/// One child shape of a clip-path union, with the fill rule that applies to
/// it alone.
#[derive(Debug, Clone, Copy)]
pub struct MaskPath<'a> {
    pub path: &'a Path,
    pub rule: FillRule,
}

/// An integer rectangle in device pixels; `max` is exclusive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub struct IRect {
    pub min_x: i32,
    pub min_y: i32,
    pub max_x: i32,
    pub max_y: i32,
}

impl IRect {
    pub fn width(&self) -> u32 {
        (self.max_x - self.min_x).max(0) as u32
    }

    pub fn height(&self) -> u32 {
        (self.max_y - self.min_y).max(0) as u32
    }

    pub fn is_empty(&self) -> bool {
        self.max_x <= self.min_x || self.max_y <= self.min_y
    }
}

/// A per-pixel alpha multiplier over a region of the device. 255 is full
/// coverage. A pixel outside `rect` has zero
/// coverage.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AlphaMask {
    pub rect: IRect,
    /// Row-major coverage, `rect.width() * rect.height()` bytes.
    pub data: Vec<u8>,
}

impl AlphaMask {
    /// A mask that covers nothing.
    pub fn empty() -> Self {
        Self::default()
    }

    /// A zero-filled mask over `rect`.
    pub fn new(rect: IRect) -> Self {
        let data = vec![0; rect.width() as usize * rect.height() as usize];
        Self { rect, data }
    }

    /// The coverage at a device pixel; 0 outside `rect`.
    pub fn alpha_at(&self, x: i32, y: i32) -> u8 {
        let r = &self.rect;
        if x < r.min_x || x >= r.max_x || y < r.min_y || y >= r.max_y {
            return 0;
        }
        let i = (y - r.min_y) as usize * r.width() as usize + (x - r.min_x) as usize;
        self.data.get(i).copied().unwrap_or(0)
    }
}

/// The mask that [`Device::begin_group`] gives to a group. See [`AlphaMask`].
pub type GroupMask = Arc<AlphaMask>;

/// How the alpha of a [`Pixmap`] is stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub enum AlphaKind {
    #[default]
    Straight,
    Premultiplied,
}

/// An RGBA8 image, row-major, 4 bytes for each pixel.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Pixmap {
    pub width: u32,
    pub height: u32,
    pub alpha: AlphaKind,
    pub data: Vec<u8>,
}

impl Pixmap {
    /// A transparent image.
    pub fn new(width: u32, height: u32, alpha: AlphaKind) -> Self {
        Self {
            width,
            height,
            alpha,
            data: vec![0; width as usize * height as usize * 4],
        }
    }
}

/// The image of a glyph at a size: the same key gives the same image.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct GlyphImageKey {
    /// The address of the face. It names the face only while the face
    /// lives, so a backend keeps such keys for one document at most.
    pub face: usize,
    pub gid: u16,
    /// The bits of the font size, which selects the strike.
    pub size_bits: u64,
}

/// A decoded glyph image and the matrix that maps the unit square to its
/// place relative to the pen.
#[derive(Debug, Clone)]
pub struct GlyphImage {
    pub img: Pixmap,
    pub local: Matrix,
}

/// One shaped glyph. It has sufficient identity for a rasterizer (face + gid
/// outline), a PDF writer (face + gid subset, `chars` for ToUnicode) and text
/// extraction (`chars` + `transform` + `advance`).
#[derive(Clone, Copy)]
pub struct GlyphRef<'a> {
    pub face: &'a dyn GlyphFace,
    pub gid: u16,
    /// The source characters that this glyph represents (the cluster).
    pub chars: &'a [char],
    /// Em space (y up, 1 em = 1 unit) to device space.
    pub transform: Matrix,
    /// Horizontal advance in device units.
    pub advance: f64,
    pub color: Rgba8,
    pub blend: BlendMode,
}

/// The view of a font face that a [`Device`] needs. A backend that needs more
/// than the outline (a PDF writer needs the font program) downcasts through
/// [`GlyphFace::as_any`].
pub trait GlyphFace {
    /// The outline of `gid` in em units (y up), or `None` if it is empty or
    /// missing.
    fn outline(&self, gid: u16) -> Option<Path>;

    /// [`GlyphFace::outline`] as a shared value. A face that keeps the
    /// outline of each glyph gives the same `Arc` for each call, so that a
    /// device can know a glyph again by the address of its outline. The
    /// default makes a new `Arc` for each call.
    fn outline_shared(&self, gid: u16) -> Option<Arc<Path>> {
        self.outline(gid).map(Arc::new)
    }

    fn as_any(&self) -> &dyn Any;
}

/// Maps a point in shading (user) space to the color painted there.
///
/// A shader is `Sync`: a raster backend samples the rows of a large shading
/// on more than one thread.
pub trait Shader: Send + Sync {
    /// The color at a point, or `None` if the point is outside the shading
    /// and the shading does not extend (the backdrop stays).
    fn color_at(&self, user_x: f64, user_y: f64) -> Option<Rgba8>;

    /// A description of the geometry, ramp and spread, from which a vector
    /// backend can write a native shading. This is an optimization only:
    /// `None` (the default) makes the backend sample [`Shader::color_at`].
    ///
    /// A shader that wraps another shader must forward this method and adjust
    /// the result; if it does not, the description is lost.
    fn describe(&self) -> Option<ShadingDesc> {
        None
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ShadingKind {
    /// A linear gradient between two endpoints.
    Axial,
    /// A gradient between a focal circle and an outer circle.
    Radial,
}

/// What a gradient does outside its `[0,1]` parameter range.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub enum SpreadMode {
    /// Clamp to the nearest end color. The only mode that PDF `/Extend` has.
    #[default]
    Pad,
    Reflect,
    Repeat,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShadingStop {
    /// Position in `[0,1]`, non-decreasing through a stop list.
    pub offset: f64,
    /// Straight RGBA.
    pub color: Rgba8,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ShadingDesc {
    pub kind: ShadingKind,
    /// Axial: `x0, y0, x1, y1` (two entries not used). Radial:
    /// `fx, fy, fr, cx, cy, cr`.
    pub coords: [f64; 6],
    pub stops: Vec<ShadingStop>,
    pub spread: SpreadMode,
}

#[cfg(test)]
mod tests {
    use super::*;

    // The trait must stay dyn-compatible: frontends hold `&mut dyn Device`.
    const _: Option<&mut dyn Device> = None;

    #[test]
    fn alpha_mask_outside_is_zero() {
        let mut m = AlphaMask::new(IRect {
            min_x: 2,
            min_y: 3,
            max_x: 4,
            max_y: 5,
        });
        m.data.fill(255);
        assert_eq!(m.alpha_at(2, 3), 255);
        assert_eq!(m.alpha_at(3, 4), 255);
        assert_eq!(m.alpha_at(1, 3), 0);
        assert_eq!(m.alpha_at(4, 3), 0);
        assert_eq!(m.alpha_at(2, 5), 0);
        assert_eq!(AlphaMask::empty().alpha_at(0, 0), 0);
    }
}
