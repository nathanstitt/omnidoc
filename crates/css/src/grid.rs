//! Grid values: track lists, template areas and line placement.

use std::collections::BTreeMap;

use crate::token::{Token, TokenKind, Tokenizer};
use crate::util::split_slash_parts;
use crate::value::{parse_length, Length, LengthUnit};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum TrackKind {
    #[default]
    Length,
    /// An `fr` value.
    Flex,
    Auto,
    MinContent,
    MaxContent,
}

/// One sizing function of a track.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct SizingFn {
    pub kind: TrackKind,
    /// For [`TrackKind::Length`].
    pub len: Length,
    /// For [`TrackKind::Flex`].
    pub fr: f64,
}

impl SizingFn {
    const AUTO: SizingFn = SizingFn {
        kind: TrackKind::Auto,
        len: Length::ZERO,
        fr: 0.0,
    };

    fn length(len: Length) -> SizingFn {
        SizingFn {
            kind: TrackKind::Length,
            len,
            fr: 0.0,
        }
    }
}

/// The size of one track: a minimum and a maximum.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct TrackSize {
    pub min: SizingFn,
    pub max: SizingFn,
}

/// The limit of tracks from one `repeat()` and of a line number.
const MAX_GRID_TRACKS: i64 = 100_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
enum RepeatKind {
    #[default]
    Fixed,
    AutoFill,
    AutoFit,
}

#[derive(Debug, Clone, PartialEq, Default)]
struct RepeatRun {
    kind: RepeatKind,
    /// For [`RepeatKind::Fixed`].
    count: i64,
    inner: Vec<TrackSize>,
}

#[derive(Debug, Clone, PartialEq, Default)]
struct TrackEntry {
    is_repeat: bool,
    single: TrackSize,
    rep: RepeatRun,
}

/// A track list as written: tracks and `repeat()` runs. An automatic repeat
/// is expanded when the size of the container is known.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TrackList {
    entries: Vec<TrackEntry>,
}

impl TrackList {
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// A list of tracks.
    pub fn of(tracks: impl IntoIterator<Item = TrackSize>) -> TrackList {
        TrackList {
            entries: tracks
                .into_iter()
                .map(|single| TrackEntry {
                    single,
                    ..Default::default()
                })
                .collect(),
        }
    }

    /// Fixed tracks in pixels.
    pub fn of_px(px: &[f64]) -> TrackList {
        TrackList::of(px.iter().map(|&p| {
            let f = SizingFn::length(Length::new(p, LengthUnit::Px));
            TrackSize { min: f, max: f }
        }))
    }

    /// Flexible tracks (`fr`).
    pub fn of_fr(fr: &[f64]) -> TrackList {
        TrackList::of(fr.iter().map(|&fr| TrackSize {
            min: SizingFn::AUTO,
            max: SizingFn {
                kind: TrackKind::Flex,
                fr,
                ..Default::default()
            },
        }))
    }

    /// Tracks in percent.
    pub fn of_percent(pct: &[f64]) -> TrackList {
        TrackList::of(pct.iter().map(|&p| {
            let f = SizingFn::length(Length::percent(p));
            TrackSize { min: f, max: f }
        }))
    }

    /// `n` automatic tracks.
    pub fn of_auto(n: usize) -> TrackList {
        TrackList::of(std::iter::repeat_n(
            TrackSize {
                min: SizingFn::AUTO,
                max: SizingFn::AUTO,
            },
            n,
        ))
    }

    /// `repeat(auto-fill, <track_px>px)`.
    pub fn auto_fill(track_px: f64) -> TrackList {
        let f = SizingFn::length(Length::new(track_px, LengthUnit::Px));
        TrackList {
            entries: vec![TrackEntry {
                is_repeat: true,
                rep: RepeatRun {
                    kind: RepeatKind::AutoFill,
                    count: 0,
                    inner: vec![TrackSize { min: f, max: f }],
                },
                ..Default::default()
            }],
        }
    }

    /// The tracks, with each repeat expanded, for a container of the given
    /// size and no gap.
    pub fn expand(&self, container_size: f64) -> Vec<TrackSize> {
        self.expand_gap(container_size, 0.0)
    }

    /// The tracks, with each repeat expanded. An automatic repeat gives as
    /// many repetitions as fit in the container with the gap between
    /// tracks, and one at least.
    pub fn expand_gap(&self, container_size: f64, gap: f64) -> Vec<TrackSize> {
        let mut out = Vec::new();
        for e in &self.entries {
            if !e.is_repeat {
                out.push(e.single);
                continue;
            }
            let n = match e.rep.kind {
                RepeatKind::Fixed => e.rep.count,
                _ => auto_repeat_count(&e.rep.inner, container_size, gap),
            };
            for _ in 0..n {
                out.extend_from_slice(&e.rep.inner);
            }
        }
        out
    }
}

fn auto_repeat_count(inner: &[TrackSize], container_size: f64, gap: f64) -> i64 {
    if container_size <= 0.0 {
        return 1;
    }
    // Only a track with a fixed minimum in px or pt has a size here.
    let sum: f64 = inner
        .iter()
        .map(|t| match (t.min.kind, t.min.len.unit) {
            (TrackKind::Length, LengthUnit::Px | LengthUnit::Pt) => t.min.len.value,
            _ => 0.0,
        })
        .sum();
    if sum <= 0.0 {
        return 1;
    }
    // n repetitions use n × sum + (n × len − 1) × gap, so the largest n
    // that fits is ⌊(size + gap) / (sum + len × gap)⌋. The limit is that of
    // one `repeat()`.
    let len = inner.len() as f64;
    let limit = (MAX_GRID_TRACKS / inner.len() as i64).max(1);
    let fits = |n: i64| n as f64 * sum + (n as f64 * len - 1.0) * gap <= container_size + 0.001;
    let estimate = ((container_size + 0.001 + gap) / (sum + len * gap)).floor();
    let mut n = if estimate >= limit as f64 {
        limit
    } else {
        estimate.max(0.0) as i64
    };
    // The division can be one off by rounding.
    if n < limit && fits(n + 1) {
        n += 1;
    }
    if n > 0 && !fits(n) {
        n -= 1;
    }
    n.max(1)
}

/// Parses a track list. `None` for `none`, `subgrid` (not supported) and
/// text that is not a track list.
pub(crate) fn parse_track_list(s: &str) -> Option<TrackList> {
    let s = s.trim();
    if matches!(s, "" | "none" | "subgrid") {
        return None;
    }
    let mut tz = Tokenizer::new(s);
    let mut entries = Vec::new();
    loop {
        let t = tz.next_non_whitespace();
        if t.kind == TokenKind::Eof {
            break;
        }
        entries.push(if is_ident(&t, "repeat") {
            TrackEntry {
                is_repeat: true,
                rep: parse_repeat(&mut tz)?,
                ..Default::default()
            }
        } else {
            TrackEntry {
                single: parse_track_size(&mut tz, &t)?,
                ..Default::default()
            }
        });
    }
    (!entries.is_empty()).then_some(TrackList { entries })
}

fn is_ident(t: &Token, name: &str) -> bool {
    t.kind == TokenKind::Ident && t.text.eq_ignore_ascii_case(name)
}

fn parse_track_size(tz: &mut Tokenizer, first: &Token) -> Option<TrackSize> {
    if is_ident(first, "minmax") {
        return parse_minmax(tz);
    }
    let f = parse_sizing_fn(first)?;
    // `1fr` is `minmax(auto, 1fr)`.
    Some(TrackSize {
        min: if f.kind == TrackKind::Flex {
            SizingFn::AUTO
        } else {
            f
        },
        max: f,
    })
}

fn parse_sizing_fn(t: &Token) -> Option<SizingFn> {
    match t.kind {
        TokenKind::Dimension if t.unit.eq_ignore_ascii_case("fr") => {
            (t.num >= 0.0).then_some(SizingFn {
                kind: TrackKind::Flex,
                fr: t.num,
                ..Default::default()
            })
        }
        TokenKind::Dimension => parse_length(t).map(SizingFn::length),
        TokenKind::Percent => Some(SizingFn::length(Length::percent(t.num))),
        TokenKind::Number if t.num == 0.0 => Some(SizingFn::length(Length::ZERO)),
        TokenKind::Ident => match t.text.to_ascii_lowercase().as_str() {
            "auto" => Some(SizingFn::AUTO),
            "min-content" => Some(SizingFn {
                kind: TrackKind::MinContent,
                ..Default::default()
            }),
            "max-content" => Some(SizingFn {
                kind: TrackKind::MaxContent,
                ..Default::default()
            }),
            _ => None,
        },
        _ => None,
    }
}

/// `(min, max)` after `minmax`.
fn parse_minmax(tz: &mut Tokenizer) -> Option<TrackSize> {
    let expect = |tz: &mut Tokenizer, kind| (tz.next_non_whitespace().kind == kind).then_some(());
    expect(tz, TokenKind::LParen)?;
    let min = parse_sizing_fn(&tz.next_non_whitespace())?;
    expect(tz, TokenKind::Comma)?;
    let max = parse_sizing_fn(&tz.next_non_whitespace())?;
    expect(tz, TokenKind::RParen)?;
    // A flexible minimum is `auto`.
    Some(TrackSize {
        min: if min.kind == TrackKind::Flex {
            SizingFn::AUTO
        } else {
            min
        },
        max,
    })
}

/// `(count | auto-fill | auto-fit, tracks)` after `repeat`.
fn parse_repeat(tz: &mut Tokenizer) -> Option<RepeatRun> {
    if tz.next_non_whitespace().kind != TokenKind::LParen {
        return None;
    }
    let count_tok = tz.next_non_whitespace();
    let (kind, mut count) = if count_tok.kind == TokenKind::Number && count_tok.num >= 1.0 {
        (RepeatKind::Fixed, count_tok.num as i64)
    } else if is_ident(&count_tok, "auto-fill") {
        (RepeatKind::AutoFill, 0)
    } else if is_ident(&count_tok, "auto-fit") {
        (RepeatKind::AutoFit, 0)
    } else {
        return None;
    };
    if tz.next_non_whitespace().kind != TokenKind::Comma {
        return None;
    }
    let mut inner = Vec::new();
    loop {
        let t = tz.next_non_whitespace();
        match t.kind {
            TokenKind::RParen => break,
            TokenKind::Eof => return None,
            _ if is_ident(&t, "repeat") => return None, // no nested repeat
            _ => inner.push(parse_track_size(tz, &t)?),
        }
    }
    if inner.is_empty() {
        return None;
    }
    if kind == RepeatKind::Fixed {
        count = count.min(MAX_GRID_TRACKS / inner.len() as i64).max(1);
    }
    Some(RepeatRun { kind, count, inner })
}

/// The named areas of `grid-template-areas`, as line numbers from 1
/// (ends are the last row and column of the area).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct GridAreas {
    pub named: BTreeMap<String, GridRect>,
    pub rows: i64,
    pub cols: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct GridRect {
    pub row_start: i64,
    pub row_end: i64,
    pub col_start: i64,
    pub col_end: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum LineKind {
    #[default]
    Auto,
    /// A line number.
    Num,
    /// `span n`.
    Span,
    /// An area name or a line name.
    Name,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct GridLine {
    pub kind: LineKind,
    /// The line number or the span count.
    pub n: i64,
    pub name: String,
}

/// Where a grid item is placed.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct GridPlacement {
    pub col_start: GridLine,
    pub col_end: GridLine,
    pub row_start: GridLine,
    pub row_end: GridLine,
}

/// `grid-template-areas`: one string for each row. Each row must have the
/// same count of cells, and each named area must be one rectangle. A cell
/// of dots is empty.
pub(crate) fn parse_template_areas(s: &str) -> Option<GridAreas> {
    let s = s.trim();
    if s.is_empty() || s == "none" {
        return None;
    }
    let mut tz = Tokenizer::new(s);
    let mut rows: Vec<Vec<String>> = Vec::new();
    loop {
        let tok = tz.next_non_whitespace();
        match tok.kind {
            TokenKind::Eof => break,
            TokenKind::String => {
                rows.push(tok.value.split_whitespace().map(String::from).collect())
            }
            _ => return None,
        }
    }
    let cols = rows.first()?.len();
    if cols == 0 || rows.iter().any(|r| r.len() != cols) {
        return None;
    }
    // The bounding box of each name, and its count of cells.
    let mut info: BTreeMap<&str, (GridRect, i64)> = BTreeMap::new();
    for (r, row) in rows.iter().enumerate() {
        for (c, name) in row.iter().map(String::as_str).enumerate() {
            if name.bytes().all(|b| b == b'.') {
                continue;
            }
            let (r, c) = (r as i64 + 1, c as i64 + 1);
            let (rect, count) = info.entry(name).or_insert((
                GridRect {
                    row_start: r,
                    row_end: r,
                    col_start: c,
                    col_end: c,
                },
                0,
            ));
            rect.row_start = rect.row_start.min(r);
            rect.row_end = rect.row_end.max(r);
            rect.col_start = rect.col_start.min(c);
            rect.col_end = rect.col_end.max(c);
            *count += 1;
        }
    }
    // An area is a rectangle if its cells fill its bounding box.
    let rectangular = |(rect, count): &(GridRect, i64)| {
        (rect.row_end - rect.row_start + 1) * (rect.col_end - rect.col_start + 1) == *count
    };
    if !info.values().all(rectangular) {
        return None;
    }
    let named = info
        .into_iter()
        .map(|(name, (rect, _))| (name.to_string(), rect))
        .collect();
    Some(GridAreas {
        named,
        rows: rows.len() as i64,
        cols: cols as i64,
    })
}

fn clamp_grid_line(n: i64) -> i64 {
    n.clamp(-MAX_GRID_TRACKS, MAX_GRID_TRACKS)
}

/// One grid line (CSS Grid 2 §8.3): `auto`, a name, an integer that is not
/// 0, or `span` and an integer above 0. `None` for any other value, also
/// for tokens after these. `span` and a name spans 1: the explicit lines
/// have no names here. The forms with a name and an integer (`2 a`,
/// `span 2 a`) are not accepted.
fn parse_grid_line(s: &str) -> Option<GridLine> {
    let mut tz = Tokenizer::new(s);
    let tok = tz.next_non_whitespace();
    let line = |kind, n| GridLine {
        kind,
        n,
        name: String::new(),
    };
    let integer = |t: &Token| {
        (t.kind == TokenKind::Number && !t.text.contains(['.', 'e', 'E'])).then_some(t.num as i64)
    };
    let parsed = match tok.kind {
        TokenKind::Ident if tok.text.eq_ignore_ascii_case("auto") => line(LineKind::Auto, 0),
        TokenKind::Ident if tok.text.eq_ignore_ascii_case("span") => {
            let next = tz.next_non_whitespace();
            let n = match next.kind {
                TokenKind::Ident if !is_reserved_line_name(next.text) => 1,
                _ => integer(&next).filter(|n| *n > 0)?,
            };
            line(LineKind::Span, clamp_grid_line(n))
        }
        TokenKind::Ident if is_reserved_line_name(tok.text) => return None,
        TokenKind::Ident => GridLine {
            kind: LineKind::Name,
            n: 0,
            name: tok.text.to_string(),
        },
        TokenKind::Number => {
            let n = integer(&tok).filter(|n| *n != 0)?;
            line(LineKind::Num, clamp_grid_line(n))
        }
        _ => return None,
    };
    (tz.next_non_whitespace().kind == TokenKind::Eof).then_some(parsed)
}

/// The words that cannot be a line name: `span` and `auto` (CSS Grid 2
/// §8.3), and the CSS-wide keywords (CSS Values 4 §3.2).
fn is_reserved_line_name(s: &str) -> bool {
    [
        "span", "auto", "inherit", "initial", "unset", "revert", "default",
    ]
    .iter()
    .any(|k| s.eq_ignore_ascii_case(k))
}

/// `grid-column` and `grid-row`: `start` or `start / end`. A name with no
/// end is the two ends.
pub(crate) fn parse_grid_column_row(s: &str) -> Option<(GridLine, GridLine)> {
    let s = s.trim();
    let Some(parts) = split_slash_parts(s) else {
        let line = parse_grid_line(s)?;
        let end = if line.kind == LineKind::Name {
            line.clone()
        } else {
            GridLine::default()
        };
        return Some((line, end));
    };
    let [start, end] = parts.as_slice() else {
        return None;
    };
    Some((parse_grid_line(start)?, parse_grid_line(end)?))
}

/// `grid-area`: one to four lines (row start, column start, row end,
/// column end). CSS Grid 2 §8.4: a line that is not given is a copy of the
/// line it follows (the column start of the row start, each end of its
/// start) if that line is a name, else `auto`; so `grid-area: main` sets
/// the four lines to `main`, which the layout resolves with the area.
pub(crate) fn parse_grid_area(s: &str) -> Option<GridPlacement> {
    let s = s.trim();
    let parts = split_slash_parts(s).unwrap_or_else(|| vec![s]);
    if parts.len() > 4 {
        return None;
    }
    let lines: Vec<GridLine> = parts
        .iter()
        .map(|p| parse_grid_line(p))
        .collect::<Option<_>>()?;
    let mut lines = lines.into_iter();
    let or_name = |line: Option<GridLine>, copied: &GridLine| match line {
        Some(line) => line,
        None if copied.kind == LineKind::Name => copied.clone(),
        None => GridLine::default(),
    };
    let row_start = lines.next()?;
    let col_start = or_name(lines.next(), &row_start);
    let row_end = or_name(lines.next(), &row_start);
    let col_end = or_name(lines.next(), &col_start);
    Some(GridPlacement {
        col_start,
        col_end,
        row_start,
        row_end,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn track_lists() {
        let tl =
            parse_track_list("100px 1fr minmax(2fr, AUTO) repeat(2, 10% min-content) 0").unwrap();
        let tracks = tl.expand(0.0);
        assert_eq!(tracks.len(), 8);
        assert_eq!(tracks[0].min.len, Length::new(100.0, LengthUnit::Px));
        assert_eq!(
            (tracks[1].min.kind, tracks[1].max.kind, tracks[1].max.fr),
            (TrackKind::Auto, TrackKind::Flex, 1.0)
        );
        assert_eq!(
            (tracks[2].min.kind, tracks[2].max.kind),
            (TrackKind::Auto, TrackKind::Auto)
        );
        assert_eq!(
            (tracks[3].min.len, tracks[4].min.kind),
            (Length::percent(10.0), TrackKind::MinContent)
        );
        for bad in [
            "",
            "none",
            "subgrid",
            "5",
            "-1fr",
            "repeat(0, 1px)",
            "repeat(2, )",
            "repeat(2, repeat(2, 1px))",
            "minmax(1px)",
            "1px, 2px",
            "repeat(2 1px)",
        ] {
            assert!(parse_track_list(bad).is_none(), "{bad}");
        }
        // The repeat count has a limit.
        assert_eq!(
            parse_track_list("repeat(200000000, 1px 2px)")
                .unwrap()
                .expand(0.0)
                .len(),
            100_000
        );
    }

    #[test]
    fn auto_repeat() {
        let tl = parse_track_list("repeat(auto-fill, 100px)").unwrap();
        assert_eq!(tl.expand(0.0).len(), 1);
        assert_eq!(tl.expand(350.0).len(), 3);
        assert_eq!(tl.expand_gap(350.0, 30.0).len(), 2);
        assert_eq!(tl.expand(50.0).len(), 1);
        assert_eq!(
            parse_track_list("repeat(auto-fit, 1fr)")
                .unwrap()
                .expand(500.0)
                .len(),
            1
        );
        assert_eq!(TrackList::auto_fill(100.0), tl);
        assert_eq!(TrackList::of_px(&[1.0, 2.0]).expand(0.0).len(), 2);
        assert!(TrackList::default().is_empty() && !TrackList::of_auto(1).is_empty());
    }

    // The count of an automatic repeat is computed, not counted one by one,
    // and has the limit of one `repeat()`.
    #[test]
    fn auto_repeat_count_is_arithmetic() {
        let tl = parse_track_list("repeat(auto-fill, 0.000000001px)").unwrap();
        assert_eq!(tl.expand(1e6).len(), MAX_GRID_TRACKS as usize);
        let tl = parse_track_list("repeat(auto-fill, 1px 0.000000001px)").unwrap();
        assert_eq!(tl.expand(1e12).len(), MAX_GRID_TRACKS as usize);
        // The edges: the tracks and gaps fill the container exactly, or one
        // track is just too many.
        let tl = parse_track_list("repeat(auto-fill, 10px 20px)").unwrap();
        assert_eq!(tl.expand_gap(100.0, 5.0).len(), 4); // 3 × 30 + 5 × 5 > 100
        assert_eq!(tl.expand_gap(85.0, 5.0).len(), 4); // 2 × 30 + 3 × 5 = 75
        assert_eq!(tl.expand_gap(115.0, 5.0).len(), 6); // 3 × 30 + 5 × 5 = 115
        assert_eq!(tl.expand_gap(114.9, 5.0).len(), 4);
        for c in [1.0, 29.0, 30.0, 64.999, 65.0, 1000.0, 1e9] {
            let n = auto_repeat_count(&tl.entries[0].rep.inner, c, 5.0);
            let used = |n: i64| n as f64 * 30.0 + (2 * n - 1) as f64 * 5.0;
            assert!(n == 1 || used(n) <= c + 0.001, "{c}");
            assert!(n == MAX_GRID_TRACKS / 2 || used(n + 1) > c + 0.001, "{c}");
        }
    }

    #[test]
    fn template_areas() {
        let ga = parse_template_areas("\"head head\" 'nav main' \"nav ...\"").unwrap();
        assert_eq!((ga.rows, ga.cols, ga.named.len()), (3, 2, 3));
        assert_eq!(
            ga.named["head"],
            GridRect {
                row_start: 1,
                row_end: 1,
                col_start: 1,
                col_end: 2
            }
        );
        assert_eq!(
            ga.named["nav"],
            GridRect {
                row_start: 2,
                row_end: 3,
                col_start: 1,
                col_end: 1
            }
        );
        for bad in [
            "",
            "none",
            "'a b' 'c'",
            "'a b' 'b a'",
            "'a . a'",
            "a b",
            "''",
        ] {
            assert!(parse_template_areas(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn placement() {
        let line = |kind, n| GridLine {
            kind,
            n,
            name: String::new(),
        };
        assert_eq!(
            parse_grid_column_row("2 / span 3"),
            Some((line(LineKind::Num, 2), line(LineKind::Span, 3)))
        );
        assert_eq!(
            parse_grid_column_row("-1"),
            Some((line(LineKind::Num, -1), line(LineKind::Auto, 0)))
        );
        assert_eq!(parse_grid_column_row("1 / 500000000").unwrap().1.n, 100_000);
        assert_eq!(
            parse_grid_column_row("span x").unwrap().0,
            line(LineKind::Span, 1)
        );
        let (start, end) = parse_grid_column_row("main").unwrap();
        assert_eq!((start.kind, &end), (LineKind::Name, &start));
        assert_eq!(parse_grid_column_row("0"), None);
        assert_eq!(parse_grid_column_row("1 / 2 / 3"), None);
        assert_eq!(parse_grid_column_row("1 /"), None);
        // Rule `css-single-token`: tokens after a line, a span that is not
        // a positive integer, and a number that is not an integer are not
        // valid.
        for bad in [
            "1 2",
            "2 x",
            "auto auto",
            "span",
            "span 0",
            "span -1",
            "span 2 3",
            "1.5",
            "span 1.5",
            "1e1",
            "x y",
            "1px",
            "span auto",
            "1 / 2 x",
        ] {
            assert_eq!(parse_grid_column_row(bad), None, "{bad}");
        }
        assert_eq!(
            parse_grid_column_row(" 3 / span 2 ").unwrap(),
            (line(LineKind::Num, 3), line(LineKind::Span, 2))
        );

        // CSS Grid 2 §8.4: a name sets the lines that are not given.
        let main = GridLine {
            kind: LineKind::Name,
            n: 0,
            name: "main".into(),
        };
        let p = parse_grid_area("main").unwrap();
        assert_eq!(
            [&p.row_start, &p.col_start, &p.row_end, &p.col_end],
            [&main; 4]
        );
        let p = parse_grid_area("main / 2").unwrap();
        assert_eq!((&p.row_end, p.col_end.kind), (&main, LineKind::Auto));
        let p = parse_grid_area("1 / a / 3").unwrap();
        assert_eq!(
            (
                p.row_start.n,
                p.col_start.kind,
                p.row_end.n,
                p.col_end.name.as_str()
            ),
            (1, LineKind::Name, 3, "a")
        );
        assert_eq!(
            parse_grid_area("auto").unwrap().row_start.kind,
            LineKind::Auto
        );
        assert_eq!(parse_grid_area("2").unwrap().row_start.n, 2);
        assert!(parse_grid_area("1/2/3/4/5").is_none() && parse_grid_area("1 / 0").is_none());
    }
}
