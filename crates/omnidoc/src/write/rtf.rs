//! The box tree as RTF.
//!
//! The block meaning is in the names of the styles (`heading N`, `Quote`,
//! `CodeBlock`, `HorizontalRule`), lists are `\ls`/`\ilvl` with a `\pntext`
//! marker, links are `HYPERLINK` fields, and images are `\pict` PNG or JPEG
//! data, so that the RTF reader of this crate reads the output back.

use std::fmt::Write as _;
use std::io::Write;

use omnidoc_layout_css::{BoxNode, DisplayKind, ReplacedContent};
use omnidoc_resource::{load_data_url, ResourceLoader};

use super::boxwalk::{
    build_occupancy_grid, cell_blocks, container_is_ordered, has_inline_content, inline_state_in,
    is_block_container, is_list_container, is_paragraph, leading_checkbox, paragraph_runs,
    paragraph_runs_in, raw_text, strip_marker_runs, InlineState, StyledRun,
};
use super::imageconv::{decode_config, transcode_to_png};
use crate::error::Repr;
use crate::{Document, Error, Format};
use omnidoc_render::ErrorChain;

/// The page settings of the RTF writer.
#[derive(Clone, Default)]
pub struct RtfOptions {
    /// The page size in points; US Letter (612×792) if one of them is
    /// `None` (or not above 0).
    pub page_width_pt: Option<f64>,
    pub page_height_pt: Option<f64>,
    /// The margin on all sides in points; 72 if `None`; a negative value
    /// is 0.
    pub margin_pt: Option<f64>,
}

impl Document {
    /// Writes as RTF the structure of the document (headings, paragraphs,
    /// emphasis, links, lists, quotes, code, tables, images), not its
    /// layout.
    pub fn write_rtf(&self, out: &mut dyn Write, opts: &RtfOptions) -> Result<(), Error> {
        let _span = tracing::info_span!("omnidoc.write", to = "rtf").entered();
        let root = self.structure_root(Format::Rtf)?;
        let mut w = Writer {
            opts,
            loader: self.source_loader(),
            body: String::new(),
            ordered_lists: 0,
        };
        w.block(root);
        out.write_all(w.document().as_bytes()).map_err(|source| {
            Repr::Output {
                format: Format::Rtf,
                source,
            }
            .into()
        })
    }
}

/// The paragraph styles that the reader maps back to blocks; the headings
/// are 1 to 6.
const STYLE_QUOTE: u32 = 15;
const STYLE_CODE_BLOCK: u32 = 16;
const STYLE_HORIZONTAL_RULE: u32 = 17;

/// All bullet lists share one list; each ordered list has its own, so that
/// two ordered lists stay apart.
const BULLET_LIST_ID: usize = 1;

/// Twips for each CSS pixel (96 dpi).
const TWIPS_PER_PX: i64 = 15;

struct Writer<'a> {
    opts: &'a RtfOptions,
    loader: Option<&'a dyn ResourceLoader>,
    body: String,
    ordered_lists: usize,
}

/// Points to twentieths of a point, rounded half up.
fn twips(pt: f64) -> i64 {
    (pt * 20.0 + 0.5) as i64
}

impl Writer<'_> {
    fn margin(&self) -> f64 {
        self.opts
            .margin_pt
            .map_or(72.0, |m| if m < 0.0 { 0.0 } else { m })
    }

    /// The file around the body.
    fn document(&self) -> String {
        let set = |v: Option<f64>| v.filter(|&v| v > 0.0);
        let (page_w, page_h) = set(self.opts.page_width_pt)
            .zip(set(self.opts.page_height_pt))
            .unwrap_or((612.0, 792.0));
        let m = twips(self.margin());
        let mut s = String::from("{\\rtf1\\ansi\\ansicpg1252\\deff0\\uc1\n");
        s.push_str("{\\fonttbl{\\f0\\froman Times New Roman;}{\\f1\\fmodern Courier New;}}\n");
        // Color 1 is the blue of a link.
        s.push_str("{\\colortbl ;\\red5\\green99\\blue193;}\n");
        s.push_str("{\\stylesheet{\\s0 Normal;}");
        for n in 1..=6 {
            let _ = write!(s, "{{\\s{n} heading {n};}}");
        }
        let _ = writeln!(
            s,
            "{{\\s{STYLE_QUOTE} Quote;}}{{\\s{STYLE_CODE_BLOCK} CodeBlock;}}{{\\s{STYLE_HORIZONTAL_RULE} HorizontalRule;}}}}"
        );
        let _ = writeln!(
            s,
            "\\paperw{}\\paperh{}\\margl{m}\\margr{m}\\margt{m}\\margb{m}",
            twips(page_w),
            twips(page_h)
        );
        s.push_str(&self.body);
        s.push_str("}\n");
        s
    }

    fn block(&mut self, b: &BoxNode) {
        if let Some(lvl) = b.heading_level() {
            self.heading(b, lvl);
        } else if b.sem_tag == "blockquote" {
            self.blockquote(b);
        } else if b.sem_tag == "pre" {
            self.code_block(b);
        } else if b.sem_tag == "hr" {
            let _ = writeln!(self.body, "{{\\pard\\s{STYLE_HORIZONTAL_RULE} \\par}}");
        } else if b.display == DisplayKind::Table {
            self.table(b);
        } else if is_list_container(b) {
            self.list(&b.children);
        } else if b.display == DisplayKind::ListItem {
            // A list item outside a list: a list of one item.
            self.list(std::slice::from_ref(b));
        } else if is_paragraph(b) {
            let runs = self.inline_runs(b);
            self.emit_paragraph(&runs, "", justify_of(b));
        } else {
            for c in &b.children {
                self.block(c);
            }
        }
    }

    /// The `heading N` style and `\outlinelevel`, with bold and a size, so
    /// that a reader with no style sheet also shows a heading.
    fn heading(&mut self, b: &BoxNode, lvl: u8) {
        // Half points, as the HTML defaults (h1 24pt to h6 8pt).
        const SIZES: [u32; 6] = [48, 36, 28, 24, 20, 16];
        let lvl = usize::from(lvl);
        let props = format!("\\s{lvl}\\outlinelevel{}\\b\\fs{}", lvl - 1, SIZES[lvl - 1]);
        let runs = self.inline_runs(b);
        self.emit_paragraph(&runs, &props, justify_of(b));
    }

    /// The paragraphs of the quote with the Quote style. Other blocks in the
    /// quote keep their own form, without the quote.
    fn blockquote(&mut self, b: &BoxNode) {
        let props = format!("\\s{STYLE_QUOTE}\\li720");
        if has_inline_content(b) {
            let runs = self.inline_runs(b);
            self.emit_paragraph(&runs, &props, justify_of(b));
            return;
        }
        for c in &b.children {
            if is_block_container(c)
                && has_inline_content(c)
                && (c.sem_tag.is_empty() || c.sem_tag == "p")
                && c.heading_lvl.is_none()
            {
                let runs = self.inline_runs(c);
                self.emit_paragraph(&runs, &props, justify_of(c));
                continue;
            }
            crate::warn(
                "rtfwrite: non-paragraph content inside a blockquote keeps its own construct",
            );
            self.block(c);
        }
    }

    /// One CodeBlock paragraph in the monospace font, with `\line` between
    /// the lines.
    fn code_block(&mut self, b: &BoxNode) {
        let text = raw_text(b);
        let text = text.trim_end_matches('\n');
        if !text.is_empty() {
            let _ = writeln!(
                self.body,
                "{{\\pard\\s{STYLE_CODE_BLOCK} {{\\f1 {}}}\\par}}",
                escape_rtf(text)
            );
        }
    }

    /// The runs of the inline content of `b` (see `paragraph_runs`).
    fn inline_runs(&self, b: &BoxNode) -> Vec<StyledRun> {
        self.inline_runs_of(b, &|_| true)
    }

    fn inline_runs_of(&self, b: &BoxNode, keep: &dyn Fn(&BoxNode) -> bool) -> Vec<StyledRun> {
        paragraph_runs(b, &|r: &ReplacedContent| self.image_run(r), keep)
    }

    /// `{\pard <props> <runs>\par}`. With no runs, only a paragraph with
    /// properties is written.
    fn emit_paragraph(&mut self, runs: &[StyledRun], props: &str, align: &str) {
        if runs.is_empty() && props.is_empty() {
            return;
        }
        let _ = write!(self.body, "{{\\pard{props}{align} ");
        self.write_runs(runs);
        self.body.push_str("\\par}\n");
    }

    /// The runs; the runs with one link target are in one `HYPERLINK`
    /// field.
    fn write_runs(&mut self, runs: &[StyledRun]) {
        let mut i = 0;
        while i < runs.len() {
            let href = &runs[i].state.href;
            if href.is_empty() {
                self.run(&runs[i]);
                i += 1;
                continue;
            }
            let n = runs[i..]
                .iter()
                .take_while(|r| r.state.href == *href)
                .count();
            let _ = write!(
                self.body,
                "{{\\field{{\\*\\fldinst{{HYPERLINK \"{}\"}}}}{{\\fldrslt {{\\cf1\\ul ",
                escape_rtf(href)
            );
            for r in &runs[i..i + n] {
                self.run(r);
            }
            self.body.push_str("}}}");
            i += n;
        }
    }

    fn run(&mut self, r: &StyledRun) {
        if !r.literal.is_empty() {
            self.body.push_str(&r.literal);
            return;
        }
        let st = &r.state;
        let flags: String = [
            (st.code, "\\f1"),
            (st.bold, "\\b"),
            (st.italic, "\\i"),
            (st.strike, "\\strike"),
        ]
        .iter()
        .filter(|(on, _)| *on)
        .map(|(_, f)| *f)
        .collect();
        let text = escape_rtf(&r.text);
        if flags.is_empty() {
            self.body.push_str(&text);
        } else {
            let _ = write!(self.body, "{{{flags} {text}}}");
        }
    }

    /// The image as a `\pict`, or its alt text if it cannot
    /// be embedded. RTF holds PNG and JPEG; other formats become PNG.
    fn image_run(&self, rc: &ReplacedContent) -> String {
        if rc.tag != "img" {
            return String::new();
        }
        let attr = |k: &str| rc.attrs.get(k).map_or("", String::as_str);
        let (src, alt) = (rc.src().unwrap_or(""), attr("alt"));
        let fail = |msg: String| {
            crate::warn(&format!("rtfwrite: {msg}; keeping alt text"));
            escape_rtf(alt)
        };
        if src.is_empty() {
            // A lazy src that could not be made was logged where it failed.
            if rc.lazy_src.is_some() {
                return escape_rtf(alt);
            }
            return fail("image with no src".into());
        }
        let loaded = if src.starts_with("data:") {
            load_data_url(src)
        } else if let Some(loader) = self.loader {
            loader.load(src)
        } else {
            return fail(format!("no resource loader to fetch image {src:?}"));
        };
        let data = match loaded {
            Ok(r) => r.data,
            Err(e) => return fail(format!("fetching image {src:?}: {}", ErrorChain(&e))),
        };
        let cfg = match decode_config(&data) {
            Ok(cfg) => cfg,
            Err(e) => return fail(format!("decoding image {src:?}: {}", ErrorChain(&e))),
        };
        let (blip, data, cfg) = match cfg.format {
            "png" => ("\\pngblip", data, cfg),
            "jpeg" => ("\\jpegblip", data, cfg),
            format => match transcode_to_png(&data) {
                Ok((png, cfg)) => ("\\pngblip", png, cfg),
                Err(_) => {
                    return fail(format!(
                        "image {src:?} has format {format:?} (RTF carries png/jpeg)"
                    ))
                }
            },
        };
        // The width and height attributes (CSS pixels), else the size of the
        // image.
        let px = |k: &str, natural: u32| match attr(k).parse::<i64>() {
            Ok(v) if v > 0 => v,
            _ => i64::from(natural),
        };
        let (mut w, mut h) = (px("width", cfg.width), px("height", cfg.height));
        if w <= 0 || h <= 0 {
            (w, h) = (1, 1);
        }
        let mut s = format!(
            "{{\\pict{blip}\\picwgoal{}\\pichgoal{} ",
            w.saturating_mul(TWIPS_PER_PX),
            h.saturating_mul(TWIPS_PER_PX)
        );
        for b in &data {
            let _ = write!(s, "{b:02x}");
        }
        s.push('}');
        s
    }

    fn list(&mut self, items: &[BoxNode]) {
        let mut id = BULLET_LIST_ID;
        if container_is_ordered(items) {
            self.ordered_lists += 1;
            id = BULLET_LIST_ID + self.ordered_lists;
        }
        self.list_items(items, 0, id);
    }

    /// Each item is a paragraph with `\ls`, `\ilvl` and a `\pntext`
    /// marker; a nested list follows its item one level down. A child that
    /// is not an item is a block in its place (rule writer-list-siblings).
    fn list_items(&mut self, items: &[BoxNode], depth: usize, id: usize) {
        for item in items {
            if item.display != DisplayKind::ListItem {
                self.block(item);
                continue;
            }
            let mut runs = self.inline_runs_of(item, &|c| !is_list_container(c));
            strip_marker_runs(&mut runs, item.marker.as_ref());
            // RTF has no check box; a ballot box is the text.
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
            let marker = if id == BULLET_LIST_ID {
                "\\bullet".to_string()
            } else {
                let m = item.marker.as_ref().map_or("", |m| m.text.trim());
                escape_rtf(if m.is_empty() { "1." } else { m })
            };
            let _ = write!(
                self.body,
                "{{\\pard{{\\pntext {marker}\\tab}}\\ilvl{depth}\\ls{id}\\li{}\\fi-360 ",
                720 * (depth + 1)
            );
            self.write_runs(&runs);
            self.body.push_str("\\par}\n");

            for c in item.children.iter().filter(|c| is_list_container(c)) {
                let ordered = container_is_ordered(&c.children);
                let mut sub = id;
                if ordered != (id != BULLET_LIST_ID) {
                    if ordered {
                        self.ordered_lists += 1;
                        sub = BULLET_LIST_ID + self.ordered_lists;
                    } else {
                        sub = BULLET_LIST_ID;
                    }
                }
                self.list_items(&c.children, depth + 1, sub);
            }
        }
    }

    /// The table as `\trowd`/`\cellx` rows; a spanned cell is written in each
    /// slot that it covers, and a header row has `\trhdr`. The caption is a
    /// bold paragraph above the table.
    fn table(&mut self, b: &BoxNode) {
        if let Some(cap) = b
            .children
            .iter()
            .find(|c| c.display == DisplayKind::TableCaption)
        {
            let mut runs = self.inline_runs(cap);
            for r in &mut runs {
                r.state.bold = true;
            }
            self.emit_paragraph(&runs, "", justify_of(cap));
        }
        let grid = build_occupancy_grid(b);
        if grid.cols == 0 || grid.slots.is_empty() {
            return;
        }
        let col_tw = self.content_width_twips() / grid.cols as i64;
        for (r, slots) in grid.slots.iter().enumerate() {
            self.body.push_str("\\trowd\\trgaph108");
            if grid.header_rows.get(r).copied().unwrap_or(false) {
                self.body.push_str("\\trhdr");
            }
            for c in 1..=grid.cols as i64 {
                let _ = write!(self.body, "\\cellx{}", col_tw * c);
            }
            self.body.push('\n');
            for slot in slots {
                match slot {
                    // A gap of a short row: an empty cell.
                    None => self.body.push_str("{\\intbl\\cell}"),
                    Some(idx) => {
                        self.body.push_str("{\\intbl ");
                        let runs = self.cell_runs(grid.cells[*idx].cell);
                        self.write_runs(&runs);
                        self.body.push_str("\\cell}");
                    }
                }
            }
            self.body.push_str("\\row\n");
        }
    }

    /// The runs of a cell; the blocks of a cell are separated by `\line`,
    /// as `<br>` in HTML (rule `rtf-cell-blocks`, `docs/port/PORTING.md`).
    /// The blocks in a wrapper are blocks of the cell (rule
    /// writer-cell-blocks).
    fn cell_runs(&self, cell: &BoxNode) -> Vec<StyledRun> {
        // Each block with the styling of the cell (a header row is bold).
        let st = inline_state_in(cell, InlineState::default());
        let image = |r: &ReplacedContent| self.image_run(r);
        let mut runs = Vec::new();
        for c in cell_blocks(cell) {
            let part = paragraph_runs_in(c, st.clone(), &image, &|_| true);
            if part.is_empty() {
                continue;
            }
            if !runs.is_empty() {
                runs.push(StyledRun {
                    literal: "\\line ".into(),
                    ..Default::default()
                });
            }
            runs.extend(part);
        }
        runs
    }

    /// The page width less the margins, in twips, at least 20.
    fn content_width_twips(&self) -> i64 {
        let page_w = self
            .opts
            .page_width_pt
            .filter(|&w| w > 0.0)
            .unwrap_or(612.0);
        twips(page_w - 2.0 * self.margin()).max(20)
    }
}

/// The RTF alignment control of `text-align`; none for left.
fn justify_of(b: &BoxNode) -> &'static str {
    match b.style.text_align.as_str() {
        "center" => "\\qc",
        "right" => "\\qr",
        "justify" => "\\qj",
        _ => "",
    }
}

/// The text with the syntax characters escaped, tab and newline as
/// control words, and other than ASCII as `\u` with a `?` fallback (UTF-16
/// pairs above the BMP).
fn escape_rtf(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut units = [0u16; 2];
    for c in s.chars() {
        match c {
            '\\' | '{' | '}' => {
                out.push('\\');
                out.push(c);
            }
            '\t' => out.push_str("\\tab "),
            '\n' => out.push_str("\\line "),
            c if c.is_ascii() => out.push(c),
            c => {
                for u in c.encode_utf16(&mut units) {
                    let _ = write!(out, "\\u{}?", *u as i16);
                }
            }
        }
    }
    out
}
