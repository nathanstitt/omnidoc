//! Masks.

use std::collections::HashSet;
use std::sync::Arc;

use super::builder::{
    fragment_id, func_iri, gradient_coord, is_func_iri, SceneBuilder, Viewport, BBOX_VIEWPORT,
};
use super::{Mask, MaskKind, Units};
use crate::cascade::CascadeCtx;
use crate::doc::Element;
use crate::style::{MaskType, Style};

/// The largest number of masks that mask one another in a chain.
const MAX_MASK_CHAIN_DEPTH: usize = 64;

/// The id in a `mask` value `url(#id)`.
fn mask_ref_id(value: &str) -> Option<&str> {
    if !is_func_iri(value) {
        return None;
    }
    fragment_id(func_iri(value)?)
}

impl<'a> SceneBuilder<'a> {
    /// The mask of a `mask` value. `None` if the value is not a `url()` or
    /// does not resolve: the element is then not masked.
    pub(super) fn resolve_mask_ref(&mut self, value: &str) -> Option<Arc<Mask>> {
        self.resolve_mask_ref_at(value, 0)
    }

    fn resolve_mask_ref_at(&mut self, value: &str, depth: usize) -> Option<Arc<Mask>> {
        if !is_func_iri(value) {
            return None;
        }
        let Some(iri) = func_iri(value) else {
            self.warn_once_msg(
                "svg-mask-bad-funciri",
                "svg: ignoring mask: unparseable url() reference",
            );
            return None;
        };
        self.resolve_mask(fragment_id(iri)?, depth)
    }

    /// True if the `mask` properties from this value lead back to the mask
    /// `from`, or to a mask that is being built. The property of each mask
    /// is its cascaded value: an attribute, a `style` or a sheet.
    fn mask_ref_cycles(&self, value: &str, from: &str, ctx: &CascadeCtx<'a>) -> bool {
        let mut seen: HashSet<String> = HashSet::from([from.to_string()]);
        let mut value = value.to_string();
        for _ in 0..MAX_MASK_CHAIN_DEPTH {
            let Some(id) = mask_ref_id(&value) else {
                return false;
            };
            if !seen.insert(id.to_string()) || self.building_mask.contains(id) {
                return true;
            }
            let Some((el_id, _)) = self.svg_element(id).filter(|(_, el)| el.local == "mask") else {
                return false;
            };
            value = self
                .inherited_style_for(el_id, ctx)
                .apply(el_id, ctx)
                .mask_ref;
        }
        false
    }

    fn resolve_mask(&mut self, id: &str, depth: usize) -> Option<Arc<Mask>> {
        let key = self.memo_key(id);
        if let Some(m) = self.mask_memo.get(&key) {
            return Some(m.clone());
        }
        if depth >= MAX_MASK_CHAIN_DEPTH || self.building_mask.contains(id) {
            return None;
        }
        let (el_id, el) = self.svg_element(id).filter(|(_, el)| el.local == "mask")?;
        self.building_mask.insert(id.to_string());

        let ctx = self.plain_ctx();
        let inherited = self.inherited_style_for(el_id, &ctx);
        let self_style = inherited.apply(el_id, &ctx);
        let units = if el.attr("maskUnits") == Some("userSpaceOnUse") {
            Units::UserSpaceOnUse
        } else {
            Units::ObjectBoundingBox
        };
        let content_units = if el.attr("maskContentUnits") == Some("objectBoundingBox") {
            Units::ObjectBoundingBox
        } else {
            Units::UserSpaceOnUse
        };
        let mut mask = None;
        if !self_style.mask_ref.is_empty() && !self.mask_ref_cycles(&self_style.mask_ref, id, &ctx)
        {
            mask = self.resolve_mask_ref_at(&self_style.mask_ref, depth + 1);
        }
        // The content inherits from the mask element, as the children of a
        // container (CSS Masking 1 §7.1); `build_node` drops the properties
        // that are not inherited, such as `opacity` and `mask`. `display`
        // does not apply to a mask or its ancestors: the mask is drawn only
        // where it is used.
        let content_parent = Style {
            display: true,
            ..self_style.clone()
        };
        let saved_vp = self.vp;
        if content_units == Units::ObjectBoundingBox {
            self.vp = BBOX_VIEWPORT;
        }
        let kids = self.build_kids_group(&el.kids, &content_parent, &ctx);
        self.vp = saved_vp;
        self.building_mask.remove(id);
        let m = Arc::new(Mask {
            units,
            content_units,
            region: region(el, units == Units::UserSpaceOnUse, self.vp),
            kind: match self_style.mask_type {
                MaskType::Alpha => MaskKind::Alpha,
                MaskType::Luminance => MaskKind::Luminance,
            },
            kids,
            mask,
        });
        self.mask_memo.insert(key, m.clone());
        Some(m)
    }
}

/// The region of a mask or a filter: `x`, `y`, `width`, `height`, with the
/// defaults -10 %, -10 %, 120 %, 120 %.
pub(super) fn region(el: &Element, user_space: bool, vp: Viewport) -> [f64; 4] {
    let (w, h) = if user_space { (vp.w, vp.h) } else { (1.0, 1.0) };
    let coord = |name: &str, def: f64, reference: f64| {
        gradient_coord(el.attr(name), def, user_space, reference)
    };
    [
        coord("x", -0.1 * w, w),
        coord("y", -0.1 * h, h),
        coord("width", 1.2 * w, w),
        coord("height", 1.2 * h, h),
    ]
}
