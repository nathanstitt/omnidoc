use crate::{Params, StageError};

/// The predictor geometry after the checks of ISO 32000-1 Table 8.
struct Geometry {
    /// `Colors` (at least 1).
    colors: usize,
    /// `BitsPerComponent`: 1, 2, 4, 8 or 16.
    bpc: usize,
    /// The bytes of one pixel, rounded up (at least 1).
    bytes_per_pixel: usize,
    /// The bytes of one row with no PNG filter-type byte (at least 1).
    row_len: usize,
    /// The components of one row: `Colors` × `Columns`.
    components: usize,
}

/// Reverses a PNG or TIFF predictor. An absent `Predictor`, or 1, is none.
///
/// With a predictor, `Colors` must be 1 or more, `BitsPerComponent` one of
/// 1, 2, 4, 8 and 16, `Columns` 1 or more, and `Predictor` 2 or 10..=15
/// (ISO 32000-1 Table 8). Another value, or a row size that overflows, is an
/// error. The other keys are not read when there is no predictor.
pub(crate) fn apply(data: Vec<u8>, p: &Params) -> Result<Vec<u8>, StageError> {
    let predictor = p.predictor.unwrap_or(1);
    if predictor == 1 {
        return Ok(data);
    }
    if predictor != 2 && !(10..=15).contains(&predictor) {
        return Err(StageError::Predictor(predictor));
    }
    let g = geometry(p)?;
    if predictor == 2 {
        Ok(tiff(data, &g))
    } else {
        png(data, &g)
    }
}

fn geometry(p: &Params) -> Result<Geometry, StageError> {
    let colors = p.colors.unwrap_or(1);
    let bpc = p.bits_per_component.unwrap_or(8);
    let columns = p.columns.unwrap_or(1);
    if colors < 1 {
        return Err(StageError::PredictorColors(colors));
    }
    if ![1, 2, 4, 8, 16].contains(&bpc) {
        return Err(StageError::PredictorBits(bpc));
    }
    if columns < 1 {
        return Err(StageError::PredictorColumns(columns));
    }
    let too_large = || Err(StageError::PredictorRowSize);
    let Some(bits) = colors.checked_mul(bpc) else {
        return too_large();
    };
    let Some(row_bits) = bits.checked_mul(columns).and_then(|b| b.checked_add(7)) else {
        return too_large();
    };
    // `bits` is below `row_bits`, so it cannot overflow when `row_bits` does
    // not.
    // The component count is below `row_bits` also.
    let (Ok(bytes_per_pixel), Ok(row_len), Ok(colors), Ok(bpc), Ok(components)) = (
        usize::try_from((bits + 7) / 8),
        usize::try_from(row_bits / 8),
        usize::try_from(colors),
        usize::try_from(bpc),
        usize::try_from(colors * columns),
    ) else {
        return too_large();
    };
    if row_len.checked_add(1).is_none() {
        return too_large();
    }
    Ok(Geometry {
        colors,
        bpc,
        bytes_per_pixel,
        row_len,
        components,
    })
}

/// PNG: each row has a filter-type byte before it. A partial last row is
/// dropped.
fn png(data: Vec<u8>, g: &Geometry) -> Result<Vec<u8>, StageError> {
    let (bpp, row_len) = (g.bytes_per_pixel, g.row_len);
    let stride = row_len + 1;
    let n_rows = data.len() / stride;
    if n_rows == 0 {
        // Return before the two rows of `row_len` bytes are allocated: a
        // hostile `Columns` makes them very large.
        return Ok(Vec::new());
    }

    let mut out = Vec::with_capacity(n_rows * row_len);
    let mut prev = vec![0u8; row_len];
    let mut cur = vec![0u8; row_len];
    // The pixel arithmetic is modulo 256 (PNG specification, 9.2).
    for row in data.chunks_exact(stride) {
        let filter_type = row[0];
        cur.copy_from_slice(&row[1..]);
        match filter_type {
            0 => {}
            1 => {
                for i in bpp..row_len {
                    cur[i] = cur[i].wrapping_add(cur[i - bpp]);
                }
            }
            2 => {
                for i in 0..row_len {
                    cur[i] = cur[i].wrapping_add(prev[i]);
                }
            }
            3 => {
                for i in 0..row_len {
                    let l = if i >= bpp { cur[i - bpp] } else { 0 };
                    cur[i] = cur[i].wrapping_add(((u16::from(l) + u16::from(prev[i])) / 2) as u8);
                }
            }
            4 => {
                for i in 0..row_len {
                    let (l, up_left) = if i >= bpp {
                        (cur[i - bpp], prev[i - bpp])
                    } else {
                        (0, 0)
                    };
                    cur[i] = cur[i].wrapping_add(paeth(l, prev[i], up_left));
                }
            }
            other => return Err(StageError::PngFilter(other)),
        }
        out.extend_from_slice(&cur);
        prev.copy_from_slice(&cur);
    }
    Ok(out)
}

fn paeth(a: u8, b: u8, c: u8) -> u8 {
    let p = i16::from(a) + i16::from(b) - i16::from(c);
    let (pa, pb, pc) = (
        (p - i16::from(a)).abs(),
        (p - i16::from(b)).abs(),
        (p - i16::from(c)).abs(),
    );
    if pa <= pb && pa <= pc {
        a
    } else if pb <= pc {
        b
    } else {
        c
    }
}

/// TIFF predictor 2 (horizontal differencing): each component is the sum of
/// its difference and the same component of the pixel to its left, modulo
/// 2^`bpc` (TIFF 6.0, section 14). Each row starts on a byte; the pad bits at
/// the end of a row and a partial last row pass through.
fn tiff(mut out: Vec<u8>, g: &Geometry) -> Vec<u8> {
    for row in out.chunks_exact_mut(g.row_len) {
        match g.bpc {
            8 => {
                for i in g.colors..row.len() {
                    row[i] = row[i].wrapping_add(row[i - g.colors]);
                }
            }
            16 => {
                // Big-endian samples (ISO 32000-1 7.4.4.4).
                let step = 2 * g.colors;
                for i in (step..row.len()).step_by(2) {
                    let left = u16::from_be_bytes([row[i - step], row[i - step + 1]]);
                    let cur = u16::from_be_bytes([row[i], row[i + 1]]);
                    row[i..i + 2].copy_from_slice(&cur.wrapping_add(left).to_be_bytes());
                }
            }
            bpc => {
                // 1, 2 or 4 bits: the components are packed from the high
                // bit.
                let mask = (1u8 << bpc) - 1;
                let get = |row: &[u8], k: usize| {
                    let bit = k * bpc;
                    (row[bit / 8] >> (8 - bpc - bit % 8)) & mask
                };
                for k in g.colors..g.components {
                    let v = get(row, k).wrapping_add(get(row, k - g.colors)) & mask;
                    let bit = k * bpc;
                    let shift = 8 - bpc - bit % 8;
                    row[bit / 8] = (row[bit / 8] & !(mask << shift)) | (v << shift);
                }
            }
        }
    }
    out
}
