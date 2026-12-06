//! A `Device` that records each call, for the tests of the interpreter.
//! A test reads only the parts of an op that it checks.
#![allow(dead_code)]

use std::sync::Arc;

use omnidoc_render::{
    AlphaKind, AlphaMask, BlendMode, Device, FillPaint, FillRule, GlyphFace, GlyphRef, GroupMask,
    IRect, MaskPath, Matrix, Path, Pixmap, Rgba8, Shader, StrokePaint,
};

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
