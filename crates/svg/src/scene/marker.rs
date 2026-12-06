//! Markers. Port of Go `marker.go`.

use std::sync::Arc;

use omnidoc_render::Matrix;

use super::builder::{fragment_id, func_iri, gradient_coord, is_func_iri, SceneBuilder, Viewport};
use super::{Marker, MarkerOrient};
use crate::doc::Element;
use crate::geom::{parse_angle, ViewBox};

/// The largest depth of markers in the content of markers.
const MAX_MARKER_CHAIN_DEPTH: usize = 64;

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
        if let Some(m) = self.marker_memo.get(id) {
            return Some(m.clone());
        }
        if self.marker_depth >= MAX_MARKER_CHAIN_DEPTH || self.building_marker.contains(id) {
            return None;
        }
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
        if let Some(vb_attr) = el.attr("viewBox") {
            match ViewBox::parse(vb_attr) {
                Some(vb) => {
                    let par = el.attr("preserveAspectRatio").unwrap_or_default();
                    view_box_m = vb.matrix(width, height, par);
                    (ref_x, ref_y) = view_box_m.apply(ref_x, ref_y);
                }
                None => crate::warn(&format!(
                    "svg: ignoring viewBox={vb_attr:?} on marker {id:?}: unparseable or negative extent"
                )),
            }
        }

        let ctx = self.plain_ctx();
        let inherited = self.inherited_style_for(el_id, &ctx);
        let self_style = inherited.apply(el_id, &ctx);
        let orient = marker_orient(el);

        self.vp = Viewport {
            w: width,
            h: height,
        };
        self.marker_depth += 1;
        let kids = self.build_kids_group(&el.kids, &self_style, &ctx);
        self.marker_depth -= 1;
        self.vp = vp;
        self.building_marker.remove(id);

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
        self.marker_memo.insert(id.to_string(), m.clone());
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
