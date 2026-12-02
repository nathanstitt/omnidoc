//! Replaced elements: images, inline SVG and form controls. Port of Go
//! `replaced.go`.

use std::sync::Arc;

use omnidoc_css::{Length, LengthUnit};
use omnidoc_layout::ObjectFit;
use omnidoc_render::Pixmap;
use omnidoc_svg::cascade::HostContext;
use omnidoc_svg::scene::Scene;

use crate::boxtree::{BoxNode, ControlKind, INLINE_SVG_ATTR};
use crate::control::{control_intrinsic_size, ControlContent};
use crate::engine::{border_edges, BlockResult, Engine};
use crate::fragment::{FragId, Fragment, ImageContent, VectorContent};
use crate::geom::*;
use crate::svg::{fit_scene_to, svg_intrinsic, SVG_DEFAULT_H, SVG_DEFAULT_W};

/// An attribute that is a non-negative integer of pixels; 0 for other
/// text (`50%`).
fn attr_px(s: &str) -> f64 {
    if s.bytes().all(|c| c.is_ascii_digit()) {
        s.bytes().fold(0.0, |n, c| n * 10.0 + f64::from(c - b'0'))
    } else {
        0.0
    }
}

/// The width or height that the style or the attribute gives.
fn specified_len(b: &BoxNode, l: Length, attr: &str, fs: f64, basis: Option<f64>) -> Option<f64> {
    if l.unit != LengthUnit::Percent || basis.is_some() {
        if let Some(v) = resolve_len(l, fs, basis.unwrap_or(0.0)) {
            return Some(v.max(0.0));
        }
    }
    let s = b.replaced.as_ref()?.attrs.get(attr)?;
    let v = attr_px(s);
    (v > 0.0 || s == "0").then_some(v)
}

/// A max length; `None` for `none` and for a percentage with no basis.
fn max_len(l: Length, fs: f64, basis: Option<f64>) -> Option<f64> {
    if l.unit == LengthUnit::Auto || (l.unit == LengthUnit::Percent && basis.is_none()) {
        return None;
    }
    Some(len_or_zero(l, fs, basis.unwrap_or(0.0)))
}

fn min_len(l: Length, fs: f64, basis: Option<f64>) -> f64 {
    max_len(l, fs, basis).unwrap_or(0.0)
}

/// Applies the min and max sizes and keeps the ratio (CSS 2.1 §10.4).
fn constrain_ratio(
    w: f64,
    h: f64,
    min_w: f64,
    max_w: Option<f64>,
    min_h: f64,
    max_h: Option<f64>,
) -> (f64, f64) {
    let (mw, mh) = (max_w.unwrap_or(1e18), max_h.unwrap_or(1e18));
    let clamp_w = |v: f64| clamp_max_min(v, min_w, mw, true);
    let clamp_h = |v: f64| clamp_max_min(v, min_h, mh, true);
    match (w > mw, h > mh, w < min_w, h < min_h) {
        (true, true, _, _) if mw / w <= mh / h => (mw, (mw * h / w).max(0.0)),
        (true, true, _, _) => ((mh * w / h).max(0.0), mh),
        (_, _, true, true) if min_w / w >= min_h / h => (min_w, min_w * h / w),
        (_, _, true, true) => (min_h * w / h, min_h),
        (true, _, _, true) => (mw, min_h),
        (_, true, true, _) => (min_w, mh),
        (true, ..) => (mw, clamp_h(mw * h / w)),
        (_, _, true, _) => (min_w, clamp_h(min_w * h / w)),
        (_, true, ..) => (clamp_w(mh * w / h), mh),
        (_, _, _, true) => (clamp_w(min_h * w / h), min_h),
        _ => (w, h),
    }
}

impl<'a> Engine<'a> {
    pub(crate) fn image(&mut self, reference: &str) -> Option<Arc<Pixmap>> {
        let logf = self.logf.clone();
        let image = self.images.get(reference, &|m| {
            if let Some(logf) = &logf {
                logf(&m);
            }
        });
        if self.images.unported_format.get() && !self.unported.contains(&"image format") {
            self.unported.push("image format");
        }
        image
    }

    /// The values of the host document that an inline `<svg>` gets: the
    /// author sheets, the inherited colour and font, and the ancestors.
    fn svg_host_context(&self, b: &BoxNode) -> HostContext {
        HostContext {
            sheets: self.author_sheets.clone(),
            color: b.style.color,
            font_size_pt: b.style.font_size_pt,
            font_family: b.style.font_family.to_string(),
            ancestors: b
                .replaced
                .as_ref()
                .map_or(Vec::new(), |c| c.host_ancestors.clone()),
        }
    }

    /// The SVG document of a replaced box: an inline `<svg>`, or an
    /// `<img>` of an SVG document. The flag is true for SVG content, also
    /// if it did not parse (the box is then a placeholder with its size).
    fn replaced_svg(&mut self, b: &BoxNode) -> (Option<Arc<Scene>>, bool) {
        let Some(c) = b.replaced.as_deref() else {
            return (None, false);
        };
        let logf = self.logf.clone();
        let log = |m: &str| {
            if let Some(logf) = &logf {
                logf(m);
            }
        };
        if let Some(markup) = c.attrs.get(INLINE_SVG_ATTR) {
            let host = self.svg_host_context(b);
            // The parse depends on the host: its values are in the key.
            let key = format!(
                "{:?};{:?};{:016x};{}",
                c.host_parent,
                host.color,
                host.font_size_pt.to_bits(),
                host.font_family
            );
            let host = (!host.is_empty()).then_some(&host);
            return (self.svgs.get_inline(markup, host, key, &log).scene, true);
        }
        let Some(src) = c
            .attrs
            .get("src")
            .filter(|s| c.tag == "img" && !s.is_empty())
        else {
            return (None, false);
        };
        let parsed = self.svgs.get(src, &log);
        (parsed.scene, parsed.was_svg)
    }

    fn control_face(&self, b: &BoxNode) -> Option<Arc<omnidoc_font::Face>> {
        let style = omnidoc_font::Style {
            bold: b.style.bold,
            italic: b.style.italic,
        };
        self.faces.resolve(&b.style.font_family, style)
    }

    /// The intrinsic size of an image, in points (1 pixel is 1 point).
    fn intrinsic_size(&mut self, b: &BoxNode) -> Option<(f64, f64)> {
        let c = b.replaced.as_deref()?;
        match self.replaced_svg(b) {
            // SVG that did not parse: a placeholder with the specified size.
            (None, true) => return None,
            (Some(scene), _) => {
                return Some(svg_intrinsic(&scene).unwrap_or((SVG_DEFAULT_W, SVG_DEFAULT_H)));
            }
            (None, false) => {}
        }
        let img = self.image(c.attrs.get("src").map_or("", String::as_str))?;
        (img.width > 0 && img.height > 0).then(|| (f64::from(img.width), f64::from(img.height)))
    }

    /// The used content size of a replaced box (CSS 2.1 §10.3.2, §10.6.2).
    /// A percentage width is of `pct_basis`.
    pub(crate) fn replaced_used_size(&mut self, b: &BoxNode, pct_basis: f64) -> (f64, f64) {
        let s = &*b.style;
        let fs = s.font_size_pt;
        let spec_w = specified_len(b, s.width, "width", fs, Some(pct_basis));
        let height = self.height_of(b);
        let spec_h = specified_len(b, height, "height", fs, None);
        if spec_h.is_none() && height.unit == LengthUnit::Percent {
            self.log(
                "css layout: percentage height on replaced element has no basis; treating as auto",
            );
        }
        let is_control = b
            .replaced
            .as_ref()
            .is_some_and(|c| c.control != ControlKind::None);
        let intrinsic = if is_control {
            Some(control_intrinsic_size(b, self.control_face(b).as_deref()))
        } else {
            self.intrinsic_size(b)
        };
        let (w, h) = match (spec_w, spec_h, intrinsic) {
            (Some(w), Some(h), _) => (w, h),
            (Some(w), None, Some((iw, ih))) => (w, w * ih / iw),
            (Some(w), None, None) => (w, 0.0),
            (None, Some(h), Some((iw, ih))) => (h * iw / ih, h),
            (None, Some(h), None) => (0.0, h),
            (None, None, i) => i.unwrap_or((0.0, 0.0)),
        };
        let (max_w, max_h) = (
            max_len(s.max_width, fs, Some(pct_basis)),
            max_len(s.max_height, fs, None),
        );
        let (min_w, min_h) = (
            min_len(s.min_width, fs, Some(pct_basis)),
            min_len(s.min_height, fs, None),
        );
        if intrinsic.is_some() && (spec_w.is_none() || spec_h.is_none()) && w > 0.0 && h > 0.0 {
            return constrain_ratio(w, h, min_w, max_w, min_h, max_h);
        }
        (
            clamp_max_min(w, min_w, max_w.unwrap_or(0.0), max_w.is_some()),
            clamp_max_min(h, min_h, max_h.unwrap_or(0.0), max_h.is_some()),
        )
    }

    pub(crate) fn layout_block_replaced(
        &mut self,
        b: &'a BoxNode,
        cb_width: f64,
        origin_x: f64,
        margin_top_edge_y: f64,
    ) -> BlockResult {
        let ed = used_edges(b, cb_width);
        let (w, h) = self.replaced_used_size(b, cb_width);
        let frag = self.replaced_fragment(
            b,
            w,
            h,
            origin_x + ed.ml,
            margin_top_edge_y + ed.mt,
            cb_width,
        );
        BlockResult {
            frag,
            margin_top: ed.mt,
            margin_bottom: ed.mb,
            pending_positioned: Vec::new(),
        }
    }

    /// The fragment of a replaced box with content size `w`×`h` and its
    /// border box at (`border_x`, `border_y`).
    pub(crate) fn replaced_fragment(
        &mut self,
        b: &'a BoxNode,
        w: f64,
        h: f64,
        border_x: f64,
        border_y: f64,
        pct_basis: f64,
    ) -> FragId {
        let s = &*b.style;
        let ed = used_edges(b, pct_basis);
        let (border_w, border_h) = (w + ed.insets_x(), h + ed.insets_y());
        let (cx, cy) = (border_x + ed.bl + ed.pl, border_y + ed.bt + ed.pt);
        let mut frag = Fragment {
            x: border_x,
            y: border_y,
            w: border_w,
            h: border_h,
            background: s.background_color,
            debug_tag: debug_tag(b),
            node: Some(b),
            border: border_edges(b, &ed),
            radii: used_radii(s, border_w, border_h),
            ..Default::default()
        };
        if b.replaced
            .as_ref()
            .is_some_and(|c| c.control != ControlKind::None)
        {
            frag.control = Some(Box::new(ControlContent::new(
                b,
                self.control_face(b),
                cx,
                cy,
                w,
                h,
            )));
        } else if let (scene, true) = self.replaced_svg(b) {
            frag.vector = Some(VectorContent {
                scene: scene.map(|scene| fit_scene_to(&scene, w, h, &self.logf)),
                cx,
                cy,
                cw: w,
                ch: h,
            });
        } else {
            let src = b
                .replaced
                .as_ref()
                .and_then(|c| c.attrs.get("src"))
                .map_or("", String::as_str);
            frag.image = Some(ImageContent {
                img: self.image(src),
                cx,
                cy,
                cw: w,
                ch: h,
                fit: match s.object_fit.as_str() {
                    "contain" => ObjectFit::Contain,
                    "cover" => ObjectFit::Cover,
                    "none" => ObjectFit::None,
                    "scale-down" => ObjectFit::ScaleDown,
                    _ => ObjectFit::Fill,
                },
                pos_x: s.object_position_x,
                pos_y: s.object_position_y,
            });
        }
        self.log_rounded_border_degradation(&frag);
        self.frags.push(frag)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Go TestConstrainRatio.
    #[test]
    fn ratio_constraints() {
        assert_eq!(
            constrain_ratio(200.0, 100.0, 0.0, Some(100.0), 0.0, None),
            (100.0, 50.0)
        );
        assert_eq!(
            constrain_ratio(200.0, 100.0, 0.0, Some(100.0), 0.0, Some(20.0)),
            (40.0, 20.0)
        );
        assert_eq!(
            constrain_ratio(10.0, 20.0, 50.0, None, 0.0, None),
            (50.0, 100.0)
        );
        assert_eq!(
            constrain_ratio(10.0, 20.0, 0.0, None, 0.0, None),
            (10.0, 20.0)
        );
        assert_eq!(attr_px("120"), 120.0);
        assert_eq!(attr_px("50%"), 0.0);
    }
}
