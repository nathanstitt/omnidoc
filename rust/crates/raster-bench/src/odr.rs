//! Reader for the `.odr` device-op recordings written by Go
//! `pkg/omnidoc/devicerecord_test.go`. Keep the op codes in step with it.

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
pub struct RecFace(Option<Path>);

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
