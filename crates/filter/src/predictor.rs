use crate::{malformed, Params, StageError};

/// Reverses a PNG or TIFF predictor. Predictor 1 (or 0, not set) is none.
///
/// The parameter arithmetic wraps as the Go `int` arithmetic does. Where Go
/// indexes out of range and panics (negative `Colors`), this returns an
/// error.
pub(crate) fn apply(data: Vec<u8>, p: &Params) -> Result<Vec<u8>, StageError> {
    if p.predictor == 0 || p.predictor == 1 {
        return Ok(data);
    }
    let or = |v: i64, default: i64| if v == 0 { default } else { v };
    let colors = or(p.colors, 1);
    let bpc = or(p.bits_per_component, 8);
    let columns = or(p.columns, 1);

    let bits = colors.wrapping_mul(bpc);
    let bytes_per_pixel = bits.wrapping_add(7) / 8;
    let row_len = bits.wrapping_mul(columns).wrapping_add(7) / 8;
    if row_len <= 0 {
        return Ok(data);
    }
    if p.predictor == 2 {
        tiff(data, colors, bpc, columns, row_len)
    } else {
        // PNG predictors (10..=15; Go sends each other value here also).
        png(data, bytes_per_pixel, row_len)
    }
}

fn out_of_range<T>() -> Result<T, StageError> {
    malformed("predictor: parameters index out of range")
}

/// PNG: each row has a filter-type byte before it. A partial last row is
/// dropped.
fn png(data: Vec<u8>, bpp: i64, row_len: i64) -> Result<Vec<u8>, StageError> {
    let stride = row_len.wrapping_add(1);
    if stride <= 1 {
        return Ok(data);
    }
    let Ok(stride) = usize::try_from(stride) else {
        return Ok(Vec::new());
    };
    let n_rows = data.len() / stride;
    if n_rows == 0 {
        // Go allocates two rows of `row_len` bytes first, which a hostile
        // `Columns` makes very large.
        return Ok(Vec::new());
    }
    let row_len = stride - 1;
    // The byte `bpp` to the left of `i`. `bpp` can be zero or negative.
    let left = |i: usize| {
        usize::try_from(i as i64 - bpp)
            .ok()
            .filter(|&j| j < row_len)
    };

    let mut out = Vec::with_capacity(n_rows * row_len);
    let mut prev = vec![0u8; row_len];
    let mut cur = vec![0u8; row_len];
    for row in data.chunks_exact(stride) {
        let filter_type = row[0];
        cur.copy_from_slice(&row[1..]);
        match filter_type {
            0 => {}
            1 => {
                // Sub. Go starts at `bpp`: a negative start index panics.
                let Ok(start) = usize::try_from(bpp) else {
                    return out_of_range();
                };
                for i in start..row_len {
                    let Some(j) = left(i) else {
                        return out_of_range();
                    };
                    cur[i] = cur[i].wrapping_add(cur[j]);
                }
            }
            2 => {
                for i in 0..row_len {
                    cur[i] = cur[i].wrapping_add(prev[i]);
                }
            }
            3 => {
                for i in 0..row_len {
                    let l = if i as i64 >= bpp {
                        let Some(j) = left(i) else {
                            return out_of_range();
                        };
                        cur[j]
                    } else {
                        0
                    };
                    cur[i] = cur[i].wrapping_add(((u16::from(l) + u16::from(prev[i])) / 2) as u8);
                }
            }
            4 => {
                for i in 0..row_len {
                    let (l, up_left) = if i as i64 >= bpp {
                        let Some(j) = left(i) else {
                            return out_of_range();
                        };
                        (cur[j], prev[j])
                    } else {
                        (0, 0)
                    };
                    cur[i] = cur[i].wrapping_add(paeth(l, prev[i], up_left));
                }
            }
            other => return malformed(format!("png predictor: unknown filter type {other}")),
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

/// TIFF predictor 2 (horizontal differencing). Only 8 bits for each component
/// is decoded; other depths pass through. A partial last row passes through.
fn tiff(
    mut out: Vec<u8>,
    colors: i64,
    bpc: i64,
    columns: i64,
    row_len: i64,
) -> Result<Vec<u8>, StageError> {
    if bpc != 8 {
        return Ok(out);
    }
    let Ok(row_len) = usize::try_from(row_len) else {
        return Ok(out);
    };
    for row in out.chunks_exact_mut(row_len) {
        let len = row.len() as i64;
        'columns: for col in 1..columns {
            for c in 0..colors {
                let idx = col.wrapping_mul(colors).wrapping_add(c);
                let prev = (col - 1).wrapping_mul(colors).wrapping_add(c);
                if idx < len && prev < len {
                    // Go indexes with a negative value here and panics.
                    let (Ok(i), Ok(j)) = (usize::try_from(idx), usize::try_from(prev)) else {
                        return out_of_range();
                    };
                    row[i] = row[i].wrapping_add(row[j]);
                } else if colors > 0 && idx >= len {
                    // No later index is in the row. Go continues the loop to
                    // `columns` with no effect.
                    break 'columns;
                }
            }
        }
    }
    Ok(out)
}
