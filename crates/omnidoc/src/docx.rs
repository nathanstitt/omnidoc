//! A DOCX document to boxes, and the paged layout of the boxes: the style
//! cascade, the lowering to boxes, and the page geometry.
//!
//! The model comes from `omnidoc-docx`. Each paragraph is a block with an
//! inline formatting context; a run of numbered paragraphs is a list; a
//! table is a CSS table. The page size and the margins of each section
//! go to the layout as an `@page` rule, and the default header and footer
//! as running elements.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use omnidoc_css::{format_counter, ComputedStyle, Length, LengthUnit, Stylesheet};
use omnidoc_docx::{
    Block, Border, BoxBorders, BreakKind, CellProps, CellVAlign, Color, Document as Docx, Drawing,
    HeaderFooter, Justify, LineRule, NumFmt, NumLevel, Numbering, ParaChild, Paragraph,
    ParagraphProps, Relationship, RevisionKind, RunContent, RunProps, SectionProps, Story, Table,
    TableProps, TableWidth, Twips, VMerge, VertAlign, Wrap,
};
use omnidoc_layout_css::{
    BoxKind, BoxNode, DisplayKind, FloatKind, FormattingContext, MarkerContent, ReplacedContent,
};
use omnidoc_render::Rgba8;
use omnidoc_resource::{MapLoader, Resource};

#[path = "docx_notes.rs"]
mod notes;

use notes::{NoteKind, NoteSet};

type Rels = BTreeMap<String, Relationship>;

pub(crate) const RUNNING_HEADER: &str = "docxheader";
pub(crate) const RUNNING_FOOTER: &str = "docxfooter";

/// The deepest list level that gets its own container. Word has levels 0
/// to 8. A list makes one container for each level up to `ilvl`, so with no
/// limit a crafted `ilvl` of 2000000000 makes that many.
const MAX_LIST_LEVEL: i64 = 8;

/// The widest span of a cell, as the HTML `colspan` limit. With no limit, a
/// `gridSpan` of 2000000000 makes the table layout use gigabytes.
const MAX_GRID_SPAN: i64 = 1000;

// ------------------------------------------------------------- the cascade

/// The run properties after the cascade.
struct EffectiveRun {
    family: String,
    bold: bool,
    italic: bool,
    underline: bool,
    size_pt: f64,
    color: Rgba8,
    strike: bool,
    vert_align: VertAlign,
    highlight: Option<Rgba8>,
    shading: Option<Rgba8>,
    caps: bool,
    small_caps: bool,
    style_id: String,
}

/// The paragraph properties after the cascade.
struct EffectiveParagraph {
    justify: Justify,
    space_before_pt: f64,
    space_after_pt: f64,
    /// The rule and the value: 240ths of a line for `auto`, points else.
    line: Option<(LineRule, f64)>,
    indent_left_pt: f64,
    indent_right_pt: f64,
    first_line_pt: f64,
    page_break_before: bool,
}

/// The style cascade: the properties of each style with its `basedOn`
/// chain merged, and the document defaults.
pub(crate) struct Resolver<'d> {
    doc: &'d Docx,
    run: HashMap<&'d str, RunProps>,
    para: HashMap<&'d str, ParagraphProps>,
}

fn rgba(c: Color) -> Rgba8 {
    Rgba8::new(c.r, c.g, c.b, 255)
}

impl<'d> Resolver<'d> {
    pub(crate) fn new(doc: &'d Docx) -> Resolver<'d> {
        let mut r = Resolver {
            doc,
            run: HashMap::new(),
            para: HashMap::new(),
        };
        if let Some(styles) = &doc.styles {
            for id in styles.by_id.keys() {
                // The chain from the style to its last base; a style seen
                // twice ends it (a `basedOn` cycle).
                let mut chain = Vec::new();
                let mut at = Some(id.as_str());
                while let Some(st) = at.and_then(|id| styles.by_id.get(id)) {
                    if chain.iter().any(|s: &&omnidoc_docx::Style| s.id == st.id) {
                        break;
                    }
                    chain.push(st);
                    at = (!st.based_on.is_empty()).then_some(st.based_on.as_str());
                }
                let (mut run, mut para) = (RunProps::default(), ParagraphProps::default());
                for st in chain.iter().rev() {
                    run = merge_run(run, &st.run);
                    para = merge_para(para, &st.para);
                }
                r.run.insert(id, run);
                r.para.insert(id, para);
            }
        }
        r
    }

    fn para_style_id<'p>(&'p self, p: &'p ParagraphProps) -> &'p str {
        if !p.style_id.is_empty() {
            return &p.style_id;
        }
        self.doc
            .styles
            .as_ref()
            .map_or("", |s| s.default_para_id.as_str())
    }

    fn effective_run(&self, p: &ParagraphProps, run: &RunProps) -> EffectiveRun {
        let mut merged = self
            .doc
            .styles
            .as_ref()
            .map(|s| s.doc_default_run.clone())
            .unwrap_or_default();
        let id = self.para_style_id(p);
        if !id.is_empty() {
            if let Some(st) = self.run.get(id) {
                merged = merge_run(merged, st);
            }
        }
        let m = merge_run(merged, run);
        EffectiveRun {
            family: m.family.unwrap_or_else(|| "Calibri".into()),
            bold: m.bold.unwrap_or(false),
            italic: m.italic.unwrap_or(false),
            underline: m.underline.unwrap_or(false),
            size_pt: m.size_half_pts.map_or(11.0, |h| h as f64 / 2.0),
            color: m.color.map_or(Rgba8::new(0, 0, 0, 255), rgba),
            strike: m.strike.unwrap_or(false),
            vert_align: m.vert_align,
            highlight: m.highlight.map(rgba),
            shading: m.shading.map(rgba),
            caps: m.caps.unwrap_or(false),
            small_caps: m.small_caps.unwrap_or(false),
            style_id: m.style_id,
        }
    }

    fn effective_paragraph(&self, p: &ParagraphProps) -> EffectiveParagraph {
        let mut merged = self
            .doc
            .styles
            .as_ref()
            .map(|s| s.doc_default_para.clone())
            .unwrap_or_default();
        let id = self.para_style_id(p);
        if !id.is_empty() {
            if let Some(st) = self.para.get(id) {
                merged = merge_para(merged, st);
            }
        }
        let m = merge_para(merged, p);
        let pts = |t: Option<Twips>| t.map_or(0.0, Twips::points);
        EffectiveParagraph {
            justify: m.justify.unwrap_or_default(),
            space_before_pt: pts(m.spacing_before),
            space_after_pt: pts(m.spacing_after),
            line: m.line.map(|l| match m.line_rule {
                LineRule::Auto => (LineRule::Auto, l.0 as f64),
                rule => (rule, l.points()),
            }),
            indent_left_pt: pts(m.indent_left),
            indent_right_pt: pts(m.indent_right),
            first_line_pt: pts(m.first_line),
            page_break_before: m.page_break_before,
        }
    }
}

/// Merges two sets of run properties: the properties that `over` sets win.
fn merge_run(mut out: RunProps, over: &RunProps) -> RunProps {
    if over.family.is_some() {
        out.family.clone_from(&over.family);
    }
    out.bold = over.bold.or(out.bold);
    out.italic = over.italic.or(out.italic);
    out.underline = over.underline.or(out.underline);
    out.size_half_pts = over.size_half_pts.or(out.size_half_pts);
    out.color = over.color.or(out.color);
    out.strike = over.strike.or(out.strike);
    if over.vert_align != VertAlign::Baseline {
        out.vert_align = over.vert_align;
    }
    out.highlight = over.highlight.or(out.highlight);
    out.shading = over.shading.or(out.shading);
    out.caps = over.caps.or(out.caps);
    out.small_caps = over.small_caps.or(out.small_caps);
    if !over.style_id.is_empty() {
        out.style_id.clone_from(&over.style_id);
    }
    out
}

/// Merges two sets of paragraph properties: the properties that `over` sets
/// win, and a page break before in either one stays.
fn merge_para(mut out: ParagraphProps, over: &ParagraphProps) -> ParagraphProps {
    out.justify = over.justify.or(out.justify);
    out.spacing_before = over.spacing_before.or(out.spacing_before);
    out.spacing_after = over.spacing_after.or(out.spacing_after);
    if over.line.is_some() {
        out.line = over.line;
        out.line_rule = over.line_rule;
    }
    out.indent_left = over.indent_left.or(out.indent_left);
    out.indent_right = over.indent_right.or(out.indent_right);
    out.first_line = over.first_line.or(out.first_line);
    out.page_break_before |= over.page_break_before;
    if over.borders.is_some() {
        out.borders.clone_from(&over.borders);
    }
    out
}

// ---------------------------------------------------------------- styles

fn pt(v: f64) -> Length {
    Length::new(v, LengthUnit::Pt)
}

fn block_style() -> ComputedStyle {
    ComputedStyle {
        display: "block".into(),
        ..ComputedStyle::initial()
    }
}

fn block_box(style: ComputedStyle, formatting: FormattingContext) -> BoxNode {
    BoxNode {
        kind: BoxKind::Block,
        display: DisplayKind::Block,
        formatting,
        style: Arc::new(style),
        ..BoxNode::default()
    }
}

fn align(j: Justify) -> &'static str {
    match j {
        Justify::Center => "center",
        Justify::Right => "right",
        Justify::Both => "justify",
        Justify::Left => "left",
    }
}

fn paragraph_style(eff: &EffectiveParagraph) -> ComputedStyle {
    let mut cs = block_style();
    cs.text_align = align(eff.justify).into();
    if eff.page_break_before {
        cs.break_before = "page".into();
    }
    cs.margin_top = pt(eff.space_before_pt);
    cs.margin_bottom = pt(eff.space_after_pt);
    cs.margin_left = pt(eff.indent_left_pt);
    cs.margin_right = pt(eff.indent_right_pt);
    cs.text_indent = pt(eff.first_line_pt);
    match eff.line {
        None => cs.line_height = Length::AUTO,
        Some((LineRule::Exact, v)) => cs.line_height = pt(v),
        Some((LineRule::AtLeast, v)) => {
            cs.line_height = Length::AUTO;
            cs.line_height_min = pt(v);
        }
        Some((LineRule::Auto, v)) => {
            let mult = v / 240.0;
            cs.line_height = if mult > 0.0 {
                Length::new(mult, LengthUnit::Em)
            } else {
                Length::AUTO
            };
        }
    }
    cs
}

/// The role of a paragraph style.
fn paragraph_semantics(style_id: &str) -> (&'static str, Option<u8>) {
    const HEADINGS: [&str; 6] = ["h1", "h2", "h3", "h4", "h5", "h6"];
    let key = omnidoc_xml::case::to_lower(&style_id.replace(' ', ""));
    if let Some(n) = key
        .strip_prefix("heading")
        .and_then(|n| n.parse::<i64>().ok())
        .filter(|&n| n >= 1)
    {
        let n = n.min(6) as u8;
        return (HEADINGS[usize::from(n) - 1], Some(n));
    }
    let role = match key.as_str() {
        "title" => "h1",
        "subtitle" => "h2",
        "quote" | "intensequote" => "blockquote",
        "codeblock" => "pre",
        "horizontalrule" => "hr",
        _ => "",
    };
    (role, None)
}

fn text_box(text: &str, style: ComputedStyle) -> BoxNode {
    BoxNode {
        kind: BoxKind::Text,
        display: DisplayKind::Inline,
        text: text.to_string(),
        style: Arc::new(style),
        ..BoxNode::default()
    }
}

/// A text box with the paragraph style and the run style.
fn run_text_box(text: &str, er: &EffectiveRun, para: &ComputedStyle) -> BoxNode {
    let mut cs = para.clone();
    cs.display = "inline".into();
    cs.white_space = "normal".into();
    cs.font_family = er.family.clone().into();
    cs.set_bold(er.bold);
    cs.italic = er.italic;
    cs.font_size_pt = er.size_pt;
    cs.color = er.color;
    cs.text_decoration_line = if er.strike {
        "line-through"
    } else if er.underline {
        "underline"
    } else {
        "none"
    }
    .into();
    match er.vert_align {
        VertAlign::Superscript => {
            cs.vertical_align = "super".into();
            cs.font_size_pt = er.size_pt * 0.75;
        }
        VertAlign::Subscript => {
            cs.vertical_align = "sub".into();
            cs.font_size_pt = er.size_pt * 0.75;
        }
        VertAlign::Baseline => {}
    }
    // A highlight paints over the shading of the run.
    if let Some(c) = er.highlight.or(er.shading) {
        cs.background_color = c;
    }
    if er.caps || er.small_caps {
        cs.text_transform = "uppercase".into();
    }
    let mut b = text_box(text, cs);
    let key = omnidoc_xml::case::to_lower(&er.style_id.replace(' ', ""));
    if key == "codechar" || key == "code" {
        b.sem_tag = "code";
    }
    b
}

fn note_marker(label: &str, er: &EffectiveRun, para: &ComputedStyle) -> BoxNode {
    let mut b = run_text_box(label, er, para);
    let cs = Arc::make_mut(&mut b.style);
    cs.vertical_align = "super".into();
    cs.font_size_pt = er.size_pt * 0.75;
    b
}

fn link_text_box(text: &str, er: &EffectiveRun, para: &ComputedStyle, href: &str) -> BoxNode {
    let mut b = run_text_box(text, er, para);
    let cs = Arc::make_mut(&mut b.style);
    cs.color = Rgba8::new(0, 0, 0xEE, 0xFF);
    cs.text_decoration_line = "underline".into();
    b.sem_tag = "a";
    b.href = href.to_string();
    b
}

/// A line or column break: a preserved line end.
fn hard_break_box(para: &ComputedStyle) -> BoxNode {
    let mut cs = para.clone();
    cs.display = "inline".into();
    cs.white_space = "pre-line".into();
    text_box("\n", cs)
}

/// The key of an image in [`media_loader`]: the relationship id `rel_id`
/// of the part `story`. Each part has its own ids (ECMA-376 Part 2, 9.3),
/// so the same id in a header and in the main part can name two media.
/// The main part keys by the id alone, which the HTML writer shows as the
/// `src` of the image.
fn media_key(story: &Story, rel_id: &str) -> String {
    match story {
        Story::Body => rel_id.to_string(),
        Story::Header(id) => format!("hdr:{id}/{rel_id}"),
        Story::Footer(id) => format!("ftr:{id}/{rel_id}"),
        Story::Footnotes => format!("footnotes/{rel_id}"),
        Story::Endnotes => format!("endnotes/{rel_id}"),
        Story::Comments => format!("comments/{rel_id}"),
    }
}

/// An inline image; `src` is the [`media_key`] that [`media_loader`]
/// resolves. The size attributes are in points, which the layout reads as
/// its unit.
fn drawing_box(dr: &Drawing, src: String, para: &ComputedStyle) -> BoxNode {
    let mut cs = para.clone();
    cs.display = "inline-block".into();
    cs.margin_left = Length::default();
    cs.margin_right = Length::default();
    cs.margin_top = Length::default();
    cs.margin_bottom = Length::default();
    cs.text_indent = Length::default();
    let mut attrs = BTreeMap::from([("src".to_string(), src)]);
    const EMU_PER_PT: i64 = 12700;
    if dr.width_emu > 0 {
        attrs.insert("width".into(), (dr.width_emu / EMU_PER_PT).to_string());
    }
    if dr.height_emu > 0 {
        attrs.insert("height".into(), (dr.height_emu / EMU_PER_PT).to_string());
    }
    BoxNode {
        kind: BoxKind::Replaced,
        display: DisplayKind::InlineBlock,
        style: Arc::new(cs),
        replaced: Some(Box::new(ReplacedContent {
            tag: "img".into(),
            attrs,
            ..ReplacedContent::default()
        })),
        ..BoxNode::default()
    }
}

/// An anchored square-wrapped image aligned left or right floats.
fn drawing_float(dr: &Drawing) -> FloatKind {
    if !dr.anchored || dr.wrap != Some(Wrap::Square) {
        return FloatKind::None;
    }
    match dr.align_h.as_str() {
        "left" => FloatKind::Left,
        "right" => FloatKind::Right,
        _ => FloatKind::None,
    }
}

/// The content with the insertions accepted and the deletions and the
/// comment range marks removed (a comment reference stays: it shows the
/// mark of the comment).
fn effective_content<'a>(children: &'a [ParaChild], out: &mut Vec<&'a ParaChild>) {
    for ch in children {
        match ch {
            ParaChild::Revision(r) => {
                if r.kind == RevisionKind::Insert {
                    effective_content(&r.content, out);
                }
            }
            ParaChild::CommentStart(_) | ParaChild::CommentEnd(_) => {}
            _ => out.push(ch),
        }
    }
}

fn hyperlink_url<'a>(h: &'a omnidoc_docx::Hyperlink, rels: Option<&'a Rels>) -> &'a str {
    if !h.target.is_empty() {
        return &h.target;
    }
    if h.rel_id.is_empty() {
        return "";
    }
    rels.and_then(|r| r.get(&h.rel_id))
        .map_or("", |rel| rel.target.as_str())
}

// -------------------------------------------------------------- lowering

struct Lower<'d> {
    r: &'d Resolver<'d>,
    num: Option<&'d Numbering>,
    rels: Option<&'d Rels>,
    /// The part of the blocks: its relationships name their images.
    story: Story,
    /// The numbers of the notes and the marks of the comments of the body;
    /// `None` in the other parts.
    marks: Option<&'d NoteSet>,
}

/// The last value of each level of each list.
#[derive(Default)]
struct ListCounter {
    levels: BTreeMap<i64, BTreeMap<i64, i64>>,
    /// A startOverride takes effect on the first use of its instance and level.
    applied_starts: BTreeSet<(i64, i64)>,
}

impl ListCounter {
    fn next(&mut self, abstract_id: i64, ilvl: i64, start: i64, restart: bool) -> i64 {
        let m = self.levels.entry(abstract_id).or_default();
        let v = match m.get(&ilvl).filter(|_| !restart) {
            None => start,
            // The number stays at the largest value it can hold; it does
            // not wrap to a negative number.
            Some(v) => v.saturating_add(1),
        };
        m.insert(ilvl, v);
        // A deeper level starts again after this one.
        m.retain(|&l, _| l <= ilvl);
        v
    }
}

impl Lower<'_> {
    fn blocks(&self, blocks: &[Block], ctr: &mut ListCounter) -> Vec<BoxNode> {
        let numbered = |b: &Block| matches!(b, Block::Paragraph(p) if p.props.num_id.is_some());
        // An unknown element between two list paragraphs does not end the
        // list: the layout skips it, as a read that drops it would.
        let in_list = |b: &Block| numbered(b) || matches!(b, Block::Unknown(_));
        let mut out = Vec::new();
        let mut i = 0;
        while i < blocks.len() {
            match &blocks[i] {
                Block::Paragraph(_) if self.num.is_some() && numbered(&blocks[i]) => {
                    let j = i + blocks[i..].iter().take_while(|b| in_list(b)).count();
                    out.push(self.list_run(&blocks[i..j], ctr));
                    i = j;
                }
                Block::Paragraph(p) => {
                    out.extend(self.paragraph(p));
                    i += 1;
                }
                Block::Table(t) => {
                    out.push(self.table(t));
                    i += 1;
                }
                Block::Unknown(_) => i += 1,
            }
        }
        out
    }

    /// The boxes of a paragraph: the floats of the paragraph, then its blocks (a
    /// page break starts a new block).
    fn paragraph(&self, p: &Paragraph) -> Vec<BoxNode> {
        let eff = self.r.effective_paragraph(&p.props);
        let (sem, lvl) = paragraph_semantics(&p.props.style_id);
        let new_block = || {
            let mut b = block_box(paragraph_style(&eff), FormattingContext::Inline);
            b.sem_tag = sem;
            b.heading_lvl = lvl;
            b
        };
        let mut blocks = Vec::new();
        let mut floats = Vec::new();
        let mut cur = new_block();
        let mut content = Vec::new();
        effective_content(&p.content, &mut content);
        for child in content {
            let run = match child {
                ParaChild::Hyperlink(h) => {
                    let href = hyperlink_url(h, self.rels);
                    for run in &h.runs {
                        let er = self.r.effective_run(&p.props, &run.props);
                        if !run.text().is_empty() {
                            cur.children
                                .push(link_text_box(run.text(), &er, &cur.style, href));
                        } else {
                            let boxes = self.reference_boxes(&run.content, &er, &cur.style);
                            cur.children.extend(boxes);
                        }
                    }
                    continue;
                }
                ParaChild::Drawing(d) => {
                    let fk = drawing_float(d);
                    let src = media_key(&self.story, &d.rel_id);
                    let mut b = drawing_box(d, src, &cur.style);
                    if fk == FloatKind::None {
                        cur.children.push(b);
                    } else {
                        b.display = DisplayKind::Block;
                        Arc::make_mut(&mut b.style).display = "block".into();
                        b.float = fk;
                        floats.push(b);
                    }
                    continue;
                }
                ParaChild::Run(r) => r,
                _ => continue,
            };
            let er = || self.r.effective_run(&p.props, &run.props);
            match &run.content {
                RunContent::FootnoteRef(_)
                | RunContent::EndnoteRef(_)
                | RunContent::CommentRef(_) => {
                    let boxes = self.reference_boxes(&run.content, &er(), &cur.style);
                    cur.children.extend(boxes);
                }
                RunContent::NoteSep(sep) => cur.children.push(notes::note_sep_box(*sep)),
                RunContent::Break(BreakKind::Page) => {
                    let mut next = new_block();
                    Arc::make_mut(&mut next.style).break_before = "page".into();
                    blocks.push(std::mem::replace(&mut cur, next));
                }
                RunContent::Break(_) => cur.children.push(hard_break_box(&cur.style)),
                RunContent::Text(t) if !t.is_empty() => {
                    cur.children.push(run_text_box(t, &er(), &cur.style));
                }
                _ => {}
            }
        }
        blocks.push(cur);
        floats.extend(blocks);
        floats
    }

    /// The box of a run of list paragraphs: nested containers by level, a list item for each
    /// paragraph.
    fn list_run(&self, blocks: &[Block], ctr: &mut ListCounter) -> BoxNode {
        let container = || BoxNode {
            kind: BoxKind::Block,
            display: DisplayKind::Block,
            style: Arc::new(block_style()),
            ..BoxNode::default()
        };
        // stack[l] receives the items of level l; the boxes are put in
        // their parents when a level closes.
        let mut stack = vec![container()];
        for blk in blocks {
            let Block::Paragraph(p) = blk else { continue };
            let lvl = p.props.ilvl.clamp(0, MAX_LIST_LEVEL) as usize;
            while stack.len() > lvl + 1 {
                close_level(&mut stack);
            }
            while stack.len() <= lvl {
                stack.push(container());
            }
            let items = self.list_paragraph(p, ctr);
            stack[lvl].children.extend(items);
        }
        while stack.len() > 1 {
            close_level(&mut stack);
        }
        stack.pop().unwrap_or_default()
    }

    fn list_paragraph(&self, p: &Paragraph, ctr: &mut ListCounter) -> Vec<BoxNode> {
        let mut blocks = self.paragraph(p);
        let at = blocks
            .iter()
            .position(|b| b.float == FloatKind::None)
            .unwrap_or(0);
        let Some(first) = blocks.get_mut(at) else {
            return blocks;
        };
        first.display = DisplayKind::ListItem;
        Arc::make_mut(&mut first.style).display = "list-item".into();
        let mt = self.marker_text(&p.props, ctr);
        if !mt.is_empty() {
            let er = self.r.effective_run(&p.props, &RunProps::default());
            let marker = run_text_box(&mt, &er, &first.style);
            first.children.insert(0, marker);
        }
        first.marker = Some(MarkerContent {
            text: mt,
            outside: true,
        });
        blocks
    }

    fn marker_text(&self, pp: &ParagraphProps, ctr: &mut ListCounter) -> String {
        let num_id = pp.num_id.unwrap_or(0);
        let Some((num, lvl)) = self
            .num
            .and_then(|n| n.level(num_id, pp.ilvl).map(|l| (n, l)))
        else {
            return "• ".into();
        };
        match lvl.format {
            NumFmt::Bullet => {
                let glyph = if lvl.text.is_empty() {
                    "•"
                } else {
                    &lvl.text
                };
                format!("{glyph} ")
            }
            NumFmt::None => String::new(),
            _ => {
                // Changing the level's label format can continue the same
                // abstract list. Only an explicit startOverride restarts it.
                let instance = &num.instances[&num_id];
                let abstract_id = instance.abstract_id.unwrap_or(num_id);
                let restart = instance
                    .overrides
                    .get(&pp.ilvl)
                    .is_some_and(|o| o.start.is_some())
                    && ctr.applied_starts.insert((num_id, pp.ilvl));
                let v = ctr.next(abstract_id, pp.ilvl, num.start_at(num_id, pp.ilvl), restart);
                format_marker(lvl, v)
            }
        }
    }

    fn table(&self, tb: &Table) -> BoxNode {
        let mut table = BoxNode {
            kind: BoxKind::Block,
            display: DisplayKind::Table,
            formatting: FormattingContext::Table,
            style: Arc::new(table_style(&tb.props)),
            ..BoxNode::default()
        };
        let spans = row_spans(tb);
        for (ri, row) in tb.rows.iter().enumerate() {
            let mut row_box = BoxNode {
                kind: BoxKind::Block,
                display: DisplayKind::TableRow,
                formatting: FormattingContext::Table,
                style: Arc::new(ComputedStyle::initial()),
                ..BoxNode::default()
            };
            for (ci, cell) in row.cells.iter().enumerate() {
                if cell.v_merge == VMerge::Continue {
                    continue;
                }
                let mut cs = cell_style(&cell.props);
                if row.props.is_header {
                    cs.set_bold(true);
                }
                let mut cell_box = BoxNode {
                    kind: BoxKind::Block,
                    display: DisplayKind::TableCell,
                    formatting: FormattingContext::Block,
                    style: Arc::new(cs),
                    col_span: cell.grid_span.clamp(1, MAX_GRID_SPAN),
                    row_span: spans.get(&(ri, ci)).copied().unwrap_or(0),
                    ..BoxNode::default()
                };
                cell_box.children = self.blocks(&cell.blocks, &mut ListCounter::default());
                row_box.children.push(cell_box);
            }
            table.children.push(row_box);
        }
        table
    }
}

/// Puts the top container of the stack in the last item of its parent (or
/// in the parent when it has no items).
fn close_level(stack: &mut Vec<BoxNode>) {
    let Some(sub) = stack.pop() else { return };
    let Some(parent) = stack.last_mut() else {
        return;
    };
    match parent.children.last_mut() {
        Some(last) => nest_block(last, sub),
        None => parent.children.push(sub),
    }
}

/// Puts a block at the end of a box. A paragraph is an inline formatting
/// context, so its inline content first goes in an anonymous block and the
/// paragraph becomes a block formatting context (CSS 2.1 9.2.1.1). The
/// layout skips a block in an inline context, so without this the nested
/// levels of a list are not drawn.
fn nest_block(b: &mut BoxNode, block: BoxNode) {
    if b.formatting == FormattingContext::Inline {
        let inline = std::mem::take(&mut b.children);
        if !inline.is_empty() {
            b.children.push(BoxNode {
                kind: BoxKind::AnonBlock,
                display: DisplayKind::Block,
                formatting: FormattingContext::Inline,
                style: Arc::new(anonymous_block_style(&b.style)),
                children: inline,
                ..BoxNode::default()
            });
        }
        b.formatting = FormattingContext::Block;
    }
    b.children.push(block);
}

/// The style of an anonymous block in a paragraph: the zero style of an
/// anonymous box, with the properties of the paragraph that it inherits and
/// that the layout reads from the block itself (the hanging indent of a
/// list item, the minimum line height). The layout takes the alignment and
/// the line height from the first text.
fn anonymous_block_style(p: &ComputedStyle) -> ComputedStyle {
    ComputedStyle {
        text_align: p.text_align.clone(),
        text_indent: p.text_indent,
        line_height_min: p.line_height_min,
        ..ComputedStyle::default()
    }
}

/// The marker text of a list item: the value in the style of the level, put in the
/// first `%N` of the level text.
fn format_marker(lvl: &NumLevel, value: i64) -> String {
    let style = match lvl.format {
        NumFmt::LowerRoman => "lower-roman",
        NumFmt::UpperRoman => "upper-roman",
        NumFmt::LowerLetter => "lower-alpha",
        NumFmt::UpperLetter => "upper-alpha",
        _ => "decimal",
    };
    let num = format_counter(value, style);
    let b = lvl.text.as_bytes();
    let at = (0..b.len().saturating_sub(1)).find(|&i| b[i] == b'%' && b[i + 1].is_ascii_digit());
    match at {
        Some(i) => format!("{}{num}{} ", &lvl.text[..i], &lvl.text[i + 2..]),
        None => format!("{num}. "),
    }
}

/// The row span of each cell that starts a vertical merge, by (row, cell).
/// A cell of the column with no `vMerge` ends the merge, so a later
/// `continue` cell does not extend a merge above an unmerged cell.
fn row_spans(tb: &Table) -> HashMap<(usize, usize), i64> {
    let mut spans = HashMap::new();
    let mut active: HashMap<i64, (usize, usize)> = HashMap::new();
    for (ri, row) in tb.rows.iter().enumerate() {
        let mut col: i64 = 0;
        for (ci, cell) in row.cells.iter().enumerate() {
            match cell.v_merge {
                VMerge::Restart => {
                    active.insert(col, (ri, ci));
                    spans.insert((ri, ci), 1);
                }
                VMerge::Continue => {
                    if let Some(k) = active.get(&col) {
                        *spans.entry(*k).or_insert(0) += 1;
                    }
                }
                VMerge::None => {
                    active.remove(&col);
                }
            }
            // A cell after a column past `i64::MAX` has no grid column, so it
            // takes no part in a merge.
            let Some(next) = col.checked_add(cell.grid_span.max(1)) else {
                break;
            };
            col = next;
        }
    }
    spans
}

fn apply_edge(width: &mut Length, style: &mut omnidoc_css::Text, color: &mut Rgba8, e: &Border) {
    if e.none || e.size_eighth_pt == 0 {
        return;
    }
    *width = pt(e.size_eighth_pt as f64 / 8.0);
    *style = "solid".into();
    if let Some(c) = e.color {
        *color = rgba(c);
    }
}

fn apply_borders(cs: &mut ComputedStyle, b: &BoxBorders) {
    apply_edge(
        &mut cs.border_top_width,
        &mut cs.border_top_style,
        &mut cs.border_top_color,
        &b.top,
    );
    apply_edge(
        &mut cs.border_bottom_width,
        &mut cs.border_bottom_style,
        &mut cs.border_bottom_color,
        &b.bottom,
    );
    apply_edge(
        &mut cs.border_left_width,
        &mut cs.border_left_style,
        &mut cs.border_left_color,
        &b.left,
    );
    apply_edge(
        &mut cs.border_right_width,
        &mut cs.border_right_style,
        &mut cs.border_right_color,
        &b.right,
    );
}

fn table_style(p: &TableProps) -> ComputedStyle {
    let mut cs = ComputedStyle::initial();
    cs.display = "table".into();
    cs.border_collapse = "collapse".into();
    match p.width {
        Some(TableWidth::Dxa(w)) if w.0 > 0 => cs.width = pt(w.points()),
        // A `pct` width is in fiftieths of a percent.
        Some(TableWidth::Pct(w)) if w > 0 => {
            cs.width = Length::new(w as f64 / 50.0, LengthUnit::Percent);
        }
        _ => {}
    }
    apply_borders(&mut cs, &p.borders);
    if let Some(c) = p.shading {
        cs.background_color = rgba(c);
    }
    cs
}

fn cell_style(p: &CellProps) -> ComputedStyle {
    let mut cs = ComputedStyle::initial();
    cs.display = "table-cell".into();
    if let Some(w) = p.width_dxa.filter(|w| w.0 > 0) {
        cs.width = pt(w.points());
    }
    cs.vertical_align = match p.v_align {
        CellVAlign::Center => "middle",
        CellVAlign::Bottom => "bottom",
        CellVAlign::Top => "top",
    }
    .into();
    apply_borders(&mut cs, &p.borders);
    if let Some(c) = p.shading {
        cs.background_color = rgba(c);
    }
    cs
}

/// The boxes of a document: a root for each page layout, and what the
/// pages and the writers add to them for the notes.
pub(crate) struct Lowered<'a> {
    /// The properties and the root of each group of sections that share a
    /// page layout.
    pub(crate) sections: Vec<(&'a SectionProps, BoxNode)>,
    /// The separator above the footnotes of a page, and the one above the
    /// rest of a note from the page before.
    pub(crate) foot_separator: BoxNode,
    pub(crate) foot_continuation: BoxNode,
    /// The footnotes at the foot of the pages, in order, for the writers.
    pub(crate) foot_list: Vec<BoxNode>,
    /// The count of the boxes at the end of the body of the last root that
    /// are notes and comments: the writers put `foot_list` before them.
    pub(crate) end_len: usize,
}

/// A paragraph's section properties end the section containing that
/// paragraph. The break type on the *following* section says how it starts.
/// The notes that are not at the foot of a page are at the end of their
/// section or of the document, then the comments.
pub(crate) fn lower_sections<'a>(doc: &'a Docx, r: &Resolver<'_>) -> Lowered<'a> {
    let set = NoteSet::new(doc);
    let lw = Lower {
        r,
        num: doc.numbering.as_ref(),
        rels: Some(&doc.rels),
        story: Story::Body,
        marks: Some(&set),
    };
    let ends = notes::section_ends(doc);
    let last = ends.len().saturating_sub(1);
    let mut ctr = ListCounter::default();
    let mut groups: Vec<(&SectionProps, BoxNode)> = Vec::new();
    let mut start = 0;
    let mut end_len = 0;
    for (k, (end, section)) in ends.into_iter().enumerate() {
        let mut blocks = lw.blocks(&doc.body[start..end], &mut ctr);
        let end_matter = lw.end_matter(&set, k, k == last);
        end_len = end_matter.len();
        blocks.extend(end_matter);
        start = end;
        if let Some((prev, root)) = groups.last_mut() {
            if matches!(section.break_type.as_str(), "continuous" | "nextColumn")
                && section.page_w == prev.page_w
                && section.page_h == prev.page_h
            {
                root.children[0].children.extend(blocks);
                continue;
            }
        }
        let mut body = block_box(block_style(), FormattingContext::Block);
        body.children = blocks;
        let mut root = block_box(block_style(), FormattingContext::Block);
        root.children.push(body);
        groups.push((section, root));
    }
    Lowered {
        sections: groups,
        foot_separator: lw.note_separator(NoteKind::Foot, false),
        foot_continuation: lw.note_separator(NoteKind::Foot, true),
        foot_list: lw.foot_list(&set),
        end_len,
    }
}

/// The default header and footer of the section, as
/// running elements.
pub(crate) fn lower_running(
    doc: &Docx,
    r: &Resolver<'_>,
    header: &str,
    footer: &str,
) -> BTreeMap<String, BoxNode> {
    let running = |hf: &HeaderFooter, story: Story| {
        let lw = Lower {
            r,
            num: doc.numbering.as_ref(),
            rels: None,
            story,
            marks: None,
        };
        let mut b = block_box(ComputedStyle::initial(), FormattingContext::Block);
        b.children = lw.blocks(&hf.blocks, &mut ListCounter::default());
        b
    };
    let mut out = BTreeMap::new();
    if let Some(hf) = doc.headers.get(header) {
        let story = Story::Header(header.to_string());
        out.insert(RUNNING_HEADER.to_string(), running(hf, story));
    }
    if let Some(hf) = doc.footers.get(footer) {
        let story = Story::Footer(footer.to_string());
        out.insert(RUNNING_FOOTER.to_string(), running(hf, story));
    }
    out
}

/// The relationships of each part that has blocks: the main part, the
/// headers, the footers, the notes and the comments.
fn part_rels(doc: &Docx) -> Vec<(Story, &Rels)> {
    let mut parts = vec![(Story::Body, &doc.rels)];
    for (id, hf) in &doc.headers {
        parts.push((Story::Header(id.clone()), &hf.rels));
    }
    for (id, hf) in &doc.footers {
        parts.push((Story::Footer(id.clone()), &hf.rels));
    }
    if let Some(n) = &doc.footnotes {
        parts.push((Story::Footnotes, &n.rels));
    }
    if let Some(n) = &doc.endnotes {
        parts.push((Story::Endnotes, &n.rels));
    }
    parts.push((Story::Comments, &doc.comment_rels));
    parts
}

/// The media of each internal relationship of each part, by its
/// [`media_key`]. A key of the main part that is not an XML id (only a
/// crafted file has one) can be equal to a key of another part; the first
/// part in [`part_rels`] keeps it.
pub(crate) fn media_loader(doc: &Docx) -> MapLoader {
    let mut m = HashMap::new();
    for (story, rels) in part_rels(doc) {
        for (id, rel) in rels.iter().filter(|(_, r)| !r.external) {
            if let Some(data) = doc.media.get(&rel.target) {
                m.entry(media_key(&story, id)).or_insert_with(|| Resource {
                    data: data.clone(),
                    content_type: String::new(),
                });
            }
        }
    }
    MapLoader(m)
}

/// An `@page` rule with the size and the margins of the
/// section, and the running header and footer. Points are written as px,
/// which the layout reads as the same unit.
pub(crate) fn page_sheet(s: &SectionProps, header: bool, footer: bool) -> Stylesheet {
    let px = |t: Twips| format!("{}px", t.points());
    let mut boxes = String::new();
    if header {
        boxes.push_str(&format!(
            " @top-center {{ content: element({RUNNING_HEADER}) }}"
        ));
    }
    if footer {
        boxes.push_str(&format!(
            " @bottom-center {{ content: element({RUNNING_FOOTER}) }}"
        ));
    }
    Stylesheet::parse(&format!(
        "@page {{ size: {} {}; margin: {} {} {} {}{boxes} }}",
        px(s.page_w),
        px(s.page_h),
        px(s.margin_top),
        px(s.margin_right),
        px(s.margin_bottom),
        px(s.margin_left),
    ))
}

#[cfg(test)]
#[path = "docx_notes_tests.rs"]
mod notes_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use omnidoc_docx::{TableCell, TableRow};

    /// The `src` of each image box in `boxes`.
    fn image_srcs(boxes: &[BoxNode], out: &mut Vec<String>) {
        for b in boxes {
            if let Some(src) = b.replaced.as_ref().and_then(|c| c.attrs.get("src")) {
                out.push(src.clone());
            }
            image_srcs(&b.children, out);
        }
    }

    fn image_paragraph(rel_id: String) -> Block {
        Block::Paragraph(Paragraph {
            content: vec![ParaChild::Drawing(Drawing {
                rel_id,
                ..Drawing::default()
            })],
            ..Paragraph::default()
        })
    }

    // An image in a footnote, an endnote or a comment names an id of the
    // relationships of its own part. The id that the main part also has
    // loads the media of the note or comment part, not that of the main
    // part.
    #[test]
    fn the_images_of_notes_and_comments_load_by_their_own_part() {
        use omnidoc_docx::{Comment, Notes};
        use omnidoc_resource::ResourceLoader;
        let mut doc = Docx::default();
        let body_id = doc.add_image("body.png", b"body".to_vec());
        doc.footnotes = Some(Notes::default());
        doc.endnotes = Some(Notes::default());
        doc.comments = Some(BTreeMap::new());
        for (story, name) in [
            (Story::Footnotes, "footnote.png"),
            (Story::Endnotes, "endnote.png"),
            (Story::Comments, "comment.png"),
        ] {
            let id = doc
                .add_image_in(&story, name, name.as_bytes().to_vec())
                .unwrap();
            assert_eq!(id, body_id);
            let para = vec![image_paragraph(id)];
            match story {
                Story::Footnotes => {
                    doc.footnotes.as_mut().unwrap().by_id.insert(1, para);
                }
                Story::Endnotes => {
                    doc.endnotes.as_mut().unwrap().by_id.insert(1, para);
                }
                _ => {
                    let c = Comment {
                        body: para,
                        ..Comment::default()
                    };
                    doc.comments.as_mut().unwrap().insert(0, c);
                }
            }
        }
        let r = Resolver::new(&doc);
        let loader = media_loader(&doc);
        let parts = [
            (Story::Footnotes, &doc.footnotes.as_ref().unwrap().by_id[&1]),
            (Story::Endnotes, &doc.endnotes.as_ref().unwrap().by_id[&1]),
            (Story::Comments, &doc.comments.as_ref().unwrap()[&0].body),
        ];
        let wants: [&[u8]; 3] = [b"footnote.png", b"endnote.png", b"comment.png"];
        for ((story, blocks), want) in parts.into_iter().zip(wants) {
            let lw = Lower {
                r: &r,
                num: doc.numbering.as_ref(),
                rels: None,
                story: story.clone(),
                marks: None,
            };
            let mut srcs = Vec::new();
            image_srcs(&lw.blocks(blocks, &mut ListCounter::default()), &mut srcs);
            assert_eq!(srcs.len(), 1, "{story:?}");
            let got = loader.load(&srcs[0]).map(|res| res.data);
            assert_eq!(got.ok().as_deref(), Some(want), "{story:?}");
        }
    }

    // A list number at the largest value stays there; it does not wrap to
    // a negative number.
    #[test]
    fn list_counter_does_not_wrap() {
        let mut c = ListCounter::default();
        assert_eq!(c.next(1, 0, i64::MAX - 1, false), i64::MAX - 1);
        assert_eq!(c.next(1, 0, 0, false), i64::MAX);
        assert_eq!(c.next(1, 0, 0, false), i64::MAX);
    }

    // A grid span that takes the column past `i64::MAX` ends the row for the
    // merge: the cells after it do not wrap to column 0 and extend a merge
    // there.
    #[test]
    fn grid_span_past_the_limit_does_not_wrap() {
        let cell = |grid_span, v_merge| TableCell {
            grid_span,
            v_merge,
            ..TableCell::default()
        };
        let row = |cells| TableRow {
            cells,
            ..TableRow::default()
        };
        let tb = Table {
            rows: vec![
                row(vec![cell(1, VMerge::Restart)]),
                row(vec![
                    cell(i64::MAX, VMerge::None),
                    cell(1, VMerge::None),
                    cell(1, VMerge::Continue),
                ]),
            ],
            ..Table::default()
        };
        assert_eq!(row_spans(&tb).get(&(0, 0)), Some(&1));
    }
}
