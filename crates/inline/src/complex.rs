//! The OpenType shaper, for the scripts that need it. The shaper is
//! `harfrust`.

use omnidoc_font::{Face, Runes};

/// Reports whether a character needs the OpenType shaper: Arabic, Syriac,
/// Thaana, and the Arabic presentation forms. Their letters join, and
/// their marks are positioned by the font.
pub(crate) fn needs_complex_shaping(r: u32) -> bool {
    matches!(r, 0x0600..=0x07BF | 0x08A0..=0x08FF | 0xFB50..=0xFDFF | 0xFE70..=0xFEFF)
}

/// One glyph from the shaper, in em units.
pub(crate) struct ShapedGlyph {
    pub gid: u16,
    pub advance: f64,
    /// The characters of the cluster, on its first glyph only.
    pub runes: Runes,
    /// The first character of the cluster; 0 if there is none.
    pub cluster_rune: u32,
    pub x_offset: f64,
    pub y_offset: f64,
}

/// Shapes right-to-left text with a face. The glyphs are in logical order
/// (the order of the text). `None` if the face has no OpenType program or
/// the shaper gives no glyph.
pub(crate) fn shape_complex(face: &Face, text: &[u32]) -> Option<Vec<ShapedGlyph>> {
    shape_with(face, text, harfrust::Direction::RightToLeft)
}

/// Shapes left-to-right text with a face (an emoji sequence, whose font
/// makes one glyph of it with a ligature), as [`shape_complex`] does.
pub(crate) fn shape_left_to_right(face: &Face, text: &[u32]) -> Option<Vec<ShapedGlyph>> {
    shape_with(face, text, harfrust::Direction::LeftToRight)
}

fn shape_with(
    face: &Face,
    text: &[u32],
    direction: harfrust::Direction,
) -> Option<Vec<ShapedGlyph>> {
    if text.is_empty() || !face.is_open_type() {
        return None;
    }
    let upem = face.units_per_em();
    if upem <= 0.0 {
        return None;
    }
    #[cfg(test)]
    crate::work::shaping();
    let font = harfrust::ShaperFont::new(face.program().font());
    let mut buffer = harfrust::Buffer::new();
    for (cluster, &r) in text.iter().enumerate() {
        buffer.push(r, cluster as u32);
    }
    buffer.guess_segment_properties();
    buffer.set_direction(direction);
    harfrust::shape(&font, &mut buffer, harfrust::ShapeOptions::new()).ok()?;
    let infos = buffer.glyph_infos();
    if infos.is_empty() {
        return None;
    }
    // The clusters in order, once each: the characters of a cluster run
    // from it to the next higher cluster, and go to its first glyph.
    let mut clusters: Vec<usize> = infos.iter().map(|x| x.cluster as usize).collect();
    clusters.sort_unstable();
    clusters.dedup();
    let mut given = vec![false; clusters.len()];
    let mut out: Vec<ShapedGlyph> = infos
        .iter()
        .zip(buffer.glyph_positions())
        .map(|(info, pos)| {
            #[cfg(test)]
            crate::work::step(1);
            let start = info.cluster as usize;
            let k = clusters.partition_point(|&c| c < start);
            let first_of_cluster = given.get(k).is_some_and(|g| !g);
            if let Some(g) = given.get_mut(k) {
                *g = true;
            }
            let end = clusters.get(k + 1).copied().unwrap_or(text.len());
            let runes =
                if first_of_cluster && start < text.len() && end <= text.len() && end > start {
                    text[start..end]
                        .iter()
                        .filter_map(|&r| char::from_u32(r))
                        .collect()
                } else {
                    Runes::None
                };
            ShapedGlyph {
                gid: info.glyph_id as u16,
                advance: f64::from(pos.x_advance) / upem,
                runes,
                cluster_rune: text.get(start).copied().unwrap_or(0),
                x_offset: f64::from(pos.x_offset) / upem,
                y_offset: f64::from(pos.y_offset) / upem,
            }
        })
        .collect();
    // The shaper gives visual order; the line is kept in logical order
    // until its bidirectional reorder.
    if direction == harfrust::Direction::RightToLeft {
        out.reverse();
    }
    Some(out)
}
