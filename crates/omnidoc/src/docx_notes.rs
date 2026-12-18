//! The footnotes, endnotes and comments of a DOCX on its pages.
//!
//! A footnote is at the foot of the page of its reference (the paged
//! layout puts the body that the call box carries there), an endnote at
//! the end of the document or of its section (`w:pos` `sectEnd`), and a
//! comment in a numbered list after the endnotes, with a mark
//! `[initials N]` at its reference. Notes are numbered in the order of
//! their references, with the format, the start and the restart of the
//! note properties of the section over those of the settings
//! (ECMA-376 Part 1, 17.11).

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use omnidoc_css::{format_counter, ComputedStyle, Length, LengthUnit};
use omnidoc_docx::{
    Block, Document as Docx, LineRule, NoteProps, NoteSep, Notes, ParaChild, Paragraph,
    ParagraphProps, RevisionKind, Run, RunContent, SectionProps, Story, Twips,
};
use omnidoc_layout_css::{BoxKind, BoxNode, DisplayKind, FormattingContext};
use omnidoc_render::Rgba8;

use super::{block_box, block_style, pt, ListCounter, Lower};

/// The width of the separator above the notes: Word's line of 2 inches.
const SEPARATOR_PT: f64 = 144.0;
const SEPARATOR_THICKNESS_PT: f64 = 0.5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum NoteKind {
    Foot,
    End,
}

/// The numbers of the notes and the marks of the comments of the body, by
/// id, and where each note goes.
#[derive(Default)]
pub(crate) struct NoteSet {
    foot: HashMap<i64, String>,
    end: HashMap<i64, String>,
    comments: HashMap<i64, String>,
    /// The footnotes at the foot of the page of their reference, in
    /// reference order.
    page_foot: Vec<i64>,
    at_foot: HashSet<i64>,
    /// The notes at the end of each section, by the index of the section,
    /// in reference order.
    section_end: Vec<Vec<(NoteKind, i64)>>,
    /// The comments, in the order of their references.
    comment_order: Vec<i64>,
}

/// The note properties of a kind in one section: the section over the
/// settings over the defaults.
struct Effective {
    pos: String,
    fmt: String,
    start: i64,
    restart: String,
}

fn effective(
    settings: Option<&NoteProps>,
    section: Option<&NoteProps>,
    kind: NoteKind,
) -> Effective {
    let pick = |f: fn(&NoteProps) -> &str| {
        [section, settings]
            .into_iter()
            .flatten()
            .map(f)
            .find(|v| !v.is_empty())
            .unwrap_or_default()
            .to_string()
    };
    let fmt = pick(|p| &p.num_fmt);
    Effective {
        pos: pick(|p| &p.pos),
        fmt: if fmt.is_empty() {
            match kind {
                NoteKind::Foot => "decimal".into(),
                NoteKind::End => "lowerRoman".into(),
            }
        } else {
            fmt
        },
        start: [section, settings]
            .into_iter()
            .flatten()
            .find_map(|p| p.num_start)
            .unwrap_or(1),
        restart: pick(|p| &p.num_restart),
    }
}

/// A note number in an ST_NumberFormat. A format that is not known is
/// decimal, with one log line for each format.
fn note_label(fmt: &str, n: i64, warned: &mut BTreeSet<String>) -> String {
    let css = match fmt {
        "decimal" => "decimal",
        "lowerRoman" => "lower-roman",
        "upperRoman" => "upper-roman",
        "lowerLetter" => "lower-alpha",
        "upperLetter" => "upper-alpha",
        "decimalZero" => "decimal-leading-zero",
        "none" => "none",
        "chicago" => {
            const SYMBOLS: [char; 4] = ['*', '\u{2020}', '\u{2021}', '\u{00A7}'];
            if n < 1 {
                return n.to_string();
            }
            let i = usize::try_from((n - 1) % 4).unwrap_or(0);
            let times = usize::try_from((n - 1) / 4 + 1).unwrap_or(1).min(16);
            return SYMBOLS[i].to_string().repeat(times);
        }
        other => {
            if warned.insert(format!("fmt {other}")) {
                tracing::warn!("docx: note number format {other:?} is shown as decimal");
            }
            "decimal"
        }
    };
    format_counter(n, css)
}

/// Calls `f` on each run of `blocks` that shows, in document order: the
/// inserted text of revisions, the runs of hyperlinks, the cells of tables.
fn each_run(blocks: &[Block], f: &mut impl FnMut(&Run)) {
    fn children(list: &[ParaChild], f: &mut impl FnMut(&Run)) {
        for c in list {
            match c {
                ParaChild::Run(r) => f(r),
                ParaChild::Hyperlink(h) => h.runs.iter().for_each(&mut *f),
                ParaChild::Revision(r) if r.kind == RevisionKind::Insert => children(&r.content, f),
                _ => {}
            }
        }
    }
    for b in blocks {
        match b {
            Block::Paragraph(p) => children(&p.content, f),
            Block::Table(t) => {
                for cell in t.rows.iter().flat_map(|r| &r.cells) {
                    each_run(&cell.blocks, f);
                }
            }
            Block::Unknown(_) => {}
        }
    }
}

/// The sections of the body: the end (exclusive) of the blocks of each
/// and its properties.
pub(super) fn section_ends(doc: &Docx) -> Vec<(usize, &SectionProps)> {
    doc.body
        .iter()
        .enumerate()
        .filter_map(|(i, b)| match b {
            Block::Paragraph(p) => p.props.sect_pr.as_deref().map(|s| (i + 1, s)),
            _ => None,
        })
        .chain(std::iter::once((doc.body.len(), &doc.section)))
        .collect()
}

/// The initials of a comment author: the given initials, else the first
/// letter of each word of the name.
fn initials(c: &omnidoc_docx::Comment) -> String {
    if !c.initials.is_empty() {
        return c.initials.clone();
    }
    c.author
        .split_whitespace()
        .filter_map(|w| w.chars().next())
        .collect()
}

impl NoteSet {
    pub(crate) fn new(doc: &Docx) -> NoteSet {
        let (foot_settings, end_settings) = doc.note_settings();
        let sections = section_ends(doc);
        let last = sections.len().saturating_sub(1);
        let mut set = NoteSet {
            section_end: vec![Vec::new(); sections.len()],
            ..NoteSet::default()
        };
        let mut warned = BTreeSet::new();
        let (mut foot_n, mut end_n, mut comment_n) = (0i64, 0i64, 0i64);
        let mut start = 0;
        for (k, (end, s)) in sections.iter().enumerate() {
            let fe = effective(
                foot_settings.as_ref(),
                s.footnote_pr.as_ref(),
                NoteKind::Foot,
            );
            let ee = effective(end_settings.as_ref(), s.endnote_pr.as_ref(), NoteKind::End);
            for e in [&fe, &ee] {
                if e.restart == "eachPage" && warned.insert("eachPage".into()) {
                    tracing::warn!("docx: note numbers restart on each page is not supported; numbered continuously");
                }
            }
            if fe.pos == "beneathText" && warned.insert("beneathText".into()) {
                tracing::warn!("docx: footnotes beneath the text are placed at the page bottom");
            }
            if k == 0 || fe.restart == "eachSect" {
                foot_n = fe.start.saturating_sub(1);
            }
            if k == 0 || ee.restart == "eachSect" {
                end_n = ee.start.saturating_sub(1);
            }
            let blocks = doc.body.get(start..*end).unwrap_or_default();
            start = *end;
            each_run(blocks, &mut |r| match r.content {
                RunContent::FootnoteRef(id) if !set.foot.contains_key(&id) => {
                    foot_n = foot_n.saturating_add(1);
                    set.foot
                        .insert(id, note_label(&fe.fmt, foot_n, &mut warned));
                    match fe.pos.as_str() {
                        "sectEnd" => set.section_end[k].push((NoteKind::Foot, id)),
                        "docEnd" => set.section_end[last].push((NoteKind::Foot, id)),
                        _ => {
                            set.page_foot.push(id);
                            set.at_foot.insert(id);
                        }
                    }
                }
                RunContent::EndnoteRef(id) if !set.end.contains_key(&id) => {
                    end_n = end_n.saturating_add(1);
                    set.end.insert(id, note_label(&ee.fmt, end_n, &mut warned));
                    let at = if ee.pos == "sectEnd" { k } else { last };
                    set.section_end[at].push((NoteKind::End, id));
                }
                RunContent::CommentRef(id) if !set.comments.contains_key(&id) => {
                    let Some(c) = doc.comments.as_ref().and_then(|c| c.get(&id)) else {
                        return;
                    };
                    comment_n += 1;
                    set.comments
                        .insert(id, format!("[{}{comment_n}]", initials(c)));
                    set.comment_order.push(id);
                }
                _ => {}
            });
        }
        let unmarked = doc
            .comments
            .iter()
            .flat_map(|c| c.keys())
            .filter(|id| !set.comments.contains_key(id))
            .count();
        if unmarked > 0 {
            let noun = if unmarked == 1 { "comment" } else { "comments" };
            tracing::warn!("docx: skipping {unmarked} {noun} with no reference in the body");
        }
        set
    }

    /// The mark of a note reference.
    pub(super) fn label(&self, kind: NoteKind, id: i64) -> Option<&str> {
        match kind {
            NoteKind::Foot => self.foot.get(&id),
            NoteKind::End => self.end.get(&id),
        }
        .map(String::as_str)
    }

    pub(super) fn comment_label(&self, id: i64) -> Option<&str> {
        self.comments.get(&id).map(String::as_str)
    }

    pub(super) fn at_page_foot(&self, id: i64) -> bool {
        self.at_foot.contains(&id)
    }
}

/// How a lead mark looks.
#[derive(Clone, Copy)]
enum MarkStyle {
    /// A note number: superscript, three quarters of the size.
    Super,
    /// A comment label: bold.
    Bold,
}

/// Puts `mark` at the start of the first paragraph of `blocks`, or in a
/// paragraph of its own when the first block has no lines.
fn lead_mark(blocks: &mut Vec<BoxNode>, mark: &str, style: MarkStyle) {
    let first_inline = blocks
        .first()
        .is_some_and(|b| b.formatting == FormattingContext::Inline);
    if !first_inline {
        blocks.insert(0, block_box(block_style(), FormattingContext::Inline));
    }
    let Some(first) = blocks.first_mut() else {
        return;
    };
    let mut cs = (*first.style).clone();
    cs.display = "inline".into();
    cs.white_space = "normal".into();
    match style {
        MarkStyle::Super => {
            cs.vertical_align = "super".into();
            cs.font_size_pt *= 0.75;
        }
        MarkStyle::Bold => cs.set_bold(true),
    }
    // The size of the first text of the paragraph, if it has one.
    if let Some(t) = first.children.iter().find(|c| c.kind == BoxKind::Text) {
        cs.font_size_pt = match style {
            MarkStyle::Super => t.style.font_size_pt * 0.75,
            MarkStyle::Bold => t.style.font_size_pt,
        };
        cs.font_family = t.style.font_family.clone();
    }
    first.children.insert(0, super::text_box(mark, cs));
}

/// An inline-block with a top border: the line of a note separator,
/// `width` wide.
pub(super) fn separator_rule(width: Length) -> BoxNode {
    let mut cs = ComputedStyle::initial();
    cs.display = "inline-block".into();
    cs.width = width;
    cs.height = pt(0.0);
    cs.border_top_width = pt(SEPARATOR_THICKNESS_PT);
    cs.border_top_style = "solid".into();
    cs.border_top_color = Rgba8::new(0, 0, 0, 255);
    BoxNode {
        kind: BoxKind::Block,
        display: DisplayKind::InlineBlock,
        formatting: FormattingContext::Block,
        style: Arc::new(cs),
        ..BoxNode::default()
    }
}

/// The rule of a separator run.
pub(super) fn note_sep_box(sep: NoteSep) -> BoxNode {
    match sep {
        NoteSep::Separator => separator_rule(pt(SEPARATOR_PT)),
        NoteSep::Continuation => separator_rule(Length::new(100.0, LengthUnit::Percent)),
    }
}

/// The empty box of zero size that carries the body of a footnote: the
/// paged layout puts the body at the foot of the page of the box.
pub(super) fn footnote_call(body: BoxNode) -> BoxNode {
    let mut cs = ComputedStyle::initial();
    cs.display = "inline-block".into();
    cs.width = pt(0.0);
    cs.height = pt(0.0);
    BoxNode {
        kind: BoxKind::Block,
        display: DisplayKind::InlineBlock,
        formatting: FormattingContext::Block,
        style: Arc::new(cs),
        footnote: Some(Arc::new(body)),
        ..BoxNode::default()
    }
}

/// The separator paragraph that Word writes when the notes part has none.
fn default_separator(continuation: bool) -> Vec<Block> {
    let sep = if continuation {
        NoteSep::Continuation
    } else {
        NoteSep::Separator
    };
    vec![Block::Paragraph(Paragraph {
        props: ParagraphProps {
            spacing_after: Some(Twips(0)),
            line: Some(Twips(240)),
            line_rule: LineRule::Auto,
            ..ParagraphProps::default()
        },
        content: vec![ParaChild::Run(Run {
            content: RunContent::NoteSep(sep),
            ..Run::default()
        })],
        ..Paragraph::default()
    })]
}

impl<'d> Lower<'d> {
    fn notes_part(&self, kind: NoteKind) -> Option<&'d Notes> {
        match kind {
            NoteKind::Foot => self.r.doc.footnotes.as_ref(),
            NoteKind::End => self.r.doc.endnotes.as_ref(),
        }
    }

    /// A lowering of the blocks of a part other than the body.
    fn part_lower(&self, story: Story, rels: Option<&'d super::Rels>) -> Lower<'d> {
        Lower {
            r: self.r,
            num: self.num,
            rels,
            story,
            marks: None,
        }
    }

    /// The boxes of a note or comment reference: its mark, and for a
    /// footnote at the foot of the page the call that carries its body.
    /// Other run contents have none.
    pub(super) fn reference_boxes(
        &self,
        content: &RunContent,
        er: &super::EffectiveRun,
        para: &ComputedStyle,
    ) -> Vec<BoxNode> {
        let (kind, id) = match *content {
            RunContent::FootnoteRef(id) => (NoteKind::Foot, id),
            RunContent::EndnoteRef(id) => (NoteKind::End, id),
            RunContent::CommentRef(id) => {
                let label = self.marks.and_then(|m| m.comment_label(id));
                return label
                    .map(|l| super::note_marker(l, er, para))
                    .into_iter()
                    .collect();
            }
            _ => return Vec::new(),
        };
        let label = match self.marks {
            Some(m) => m.label(kind, id).map(str::to_string),
            None => (id > 0).then(|| id.to_string()),
        };
        let Some(label) = label else {
            return Vec::new();
        };
        let mut out = vec![super::note_marker(&label, er, para)];
        if self.marks.is_some_and(|m| m.at_page_foot(id)) {
            out.extend(self.note_body(kind, id, &label).map(footnote_call));
        }
        out
    }

    /// The body of a note, its number at the start.
    pub(super) fn note_body(&self, kind: NoteKind, id: i64, label: &str) -> Option<BoxNode> {
        let part = self.notes_part(kind)?;
        let story = match kind {
            NoteKind::Foot => Story::Footnotes,
            NoteKind::End => Story::Endnotes,
        };
        let blocks = part.note(id)?;
        let lw = self.part_lower(story, Some(&part.rels));
        let mut boxes = lw.blocks(blocks, &mut ListCounter::default());
        lead_mark(&mut boxes, label, MarkStyle::Super);
        let mut b = block_box(block_style(), FormattingContext::Block);
        b.children = boxes;
        Some(b)
    }

    /// The separator of the notes of a kind: the note of the type
    /// `separator` (or `continuationSeparator`) of its part, else Word's
    /// default.
    pub(super) fn note_separator(&self, kind: NoteKind, continuation: bool) -> BoxNode {
        let want = if continuation {
            "continuationSeparator"
        } else {
            "separator"
        };
        let part = self.notes_part(kind);
        let own = part.and_then(|p| {
            let id = p.types_by_id.iter().find(|(_, t)| *t == want)?.0;
            p.note(*id)
        });
        let default;
        let blocks = match own {
            Some(b) => b,
            None => {
                default = default_separator(continuation);
                &default
            }
        };
        let story = match kind {
            NoteKind::Foot => Story::Footnotes,
            NoteKind::End => Story::Endnotes,
        };
        let lw = self.part_lower(story, part.map(|p| &p.rels));
        let mut b = block_box(block_style(), FormattingContext::Block);
        b.children = lw.blocks(blocks, &mut ListCounter::default());
        b
    }

    /// The boxes at the end of section `k`: its notes with their
    /// separators (footnotes first), and after the last section the
    /// comments.
    pub(super) fn end_matter(&self, set: &NoteSet, k: usize, last: bool) -> Vec<BoxNode> {
        let mut out = Vec::new();
        for kind in [NoteKind::Foot, NoteKind::End] {
            let bodies: Vec<BoxNode> = set
                .section_end
                .get(k)
                .into_iter()
                .flatten()
                .filter(|(nk, _)| *nk == kind)
                .filter_map(|&(_, id)| self.note_body(kind, id, set.label(kind, id)?))
                .collect();
            if !bodies.is_empty() {
                out.push(self.note_separator(kind, false));
                out.extend(bodies);
            }
        }
        if last && !set.comment_order.is_empty() {
            let doc = self.r.doc;
            let mut sep = block_box(block_style(), FormattingContext::Block);
            sep.children = self
                .part_lower(Story::Comments, None)
                .blocks(&default_separator(false), &mut ListCounter::default());
            out.push(sep);
            let lw = self.part_lower(Story::Comments, Some(&doc.comment_rels));
            for id in &set.comment_order {
                let (Some(c), Some(label)) = (
                    doc.comments.as_ref().and_then(|m| m.get(id)),
                    set.comment_label(*id),
                ) else {
                    continue;
                };
                let mut boxes = lw.blocks(&c.body, &mut ListCounter::default());
                lead_mark(
                    &mut boxes,
                    &format!("{label} {}: ", c.author),
                    MarkStyle::Bold,
                );
                let mut b = block_box(block_style(), FormattingContext::Block);
                b.children = boxes;
                out.push(b);
            }
        }
        out
    }

    /// The footnotes at the foot of the pages, in reference order, for the
    /// writers of the structure.
    pub(super) fn foot_list(&self, set: &NoteSet) -> Vec<BoxNode> {
        set.page_foot
            .iter()
            .filter_map(|&id| self.note_body(NoteKind::Foot, id, set.label(NoteKind::Foot, id)?))
            .collect()
    }
}
