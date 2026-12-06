//! An HEVC (H.265) decoder for one intra still picture: the image of a
//! HEIF file. Main, Main 10 and Main Still Picture profiles, 4:2:0, 8 or 10
//! bits. Port of Go `pkg/internal/hevc`.
//!
//! Go decodes the substreams of a WPP or tile picture on more than one
//! thread; this port decodes them in order. The result is the same.

mod bits;
mod cabac;
mod ctu;
mod ctxinit;
mod deblock;
mod decoder;
mod frame;
mod intrapred;
mod itransform;
mod nal;
mod pps;
mod ptl;
mod quant;
mod residual;
mod sao;
mod scalinglist;
mod scan;
mod sliceheader;
mod sps;
mod tiles;

use std::collections::BTreeMap;

pub use frame::Frame;
pub use nal::{split_annex_b, split_nals};

use decoder::SliceDecoder;
use nal::{parse_nal, unescape_rbsp, unescape_with_map, NAL_PPS, NAL_SPS};
use pps::{parse_pps, Pps};
use sliceheader::{parse_slice_header, SliceHeader};
use sps::{parse_sps, Sps};

/// Why a picture did not decode.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// The bitstream is not valid: the condition that fails.
    #[error("invalid bitstream: {0}")]
    Invalid(&'static str),
    /// A syntax element has a value that is not valid.
    #[error("invalid bitstream: {element} {value}")]
    InvalidValue { element: &'static str, value: i64 },
    /// A syntax structure (an SPS, a PPS, a slice header, slice data) ends
    /// before its last element.
    #[error("invalid bitstream: truncated {0}")]
    Truncated(&'static str),
    /// The slice data is malformed at the named element.
    #[error("invalid bitstream: malformed {0}")]
    Malformed(&'static str),
    /// A slice refers to a PPS that is not there.
    #[error("invalid bitstream: missing PPS {0}")]
    MissingPps(u32),
    /// A PPS refers to an SPS that is not there.
    #[error("invalid bitstream: missing SPS {0}")]
    MissingSps(u32),
    /// A picture size that is not a multiple of the minimum coding block.
    #[error("invalid bitstream: picture size {width}x{height}")]
    PictureSize { width: i64, height: i64 },
    /// A tile grid larger than the limits of the PPS.
    #[error("invalid bitstream: tile grid {columns}x{rows}")]
    TileGrid { columns: i64, rows: i64 },
    /// The bitstream uses a feature that this decoder does not have.
    #[error("unsupported: {0}")]
    Unsupported(&'static str),
    /// The bitstream has a value of a syntax element that this decoder does
    /// not decode.
    #[error("unsupported: {feature} {value}")]
    UnsupportedValue { feature: &'static str, value: i64 },
    /// A bit depth other than 8 or 10.
    #[error("unsupported: bit depth {luma}/{chroma}")]
    BitDepth { luma: i64, chroma: i64 },
    /// A picture of zero size, or larger than the size limit.
    #[error("unsupported: picture size {width}x{height}")]
    UnsupportedSize { width: i64, height: i64 },
}

impl Error {
    /// The bitstream is valid, but uses a feature that this decoder does not
    /// have.
    pub fn is_unsupported(&self) -> bool {
        matches!(
            self,
            Error::Unsupported(_)
                | Error::UnsupportedValue { .. }
                | Error::BitDepth { .. }
                | Error::UnsupportedSize { .. }
        )
    }
}

/// The parameter sets of a picture, as NAL units with their headers.
#[derive(Debug, Clone, Default)]
pub struct ParamSets {
    pub vps: Vec<Vec<u8>>,
    pub sps: Vec<Vec<u8>>,
    pub pps: Vec<Vec<u8>>,
}

struct Resolved {
    sps: BTreeMap<u32, Sps>,
    pps: BTreeMap<u32, Pps>,
}

fn resolve_param_sets(ps: &ParamSets) -> Result<Resolved, Error> {
    let mut out = Resolved {
        sps: BTreeMap::new(),
        pps: BTreeMap::new(),
    };
    for raw in &ps.sps {
        let n = parse_nal(raw)?;
        if n.typ != NAL_SPS {
            return Err(Error::InvalidValue {
                element: "NAL type in the SPS array",
                value: i64::from(n.typ),
            });
        }
        let s = parse_sps(&unescape_rbsp(n.payload))?;
        out.sps.insert(s.sps_id, s);
    }
    for raw in &ps.pps {
        let n = parse_nal(raw)?;
        if n.typ != NAL_PPS {
            return Err(Error::InvalidValue {
                element: "NAL type in the PPS array",
                value: i64::from(n.typ),
            });
        }
        let p = parse_pps(&unescape_rbsp(n.payload))?;
        out.pps.insert(p.pps_id, p);
    }
    if out.sps.is_empty() {
        return Err(Error::Invalid("no SPS"));
    }
    if out.pps.is_empty() {
        return Err(Error::Invalid("no PPS"));
    }
    Ok(out)
}

impl Resolved {
    fn lookup(&self, pps_id: u32) -> Result<(&Sps, &Pps), Error> {
        let p = self.pps.get(&pps_id).ok_or(Error::MissingPps(pps_id))?;
        let s = self.sps.get(&p.sps_id).ok_or(Error::MissingSps(p.sps_id))?;
        if p.diff_cu_qp_delta_depth < 0
            || p.diff_cu_qp_delta_depth > i64::from(s.ctb_log2_size_y - s.min_cb_log2_size_y)
        {
            return Err(Error::InvalidValue {
                element: "diff_cu_qp_delta_depth",
                value: p.diff_cu_qp_delta_depth,
            });
        }
        if p.tiles_enabled {
            if p.num_tile_columns > s.pic_width_ctbs as usize
                || p.num_tile_rows > s.pic_height_ctbs as usize
            {
                return Err(Error::Invalid("tile grid exceeds the picture"));
            }
            if !p.uniform_spacing {
                let sum_w: u64 = p.tile_column_widths[..p.num_tile_columns - 1]
                    .iter()
                    .map(|&w| u64::from(w))
                    .sum();
                let sum_h: u64 = p.tile_row_heights[..p.num_tile_rows - 1]
                    .iter()
                    .map(|&h| u64::from(h))
                    .sum();
                if sum_w >= s.pic_width_ctbs as u64 || sum_h >= s.pic_height_ctbs as u64 {
                    return Err(Error::Invalid("tile sizes exceed the picture"));
                }
            }
        }
        Ok((s, p))
    }
}

struct SliceData {
    hdr: SliceHeader,
    rbsp: Vec<u8>,
    removed: Vec<usize>,
}

/// Decodes one intra picture from its parameter sets and its slice NAL
/// units (with their headers, as an `hvcC` sample gives them).
pub fn decode_frame(ps: &ParamSets, slice_nals: &[&[u8]]) -> Result<Frame, Error> {
    let rp = resolve_param_sets(ps)?;
    let mut slices: Vec<SliceData> = Vec::new();
    let mut picture: Option<(&Sps, &Pps)> = None;
    for raw in slice_nals {
        let nal = parse_nal(raw)?;
        if !nal.is_slice() {
            continue;
        }
        if !nal.is_irap() {
            return Err(Error::UnsupportedValue {
                feature: "non-IRAP slice NAL type",
                value: i64::from(nal.typ),
            });
        }
        let (rbsp, removed) = unescape_with_map(nal.payload);
        // Go parses the header first with a PPS in the order of a map
        // iteration (random), then again with the PPS that it names. This
        // takes the PPS with the lowest id first.
        let first_id = *rp.pps.keys().next().expect("a PPS");
        let (mut s, mut p) = rp.lookup(first_id)?;
        let mut hdr = parse_slice_header(&rbsp, &nal, s, p)?;
        if rp.pps.len() > 1 {
            (s, p) = rp.lookup(hdr.pps_id)?;
            hdr = parse_slice_header(&rbsp, &nal, s, p)?;
        }
        match picture {
            None => picture = Some((s, p)),
            Some((first_sps, _)) if !std::ptr::eq(first_sps, s) => {
                return Err(Error::Invalid("slices reference different SPS"));
            }
            _ => {}
        }
        slices.push(SliceData { hdr, rbsp, removed });
    }
    let Some((s, p)) = picture else {
        return Err(Error::Invalid("no slice data"));
    };
    // Go keeps the PPS of the first slice for the whole picture.
    let mut d = SliceDecoder::new(s, p);
    for sl in &slices {
        d.decode_slice_segment(sl.hdr.clone(), &sl.rbsp, &sl.removed)?;
    }
    if !d.complete() {
        return Err(Error::Invalid("picture is missing coded CTUs"));
    }
    d.deblock_picture();
    if s.sao_enabled {
        d.apply_sao();
    }
    let mut frame = d.frame;
    frame.apply_conformance_window(s);
    Ok(frame)
}
