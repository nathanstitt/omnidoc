//! Background images and gradients of a box. Port of Go `background.go`.

use omnidoc_css::{
    layer_value, BackgroundSizeKind, Gradient, GradientKind, Length, LengthUnit, RepeatKind, Text,
};
use omnidoc_layout::{
    BackgroundGradient, BackgroundImageItem, BgSizeKind, GradientStop, TileRepeat,
};

fn tile_repeat(k: RepeatKind) -> TileRepeat {
    match k {
        RepeatKind::Repeat => TileRepeat::Repeat,
        RepeatKind::Space => TileRepeat::Space,
        RepeatKind::Round => TileRepeat::Round,
        RepeatKind::NoRepeat => TileRepeat::NoRepeat,
    }
}

use crate::boxtree::BoxNode;
use crate::engine::Engine;
use crate::fragment::BackgroundImageContent;
use crate::geom::{len_or_zero, Edges, Rect};

/// The box that a `background-origin` or `background-clip` keyword names.
fn bg_box(keyword: &str, border: Rect, ed: &Edges) -> Rect {
    match keyword {
        "border-box" => border,
        "content-box" => Rect {
            x: border.x + ed.bl + ed.pl,
            y: border.y + ed.bt + ed.pt,
            w: border.w - ed.insets_x(),
            h: border.h - ed.insets_y(),
        },
        _ => Rect {
            x: border.x + ed.bl,
            y: border.y + ed.bt,
            w: border.w - ed.bl - ed.br,
            h: border.h - ed.bt - ed.bb,
        },
    }
}

/// The keyword of layer `i` in the list of a background longhand.
fn layer_text(list: &[Text], i: usize) -> &str {
    layer_value(list, i).map_or("", |t| t.as_str())
}

/// One axis of a background position or an `object-position` as (fraction
/// of the free space, pixels). A length from the end edge is the whole free
/// space less the length.
pub(crate) fn pos_axis(l: Length, from_end: bool, fs: f64) -> (f64, f64) {
    match (l.unit, from_end) {
        (LengthUnit::Percent, _) => (l.value / 100.0, 0.0),
        (_, false) => (0.0, len_or_zero(l, fs, 0.0)),
        (_, true) => (1.0, -len_or_zero(l, fs, 0.0)),
    }
}

/// One axis of a gradient centre in a tile of size `tile`: from the start
/// edge, or from the end edge.
fn center_axis(l: Length, from_end: bool, fs: f64, tile: f64) -> f64 {
    let v = len_or_zero(l, fs, tile);
    if from_end {
        tile - v
    } else {
        v
    }
}

/// A gradient in the coordinates of one tile; `None` for a gradient with
/// no extent or with less than two stops.
fn resolve_gradient(g: &Gradient, tile_w: f64, tile_h: f64, fs: f64) -> Option<BackgroundGradient> {
    if tile_w <= 0.0 || tile_h <= 0.0 {
        return None;
    }
    let mut out = BackgroundGradient {
        repeating: g.repeating,
        ..Default::default()
    };
    let line_len = if g.kind == GradientKind::Radial {
        out.kind = omnidoc_layout::GradientKind::Radial;
        let c = g.center;
        let (cx, cy) = (
            center_axis(c.x, c.x_from_end, fs, tile_w),
            center_axis(c.y, c.y_from_end, fs, tile_h),
        );
        let (rx, ry) = g.radial_radii(tile_w, tile_h, cx, cy, fs);
        if rx <= 0.0 || ry <= 0.0 {
            return None;
        }
        (out.cx, out.cy, out.rx, out.ry) = (cx, cy, rx, ry);
        rx
    } else {
        out.kind = omnidoc_layout::GradientKind::Linear;
        let (x0, y0, x1, y1, len) = g.gradient_line(tile_w, tile_h);
        if len <= 0.0 {
            return None;
        }
        (out.x0, out.y0, out.x1, out.y1) = (x0, y0, x1, y1);
        len
    };
    let mut stops = omnidoc_css::normalize_stops(&g.stops, line_len, fs);
    if stops.len() < 2 {
        return None;
    }
    if g.repeating {
        // One period of the pattern is 0 to 1.
        let (lo, hi) = (stops[0].pos, stops[stops.len() - 1].pos);
        if hi - lo > 0.0 {
            for s in &mut stops {
                s.pos = (s.pos - lo) / (hi - lo);
            }
            out.reparameterize(lo, hi);
        } else {
            out.repeating = false;
        }
    }
    out.stops = stops
        .iter()
        .map(|s| GradientStop {
            pos: s.pos,
            color: s.color,
        })
        .collect();
    Some(out)
}

impl Engine<'_> {
    /// The background image layers of a box, the bottom layer first.
    pub(crate) fn resolve_background_images(
        &mut self,
        b: &BoxNode,
        border: Rect,
        ed: &Edges,
    ) -> Vec<BackgroundImageContent> {
        let s = &*b.style;
        if s.background_layers.is_empty() {
            return self
                .resolve_background_layer(
                    b,
                    0,
                    &s.background_image,
                    s.background_gradient.as_deref(),
                    border,
                    ed,
                )
                .into_iter()
                .collect();
        }
        // The first layer is the top one; the items go bottom first.
        let layers = s.background_layers.iter().enumerate().rev();
        layers
            .filter(|(_, l)| l.has_image())
            .filter_map(|(i, l)| {
                self.resolve_background_layer(b, i, &l.image, l.gradient.as_deref(), border, ed)
            })
            .collect()
    }

    /// Layer `i`: its repeat, position, size, origin and clip are item `i`
    /// of the lists of the longhands, which repeat (CSS Backgrounds 3 §2.2,
    /// rule background-layer-values).
    fn resolve_background_layer(
        &mut self,
        b: &BoxNode,
        i: usize,
        reference: &str,
        gradient: Option<&Gradient>,
        border: Rect,
        ed: &Edges,
    ) -> Option<BackgroundImageContent> {
        if reference.is_empty() && gradient.is_none() {
            return None;
        }
        let s = &*b.style;
        let text = |list| layer_text(list, i);
        let origin = bg_box(text(&s.background_origin), border, ed);
        let mut bg = if gradient.is_some() {
            if origin.w <= 0.0 || origin.h <= 0.0 {
                return None;
            }
            BackgroundImageContent {
                intrinsic_w: origin.w,
                intrinsic_h: origin.h,
                ..Default::default()
            }
        } else {
            self.background_source(reference)?
        };
        let clip = bg_box(text(&s.background_clip), border, ed);
        if origin.w <= 0.0 || origin.h <= 0.0 || clip.w <= 0.0 || clip.h <= 0.0 {
            return None;
        }
        (bg.origin, bg.clip) = (origin, clip);
        let fs = s.font_size_pt;
        let size = layer_value(&s.background_size, i)
            .copied()
            .unwrap_or_default();
        bg.size_kind = match size.kind {
            BackgroundSizeKind::Cover => BgSizeKind::Cover,
            BackgroundSizeKind::Contain => BgSizeKind::Contain,
            BackgroundSizeKind::Explicit => {
                // `auto`, and a length of 0 or less (as Go), are `auto`
                // for one axis; a NaN length stays.
                let axis =
                    |l, basis| Some(len_or_zero(l, fs, basis)).filter(|&v| v > 0.0 || v.is_nan());
                BgSizeKind::Explicit {
                    w: axis(size.w, origin.w),
                    h: axis(size.h, origin.h),
                }
            }
            BackgroundSizeKind::Auto => BgSizeKind::Auto,
        };
        let p = layer_value(&s.background_position, i)
            .copied()
            .unwrap_or_default();
        (bg.pos_x_frac, bg.pos_x_px) = pos_axis(p.x, p.x_from_end, fs);
        (bg.pos_y_frac, bg.pos_y_px) = pos_axis(p.y, p.y_from_end, fs);
        let repeat = layer_value(&s.background_repeat, i)
            .copied()
            .unwrap_or_default();
        (bg.repeat_x, bg.repeat_y) = (tile_repeat(repeat.x), tile_repeat(repeat.y));
        let repeats = |r| r != TileRepeat::NoRepeat;
        if bg.scene.is_some() && (repeats(bg.repeat_x) || repeats(bg.repeat_y)) {
            self.warn_once("bg-svg-repeat", || {
                format!("css layout: background-repeat of an SVG background is not supported; painting {reference:?} once")
            });
            (bg.repeat_x, bg.repeat_y) = (TileRepeat::NoRepeat, TileRepeat::NoRepeat);
        }
        if let Some(g) = gradient {
            // The tile after `round`, which the gradient fills.
            let (tw, th) = BackgroundImageItem {
                intrinsic_w: bg.intrinsic_w,
                intrinsic_h: bg.intrinsic_h,
                origin_w: origin.w,
                origin_h: origin.h,
                size_kind: bg.size_kind,
                repeat_x: bg.repeat_x,
                repeat_y: bg.repeat_y,
                ..Default::default()
            }
            .tile_size();
            let Some(resolved) = resolve_gradient(g, tw, th, fs) else {
                self.warn_once("bg-gradient-degenerate", || {
                    format!("css layout: background gradient has degenerate geometry (tile {tw}x{th}); not painting it")
                });
                return None;
            };
            bg.gradient = Some(Box::new(resolved));
        }
        Some(bg)
    }

    /// The image or the SVG scene of a background reference.
    fn background_source(&mut self, reference: &str) -> Option<BackgroundImageContent> {
        let parsed = self.svgs.get(reference);
        if parsed.was_svg {
            // A broken SVG: the background colour stays.
            let scene = parsed
                .scene
                .filter(|s| s.width_pt > 0.0 && s.height_pt > 0.0)?;
            let (iw, ih) =
                crate::svg::svg_intrinsic(&scene).unwrap_or((scene.width_pt, scene.height_pt));
            return Some(BackgroundImageContent {
                scene: Some(crate::svg::new_svg_scene(&scene)),
                scene_w: scene.width_pt,
                scene_h: scene.height_pt,
                intrinsic_w: iw,
                intrinsic_h: ih,
                ..Default::default()
            });
        }
        let img = self.image(reference)?;
        let (w, h) = (f64::from(img.width), f64::from(img.height));
        (w > 0.0 && h > 0.0).then(|| BackgroundImageContent {
            img: Some(img),
            intrinsic_w: w,
            intrinsic_h: h,
            ..Default::default()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // CSS Backgrounds 3 §3.6: `right 10px` is 10px from the right edge, the
    // whole free space less 10px; a gradient centre from the end edge is the
    // tile size less the offset.
    #[test]
    fn offsets_from_the_end_edge() {
        let px = |v| Length::new(v, LengthUnit::Px);
        assert_eq!(pos_axis(px(10.0), true, 16.0), (1.0, -10.0));
        assert_eq!(pos_axis(px(10.0), false, 16.0), (0.0, 10.0));
        assert_eq!(
            pos_axis(Length::new(1.0, LengthUnit::Em), true, 16.0),
            (1.0, -16.0)
        );
        assert_eq!(
            pos_axis(Length::new(25.0, LengthUnit::Percent), false, 16.0),
            (0.25, 0.0)
        );
        assert_eq!(center_axis(px(10.0), true, 16.0, 100.0), 90.0);
        assert_eq!(center_axis(px(10.0), false, 16.0, 100.0), 10.0);
    }
}
