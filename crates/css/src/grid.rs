//! Grid values: track lists, template areas and line placement. Port of Go
//! `grid_value.go`.

use std::collections::BTreeMap;

use crate::port::{go_enum, go_struct, Perturb};
use crate::token::{Token, TokenKind, Tokenizer};
use crate::util::split_slash_parts;
use crate::value::{parse_length, Length, LengthUnit};

go_enum! {
    pub enum TrackKind {
        Length,
        /// An `fr` value.
        Flex,
        Auto,
        MinContent,
        MaxContent,
    }
}

go_struct! {
    /// One sizing function of a track.
    #[derive(Debug, Clone, Copy, PartialEq, Default)]
    pub struct SizingFn {
        pub kind: TrackKind = "Kind",
        /// For [`TrackKind::Length`].
        pub len: Length = "Len",
        /// For [`TrackKind::Flex`].
        pub fr: f64 = "Fr",
    }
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

go_struct! {
    /// The size of one track: a minimum and a maximum.
    #[derive(Debug, Clone, Copy, PartialEq, Default)]
    pub struct TrackSize {
        pub min: SizingFn = "Min",
        pub max: SizingFn = "Max",
    }
}

/// The limit of tracks from one `repeat()` and of a line number.
const MAX_GRID_TRACKS: i64 = 100_000;

go_enum! {
    enum RepeatKind {
        Fixed,
        AutoFill,
        AutoFit,
    }
}

go_struct! {
    #[derive(Debug, Clone, PartialEq, Default)]
    struct RepeatRun {
        kind: RepeatKind = "kind",
        /// For [`RepeatKind::Fixed`].
        count: i64 = "count",
        inner: Vec<TrackSize> = "inner",
    }
}

go_struct! {
    #[derive(Debug, Clone, PartialEq, Default)]
    struct TrackEntry {
        is_repeat: bool = "isRepeat",
        single: TrackSize = "single",
        rep: RepeatRun = "rep",
    }
}

/// A track list as written: tracks and `repeat()` runs. An automatic repeat
/// is expanded when the size of the container is known.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TrackList {
    entries: Vec<TrackEntry>,
}

/// Go does not change the list (its field is private).
impl Perturb for TrackList {
    fn perturb(&mut self, _: bool) {}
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

go_struct! {
    /// The named areas of `grid-template-areas`, as line numbers from 1
    /// (ends are the last row and column of the area).
    #[derive(Debug, Clone, PartialEq, Eq, Default)]
    pub struct GridAreas {
        pub named: BTreeMap<String, GridRect> = "Named",
        pub rows: i64 = "Rows",
        pub cols: i64 = "Cols",
    }
}

go_struct! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
    pub struct GridRect {
        pub row_start: i64 = "RowStart",
        pub row_end: i64 = "RowEnd",
        pub col_start: i64 = "ColStart",
        pub col_end: i64 = "ColEnd",
    }
}

go_enum! {
    pub enum LineKind {
        Auto,
        /// A line number.
        Num,
        /// `span n`.
        Span,
        /// An area name or a line name.
        Name,
    }
}

go_struct! {
    #[derive(Debug, Clone, PartialEq, Eq, Default)]
    pub struct GridLine {
        pub kind: LineKind = "Kind",
        /// The line number or the span count.
        pub n: i64 = "N",
        pub name: String = "Name",
    }
}

go_struct! {
    /// Where a grid item is placed.
    #[derive(Debug, Clone, PartialEq, Eq, Default)]
    pub struct GridPlacement {
        pub col_start: GridLine = "ColStart",
        pub col_end: GridLine = "ColEnd",
        pub row_start: GridLine = "RowStart",
        pub row_end: GridLine = "RowEnd",
        /// `grid-area: name`.
        pub area_name: String = "AreaName",
    }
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
    let mut rows: Vec<Vec<&str>> = Vec::new();
    loop {
        let tok = tz.next_non_whitespace();
        match tok.kind {
            TokenKind::Eof => break,
            TokenKind::String => rows.push(tok.text.split_whitespace().collect()),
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
        for (c, &name) in row.iter().enumerate() {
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

/// One grid line: `auto`, a number (not 0), `span n` or a name.
fn parse_grid_line(s: &str) -> Option<GridLine> {
    let mut tz = Tokenizer::new(s.trim());
    let tok = tz.next_non_whitespace();
    let line = |kind, n| GridLine {
        kind,
        n,
        name: String::new(),
    };
    match tok.kind {
        TokenKind::Ident if tok.text.eq_ignore_ascii_case("auto") => Some(line(LineKind::Auto, 0)),
        TokenKind::Ident if tok.text.eq_ignore_ascii_case("span") => {
            let next = tz.next_non_whitespace();
            let n = if next.kind == TokenKind::Number {
                (next.num as i64).max(1)
            } else {
                1
            };
            Some(line(LineKind::Span, clamp_grid_line(n)))
        }
        TokenKind::Ident => Some(GridLine {
            kind: LineKind::Name,
            n: 0,
            name: tok.text.to_string(),
        }),
        TokenKind::Number => {
            let n = tok.num as i64;
            (n != 0).then(|| line(LineKind::Num, clamp_grid_line(n)))
        }
        _ => None,
    }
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

/// `grid-area`: an area name, or one to four lines (row start, column
/// start, row end, column end).
pub(crate) fn parse_grid_area(s: &str) -> Option<GridPlacement> {
    let s = s.trim();
    let Some(parts) = split_slash_parts(s) else {
        let mut tz = Tokenizer::new(s);
        let tok = tz.next_non_whitespace();
        if tok.kind == TokenKind::Ident
            && !tok.text.eq_ignore_ascii_case("auto")
            && tz.next_non_whitespace().kind == TokenKind::Eof
        {
            return Some(GridPlacement {
                area_name: tok.text.to_string(),
                ..Default::default()
            });
        }
        return Some(GridPlacement {
            row_start: parse_grid_line(s)?,
            ..Default::default()
        });
    };
    if parts.len() > 4 {
        return None;
    }
    let lines: Vec<GridLine> = parts
        .iter()
        .map(|p| parse_grid_line(p))
        .collect::<Option<_>>()?;
    let mut lines = lines.into_iter();
    let mut p = GridPlacement {
        row_start: lines.next()?,
        ..Default::default()
    };
    p.col_start = lines.next().unwrap_or_default();
    // An end that is not given is the name of its start, if that is a name.
    let or_name = |end: Option<GridLine>, start: &GridLine| match end {
        Some(end) => end,
        None if start.kind == LineKind::Name => start.clone(),
        None => GridLine::default(),
    };
    p.row_end = or_name(lines.next(), &p.row_start);
    p.col_end = or_name(lines.next(), &p.col_start);
    Some(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Go TestParseTrackList*.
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

    // Go TestAutoRepeat*.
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

    // Go TestParseTemplateAreas*.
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

    // Go TestParseGridLine*, TestParseGridArea*.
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

        assert_eq!(parse_grid_area("main").unwrap().area_name, "main");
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
