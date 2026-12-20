//! Text runs to glyphs.

use std::collections::HashSet;
use std::sync::Arc;

use omnidoc_font::{Face, Runes, Style};
use omnidoc_layout_font::FaceCache;
use omnidoc_render::Rgba8;

use crate::bidi::is_bidi_control;
use crate::complex::{needs_complex_shaping, shape_complex, shape_left_to_right, ShapedGlyph};
use crate::grapheme;
use crate::{Glyph, InlineEdge, Run};

/// The tab stops are each 8 space widths.
const TAB_SIZE: f64 = 8.0;

/// CSS `white-space` as (collapse spaces, keep newlines, wrap).
fn flags_for(white_space: &str) -> (bool, bool, bool) {
    match white_space {
        "nowrap" => (true, false, false),
        "pre" => (false, true, false),
        "pre-wrap" => (false, true, true),
        "pre-line" => (true, true, true),
        _ => (true, false, true),
    }
}

/// A character with no ink by definition: if a face has no glyph for it,
/// that is not a missing glyph.
fn invisible(r: u32) -> bool {
    matches!(
        r,
        0..=0x1F | 0x7F..=0x9F | 0xA0 | 0xAD | 0x2000..=0x200F | 0x2028..=0x202F | 0x205F | 0x3000
            | 0x2060..=0x2064 | 0x2066..=0x2069 | 0xFE00..=0xFE0F | 0xFEFF
    )
}

/// `a` modulo `m` by repeated subtraction, not by `%`; 0 if `m` is 0 or less.
fn modulo(mut a: f64, m: f64) -> f64 {
    if m <= 0.0 {
        return 0.0;
    }
    while a >= m {
        a -= m;
    }
    while a < 0.0 {
        a += m;
    }
    a
}

/// The glyph and advance of a colour glyph of a fallback face, for a
/// character that has no outline there.
fn color_glyph_in(face: &Face, r: u32) -> Option<f64> {
    if !face.has_color_glyphs() && !face.has_color_bitmaps() {
        return None;
    }
    let gid = face.gid(r)?;
    let has_layers = face.color_layers(gid as u16).is_some_and(|l| !l.is_empty());
    (has_layers || face.has_color_bitmaps()).then(|| face.glyph_advance(gid))
}

fn one(r: u32) -> Runes {
    char::from_u32(r).into_iter().collect()
}

/// The longest cluster that is shaped as an emoji sequence. The longest
/// sequences of Unicode (a family of four with skin tones) have 15
/// characters; a longer cluster takes a font for each character, so that
/// a chain of joiners is not shaped at length.
const MAX_EMOJI_SEQUENCE: usize = 32;

/// U+FE0F VARIATION SELECTOR-16, the emoji presentation selector.
const VS16: u32 = 0xFE0F;

/// The face that covers an emoji sequence, and its glyphs there: the first
/// face, of the ones below, whose shaping gives no `.notdef` and that has
/// the first character. The faces are the author faces (the face of the
/// run if it has the first character, and the fallback of the first
/// character in the family list) and the emoji fonts (the fallback with no
/// family, last, so that a text font with the first character and no
/// ligature does not keep the sequence from them).
///
/// A sequence with U+FE0F or a keycap asks for the emoji form: an author
/// face with a colour glyph for the first character comes first, then the
/// emoji fonts, then the other author faces. The emoji fonts are found by
/// the character that asks for the form, as a keycap digit is in many
/// text fonts. `None` if no face covers it; each character then finds its
/// own face.
///
/// The faces come from the face cache, and the shaper reuses the layout
/// tables of each face, so a sequence costs a shaping for each face that
/// is tried and no font parse.
fn shape_emoji_sequence(
    faces: &FaceCache,
    face: &Arc<Face>,
    family: &str,
    style: Style,
    cluster: &[u32],
) -> Option<(Arc<Face>, Vec<ShapedGlyph>)> {
    let &first = cluster.first()?;
    let base = char::from_u32(first)?;
    let has = |f: &Face| f.gid(first).is_some_and(|g| g != 0);
    let run = has(face).then(|| face.clone());
    let listed = faces.resolve_fallback(base, family, style);
    let form = [grapheme::KEYCAP, VS16]
        .into_iter()
        .find(|r| cluster.contains(r));
    let key = form.and_then(char::from_u32).unwrap_or(base);
    let emoji = faces.resolve_fallback(key, "", style);
    let order: [Option<&Arc<Face>>; 5] = if form.is_some() {
        let colour = |f: &&Arc<Face>| color_glyph_in(f, first).is_some();
        [
            run.as_ref().filter(colour),
            listed.as_ref().filter(colour),
            emoji.as_ref(),
            run.as_ref(),
            listed.as_ref(),
        ]
    } else {
        [run.as_ref(), listed.as_ref(), emoji.as_ref(), None, None]
    };
    let mut tried: [*const Face; 5] = [std::ptr::null(); 5];
    for (n, f) in order.into_iter().flatten().enumerate() {
        tried[n] = Arc::as_ptr(f);
        if tried[..n].contains(&Arc::as_ptr(f)) || !has(f) {
            continue;
        }
        if let Some(shaped) =
            shape_left_to_right(f, cluster).filter(|s| s.iter().all(|g| g.gid != 0))
        {
            return Some((f.clone(), shaped));
        }
    }
    None
}

/// Shapes runs to glyphs, in logical order. A run whose family gives no
/// face is skipped with a log message. A character with no glyph in its
/// face and in each fallback face is the `.notdef` mark of the face, with
/// one log message for each such character.
pub fn shape(faces: &FaceCache, runs: &[Run]) -> Vec<Glyph> {
    let log = |message: String| tracing::warn!("{message}");
    let mut out: Vec<Glyph> = Vec::new();
    let mut warned: HashSet<u32> = HashSet::new();
    // The width of the line so far, for tab stops.
    let mut line_col = 0.0;
    for r in runs {
        if r.hard_break {
            line_col = 0.0;
            out.push(Glyph {
                hard_break: true,
                ..Default::default()
            });
            continue;
        }
        if let Some(atomic) = &r.atomic {
            out.push(Glyph {
                advance: atomic.width_pt,
                atomic: Some(atomic.clone()),
                ..Default::default()
            });
            continue;
        }
        let style = Style {
            bold: r.bold,
            italic: r.italic,
        };
        let Some(face) = faces.resolve(&r.family, style) else {
            log(format!(
                "layout: no font for family {:?}; skipping run",
                r.family
            ));
            continue;
        };
        let (asc, desc, gap) = face.metrics();
        let (ascent_pt, descent_pt, line_gap_pt) =
            (asc * r.size_pt, desc * r.size_pt, gap * r.size_pt);
        if r.inline_box_edge != InlineEdge::None {
            out.push(Glyph {
                advance: r
                    .inline_box
                    .as_ref()
                    .map_or(0.0, |b| b.edge_pt(r.inline_box_edge)),
                size_pt: r.size_pt,
                ascent_pt,
                descent_pt,
                line_gap_pt,
                inline_box: r.inline_box.clone(),
                edge: r.inline_box_edge,
                no_wrap: true,
                ..Default::default()
            });
            continue;
        }
        // A colour with alpha 0 is not set: the text is opaque.
        let color = Rgba8 {
            a: if r.color.a == 0 { 0xFF } else { r.color.a },
            ..r.color
        };
        let (_, preserve_newlines, wrap) = flags_for(&r.white_space);
        // Letter spacing is after each glyph; word spacing is after each
        // space. An advance is not negative.
        let spaced = |advance: f64, word_separator: bool| {
            let advance = advance
                + r.letter_spacing_pt
                + if word_separator {
                    r.word_spacing_pt
                } else {
                    0.0
                };
            advance.max(0.0)
        };
        let space_em = face.glyph_shared(0x20).map_or(0.25, |(_, advance)| advance);
        let tab_stop = TAB_SIZE * space_em * r.size_pt;
        let base = Glyph {
            color,
            size_pt: r.size_pt,
            ascent_pt,
            descent_pt,
            line_gap_pt,
            no_wrap: !wrap,
            word_break: r.word_break,
            underline: r.underline,
            strike: r.strike,
            inline_box: r.inline_box.clone(),
            baseline_shift_pt: r.baseline_shift_pt,
            face: Some(face.clone()),
            ..Default::default()
        };
        let runes: Vec<u32> = r.text.chars().map(u32::from).collect();
        let mut ri = 0;
        // The end of the grapheme cluster at or before `ri`: each cluster
        // is scanned once.
        let mut cluster_end = 0;
        while ri < runes.len() {
            let mut rn = runes[ri];
            // An emoji sequence is one font run, so that its font can make
            // one glyph of it. A sequence that no font shapes whole takes a
            // font for each character, to the end of the cluster.
            if ri >= cluster_end {
                cluster_end = ri + grapheme::cluster_len(&runes[ri..]).max(1);
                let cluster = &runes[ri..cluster_end];
                let shaped = (cluster.len() <= MAX_EMOJI_SEQUENCE
                    && grapheme::is_emoji_sequence(cluster))
                .then(|| shape_emoji_sequence(faces, &face, &r.family, style, cluster))
                .flatten();
                if let Some((shape_face, shaped)) = shaped {
                    for sg in shaped {
                        let mut g = base.clone();
                        g.outline = shape_face.outline_shared(u32::from(sg.gid));
                        g.face = Some(shape_face.clone());
                        g.gid = sg.gid;
                        g.advance = spaced(sg.advance * r.size_pt, false);
                        g.runes = sg.runes;
                        g.bidi_rune = sg.cluster_rune;
                        g.x_shift_pt = sg.x_offset * r.size_pt;
                        g.baseline_shift_pt += sg.y_offset * r.size_pt;
                        line_col += g.advance;
                        out.push(g);
                    }
                    ri = cluster_end;
                    continue;
                }
            }
            if needs_complex_shaping(rn) {
                let end = ri
                    + runes[ri..]
                        .iter()
                        .take_while(|&&c| needs_complex_shaping(c))
                        .count();
                // A face with no glyph for the first character cannot
                // shape the run; a fallback face does.
                let fallback = || faces.resolve_fallback(char::from_u32(rn)?, &r.family, style);
                let shape_face = if face.glyph_shared(rn).is_some() {
                    face.clone()
                } else {
                    fallback().unwrap_or_else(|| face.clone())
                };
                if let Some(shaped) = shape_complex(&shape_face, &runes[ri..end]) {
                    for sg in shaped {
                        let mut g = base.clone();
                        g.outline = shape_face.outline_shared(u32::from(sg.gid));
                        g.face = Some(shape_face.clone());
                        g.gid = sg.gid;
                        g.advance = spaced(sg.advance * r.size_pt, false);
                        g.runes = sg.runes;
                        g.bidi_rune = sg.cluster_rune;
                        g.x_shift_pt = sg.x_offset * r.size_pt;
                        g.baseline_shift_pt += sg.y_offset * r.size_pt;
                        line_col += g.advance;
                        out.push(g);
                    }
                    ri = end;
                    continue;
                }
            }
            ri += 1;
            if rn == u32::from('\n') && preserve_newlines {
                out.push(Glyph {
                    hard_break: true,
                    size_pt: r.size_pt,
                    ascent_pt,
                    descent_pt,
                    line_gap_pt,
                    ..Default::default()
                });
                line_col = 0.0;
                continue;
            }
            if rn == u32::from('\t') && preserve_newlines {
                // To the next tab stop.
                let to_stop = tab_stop - modulo(line_col, tab_stop);
                let advance = if tab_stop > 0.0 && to_stop > 0.0 {
                    to_stop
                } else {
                    tab_stop
                };
                let mut g = base.clone();
                g.advance = spaced(advance, false);
                g.space = true;
                line_col += g.advance;
                out.push(g);
                continue;
            }
            if rn == u32::from('\n') || rn == u32::from('\t') {
                rn = 0x20;
            }
            // A bidirectional control has no glyph and no width; it stays
            // in the line for the reorder.
            if is_bidi_control(rn) {
                let mut g = base.clone();
                g.runes = one(rn);
                g.face = None;
                out.push(g);
                continue;
            }
            let mut glyph_face = face.clone();
            let mut found = face.glyph_shared(rn);
            if found.is_none() {
                if let Some(fb) =
                    char::from_u32(rn).and_then(|c| faces.resolve_fallback(c, &r.family, style))
                {
                    let in_fallback = fb
                        .glyph_shared(rn)
                        .or_else(|| color_glyph_in(&fb, rn).map(|advance| (None, advance)));
                    if in_fallback.is_some() {
                        (found, glyph_face) = (in_fallback, fb);
                    }
                }
            }
            let missing = found.is_none() && !invisible(rn);
            let (outline, advance_em) = match found {
                Some(glyph) => glyph,
                None if missing => {
                    if warned.insert(rn) {
                        log(format!(
                            "layout: no glyph for U+{rn:04X} in family {:?} or any fallback; drawing .notdef",
                            r.family
                        ));
                    }
                    let (outline, advance) = face.notdef_glyph_shared();
                    (Some(outline), advance)
                }
                None => (None, space_em),
            };
            let mut g = base.clone();
            g.outline = outline;
            g.space = rn == 0x20;
            // A space and a no-break space are word separators.
            g.advance = spaced(advance_em * r.size_pt, rn == 0x20 || rn == 0xA0);
            // The face and the glyph are for a backend that writes text. A
            // synthetic outline has none.
            match glyph_face.gid(rn).filter(|_| !missing) {
                Some(gid) => {
                    g.face = Some(glyph_face);
                    g.gid = gid as u16;
                    g.runes = one(rn);
                }
                None => {
                    g.face = None;
                    if missing {
                        g.runes = one(rn);
                    }
                }
            }
            line_col += g.advance;
            out.push(g);
        }
    }
    out
}
