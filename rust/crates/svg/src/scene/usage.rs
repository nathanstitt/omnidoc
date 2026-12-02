//! `use` and `symbol`. Port of Go `use.go`.

use omnidoc_render::{Matrix, Path};

use super::builder::{element_opacity, fragment_id, gradient_coord, SceneBuilder, Viewport};
use super::{Group, Node};
use crate::cascade::CascadeCtx;
use crate::doc::ElId;
use crate::geom::{parse_length, ViewBox};
use crate::style::{Overflow, Style};

/// The largest depth of `use` elements in the content of `use` elements.
pub(super) const MAX_USE_DEPTH: usize = 64;
/// The largest number of `use` instances in one document.
pub(super) const MAX_USE_NODES: usize = 100_000;

impl<'a> SceneBuilder<'a> {
    /// The instance of a `use` element: a group with the transform of the
    /// `use` and the content of its target. `use_site` is the style of the
    /// `use` element; the target inherits from it.
    pub(super) fn build_use(
        &mut self,
        id: ElId,
        use_site: &Style,
        ctx: &CascadeCtx<'a>,
    ) -> Option<Group> {
        let el = self.el(id);
        // A reference to another document is not supported.
        let target_name = fragment_id(el.attr("href")?)?;
        let (target, target_el) = self.svg_element(target_name)?;
        if target_el.local == "svg" {
            return None;
        }
        if self.use_depth >= MAX_USE_DEPTH {
            self.warn_once_msg(
                "use-depth-cap",
                "svg: <use> reference chain exceeded depth limit; treating as unresolved",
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
        for open in [el.id.as_str(), target_name] {
            if !open.is_empty() && self.building_use.contains(open) {
                self.warn_once_msg(
                    &format!("use-cycle:{open}"),
                    "svg: <use> reference is cyclic; treating as unresolved",
                );
                return None;
            }
        }

        let own = (!el.id.is_empty()).then(|| el.id.clone());
        if let Some(own) = &own {
            self.building_use.insert(own.clone());
        }
        self.building_use.insert(target_name.to_string());
        self.use_depth += 1;
        let group = self.use_instance(id, target, use_site, ctx);
        self.use_depth -= 1;
        self.building_use.remove(target_name);
        if let Some(own) = own {
            self.building_use.remove(&own);
        }
        group
    }

    fn use_instance(
        &mut self,
        id: ElId,
        target: ElId,
        use_site: &Style,
        ctx: &CascadeCtx<'a>,
    ) -> Option<Group> {
        let el = self.el(id);
        let x = gradient_coord(el.attr("x"), 0.0, true, self.vp.w);
        let y = gradient_coord(el.attr("y"), 0.0, true, self.vp.h);
        let m = Matrix::translate(x, y).then(self.element_transform(id));

        let content = if self.el(target).local == "symbol" {
            self.build_symbol_instance(id, target, use_site, ctx)
                .map(Node::Group)
        } else {
            self.build_node(target, use_site, ctx)
        }?;
        let mut g = Group {
            m,
            opacity: use_site.opacity,
            kids: vec![content],
            ..Default::default()
        };
        if !use_site.filter_ref.is_empty() {
            g.filter = self.resolve_filter_ref(&use_site.filter_ref, id, use_site)?;
        }
        Some(g)
    }

    /// The content of a `symbol` in the viewport that the `use` gives.
    fn build_symbol_instance(
        &mut self,
        use_el: ElId,
        symbol: ElId,
        use_site: &Style,
        ctx: &CascadeCtx<'a>,
    ) -> Option<Group> {
        let (u, sym) = (self.el(use_el), self.el(symbol));
        let size = |name: &str, reference: f64| {
            u.attr(name)
                .filter(|s| !s.is_empty())
                .and_then(|s| parse_length(s, reference))
                .unwrap_or(reference)
        };
        let (w, h) = (size("width", self.vp.w), size("height", self.vp.h));
        if w <= 0.0 || h <= 0.0 {
            return None;
        }
        let mut vm = Matrix::IDENTITY;
        if let Some(vb_attr) = sym.attr("viewBox") {
            match ViewBox::parse(vb_attr) {
                Some(vb) => {
                    let par = sym.attr("preserveAspectRatio").unwrap_or_default();
                    vm = vb.matrix(w, h, par);
                }
                None => (self.logf)(&format!(
                    "svg: ignoring viewBox={vb_attr:?} on symbol {:?}: unparseable or non-positive extent",
                    sym.id
                )),
            }
        }
        let saved = self.vp;
        self.vp = Viewport { w, h };
        let kids = self.build_group(symbol, use_site, ctx);
        self.vp = saved;

        let mut g = Group {
            m: vm,
            opacity: element_opacity(symbol, ctx),
            kids: kids.kids,
            ..Default::default()
        };
        if wants_viewport_clip(symbol, ctx) {
            g.viewport_clip = Some(viewport_rect_path(w, h));
        }
        Some(g)
    }
}

fn viewport_rect_path(w: f64, h: f64) -> Path {
    let mut p = Path::default();
    p.move_to(0.0, 0.0);
    p.line_to(w, 0.0);
    p.line_to(w, h);
    p.line_to(0.0, h);
    p.close();
    p
}

/// The `overflow` of an element, with no inheritance.
fn wants_viewport_clip(id: ElId, ctx: &CascadeCtx<'_>) -> bool {
    let attr = ctx.resolve(id);
    let overflow = crate::style::overflow_value(&attr, ctx.logf).unwrap_or(Overflow::Hidden);
    !matches!(overflow, Overflow::Visible | Overflow::Scroll)
}
