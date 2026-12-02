//! Text. Go `text.go` is not ported yet: a text draws nothing, gives no
//! outline to a clip path, and has no bounding box.

use omnidoc_render::{Device, Matrix, Path, Rect};
use omnidoc_svg::scene::Text;

use crate::{Renderer, Warn};

impl Renderer {
    pub(crate) fn paint_text(
        &self,
        _dev: &mut dyn Device,
        _t: &Text,
        _m: Matrix,
        _alpha: f64,
        _warned: &Warn,
    ) {
    }

    /// The outlines of the glyphs of a text in device space, for a clip
    /// path.
    pub(crate) fn text_clip_path(&self, _t: &Text, _m: Matrix) -> Option<Path> {
        None
    }

    /// The bounding box of a text in its user space.
    pub(crate) fn text_user_bounds(&self, _t: &Text) -> Option<Rect> {
        None
    }
}
