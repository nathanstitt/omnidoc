//! The box tree as GitHub-Flavored Markdown or plain text.
//!
//! Plain text has no Markdown syntax: a table cell is plain text, its
//! blocks joined by a space, and an image is its alt text with no escapes.

use std::io::Write;

use omnidoc_layout_css::{BoxNode, DisplayKind, ReplacedContent};

use super::boxwalk::{
    build_occupancy_grid, cell_blocks, coalesce, collapse_spaces, collect_runs_of,
    has_inline_content, is_list_container, is_ordered_marker, is_paragraph, leading_checkbox,
    raw_text, strip_marker_prefix, InlineState, StyledRun,
};
use super::images::ImageExporter;
use crate::error::Repr;
use crate::{Document, Error, Format};

/// The settings of the Markdown and plain text writer.
#[derive(Clone, Default)]
pub struct MarkdownOptions {
    /// Plain text: no heading hashes, emphasis markers or link URLs.
    pub plain: bool,
    /// When set, the output is cut to this many bytes at most, at a
    /// character boundary.
    pub max_bytes: Option<usize>,
    /// When set (and not empty), each `data:` image is written to a file in
    /// this directory, and the output refers to the file.
    pub image_dir: Option<String>,
    /// The prefix of the reference to a written image; the default is the
    /// last element of `image_dir`.
    pub image_ref: Option<String>,
}

impl Document {
    /// Writes the structure of the document as Markdown, or as plain text
    /// with `plain`.
    pub fn write_markdown(&self, out: &mut dyn Write, opts: &MarkdownOptions) -> Result<(), Error> {
        let format = if opts.plain {
            Format::Text
        } else {
            Format::Markdown
        };
        let _span = tracing::info_span!("omnidoc.write", to = format.as_str()).entered();
        let root = self.structure_root(format)?;
        let exporter = ImageExporter::new(opts.image_dir.as_deref(), opts.image_ref.as_deref());
        let image_src = |src: &str| {
            exporter
                .as_ref()
                .map_or_else(|| src.to_string(), |e| e.src(src))
        };
        let mut w = Writer {
            plain: opts.plain,
            image_src: &image_src,
            blocks: Vec::new(),
        };
        w.block(root, 0);
        let text = w.finish();
        let text = match opts.max_bytes {
            Some(max) => truncate(&text, max),
            None => &text,
        };
        out.write_all(text.as_bytes())
            .map_err(|source| Repr::Output { format, source }.into())
    }

    /// `write_markdown` with `plain`.
    pub fn write_text(&self, out: &mut dyn Write, opts: &MarkdownOptions) -> Result<(), Error> {
        let opts = MarkdownOptions {
            plain: true,
            ..opts.clone()
        };
        self.write_markdown(out, &opts)
    }
}

/// The first `max` bytes, back to a character
/// boundary.
fn truncate(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut cut = max;
    while !s.is_char_boundary(cut) {
        cut -= 1;
    }
    &s[..cut]
}

struct Writer<'a> {
    plain: bool,
    image_src: &'a dyn Fn(&str) -> String,
    /// Each a finished block; `finish` puts a blank line between two.
    blocks: Vec<String>,
}

impl<'a> Writer<'a> {
    fn sub(&self) -> Writer<'a> {
        Writer {
            plain: self.plain,
            image_src: self.image_src,
            blocks: Vec::new(),
        }
    }

    fn emit(&mut self, chunk: &str) {
        let chunk = chunk.trim_matches('\n');
        if !chunk.is_empty() {
            self.blocks.push(chunk.to_string());
        }
    }

    fn finish(&self) -> String {
        if self.blocks.is_empty() {
            return String::new();
        }
        self.blocks.join("\n\n") + "\n"
    }

    /// A block-level box; a box that is no construct is transparent.
    /// `depth` is the depth of list nesting.
    fn block(&mut self, b: &BoxNode, depth: usize) {
        if let Some(lvl) = b.heading_level() {
            self.heading(b, lvl);
        } else if b.sem_tag == "blockquote" {
            self.blockquote(b, depth);
        } else if b.sem_tag == "pre" {
            self.code_block(b);
        } else if b.sem_tag == "hr" {
            self.emit("---");
        } else if b.display == DisplayKind::Table {
            self.table(b);
        } else if is_list_container(b) {
            self.list(&b.children, depth);
        } else if b.display == DisplayKind::ListItem {
            // A list item outside a list: a list of one item.
            self.list(std::slice::from_ref(b), depth);
        } else if is_paragraph(b) {
            self.paragraph(b);
        } else {
            self.children(b, depth);
        }
    }

    fn children(&mut self, b: &BoxNode, depth: usize) {
        for c in &b.children {
            self.block(c, depth);
        }
    }

    fn heading(&mut self, b: &BoxNode, lvl: u8) {
        // The hashes give the emphasis; the bold of the UA sheet is dropped.
        let text = self.inline(b, true, false);
        let text = text.trim();
        if text.is_empty() {
            return;
        }
        if self.plain {
            self.emit(text);
        } else {
            let hashes = "#".repeat(usize::from(lvl));
            self.emit(&format!("{hashes} {text}"));
        }
    }

    fn paragraph(&mut self, b: &BoxNode) {
        let text = self.inline(b, false, false);
        self.emit(text.trim());
    }

    fn blockquote(&mut self, b: &BoxNode, depth: usize) {
        let mut inner = self.sub();
        if has_inline_content(b) {
            inner.paragraph(b);
        } else {
            inner.children(b, depth);
        }
        let body = inner.finish();
        let body = body.trim_end_matches('\n');
        if body.is_empty() {
            return;
        }
        if self.plain {
            self.emit(body);
            return;
        }
        let quoted: Vec<String> = body
            .split('\n')
            .map(|l| {
                if l.is_empty() {
                    ">".into()
                } else {
                    format!("> {l}")
                }
            })
            .collect();
        self.emit(&quoted.join("\n"));
    }

    fn code_block(&mut self, b: &BoxNode) {
        let text = raw_text(b);
        let text = text.trim_end_matches('\n');
        if text.is_empty() {
            return;
        }
        if self.plain {
            self.emit(text);
        } else {
            self.emit(&format!("```\n{text}\n```"));
        }
    }

    /// The inline subtree as one line. `suppress_bold` drops
    /// the bold of a heading or a header cell; `without_lists` leaves out the
    /// nested lists of a list item.
    fn inline(&self, b: &BoxNode, suppress_bold: bool, without_lists: bool) -> String {
        let mut runs = Vec::new();
        let image = |r: &ReplacedContent| self.image_markup(r);
        let keep = |c: &BoxNode| !without_lists || !is_list_container(c);
        collect_runs_of(b, InlineState::default(), &image, &mut runs, &keep);
        let mut out = String::new();
        for mut r in coalesce(runs) {
            if suppress_bold {
                r.state.bold = false;
            }
            out.push_str(&self.render_run(&r));
        }
        collapse_spaces(&out)
    }

    /// `![alt](src)`, or nothing with no `src`. In plain
    /// text, the alt text.
    fn image_markup(&self, r: &ReplacedContent) -> String {
        let attr = |k: &str| r.attrs.get(k).map_or("", String::as_str);
        // Plain text writes no image, so it does not make (decode) a lazy
        // `src`, nor write an image file.
        if self.plain {
            return if r.has_src() {
                attr("alt").to_string()
            } else {
                String::new()
            };
        }
        let mut src = r.src().unwrap_or("").to_string();
        if !src.is_empty() {
            src = (self.image_src)(&src);
        }
        if src.is_empty() {
            return String::new();
        }
        format!("![{}]({})", escape_text(attr("alt")), escape_url(&src))
    }

    /// The run with its markers, from the outside in: link, strike,
    /// italic, bold, code.
    fn render_run(&self, r: &StyledRun) -> String {
        if !r.literal.is_empty() {
            return r.literal.clone();
        }
        if self.plain {
            return r.text.clone();
        }
        let st = &r.state;
        let mut s = if st.code {
            format!("`{}`", r.text)
        } else {
            escape_text(&r.text)
        };
        if st.bold {
            s = format!("**{s}**");
        }
        if st.italic {
            s = format!("_{s}_");
        }
        if st.strike {
            s = format!("~~{s}~~");
        }
        if !st.href.is_empty() {
            s = format!("[{s}]({})", escape_url(&st.href));
        }
        s
    }

    /// All the items in one block, so that no blank line splits the list.
    /// A child that is not an item is a block in its place, between two
    /// parts of the list (rule writer-list-siblings).
    fn list(&mut self, items: &[BoxNode], depth: usize) {
        let mut lines = Vec::new();
        for c in items {
            if c.display == DisplayKind::ListItem {
                self.item_lines(c, depth, &mut lines);
            } else {
                self.emit(&lines.join("\n"));
                lines.clear();
                self.block(c, depth);
            }
        }
        self.emit(&lines.join("\n"));
    }

    /// The lines of a block in a list, under the item at `depth`.
    fn nested_block_lines(&self, b: &BoxNode, depth: usize, lines: &mut Vec<String>) {
        let mut sub = self.sub();
        sub.block(b, depth);
        let indent = "  ".repeat(depth);
        for line in sub.finish().lines().filter(|l| !l.is_empty()) {
            lines.push(format!("{indent}{line}"));
        }
    }

    fn item_lines(&self, item: &BoxNode, depth: usize, lines: &mut Vec<String>) {
        let indent = "  ".repeat(depth);
        let marker = match &item.marker {
            Some(m) if is_ordered_marker(m.text.trim()) => format!("{} ", m.text.trim()),
            _ => "- ".to_string(),
        };
        let text = self.inline(item, false, true).trim().to_string();
        let mut text = strip_marker_prefix(text, item.marker.as_ref());
        if let Some(checked) = leading_checkbox(item).filter(|_| !self.plain) {
            let tick = if checked { "[x]" } else { "[ ]" };
            text = format!("{tick} {text}").trim().to_string();
        }
        lines.push(format!("{indent}{marker}{text}"));
        for c in item.children.iter().filter(|c| is_list_container(c)) {
            for sub in &c.children {
                if sub.display == DisplayKind::ListItem {
                    self.item_lines(sub, depth + 1, lines);
                } else {
                    self.nested_block_lines(sub, depth + 1, lines);
                }
            }
        }
    }

    /// A GFM pipe table, or columns padded with spaces in plain
    /// text. A spanned cell is written in each slot that it covers; a caption
    /// is a bold line above the table.
    fn table(&mut self, b: &BoxNode) {
        let grid = build_occupancy_grid(b);
        if grid.slots.is_empty() {
            return;
        }
        let texts: Vec<String> = grid
            .cells
            .iter()
            .map(|c| self.cell_text(c.cell, c.header))
            .collect();
        let rows: Vec<Vec<(&str, &str)>> = grid
            .slots
            .iter()
            .map(|row| {
                row.iter()
                    .map(|slot| match slot {
                        Some(i) => (
                            texts[*i].as_str(),
                            grid.cells[*i].cell.style.text_align.as_str(),
                        ),
                        None => ("", ""),
                    })
                    .collect()
            })
            .collect();
        // The header rows are the rows from the top that are all header rows.
        let header_rows = grid.header_rows.iter().take_while(|h| **h).count();
        let body = if grid.cols == 0 {
            String::new()
        } else if self.plain {
            plain_table(&rows, grid.cols)
        } else {
            if header_rows == 0 {
                crate::warn("markdown table: no header row; promoting first row to GFM header");
            }
            gfm_table(&rows)
        };
        let caption = self.caption(b);
        let parts: Vec<&str> = [caption.as_str(), body.as_str()]
            .into_iter()
            .filter(|s| !s.trim().is_empty())
            .collect();
        self.emit(&parts.join("\n\n"));
    }

    /// In Markdown, the blocks of the cell joined by
    /// `<br>`, with `|` escaped. In plain text, the blocks joined by a space.
    fn cell_text(&self, cell: &BoxNode, header: bool) -> String {
        let parts: Vec<String> = cell_blocks(cell)
            .into_iter()
            .map(|c| self.inline(c, header, false))
            .collect();
        let parts: Vec<&str> = parts
            .iter()
            .map(|p| p.trim())
            .filter(|p| !p.is_empty())
            .collect();
        if self.plain {
            return parts.join(" ");
        }
        parts.join(" <br> ").replace('|', "\\|")
    }

    fn caption(&self, table: &BoxNode) -> String {
        let Some(c) = table
            .children
            .iter()
            .find(|c| c.display == DisplayKind::TableCaption)
        else {
            return String::new();
        };
        let text = self.inline(c, false, false);
        let text = text.trim();
        if text.is_empty() || self.plain {
            text.to_string()
        } else {
            format!("**{text}**")
        }
    }
}

fn gfm_table(rows: &[Vec<(&str, &str)>]) -> String {
    let row_line = |row: &[(&str, &str)]| {
        let mut s = String::from("|");
        for (t, _) in row {
            if t.is_empty() {
                s.push_str("  |");
            } else {
                s.push_str(&format!(" {t} |"));
            }
        }
        s
    };
    let mut lines = vec![row_line(&rows[0])];
    let mut sep = String::from("|");
    for (_, align) in &rows[0] {
        let token = match *align {
            "center" => ":---:",
            "right" => "---:",
            _ => "---",
        };
        sep.push_str(&format!(" {token} |"));
    }
    lines.push(sep);
    lines.extend(rows[1..].iter().map(|r| row_line(r)));
    lines.join("\n")
}

/// A plain text table: columns padded to the longest text, in bytes; only the
/// spaces at the end of the last line are trimmed.
fn plain_table(rows: &[Vec<(&str, &str)>], cols: usize) -> String {
    let mut widths = vec![0; cols];
    for row in rows {
        for (w, (t, _)) in widths.iter_mut().zip(row) {
            *w = (*w).max(t.len());
        }
    }
    let lines: Vec<String> = rows
        .iter()
        .map(|row| {
            let cells: Vec<String> = row
                .iter()
                .zip(&widths)
                .map(|((t, _), w)| format!("{t}{}", " ".repeat(w - t.len())))
                .collect();
            cells.join("  ")
        })
        .collect();
    lines.join("\n").trim_end_matches(' ').to_string()
}

/// The text with a backslash before each Markdown syntax character
/// (`` \ ` * _ [ ] ``).
fn escape_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if matches!(c, '\\' | '`' | '*' | '_' | '[' | ']') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// The URL with percent escapes for the space and the parentheses, which end a link.
fn escape_url(s: &str) -> String {
    s.replace(' ', "%20")
        .replace('(', "%28")
        .replace(')', "%29")
}
