//! Box generation: an HTML document to a box tree.

use std::collections::BTreeMap;
use std::sync::Arc;

use omnidoc_css::{ComputedStyle, FontFace, Media, Origin, OriginSheet, Resolver, Stylesheet};
use omnidoc_html::{ua_stylesheet, Child, Document, ElementRef, SheetSource};
use omnidoc_resource::ResourceLoader;

use crate::anon::normalize;
use crate::boxtree::{
    BoxKind, BoxNode, ControlKind, DisplayKind, FloatKind, FormattingContext, PositionKind,
    ReplacedContent, INLINE_SVG_ATTR,
};
use crate::control::{classify_control, control_text};
use crate::counters::resolve_counters;
use crate::fixup::{fixup_flex_grid, fixup_tables};
use crate::sheets::add_author_sheet;

/// The boxes of a document, and what the layout needs with them.
#[derive(Debug, Clone, Default)]
pub struct BoxTree {
    pub root: BoxNode,
    /// The `@font-face` rules of each sheet.
    pub faces: Vec<FontFace>,
    /// The `@page` rules of each sheet, in one sheet.
    pub pages: Stylesheet,
    /// The boxes with `position: running(name)`, by name. They are not in
    /// the tree: a page margin box shows them.
    pub running: BTreeMap<String, BoxNode>,
    /// Each author stylesheet, in document order: the `<style>` sheets and
    /// the linked sheets that were loaded. An inline `<svg>` needs them.
    pub author_sheets: Vec<Stylesheet>,
}

/// The limit of the depth of the box tree. Deeper elements make no box.
const MAX_BOX_TREE_DEPTH: usize = 1024;

pub(crate) const MAX_COL_SPAN: i64 = 1000;
pub(crate) const MAX_ROW_SPAN: i64 = 65534;

/// Builds the box tree of a document for a media type. `loader` reads the
/// linked stylesheets; with `None` they are not used.
pub fn build(doc: &Document, loader: Option<&dyn ResourceLoader>, media: Media) -> BoxTree {
    // The sheets in cascade order: the user agent, then each `<style>` and
    // each `<link>` in document order.
    let mut sheets = vec![OriginSheet {
        sheet: ua_stylesheet().clone(),
        origin: Origin::UserAgent,
    }];
    // Each sheet comes after the sheets that it imports.
    let mut chain = Vec::new();
    for doc_sheet in &doc.sheets {
        match &doc_sheet.source {
            SheetSource::Style(sheet) => add_author_sheet(
                &mut sheets,
                sheet.clone(),
                None,
                doc_sheet.media,
                loader,
                &mut chain,
            ),
            SheetSource::Link(reference) => {
                let Some(loader) = loader else { continue };
                match loader.load(reference) {
                    Ok(resource) => {
                        let sheet = Stylesheet::parse(&String::from_utf8_lossy(&resource.data));
                        chain.push(reference.clone());
                        add_author_sheet(
                            &mut sheets,
                            sheet,
                            Some(reference),
                            doc_sheet.media,
                            Some(loader),
                            &mut chain,
                        );
                        chain.pop();
                    }
                    Err(e) => tracing::warn!(
                        "link stylesheet {reference:?}: {} (skipped)",
                        omnidoc_render::ErrorChain(&e)
                    ),
                }
            }
        }
    }
    let mut out = BoxTree::default();
    for s in &sheets {
        out.faces.extend(s.sheet.font_faces.iter().cloned());
        out.pages.pages.extend(s.sheet.pages.iter().cloned());
        if s.origin == Origin::Author {
            out.author_sheets.push(s.sheet.clone());
        }
    }

    let mut resolver = Resolver::new(sheets);
    resolver.set_media(media);
    let mut gen = Generator {
        resolver: &resolver,
        running: BTreeMap::new(),
        depth_warned: false,
    };
    let root_style = Arc::new(resolver.compute_root(doc.root()));
    let root = gen.generate(doc.root(), root_style, 0);
    out.running = gen.running;
    let Some(root) = root else {
        // The root has `display: none`.
        out.root = BoxNode {
            kind: BoxKind::Block,
            display: DisplayKind::Block,
            formatting: FormattingContext::Block,
            ..Default::default()
        };
        return out;
    };
    out.root = root;
    finalize(&mut out.root);
    out.running.values_mut().for_each(finalize);
    out
}

/// The passes after generation, in this order: counters and markers,
/// anonymous boxes and whitespace, table parts, flex and grid items.
fn finalize(b: &mut BoxNode) {
    resolve_counters(b);
    normalize(b);
    fixup_tables(b);
    fixup_flex_grid(b);
}

struct Generator<'a> {
    resolver: &'a Resolver,
    running: BTreeMap<String, BoxNode>,
    depth_warned: bool,
}

impl Generator<'_> {
    /// The box of an element and its subtree; `None` for `display: none`,
    /// for a hidden input, and below the depth limit.
    fn generate(
        &mut self,
        e: ElementRef,
        style: Arc<ComputedStyle>,
        depth: usize,
    ) -> Option<BoxNode> {
        if style.display == "none" {
            return None;
        }
        if depth >= MAX_BOX_TREE_DEPTH {
            if !std::mem::replace(&mut self.depth_warned, true) {
                tracing::warn!(
                    "html: element nesting exceeds {MAX_BOX_TREE_DEPTH}, truncating (rendering parsed prefix)"
                );
            }
            return None;
        }
        let tag = e.tag();
        let (kind, display, formatting) = classify_display(&style.display);
        let mut b = BoxNode {
            kind,
            display,
            formatting,
            style: style.clone(),
            col_span: 0,
            row_span: 0,
            ..Default::default()
        };
        b.float = match style.float.as_str() {
            "left" => FloatKind::Left,
            "right" => FloatKind::Right,
            _ => FloatKind::None,
        };
        b.position = match style.position.as_str() {
            "relative" => PositionKind::Relative,
            "absolute" => PositionKind::Absolute,
            "fixed" => PositionKind::Fixed,
            "running" => PositionKind::Running,
            _ => PositionKind::Static,
        };
        // CSS 2.1 §9.7: a float and an absolutely positioned box are
        // block-level; a positioned box does not float.
        let out_of_flow = matches!(b.position, PositionKind::Absolute | PositionKind::Fixed);
        if (b.float != FloatKind::None || out_of_flow) && b.kind.is_inline_level() {
            (b.kind, b.display) = (BoxKind::Block, DisplayKind::Block);
        }
        if out_of_flow || b.position == PositionKind::Running {
            b.float = FloatKind::None;
        }
        if b.position == PositionKind::Running {
            b.running_name = style.running_name.to_string();
        }
        apply_semantics(&mut b, e);
        match b.display {
            DisplayKind::TableCell => {
                b.col_span = attr_span(e, "colspan", MAX_COL_SPAN);
                b.row_span = attr_span(e, "rowspan", MAX_ROW_SPAN);
            }
            DisplayKind::TableColumn | DisplayKind::TableColumnGroup => {
                b.col_span = attr_span(e, "span", MAX_COL_SPAN)
            }
            _ => {}
        }
        // A line break is a newline that is kept.
        if tag == "br" {
            let mut text_style = text_style_of(&style);
            text_style.white_space = "pre-line".into();
            return Some(text_box("\n", Arc::new(text_style)));
        }
        // A form control is a leaf: its content is not text of the page.
        match classify_control(tag, e.attr("type")) {
            None => return None,
            Some(ControlKind::None) => {}
            Some(control) => {
                const KEPT: [&str; 10] = [
                    "type",
                    "value",
                    "placeholder",
                    "checked",
                    "disabled",
                    "size",
                    "cols",
                    "rows",
                    "width",
                    "height",
                ];
                b.kind = BoxKind::Replaced;
                b.replaced = Some(Box::new(ReplacedContent {
                    tag: tag.to_string(),
                    attrs: attr_snapshot(e, &KEPT),
                    control,
                    text: control_text(e, control),
                    host_parent: None,
                    host_ancestors: Vec::new(),
                    lazy_src: None,
                }));
                return Some(b);
            }
        }
        // An inline <svg> and an image are replaced leaves.
        let foreign = e.foreign_source();
        if foreign.is_some() || tag == "img" {
            let mut attrs = attr_snapshot(e, &["src", "alt", "width", "height"]);
            let mut host_parent = None;
            let mut host_ancestors = Vec::new();
            if let Some(source) = foreign {
                attrs.insert(INLINE_SVG_ATTR.to_string(), source.to_string());
                host_parent = e.parent().map(|p| p.index());
                let mut cur = e.parent();
                while let Some(p) = cur {
                    host_ancestors.push(omnidoc_svg::cascade::HostElement {
                        tag: p.tag().to_string(),
                        id: p.id().to_string(),
                        classes: p.classes().to_vec(),
                        attrs: p
                            .attrs()
                            .map(|(k, v)| (k.to_string(), v.to_string()))
                            .collect(),
                        sibling: Some(p.sibling_index()),
                    });
                    cur = p.parent();
                }
            }
            b.kind = BoxKind::Replaced;
            b.replaced = Some(Box::new(ReplacedContent {
                tag: tag.to_string(),
                attrs,
                host_parent,
                host_ancestors,
                ..Default::default()
            }));
            return Some(b);
        }
        // The text children of one element have one style.
        let mut text_style: Option<Arc<ComputedStyle>> = None;
        for child in e.children() {
            match child {
                Child::Element(c) => {
                    let child_style = Arc::new(self.resolver.compute(c, &style));
                    if let Some(cb) = self.generate(c, child_style, depth + 1) {
                        if cb.position == PositionKind::Running {
                            self.running.insert(cb.running_name.clone(), cb);
                        } else {
                            b.children.push(cb);
                        }
                    }
                }
                Child::Text(text) if !text.is_empty() => {
                    let text_style =
                        text_style.get_or_insert_with(|| Arc::new(text_style_of(&style)));
                    b.children.push(text_box(text, text_style.clone()));
                }
                Child::Text(_) => {}
            }
        }
        Some(b)
    }
}

/// The style of the text of an element: the style of the element, inline,
/// with no counters and no content of its own.
fn text_style_of(parent: &ComputedStyle) -> ComputedStyle {
    let mut style = parent.clone();
    style.display = "inline".into();
    style.counter_reset = Vec::new();
    style.counter_increment = Vec::new();
    style.counter_set = Vec::new();
    style.content = Vec::new();
    style
}

fn text_box(text: &str, style: Arc<ComputedStyle>) -> BoxNode {
    BoxNode {
        kind: BoxKind::Text,
        text: text.to_string(),
        style,
        display: DisplayKind::Inline,
        ..Default::default()
    }
}

/// A span attribute: an integer of 1 or more, up to `max`; 1 for other
/// text.
fn attr_span(e: ElementRef, name: &str, max: i64) -> i64 {
    e.attr(name)
        .and_then(|v| v.trim().parse::<i64>().ok())
        .filter(|&n| n >= 1)
        .map_or(1, |n| n.min(max))
}

fn attr_snapshot(e: ElementRef, keys: &[&str]) -> BTreeMap<String, String> {
    keys.iter()
        .filter_map(|k| Some((k.to_string(), e.attr(k)?.to_string())))
        .collect()
}

/// The role of an element for a text or Markdown conversion.
fn apply_semantics(b: &mut BoxNode, e: ElementRef) {
    let tag = e.tag();
    b.is_body = tag == "body";
    const HEADINGS: [&str; 6] = ["h1", "h2", "h3", "h4", "h5", "h6"];
    if let Some(level) = HEADINGS.iter().position(|h| *h == tag) {
        (b.sem_tag, b.heading_lvl) = (HEADINGS[level], u8::try_from(level + 1).ok());
        return;
    }
    b.sem_tag = match tag {
        "p" => "p",
        "a" => "a",
        "blockquote" => "blockquote",
        "pre" => "pre",
        "code" => "code",
        "em" | "i" => "em",
        "strong" | "b" => "strong",
        "s" | "strike" | "del" => "s",
        "hr" => "hr",
        _ => return,
    };
    if tag == "a" {
        b.href = e.attr("href").unwrap_or_default().trim().to_string();
    }
}

/// The box kind, display and formatting context of a `display` value. A
/// value that is not known is `block`.
fn classify_display(display: &str) -> (BoxKind, DisplayKind, FormattingContext) {
    use DisplayKind as D;
    use FormattingContext as F;
    let (display, formatting) = match display {
        "inline" => return (BoxKind::Inline, D::Inline, F::Inline),
        "inline-block" => (D::InlineBlock, F::Block),
        "list-item" => (D::ListItem, F::Block),
        "table" => (D::Table, F::Table),
        "table-row-group" => (D::TableRowGroup, F::Table),
        "table-header-group" => (D::TableHeaderGroup, F::Table),
        "table-footer-group" => (D::TableFooterGroup, F::Table),
        "table-column" => (D::TableColumn, F::Table),
        "table-column-group" => (D::TableColumnGroup, F::Table),
        "table-caption" => (D::TableCaption, F::Block),
        "table-row" => (D::TableRow, F::Table),
        "table-cell" => (D::TableCell, F::Block),
        "flex" => (D::Flex, F::Flex),
        "inline-flex" => (D::InlineFlex, F::Flex),
        "grid" => (D::Grid, F::Grid),
        "inline-grid" => (D::InlineGrid, F::Grid),
        _ => (D::Block, F::Block),
    };
    (BoxKind::Block, display, formatting)
}
