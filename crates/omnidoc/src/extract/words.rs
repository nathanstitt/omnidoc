//! Glyphs grouped into words and lines, with the tolerance
//! rules of pdfplumber `extract_words`: a horizontal gap wider than a part of
//! the font size, or a space glyph, ends a word; a baseline shift wider than
//! a part of the font size ends a line.

use omnidoc_content::FontStyle;

use super::bidi::reorder_words_to_logical;
use super::Glyph;

/// A run of glyphs with no gap, on one baseline. `size` is the size of the
/// first glyph; `style` is bold or italic when each glyph is.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct Word {
    pub text: String,
    pub x0: f64,
    pub x1: f64,
    pub y: f64,
    pub size: f64,
    pub style: FontStyle,
}

/// The words of one baseline, left to right. `size` is the median glyph
/// size.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Line {
    pub y: f64,
    pub x0: f64,
    pub x1: f64,
    pub size: f64,
    pub words: Vec<Word>,
}

/// A gap wider than this part of the font size, more than the
/// letter-spacing of the line, starts a word.
const WORD_GAP_FRAC: f64 = 0.15;
/// Gaps that differ by less than this part of the font size are equal
/// (poppler `uniformSpacing`): word gaps, not letter-spacing.
const UNIFORM_GAP_FRAC: f64 = 0.07;
/// The largest letter-spacing that the gaps of a line give, as a part of
/// the font size. A wider smallest gap is between the cells of a table.
const MAX_LETTER_SPACING_FRAC: f64 = 0.5;
/// The fewest gaps of a line that are equal to its letter-spacing.
const MIN_SPACED_GAPS: usize = 3;
/// A baseline shift larger than this part of the font size starts a line.
const LINE_GAP_FRAC: f64 = 0.5;

/// The glyphs of a page as lines of words, from the top: by baseline, then
/// x; a glyph joins the line when its baseline is within the tolerance of
/// the largest size of the line.
///
/// The sort does not use the tolerance: a comparison that treats near
/// baselines as equal is not an order, and can mix the glyphs of two near
/// lines. The largest size of the line, not the size of the glyph before,
/// sets the tolerance, so a small glyph after a large one does not cut the
/// line.
pub(crate) fn build_lines(glyphs: &[Glyph]) -> Vec<Line> {
    if glyphs.is_empty() {
        return Vec::new();
    }
    let mut sorted = glyphs.to_vec();
    // The glyphs of each rotation are in a frame of their own, so they
    // make lines of their own.
    sorted.sort_by(|a, b| {
        a.rotation
            .cmp(&b.rotation)
            .then(a.y.total_cmp(&b.y))
            .then(a.x.total_cmp(&b.x))
    });

    let mut lines = Vec::new();
    let mut cur: Vec<Glyph> = Vec::new();
    let mut cur_y = sorted[0].y;
    let mut cur_size = 0.0_f64;
    let mut cur_rotation = sorted[0].rotation;
    for g in sorted {
        let same_line =
            g.rotation == cur_rotation && nearly(g.y, cur_y, line_tol(g.size, cur_size));
        if !cur.is_empty() && !same_line {
            lines.push(assemble_line(std::mem::take(&mut cur)));
        }
        cur_rotation = g.rotation;
        if cur.is_empty() {
            cur_y = g.y;
            cur_size = 0.0;
        }
        cur_size = cur_size.max(g.size);
        cur.push(g);
    }
    if !cur.is_empty() {
        lines.push(assemble_line(cur));
    }
    lines
}

/// The glyphs of one baseline as words.
fn assemble_line(mut glyphs: Vec<Glyph>) -> Line {
    glyphs.sort_by(|a, b| a.x.total_cmp(&b.x));

    let mut words = Vec::new();
    let mut text = String::new();
    let (mut wx0, mut wx1, mut wy, mut wsize) = (0.0, 0.0, 0.0, 0.0);
    // A word is bold or italic when each of its glyphs is.
    let mut wstyle = FontStyle::default();
    let mut started = false;
    let mut prev_x1 = 0.0;
    let mut prev_size = 0.0;
    let spacing = letter_spacing(&glyphs);
    let mut end_word = |text: &mut String, started: &mut bool, x0, x1, y, size, style| {
        if *started && !text.is_empty() {
            words.push(Word {
                text: std::mem::take(text),
                x0,
                x1,
                y,
                size,
                style,
            });
        }
        text.clear();
        *started = false;
    };
    for g in &glyphs {
        if g.is_space {
            // A space is a hard word break.
            end_word(&mut text, &mut started, wx0, wx1, wy, wsize, wstyle);
            prev_x1 = g.x1;
            continue;
        }
        let gap = g.x - prev_x1 - spacing;
        if started && gap > WORD_GAP_FRAC * gap_size(prev_size, g.size) {
            end_word(&mut text, &mut started, wx0, wx1, wy, wsize, wstyle);
        }
        if started {
            wstyle.bold &= g.style.bold;
            wstyle.italic &= g.style.italic;
        } else {
            (wx0, wy, wsize, wstyle) = (g.x, g.y, g.size, g.style);
            started = true;
        }
        text.push(rune_or_placeholder(g.rune));
        wx1 = g.x1;
        prev_x1 = g.x1;
        prev_size = g.size;
    }
    end_word(&mut text, &mut started, wx0, wx1, wy, wsize, wstyle);

    // The words are in visual order; right-to-left text is put back in
    // reading order.
    let words = reorder_words_to_logical(words);
    let ys: Vec<f64> = glyphs.iter().map(|g| g.y).collect();
    let sizes: Vec<f64> = glyphs.iter().map(|g| g.size).filter(|&s| s > 0.0).collect();
    Line {
        y: median(&ys),
        x0: line_left(&words),
        x1: line_right(&words),
        size: median(&sizes),
        words,
    }
}

/// The font size that sets the word gap between two glyphs: the smaller of
/// their sizes (a space after large text is in the size of the text after
/// it, and before it in the size of the text before it); the other one if
/// a size is not above 0.
fn gap_size(before: f64, after: f64) -> f64 {
    if before > 0.0 && after > 0.0 {
        before.min(after)
    } else {
        before.max(after)
    }
}

/// The letter-spacing of a line (in x order): the smallest gap between two
/// glyphs that are not spaces, when it is above 0, not above
/// [`MAX_LETTER_SPACING_FRAC`] of the font size, the gaps are not all
/// equal, and more than half of the gaps, and at least
/// [`MIN_SPACED_GAPS`], are equal to it. 0 for a line with no
/// letter-spacing.
///
/// Letter-spacing puts a gap after each glyph, so the smallest gap is the
/// spacing, most gaps are equal to it, and the word gaps are wider by a
/// space. Equal gaps are the word gaps of one-letter words, as poppler
/// reads them; gaps of two widths (a formula of one-glyph tokens) are word
/// gaps too.
fn letter_spacing(glyphs: &[Glyph]) -> f64 {
    let gaps: Vec<f64> = glyphs
        .windows(2)
        .filter(|w| !w[0].is_space && !w[1].is_space)
        .map(|w| w[1].x - w[0].x1)
        .collect();
    let sizes: Vec<f64> = glyphs.iter().map(|g| g.size).filter(|&s| s > 0.0).collect();
    let size = median(&sizes);
    let (Some(min), Some(max)) = (
        gaps.iter().copied().reduce(f64::min),
        gaps.iter().copied().reduce(f64::max),
    ) else {
        return 0.0;
    };
    if min <= 0.0 || min > MAX_LETTER_SPACING_FRAC * size || max - min < UNIFORM_GAP_FRAC * size {
        return 0.0;
    }
    let spaced = gaps
        .iter()
        .filter(|&&g| g - min < UNIFORM_GAP_FRAC * size)
        .count();
    if spaced < MIN_SPACED_GAPS || 2 * spaced <= gaps.len() {
        return 0.0;
    }
    min
}

impl Line {
    /// The words joined by one space.
    pub(crate) fn text(&self) -> String {
        let parts: Vec<&str> = self.words.iter().map(|w| w.text.as_str()).collect();
        parts.join(" ")
    }
}

/// U+FFFD for a glyph that the font gives no character for (0), or a value
/// that is not a character.
fn rune_or_placeholder(r: u32) -> char {
    if r == 0 {
        return '\u{FFFD}';
    }
    char::from_u32(r).unwrap_or('\u{FFFD}')
}

/// The baseline tolerance of two sizes.
fn line_tol(a: f64, b: f64) -> f64 {
    LINE_GAP_FRAC * a.max(b).max(1.0)
}

pub(crate) fn nearly(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() <= tol
}

pub(crate) fn line_left(words: &[Word]) -> f64 {
    words.iter().map(|w| w.x0).reduce(f64::min).unwrap_or(0.0)
}

pub(crate) fn line_right(words: &[Word]) -> f64 {
    words.iter().map(|w| w.x1).reduce(f64::max).unwrap_or(0.0)
}

/// The median of the values; the mean of the two middle values for an even
/// count; 0 for no value.
pub(crate) fn median(vals: &[f64]) -> f64 {
    if vals.is_empty() {
        return 0.0;
    }
    let mut v = vals.to_vec();
    v.sort_by(f64::total_cmp);
    let n = v.len();
    if n % 2 == 1 {
        v[n / 2]
    } else {
        (v[n / 2 - 1] + v[n / 2]) / 2.0
    }
}

/// The body font size: the median line size, each line counted once for each
/// word, so that the body text outweighs the headings.
pub(crate) fn body_font_size(lines: &[Line]) -> f64 {
    let mut sizes = Vec::new();
    for l in lines.iter().filter(|l| l.size > 0.0) {
        let n = l.words.len().max(1);
        sizes.extend(std::iter::repeat_n(l.size, n));
    }
    median(&sizes)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn glyph(r: char, x: f64, y: f64, advance: f64) -> Glyph {
        Glyph {
            rune: r as u32,
            x,
            y,
            x1: x + advance,
            size: 10.0,
            is_space: false,
            style: FontStyle::default(),
            rotation: 0,
        }
    }

    /// The glyphs of `s` from `x0`, each `advance` wide with `gap` between.
    pub(crate) fn glyph_string(s: &str, x0: f64, y: f64, advance: f64, gap: f64) -> Vec<Glyph> {
        let mut x = x0;
        s.chars()
            .map(|c| {
                let g = glyph(c, x, y, advance);
                x += advance + gap;
                g
            })
            .collect()
    }

    #[test]
    fn groups_words() {
        let mut gs = glyph_string("hello", 0.0, 100.0, 5.0, 0.0);
        gs.extend(glyph_string("world", 28.0, 100.0, 5.0, 0.0));
        let lines = build_lines(&gs);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].text(), "hello world");
    }

    #[test]
    fn splits_lines() {
        let mut gs = glyph_string("top", 0.0, 100.0, 5.0, 0.0);
        gs.extend(glyph_string("bottom", 0.0, 120.0, 5.0, 0.0));
        let lines = build_lines(&gs);
        let texts: Vec<String> = lines.iter().map(Line::text).collect();
        assert_eq!(texts, ["top", "bottom"]);
    }

    #[test]
    fn space_glyph_splits_words() {
        let mut gs = glyph_string("ab", 0.0, 100.0, 5.0, 0.0);
        let mut sp = glyph(' ', 10.0, 100.0, 0.0);
        sp.is_space = true;
        gs.push(sp);
        gs.extend(glyph_string("cd", 10.0, 100.0, 5.0, 0.0));
        assert_eq!(build_lines(&gs)[0].text(), "ab cd");
    }

    /// Letter-spacing (CSS `letter-spacing`, or `Tc`) puts a gap wider than
    /// the word gap fraction after each glyph; the words are where the gap
    /// is wider than that spacing.
    #[test]
    fn letter_spacing_keeps_words() {
        let mut gs = glyph_string("spaced", 0.0, 100.0, 5.0, 2.0);
        gs.extend(glyph_string("out", 46.0, 100.0, 5.0, 2.0));
        gs.extend(glyph_string("words", 71.0, 100.0, 5.0, 2.0));
        assert_eq!(build_lines(&gs)[0].text(), "spaced out words");
    }

    /// The word gap after a large glyph is the space of the smaller text
    /// that follows: the test uses the sizes of the two glyphs at the gap,
    /// not the size of the large word.
    #[test]
    fn gap_after_large_text_is_a_word_gap() {
        let mut gs = glyph_string("Big", 0.0, 100.0, 15.0, 0.0);
        gs.iter_mut().for_each(|g| g.size = 30.0);
        // 3 points: a space at 10 points, a tenth of the large size.
        gs.extend(glyph_string("and", 48.0, 100.0, 5.0, 0.0));
        gs.extend(glyph_string("more", 66.0, 100.0, 5.0, 0.0));
        assert_eq!(build_lines(&gs)[0].text(), "Big and more");
    }

    /// Gaps that are all equal are word gaps (one-letter words), not
    /// letter-spacing; a gap wider than half an em is not letter-spacing
    /// (the cells of a table row).
    #[test]
    fn equal_or_wide_gaps_are_word_gaps() {
        let gs = glyph_string("abcd", 0.0, 100.0, 5.0, 2.0);
        assert_eq!(build_lines(&gs)[0].text(), "a b c d");
        let mut gs = glyph_string("12", 0.0, 100.0, 5.0, 6.0);
        gs.extend(glyph_string("3", 30.0, 100.0, 5.0, 0.0));
        assert_eq!(build_lines(&gs)[0].text(), "1 2 3");
    }

    /// One-glyph tokens with gaps of two widths (TeX puts a medium space
    /// around `+` and a thick one around `=`, and the side bearings
    /// differ): the smaller gaps are not letter-spacing, so each token is
    /// a word.
    #[test]
    fn unequal_gaps_of_one_glyph_tokens_are_word_gaps() {
        for (narrow, wide) in [(2.2, 2.8), (2.2, 3.0)] {
            let mut gs = Vec::new();
            let mut x = 0.0;
            for (i, c) in "a+b=c+d".chars().enumerate() {
                gs.push(glyph(c, x, 100.0, 5.0));
                x += 5.0 + if i % 2 == 0 { narrow } else { wide };
            }
            assert_eq!(
                build_lines(&gs)[0].text(),
                "a + b = c + d",
                "gaps {narrow} and {wide}"
            );
        }
    }

    #[test]
    fn unmapped_glyph_is_a_placeholder() {
        let mut gs = glyph_string("ab", 0.0, 100.0, 5.0, 0.0);
        gs[1].rune = 0;
        assert_eq!(build_lines(&gs)[0].text(), "a\u{FFFD}");
    }

    /// A small glyph after a large one on a raised baseline: the baseline
    /// grouping keeps one line, in x order.
    #[test]
    fn mixed_sizes_stay_on_one_line() {
        let mut gs = glyph_string("ALL", 72.0, 82.3, 6.0, 0.0);
        let mut small = glyph_string("off", 90.0, 87.4, 4.0, 0.0);
        small.iter_mut().for_each(|g| g.size = 8.25);
        gs.extend(small);
        let mut big = glyph_string("changed", 102.0, 85.8, 6.0, 0.0);
        big.iter_mut().for_each(|g| g.size = 11.0);
        gs.extend(big);
        let rs: Vec<String> = build_lines(&gs).iter().map(Line::text).collect();
        assert_eq!(rs, ["ALLoffchanged"]);
    }

    #[test]
    fn body_size_is_weighted_by_words() {
        let line = |size: f64, n: usize| Line {
            y: 0.0,
            x0: 0.0,
            x1: 0.0,
            size,
            words: vec![
                Word {
                    text: "w".into(),
                    x0: 0.0,
                    x1: 1.0,
                    y: 0.0,
                    size,
                    ..Word::default()
                };
                n
            ],
        };
        assert_eq!(body_font_size(&[line(24.0, 1), line(10.0, 5)]), 10.0);
        assert_eq!(median(&[]), 0.0);
        assert_eq!(median(&[1.0, 3.0]), 2.0);
    }
}
