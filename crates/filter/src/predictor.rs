use crate::{malformed, Params, StageError};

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
        return malformed(format!("predictor: unknown Predictor {predictor}"));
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
        return malformed(format!("predictor: Colors {colors} is below 1"));
    }
    if ![1, 2, 4, 8, 16].contains(&bpc) {
        return malformed(format!(
            "predictor: BitsPerComponent {bpc} is not 1, 2, 4, 8 or 16"
        ));
    }
    if columns < 1 {
        return malformed(format!("predictor: Columns {columns} is below 1"));
    }
    let too_large = || malformed("predictor: the row size overflows");
    let Some(bits) = colors.checked_mul(bpc) else {
        return too_large();
    };
    let Some(row_bits) = bits.checked_mul(columns).and_then(|b| b.checked_add(7)) else {
        return too_large();
    };
    // `bits` is below `row_bits`, so it cannot overflow when `row_bits` does
    // not.
    let (Ok(bytes_per_pixel), Ok(row_len), Ok(colors), Ok(bpc)) = (
        usize::try_from((bits + 7) / 8),
        usize::try_from(row_bits / 8),
        usize::try_from(colors),
        usize::try_from(bpc),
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
    })
}

/// PNG: each row has a filter-type byte before it. A partial last row is
/// dropped.
fn png(data: Vec<u8>, g: &Geometry) -> Result<Vec<u8>, StageError> {
    let (bpp, row_len) = (g.bytes_per_pixel, g.row_len);
    let stride = row_len + 1;
    let n_rows = data.len() / stride;
    if n_rows == 0 {
        // Go allocates two rows of `row_len` bytes first, which a hostile
        // `Columns` makes very large.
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
fn tiff(mut out: Vec<u8>, g: &Geometry) -> Vec<u8> {
    if g.bpc != 8 {
        return out;
    }
    // With 8 bits a component is a byte, and the component to its left is
    // `colors` bytes before it. The sum is modulo 256 (TIFF 6.0, section 14).
    for row in out.chunks_exact_mut(g.row_len) {
        for i in g.colors..row.len() {
            row[i] = row[i].wrapping_add(row[i - g.colors]);
        }
    }
    out
}
