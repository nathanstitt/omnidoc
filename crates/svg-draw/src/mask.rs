//! The mask of a `mask` element. Port of Go `mask.go`.

use omnidoc_render::{BlendMode, Device, FillRule, GroupMask, Matrix, Path};
use omnidoc_svg::scene::{Mask, MaskKind};

use crate::clip::{units_matrix, Bounds};
use crate::{Renderer, Warn};

impl Renderer {
    /// The mask of a `mask` element for an element with the matrix `m`:
    /// the content of the mask, drawn in its region and converted to
    /// coverage. `None` if the device cannot make a mask.
    pub(crate) fn build_mask(
        &self,
        dev: &mut dyn Device,
        msk: &Mask,
        m: Matrix,
        target: Bounds<'_>,
    ) -> Option<GroupMask> {
        let region_m = units_matrix(msk.units, target).then(m);
        let region_path = region_path(msk, region_m);
        let content_m = units_matrix(msk.content_units, target).then(m);
        let size = dev.size();
        let alpha_only = msk.kind == MaskKind::Alpha;
        dev.build_luminance_mask(size, alpha_only, &mut |scratch: &mut dyn Device| {
            if let Some(region) = &region_path {
                scratch.push_clip(region, FillRule::NonZero);
            }
            let paint_kids = |target: &mut dyn Device| {
                // The content of a mask has its own limits.
                let warned = Warn::default();
                for kid in &msk.kids.kids {
                    self.paint(target, kid, content_m, 1.0, &warned);
                }
            };
            let Some(own) = &msk.mask else {
                paint_kids(scratch);
                return;
            };
            // The `mask` of the mask applies to the content.
            let own = self.build_mask(scratch, own, m, target);
            scratch.save();
            scratch.begin_group();
            paint_kids(scratch);
            scratch.end_group(1.0, BlendMode::Normal, None, own.as_ref());
            scratch.restore();
        })
    }
}

/// The region of a mask in device space; `None` for a region with no area.
fn region_path(msk: &Mask, region_m: Matrix) -> Option<Path> {
    let [x, y, w, h] = msk.region;
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let mut p = Path::new();
    p.move_to(x, y);
    p.line_to(x + w, y);
    p.line_to(x + w, y + h);
    p.line_to(x, y + h);
    p.close();
    Some(p.transform(region_m))
}
