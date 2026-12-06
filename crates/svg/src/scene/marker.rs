//! Markers.

use std::sync::Arc;

use omnidoc_render::Matrix;

use super::builder::{fragment_id, func_iri, gradient_coord, is_func_iri, SceneBuilder, Viewport};
use super::{Marker, MarkerOrient};
use crate::doc::Element;
use crate::geom::{parse_angle, ViewBox};
use crate::style::Style;

/// The largest depth of markers in the content of markers.
const MAX_MARKER_CHAIN_DEPTH: usize = 64;

/// The largest number of markers built for one document: a marker whose
/// content cuts a cycle is built for each reference, so a document of many
/// markers that name one another could multiply them.
const MAX_MARKER_BUILDS: usize = 100_000;

impl<'a> SceneBuilder<'a> {
    /// The marker of a `marker-start`, `marker-mid` or `marker-end` value.
    pub(super) fn resolve_marker_ref(&mut self, value: &str) -> Option<Arc<Marker>> {
        if !is_func_iri(value) {
            return None;
        }
        let Some(iri) = func_iri(value) else {
            self.warn_once_msg(
                "svg-marker-bad-funciri",
                "svg: ignoring marker reference: unparseable url() reference",
            );
            return None;
        };
        self.resolve_marker(fragment_id(iri)?)
    }

    fn resolve_marker(&mut self, id: &str) -> Option<Arc<Marker>> {
        let key = self.memo_key(id);
        if let Some(m) = self.marker_memo.get(&key) {
            return Some(m.clone());
        }
        if self.building_marker.contains(id) {
            // A marker in its own content: the reference is cut. The
            // content that holds the cut then depends on the markers that
            // are open, so it is not kept in the memo (see below).
            self.marker_cuts.insert(id.to_string());
            return None;
        }
        if self.marker_depth >= MAX_MARKER_CHAIN_DEPTH {
            return None;
        }
        if self.marker_builds >= MAX_MARKER_BUILDS {
            self.warn_once_msg(
                "marker-build-budget",
                "svg: <marker> instantiation budget exhausted; treating further references as unresolved",
            );
            return None;
        }
        self.marker_builds += 1;
        let (el_id, el) = self
            .svg_element(id)
            .filter(|(_, el)| el.local == "marker")?;
        let vp = self.vp;
        let width = gradient_coord(el.attr("markerWidth"), 3.0, true, vp.w);
        let height = gradient_coord(el.attr("markerHeight"), 3.0, true, vp.h);
        if width <= 0.0 || height <= 0.0 {
            return None;
        }
        // SVG 2 §8.6: a viewBox width or height of 0 disables rendering.
        if el.attr("viewBox").is_some_and(ViewBox::disables_rendering) {
            return None;
        }
        self.building_marker.insert(id.to_string());

        let mut ref_x = gradient_coord(el.attr("refX"), 0.0, true, vp.w);
        let mut ref_y = gradient_coord(el.attr("refY"), 0.0, true, vp.h);
        let mut view_box_m = Matrix::IDENTITY;
        // The viewport of the content: the marker size, or the viewBox (a
        // percentage in the content is of the viewBox, SVG 2 "Units").
        let mut content_vp = Viewport {
            w: width,
            h: height,
        };
        if let Some(vb_attr) = el.attr("viewBox") {
            match ViewBox::parse(vb_attr) {
                Some(vb) => {
                    let par = el.attr("preserveAspectRatio").unwrap_or_default();
                    view_box_m = vb.matrix(width, height, par);
                    (ref_x, ref_y) = view_box_m.apply(ref_x, ref_y);
                    content_vp = Viewport { w: vb.w, h: vb.h };
                }
                None => crate::warn(&format!(
                    "svg: ignoring viewBox={vb_attr:?} on marker {id:?}: unparseable or negative extent"
                )),
            }
        }

        let ctx = self.plain_ctx();
        let inherited = self.inherited_style_for(el_id, &ctx);
        // `display` does not apply to a marker or its ancestors (SVG 2, "The
        // `marker` element"): the marker is drawn where it is used, also where
        // they are `none`. A child with `display: none` is still not drawn.
        let self_style = Style {
            display: true,
            ..inherited.apply(el_id, &ctx)
        };
        let orient = marker_orient(el);

        self.vp = content_vp;
        let outer_cuts = std::mem::take(&mut self.marker_cuts);
        self.marker_depth += 1;
        let kids = self.build_kids_group(&el.kids, &self_style, &ctx);
        self.marker_depth -= 1;
        self.vp = vp;
        self.building_marker.remove(id);
        // A cut of this marker is complete here. A cut of a marker that is
        // open outside it makes the content depend on that marker: the same
        // id used elsewhere is built again, so the result does not depend on
        // which reference was built first.
        let mut cuts = std::mem::replace(&mut self.marker_cuts, outer_cuts);
        cuts.remove(id);
        let keep = cuts.is_empty();
        self.marker_cuts.extend(cuts);

        let m = Arc::new(Marker {
            ref_x,
            ref_y,
            width,
            height,
            units_stroke_width: el.attr("markerUnits") != Some("userSpaceOnUse"),
            orient,
            view_box_m,
            kids,
            clip_to_viewport: self_style.wants_viewport_clip(),
        });
        if keep {
            self.marker_memo.insert(key, m.clone());
        }
        Some(m)
    }
}

fn marker_orient(el: &Element) -> MarkerOrient {
    let Some(val) = el.attr("orient").map(str::trim) else {
        return MarkerOrient::default();
    };
    match val {
        "auto" => MarkerOrient {
            auto: true,
            ..Default::default()
        },
        "auto-start-reverse" => MarkerOrient {
            auto: true,
            reversed: true,
            ..Default::default()
        },
        _ => match parse_angle(val) {
            Some(angle) => MarkerOrient {
                angle,
                ..Default::default()
            },
            None => {
                tracing::warn!("svg: ignoring orient={val:?} on marker: unparseable");
                MarkerOrient::default()
            }
        },
    }
}
