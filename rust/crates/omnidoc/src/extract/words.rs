//! Glyphs grouped into words and lines (Go `words.go`), with the tolerance
//! rules of pdfplumber `extract_words`: a horizontal gap wider than a part of
//! the font size, or a space glyph, ends a word; a baseline shift wider than
//! a part of the font size ends a line.

use super::bidi::reorder_words_to_logical;
use super::Glyph;

/// A run of glyphs with no gap, on one baseline. `size` is the size of the
/// first glyph.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Word {
    pub text: String,
    pub x0: f64,
    pub x1: f64,
    pub y: f64,
    pub size: f64,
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

/// A gap wider than this part of the font size starts a word.
const WORD_GAP_FRAC: f64 = 0.15;
/// A baseline shift larger than this part of the font size starts a line.
const LINE_GAP_FRAC: f64 = 0.5;

/// How glyphs are grouped into lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Grouping {
    /// By baseline, then x; a glyph joins the line when its baseline is
    /// within the tolerance of the largest size of the line.
    Baseline,
    /// Go `buildLines`, for the differential test: Go sorts with a
    /// comparison that treats baselines within the tolerance as equal,
    /// which is not an order, so the result depends on its sort algorithm;
    /// and a glyph joins the line when its baseline is within the
    /// tolerance of the size of the glyph before it.
    Go,
}

/// The glyphs of a page as lines of words, from the top.
///
/// (Go `buildLines` can mix the glyphs of two lines that are near, and cut
/// a line where a small glyph follows a large one: see [`Grouping::Go`].)
pub(crate) fn build_lines(glyphs: &[Glyph], grouping: Grouping) -> Vec<Line> {
    if glyphs.is_empty() {
        return Vec::new();
    }
    let mut sorted = glyphs.to_vec();
    match grouping {
        Grouping::Baseline => sorted.sort_by(|a, b| a.y.total_cmp(&b.y).then(a.x.total_cmp(&b.x))),
        Grouping::Go => go_stable_sort(&mut sorted, |a, b| {
            if !nearly(a.y, b.y, line_tol(a.size, b.size)) {
                return a.y < b.y;
            }
            a.x < b.x
        }),
    }

    let mut lines = Vec::new();
    let mut cur: Vec<Glyph> = Vec::new();
    let mut cur_y = sorted[0].y;
    let mut cur_size = 0.0_f64;
    for g in sorted {
        if let Some(last) = cur.last() {
            let ref_size = match grouping {
                Grouping::Baseline => cur_size,
                Grouping::Go => last.size,
            };
            if !nearly(g.y, cur_y, line_tol(g.size, ref_size)) {
                lines.push(assemble_line(std::mem::take(&mut cur)));
            }
        }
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

/// Go `sort.SliceStable` (insertion sort of blocks of 20, then `symMerge`),
/// which gives the same order as Go for a comparison that is not an order.
fn go_stable_sort<T>(v: &mut [T], less: impl Fn(&T, &T) -> bool) {
    let less = |v: &[T], i: usize, j: usize| less(&v[i], &v[j]);
    let insertion = |v: &mut [T], a: usize, b: usize| {
        for i in a + 1..b {
            let mut j = i;
            while j > a && less(v, j, j - 1) {
                v.swap(j, j - 1);
                j -= 1;
            }
        }
    };
    let n = v.len();
    let mut block = 20;
    let (mut a, mut b) = (0, block);
    while b <= n {
        insertion(v, a, b);
        a = b;
        b += block;
    }
    insertion(v, a, n);
    while block < n {
        (a, b) = (0, 2 * block);
        while b <= n {
            sym_merge(v, a, a + block, b, &less);
            a = b;
            b += 2 * block;
        }
        if a + block < n {
            sym_merge(v, a, a + block, n, &less);
        }
        block *= 2;
    }
}

/// Go `symMerge_func`.
fn sym_merge<T>(
    v: &mut [T],
    a: usize,
    m: usize,
    b: usize,
    less: &impl Fn(&[T], usize, usize) -> bool,
) {
    if m - a == 1 {
        let (mut i, mut j) = (m, b);
        while i < j {
            let h = (i + j) / 2;
            if less(v, h, a) {
                i = h + 1;
            } else {
                j = h;
            }
        }
        for k in a..i.saturating_sub(1) {
            v.swap(k, k + 1);
        }
        return;
    }
    if b - m == 1 {
        let (mut i, mut j) = (a, m);
        while i < j {
            let h = (i + j) / 2;
            if !less(v, m, h) {
                i = h + 1;
            } else {
                j = h;
            }
        }
        let mut k = m;
        while k > i {
            v.swap(k, k - 1);
            k -= 1;
        }
        return;
    }
    let mid = (a + b) / 2;
    let n = mid + m;
    let (mut start, mut r) = if m > mid { (n - b, mid) } else { (a, m) };
    let p = n - 1;
    while start < r {
        let c = (start + r) / 2;
        if !less(v, p - c, c) {
            start = c + 1;
        } else {
            r = c;
        }
    }
    let end = n - start;
    if start < m && m < end {
        v[start..end].rotate_left(m - start);
    }
    if a < start && start < mid {
        sym_merge(v, a, start, mid, less);
    }
    if mid < end && end < b {
        sym_merge(v, mid, end, b, less);
    }
}

/// Go `assembleLine`: the glyphs of one baseline as words.
fn assemble_line(mut glyphs: Vec<Glyph>) -> Line {
    glyphs.sort_by(|a, b| a.x.total_cmp(&b.x));

    let mut words = Vec::new();
    let mut text = String::new();
    let (mut wx0, mut wx1, mut wy, mut wsize) = (0.0, 0.0, 0.0, 0.0);
    let mut started = false;
    let mut prev_x1 = 0.0;
    let mut end_word = |text: &mut String, started: &mut bool, x0, x1, y, size| {
        if *started && !text.is_empty() {
            words.push(Word {
                text: std::mem::take(text),
                x0,
                x1,
                y,
                size,
            });
        }
        text.clear();
        *started = false;
    };
    for g in &glyphs {
        if g.is_space {
            // A space is a hard word break.
            end_word(&mut text, &mut started, wx0, wx1, wy, wsize);
            prev_x1 = g.x1;
            continue;
        }
        let gap = g.x - prev_x1;
        if started && gap > WORD_GAP_FRAC * g.size.max(wsize) {
            end_word(&mut text, &mut started, wx0, wx1, wy, wsize);
        }
        if !started {
            (wx0, wy, wsize) = (g.x, g.y, g.size);
            started = true;
        }
        text.push(rune_or_placeholder(g.rune));
        wx1 = g.x1;
        prev_x1 = g.x1;
    }
    end_word(&mut text, &mut started, wx0, wx1, wy, wsize);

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

/// Go `median`: 0 for no value.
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

/// Go `bodyFontSize`: the median line size, each line counted once for each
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
        let lines = build_lines(&gs, Grouping::Baseline);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].text(), "hello world");
    }

    #[test]
    fn splits_lines() {
        let mut gs = glyph_string("top", 0.0, 100.0, 5.0, 0.0);
        gs.extend(glyph_string("bottom", 0.0, 120.0, 5.0, 0.0));
        let lines = build_lines(&gs, Grouping::Baseline);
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
        assert_eq!(build_lines(&gs, Grouping::Baseline)[0].text(), "ab cd");
    }

    #[test]
    fn unmapped_glyph_is_a_placeholder() {
        let mut gs = glyph_string("ab", 0.0, 100.0, 5.0, 0.0);
        gs[1].rune = 0;
        assert_eq!(build_lines(&gs, Grouping::Baseline)[0].text(), "a\u{FFFD}");
    }

    /// A small glyph after a large one on a raised baseline: Go cuts the
    /// line after it and mixes the order (`Grouping::Go`); the baseline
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
        let rs: Vec<String> = build_lines(&gs, Grouping::Baseline)
            .iter()
            .map(Line::text)
            .collect();
        assert_eq!(rs, ["ALLoffchanged"]);
        let go: Vec<String> = build_lines(&gs, Grouping::Go)
            .iter()
            .map(Line::text)
            .collect();
        assert_eq!(go, ["ALL", "offchanged"]);
    }

    #[test]
    fn go_stable_sort_matches_a_stable_sort_for_an_order() {
        // Many items, so that the merge runs; pairs with equal keys keep
        // their order.
        let v: Vec<(u32, usize)> = (0..500).map(|i| ((i * 7919 % 97) as u32, i)).collect();
        let mut go = v.clone();
        go_stable_sort(&mut go, |a, b| a.0 < b.0);
        let mut std = v;
        std.sort_by_key(|p| p.0);
        assert_eq!(go, std);
        for n in [0, 1, 2, 21, 40, 41, 61] {
            let v: Vec<(u32, usize)> = (0..n).map(|i| ((n - i) as u32 % 5, i)).collect();
            let mut go = v.clone();
            go_stable_sort(&mut go, |a, b| a.0 < b.0);
            let mut std = v;
            std.sort_by_key(|p| p.0);
            assert_eq!(go, std, "n={n}");
        }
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
                    size
                };
                n
            ],
        };
        assert_eq!(body_font_size(&[line(24.0, 1), line(10.0, 5)]), 10.0);
        assert_eq!(median(&[]), 0.0);
        assert_eq!(median(&[1.0, 3.0]), 2.0);
    }
}
