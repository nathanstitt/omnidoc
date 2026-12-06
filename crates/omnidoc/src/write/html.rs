//! The box tree as HTML. Port of Go `pkg/internal/htmlwrite` and
//! `htmlwrite_backend.go`.

use std::io::Write;

use omnidoc_layout_css::{BoxNode, DisplayKind, ReplacedContent};

use super::boxwalk::{
    cell_blocks, cell_boxes_of, clamp_span, coalesce, collapse_spaces, collect_rows,
    collect_runs_of, has_inline_content, is_header_cell, is_list_container, is_ordered_marker,
    is_paragraph, leading_checkbox, raw_text, strip_marker_prefix, InlineState, StyledRun,
};
use super::images::ImageExporter;
use crate::error::Repr;
use crate::{Document, Error, Format};

/// Go `HTMLWriteOptions`.
#[derive(Clone, Default)]
pub struct HtmlWriteOptions {
    /// Only the markup of the body, with no `<!DOCTYPE>`, `<html>` or
    /// `<head>`.
    pub fragment: bool,
    /// When set (and not empty), each `data:` image is written to a file in
    /// this directory, and the output refers to the file.
    pub image_dir: Option<String>,
    /// The prefix of the reference to a written image; the default is the
    /// last element of `image_dir`.
    pub image_ref: Option<String>,
}

impl Document {
    /// Go `WriteHTML`.
    pub fn write_html(&self, out: &mut dyn Write, opts: &HtmlWriteOptions) -> Result<(), Error> {
        let _span = tracing::info_span!("omnidoc.write", to = "html").entered();
        let root = self.structure_root(Format::Html)?;
        let exporter = ImageExporter::new(opts.image_dir.as_deref(), opts.image_ref.as_deref());
        let image_src = |src: &str| {
            exporter
                .as_ref()
                .map_or_else(|| src.to_string(), |e| e.src(src))
        };
        let html = write(
            root,
            &Options {
                fragment: opts.fragment,
                xhtml: false,
                image_src: &image_src,
            },
        );
        out.write_all(html.as_bytes()).map_err(|source| {
            Repr::Output {
                format: Format::Html,
                source,
            }
            .into()
        })
    }
}

/// Go `htmlwrite.Options`.
pub(crate) struct Options<'a> {
    pub(crate) fragment: bool,
    /// XML markup: the void elements close themselves (`<hr/>`). The EPUB
    /// writer uses it.
    pub(crate) xhtml: bool,
    /// Rewrites the `src` of an image; an empty result drops the image.
    pub(crate) image_src: &'a dyn Fn(&str) -> String,
}

/// Go `htmlwrite.Write`: the document, or the body markup for a fragment.
pub(crate) fn write(root: &BoxNode, opts: &Options) -> String {
    let mut w = Writer {
        opts,
        out: String::new(),
    };
    w.block(root, 0);
    let body = w.out.trim_end_matches('\n');
    let mut out = String::new();
    if !opts.fragment {
        out.push_str(
            "<!DOCTYPE html>\n<html>\n<head>\n<meta charset=\"utf-8\">\n</head>\n<body>\n",
        );
    }
    if !body.is_empty() {
        out.push_str(body);
        out.push('\n');
    }
    if !opts.fragment {
        out.push_str("</body>\n</html>\n");
    }
    out
}

struct Writer<'a, 'b> {
    opts: &'b Options<'a>,
    out: String,
}

impl<'a, 'b> Writer<'a, 'b> {
    fn sub(&self) -> Writer<'a, 'b> {
        Writer {
            opts: self.opts,
            out: String::new(),
        }
    }

    /// One line at an indent of two spaces for each level.
    fn line(&mut self, depth: usize, s: &str) {
        for _ in 0..depth {
            self.out.push_str("  ");
        }
        self.out.push_str(s);
        self.out.push('\n');
    }

    /// Lines made by another writer, with no change.
    fn lines(&mut self, body: &str) {
        self.out.push_str(body.trim_end_matches('\n'));
        self.out.push('\n');
    }

    fn void(&self, tag: &str) -> String {
        if self.opts.xhtml {
            format!("<{tag}/>")
        } else {
            format!("<{tag}>")
        }
    }

    fn block(&mut self, b: &BoxNode, depth: usize) {
        if (1..=6).contains(&b.heading_lvl) {
            self.heading(b, depth);
        } else if b.sem_tag == "blockquote" {
            self.blockquote(b, depth);
        } else if b.sem_tag == "pre" {
            self.code_block(b, depth);
        } else if b.sem_tag == "hr" {
            let hr = self.void("hr");
            self.line(depth, &hr);
        } else if b.display == DisplayKind::Table {
            self.table(b, depth);
        } else if is_list_container(b) {
            self.list(&b.children, depth);
        } else if b.display == DisplayKind::ListItem {
            // A list item outside a list: a list of one item.
            self.list(std::slice::from_ref(b), depth);
        } else if is_paragraph(b) {
            self.paragraph(b, depth);
        } else {
            for c in &b.children {
                self.block(c, depth);
            }
        }
    }

    fn heading(&mut self, b: &BoxNode, depth: usize) {
        // The heading tag gives the bold; the bold of the UA sheet is dropped.
        let text = self.inline(b, true, false);
        let text = text.trim();
        if !text.is_empty() {
            let lvl = b.heading_lvl;
            self.line(depth, &format!("<h{lvl}>{text}</h{lvl}>"));
        }
    }

    fn paragraph(&mut self, b: &BoxNode, depth: usize) {
        let text = self.inline(b, false, false);
        let text = text.trim();
        if !text.is_empty() {
            self.line(depth, &format!("<p>{text}</p>"));
        }
    }

    fn blockquote(&mut self, b: &BoxNode, depth: usize) {
        let mut inner = self.sub();
        if has_inline_content(b) {
            inner.paragraph(b, depth + 1);
        } else {
            for c in &b.children {
                inner.block(c, depth + 1);
            }
        }
        if inner.out.trim_end_matches('\n').is_empty() {
            return;
        }
        self.line(depth, "<blockquote>");
        self.lines(&inner.out);
        self.line(depth, "</blockquote>");
    }

    fn code_block(&mut self, b: &BoxNode, depth: usize) {
        let text = raw_text(b);
        let text = escape_text(text.trim_end_matches('\n'));
        self.line(depth, &format!("<pre><code>{text}</code></pre>"));
    }

    /// The inline subtree as one line; see the Markdown writer.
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
            out.push_str(&render_run(&r));
        }
        collapse_spaces(&out)
    }

    /// Go `imageMarkup`: `<img src alt>`, or nothing with no `src`.
    fn image_markup(&self, r: &ReplacedContent) -> String {
        let src = r.attrs.get("src").map_or("", String::as_str);
        if src.is_empty() {
            return String::new();
        }
        let src = (self.opts.image_src)(src);
        if src.is_empty() {
            return String::new();
        }
        let mut s = format!("<img src=\"{}\"", escape_attr(&src));
        if let Some(alt) = r.attrs.get("alt") {
            s.push_str(&format!(" alt=\"{}\"", escape_attr(alt)));
        }
        s.push_str(if self.opts.xhtml { "/>" } else { ">" });
        s
    }

    /// Go `list`: `<ol>` when the marker of the first item is ordered. A
    /// child that is not an item is a block in its place, between two parts
    /// of the list; a later part of an ordered list starts at the number
    /// that its first item has in the whole list. Go drops the child (rule
    /// writer-list-siblings).
    fn list(&mut self, items: &[BoxNode], depth: usize) {
        let ordered = items
            .iter()
            .find(|i| i.display == DisplayKind::ListItem)
            .is_some_and(|i| is_ordered_marker(i.marker.as_ref().map_or("", |m| m.text.trim())));
        let mut inner = self.sub();
        let (mut count, mut start) = (0, 1);
        for c in items {
            if c.display == DisplayKind::ListItem {
                inner.item(c, depth + 1);
                count += 1;
            } else {
                self.list_part(&mut inner, ordered, start, depth);
                start = count + 1;
                self.block(c, depth);
            }
        }
        self.list_part(&mut inner, ordered, start, depth);
    }

    /// The items in `inner` as one list element; `inner` is then empty.
    fn list_part(&mut self, inner: &mut Writer, ordered: bool, start: usize, depth: usize) {
        if inner.out.is_empty() {
            return;
        }
        let tag = if ordered { "ol" } else { "ul" };
        if ordered && start > 1 {
            self.line(depth, &format!("<{tag} start=\"{start}\">"));
        } else {
            self.line(depth, &format!("<{tag}>"));
        }
        self.lines(&inner.out);
        inner.out.clear();
        self.line(depth, &format!("</{tag}>"));
    }

    fn item(&mut self, item: &BoxNode, depth: usize) {
        let text = self.inline(item, false, true).trim().to_string();
        let mut text = strip_marker_prefix(text, item.marker.as_ref());
        if let Some(checked) = leading_checkbox(item) {
            let tick = if checked {
                "<input type=\"checkbox\" checked>"
            } else {
                "<input type=\"checkbox\">"
            };
            text = format!("{tick} {text}").trim().to_string();
        }
        let nested: Vec<&BoxNode> = item
            .children
            .iter()
            .filter(|c| is_list_container(c))
            .collect();
        if nested.is_empty() {
            self.line(depth, &format!("<li>{text}</li>"));
            return;
        }
        self.line(depth, &format!("<li>{text}"));
        for n in nested {
            self.list(&n.children, depth + 1);
        }
        self.line(depth, "</li>");
    }

    /// Go `table`: the header rows from the top in `<thead>`, the others in
    /// `<tbody>`; a span is an attribute of its cell.
    fn table(&mut self, b: &BoxNode, depth: usize) {
        let (rows, header) = collect_rows(b);
        let caption = b
            .children
            .iter()
            .find(|c| c.display == DisplayKind::TableCaption)
            .map(|c| self.inline(c, false, false).trim().to_string())
            .unwrap_or_default();
        if rows.is_empty() {
            crate::warn("html table: no rows");
            if caption.is_empty() {
                return;
            }
        }
        self.line(depth, "<table>");
        if !caption.is_empty() {
            self.line(depth + 1, &format!("<caption>{caption}</caption>"));
        }
        let head = header.iter().take_while(|h| **h).count();
        if head > 0 {
            self.line(depth + 1, "<thead>");
            for row in &rows[..head] {
                self.row(row, true, depth + 2);
            }
            self.line(depth + 1, "</thead>");
        }
        if head < rows.len() {
            self.line(depth + 1, "<tbody>");
            for (row, h) in rows[head..].iter().zip(&header[head..]) {
                self.row(row, *h, depth + 2);
            }
            self.line(depth + 1, "</tbody>");
        }
        self.line(depth, "</table>");
    }

    fn row(&mut self, row: &BoxNode, header_row: bool, depth: usize) {
        self.line(depth, "<tr>");
        for cell in cell_boxes_of(row) {
            self.cell(cell, header_row || is_header_cell(cell), depth + 1);
        }
        self.line(depth, "</tr>");
    }

    fn cell(&mut self, cell: &BoxNode, header: bool, depth: usize) {
        let tag = if header { "th" } else { "td" };
        let mut attrs = String::new();
        for (name, n) in [("colspan", cell.col_span), ("rowspan", cell.row_span)] {
            let n = clamp_span(n);
            if n > 1 {
                attrs.push_str(&format!(" {name}=\"{n}\""));
            }
        }
        match cell.style.text_align.as_str() {
            "center" => attrs.push_str(" style=\"text-align:center\""),
            "right" => attrs.push_str(" style=\"text-align:right\""),
            _ => {}
        }
        let content = self.cell_content(cell, header);
        self.line(depth, &format!("<{tag}{attrs}>{content}</{tag}>"));
    }

    /// Go `cellContent`: the blocks of the cell joined by `<br>`.
    fn cell_content(&self, cell: &BoxNode, header: bool) -> String {
        let parts: Vec<String> = cell_blocks(cell)
            .into_iter()
            .map(|c| self.inline(c, header, false))
            .collect();
        let parts: Vec<&str> = parts
            .iter()
            .map(|p| p.trim())
            .filter(|p| !p.is_empty())
            .collect();
        parts.join(&self.void("br"))
    }
}

/// Go `renderRun`: from the outside in, link, strike, em, strong, code.
fn render_run(r: &StyledRun) -> String {
    if !r.literal.is_empty() {
        return r.literal.clone();
    }
    let st = &r.state;
    let mut s = escape_text(&r.text);
    if st.code {
        s = format!("<code>{s}</code>");
    }
    if st.bold {
        s = format!("<strong>{s}</strong>");
    }
    if st.italic {
        s = format!("<em>{s}</em>");
    }
    if st.strike {
        s = format!("<s>{s}</s>");
    }
    if !st.href.is_empty() {
        s = format!("<a href=\"{}\">{s}</a>", escape_attr(&st.href));
    }
    s
}

/// Go `escapeText`: `&`, `<` and `>`.
fn escape_text(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// Go `escapeAttr`: `escape_text` and `"`.
fn escape_attr(s: &str) -> String {
    escape_text(s).replace('"', "&quot;")
}
