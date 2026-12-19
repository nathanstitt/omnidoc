//! Colour glyphs as PNG strikes: the `sbix` table and the `CBLC`/`CBDT`
//! pair.

use omnidoc_render::{AlphaKind, Pixmap};

use crate::sfnt::TableBytes;

/// A colour glyph as an image, from one strike of the font.
#[derive(Debug, Clone, PartialEq)]
pub struct ColorBitmap {
    /// Straight (not premultiplied) RGBA.
    pub img: Pixmap,
    /// The offset of the left edge from the pen, in pixels of the strike.
    pub origin_x: f64,
    /// The distance from the baseline up to the top edge, in pixels of the
    /// strike. Valid only if `has_bearing`.
    pub bearing_y: f64,
    /// The pixels for each em of the strike.
    pub ppem: f64,
    /// The font gives a vertical position. If not, the caller centres the
    /// image on the line.
    pub has_bearing: bool,
}

/// A read out of range gives 0.
fn be16(b: &[u8], o: usize) -> u16 {
    b.get(o..o + 2)
        .map_or(0, |w| u16::from_be_bytes([w[0], w[1]]))
}

fn be32(b: &[u8], o: usize) -> u32 {
    b.get(o..o + 4)
        .map_or(0, |w| u32::from_be_bytes([w[0], w[1], w[2], w[3]]))
}

fn within(b: &[u8], off: usize, n: usize) -> bool {
    off.checked_add(n).is_some_and(|end| end <= b.len())
}

/// Decodes a PNG to straight RGBA, 8 bits for each channel.
fn decode_png(data: &[u8]) -> Option<Pixmap> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(data));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buf).ok()?;
    buf.truncate(info.buffer_size());
    let data: Vec<u8> = match info.color_type {
        png::ColorType::Rgba => buf,
        png::ColorType::Rgb => buf
            .chunks_exact(3)
            .flat_map(|p| [p[0], p[1], p[2], 255])
            .collect(),
        png::ColorType::Grayscale => buf.iter().flat_map(|&g| [g, g, g, 255]).collect(),
        png::ColorType::GrayscaleAlpha => buf
            .chunks_exact(2)
            .flat_map(|p| [p[0], p[0], p[0], p[1]])
            .collect(),
        png::ColorType::Indexed => return None, // EXPAND removes it
    };
    Some(Pixmap {
        width: info.width,
        height: info.height,
        alpha: AlphaKind::Straight,
        data,
    })
}

/// The strike for an em size: the nearest, where a smaller strike (which
/// must be enlarged) counts 1.5 times its distance.
fn pick_strike(ppems: impl Iterator<Item = f64>, size_pt: f64) -> Option<usize> {
    let mut best: Option<(usize, f64)> = None;
    for (i, ppem) in ppems.enumerate() {
        let mut score = ppem - size_pt;
        if score < 0.0 {
            score = -score * 1.5;
        }
        // Only a lower score replaces the best strike: of two equal strikes
        // the first wins, and a NaN score never wins.
        if best.is_none_or(|(_, b)| score < b) {
            best = Some((i, score));
        }
    }
    best.map(|(i, _)| i)
}

/// The strikes to try: the selected one, then the others in table order. A
/// strike need not have each glyph.
fn strike_order(n: usize, first: usize) -> impl Iterator<Item = usize> {
    std::iter::once(first).chain((0..n).filter(move |&i| i != first))
}

#[derive(Debug, Clone)]
pub(crate) struct SbixTable {
    raw: TableBytes,
    /// (ppem, offset of the strike)
    strikes: Vec<(f64, usize)>,
}

impl SbixTable {
    pub(crate) fn parse(raw: TableBytes, num_glyphs: usize) -> Option<SbixTable> {
        let b: &[u8] = &raw;
        if b.len() < 8 || num_glyphs == 0 {
            return None;
        }
        let n = be32(b, 4) as usize;
        if n == 0 || !within(b, 8, n.checked_mul(4)?) {
            return None;
        }
        let strikes: Vec<_> = (0..n)
            .map(|i| be32(b, 8 + i * 4) as usize)
            .filter(|&off| within(b, off, 4))
            .map(|off| (f64::from(be16(b, off)), off))
            .filter(|&(ppem, _)| ppem > 0.0)
            .collect();
        (!strikes.is_empty()).then_some(SbixTable { raw, strikes })
    }

    #[cfg(test)]
    pub(crate) fn buffers(&self) -> Vec<&[u8]> {
        vec![&self.raw]
    }

    pub(crate) fn bitmap_for(
        &self,
        gid: u16,
        num_glyphs: usize,
        size_pt: f64,
    ) -> Option<ColorBitmap> {
        let first = pick_strike(self.strikes.iter().map(|s| s.0), size_pt)?;
        strike_order(self.strikes.len(), first)
            .find_map(|i| self.glyph_in(self.strikes[i], gid, num_glyphs))
    }

    fn glyph_in(
        &self,
        (ppem, strike): (f64, usize),
        gid: u16,
        num_glyphs: usize,
    ) -> Option<ColorBitmap> {
        let b = &self.raw;
        // The strike has its ppem and ppi (4 bytes), then numGlyphs + 1
        // offsets from the start of the strike.
        let base = strike + 4;
        if !within(b, base, (num_glyphs + 1) * 4) {
            return None;
        }
        let start = be32(b, base + usize::from(gid) * 4) as usize;
        let end = be32(b, base + usize::from(gid) * 4 + 4) as usize;
        if end <= start {
            return None; // the strike has no image for the glyph
        }
        let (rec, rec_end) = (strike + start, strike + end);
        if rec + 8 > rec_end || rec_end > b.len() {
            return None;
        }
        // originOffsetX, originOffsetY, graphicType, data. The y origin is
        // the bottom edge from the baseline.
        let ox = f64::from(be16(b, rec) as i16);
        let oy = f64::from(be16(b, rec + 2) as i16);
        if &b[rec + 4..rec + 8] != b"png " {
            return None;
        }
        let img = decode_png(&b[rec + 8..rec_end])?;
        let bearing_y = oy + f64::from(img.height);
        Some(ColorBitmap {
            img,
            origin_x: ox,
            bearing_y,
            ppem,
            has_bearing: oy != 0.0,
        })
    }
}

#[derive(Debug, Clone, Copy)]
struct CbdtStrike {
    ppem: f64,
    index_array: usize,
    num_index_sub_tables: usize,
}

#[derive(Debug, Clone)]
pub(crate) struct CbdtTable {
    cblc: TableBytes,
    cbdt: TableBytes,
    strikes: Vec<CbdtStrike>,
}

impl CbdtTable {
    pub(crate) fn parse(cblc: TableBytes, cbdt: TableBytes) -> Option<CbdtTable> {
        let loc: &[u8] = &cblc;
        if loc.len() < 8 || cbdt.len() < 4 {
            return None;
        }
        let n = be32(loc, 4) as usize;
        if n == 0 || !within(loc, 8, n.checked_mul(48)?) {
            return None;
        }
        // A BitmapSize record is 48 bytes; ppemX is at 44.
        let strikes: Vec<_> = (0..n)
            .map(|i| 8 + i * 48)
            .filter(|&r| loc[r + 44] > 0)
            .map(|r| CbdtStrike {
                ppem: f64::from(loc[r + 44]),
                index_array: be32(loc, r) as usize,
                num_index_sub_tables: be32(loc, r + 8) as usize,
            })
            .collect();
        (!strikes.is_empty()).then_some(CbdtTable {
            cblc,
            cbdt,
            strikes,
        })
    }

    #[cfg(test)]
    pub(crate) fn buffers(&self) -> Vec<&[u8]> {
        vec![&self.cblc, &self.cbdt]
    }

    pub(crate) fn bitmap_for(&self, gid: u16, size_pt: f64) -> Option<ColorBitmap> {
        let first = pick_strike(self.strikes.iter().map(|s| s.ppem), size_pt)?;
        strike_order(self.strikes.len(), first).find_map(|i| self.glyph_in(self.strikes[i], gid))
    }

    fn glyph_in(&self, s: CbdtStrike, gid: u16) -> Option<ColorBitmap> {
        let cblc = &self.cblc;
        for i in 0..s.num_index_sub_tables {
            let a = s.index_array.checked_add(i.checked_mul(8)?)?;
            if !within(cblc, a, 8) {
                return None;
            }
            let (first, last) = (be16(cblc, a), be16(cblc, a + 2));
            if gid < first || gid > last {
                continue;
            }
            let h = s.index_array.checked_add(be32(cblc, a + 4) as usize)?;
            if !within(cblc, h, 8) {
                return None;
            }
            let (index_format, image_format) = (be16(cblc, h), be16(cblc, h + 2));
            let image_data = be32(cblc, h + 4);
            let k = u32::from(gid - first);
            // The byte range of the image, from `image_data`. A sum above 32
            // bits is out of the table.
            let (start, end) = match index_format {
                // Offsets of 4 bytes.
                1 => {
                    let o = h + 8 + k as usize * 4;
                    if !within(cblc, o, 8) {
                        return None;
                    }
                    (be32(cblc, o), be32(cblc, o + 4))
                }
                // Images of one size.
                2 => {
                    if !within(cblc, h, 12) {
                        return None;
                    }
                    let size = be32(cblc, h + 8);
                    let start = k.checked_mul(size)?;
                    (start, start.checked_add(size)?)
                }
                _ => return None,
            };
            if end <= start {
                return None;
            }
            return self.decode(
                image_data.checked_add(start)?,
                image_data.checked_add(end)?,
                image_format,
                s.ppem,
            );
        }
        None
    }

    fn decode(&self, start: u32, end: u32, image_format: u16, ppem: f64) -> Option<ColorBitmap> {
        if end <= start {
            return None;
        }
        let rec = self.cbdt.get(start as usize..end as usize)?;
        // bearingX and bearingY are signed bytes of the glyph metrics.
        let bearings = |rec: &[u8]| (f64::from(rec[2] as i8), f64::from(rec[3] as i8));
        let ((ox, oy), data) = match image_format {
            // smallGlyphMetrics (5), data length (4), PNG.
            17 if rec.len() >= 9 => (bearings(rec), &rec[9..]),
            // bigGlyphMetrics (8), data length (4), PNG.
            18 if rec.len() >= 12 => (bearings(rec), &rec[12..]),
            // Data length (4), PNG; the metrics are those of the strike.
            19 if rec.len() >= 4 => ((0.0, 0.0), &rec[4..]),
            _ => return None,
        };
        let img = decode_png(data)?;
        Some(ColorBitmap {
            img,
            origin_x: ox,
            bearing_y: oy,
            ppem,
            has_bearing: oy != 0.0,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pick_strike_prefers_nearest_then_larger() {
        let pick = |ppems: &[f64], size: f64| pick_strike(ppems.iter().copied(), size);
        assert_eq!(pick(&[], 16.0), None);
        assert_eq!(pick(&[20.0, 32.0, 64.0], 32.0), Some(1));
        // 28 is 4 below 32 (counts 6) and 36 is 4 above (counts 4).
        assert_eq!(pick(&[28.0, 36.0], 32.0), Some(1));
        assert_eq!(pick(&[20.0, 300.0], 22.0), Some(0));
        assert_eq!(strike_order(3, 1).collect::<Vec<_>>(), [1, 0, 2]);
    }

    // Malformed bitmap tables give no table.
    #[test]
    fn malformed_tables() {
        let t = TableBytes::from_slice;
        assert!(SbixTable::parse(t(&[0; 7]), 10).is_none());
        assert!(SbixTable::parse(t(&[0; 64]), 0).is_none());
        assert!(SbixTable::parse(t(&[0, 1, 0, 1, 0xFF, 0xFF, 0xFF, 0xFF]), 10).is_none());
        assert!(CbdtTable::parse(t(&[0; 7]), t(&[0; 4])).is_none());
        assert!(CbdtTable::parse(t(&[0, 3, 0, 0, 0, 0, 0, 9, 0, 0]), t(&[0; 4])).is_none());
        assert!(decode_png(b"not a png").is_none());
    }
}
