//! `use` and `symbol`.

use omnidoc_render::{Matrix, Path};

use super::builder::{element_opacity, fragment_id, gradient_coord, SceneBuilder, Viewport};
use super::{Group, Node};
use crate::cascade::CascadeCtx;
use crate::doc::{Document, ElId};
use crate::geom::{parse_length, ViewBox};
use crate::index::DocIndex;
use crate::style::{Overflow, Style};

/// The largest depth of `use` elements in the content of `use` elements.
pub(super) const MAX_USE_DEPTH: usize = 64;
/// The largest number of `use` instances in one document.
pub(super) const MAX_USE_NODES: usize = 100_000;

/// The `use` elements on a circular reference, by element. SVG 2 §5.6: such
/// a `use` is in error, so it draws nothing. The graph has an edge from an
/// element to each child, and from a `use` to its target, because the
/// instance of a `use` copies the whole subtree of its target. A `use` has
/// no edge to its own children: they are not part of its instance. A `use`
/// is on a cycle if it names itself, or if its strongly connected component
/// (Tarjan) has more than one element. A `use` that names content with a
/// cycle in it is not on the cycle.
pub(super) fn cyclic_uses(doc: &Document, idx: &DocIndex) -> Vec<bool> {
    let n = doc.elements.len();
    let target: Vec<Option<ElId>> = doc
        .elements
        .iter()
        .map(|el| {
            if !el.is_svg() || el.local != "use" {
                return None;
            }
            let t = *idx.ids.get(fragment_id(el.attr("href")?)?)?;
            let t_el = doc.el(t);
            (t_el.is_svg() && t_el.local != "svg").then_some(t)
        })
        .collect();
    let edges = |v: ElId| -> &[ElId] {
        let el = doc.el(v);
        if el.is_svg() && el.local == "use" {
            target[v].as_slice()
        } else {
            &el.kids
        }
    };

    // The visit order of each element; `None` before its visit.
    let mut order: Vec<Option<usize>> = vec![None; n];
    let mut low = vec![0; n];
    let mut on_stack = vec![false; n];
    let mut stack = Vec::new();
    let mut next = 0;
    let mut cyclic = vec![false; n];
    for root in 0..n {
        if order[root].is_some() {
            continue;
        }
        // An explicit call stack of (element, index of its next edge): a
        // recursion could overflow on a deep document.
        let mut calls = vec![(root, 0)];
        order[root] = Some(next);
        low[root] = next;
        next += 1;
        stack.push(root);
        on_stack[root] = true;
        while let Some(&(v, i)) = calls.last() {
            if let Some(&w) = edges(v).get(i) {
                if let Some(top) = calls.last_mut() {
                    top.1 += 1;
                }
                match order[w] {
                    None => {
                        order[w] = Some(next);
                        low[w] = next;
                        next += 1;
                        stack.push(w);
                        on_stack[w] = true;
                        calls.push((w, 0));
                    }
                    Some(seen) if on_stack[w] => low[v] = low[v].min(seen),
                    Some(_) => {}
                }
                continue;
            }
            calls.pop();
            if let Some(&(parent, _)) = calls.last() {
                low[parent] = low[parent].min(low[v]);
            }
            if order[v] != Some(low[v]) {
                continue;
            }
            // `v` is the root of a component: the component is `v` and the
            // elements above it on the stack.
            let start = stack.iter().rposition(|&m| m == v).unwrap_or(0);
            let component = stack.split_off(start);
            let big = component.len() > 1;
            for m in component {
                on_stack[m] = false;
                cyclic[m] = target[m].is_some_and(|t| big || t == m);
            }
        }
    }
    cyclic
}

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
        if self.cyclic_uses[id] {
            self.warn_once_msg(
                &format!("use-cycle:{target_name}"),
                "svg: <use> reference is cyclic; treating as unresolved",
            );
            return None;
        }
        self.use_nodes += 1;
        self.use_depth += 1;
        let group = self.use_instance(id, target, use_site, ctx);
        self.use_depth -= 1;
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
        // The viewport of the content: the size of the instance, or the
        // viewBox (a percentage in the content is of the viewBox, SVG 2
        // "Units").
        let mut content_vp = Viewport { w, h };
        if let Some(vb_attr) = sym.attr("viewBox") {
            match ViewBox::parse(vb_attr) {
                Some(vb) => {
                    let par = sym.attr("preserveAspectRatio").unwrap_or_default();
                    vm = vb.matrix(w, h, par);
                    content_vp = Viewport { w: vb.w, h: vb.h };
                }
                // SVG 2 §8.6: a width or height of 0 disables rendering.
                None if ViewBox::disables_rendering(vb_attr) => return None,
                None => crate::warn(&format!(
                    "svg: ignoring viewBox={vb_attr:?} on symbol {:?}: unparseable or negative extent",
                    sym.id
                )),
            }
        }
        let saved = self.vp;
        self.vp = content_vp;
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
    let overflow = crate::style::overflow_value(&attr).unwrap_or(Overflow::Hidden);
    !matches!(overflow, Overflow::Visible | Overflow::Scroll)
}
