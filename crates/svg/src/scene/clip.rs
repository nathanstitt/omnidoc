//! Clip paths.

use std::sync::Arc;

use omnidoc_render::Matrix;

use super::builder::{
    fragment_id, func_iri, gradient_coord, is_func_iri, SceneBuilder, BBOX_VIEWPORT,
};
use super::usage::{MAX_USE_DEPTH, MAX_USE_NODES};
use super::{ClipPath, ClipPathChild, Units};
use crate::cascade::CascadeCtx;
use crate::doc::ElId;
use crate::style::Style;

/// The largest number of clip paths that clip one another in a chain.
const MAX_CLIP_PATH_CHAIN_DEPTH: usize = 64;

/// The elements that can be a child of a clip path.
fn is_clip_child(local: &str) -> bool {
    matches!(
        local,
        "rect" | "circle" | "ellipse" | "line" | "polyline" | "polygon" | "path" | "text" | "use"
    )
}

impl<'a> SceneBuilder<'a> {
    /// The clip path of a `clip-path` value. `None` if the value is not a
    /// `url()` or does not resolve: the element is then not clipped.
    pub(super) fn resolve_clip_path_ref(&mut self, value: &str) -> Option<Arc<ClipPath>> {
        if !is_func_iri(value) {
            return None;
        }
        let Some(iri) = func_iri(value) else {
            self.warn_once_msg(
                "svg-clip-path-bad-funciri",
                "svg: ignoring clip-path: unparseable url() reference",
            );
            return None;
        };
        self.resolve_clip_path(fragment_id(iri)?, 0)
    }

    /// As `resolve_clip_path_ref`, for the `clip-path` of a clip path or of
    /// its child: at a depth, and with no warning.
    fn resolve_clip_path_ref_at(&mut self, value: &str, depth: usize) -> Option<Arc<ClipPath>> {
        if !is_func_iri(value) {
            return None;
        }
        self.resolve_clip_path(fragment_id(func_iri(value)?)?, depth)
    }

    fn resolve_clip_path(&mut self, id: &str, depth: usize) -> Option<Arc<ClipPath>> {
        let key = self.memo_key(id);
        if let Some(cp) = self.clip_memo.get(&key) {
            return Some(cp.clone());
        }
        if depth >= MAX_CLIP_PATH_CHAIN_DEPTH || self.building_clip.contains(id) {
            return None;
        }
        let (el_id, el) = self
            .svg_element(id)
            .filter(|(_, el)| el.local == "clipPath")?;
        self.building_clip.insert(id.to_string());

        let ctx = self.plain_ctx();
        let inherited = self.inherited_style_for(el_id, &ctx);
        // `display` does not apply to a clip path or its ancestors (CSS
        // Masking 1 §6.1): the clip path is used also where they are
        // `none`. A child with `display: none` still does not clip.
        let self_style = Style {
            display: true,
            ..inherited.apply(el_id, &ctx)
        };
        let mut cp = ClipPath {
            m: self.element_transform(el_id),
            units: if el.attr("clipPathUnits") == Some("objectBoundingBox") {
                Units::ObjectBoundingBox
            } else {
                Units::UserSpaceOnUse
            },
            kids: Vec::new(),
            clip: None,
        };
        if !self_style.clip_path_ref.is_empty() {
            cp.clip = self.resolve_clip_path_ref_at(&self_style.clip_path_ref, depth + 1);
        }
        let saved_vp = self.vp;
        if cp.units == Units::ObjectBoundingBox {
            self.vp = BBOX_VIEWPORT;
        }
        for &kid in &el.kids {
            cp.kids
                .extend(self.build_clip_child(kid, &self_style, &ctx, depth));
        }
        self.vp = saved_vp;
        self.building_clip.remove(id);
        let cp = Arc::new(cp);
        self.clip_memo.insert(key, cp.clone());
        Some(cp)
    }

    fn build_clip_child(
        &mut self,
        id: ElId,
        parent: &Style,
        ctx: &CascadeCtx<'a>,
        depth: usize,
    ) -> Option<ClipPathChild> {
        let el = self.el(id);
        if !el.is_svg() || !is_clip_child(&el.local) {
            return None;
        }
        let st = parent.apply(id, ctx);
        if !st.display || !st.visible {
            return None;
        }
        if el.local == "use" {
            return self.build_clip_child_from_use(id, &st, ctx, depth);
        }
        let (rule, clip_ref) = (st.clip_rule, st.clip_path_ref.clone());
        let mut child = ClipPathChild {
            path: None,
            m: Matrix::IDENTITY,
            rule,
            text: None,
            clip: None,
        };
        if el.local == "text" {
            child.text = Some(self.build_text(id, st, ctx)?);
        } else {
            child.path = Some(self.shape_path(id)?);
        }
        child.m = self.element_transform(id);
        if !clip_ref.is_empty() {
            child.clip = self.resolve_clip_path_ref_at(&clip_ref, depth + 1);
        }
        Some(child)
    }

    /// A `use` in a clip path: it can name a shape only, and the shape is
    /// drawn with the transform of the `use`.
    fn build_clip_child_from_use(
        &mut self,
        id: ElId,
        use_site: &Style,
        ctx: &CascadeCtx<'a>,
        depth: usize,
    ) -> Option<ClipPathChild> {
        let el = self.el(id);
        let target_name = fragment_id(el.attr("href")?)?;
        let (target, _) = self
            .svg_element(target_name)
            .filter(|(_, t)| is_clip_child(&t.local) && t.local != "use")?;
        if self.use_depth >= MAX_USE_DEPTH
            || (!el.id.is_empty() && self.building_use.contains(&el.id))
            || self.building_use.contains(target_name)
        {
            self.warn_once_msg(
                &format!("use-cycle-clip:{target_name}"),
                "svg: <use> inside <clipPath> is cyclic or too deep; treating as unresolved",
            );
            return None;
        }
        if self.use_nodes >= MAX_USE_NODES {
            self.warn_once_msg(
                "use-node-budget",
                "svg: <use>/<symbol> instantiation budget exhausted; treating further references as unresolved",
            );
            return None;
        }
        self.use_nodes += 1;

        // The marks of an open `use`: the clip path of the target can have
        // a `use` of the same target.
        let own = (!el.id.is_empty()).then(|| el.id.clone());
        if let Some(own) = &own {
            self.building_use.insert(own.clone());
        }
        self.building_use.insert(target_name.to_string());
        self.use_depth += 1;
        let child = self.clip_child_of_use_target(id, target, use_site, ctx, depth);
        self.use_depth -= 1;
        self.building_use.remove(target_name);
        if let Some(own) = own {
            self.building_use.remove(&own);
        }
        child
    }

    fn clip_child_of_use_target(
        &mut self,
        id: ElId,
        target: ElId,
        use_site: &Style,
        ctx: &CascadeCtx<'a>,
        depth: usize,
    ) -> Option<ClipPathChild> {
        let el = self.el(id);
        let st = use_site.apply(target, ctx);
        if !st.display || !st.visible {
            return None;
        }
        // A `text` target has no outline here.
        let path = self.shape_path(target)?;
        let x = gradient_coord(el.attr("x"), 0.0, true, self.vp.w);
        let y = gradient_coord(el.attr("y"), 0.0, true, self.vp.h);
        let use_m = Matrix::translate(x, y).then(self.element_transform(id));
        let mut child = ClipPathChild {
            path: Some(path),
            m: self.element_transform(target).then(use_m),
            rule: st.clip_rule,
            text: None,
            clip: None,
        };
        if !st.clip_path_ref.is_empty() {
            child.clip = self.resolve_clip_path_ref_at(&st.clip_path_ref, depth + 1);
        }
        Some(child)
    }
}
