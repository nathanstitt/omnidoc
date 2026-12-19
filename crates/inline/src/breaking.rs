//! Glyphs to lines.

use crate::bidi::{reorder, ParagraphDirection};
use crate::grapheme::ClusterStarts;
use crate::{Glyph, WordBreakMode};

/// One line of glyphs with its measures.
#[derive(Clone, Default)]
pub struct Line {
    pub glyphs: Vec<Glyph>,
    /// The width with no trailing spaces.
    pub width_pt: f64,
    /// The largest ascent and descent of the text glyphs.
    pub ascent_pt: f64,
    pub descent_pt: f64,
    /// The largest extent of the atomic boxes above and below the baseline.
    pub atom_ascent_pt: f64,
    pub atom_descent_pt: f64,
    pub line_gap_pt: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
    Justify,
}

/// Where a line starts, and the width to add to each space (justify).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Placement {
    pub start_x: f64,
    pub extra_per_space: f64,
}

/// Places a line of width `width_pt` in `avail_width` from `origin_x`. The
/// last line of a justified paragraph is not justified.
pub fn place(
    align: Align,
    origin_x: f64,
    avail_width: f64,
    width_pt: f64,
    space_count: usize,
    last: bool,
) -> Placement {
    let mut p = Placement {
        start_x: origin_x,
        extra_per_space: 0.0,
    };
    match align {
        Align::Right => p.start_x = origin_x + (avail_width - width_pt),
        Align::Center => p.start_x = origin_x + (avail_width - width_pt) / 2.0,
        Align::Justify if !last && space_count > 0 => {
            p.extra_per_space = ((avail_width - width_pt) / space_count as f64).max(0.0);
        }
        _ => {}
    }
    p
}

/// A line of glyphs in logical order, with its measures.
pub fn make_line(glyphs: Vec<Glyph>) -> Line {
    let mut l = Line {
        width_pt: visible_width(&glyphs),
        ..Default::default()
    };
    for g in &glyphs {
        if let Some(atomic) = &g.atomic {
            l.atom_ascent_pt = l.atom_ascent_pt.max(atomic.baseline_pt);
            l.atom_descent_pt = l.atom_descent_pt.max(atomic.height_pt - atomic.baseline_pt);
            continue;
        }
        l.ascent_pt = l.ascent_pt.max(g.ascent_pt);
        l.descent_pt = l.descent_pt.max(g.descent_pt);
        l.line_gap_pt = l.line_gap_pt.max(g.line_gap_pt);
    }
    l.glyphs = glyphs;
    l
}

/// [`make_line`], with the glyphs in visual order for the direction of the
/// paragraph.
pub fn make_visual_line(glyphs: Vec<Glyph>, dir: ParagraphDirection) -> Line {
    let reordered = reorder(&glyphs, dir);
    let mut l = make_line(glyphs);
    if let Some(reordered) = reordered {
        l.glyphs = reordered;
    }
    l
}

fn trailing_spaces_removed(glyphs: &[Glyph]) -> &[Glyph] {
    let end = glyphs.iter().rposition(|g| !g.space).map_or(0, |i| i + 1);
    &glyphs[..end]
}

/// The width of the glyphs with no trailing spaces.
pub fn visible_width(glyphs: &[Glyph]) -> f64 {
    let mut w = 0.0;
    for g in trailing_spaces_removed(glyphs) {
        w += g.advance;
    }
    w
}

/// The count of spaces that are not trailing spaces.
pub fn count_spaces(glyphs: &[Glyph]) -> usize {
    trailing_spaces_removed(glyphs)
        .iter()
        .filter(|g| g.space)
        .count()
}

/// Running widths of a line: the total, and the trailing spaces.
#[derive(Default)]
struct Widths {
    total: f64,
    trail: f64,
}

impl Widths {
    fn add(&mut self, g: &Glyph) {
        self.total += g.advance;
        self.trail = if g.space { self.trail + g.advance } else { 0.0 };
    }

    fn visible(&self) -> f64 {
        self.total - self.trail
    }
}

/// Breaks glyphs into lines. The first line has `first_width_pt`; the
/// others have `max_width_pt`. A line breaks at its last space; text with
/// no permitted break stays on its line and overflows. There is one line
/// at least.
pub fn break_lines(glyphs: Vec<Glyph>, max_width_pt: f64, first_width_pt: f64) -> Vec<Line> {
    lines_with(
        glyphs,
        max_width_pt,
        first_width_pt,
        &mut BreakSearch::default(),
    )
}

/// [`break_lines`] with a break search of the caller, whose `probes` count
/// the work.
fn lines_with(
    glyphs: Vec<Glyph>,
    max_width_pt: f64,
    first_width_pt: f64,
    search: &mut BreakSearch,
) -> Vec<Line> {
    let mut lines = Vec::new();
    let mut avail = first_width_pt;
    let mut cur: Vec<Glyph> = Vec::new();
    let mut widths = Widths::default();
    for g in glyphs {
        if g.hard_break {
            // A break on an empty line keeps its metrics for the line.
            if cur.is_empty() {
                cur.push(g);
            }
            lines.push(make_line(std::mem::take(&mut cur)));
            widths = Widths::default();
            search.reset();
            avail = max_width_pt;
            continue;
        }
        widths.add(&g);
        cur.push(g);
        if widths.visible() <= avail {
            continue;
        }
        let Some((keep, drop_breaker)) = search.choose_break(&cur, cur.len() - 1) else {
            continue;
        };
        let rest = cur.split_off(keep + usize::from(drop_breaker));
        cur.truncate(keep);
        lines.push(make_line(std::mem::replace(&mut cur, rest)));
        widths = Widths::default();
        cur.iter().for_each(|g| widths.add(g));
        search.reset();
        avail = max_width_pt;
    }
    if !cur.is_empty() {
        lines.push(make_line(cur));
    }
    if lines.is_empty() {
        lines.push(Line::default());
    }
    lines
}

/// The first line of the glyphs for a width, and the rest.
pub fn break_next(glyphs: &[Glyph], width_pt: f64) -> (&[Glyph], &[Glyph]) {
    break_next_wrap(glyphs, width_pt, true)
}

/// [`break_next`]; with `wrap` false the line ends only at a forced break.
/// A forced break is not in the line and not in the rest, but a line that
/// starts with one is that break.
pub fn break_next_wrap(glyphs: &[Glyph], width_pt: f64, wrap: bool) -> (&[Glyph], &[Glyph]) {
    next_line(glyphs, width_pt, wrap, &mut BreakSearch::default())
}

/// [`break_next_wrap`] with a break search of the caller, whose `probes`
/// count the work.
fn next_line<'a>(
    glyphs: &'a [Glyph],
    width_pt: f64,
    wrap: bool,
    search: &mut BreakSearch,
) -> (&'a [Glyph], &'a [Glyph]) {
    let mut widths = Widths::default();
    for (i, g) in glyphs.iter().enumerate() {
        if g.hard_break {
            return (&glyphs[..i.max(1)], &glyphs[i + 1..]);
        }
        if !wrap {
            continue;
        }
        widths.add(g);
        if widths.visible() <= width_pt {
            continue;
        }
        if let Some((keep, drop_breaker)) = search.choose_break(&glyphs[..=i], i) {
            return (&glyphs[..keep], &glyphs[keep + usize::from(drop_breaker)..]);
        }
    }
    (glyphs, &[])
}

/// The break search of one line. Whether a line can break before a glyph
/// depends only on that glyph and the glyphs before it, so a search that
/// found no break up to `idx` need not look there again: an unbreakable
/// run (`nowrap`) of n glyphs over the width costs O(n), not O(n^2). For the
/// same reason the cluster starts of the line are worked out once.
#[derive(Default)]
struct BreakSearch {
    /// The first glyph that a search looks at.
    from: usize,
    /// The glyphs looked at, a work counter for the tests.
    probes: usize,
    clusters: ClusterStarts,
}

impl BreakSearch {
    /// The search of a new line.
    fn reset(&mut self) {
        self.from = 0;
        self.clusters.clear();
    }

    /// The work of the search, for the tests.
    #[cfg(test)]
    fn work(&self) -> usize {
        self.probes + self.clusters.work
    }

    /// Where to break a line that overflows at glyph `idx`: the count of
    /// glyphs to keep, and whether the glyph at the break is dropped (a
    /// space). `None` if no break is permitted.
    fn choose_break(&mut self, glyphs: &[Glyph], idx: usize) -> Option<(usize, bool)> {
        let space = (self.from..=idx).rev().find(|&i| {
            self.probes += 1;
            glyphs[i].space && !glyphs[i].no_wrap
        });
        // `word-break: break-all` breaks between clusters after the last space.
        let eager = self.last_cluster_break(glyphs, idx, WordBreakMode::eager);
        let found = match (eager, space) {
            (Some(e), s) if s.is_none_or(|s| e > s) => Some((e, false)),
            (_, Some(s)) => Some((s, true)),
            (_, None) => self
                .last_cluster_break(glyphs, idx, WordBreakMode::last_resort)
                .map(|b| (b, false)),
        };
        if found.is_none() {
            self.from = idx + 1;
        }
        found
    }

    /// The last glyph from `self.from` to `idx` that a line can break
    /// before, for glyphs whose mode passes `permits`.
    fn last_cluster_break(
        &mut self,
        glyphs: &[Glyph],
        idx: usize,
        permits: fn(WordBreakMode) -> bool,
    ) -> Option<usize> {
        let idx = idx.min(glyphs.len().saturating_sub(1));
        let (probes, clusters) = (&mut self.probes, &mut self.clusters);
        (self.from.max(1)..=idx).rev().find(|&i| {
            *probes += 1;
            !glyphs[i].no_wrap
                && !glyphs[i - 1].no_wrap
                && permits(glyphs[i].word_break)
                && clusters.is_start(glyphs, i)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Glyphs of advance 10 for each character; a space is a space.
    fn glyphs(text: &str) -> Vec<Glyph> {
        text.chars()
            .map(|c| Glyph {
                advance: 10.0,
                space: c == ' ',
                hard_break: c == '\n',
                runes: std::iter::once(c).collect(),
                ..Default::default()
            })
            .collect()
    }

    fn text(g: &[Glyph]) -> String {
        g.iter().flat_map(|g| g.runes.as_slice().to_vec()).collect()
    }

    /// The break of a line before [`BreakSearch`]: each call searches the
    /// whole line, and asks [`cluster_start`] for each glyph.
    fn full_choose_break(glyphs: &[Glyph], idx: usize) -> Option<(usize, bool)> {
        use crate::grapheme::cluster_start;
        let last = |permits: fn(WordBreakMode) -> bool| {
            (1..=idx.min(glyphs.len().saturating_sub(1)))
                .rev()
                .find(|&i| {
                    !glyphs[i].no_wrap
                        && !glyphs[i - 1].no_wrap
                        && permits(glyphs[i].word_break)
                        && cluster_start(glyphs, i)
                })
        };
        let space = (0..=idx)
            .rev()
            .find(|&i| glyphs[i].space && !glyphs[i].no_wrap);
        match (last(WordBreakMode::eager), space) {
            (Some(e), s) if s.is_none_or(|s| e > s) => Some((e, false)),
            (_, Some(s)) => Some((s, true)),
            (_, None) => last(WordBreakMode::last_resort).map(|b| (b, false)),
        }
    }

    /// [`next_line`] with [`full_choose_break`].
    fn full_next_line(glyphs: &[Glyph], width_pt: f64) -> (&[Glyph], &[Glyph]) {
        let mut widths = Widths::default();
        for (i, g) in glyphs.iter().enumerate() {
            if g.hard_break {
                return (&glyphs[..i.max(1)], &glyphs[i + 1..]);
            }
            widths.add(g);
            if widths.visible() <= width_pt {
                continue;
            }
            if let Some((keep, drop)) = full_choose_break(&glyphs[..=i], i) {
                return (&glyphs[..keep], &glyphs[keep + usize::from(drop)..]);
            }
        }
        (glyphs, &[])
    }

    /// [`break_lines`] with [`full_choose_break`].
    fn full_break_lines(glyphs: Vec<Glyph>, width: f64) -> Vec<Vec<Glyph>> {
        let mut lines = Vec::new();
        let mut cur: Vec<Glyph> = Vec::new();
        let mut widths = Widths::default();
        for g in glyphs {
            if g.hard_break {
                if cur.is_empty() {
                    cur.push(g);
                }
                lines.push(std::mem::take(&mut cur));
                widths = Widths::default();
                continue;
            }
            widths.add(&g);
            cur.push(g);
            if widths.visible() <= width {
                continue;
            }
            let Some((keep, drop)) = full_choose_break(&cur, cur.len() - 1) else {
                continue;
            };
            let rest = cur.split_off(keep + usize::from(drop));
            cur.truncate(keep);
            lines.push(std::mem::replace(&mut cur, rest));
            widths = Widths::default();
            cur.iter().for_each(|g| widths.add(g));
        }
        if !cur.is_empty() || lines.is_empty() {
            lines.push(cur);
        }
        lines
    }

    fn ids(g: &[Glyph]) -> Vec<u16> {
        g.iter().map(|g| g.gid).collect()
    }

    /// A row of `len` glyphs from a fixed generator: letters, spaces,
    /// marks of no width, pictographs, joiners and breaks, each with a
    /// random `no_wrap` and word-break mode; `gid` is the place.
    fn generated_row(x: &mut u64, len: usize) -> Vec<Glyph> {
        let mut next = |n: u64| {
            *x = x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            (*x >> 33) % n
        };
        let modes = [
            WordBreakMode::Normal,
            WordBreakMode::Word,
            WordBreakMode::Anywhere,
            WordBreakMode::All,
            WordBreakMode::KeepAll,
        ];
        (0..len)
            .map(|i| {
                let (c, advance) = match next(8) {
                    0..=2 => ('a', 10.0),
                    3 => (' ', 10.0),
                    4 => ('\u{301}', 0.0),
                    5 => ('\u{1F468}', 12.0),
                    6 => ('\u{200D}', 0.0),
                    _ => ('\n', 0.0),
                };
                Glyph {
                    advance,
                    space: c == ' ',
                    hard_break: c == '\n',
                    no_wrap: next(4) == 0,
                    word_break: modes[next(5) as usize],
                    runes: std::iter::once(c).collect(),
                    gid: i as u16,
                    ..Default::default()
                }
            })
            .collect()
    }

    /// The search that goes on from where it found no break, and keeps the
    /// cluster starts, breaks the lines where the full search does.
    #[test]
    fn the_search_breaks_where_the_full_search_breaks() {
        let mut x: u64 = 0x2545_F491_4F6C_DD1D;
        for round in 0..3000 {
            let len = 1 + round % 40;
            let g = generated_row(&mut x, len);
            for width in [5.0, 25.0, 45.0, 85.0] {
                let mut rest = &g[..];
                let mut full_rest = &g[..];
                while !rest.is_empty() {
                    let (line, after) = break_next(rest, width);
                    let (full_line, full_after) = full_next_line(full_rest, width);
                    assert_eq!(ids(line), ids(full_line), "round {round}, width {width}");
                    (rest, full_rest) = (after, full_after);
                }
                assert!(full_rest.is_empty(), "round {round}, width {width}");
                let have: Vec<_> = break_lines(g.clone(), width, width)
                    .iter()
                    .map(|l| ids(&l.glyphs))
                    .collect();
                let want: Vec<_> = full_break_lines(g.clone(), width)
                    .iter()
                    .map(|l| ids(l))
                    .collect();
                assert_eq!(have, want, "round {round}, width {width}");
            }
        }
    }

    fn lines(src: &str, width: f64, mode: WordBreakMode) -> Vec<String> {
        let mut g = glyphs(src);
        g.iter_mut().for_each(|g| g.word_break = mode);
        break_lines(g, width, width)
            .iter()
            .map(|l| text(&l.glyphs))
            .collect()
    }

    #[test]
    fn breaks() {
        assert_eq!(
            lines("aa bb cc", 50.0, WordBreakMode::Normal),
            ["aa bb", "cc"]
        );
        assert_eq!(
            lines("aaaaaaa bb", 50.0, WordBreakMode::Normal),
            ["aaaaaaa", "bb"]
        );
        assert_eq!(
            lines("aaaaaaa bb", 50.0, WordBreakMode::Word),
            ["aaaaa", "aa bb"]
        );
        assert_eq!(lines("aa bbbb", 50.0, WordBreakMode::All), ["aa bb", "bb"]);
        assert_eq!(
            lines("a\n\nb", 50.0, WordBreakMode::Normal),
            ["a", "\n", "b"]
        );
        assert_eq!(lines("", 50.0, WordBreakMode::Normal), [""]);
        // Trailing spaces do not count for the width.
        assert_eq!(
            lines("aaaaa   b", 50.0, WordBreakMode::Normal),
            ["aaaaa  ", "b"]
        );
    }

    /// One grapheme cluster of a letter and many combining marks (a glyph
    /// for each mark: the plain shaper gives each character its glyph) is
    /// one unbreakable run under `overflow-wrap` and `word-break`. Each
    /// glyph past the width asked for the cluster start before it, and that
    /// walked back to the letter each time.
    #[test]
    fn a_long_cluster_is_walked_once() {
        let text: String = std::iter::once('a')
            .chain(std::iter::repeat_n('\u{301}', 3000))
            .collect();
        for mode in [WordBreakMode::Word, WordBreakMode::All] {
            let mut g = glyphs(&text);
            g.iter_mut().for_each(|g| g.word_break = mode);
            let n = g.len();

            let mut search = BreakSearch::default();
            let (line, rest) = next_line(&g, 5.0, true, &mut search);
            assert_eq!((line.len(), rest.len()), (n, 0), "{mode:?}");
            assert!(search.work() <= 6 * n, "{mode:?}: work {}", search.work());

            let mut search = BreakSearch::default();
            assert_eq!(lines_with(g, 5.0, 5.0, &mut search).len(), 1);
            assert!(search.work() <= 6 * n, "{mode:?}: work {}", search.work());
        }
    }

    /// An unbreakable run over the width looks at each glyph a bounded
    /// number of times. It looked at the whole run again for each glyph
    /// past the width: in a fuzz input of the target open_html, an unclosed
    /// tag in a `nowrap` block made the rest of an 85 KB page one run (4 s
    /// natively, over 250 s in the fuzz build).
    #[test]
    fn an_unbreakable_run_is_searched_once() {
        let mut g = glyphs(&"ab ".repeat(2000));
        g.iter_mut().for_each(|g| g.no_wrap = true);
        let n = g.len();

        let mut search = BreakSearch::default();
        let (line, rest) = next_line(&g, 50.0, true, &mut search);
        assert_eq!((line.len(), rest.len()), (n, 0));
        assert!(search.work() <= 3 * n, "work {}, {n} glyphs", search.work());

        let mut search = BreakSearch::default();
        let lines = lines_with(g, 50.0, 50.0, &mut search);
        assert_eq!(lines.len(), 1);
        assert!(search.work() <= 3 * n, "work {}, {n} glyphs", search.work());
    }

    /// The search goes on from where it found no break, so the break after
    /// an unbreakable run is still found, and a new line searches from its
    /// start.
    #[test]
    fn a_break_after_an_unbreakable_run() {
        let mut g = glyphs("aaaaaaaa bb cc\nd ee");
        g[..8].iter_mut().for_each(|g| g.no_wrap = true);
        let (line, rest) = break_next(&g, 50.0);
        assert_eq!(
            (text(line), text(rest)),
            ("aaaaaaaa".into(), "bb cc\nd ee".into())
        );
        let lines: Vec<String> = break_lines(g, 50.0, 50.0)
            .iter()
            .map(|l| text(&l.glyphs))
            .collect();
        assert_eq!(lines, ["aaaaaaaa", "bb cc", "d ee"]);
    }

    #[test]
    fn next_line_and_measures() {
        let g = glyphs("aa bb cc");
        let (line, rest) = break_next(&g, 50.0);
        assert_eq!((text(line), text(rest)), ("aa bb".into(), "cc".into()));
        let (line, rest) = break_next_wrap(&g, 50.0, false);
        assert_eq!((line.len(), rest.len()), (8, 0));
        let g = glyphs("\nab");
        let (line, rest) = break_next(&g, 50.0);
        assert_eq!((line.len(), text(rest)), (1, "ab".into()));
        let g = glyphs("a b  ");
        assert_eq!((visible_width(&g), count_spaces(&g)), (30.0, 1));
        assert_eq!(
            place(Align::Center, 5.0, 100.0, 40.0, 3, false).start_x,
            35.0
        );
        assert_eq!(
            place(Align::Justify, 0.0, 100.0, 40.0, 3, false).extra_per_space,
            20.0
        );
        assert_eq!(
            place(Align::Justify, 0.0, 100.0, 40.0, 3, true).extra_per_space,
            0.0
        );
        let l = make_line(glyphs("ab"));
        assert_eq!((l.width_pt, l.glyphs.len()), (20.0, 2));
    }
}
