//! Device op recordings (port scaffolding).
//!
//! - [`parse`] reads the `.odr` files that the Go recorders write
//!   (`pkg/omnidoc/devicerecord_test.go`; keep the op codes in step with it).
//! - [`replay`] drives a device with a recording.
//! - [`Recorder`] is a device that records the calls it gets.
//! - [`compare`] compares two op streams (parity unit 1).

use std::collections::HashMap;
use std::sync::Arc;

use omnidoc_render::{
    AlphaKind, AlphaMask, BlendMode, Device, FillPaint, FillRule, GlyphFace, GlyphRef, GroupMask,
    IRect, LineCap, LineJoin, MaskPath, Matrix, Path, Pixmap, Rgba8, Shader, StrokePaint,
};

pub struct Recording {
    pub width: u32,
    pub height: u32,
    pub background: Rgba8,
    pub ops: Vec<Op>,
}

pub enum Op {
    Fill(Path, FillPaint),
    Stroke(Path, StrokePaint),
    Image {
        pix: Pixmap,
        ctm: Matrix,
        alpha: f64,
        blend: BlendMode,
    },
    FillGlyph(Path, Rgba8, BlendMode),
    DrawGlyph {
        face: RecFace,
        gid: u16,
        transform: Matrix,
        advance: f64,
        color: Rgba8,
        blend: BlendMode,
    },
    Shading(GridShader, BlendMode),
    PushClip(Path, FillRule),
    BeginGroup,
    EndGroup {
        alpha: f64,
        blend: BlendMode,
        clip: i32,
        soft: i32,
    },
    Save,
    Restore,
    BuildClipMask {
        id: i32,
        paths: Vec<(Path, FillRule)>,
    },
    LumMask {
        size: (u32, u32),
        alpha_only: bool,
        body: Vec<Op>,
        id: i32,
    },
    Offscreen {
        size: (u32, u32),
        body: Vec<Op>,
    },
    DefineMask {
        id: i32,
        mask: GroupMask,
    },
}

/// A face that holds the one outline the recording has for a glyph.
pub struct RecFace(pub Option<Path>);

impl GlyphFace for RecFace {
    fn outline(&self, _gid: u16) -> Option<Path> {
        self.0.clone()
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

/// A shader that reads a device-size grid (5 bytes for each pixel: straight
/// RGBA, then the "paint" flag). Replay uses it with an identity ctm.
pub struct GridShader {
    w: u32,
    h: u32,
    data: Vec<u8>,
}

impl Shader for GridShader {
    fn color_at(&self, x: f64, y: f64) -> Option<Rgba8> {
        if x < 0.0 || y < 0.0 {
            return None;
        }
        let (x, y) = (x as u32, y as u32);
        if x >= self.w || y >= self.h {
            return None;
        }
        let i = (y as usize * self.w as usize + x as usize) * 5;
        let p = &self.data[i..i + 5];
        (p[4] != 0).then(|| Rgba8::new(p[0], p[1], p[2], p[3]))
    }
}

struct Reader<'a> {
    b: &'a [u8],
    pos: usize,
}

type Res<T> = Result<T, String>;

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Res<&'a [u8]> {
        let end = self.pos.checked_add(n).filter(|&e| e <= self.b.len());
        let end = end.ok_or_else(|| format!("truncated at byte {}", self.pos))?;
        let s = &self.b[self.pos..end];
        self.pos = end;
        Ok(s)
    }
    fn u8(&mut self) -> Res<u8> {
        Ok(self.take(1)?[0])
    }
    fn u16(&mut self) -> Res<u16> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }
    fn u32(&mut self) -> Res<u32> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn i32(&mut self) -> Res<i32> {
        Ok(self.u32()? as i32)
    }
    fn f64(&mut self) -> Res<f64> {
        Ok(f64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
    fn rgba(&mut self) -> Res<Rgba8> {
        let p = self.take(4)?;
        Ok(Rgba8::new(p[0], p[1], p[2], p[3]))
    }
    fn blend(&mut self) -> Res<BlendMode> {
        let n = self.u32()? as usize;
        let s = std::str::from_utf8(self.take(n)?).map_err(|e| e.to_string())?;
        // An unknown name is source-over, as in the Go backends.
        Ok(BlendMode::from_pdf_name(s).unwrap_or_default())
    }
    fn matrix(&mut self) -> Res<Matrix> {
        Ok(Matrix {
            a: self.f64()?,
            b: self.f64()?,
            c: self.f64()?,
            d: self.f64()?,
            e: self.f64()?,
            f: self.f64()?,
        })
    }
    fn rule(&mut self) -> Res<FillRule> {
        Ok(if self.u8()? == 1 {
            FillRule::EvenOdd
        } else {
            FillRule::NonZero
        })
    }
    fn size(&mut self) -> Res<(u32, u32)> {
        Ok((self.i32()?.max(0) as u32, self.i32()?.max(0) as u32))
    }
    fn path(&mut self) -> Res<Path> {
        let n = self.u32()?;
        let mut p = Path::new();
        for _ in 0..n {
            let k = self.u8()?;
            match k & 0x7F {
                0 => p.move_to(self.f64()?, self.f64()?),
                1 => p.line_to(self.f64()?, self.f64()?),
                2 => {
                    let v = [
                        self.f64()?,
                        self.f64()?,
                        self.f64()?,
                        self.f64()?,
                        self.f64()?,
                        self.f64()?,
                    ];
                    if k & 0x80 != 0 {
                        p.cube_to_continuation(v[0], v[1], v[2], v[3], v[4], v[5]);
                    } else {
                        p.cube_to(v[0], v[1], v[2], v[3], v[4], v[5]);
                    }
                }
                3 => p.close(),
                other => return Err(format!("bad segment kind {other}")),
            }
        }
        Ok(p)
    }

    /// Reads ops until `end` (which it consumes).
    fn ops(&mut self, end: u8) -> Res<Vec<Op>> {
        let mut out = Vec::new();
        loop {
            let code = self.u8()?;
            if code == end {
                return Ok(out);
            }
            out.push(match code {
                0x01 => {
                    let path = self.path()?;
                    let color = self.rgba()?;
                    let rule = self.rule()?;
                    Op::Fill(
                        path,
                        FillPaint {
                            color,
                            rule,
                            blend: self.blend()?,
                        },
                    )
                }
                0x02 => {
                    let path = self.path()?;
                    let color = self.rgba()?;
                    let width = self.f64()?;
                    let cap = match self.u8()? {
                        1 => LineCap::Round,
                        2 => LineCap::Square,
                        _ => LineCap::Butt,
                    };
                    let join = match self.u8()? {
                        1 => LineJoin::Round,
                        2 => LineJoin::Bevel,
                        _ => LineJoin::Miter,
                    };
                    let miter_limit = self.f64()?;
                    let n = self.u32()?;
                    let dash_array = (0..n).map(|_| self.f64()).collect::<Res<Vec<_>>>()?;
                    let dash_phase = self.f64()?;
                    let blend = self.blend()?;
                    Op::Stroke(
                        path,
                        StrokePaint {
                            color,
                            width,
                            cap,
                            join,
                            miter_limit,
                            dash_array,
                            dash_phase,
                            blend,
                        },
                    )
                }
                0x03 => {
                    let (width, height) = (self.u32()?, self.u32()?);
                    let data = self.take(width as usize * height as usize * 4)?.to_vec();
                    let pix = Pixmap {
                        width,
                        height,
                        alpha: AlphaKind::Straight,
                        data,
                    };
                    Op::Image {
                        pix,
                        ctm: self.matrix()?,
                        alpha: self.f64()?,
                        blend: self.blend()?,
                    }
                }
                0x04 => Op::FillGlyph(self.path()?, self.rgba()?, self.blend()?),
                0x05 => {
                    let outline = self.path()?;
                    Op::DrawGlyph {
                        face: RecFace((!outline.is_empty()).then_some(outline)),
                        gid: self.u16()?,
                        transform: self.matrix()?,
                        advance: self.f64()?,
                        color: self.rgba()?,
                        blend: self.blend()?,
                    }
                }
                0x06 => {
                    let (w, h) = (self.u32()?, self.u32()?);
                    let data = self.take(w as usize * h as usize * 5)?.to_vec();
                    Op::Shading(GridShader { w, h, data }, self.blend()?)
                }
                0x07 => Op::PushClip(self.path()?, self.rule()?),
                0x08 => Op::BeginGroup,
                0x09 => Op::EndGroup {
                    alpha: self.f64()?,
                    blend: self.blend()?,
                    clip: self.i32()?,
                    soft: self.i32()?,
                },
                0x0A => Op::Save,
                0x0B => Op::Restore,
                0x0C => {
                    let id = self.i32()?;
                    let n = self.u32()?;
                    let paths = (0..n)
                        .map(|_| Ok((self.path()?, self.rule()?)))
                        .collect::<Res<Vec<_>>>()?;
                    Op::BuildClipMask { id, paths }
                }
                0x0D => {
                    let size = self.size()?;
                    let alpha_only = self.u8()? != 0;
                    let body = self.ops(0x0E)?;
                    Op::LumMask {
                        size,
                        alpha_only,
                        body,
                        id: self.i32()?,
                    }
                }
                0x0F => {
                    let size = self.size()?;
                    Op::Offscreen {
                        size,
                        body: self.ops(0x10)?,
                    }
                }
                0x11 => {
                    let id = self.i32()?;
                    let rect = IRect {
                        min_x: self.i32()?,
                        min_y: self.i32()?,
                        max_x: self.i32()?,
                        max_y: self.i32()?,
                    };
                    let data = self
                        .take(rect.width() as usize * rect.height() as usize)?
                        .to_vec();
                    Op::DefineMask {
                        id,
                        mask: Arc::new(AlphaMask { rect, data }),
                    }
                }
                other => return Err(format!("unknown op {other:#x} at byte {}", self.pos - 1)),
            });
        }
    }
}

pub fn parse(bytes: &[u8]) -> Result<Recording, String> {
    let mut r = Reader { b: bytes, pos: 0 };
    if r.take(6)? != b"ODRV1\0" {
        return Err("not an ODRV1 file".into());
    }
    let (width, height) = (r.u32()?, r.u32()?);
    let background = r.rgba()?;
    let ops = r.ops(0xFF)?;
    Ok(Recording {
        width,
        height,
        background,
        ops,
    })
}

/// Counts ops, nested bodies included.
pub fn count(ops: &[Op]) -> usize {
    ops.iter()
        .map(|op| match op {
            Op::LumMask { body, .. } | Op::Offscreen { body, .. } => 2 + count(body),
            _ => 1,
        })
        .sum()
}

/// Adds the number of ops of each kind (nested bodies included) to `hist`.
pub fn histogram(ops: &[Op], hist: &mut std::collections::BTreeMap<&'static str, usize>) {
    for op in ops {
        let name = match op {
            Op::Fill(..) => "fill",
            Op::Stroke(..) => "stroke",
            Op::Image { .. } => "image",
            Op::FillGlyph(..) => "fill_glyph",
            Op::DrawGlyph { .. } => "draw_glyph",
            Op::Shading(..) => "shading",
            Op::PushClip(..) => "push_clip",
            Op::BeginGroup => "group",
            Op::EndGroup { clip, soft, .. } if *clip >= 0 || *soft >= 0 => "end_group_masked",
            Op::EndGroup { .. } | Op::Save | Op::Restore | Op::DefineMask { .. } => continue,
            Op::BuildClipMask { .. } => "clip_mask",
            Op::LumMask { body, .. } => {
                histogram(body, hist);
                "lum_mask"
            }
            Op::Offscreen { body, .. } => {
                histogram(body, hist);
                "offscreen"
            }
        };
        *hist.entry(name).or_default() += 1;
    }
}

pub type Masks = HashMap<i32, GroupMask>;

/// Drives `dev` with `ops`, as the Go frontends drove the Go device.
pub fn replay(ops: &[Op], dev: &mut dyn Device, masks: &mut Masks) {
    for op in ops {
        match op {
            Op::Fill(path, paint) => dev.fill(path, paint),
            Op::Stroke(path, paint) => dev.stroke(path, paint),
            Op::Image {
                pix,
                ctm,
                alpha,
                blend,
            } => dev.draw_image(pix, *ctm, *alpha, *blend),
            Op::FillGlyph(path, color, blend) => dev.fill_glyph(path, *color, *blend),
            Op::DrawGlyph {
                face,
                gid,
                transform,
                advance,
                color,
                blend,
            } => dev.draw_glyph(&GlyphRef {
                face,
                gid: *gid,
                chars: &[],
                transform: *transform,
                advance: *advance,
                color: *color,
                blend: *blend,
            }),
            Op::Shading(shader, blend) => dev.fill_shading(shader, Matrix::IDENTITY, *blend),
            Op::PushClip(path, rule) => dev.push_clip(path, *rule),
            Op::BeginGroup => dev.begin_group(),
            Op::EndGroup {
                alpha,
                blend,
                clip,
                soft,
            } => {
                dev.end_group(*alpha, *blend, masks.get(clip), masks.get(soft));
            }
            Op::Save => dev.save(),
            Op::Restore => dev.restore(),
            Op::BuildClipMask { id, paths } => {
                let refs: Vec<MaskPath<'_>> = paths
                    .iter()
                    .map(|(path, rule)| MaskPath { path, rule: *rule })
                    .collect();
                let m = dev.build_clip_mask(&refs);
                masks.insert(*id, m);
            }
            Op::LumMask {
                size,
                alpha_only,
                body,
                id,
            } => {
                let m =
                    dev.build_luminance_mask(*size, *alpha_only, &mut |d| replay(body, d, masks));
                if let (Some(m), true) = (m, *id >= 0) {
                    masks.insert(*id, m);
                }
            }
            Op::Offscreen { size, body } => {
                let _ = dev.render_offscreen(*size, &mut |d| replay(body, d, masks));
            }
            Op::DefineMask { id, mask } => {
                masks.insert(*id, mask.clone());
            }
        }
    }
}

/// A device that records each call. It paints nothing.
///
/// A shading is recorded as the Go recorder records it: a grid of the device
/// size, sampled at the pixel centers.
pub struct Recorder {
    size: (u32, u32),
    pub ops: Vec<Op>,
    /// The masks that this device made, with their ids.
    masks: Vec<(GroupMask, i32)>,
    next_mask: std::rc::Rc<std::cell::Cell<i32>>,
    /// Renders an offscreen surface for [`Device::render_offscreen`]. With
    /// `None` the result is a transparent image.
    pub offscreen: Option<OffscreenFn>,
}

/// Renders what `paint` paints on a transparent surface of a size.
pub type OffscreenFn = fn((u32, u32), &mut dyn FnMut(&mut dyn Device)) -> Option<Pixmap>;

impl Recorder {
    pub fn new(width: u32, height: u32) -> Self {
        Recorder {
            size: (width, height),
            ops: Vec::new(),
            masks: Vec::new(),
            next_mask: Default::default(),
            offscreen: None,
        }
    }

    fn new_mask(&mut self) -> (GroupMask, i32) {
        let id = self.next_mask.get();
        self.next_mask.set(id + 1);
        // Each mask is a separate allocation, so that it has an identity.
        let mask: GroupMask = Arc::new(AlphaMask {
            rect: IRect::default(),
            data: vec![0; 1],
        });
        self.masks.push((mask.clone(), id));
        (mask, id)
    }

    /// The id of a mask; -1 for no mask. A mask that this recorder did not
    /// make (a caller combined two masks) is recorded with its pixels, as
    /// the Go recorder does.
    fn mask_id(&mut self, mask: Option<&GroupMask>) -> i32 {
        let Some(mask) = mask else {
            return -1;
        };
        if let Some((_, id)) = self
            .masks
            .iter()
            .find(|(known, _)| Arc::ptr_eq(known, mask))
        {
            return *id;
        }
        let id = self.next_mask.get();
        self.next_mask.set(id + 1);
        self.masks.push((mask.clone(), id));
        self.ops.push(Op::DefineMask {
            id,
            mask: mask.clone(),
        });
        id
    }

    fn child(&self, size: (u32, u32)) -> Recorder {
        Recorder {
            size,
            ops: Vec::new(),
            masks: self.masks.clone(),
            next_mask: self.next_mask.clone(),
            offscreen: self.offscreen,
        }
    }
}

impl Device for Recorder {
    fn size(&self) -> (u32, u32) {
        self.size
    }

    fn fill(&mut self, path: &Path, paint: &FillPaint) {
        self.ops.push(Op::Fill(path.clone(), *paint));
    }

    fn stroke(&mut self, path: &Path, paint: &StrokePaint) {
        self.ops.push(Op::Stroke(path.clone(), paint.clone()));
    }

    fn draw_image(&mut self, img: &Pixmap, ctm: Matrix, alpha: f64, blend: BlendMode) {
        // The Go recorder writes straight alpha (`recStraight`).
        let mut pix = img.clone();
        if pix.alpha == AlphaKind::Premultiplied {
            for px in pix.data.chunks_exact_mut(4) {
                let a = u32::from(px[3]);
                for c in &mut px[..3] {
                    *c = (u32::from(*c) * 65535)
                        .checked_div(a)
                        .map_or(0, |v| (v >> 8).min(255) as u8);
                }
            }
            pix.alpha = AlphaKind::Straight;
        }
        self.ops.push(Op::Image {
            pix,
            ctm,
            alpha,
            blend,
        });
    }

    fn fill_glyph(&mut self, outline: &Path, color: Rgba8, blend: BlendMode) {
        self.ops.push(Op::FillGlyph(outline.clone(), color, blend));
    }

    fn draw_glyph(&mut self, g: &GlyphRef<'_>) {
        self.ops.push(Op::DrawGlyph {
            face: RecFace(g.face.outline(g.gid)),
            gid: g.gid,
            transform: g.transform,
            advance: g.advance,
            color: g.color,
            blend: g.blend,
        });
    }

    fn fill_shading(&mut self, shader: &dyn Shader, ctm: Matrix, blend: BlendMode) {
        let (mut w, mut h) = self.size;
        let inv = ctm.invert();
        if inv.is_none() {
            (w, h) = (0, 0);
        }
        let mut data = Vec::with_capacity(w as usize * h as usize * 5);
        if let Some(inv) = inv {
            for y in 0..h {
                for x in 0..w {
                    let (ux, uy) = inv.apply(f64::from(x) + 0.5, f64::from(y) + 0.5);
                    match shader.color_at(ux, uy) {
                        Some(c) => data.extend([c.r, c.g, c.b, c.a, 1]),
                        None => data.extend([0; 5]),
                    }
                }
            }
        }
        self.ops.push(Op::Shading(GridShader { w, h, data }, blend));
    }

    fn push_clip(&mut self, path: &Path, rule: FillRule) {
        self.ops.push(Op::PushClip(path.clone(), rule));
    }

    fn begin_group(&mut self) {
        self.ops.push(Op::BeginGroup);
    }

    fn end_group(
        &mut self,
        alpha: f64,
        blend: BlendMode,
        clip_mask: Option<&GroupMask>,
        soft_mask: Option<&GroupMask>,
    ) {
        let (clip, soft) = (self.mask_id(clip_mask), self.mask_id(soft_mask));
        self.ops.push(Op::EndGroup {
            alpha,
            blend,
            clip,
            soft,
        });
    }

    fn save(&mut self) {
        self.ops.push(Op::Save);
    }

    fn restore(&mut self) {
        self.ops.push(Op::Restore);
    }

    fn build_clip_mask(&mut self, paths: &[MaskPath<'_>]) -> GroupMask {
        let (mask, id) = self.new_mask();
        self.ops.push(Op::BuildClipMask {
            id,
            paths: paths.iter().map(|p| (p.path.clone(), p.rule)).collect(),
        });
        mask
    }

    fn build_luminance_mask(
        &mut self,
        size: (u32, u32),
        alpha_only: bool,
        paint: &mut dyn FnMut(&mut dyn Device),
    ) -> Option<GroupMask> {
        let mut child = self.child(size);
        paint(&mut child);
        self.masks = child.masks;
        let (mask, id) = self.new_mask();
        self.ops.push(Op::LumMask {
            size,
            alpha_only,
            body: child.ops,
            id,
        });
        Some(mask)
    }

    fn render_offscreen(
        &mut self,
        size: (u32, u32),
        paint: &mut dyn FnMut(&mut dyn Device),
    ) -> Option<Pixmap> {
        let mut child = self.child(size);
        paint(&mut child);
        self.masks = child.masks;
        self.ops.push(Op::Offscreen {
            size,
            body: child.ops,
        });
        match self.offscreen {
            Some(render) => render(size, paint),
            None => Some(Pixmap::new(size.0, size.1, AlphaKind::Premultiplied)),
        }
    }
}

fn path_difference(a: &Path, b: &Path, tol: f64) -> Option<String> {
    use omnidoc_render::Segment;
    if a.segments.len() != b.segments.len() {
        return Some(format!(
            "path has {} segments, not {}",
            b.segments.len(),
            a.segments.len()
        ));
    }
    let coords = |s: &Segment| match *s {
        Segment::MoveTo(p) | Segment::LineTo(p) => vec![p.x, p.y],
        Segment::CubeTo { c1, c2, to, .. } => vec![c1.x, c1.y, c2.x, c2.y, to.x, to.y],
        Segment::Close => vec![],
    };
    for (i, (x, y)) in a.segments.iter().zip(&b.segments).enumerate() {
        if std::mem::discriminant(x) != std::mem::discriminant(y) {
            return Some(format!("segment {i} is {y:?}, not {x:?}"));
        }
        for (p, q) in coords(x).into_iter().zip(coords(y)) {
            // NaN and infinity must be equal as they are.
            if !((p - q).abs() <= tol || p.to_bits() == q.to_bits() || (p.is_nan() && q.is_nan())) {
                return Some(format!(
                    "segment {i} differs by {:e}: {y:?}, not {x:?}",
                    (p - q).abs()
                ));
            }
        }
    }
    None
}

fn near(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() <= tol * a.abs().max(1.0) || a.to_bits() == b.to_bits()
}

fn matrix_near(a: Matrix, b: Matrix, tol: f64) -> bool {
    [
        (a.a, b.a),
        (a.b, b.b),
        (a.c, b.c),
        (a.d, b.d),
        (a.e, b.e),
        (a.f, b.f),
    ]
    .iter()
    .all(|&(x, y)| near(x, y, tol))
}

/// Compares two op streams. `want` is the reference (Go). A path coordinate
/// can differ by `tol` device pixels; each other value must be equal (a
/// float value: relative `tol`).
///
/// Returns a description of the first difference.
pub fn compare(want: &[Op], got: &[Op], tol: f64) -> Result<(), String> {
    compare_with(want, got, tol, 0.0)
}

/// As [`compare`]; the luma of an image can differ by `image_tol` in the mean
/// (a JPEG decoder is not exact). With 0 an image must be equal.
pub fn compare_with(want: &[Op], got: &[Op], tol: f64, image_tol: f64) -> Result<(), String> {
    for (i, (a, b)) in want.iter().zip(got).enumerate() {
        let name = |op: &Op| format!("{:?}", std::mem::discriminant(op));
        let fail = |what: String| Err(format!("op {i}: {what}"));
        let path = |x: &Path, y: &Path| path_difference(x, y, tol);
        match (a, b) {
            (Op::Fill(p, paint), Op::Fill(q, other)) => {
                if let Some(d) = path(p, q) {
                    return fail(format!("fill: {d}"));
                }
                if paint != other {
                    return fail(format!("fill paint {other:?}, not {paint:?}"));
                }
            }
            (Op::Stroke(p, paint), Op::Stroke(q, other)) => {
                if let Some(d) = path(p, q) {
                    return fail(format!("stroke: {d}"));
                }
                let same = (paint.color, paint.cap, paint.join, paint.blend)
                    == (other.color, other.cap, other.join, other.blend)
                    && near(paint.width, other.width, tol)
                    && near(paint.miter_limit, other.miter_limit, tol)
                    && near(paint.dash_phase, other.dash_phase, tol)
                    && paint.dash_array.len() == other.dash_array.len()
                    && paint
                        .dash_array
                        .iter()
                        .zip(&other.dash_array)
                        .all(|(&x, &y)| near(x, y, tol));
                if !same {
                    return fail(format!("stroke paint {other:?}, not {paint:?}"));
                }
            }
            (
                Op::Image {
                    pix,
                    ctm,
                    alpha,
                    blend,
                },
                Op::Image {
                    pix: p2,
                    ctm: c2,
                    alpha: a2,
                    blend: b2,
                },
            ) => {
                if (pix.width, pix.height, blend) != (p2.width, p2.height, b2)
                    || !matrix_near(*ctm, *c2, tol)
                    || !near(*alpha, *a2, tol)
                {
                    return fail("image placement differs".into());
                }
                // Exact, or (with a tolerance) near in luma: a JPEG decoder
                // can interpolate chroma in another way, and that does not
                // change the luma.
                if pix.data != p2.data {
                    let luma = |p: &[u8]| {
                        0.299 * f64::from(p[0]) + 0.587 * f64::from(p[1]) + 0.114 * f64::from(p[2])
                    };
                    let pairs = pix.data.chunks_exact(4).zip(p2.data.chunks_exact(4));
                    let sum: f64 = pairs
                        .map(|(x, y)| (luma(x) - luma(y)).abs() + f64::from(x[3].abs_diff(y[3])))
                        .sum();
                    let mean = sum / (pix.data.len() / 4).max(1) as f64;
                    if pix.data.len() != p2.data.len() || image_tol <= 0.0 || mean > image_tol {
                        return fail(format!("image differs: mean luma difference {mean:.2}"));
                    }
                }
            }
            (Op::FillGlyph(p, c, bl), Op::FillGlyph(q, c2, bl2)) => {
                if let Some(d) = path(p, q) {
                    return fail(format!("glyph: {d}"));
                }
                if (c, bl) != (c2, bl2) {
                    return fail(format!("glyph color {c2:?} {bl2:?}, not {c:?} {bl:?}"));
                }
            }
            (
                Op::DrawGlyph {
                    face,
                    gid,
                    transform,
                    advance,
                    color,
                    blend,
                },
                Op::DrawGlyph {
                    face: f2,
                    gid: g2,
                    transform: t2,
                    advance: a2,
                    color: c2,
                    blend: b2,
                },
            ) => {
                let outlines = match (&face.0, &f2.0) {
                    (None, None) => None,
                    (Some(x), Some(y)) => path_difference(x, y, tol),
                    _ => Some("one glyph has no outline".into()),
                };
                if let Some(d) = outlines {
                    return fail(format!("glyph outline: {d}"));
                }
                if (gid, color, blend) != (g2, c2, b2)
                    || !matrix_near(*transform, *t2, tol)
                    || !near(*advance, *a2, tol)
                {
                    return fail("glyph placement differs".into());
                }
            }
            (Op::Shading(s, bl), Op::Shading(s2, bl2)) => {
                if (s.w, s.h, bl) != (s2.w, s2.h, bl2) {
                    return fail("shading size or blend differs".into());
                }
                // A colour can differ by 1 of 255 (float math in the shader).
                let close = s
                    .data
                    .chunks_exact(5)
                    .zip(s2.data.chunks_exact(5))
                    .all(|(x, y)| {
                        x[4] == y[4]
                            && x[..4]
                                .iter()
                                .zip(&y[..4])
                                .all(|(&p, &q)| p.abs_diff(q) <= 1)
                    });
                if !close {
                    return fail("shading samples differ".into());
                }
            }
            (Op::PushClip(p, r), Op::PushClip(q, r2)) => {
                if let Some(d) = path(p, q) {
                    return fail(format!("clip: {d}"));
                }
                if r != r2 {
                    return fail("clip rule differs".into());
                }
            }
            (Op::BeginGroup, Op::BeginGroup)
            | (Op::Save, Op::Save)
            | (Op::Restore, Op::Restore) => {}
            (
                Op::EndGroup {
                    alpha,
                    blend,
                    clip,
                    soft,
                },
                Op::EndGroup {
                    alpha: a2,
                    blend: b2,
                    clip: c2,
                    soft: s2,
                },
            ) => {
                if !near(*alpha, *a2, tol) || (blend, clip, soft) != (b2, c2, s2) {
                    return fail(format!("end group ({a2}, {b2:?}, {c2}, {s2}), not ({alpha}, {blend:?}, {clip}, {soft})"));
                }
            }
            (Op::BuildClipMask { id, paths }, Op::BuildClipMask { id: id2, paths: p2 }) => {
                if id != id2 || paths.len() != p2.len() {
                    return fail("clip mask id or path count differs".into());
                }
                for ((p, r), (q, r2)) in paths.iter().zip(p2) {
                    if r != r2 || path(p, q).is_some() {
                        return fail("clip mask path differs".into());
                    }
                }
            }
            (
                Op::LumMask {
                    size,
                    alpha_only,
                    body,
                    id,
                },
                Op::LumMask {
                    size: s2,
                    alpha_only: a2,
                    body: b2,
                    id: id2,
                },
            ) => {
                if (size, alpha_only, id) != (s2, a2, id2) {
                    return fail("luminance mask header differs".into());
                }
                compare_with(body, b2, tol, image_tol)
                    .map_err(|e| format!("op {i}: in luminance mask: {e}"))?;
            }
            (Op::Offscreen { size, body }, Op::Offscreen { size: s2, body: b2 }) => {
                if size != s2 {
                    return fail("offscreen size differs".into());
                }
                compare_with(body, b2, tol, image_tol)
                    .map_err(|e| format!("op {i}: in offscreen: {e}"))?;
            }
            (Op::DefineMask { id, mask }, Op::DefineMask { id: id2, mask: m2 }) => {
                // A mask with no pixels is from a `Recorder`, which has no
                // rasterizer: its masks are placeholders, and a mask that a
                // caller combines from them is empty. Only the id is
                // compared then.
                if id != id2 || (!m2.rect.is_empty() && mask != m2) {
                    return fail("defined mask differs".into());
                }
            }
            _ => return fail(format!("is {}, not {}", name(b), name(a))),
        }
    }
    if want.len() != got.len() {
        return Err(format!("{} ops, not {}", got.len(), want.len()));
    }
    Ok(())
}
