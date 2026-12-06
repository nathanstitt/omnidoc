//! Background images and gradients. Port of Go `background.go` and
//! `gradient.go`.

use std::sync::Arc;

use omnidoc_layout::{
    BackgroundGradient, BackgroundImageItem, GradientKind, GradientStop, TileRepeat,
};
use omnidoc_raster::Shading;
use omnidoc_render::{BlendMode, Device, Matrix, ShadingStop, SpreadMode};

use crate::clip_rect;

/// The limit of tiles for one background.
const MAX_BACKGROUND_TILES: usize = 100_000;

/// One axis of a background: the positioning area and the clip, each as
/// its start and its end.
struct Axis {
    area: (f64, f64),
    clip: (f64, f64),
}

/// The positions of the tiles of `tile` length on one axis (CSS Backgrounds
/// 3 §2.4). `start` is the position of the tile from `background-position`.
/// `space` puts as many whole tiles as fit in the area, the first and the
/// last at its edges, and repeats them over the clip; with room for one
/// tile only, it is one tile at `start`.
fn axis_positions(repeat: TileRepeat, start: f64, tile: f64, axis: &Axis) -> Vec<f64> {
    let (clip_lo, clip_hi) = axis.clip;
    match repeat {
        TileRepeat::NoRepeat => vec![start],
        TileRepeat::Repeat | TileRepeat::Round => tile_positions(start, tile, clip_lo, clip_hi),
        TileRepeat::Space => {
            let (lo, hi) = axis.area;
            // A small tolerance, so that an exact fit is not lost to
            // rounding.
            let n = ((hi - lo + 1e-9) / tile).floor();
            if n < 2.0 {
                return vec![start];
            }
            let gap = (hi - lo - n * tile) / (n - 1.0);
            tile_positions(lo, tile + gap, clip_lo, clip_hi)
        }
    }
}

/// The positions of repeated tiles on one axis, `step` apart, one of them
/// at `start`: from the first tile that reaches the clip to the end of the
/// clip.
fn tile_positions(start: f64, step: f64, clip_lo: f64, clip_hi: f64) -> Vec<f64> {
    if step <= 0.0 {
        return vec![start];
    }
    let first = start - ((start - clip_lo) / step).ceil() * step;
    let mut out = Vec::new();
    let mut x = first;
    while x < clip_hi {
        out.push(x);
        if out.len() > MAX_BACKGROUND_TILES {
            break;
        }
        x += step;
    }
    if out.is_empty() {
        out.push(first);
    }
    out
}

pub(crate) fn paint_background_image(dev: &mut dyn Device, it: &BackgroundImageItem, mat: Matrix) {
    if it.img.is_none() && it.scene.is_none() && it.gradient.is_none() {
        return;
    }
    if it.intrinsic_w <= 0.0
        || it.intrinsic_h <= 0.0
        || it.clip_w <= 0.0
        || it.clip_h <= 0.0
        || it.origin_w <= 0.0
        || it.origin_h <= 0.0
    {
        return;
    }
    let (tw, th) = it.tile_size();
    if tw <= 0.0 || th <= 0.0 {
        return;
    }
    let offset = |frac: f64, px: f64, origin: f64, tile: f64| (origin - tile) * frac + px;
    let x0 = it.origin_x + offset(it.pos_x_frac, it.pos_x_px, it.origin_w, tw);
    let y0 = it.origin_y + offset(it.pos_y_frac, it.pos_y_px, it.origin_h, th);
    let x_axis = Axis {
        area: (it.origin_x, it.origin_x + it.origin_w),
        clip: (it.clip_x, it.clip_x + it.clip_w),
    };
    let y_axis = Axis {
        area: (it.origin_y, it.origin_y + it.origin_h),
        clip: (it.clip_y, it.clip_y + it.clip_h),
    };
    let xs = axis_positions(it.repeat_x, x0, tw, &x_axis);
    let ys = axis_positions(it.repeat_y, y0, th, &y_axis);
    dev.save();
    clip_rect(
        dev,
        mat,
        it.clip_x,
        it.clip_y,
        it.clip_x + it.clip_w,
        it.clip_y + it.clip_h,
    );
    let tiles = ys.iter().flat_map(|ty| xs.iter().map(move |tx| (*tx, *ty)));
    for (tx, ty) in tiles.take(MAX_BACKGROUND_TILES) {
        if let Some(gradient) = &it.gradient {
            paint_gradient_tile(dev, gradient, tx, ty, tw, th, mat);
        } else if let Some(scene) = &it.scene {
            if it.scene_w > 0.0 && it.scene_h > 0.0 {
                let ctm = Matrix::scale(tw / it.scene_w, th / it.scene_h)
                    .then(Matrix::translate(tx, ty))
                    .then(mat);
                scene.draw_vector(dev, ctm);
            }
        } else if let Some(img) = &it.img {
            let image_matrix = Matrix::scale(tw, -th).then(Matrix::translate(tx, ty + th));
            dev.draw_image(img, image_matrix.then(mat), 1.0, BlendMode::Normal);
        }
    }
    dev.restore();
}

fn paint_gradient_tile(
    dev: &mut dyn Device,
    g: &BackgroundGradient,
    tx: f64,
    ty: f64,
    tw: f64,
    th: f64,
    mat: Matrix,
) {
    if g.stops.is_empty() || tw <= 0.0 || th <= 0.0 {
        return;
    }
    let stops: Vec<ShadingStop> = g
        .stops
        .iter()
        .map(|s| ShadingStop {
            offset: s.pos,
            color: s.color,
        })
        .collect();
    let spread = if g.repeating {
        SpreadMode::Repeat
    } else {
        SpreadMode::Pad
    };
    let ramp_stops = g.stops.clone();
    let ramp = Arc::new(move |t: f64| ramp_color(&ramp_stops, t).to_vec());
    // A radial gradient is a unit circle, scaled to the ellipse.
    let (shader, local) = match g.kind {
        GradientKind::Radial => {
            if g.rx <= 0.0 || g.ry <= 0.0 {
                return;
            }
            let local = Matrix::scale(g.rx, g.ry).then(Matrix::translate(g.cx, g.cy));
            (
                Shading::new_radial([0.0, 0.0, 0.0, 0.0, 0.0, 1.0], ramp, stops, spread),
                local,
            )
        }
        GradientKind::Linear => {
            if g.x0 == g.x1 && g.y0 == g.y1 {
                return;
            }
            (
                Shading::new_axial([g.x0, g.y0, g.x1, g.y1], ramp, stops, spread),
                Matrix::IDENTITY,
            )
        }
    };
    dev.save();
    clip_rect(dev, mat, tx, ty, tx + tw, ty + th);
    dev.fill_shading(
        &shader,
        local.then(Matrix::translate(tx, ty)).then(mat),
        BlendMode::Normal,
    );
    dev.restore();
}

/// The colour at `t` between the stops, as straight `r g b a` in 0 to 1.
/// The colours are mixed premultiplied.
fn ramp_color(stops: &[GradientStop], t: f64) -> [f64; 4] {
    let straight = |s: &GradientStop| {
        [s.color.r, s.color.g, s.color.b, s.color.a].map(|v| f64::from(v) / 255.0)
    };
    let (Some(first), Some(last)) = (stops.first(), stops.last()) else {
        return [0.0; 4];
    };
    if stops.len() == 1 || t <= first.pos {
        return straight(first);
    }
    if t >= last.pos {
        return straight(last);
    }
    let Some(i) = (1..stops.len()).find(|&i| t <= stops[i].pos) else {
        return straight(last);
    };
    let (a, b) = (&stops[i - 1], &stops[i]);
    let span = b.pos - a.pos;
    if span <= 0.0 {
        return straight(b);
    }
    let f = (t - a.pos) / span;
    let (ca, cb) = (straight(a), straight(b));
    let lerp = |x: f64, y: f64| x + f * (y - x);
    let alpha = lerp(ca[3], cb[3]);
    if alpha <= 0.0 {
        return [0.0; 4];
    }
    let channel = |c: usize| (lerp(ca[c] * ca[3], cb[c] * cb[3]) / alpha).clamp(0.0, 1.0);
    [channel(0), channel(1), channel(2), alpha.clamp(0.0, 1.0)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use omnidoc_render::Rgba8;

    // Go TestTilePositions.
    #[test]
    fn tiles() {
        let axis = |area, clip| Axis { area, clip };
        let a = axis((0.0, 100.0), (0.0, 100.0));
        assert_eq!(axis_positions(TileRepeat::NoRepeat, 5.0, 10.0, &a), [5.0]);
        assert_eq!(
            tile_positions(5.0, 10.0, 0.0, 30.0),
            [-5.0, 5.0, 15.0, 25.0]
        );
        assert_eq!(tile_positions(40.0, 10.0, 0.0, 15.0), [0.0, 10.0]);
    }

    // CSS Backgrounds 3 §2.4: `space` puts the whole tiles that fit at
    // equal gaps, from edge to edge of the area, and repeats them over the
    // clip; with room for one tile it is one tile at its position.
    #[test]
    fn space_tiles() {
        let a = Axis {
            area: (10.0, 110.0),
            clip: (0.0, 120.0),
        };
        // Three tiles of 30 in 100: gaps of 5.
        assert_eq!(
            axis_positions(TileRepeat::Space, 0.0, 30.0, &a),
            [-25.0, 10.0, 45.0, 80.0, 115.0]
        );
        assert_eq!(axis_positions(TileRepeat::Space, 7.0, 60.0, &a), [7.0]);
    }

    // Go TestGradientRamp: a mix to transparent keeps the colour.
    #[test]
    fn ramp() {
        let stop = |pos, color| GradientStop { pos, color };
        let stops = [
            stop(0.0, Rgba8::new(255, 0, 0, 255)),
            stop(1.0, Rgba8::new(0, 0, 255, 0)),
        ];
        assert_eq!(ramp_color(&stops, 0.5), [1.0, 0.0, 0.0, 0.5]);
        assert_eq!(ramp_color(&stops, -1.0), [1.0, 0.0, 0.0, 1.0]);
        assert_eq!(ramp_color(&stops, 2.0), [0.0, 0.0, 1.0, 0.0]);
    }
}
