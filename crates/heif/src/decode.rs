//! The decode of coded items, grids and the alpha plane. Port of Go
//! `decode.go` and `hvcc.go`. Go decodes the tiles of a grid on more than
//! one thread; this port decodes them in order.

use omnidoc_hevc::{decode_frame, split_nals, Frame, ParamSets};

use crate::boxes::Cursor;
use crate::meta::{check_decodable, Container, Item, MAX_DIM, MAX_PIXELS};
use crate::Error;

/// The decoded planes of an image (a frame, or the tiles of a grid).
pub(crate) struct Planes {
    pub width: usize,
    pub height: usize,
    pub bit_depth: u32,
    pub y: Vec<u16>,
    pub cb: Vec<u16>,
    pub cr: Vec<u16>,
    pub y_stride: usize,
    pub c_stride: usize,
    /// The frame (the first tile of a grid), for its colour description.
    pub frame: Option<Frame>,
}

struct HevcConfig {
    ps: ParamSets,
    nal_length_size: usize,
}

fn parse_hvcc(raw: &[u8]) -> Result<HevcConfig, Error> {
    let mut c = Cursor::new(raw, "hvcC");
    let v = c.u8();
    if v != 1 && !c.failed {
        return Err(Error::UnsupportedValue {
            what: "hvcC configuration version",
            value: u64::from(v),
        });
    }
    c.take(11);
    c.u8();
    c.u16();
    c.u8();
    c.u8();
    c.u8();
    c.u8();
    c.u16();
    let packed = c.u8();
    let num_arrays = c.u8();
    c.err()?;
    let mut cfg = HevcConfig {
        ps: ParamSets::default(),
        nal_length_size: usize::from(packed & 3) + 1,
    };
    for _ in 0..num_arrays {
        let nal_type = c.u8() & 0x3f;
        let num_nals = c.u16();
        if num_nals > 64 {
            return Err(Error::InvalidValue {
                what: "hvcC array NAL count",
                value: u64::from(num_nals),
            });
        }
        for _ in 0..num_nals {
            let n = usize::from(c.u16());
            let Some(nal) = c.take(n) else { break };
            match nal_type {
                32 => cfg.ps.vps.push(nal.to_vec()),
                33 => cfg.ps.sps.push(nal.to_vec()),
                34 => cfg.ps.pps.push(nal.to_vec()),
                _ => {}
            }
        }
    }
    c.err()?;
    if cfg.ps.sps.is_empty() || cfg.ps.pps.is_empty() {
        return Err(Error::Invalid("hvcC missing parameter sets"));
    }
    Ok(cfg)
}

impl Container<'_> {
    fn decode_coded_item(&self, it: &Item) -> Result<Frame, Error> {
        let hvcc = it.hvcc.as_ref().ok_or(Error::Item {
            id: it.id,
            problem: "has no hvcC configuration",
        })?;
        let cfg = parse_hvcc(hvcc)?;
        let payload = self.payload(it)?;
        let nals = split_nals(&payload, cfg.nal_length_size)?;
        Ok(decode_frame(&cfg.ps, &nals)?)
    }

    pub fn decode_planes(&self, it: &Item) -> Result<Planes, Error> {
        if it.item_type != b"grid" {
            let f = self.decode_coded_item(it)?;
            // The planes from the first visible sample.
            return Ok(Planes {
                width: f.width,
                height: f.height,
                bit_depth: f.bit_depth,
                y: f.y[f.y_offset..].to_vec(),
                cb: f.cb[f.c_offset..].to_vec(),
                cr: f.cr[f.c_offset..].to_vec(),
                y_stride: f.y_stride,
                c_stride: f.c_stride,
                frame: Some(f),
            });
        }
        let (g, tiles) = self.validate_grid(it)?;
        let (w, h) = (g.width as usize, g.height as usize);
        if g.width > MAX_DIM || g.height > MAX_DIM || (w as u64) * (h as u64) > MAX_PIXELS {
            return Err(Error::TooLarge {
                width: u64::from(g.width),
                height: u64::from(g.height),
            });
        }
        let c_stride = w.div_ceil(2);
        let ch = h.div_ceil(2);
        let mut out = Planes {
            width: w,
            height: h,
            bit_depth: 0,
            y: vec![0; w * h],
            cb: vec![0; c_stride * ch],
            cr: vec![0; c_stride * ch],
            y_stride: w,
            c_stride,
            frame: None,
        };
        let (mut tile_w, mut tile_h) = (0, 0);
        for (i, tile) in tiles.iter().enumerate() {
            let f = self.decode_coded_item(tile)?;
            if tile_w == 0 {
                (tile_w, tile_h) = (f.width, f.height);
                out.bit_depth = f.bit_depth;
            }
            if f.width != tile_w || f.height != tile_h || f.bit_depth != out.bit_depth {
                return Err(Error::Invalid("grid tiles differ in size or depth"));
            }
            copy_tile(&mut out, &f, i % g.cols * tile_w, i / g.cols * tile_h);
            if i == 0 {
                out.frame = Some(f);
            }
        }
        if tile_w == 0 || tile_w * g.cols < w || tile_h * g.rows < h {
            return Err(Error::Invalid("grid tiles do not cover the output"));
        }
        Ok(out)
    }

    /// The alpha plane of the primary image, and its bit depth; `None`
    /// if the image has none.
    pub fn decode_alpha(
        &self,
        primary_id: u32,
        w: usize,
        h: usize,
    ) -> Result<Option<(Vec<u16>, u32)>, Error> {
        let Some(aux) = self.alpha_aux_for(primary_id) else {
            return Ok(None);
        };
        check_decodable(aux)?;
        let planes = self.decode_planes(aux)?;
        if planes.width < w || planes.height < h {
            return Err(Error::AlphaSize {
                alpha_width: planes.width,
                alpha_height: planes.height,
                width: w,
                height: h,
            });
        }
        let mut out = vec![0u16; w * h];
        for y in 0..h {
            out[y * w..(y + 1) * w]
                .copy_from_slice(&planes.y[y * planes.y_stride..y * planes.y_stride + w]);
        }
        Ok(Some((out, planes.bit_depth)))
    }
}

fn copy_tile(dst: &mut Planes, f: &Frame, x0: usize, y0: usize) {
    if x0 >= dst.width || y0 >= dst.height {
        return;
    }
    let w = f.width.min(dst.width - x0);
    let h = f.height.min(dst.height - y0);
    if w == 0 || h == 0 {
        return;
    }
    for y in 0..h {
        let d = (y0 + y) * dst.y_stride + x0;
        let s = f.y_offset + y * f.y_stride;
        dst.y[d..d + w].copy_from_slice(&f.y[s..s + w]);
    }
    let (cw, chh) = (w.div_ceil(2), h.div_ceil(2));
    let (cx, cy) = (x0 / 2, y0 / 2);
    for y in 0..chh {
        let d = (cy + y) * dst.c_stride + cx;
        let s = f.c_offset + y * f.c_stride;
        dst.cb[d..d + cw].copy_from_slice(&f.cb[s..s + cw]);
        dst.cr[d..d + cw].copy_from_slice(&f.cr[s..s + cw]);
    }
}
