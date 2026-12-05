//! Crop rectangles for image output of an exact size (Go `pkg/crop`).
//!
//! The raster options fit a page in a box and keep its aspect, so they
//! cannot give an image of exactly N × N pixels from a page that is not
//! square. A crop fills the target and discards what falls outside.
//! [`rect`] chooses the rectangle; [`scale`] takes it out and resizes it.

use omnidoc_render::{AlphaKind, Pixmap};

use crate::{Error, ErrorKind};

/// How the crop rectangle is placed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Strategy {
    /// The crop is centred.
    #[default]
    Center,
    /// Against the top edge; the horizontal position is centred.
    North,
    /// Against the bottom edge; the horizontal position is centred.
    South,
    /// Against the right edge; the vertical position is centred.
    East,
    /// Against the left edge; the vertical position is centred.
    West,
    /// The window with the highest score on the content of the image.
    Saliency,
    /// [`Options::rect`], clamped to the image. This is how a caller
    /// applies a crop that a person chose.
    Rect,
}

/// A rectangle of pixels (Go `image.Rectangle`): `x0..x1` × `y0..y1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Rect {
    pub x0: i32,
    pub y0: i32,
    pub x1: i32,
    pub y1: i32,
}

impl Rect {
    pub fn new(x0: i32, y0: i32, x1: i32, y1: i32) -> Rect {
        Rect { x0, y0, x1, y1 }
    }

    pub fn width(&self) -> i32 {
        self.x1 - self.x0
    }

    pub fn height(&self) -> i32 {
        self.y1 - self.y0
    }

    pub fn is_empty(&self) -> bool {
        self.x0 >= self.x1 || self.y0 >= self.y1
    }

    /// Go `Rectangle.Intersect`: the empty rectangle if they do not touch.
    pub fn intersect(&self, o: &Rect) -> Rect {
        let r = Rect {
            x0: self.x0.max(o.x0),
            y0: self.y0.max(o.y0),
            x1: self.x1.min(o.x1),
            y1: self.y1.min(o.y1),
        };
        if r.is_empty() {
            Rect::default()
        } else {
            r
        }
    }
}

/// Go `Rectangle.String`: `(x0,y0)-(x1,y1)`.
impl std::fmt::Display for Rect {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "({},{})-({},{})", self.x0, self.y0, self.x1, self.y1)
    }
}

/// The weights of the saliency score. `None` takes the default; `Some(0.0)`
/// turns the term off.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Weights {
    /// Sobel edge energy: detail over flat regions. The main term; 1.0.
    pub edge: Option<f64>,
    /// The distance of the colour from grey; 0.3.
    pub saturation: Option<f64>,
    /// The YCbCr skin box; 0.5. Do not make it larger than `edge` (see the
    /// note on the skin term in [`score_map`]).
    pub skin: Option<f64>,
    /// The radial centre prior; 0.3.
    pub center: Option<f64>,
}

const DEFAULT_EDGE_WEIGHT: f64 = 1.0;
const DEFAULT_SATURATION_WEIGHT: f64 = 0.3;
const DEFAULT_SKIN_WEIGHT: f64 = 0.5;
const DEFAULT_CENTER_WEIGHT: f64 = 0.3;

impl Weights {
    /// Go `DefaultWeights`: each weight set to its default, for a caller
    /// that changes one term.
    pub fn defaults() -> Weights {
        Weights {
            edge: Some(DEFAULT_EDGE_WEIGHT),
            saturation: Some(DEFAULT_SATURATION_WEIGHT),
            skin: Some(DEFAULT_SKIN_WEIGHT),
            center: Some(DEFAULT_CENTER_WEIGHT),
        }
    }
}

/// The options of [`rect`] and [`scale`].
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Options {
    pub strategy: Strategy,
    /// The target size in pixels; both must be more than 0. They set the
    /// aspect of the crop: [`rect`] gives the largest window of that aspect
    /// that fits the image, and [`scale`] resizes it to this size.
    pub width: u32,
    pub height: u32,
    /// The crop for [`Strategy::Rect`], in the pixels of the image.
    pub rect: Rect,
    /// Used only by [`Strategy::Saliency`].
    pub weights: Weights,
}

/// The largest output of [`scale`], in pixels (Go has no limit). The work
/// buffers of the resize take up to 32 bytes for each output pixel.
pub const MAX_OUTPUT_PIXELS: u64 = 1 << 24;

/// The largest image that [`Strategy::Saliency`] scores, in pixels (Go has
/// no limit). The score takes 24 bytes for each pixel.
pub const MAX_SALIENCY_PIXELS: u64 = 1 << 24;

fn invalid(message: String) -> Error {
    Error::new(ErrorKind::InvalidSize, message)
}

/// Go `crop.Rect`: the crop rectangle of `img`. The result is always in the
/// image.
pub fn rect(img: &Pixmap, opts: &Options) -> Result<Rect, Error> {
    if opts.width == 0 || opts.height == 0 {
        return Err(invalid(format!(
            "crop: {}x{}: crop: width and height must be positive",
            opts.width, opts.height
        )));
    }
    let b = bounds(img);
    if b.is_empty() {
        return Err(invalid(
            "crop: source image is empty: crop: width and height must be positive".into(),
        ));
    }
    if opts.strategy == Strategy::Rect {
        let r = opts.rect.intersect(&b);
        if r.is_empty() {
            return Err(invalid(format!(
                "crop: rect {} does not intersect bounds {b}: crop: width and height must be positive",
                opts.rect
            )));
        }
        return Ok(r);
    }
    let win = fit_window(b, opts.width, opts.height);
    if opts.strategy == Strategy::Saliency {
        if u64::from(img.width) * u64::from(img.height) > MAX_SALIENCY_PIXELS {
            return Err(invalid(format!(
                "crop: {}x{} image is over the saliency limit of {MAX_SALIENCY_PIXELS} pixels",
                img.width, img.height
            )));
        }
        return Ok(saliency_rect(img, win, &opts.weights));
    }
    Ok(anchor_window(b, win, opts.strategy))
}

fn bounds(img: &Pixmap) -> Rect {
    // A Pixmap is at most 2^27 pixels on each side in practice; a larger
    // side does not fit i32 and is read as empty.
    match (i32::try_from(img.width), i32::try_from(img.height)) {
        (Ok(w), Ok(h)) => Rect::new(0, 0, w, h),
        _ => Rect::default(),
    }
}

/// Go `fitWindow`: the largest window of the ratio `w`:`h` in `bounds`.
fn fit_window(bounds: Rect, w: u32, h: u32) -> (i32, i32) {
    let (bw, bh) = (i64::from(bounds.width()), i64::from(bounds.height()));
    let (w, h) = (i64::from(w), i64::from(h));
    let (x, y) = if bw * h > w * bh {
        (bh * w / h, bh)
    } else {
        (bw, bw * h / w)
    };
    // In bounds by construction; the clamps keep each strategy in bounds
    // if the ratio arithmetic slips, and a tiny source can give 0.
    let x = x.min(bw).max(1) as i32;
    let y = y.min(bh).max(1) as i32;
    (x, y)
}

/// Go `anchorWindow`: a window of size `win` in `bounds`, placed by the
/// strategy. The axis that the strategy does not set is centred.
fn anchor_window(bounds: Rect, win: (i32, i32), s: Strategy) -> Rect {
    let slack_x = bounds.width() - win.0;
    let slack_y = bounds.height() - win.1;
    let (mut off_x, mut off_y) = (slack_x / 2, slack_y / 2);
    match s {
        Strategy::North => off_y = 0,
        Strategy::South => off_y = slack_y,
        Strategy::West => off_x = 0,
        Strategy::East => off_x = slack_x,
        _ => {}
    }
    let (x0, y0) = (bounds.x0 + off_x, bounds.y0 + off_y);
    Rect::new(x0, y0, x0 + win.0, y0 + win.1)
}

/// The sliding stride, as a part of the smaller side of the window.
const CANDIDATE_STEP_FRACTION: i32 = 16;

/// Go `saliencyRect`: the candidate window with the highest mean score.
/// The centred window wins a tie. Go scores the rows on several threads
/// and keeps, on a tie between two other windows, the one whose thread
/// finishes first; Rust scores in order and keeps the first.
fn saliency_rect(img: &Pixmap, win: (i32, i32), weights: &Weights) -> Rect {
    let b = bounds(img);
    let (w, h) = (b.width() as usize, b.height() as usize);
    let sum = Integral::new(&score_map(img, weights), w, h);
    let step = (win.0.min(win.1) / CANDIDATE_STEP_FRACTION).max(1);
    let mut best = anchor_window(b, win, Strategy::Center);
    let mut best_score = sum.mean(best);
    let mut oy = 0;
    while oy <= b.height() - win.1 {
        let mut ox = 0;
        while ox <= b.width() - win.0 {
            let r = Rect::new(ox, oy, ox + win.0, oy + win.1);
            let s = sum.mean(r);
            if s > best_score {
                (best, best_score) = (r, s);
            }
            ox += step;
        }
        oy += step;
    }
    best
}

/// Go `color.RGBA()` of a pixel, shifted to 8 bits: premultiplied.
fn premultiplied8(px: &[u8], alpha: AlphaKind) -> [u32; 3] {
    let c = |v: u8| -> u32 {
        match alpha {
            AlphaKind::Premultiplied => u32::from(v),
            AlphaKind::Straight => (u32::from(v) * 0x101 * u32::from(px[3]) / 0xff) >> 8,
        }
    };
    [c(px[0]), c(px[1]), c(px[2])]
}

/// Go `scoreMap`: the saliency score of each pixel, row by row.
///
/// On the skin term: the published YCbCr skin ranges are mostly tuned on
/// lighter skin and give darker skin less weight. Two choices reduce this:
/// the Cb/Cr box is wide and does not use luma, and the skin weight is less
/// than the edge weight, so skin moves the crop but does not decide it.
fn score_map(img: &Pixmap, weights: &Weights) -> Vec<f64> {
    let (w, h) = (img.width as usize, img.height as usize);
    let ew = weights.edge.unwrap_or(DEFAULT_EDGE_WEIGHT);
    let sw = weights.saturation.unwrap_or(DEFAULT_SATURATION_WEIGHT);
    let kw = weights.skin.unwrap_or(DEFAULT_SKIN_WEIGHT);
    let cw = weights.center.unwrap_or(DEFAULT_CENTER_WEIGHT);

    let mut luma = vec![0.0; w * h];
    let mut flat = vec![0.0; w * h];
    for (i, px) in img.data.chunks_exact(4).enumerate() {
        let [r, g, bl] = premultiplied8(px, img.alpha).map(f64::from);
        // Rec. 601 luma, as the YCbCr conversion of Go `image/color`.
        luma[i] = 0.299 * r + 0.587 * g + 0.114 * bl;
        let maxc = r.max(g.max(bl));
        let minc = r.min(g.min(bl));
        let sat = if maxc > 0.0 {
            (maxc - minc) / maxc
        } else {
            0.0
        };
        let cb = -0.169 * r - 0.331 * g + 0.5 * bl + 128.0;
        let cr = 0.5 * r - 0.419 * g - 0.081 * bl + 128.0;
        let skin = if (77.0..=133.0).contains(&cb) && (133.0..=177.0).contains(&cr) {
            1.0
        } else {
            0.0
        };
        flat[i] = sw * sat + kw * skin;
    }

    let (cxf, cyf) = ((w as f64 - 1.0) / 2.0, (h as f64 - 1.0) / 2.0);
    let max_dist = cxf.hypot(cyf);
    let mut out = vec![0.0; w * h];
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            let mut edge = 0.0;
            if x > 0 && y > 0 && x < w - 1 && y < h - 1 {
                let gx = luma[i - w + 1] + 2.0 * luma[i + 1] + luma[i + w + 1]
                    - luma[i - w - 1]
                    - 2.0 * luma[i - 1]
                    - luma[i + w - 1];
                let gy = luma[i + w - 1] + 2.0 * luma[i + w] + luma[i + w + 1]
                    - luma[i - w - 1]
                    - 2.0 * luma[i - w]
                    - luma[i - w + 1];
                // About [0, 1]: the largest |g| is 4 × 255.
                edge = gx.hypot(gy) / 1020.0;
            }
            let center = if max_dist > 0.0 {
                1.0 - (x as f64 - cxf).hypot(y as f64 - cyf) / max_dist
            } else {
                0.0
            };
            out[i] = ew * edge + flat[i] + cw * center;
        }
    }
    out
}

/// Go `integral`: a summed-area table for the mean of a rectangle.
struct Integral {
    w: usize,
    sum: Vec<f64>,
}

impl Integral {
    fn new(score: &[f64], w: usize, h: usize) -> Integral {
        let mut s = vec![0.0; (w + 1) * (h + 1)];
        for y in 0..h {
            let mut row = 0.0;
            for x in 0..w {
                row += score[y * w + x];
                s[(y + 1) * (w + 1) + x + 1] = s[y * (w + 1) + x + 1] + row;
            }
        }
        Integral { w, sum: s }
    }

    /// The mean score over `r`, which is in the image.
    fn mean(&self, r: Rect) -> f64 {
        let stride = self.w + 1;
        let at = |x: i32, y: i32| self.sum[y as usize * stride + x as usize];
        let total = at(r.x1, r.y1) - at(r.x1, r.y0) - at(r.x0, r.y1) + at(r.x0, r.y0);
        let area = f64::from(r.width() * r.height());
        if area == 0.0 {
            0.0
        } else {
            total / area
        }
    }
}

/// Go `crop.Scale`: the crop of `img`, resized to exactly
/// `opts.width` × `opts.height` (premultiplied alpha).
pub fn scale(img: &Pixmap, opts: &Options) -> Result<Pixmap, Error> {
    scale_rect(img, opts).map(|(p, _)| p)
}

/// Go `crop.ScaleRect`: [`scale`], and the rectangle of `img` that it
/// cropped. For [`Strategy::Saliency`] the rectangle comes from the content;
/// pass it back with [`Strategy::Rect`] to make the same crop again.
///
/// The resampling is Catmull-Rom (Go `x/image/draw.CatmullRom` with the
/// `Src` operator). A source smaller than the target is made larger.
pub fn scale_rect(img: &Pixmap, opts: &Options) -> Result<(Pixmap, Rect), Error> {
    let r = rect(img, opts)?;
    if u64::from(opts.width) * u64::from(opts.height) > MAX_OUTPUT_PIXELS {
        return Err(invalid(format!(
            "crop: {}x{} is over the limit of {MAX_OUTPUT_PIXELS} pixels",
            opts.width, opts.height
        )));
    }
    Ok((catmull_rom(img, r, opts.width, opts.height), r))
}

/// Go `CatmullRom.At`.
fn catmull_rom_at(t: f64) -> f64 {
    if t < 1.0 {
        (1.5 * t - 2.5) * t * t + 1.0
    } else {
        ((-0.5 * t + 2.5) * t - 4.0) * t + 2.0
    }
}

const SUPPORT: f64 = 2.0;

/// The source columns (or rows) of one destination column (or row): a
/// range of `Distrib::contribs` and the inverse of their total weight.
struct Source {
    i: usize,
    j: usize,
    /// The range of source coordinates in the kernel (before the weights
    /// of 0 are dropped). Both ends grow with the destination coordinate.
    lo: usize,
    hi: usize,
    inv_total_weight: f64,
    inv_total_weight_ffff: f64,
}

/// Go `distrib`.
struct Distrib {
    sources: Vec<Source>,
    /// The source coordinate and its weight.
    contribs: Vec<(usize, f64)>,
}

/// Go `newDistrib`: `sw` source columns (or rows) over `dw` destination
/// columns (or rows).
fn new_distrib(dw: u32, sw: u32) -> Distrib {
    let scale = f64::from(sw) / f64::from(dw);
    let (mut half_width, mut arg_scale) = (SUPPORT, 1.0);
    // When the image is made smaller, the kernel is wider so that each
    // source pixel is used.
    if scale > 1.0 {
        half_width *= scale;
        arg_scale = 1.0 / scale;
    }
    let sw = i64::from(sw);
    let mut sources = Vec::with_capacity(dw as usize);
    let mut contribs = Vec::new();
    for x in 0..dw {
        let center = (f64::from(x) + 0.5) * scale - 0.5;
        let i = ((center - half_width).floor() as i64).max(0);
        let mut j = (center + half_width).ceil() as i64;
        if j > sw {
            j = sw.max(i);
        }
        let l = contribs.len();
        let mut total = 0.0;
        for coord in i..j {
            let t = ((center - coord as f64) * arg_scale).abs();
            if t >= SUPPORT {
                continue;
            }
            let weight = catmull_rom_at(t);
            if weight == 0.0 {
                continue;
            }
            total += weight;
            contribs.push((coord as usize, weight));
        }
        let inv = 1.0 / total;
        sources.push(Source {
            i: l,
            j: contribs.len(),
            lo: i as usize,
            hi: j as usize,
            inv_total_weight: inv,
            inv_total_weight_ffff: inv / 65535.0,
        });
    }
    Distrib { sources, contribs }
}

/// Go `ftou`: [0, 1] to [0, 0xffff].
fn ftou(f: f64) -> u16 {
    let i = (65535.0 * f + 0.5) as i32;
    i.clamp(0, 0xffff) as u16
}

/// Go `kernelScaler.Scale` with `scaleX_RGBA` (or `scaleX_NRGBA`) and
/// `scaleY_RGBA_Src`, for the source rectangle `sr` of `img`.
///
/// Go makes the horizontal pass of each source row into a buffer of
/// `dw` × `sh` pixels, and then the vertical pass. Here each source row is
/// made once and added at once to the destination rows that use it, in
/// the same order, so the sums are the same; only the destination rows
/// that are not complete are kept.
fn catmull_rom(img: &Pixmap, sr: Rect, dw: u32, dh: u32) -> Pixmap {
    let (sw, sh) = (sr.width() as u32, sr.height() as u32);
    let horizontal = new_distrib(dw, sw);
    let vertical = new_distrib(dh, sh);
    let (dwu, dhu) = (dw as usize, dh as usize);
    let mut out = Pixmap::new(dw, dh, AlphaKind::Premultiplied);
    // The sums of the open destination rows: those whose kernel range has
    // started and not ended.
    let mut acc: std::collections::VecDeque<Vec<[f64; 4]>> = std::collections::VecDeque::new();
    // The destination rows from `first` to `first + acc.len()` are open.
    let mut first = 0usize;
    let mut row = vec![[0.0f64; 4]; dwu];
    let stride = img.width as usize * 4;
    let mut next_row = 0usize;
    for y in 0..sh as usize {
        // The horizontal pass of source row y.
        let base = (sr.y0 as usize + y) * stride;
        for (t, s) in horizontal.sources.iter().enumerate() {
            let mut p = [0.0f64; 4];
            for &(coord, weight) in &horizontal.contribs[s.i..s.j] {
                let pi = base + (sr.x0 as usize + coord) * 4;
                let px = &img.data[pi..pi + 4];
                let a = u32::from(px[3]) * 0x101;
                let c = |v: u8| match img.alpha {
                    AlphaKind::Premultiplied => u32::from(v) * 0x101,
                    AlphaKind::Straight => u32::from(v) * a / 0xff,
                };
                p[0] += f64::from(c(px[0])) * weight;
                p[1] += f64::from(c(px[1])) * weight;
                p[2] += f64::from(c(px[2])) * weight;
                p[3] += f64::from(a) * weight;
            }
            row[t] = p.map(|v| v * s.inv_total_weight_ffff);
        }
        // Open each destination row whose range starts at or before y.
        while next_row < dhu {
            if vertical.sources[next_row].lo > y {
                break;
            }
            acc.push_back(vec![[0.0; 4]; dwu]);
            next_row += 1;
        }
        // Add row y to each open destination row that uses it.
        for (k, a) in acc.iter_mut().enumerate() {
            let s = &vertical.sources[first + k];
            if let Some(&(_, weight)) = vertical.contribs[s.i..s.j].iter().find(|c| c.0 == y) {
                for (dst, p) in a.iter_mut().zip(&row) {
                    for ch in 0..4 {
                        dst[ch] += p[ch] * weight;
                    }
                }
            }
        }
        // Write and close the rows whose range ends at y.
        while let Some(front) = acc.front() {
            let s = &vertical.sources[first];
            if s.hi > y + 1 {
                break;
            }
            write_row(&mut out, first, front, s.inv_total_weight);
            acc.pop_front();
            first += 1;
        }
    }
    // A row whose range is empty (not possible for a crop that is not
    // empty) is written as it is.
    while next_row < dhu {
        acc.push_back(vec![[0.0; 4]; dwu]);
        next_row += 1;
    }
    for a in acc {
        let s = &vertical.sources[first];
        write_row(&mut out, first, &a, s.inv_total_weight);
        first += 1;
    }
    out
}

fn write_row(out: &mut Pixmap, y: usize, acc: &[[f64; 4]], inv: f64) {
    let w = out.width as usize;
    for (x, p) in acc.iter().enumerate() {
        let [mut r, mut g, mut b, a] = *p;
        r = r.min(a);
        g = g.min(a);
        b = b.min(a);
        let i = (y * w + x) * 4;
        out.data[i] = (ftou(r * inv) >> 8) as u8;
        out.data[i + 1] = (ftou(g * inv) >> 8) as u8;
        out.data[i + 2] = (ftou(b * inv) >> 8) as u8;
        out.data[i + 3] = (ftou(a * inv) >> 8) as u8;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn img(w: u32, h: u32) -> Pixmap {
        let mut p = Pixmap::new(w, h, AlphaKind::Premultiplied);
        for (i, px) in p.data.chunks_exact_mut(4).enumerate() {
            let (x, y) = (i as u32 % w, i as u32 / w);
            px.copy_from_slice(&[(x * 7) as u8, (y * 5) as u8, ((x + y) * 3) as u8, 255]);
        }
        p
    }

    /// Go's two-pass resize, with the full buffer, for the test.
    fn two_pass(img: &Pixmap, sr: Rect, dw: u32, dh: u32) -> Pixmap {
        let (sw, sh) = (sr.width() as u32, sr.height() as u32);
        let hz = new_distrib(dw, sw);
        let vt = new_distrib(dh, sh);
        let stride = img.width as usize * 4;
        let mut tmp = vec![[0.0f64; 4]; dw as usize * sh as usize];
        let mut t = 0;
        for y in 0..sh as usize {
            for s in &hz.sources {
                let mut p = [0.0f64; 4];
                for &(c, w) in &hz.contribs[s.i..s.j] {
                    let pi = (sr.y0 as usize + y) * stride + (sr.x0 as usize + c) * 4;
                    for (ch, v) in p.iter_mut().enumerate() {
                        *v += f64::from(u32::from(img.data[pi + ch]) * 0x101) * w;
                    }
                }
                tmp[t] = p.map(|v| v * s.inv_total_weight_ffff);
                t += 1;
            }
        }
        let mut out = Pixmap::new(dw, dh, AlphaKind::Premultiplied);
        for dx in 0..dw as usize {
            for (dy, s) in vt.sources.iter().enumerate() {
                let mut p = [0.0f64; 4];
                for &(c, w) in &vt.contribs[s.i..s.j] {
                    let q = tmp[c * dw as usize + dx];
                    for ch in 0..4 {
                        p[ch] += q[ch] * w;
                    }
                }
                let mut one = vec![[0.0; 4]; dw as usize];
                one[dx] = p;
                let mut row = Pixmap::new(dw, 1, AlphaKind::Premultiplied);
                write_row(&mut row, 0, &one, s.inv_total_weight);
                let i = (dy * dw as usize + dx) * 4;
                out.data[i..i + 4].copy_from_slice(&row.data[dx * 4..dx * 4 + 4]);
            }
        }
        out
    }

    #[test]
    fn streamed_resize_is_the_two_pass_resize() {
        let src = img(37, 29);
        for (sr, dw, dh) in [
            (Rect::new(0, 0, 37, 29), 10, 10),
            (Rect::new(3, 2, 30, 27), 64, 50),
            (Rect::new(0, 0, 37, 29), 37, 29),
            (Rect::new(5, 5, 6, 6), 4, 3),
            (Rect::new(0, 0, 37, 29), 1, 1),
            (Rect::new(0, 0, 37, 1), 9, 40),
        ] {
            assert_eq!(
                catmull_rom(&src, sr, dw, dh).data,
                two_pass(&src, sr, dw, dh).data,
                "{sr} to {dw}x{dh}"
            );
        }
    }

    #[test]
    fn integral_mean() {
        // 3 × 2 scores 1..6.
        let sum = Integral::new(&[1.0, 2.0, 3.0, 4.0, 5.0, 6.0], 3, 2);
        assert_eq!(sum.mean(Rect::new(0, 0, 3, 2)), 3.5);
        assert_eq!(sum.mean(Rect::new(1, 1, 3, 2)), 5.5);
        assert_eq!(sum.mean(Rect::new(1, 0, 2, 2)), 3.5);
        assert_eq!(sum.mean(Rect::new(2, 1, 2, 2)), 0.0);
    }

    #[test]
    fn windows() {
        let b = Rect::new(0, 0, 400, 300);
        assert_eq!(fit_window(b, 100, 100), (300, 300));
        assert_eq!(fit_window(b, 1, 1000), (1, 300));
        assert_eq!(fit_window(Rect::new(0, 0, 3, 1), 1, 1000), (1, 1));
        let win = (300, 300);
        assert_eq!(
            anchor_window(b, win, Strategy::Center),
            Rect::new(50, 0, 350, 300)
        );
        assert_eq!(
            anchor_window(b, win, Strategy::West),
            Rect::new(0, 0, 300, 300)
        );
        assert_eq!(
            anchor_window(b, win, Strategy::East),
            Rect::new(100, 0, 400, 300)
        );
        let tall = (400, 100);
        assert_eq!(
            anchor_window(b, tall, Strategy::North),
            Rect::new(0, 0, 400, 100)
        );
        assert_eq!(
            anchor_window(b, tall, Strategy::South),
            Rect::new(0, 200, 400, 300)
        );
    }

    #[test]
    fn errors_and_limits() {
        let src = img(10, 10);
        let opts = |w, h| Options {
            width: w,
            height: h,
            ..Default::default()
        };
        assert_eq!(
            rect(&src, &opts(0, 5)).unwrap_err().kind(),
            ErrorKind::InvalidSize
        );
        let e = rect(
            &src,
            &Options {
                strategy: Strategy::Rect,
                rect: Rect::new(20, 20, 30, 30),
                ..opts(5, 5)
            },
        )
        .unwrap_err();
        assert_eq!(
            e.to_string(),
            "crop: rect (20,20)-(30,30) does not intersect bounds (0,0)-(10,10): crop: width and height must be positive"
        );
        assert_eq!(
            rect(
                &src,
                &Options {
                    strategy: Strategy::Rect,
                    rect: Rect::new(-5, 2, 4, 30),
                    ..opts(5, 5)
                }
            )
            .unwrap(),
            Rect::new(0, 2, 4, 10)
        );
        assert!(scale(&src, &opts(1 << 13, 1 << 12)).is_err());
        let big = Pixmap::new(4097, 4096, AlphaKind::Premultiplied);
        let sal = Options {
            strategy: Strategy::Saliency,
            ..opts(5, 5)
        };
        assert!(rect(&big, &sal).is_err());
    }

    #[test]
    fn saliency_finds_the_detail() {
        // A flat image with a checkered patch at the right: the window
        // moves to it. With all weights 0, the centred window wins the tie.
        let mut p = Pixmap::new(200, 50, AlphaKind::Premultiplied);
        for (i, px) in p.data.chunks_exact_mut(4).enumerate() {
            let (x, y) = (i % 200, i / 200);
            let v = if x >= 160 && (x / 2 + y / 2) % 2 == 0 {
                255
            } else {
                128
            };
            px.copy_from_slice(&[v, v, v, 255]);
        }
        let opts = Options {
            strategy: Strategy::Saliency,
            width: 1,
            height: 1,
            ..Default::default()
        };
        assert_eq!(rect(&p, &opts).unwrap().x1, 200);
        let off = Options {
            weights: Weights {
                edge: Some(0.0),
                saturation: Some(0.0),
                skin: Some(0.0),
                center: Some(0.0),
            },
            ..opts
        };
        assert_eq!(rect(&p, &off).unwrap(), Rect::new(75, 0, 125, 50));
    }
}
