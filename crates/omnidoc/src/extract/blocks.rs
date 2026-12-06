//! Reading order and blocks. Reading order comes from the
//! XY-cut algorithm (Nagy and Seth, 1984): a region is cut at its widest
//! whitespace valley, by turns between columns (left before right) and
//! stacked blocks, until no valley is wide enough. The lines of a region are
//! then grouped into blocks, and each block is a heading, a list item or a
//! paragraph.

use finl_unicode::categories::CharacterCategories;
use omnidoc_content::FontStyle;

use super::words::{line_left, line_right, median, Line, Word};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BlockKind {
    Paragraph,
    /// Text clearly larger than the body text.
    Heading,
    /// Text that starts with a bullet or a number.
    ListItem,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Block {
    pub kind: BlockKind,
    pub lines: Vec<Line>,
    /// 1 to 6, for a heading.
    pub level: u8,
    /// The Markdown marker with its space ("- ", "1. "), for a list item.
    pub marker: String,
}

/// A column gutter is at least this part of the region width,
const MIN_COL_GAP_FRAC: f64 = 0.05;
/// and at least this many points.
const MIN_COL_GAP_ABS: f64 = 18.0;
/// A gap between lines larger than this part of the line size starts a
/// block.
const PARA_GAP_FRAC: f64 = 1.6;

fn col_threshold(width: f64) -> f64 {
    MIN_COL_GAP_ABS.max(MIN_COL_GAP_FRAC * width)
}

/// The blocks of the lines, in reading order. `body_size`
/// is the size of the body text, for the headings.
pub(crate) fn order_blocks(lines: &[Line], width: f64, body_size: f64) -> Vec<Block> {
    if lines.is_empty() {
        return Vec::new();
    }
    // A line that joins the text of two columns on one baseline is cut at
    // the gutter, so that the column cut can see the gutter.
    let split: Vec<Line> = lines
        .iter()
        .flat_map(|l| split_at_gutters(l, width))
        .collect();
    let mut out = Vec::new();
    xy_cut(split, width, true, &mut |region| {
        out.extend(group_region(region, body_size));
    });
    out
}

/// One line for each run of words between gaps of
/// gutter width. A line with no such gap is not changed.
pub(crate) fn split_at_gutters(l: &Line, width: f64) -> Vec<Line> {
    if l.words.len() < 2 {
        return vec![l.clone()];
    }
    let threshold = col_threshold(width);
    let mut ws = l.words.clone();
    ws.sort_by(|a, b| a.x0.total_cmp(&b.x0));

    let mut groups: Vec<Vec<Word>> = Vec::new();
    let mut cur = vec![ws[0].clone()];
    let mut run_max = ws[0].x1;
    for w in ws.into_iter().skip(1) {
        if w.x0 - run_max >= threshold {
            groups.push(std::mem::take(&mut cur));
        }
        run_max = run_max.max(w.x1);
        cur.push(w);
    }
    groups.push(cur);
    if groups.len() < 2 {
        return vec![l.clone()];
    }
    groups
        .into_iter()
        .map(|words| Line {
            y: l.y,
            x0: line_left(&words),
            x1: line_right(&words),
            size: l.size,
            words,
        })
        .collect()
}

/// The XY-cut: the leaf regions in reading order. `vertical` selects the
/// axis to try first.
fn xy_cut(region: Vec<Line>, width: f64, vertical: bool, emit: &mut dyn FnMut(Vec<Line>)) {
    if region.len() <= 1 {
        emit(region);
        return;
    }
    let cut = if vertical {
        cut_vertical(&region, width)
            .map(|c| (c, false))
            .or_else(|| cut_horizontal(&region).map(|c| (c, true)))
    } else {
        cut_horizontal(&region)
            .map(|c| (c, true))
            .or_else(|| cut_vertical(&region, width).map(|c| (c, false)))
    };
    match cut {
        Some(((a, b), next)) => {
            xy_cut(a, width, next, emit);
            xy_cut(b, width, next, emit);
        }
        None => emit(region),
    }
}

/// The lines left and right of the widest vertical
/// valley, if it is as wide as a gutter.
fn cut_vertical(region: &[Line], width: f64) -> Option<(Vec<Line>, Vec<Line>)> {
    let mut ivs: Vec<(f64, f64)> = region
        .iter()
        .filter(|l| l.x1 > l.x0)
        .map(|l| (l.x0, l.x1))
        .collect();
    if ivs.len() < 2 {
        return None;
    }
    ivs.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (mut best_gap, mut best_at) = (0.0, 0.0);
    let mut run_max = ivs[0].1;
    for &(lo, hi) in &ivs[1..] {
        let gap = lo - run_max;
        if gap > best_gap {
            (best_gap, best_at) = (gap, run_max + gap / 2.0);
        }
        run_max = run_max.max(hi);
    }
    if best_gap < col_threshold(width) {
        return None;
    }
    let (left, right): (Vec<Line>, Vec<Line>) =
        region.iter().cloned().partition(|l| l.x1 <= best_at);
    if left.is_empty() || right.is_empty() {
        return None;
    }
    Some((left, right))
}

/// The lines above and below the largest gap between
/// baselines, if the gap is a paragraph gap and clearly larger than the
/// usual line spacing.
fn cut_horizontal(region: &[Line]) -> Option<(Vec<Line>, Vec<Line>)> {
    if region.len() < 2 {
        return None;
    }
    let mut ls = region.to_vec();
    ls.sort_by(|a, b| a.y.total_cmp(&b.y));
    let gaps: Vec<f64> = ls.windows(2).map(|w| w[1].y - w[0].y).collect();
    let med_gap = median(&gaps);
    let (mut best_gap, mut best_idx) = (0.0, None);
    for (i, &g) in gaps.iter().enumerate() {
        if g > best_gap {
            (best_gap, best_idx) = (g, Some(i));
        }
    }
    let i = best_idx?;
    let size = if ls[i].size <= 0.0 {
        med_gap
    } else {
        ls[i].size
    };
    if best_gap < PARA_GAP_FRAC * size || best_gap < 1.5 * med_gap + 0.01 {
        return None;
    }
    let bot = ls.split_off(i + 1);
    Some((ls, bot))
}

/// The blocks of a leaf region. A large gap, a line that
/// starts with a list marker, or a change between heading and body size
/// starts a block.
fn group_region(mut ls: Vec<Line>, body_size: f64) -> Vec<Block> {
    ls.sort_by(|a, b| a.y.total_cmp(&b.y));
    let mut blocks = Vec::new();
    let mut cur: Vec<Line> = Vec::new();
    for l in ls {
        if let Some(prev) = cur.last() {
            let gap = l.y - prev.y;
            let size = prev.size.max(l.size);
            if gap > PARA_GAP_FRAC * size
                || list_marker(&l).is_some()
                || is_heading_size(l.size, body_size) != is_heading_size(prev.size, body_size)
            {
                blocks.push(classify(std::mem::take(&mut cur), body_size));
            }
        }
        cur.push(l);
    }
    if !cur.is_empty() {
        blocks.push(classify(cur, body_size));
    }
    blocks
}

/// The kind of a block: a heading if its largest line is of heading size,
/// else a list item if its first line has a list marker, else a paragraph.
fn classify(lines: Vec<Line>, body_size: f64) -> Block {
    let max_size = lines.iter().map(|l| l.size).fold(0.0, f64::max);
    if is_heading_size(max_size, body_size) {
        return Block {
            kind: BlockKind::Heading,
            level: heading_level(max_size, body_size),
            lines,
            marker: String::new(),
        };
    }
    if let Some(marker) = list_marker(&lines[0]) {
        return Block {
            kind: BlockKind::ListItem,
            lines,
            level: 0,
            marker,
        };
    }
    Block {
        kind: BlockKind::Paragraph,
        lines,
        level: 0,
        marker: String::new(),
    }
}

/// 15% over the body size is a heading. No size is never a heading.
pub(crate) fn is_heading_size(size: f64, body_size: f64) -> bool {
    body_size > 0.0 && size > 0.0 && size >= body_size * 1.15
}

/// The level of a heading: the larger the text, the lower the level.
pub(crate) fn heading_level(size: f64, body_size: f64) -> u8 {
    if body_size <= 0.0 {
        return 2;
    }
    match size / body_size {
        r if r >= 2.0 => 1,
        r if r >= 1.6 => 2,
        r if r >= 1.4 => 3,
        r if r >= 1.25 => 4,
        r if r >= 1.15 => 5,
        _ => 6,
    }
}

/// The Markdown marker of a line that starts with a bullet
/// or an ordered marker.
pub(crate) fn list_marker(l: &Line) -> Option<String> {
    let first = &l.words.first()?.text;
    if first.chars().next().is_some_and(is_bullet) {
        return Some("- ".into());
    }
    let (body, sep) = split_ordered(first)?;
    Some(format!("{body}{sep} "))
}

fn is_bullet(r: char) -> bool {
    matches!(r, '•' | '‣' | '·' | '◦' | '▪' | '●' | '–' | '—' | '*' | '-')
}

/// The number or letter and the separator of a marker
/// such as "1.", "12)", "a." or "iv)". A run of letters that is not one
/// letter or a Roman numeral ("etc.", "Fig.") is not a marker.
fn split_ordered(tok: &str) -> Option<(&str, char)> {
    let body = tok.strip_suffix('.').or_else(|| tok.strip_suffix(')'))?;
    if body.is_empty() {
        return None;
    }
    let sep = if tok.ends_with('.') { '.' } else { ')' };
    // A decimal digit of any script (Unicode category Nd).
    if body.chars().all(|r| r.is_number_decimal()) || is_alpha_marker(body) {
        return Some((body, sep));
    }
    None
}

fn is_alpha_marker(body: &str) -> bool {
    let mut cs = body.chars();
    if let (Some(c), None) = (cs.next(), cs.next()) {
        if c.is_ascii_alphabetic() {
            return true;
        }
    }
    body.chars().all(|r| "ivxlcdmIVXLCDM".contains(r))
}

impl Block {
    /// The lines joined by spaces. The marker of a list item
    /// is not in the text.
    pub(crate) fn text(&self) -> String {
        let mut parts = Vec::new();
        for (i, l) in self.lines.iter().enumerate() {
            let mut t = l.text();
            if i == 0 && self.kind == BlockKind::ListItem {
                t = strip_leading_marker(&t);
            }
            if !t.is_empty() {
                parts.push(t);
            }
        }
        parts.join(" ")
    }

    /// [`Block::text`] in runs of one font style. The space between two
    /// words is bold or italic when both words are, so that a run of bold
    /// words is one run.
    pub(crate) fn runs(&self) -> Vec<(String, FontStyle)> {
        let mut words: Vec<(&str, FontStyle)> = self
            .lines
            .iter()
            .flat_map(|l| &l.words)
            .map(|w| (w.text.as_str(), w.style))
            .collect();
        if self.kind == BlockKind::ListItem {
            // The marker is a prefix of the text of the first line (the
            // words joined by one space): drop as many bytes of the words.
            let first = self.lines[0].text();
            let mut cut = first.len() - strip_leading_marker(&first).len();
            while cut > 0 && !words.is_empty() {
                let n = words[0].0.len();
                if n <= cut {
                    words.remove(0);
                    // The word and the space after it.
                    cut = cut.saturating_sub(n + 1);
                } else {
                    words[0].0 = &words[0].0[cut..];
                    cut = 0;
                }
            }
        }
        let mut runs: Vec<(String, FontStyle)> = Vec::new();
        let mut push = |s: &str, style: FontStyle| match runs.last_mut() {
            Some((text, last)) if *last == style => text.push_str(s),
            _ => runs.push((s.to_string(), style)),
        };
        let mut prev: Option<FontStyle> = None;
        for (text, style) in words {
            if let Some(p) = prev {
                let space = FontStyle {
                    bold: p.bold && style.bold,
                    italic: p.italic && style.italic,
                };
                push(" ", space);
            }
            push(text, style);
            prev = Some(style);
        }
        runs
    }
}

/// The text without its leading list marker: a lone bullet or an ordered
/// marker as the first word, or a bullet joined to the first word.
fn strip_leading_marker(s: &str) -> String {
    let (first, rest) = match s.split_once(' ') {
        Some((f, r)) => (f, Some(r)),
        None => (s, None),
    };
    let mut fc = first.chars();
    let lone_bullet = matches!((fc.next(), fc.next()), (Some(c), None) if is_bullet(c));
    if lone_bullet || split_ordered(first).is_some() {
        return rest.map(|r| r.trim().to_string()).unwrap_or_default();
    }
    // A bullet joined to the word ("•item").
    if let Some(c) = s.chars().next().filter(|&c| is_bullet(c)) {
        return s[c.len_utf8()..].trim().to_string();
    }
    s.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) fn line(text: &str, x0: f64, x1: f64, y: f64, size: f64) -> Line {
        Line {
            y,
            x0,
            x1,
            size,
            words: vec![Word {
                text: text.into(),
                x0,
                x1,
                y,
                size,
                ..Word::default()
            }],
        }
    }

    fn texts(bs: &[Block]) -> Vec<String> {
        bs.iter().map(Block::text).collect()
    }

    #[test]
    fn two_columns_read_left_then_right() {
        let mut ls = Vec::new();
        for i in 0..3 {
            let y = 100.0 + 12.0 * f64::from(i);
            ls.push(line(&format!("L{i}"), 50.0, 250.0, y, 10.0));
            ls.push(line(&format!("R{i}"), 320.0, 520.0, y, 10.0));
        }
        let bs = order_blocks(&ls, 612.0, 10.0);
        assert_eq!(texts(&bs), ["L0 L1 L2", "R0 R1 R2"]);
    }

    #[test]
    fn fused_columns_are_cut() {
        let mut l = line("left", 50.0, 250.0, 100.0, 10.0);
        l.words.push(Word {
            text: "right".into(),
            x0: 320.0,
            x1: 520.0,
            y: 100.0,
            size: 10.0,
            ..Word::default()
        });
        l.x1 = 520.0;
        let parts = split_at_gutters(&l, 612.0);
        assert_eq!(parts.len(), 2);
        assert_eq!((parts[1].x0, parts[1].x1), (320.0, 520.0));
        // Prose gaps are kept.
        let mut p = line("a", 50.0, 60.0, 100.0, 10.0);
        p.words.push(Word {
            text: "b".into(),
            x0: 63.0,
            x1: 70.0,
            y: 100.0,
            size: 10.0,
            ..Word::default()
        });
        assert_eq!(split_at_gutters(&p, 612.0).len(), 1);
    }

    #[test]
    fn headings_lists_and_paragraph_gaps() {
        let ls = vec![
            line("Title", 50.0, 200.0, 80.0, 20.0),
            line("body one", 50.0, 300.0, 110.0, 10.0),
            line("body two", 50.0, 300.0, 122.0, 10.0),
            line("1.", 50.0, 60.0, 134.0, 10.0),
            line("after gap", 50.0, 300.0, 170.0, 10.0),
        ];
        let bs = order_blocks(&ls, 612.0, 10.0);
        let kinds: Vec<_> = bs
            .iter()
            .map(|b| (b.kind, b.level, b.marker.as_str()))
            .collect();
        assert_eq!(
            kinds,
            [
                (BlockKind::Heading, 1, ""),
                (BlockKind::Paragraph, 0, ""),
                (BlockKind::ListItem, 0, "1. "),
                (BlockKind::Paragraph, 0, ""),
            ]
        );
        assert_eq!(heading_level(15.0, 10.0), 3);
        assert_eq!(heading_level(11.6, 10.0), 5);
        assert_eq!(heading_level(10.0, 0.0), 2);
        assert!(!is_heading_size(20.0, 0.0));
    }

    #[test]
    fn markers() {
        let m = |s: &str| list_marker(&line(s, 0.0, 1.0, 0.0, 10.0));
        assert_eq!(m("•"), Some("- ".into()));
        assert_eq!(m("12)"), Some("12) ".into()));
        assert_eq!(m("b."), Some("b. ".into()));
        assert_eq!(m("xl."), Some("xl. ".into()));
        assert_eq!(m("MCD)"), Some("MCD) ".into()));
        assert_eq!(m("iv."), Some("iv. ".into()));
        assert_eq!(m("٣."), Some("٣. ".into()));
        assert_eq!(m("etc."), None);
        assert_eq!(m("Fig."), None);
        assert_eq!(m("."), None);
        assert_eq!(m("word"), None);
        assert_eq!(strip_leading_marker("1. one two"), "one two");
        assert_eq!(strip_leading_marker("• x"), "x");
        assert_eq!(strip_leading_marker("•item"), "item");
        assert_eq!(strip_leading_marker("-"), "");
        assert_eq!(strip_leading_marker("plain"), "plain");
    }

    #[test]
    fn runs_of_one_style() {
        const B: FontStyle = FontStyle {
            bold: true,
            italic: false,
        };
        const I: FontStyle = FontStyle {
            bold: false,
            italic: true,
        };
        const N: FontStyle = FontStyle {
            bold: false,
            italic: false,
        };
        let styled = |words: &[(&str, FontStyle)]| {
            let mut l = line("", 0.0, 1.0, 0.0, 10.0);
            l.words = words
                .iter()
                .map(|&(t, style)| Word {
                    text: t.into(),
                    style,
                    ..Word::default()
                })
                .collect();
            l
        };
        let block = |kind, lines| Block {
            kind,
            lines,
            level: 0,
            marker: String::new(),
        };
        let b = block(
            BlockKind::Paragraph,
            vec![
                styled(&[("one", N), ("two", B)]),
                styled(&[("three", B), ("four", I)]),
            ],
        );
        assert_eq!(
            b.runs(),
            [
                ("one ".to_string(), N),
                ("two three".to_string(), B),
                (" ".to_string(), N),
                ("four".to_string(), I),
            ]
        );
        // The marker of a list item is not in the runs: a marker word, or
        // a bullet joined to the word.
        for (words, want) in [
            (vec![("1.", N), ("x", B)], "x"),
            (vec![("•x", B), ("y", B)], "x y"),
            (vec![("-", N)], ""),
        ] {
            let b = block(BlockKind::ListItem, vec![styled(&words), styled(&[])]);
            let text: String = b.runs().iter().map(|(t, _)| t.as_str()).collect();
            assert_eq!(text, want);
            assert_eq!(text, b.text());
        }
    }
}
