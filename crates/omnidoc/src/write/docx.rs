//! The box tree as a WordprocessingML package.
//!
//! The walk builds an [`omnidoc_docx::Document`] and writes it with
//! [`omnidoc_docx::Document::to_bytes`], so the crate has one package
//! writer. Each mapping is one that the DOCX reader of this crate reads
//! back: the heading level is the style `HeadingN`, a quote the style
//! `Quote`, a code block the style `CodeBlock`, emphasis direct run
//! properties, and a link an external relationship.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::io::Write;

use omnidoc_css::{Length, LengthUnit, Text};
use omnidoc_docx as docx;
use omnidoc_layout_css::{BoxNode, DisplayKind, ReplacedContent};
use omnidoc_render::Rgba8;
use omnidoc_resource::{load_data_url, ResourceLoader};

use super::boxwalk::{
    build_occupancy_grid, container_is_ordered, has_inline_content, is_block_container,
    is_list_container, is_paragraph, leading_checkbox, paragraph_runs, raw_text, strip_marker_runs,
    StyledRun,
};
use super::imageconv::{decode_config, transcode_to_png};
use crate::error::Repr;
use crate::{Document, Error, Format};
use omnidoc_render::ErrorChain;

/// The page settings of the DOCX writer.
#[derive(Clone, Default)]
pub struct DocxOptions {
    /// The page size in points; US Letter (612×792) for a value that is
    /// `None` (or not above 0).
    pub page_width_pt: Option<f64>,
    pub page_height_pt: Option<f64>,
    /// The margin on all sides in points; 72 if `None`; a negative value
    /// is 0.
    pub margin_pt: Option<f64>,
}

impl Document {
    /// Writes the structure of the document (headings,
    /// paragraphs, emphasis, links, lists, quotes, code, tables, images) as
    /// a .docx package, not its layout.
    pub fn write_docx(&self, out: &mut dyn Write, opts: &DocxOptions) -> Result<(), Error> {
        let _span = tracing::info_span!("omnidoc.write", to = "docx").entered();
        let root = self.structure_root(Format::Docx)?;
        let data = self.docx_package(root, opts)?;
        out.write_all(&data).map_err(|source| {
            Repr::Output {
                format: Format::Docx,
                source,
            }
            .into()
        })
    }

    fn docx_package(&self, root: &BoxNode, opts: &DocxOptions) -> Result<Vec<u8>, Error> {
        let mut w = Writer {
            opts,
            loader: self.source_loader(),
            state: RefCell::new(State {
                doc: docx::Document {
                    styles: Some(docx::default_styles()),
                    ..docx::Document::default()
                },
                pending: VecDeque::new(),
                media: HashMap::new(),
            }),
            ordered_lists: 0,
        };
        let mut body = Vec::new();
        w.block(root, &mut body);
        let mut doc = w.state.into_inner().doc;
        doc.body = body;
        doc.numbering = Some(build_numbering(w.ordered_lists));
        doc.section = section_props(opts);
        doc.to_bytes().map_err(|e| Repr::DocxWrite(e).into())
    }
}

/// 9525 EMU in a CSS pixel (96 dpi).
const EMU_PER_PX: i64 = 9525;

/// The literal of a run for each queued child of an image.
const PENDING_MARKER: &str = "\0";

/// All bullet lists share one numbering instance; each ordered list has its
/// own, so that its numbers start again.
const BULLET_NUM_ID: i64 = 1;

/// The font of inline code and code blocks.
const MONO: &str = "Courier New";

/// The part that the image callback changes during a walk of the runs.
struct State {
    doc: docx::Document,
    /// The children (drawings, alt text runs) of the image callback in walk
    /// order; each literal marker run takes the first.
    pending: VecDeque<docx::ParaChild>,
    /// The embedded images by `src`: the relationship and the pixel size.
    media: HashMap<String, (String, u32, u32)>,
}

struct Writer<'a> {
    opts: &'a DocxOptions,
    loader: Option<&'a dyn ResourceLoader>,
    state: RefCell<State>,
    ordered_lists: i64,
}

/// Points to twentieths of a point, rounded.
fn twips(pt: f64) -> docx::Twips {
    docx::Twips((pt * 20.0).round() as i64)
}

fn margin_of(opts: &DocxOptions) -> f64 {
    opts.margin_pt
        .map_or(72.0, |m| if m < 0.0 { 0.0 } else { m })
}

/// A page size that is set and above 0, else `default`.
fn size_or(v: Option<f64>, default: f64) -> f64 {
    v.filter(|&v| v > 0.0).unwrap_or(default)
}

/// The page of the options in twips.
fn section_props(opts: &DocxOptions) -> docx::SectionProps {
    let m = twips(margin_of(opts));
    docx::SectionProps {
        page_w: twips(size_or(opts.page_width_pt, 612.0)),
        page_h: twips(size_or(opts.page_height_pt, 792.0)),
        margin_top: m,
        margin_bottom: m,
        margin_left: m,
        margin_right: m,
        header: docx::Twips(720),
        footer: docx::Twips(720),
        ..docx::SectionProps::default()
    }
}

fn color(c: Rgba8) -> docx::Color {
    docx::Color {
        r: c.r,
        g: c.g,
        b: c.b,
    }
}

impl Writer<'_> {
    fn block(&mut self, b: &BoxNode, out: &mut Vec<docx::Block>) {
        if let Some(lvl) = b.heading_level() {
            self.append_paragraph(out, b, &format!("Heading{lvl}"));
        } else if b.sem_tag == "blockquote" {
            self.blockquote(b, out);
        } else if b.sem_tag == "pre" {
            code_block(b, out);
        } else if b.sem_tag == "hr" {
            out.push(docx::Block::Paragraph(docx::Paragraph {
                props: docx::ParagraphProps {
                    style_id: "HorizontalRule".into(),
                    ..Default::default()
                },
                content: Vec::new(),
                kept: None,
            }));
        } else if b.display == DisplayKind::Table {
            self.table(b, out);
        } else if is_list_container(b) {
            self.list(&b.children, out);
        } else if b.display == DisplayKind::ListItem {
            // A list item outside a list: a list of one item.
            self.list(std::slice::from_ref(b), out);
        } else if is_paragraph(b) {
            self.append_paragraph(out, b, "");
        } else {
            self.children(b, out);
        }
    }

    fn children(&mut self, b: &BoxNode, out: &mut Vec<docx::Block>) {
        for c in &b.children {
            self.block(c, out);
        }
    }

    /// The paragraphs of the quote with the Quote style. Other blocks in the
    /// quote keep their own form, without the quote.
    fn blockquote(&mut self, b: &BoxNode, out: &mut Vec<docx::Block>) {
        if has_inline_content(b) {
            self.append_paragraph(out, b, "Quote");
            return;
        }
        for c in &b.children {
            if is_block_container(c)
                && has_inline_content(c)
                && (c.sem_tag.is_empty() || c.sem_tag == "p")
                && c.heading_lvl.is_none()
            {
                self.append_paragraph(out, c, "Quote");
                continue;
            }
            crate::warn(
                "docxwrite: non-paragraph content inside a blockquote keeps its own construct",
            );
            self.block(c, out);
        }
    }

    fn inline_runs_of(&self, b: &BoxNode, keep: &dyn Fn(&BoxNode) -> bool) -> Vec<StyledRun> {
        paragraph_runs(b, &|r: &ReplacedContent| self.image_run(r), keep)
    }

    /// Adds one paragraph of the inline content of `b`, if
    /// it is not empty.
    fn append_paragraph(&mut self, out: &mut Vec<docx::Block>, b: &BoxNode, style: &str) {
        let runs = self.inline_runs_of(b, &|_| true);
        if let Some(p) = self.build_paragraph(&runs, style, None, justify_of(&b.style.text_align)) {
            out.push(docx::Block::Paragraph(p));
        }
    }

    /// The paragraph of the runs, with its style and alignment. With no
    /// content, a paragraph is made only when
    /// it has a style (a rule or an empty quote line has a meaning).
    fn build_paragraph(
        &self,
        runs: &[StyledRun],
        style: &str,
        num: Option<(i64, i64)>,
        justify: Option<docx::Justify>,
    ) -> Option<docx::Paragraph> {
        let content = self.para_children(runs);
        if content.is_empty() && style.is_empty() {
            return None;
        }
        let mut props = docx::ParagraphProps {
            style_id: style.into(),
            justify,
            ..Default::default()
        };
        if let Some((num_id, ilvl)) = num {
            props.num_id = Some(num_id);
            props.ilvl = ilvl;
        }
        Some(docx::Paragraph {
            props,
            content,
            kept: None,
        })
    }

    /// The runs as model children; the runs with one
    /// link target are in one hyperlink. An image in a link goes beside the
    /// link (a hyperlink of the model holds runs only).
    fn para_children(&self, runs: &[StyledRun]) -> Vec<docx::ParaChild> {
        let mut out = Vec::new();
        let mut link: Option<docx::Hyperlink> = None;
        let flush = |link: &mut Option<docx::Hyperlink>, out: &mut Vec<docx::ParaChild>| {
            if let Some(l) = link.take().filter(|l| !l.runs.is_empty()) {
                out.push(docx::ParaChild::Hyperlink(l));
            }
        };
        let new_link = |href: &str| docx::Hyperlink {
            target: href.into(),
            ..Default::default()
        };
        for r in runs {
            let href = &r.state.href;
            if link.as_ref().is_some_and(|l| l.target != *href) {
                flush(&mut link, &mut out);
            }
            if !href.is_empty() && link.is_none() {
                link = Some(new_link(href));
            }
            if !r.literal.is_empty() {
                let child = self
                    .state
                    .borrow_mut()
                    .pending
                    .pop_front()
                    .expect("a queued child for each marker");
                match (link.as_mut(), child) {
                    // Alt text in a link is text of the link.
                    (Some(l), docx::ParaChild::Run(run)) => l.runs.push(run),
                    (Some(_), child) => {
                        crate::warn("docxwrite: image inside a hyperlink keeps the image but not the link target");
                        flush(&mut link, &mut out);
                        out.push(child);
                        link = Some(new_link(href));
                    }
                    (None, child) => out.push(child),
                }
                continue;
            }
            let run = docx_run(r);
            match link.as_mut() {
                Some(l) => l.runs.push(run),
                None => out.push(docx::ParaChild::Run(run)),
            }
        }
        flush(&mut link, &mut out);
        out
    }

    /// The image as a media part and a queued inline
    /// drawing, or its alt text if it cannot be embedded. The result is the
    /// marker of the queued child, or "" for nothing.
    fn image_run(&self, rc: &ReplacedContent) -> String {
        if rc.tag != "img" {
            return String::new();
        }
        let attr = |k: &str| rc.attrs.get(k).map_or("", String::as_str);
        let (src, alt) = (rc.src().unwrap_or(""), attr("alt"));
        let keep_alt = || {
            if alt.is_empty() {
                return String::new();
            }
            self.state
                .borrow_mut()
                .pending
                .push_back(docx::ParaChild::Run(docx::Run {
                    content: docx::RunContent::Text(alt.into()),
                    ..Default::default()
                }));
            PENDING_MARKER.to_string()
        };
        let fail = |msg: String| {
            crate::warn(&format!("docxwrite: {msg}; keeping alt text"));
            keep_alt()
        };
        if src.is_empty() {
            // A lazy src that could not be made was logged where it failed.
            if rc.lazy_src.is_some() {
                return keep_alt();
            }
            return fail("image with no src".into());
        }
        // A data: URL needs no loader (rule docx-data-uri).
        let is_data = src.starts_with("data:");
        if self.loader.is_none() && !is_data {
            return fail(format!("no resource loader to fetch image {src:?}"));
        }
        let known = self.state.borrow().media.get(src).cloned();
        let (rel_id, px_w, px_h) = match known {
            Some(m) => m,
            None => {
                let loaded = match self.loader {
                    Some(loader) => loader.load(src),
                    None => load_data_url(src),
                };
                let data = match loaded {
                    Ok(r) => r.data,
                    Err(e) => return fail(format!("fetching image {src:?}: {}", ErrorChain(&e))),
                };
                let cfg = match decode_config(&data) {
                    Ok(cfg) => cfg,
                    Err(e) => return fail(format!("decoding image {src:?}: {}", ErrorChain(&e))),
                };
                let (ext, data, cfg) = match cfg.format {
                    f @ ("png" | "jpeg" | "gif") => (f, data, cfg),
                    // The package cannot hold the format (HEIC, WebP): a
                    // PNG of the image.
                    format => match transcode_to_png(&data) {
                        Ok((png, cfg)) => ("png", png, cfg),
                        Err(_) => {
                            return fail(format!("image {src:?} has unsupported format {format:?}"))
                        }
                    },
                };
                let mut st = self.state.borrow_mut();
                let name = format!("image{}.{ext}", st.media.len() + 1);
                let m = (st.doc.add_image(&name, data), cfg.width, cfg.height);
                st.media.insert(src.into(), m.clone());
                m
            }
        };
        // The width and height attributes (CSS pixels), else the size of the
        // image.
        let px = |k: &str, natural: u32| match attr(k).parse::<i64>() {
            Ok(v) if v > 0 => v,
            _ => i64::from(natural),
        };
        let (mut w, mut h) = (px("width", px_w), px("height", px_h));
        if w <= 0 || h <= 0 {
            (w, h) = (1, 1);
        }
        self.state
            .borrow_mut()
            .pending
            .push_back(docx::ParaChild::Drawing(docx::Drawing {
                rel_id,
                // A product past i64 saturates (rule fixed/huge-image-size).
                width_emu: w.saturating_mul(EMU_PER_PX),
                height_emu: h.saturating_mul(EMU_PER_PX),
                description: alt.into(),
                ..Default::default()
            }));
        PENDING_MARKER.to_string()
    }

    fn list(&mut self, items: &[BoxNode], out: &mut Vec<docx::Block>) {
        let mut id = BULLET_NUM_ID;
        if container_is_ordered(items) {
            self.ordered_lists += 1;
            id = BULLET_NUM_ID + self.ordered_lists;
        }
        self.list_items(items, 0, id, out);
    }

    /// Each item is a ListParagraph with the numbering instance `id` at
    /// level `depth`; a nested list follows its item one level down. A child
    /// that is not an item is a block in its place, and the items after it
    /// keep the numbering (rule writer-list-siblings).
    fn list_items(&mut self, items: &[BoxNode], depth: i64, id: i64, out: &mut Vec<docx::Block>) {
        for item in items {
            if item.display != DisplayKind::ListItem {
                self.block(item, out);
                continue;
            }
            let mut runs = self.inline_runs_of(item, &|c| !is_list_container(c));
            strip_marker_runs(&mut runs, item.marker.as_ref());
            // DOCX has no check box; a ballot box is the text.
            if let Some(checked) = leading_checkbox(item) {
                let tick = if checked { "☒ " } else { "☐ " };
                runs.insert(
                    0,
                    StyledRun {
                        text: tick.into(),
                        ..Default::default()
                    },
                );
            }
            if let Some(p) = self.build_paragraph(&runs, "ListParagraph", Some((id, depth)), None) {
                out.push(docx::Block::Paragraph(p));
            }
            for c in item.children.iter().filter(|c| is_list_container(c)) {
                let ordered = container_is_ordered(&c.children);
                let mut sub = id;
                if ordered != (id != BULLET_NUM_ID) {
                    if ordered {
                        self.ordered_lists += 1;
                        sub = BULLET_NUM_ID + self.ordered_lists;
                    } else {
                        sub = BULLET_NUM_ID;
                    }
                }
                self.list_items(&c.children, depth + 1, sub, out);
            }
        }
    }

    /// The table as a `w:tbl` with `gridSpan` for the column spans and
    /// `vMerge` for the row spans. The caption is a Caption paragraph above
    /// the table. The columns share the content width of the page.
    fn table(&mut self, b: &BoxNode, out: &mut Vec<docx::Block>) {
        if let Some(cap) = b
            .children
            .iter()
            .find(|c| c.display == DisplayKind::TableCaption)
        {
            self.append_paragraph(out, cap, "Caption");
        }
        let grid = build_occupancy_grid(b);
        if grid.cols == 0 || grid.slots.is_empty() {
            return;
        }
        let col_tw = docx::Twips(self.content_width_twips() / grid.cols as i64);
        let mut tbl = docx::Table {
            grid: vec![col_tw; grid.cols],
            props: docx::TableProps {
                layout_fixed: true,
                ..Default::default()
            },
            rows: Vec::new(),
            kept: None,
        };
        for (r, slots) in grid.slots.iter().enumerate() {
            let mut row = docx::TableRow {
                props: docx::RowProps {
                    is_header: grid.header_rows.get(r).copied().unwrap_or(false),
                    ..Default::default()
                },
                cells: Vec::new(),
                kept: None,
            };
            let mut c = 0;
            while c < grid.cols {
                let Some(idx) = slots[c] else {
                    // A gap of a short row: an empty cell.
                    row.cells.push(docx::TableCell::default());
                    c += 1;
                    continue;
                };
                let cell = &grid.cells[idx];
                let tc = self.table_cell(cell.cell, cell.row_span, cell.col_span, cell.row == r);
                row.cells.push(tc);
                c += cell.col_span;
            }
            tbl.rows.push(row);
        }
        out.push(docx::Block::Table(tbl));
    }

    /// The first row of a cell has its content (a restart
    /// when it spans rows); a row below is an empty continue.
    fn table_cell(
        &mut self,
        b: &BoxNode,
        row_span: usize,
        col_span: usize,
        origin: bool,
    ) -> docx::TableCell {
        let mut tc = docx::TableCell {
            grid_span: col_span as i64,
            ..Default::default()
        };
        if row_span > 1 {
            tc.v_merge = if origin {
                docx::VMerge::Restart
            } else {
                docx::VMerge::Continue
            };
        }
        tc.props.borders = cell_borders(b);
        let bg = b.style.background_color;
        if bg.a != 0 {
            tc.props.shading = Some(color(bg));
        }
        if !origin {
            return tc;
        }
        if has_inline_content(b) {
            self.append_paragraph(&mut tc.blocks, b, "");
        } else {
            self.children(b, &mut tc.blocks);
        }
        tc
    }

    /// The page width less the margins, in twips, at least 20.
    fn content_width_twips(&self) -> i64 {
        let page_w = size_or(self.opts.page_width_pt, 612.0);
        twips(page_w - 2.0 * margin_of(self.opts)).0.max(20)
    }
}

/// A text run with direct run properties; inline code also
/// has the CodeChar style, and a link the colour and underline of a link.
fn docx_run(r: &StyledRun) -> docx::Run {
    let st = &r.state;
    let on = |v: bool| v.then_some(true);
    let mut p = docx::RunProps {
        bold: on(st.bold),
        italic: on(st.italic),
        strike: on(st.strike),
        ..Default::default()
    };
    if st.code {
        p.style_id = "CodeChar".into();
        p.family = Some(MONO.into());
    }
    if !st.href.is_empty() {
        p.color = Some(docx::Color {
            r: 0x05,
            g: 0x63,
            b: 0xC1,
        });
        p.underline = Some(true);
    }
    docx::Run {
        props: p,
        content: docx::RunContent::Text(r.text.clone()),
        kept: None,
    }
}

/// One CodeBlock paragraph with a line break run between
/// the lines.
fn code_block(b: &BoxNode, out: &mut Vec<docx::Block>) {
    let text = raw_text(b);
    let text = text.trim_end_matches('\n');
    if text.is_empty() {
        return;
    }
    let mono = docx::RunProps {
        family: Some(MONO.into()),
        ..Default::default()
    };
    let mut content = Vec::new();
    for (i, line) in text.split('\n').enumerate() {
        if i > 0 {
            content.push(docx::ParaChild::Run(docx::Run {
                props: mono.clone(),
                content: docx::RunContent::Break(docx::BreakKind::Line),
                kept: None,
            }));
        }
        if !line.is_empty() {
            content.push(docx::ParaChild::Run(docx::Run {
                props: mono.clone(),
                content: docx::RunContent::Text(line.into()),
                kept: None,
            }));
        }
    }
    out.push(docx::Block::Paragraph(docx::Paragraph {
        props: docx::ParagraphProps {
            style_id: "CodeBlock".into(),
            ..Default::default()
        },
        content,
        kept: None,
    }));
}

/// The justification of `text-align`; `None` for the default (left).
fn justify_of(align: &Text) -> Option<docx::Justify> {
    match align.as_str() {
        "center" => Some(docx::Justify::Center),
        "right" => Some(docx::Justify::Right),
        "justify" => Some(docx::Justify::Both),
        _ => None,
    }
}

/// The borders of the cell in 1/8 point.
fn cell_borders(b: &BoxNode) -> docx::BoxBorders {
    let cs = &b.style;
    let edge = |width: &Length, col: Rgba8, style: &Text| {
        let width_pt = length_pt(width, cs.font_size_pt);
        let style = style.as_str();
        if width_pt <= 0.0 || matches!(style, "none" | "hidden" | "") {
            return docx::Border::default();
        }
        docx::Border {
            none: false,
            style: "single".into(),
            size_eighth_pt: (width_pt * 8.0 + 0.5) as i64,
            color: (col.a != 0).then(|| color(col)),
        }
    };
    docx::BoxBorders {
        top: edge(
            &cs.border_top_width,
            cs.border_top_color,
            &cs.border_top_style,
        ),
        left: edge(
            &cs.border_left_width,
            cs.border_left_color,
            &cs.border_left_style,
        ),
        bottom: edge(
            &cs.border_bottom_width,
            cs.border_bottom_color,
            &cs.border_bottom_style,
        ),
        right: edge(
            &cs.border_right_width,
            cs.border_right_color,
            &cs.border_right_style,
        ),
    }
}

/// A border width in points (a px is a pt here).
fn length_pt(l: &Length, font_size_pt: f64) -> f64 {
    match l.unit {
        LengthUnit::Px | LengthUnit::Pt => l.value,
        LengthUnit::Em => l.value * font_size_pt,
        _ => 0.0,
    }
}

/// The numbering part: abstract 0 is the bullets (•, ◦, ▪ by level),
/// abstract 1 is decimal; instance 1 is the bullets, and each ordered list
/// has an instance of its own that starts at 1.
fn build_numbering(ordered_lists: i64) -> docx::Numbering {
    const GLYPHS: [&str; 3] = ["•", "◦", "▪"];
    let mut bullet = BTreeMap::new();
    let mut decimal = BTreeMap::new();
    for lvl in 0..9i64 {
        let level = |format, text: String, start| docx::NumLevel {
            format,
            text,
            start,
            indent_left: Some(docx::Twips(720 * (lvl + 1))),
            hanging: Some(docx::Twips(360)),
        };
        bullet.insert(
            lvl,
            level(docx::NumFmt::Bullet, GLYPHS[lvl as usize % 3].into(), None),
        );
        decimal.insert(
            lvl,
            level(docx::NumFmt::Decimal, format!("%{}.", lvl + 1), Some(1)),
        );
    }
    let mut instances = BTreeMap::new();
    instances.insert(
        BULLET_NUM_ID,
        docx::NumInstance {
            abstract_id: Some(0),
            overrides: BTreeMap::new(),
        },
    );
    for i in 1..=ordered_lists {
        instances.insert(
            BULLET_NUM_ID + i,
            docx::NumInstance {
                abstract_id: Some(1),
                overrides: [(
                    0,
                    docx::LevelOverride {
                        start: Some(1),
                        level: None,
                    },
                )]
                .into(),
            },
        );
    }
    docx::Numbering {
        abstract_nums: [(0, bullet), (1, decimal)].into(),
        instances,
    }
}
