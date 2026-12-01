//! `text-overflow: ellipsis` and `line-clamp`. Port of Go `ellipsis.go`.

use omnidoc_font::Style;
use omnidoc_layout_font::FaceCache;
use omnidoc_render::Rgba8;

use crate::breaking::visible_width;
use crate::Glyph;

pub const ELLIPSIS: char = '\u{2026}';

/// Cuts a line to `width_pt` with an ellipsis at its end, if the line is
/// wider. `None` if the line fits.
pub fn truncate_with_ellipsis(line: &[Glyph], width_pt: f64, ell: &Glyph) -> Option<Vec<Glyph>> {
    (visible_width(line) > width_pt).then(|| truncate(line, width_pt, ell))
}

/// Puts an ellipsis at the end of a line, also if the line fits: for the
/// last line of a clamped block. Glyphs are removed until the ellipsis
/// fits.
pub fn append_ellipsis(line: &[Glyph], width_pt: f64, ell: &Glyph) -> Vec<Glyph> {
    truncate(line, width_pt, ell)
}

fn truncate(line: &[Glyph], width_pt: f64, ell: &Glyph) -> Vec<Glyph> {
    let trim = |mut n: usize, total: &mut f64| {
        while n > 0 && line[n - 1].space {
            n -= 1;
            *total -= line[n].advance;
        }
        n
    };
    // The trailing spaces are not in the first total.
    let mut n = trim(line.len(), &mut 0.0);
    let mut total = 0.0;
    for g in &line[..n] {
        total += g.advance;
    }
    // Remove glyphs, and the spaces before each, until the ellipsis fits.
    while n > 0 && total + ell.advance > width_pt {
        n -= 1;
        total -= line[n].advance;
        n = trim(n, &mut total);
    }
    let mut out = line[..n].to_vec();
    // The ellipsis has the style of the text before it.
    let mut ell = ell.clone();
    if let Some(prev) = out.last() {
        ell.color = prev.color;
        ell.baseline_shift_pt = prev.baseline_shift_pt;
        ell.inline_box = prev.inline_box.clone();
    }
    out.push(ell);
    out
}

/// The ellipsis glyph of a family and style. `None` if the face has no
/// such glyph.
pub fn shape_ellipsis(
    faces: &FaceCache,
    family: &str,
    style: Style,
    size_pt: f64,
    color: Rgba8,
) -> Option<Glyph> {
    let face = faces.resolve(family, style)?;
    let r = u32::from(ELLIPSIS);
    let (outline, advance_em) = face.glyph_shared(r)?;
    let (asc, desc, gap) = face.metrics();
    Some(Glyph {
        gid: face.gid(r).unwrap_or(0) as u16,
        outline,
        advance: advance_em * size_pt,
        size_pt,
        color,
        ascent_pt: asc * size_pt,
        descent_pt: desc * size_pt,
        line_gap_pt: gap * size_pt,
        face: Some(face),
        runes: std::iter::once(ELLIPSIS).collect(),
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn glyphs(text: &str) -> Vec<Glyph> {
        text.chars()
            .map(|c| Glyph {
                advance: 10.0,
                space: c == ' ',
                runes: std::iter::once(c).collect(),
                ..Default::default()
            })
            .collect()
    }

    fn text(g: &[Glyph]) -> String {
        g.iter().flat_map(|g| g.runes.as_slice().to_vec()).collect()
    }

    // Go TestTruncateWithEllipsis*, TestAppendEllipsis.
    #[test]
    fn truncation() {
        let ell = Glyph {
            advance: 10.0,
            runes: std::iter::once(ELLIPSIS).collect(),
            ..Default::default()
        };
        let line = glyphs("ab cd ef");
        assert!(truncate_with_ellipsis(&line, 80.0, &ell).is_none());
        assert_eq!(
            truncate_with_ellipsis(&line, 60.0, &ell).map(|g| text(&g)),
            Some("ab cd\u{2026}".into())
        );
        assert_eq!(
            truncate_with_ellipsis(&line, 50.0, &ell).map(|g| text(&g)),
            Some("ab c\u{2026}".into())
        );
        assert_eq!(
            truncate_with_ellipsis(&line, 45.0, &ell).map(|g| text(&g)),
            Some("ab\u{2026}".into())
        );
        assert_eq!(
            truncate_with_ellipsis(&line, 0.0, &ell).map(|g| text(&g)),
            Some("\u{2026}".into())
        );
        assert_eq!(
            text(&append_ellipsis(&line, 200.0, &ell)),
            "ab cd ef\u{2026}"
        );
        assert_eq!(
            text(&append_ellipsis(&glyphs("ab  "), 200.0, &ell)),
            "ab\u{2026}"
        );
    }
}
