//! The structure of the box tree as a PPTX deck. Port of Go
//! `pkg/internal/pptxwrite` and `pptxwrite_backend.go`.
//!
//! Each `h1` and `h2` starts a slide with the heading as its title; the
//! blocks after it are the body: one text box of paragraphs and list items,
//! a native table for each table, and a picture for each image. Content
//! before the first heading is an untitled slide. Other headings are bold
//! paragraphs; quotes and code are plain paragraphs; link targets and rules
//! are dropped (each is logged).

use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt::Write as _;
use std::io::Write;

use omnidoc_layout_css::{BoxNode, DisplayKind, ReplacedContent};
use omnidoc_resource::{load_data_url, ResourceLoader};

use super::boxwalk::{
    build_occupancy_grid, cell_blocks, coalesce, collapse_ws, collect_runs_of,
    container_is_ordered, is_list_container, is_paragraph, leading_checkbox, raw_text,
    strip_marker_runs, Grid, InlineState, StyledRun,
};
use super::imageconv::{decode_config, transcode_to_png};
use crate::error::Repr;
use crate::{Document, Error, Format};
use omnidoc_render::ErrorChain;

/// Go `PPTXOptions`.
#[derive(Clone, Default)]
pub struct PptxOptions {
    /// The slide size in points; 960 x 540 (16:9) when one is not above 0.
    pub slide_width_pt: f64,
    pub slide_height_pt: f64,
}

impl Document {
    /// Go `WritePPTX`: the structure of the document as a deck, a slide for
    /// each `h1` and `h2`.
    pub fn write_pptx(&self, out: &mut dyn Write, opts: &PptxOptions) -> Result<(), Error> {
        let _span = tracing::info_span!("omnidoc.write", to = "pptx").entered();
        let format = Format::Pptx;
        let root = self.structure_root(format)?;
        let (mut w, mut h) = (opts.slide_width_pt, opts.slide_height_pt);
        if w <= 0.0 || h <= 0.0 {
            (w, h) = (960.0, 540.0);
        }
        let mut wr = Writer {
            slide_w: w,
            slide_h: h,
            loader: self.source_loader(),
            slides: Vec::new(),
            paras: Vec::new(),
            media: RefCell::default(),
        };
        wr.block(root);
        wr.flush_text();
        if wr.slides.is_empty() {
            wr.slides.push(Slide::default());
        }
        let data = wr.assemble().map_err(|e| Repr::Package(format, e))?;
        out.write_all(&data)
            .map_err(|source| Repr::Output { format, source }.into())
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Bullet {
    None,
    Char,
    Auto,
}

/// Go `para`: one `a:p`.
struct Para {
    level: usize,
    bullet: Bullet,
    align: &'static str,
    runs: Vec<StyledRun>,
}

impl Para {
    fn plain(runs: Vec<StyledRun>) -> Self {
        Para {
            level: 0,
            bullet: Bullet::None,
            align: "",
            runs,
        }
    }
}

/// Go `picShape`: an embedded picture of `w` x `h` CSS pixels.
#[derive(Clone)]
struct Pic {
    media: usize,
    alt: String,
    w: i64,
    h: i64,
}

enum Shape<'a> {
    Text(Vec<Para>),
    Table(Grid<'a>),
    Pic(Pic),
}

/// Go `slideAcc`. A title of `None` is an untitled slide.
#[derive(Default)]
struct Slide<'a> {
    title: Option<Vec<StyledRun>>,
    shapes: Vec<Shape<'a>>,
}

/// The media of the deck; the image hook changes it during the walk.
#[derive(Default)]
struct Media {
    /// The pictures of the inline images, written after the text box that
    /// has them.
    pending: Vec<Pic>,
    by_src: HashMap<String, usize>,
    /// The name, data and pixel size of each media part.
    parts: Vec<(String, Vec<u8>, i64, i64)>,
}

struct Writer<'a> {
    slide_w: f64,
    slide_h: f64,
    loader: Option<&'a dyn ResourceLoader>,
    slides: Vec<Slide<'a>>,
    paras: Vec<Para>,
    media: RefCell<Media>,
}

impl<'a> Writer<'a> {
    fn cur(&mut self) -> &mut Slide<'a> {
        if self.slides.is_empty() {
            self.slides.push(Slide::default());
        }
        self.slides.last_mut().expect("a slide")
    }

    /// Go `flushText`: the pending paragraphs as a text box, then the
    /// pictures that they queued.
    fn flush_text(&mut self) {
        if !self.paras.is_empty() {
            let paras = std::mem::take(&mut self.paras);
            self.cur().shapes.push(Shape::Text(paras));
        }
        let pics = std::mem::take(&mut self.media.get_mut().pending);
        if !pics.is_empty() {
            let slide = self.cur();
            slide.shapes.extend(pics.into_iter().map(Shape::Pic));
        }
    }

    fn block(&mut self, b: &'a BoxNode) {
        let level = b.heading_lvl;
        if level == 1 || level == 2 {
            self.flush_text();
            let (runs, any) = self.inline_runs(b, &|_| true);
            self.slides.push(Slide {
                title: any.then_some(runs),
                shapes: Vec::new(),
            });
        } else if (3..=6).contains(&level) {
            crate::warn(&format!(
                "pptxwrite: heading level {level} becomes a bold body paragraph"
            ));
            let (mut runs, _) = self.inline_runs(b, &|_| true);
            for r in &mut runs {
                r.state.bold = true;
            }
            self.add_para(Para {
                align: align_of(b),
                ..Para::plain(runs)
            });
        } else if b.sem_tag == "blockquote" {
            crate::warn("pptxwrite: blockquote flattens to plain paragraphs");
            self.children(b);
        } else if b.sem_tag == "pre" {
            self.code_block(b);
        } else if b.sem_tag == "hr" {
            crate::warn("pptxwrite: hr has no slide construct; skipped");
        } else if b.display == DisplayKind::Table {
            self.table(b);
        } else if is_list_container(b) {
            self.list(&b.children, 0);
        } else if b.display == DisplayKind::ListItem {
            self.list(std::slice::from_ref(b), 0);
        } else if is_paragraph(b) {
            let (runs, _) = self.inline_runs(b, &|_| true);
            self.add_para(Para {
                align: align_of(b),
                ..Para::plain(runs)
            });
        } else {
            self.children(b);
        }
    }

    fn children(&mut self, b: &'a BoxNode) {
        for c in &b.children {
            self.block(c);
        }
    }

    /// Go `addPara`: a paragraph with no run is dropped.
    fn add_para(&mut self, p: Para) {
        if !p.runs.is_empty() {
            self.paras.push(p);
        }
    }

    /// Go `codeBlock`: a paragraph for each line that is not empty.
    fn code_block(&mut self, b: &BoxNode) {
        crate::warn("pptxwrite: code block flattens to plain paragraphs");
        let text = raw_text(b);
        for line in text.trim_end_matches('\n').split('\n') {
            if !line.is_empty() {
                self.add_para(Para::plain(vec![StyledRun {
                    text: line.into(),
                    ..Default::default()
                }]));
            }
        }
    }

    /// Go `list`: the items as paragraphs with a bullet or a number, at
    /// level `depth`; a nested list follows its item one level down. A child
    /// that is not an item is a block in its place; Go drops it (rule
    /// writer-list-siblings).
    fn list(&mut self, items: &'a [BoxNode], depth: usize) {
        let bullet = if container_is_ordered(items) {
            Bullet::Auto
        } else {
            Bullet::Char
        };
        for item in items {
            if item.display != DisplayKind::ListItem {
                self.block(item);
                continue;
            }
            let (mut runs, _) = self.inline_runs(item, &|c| !is_list_container(c));
            strip_marker_runs(&mut runs, item.marker.as_ref());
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
            self.add_para(Para {
                level: depth,
                bullet,
                ..Para::plain(runs)
            });
            for c in item.children.iter().filter(|c| is_list_container(c)) {
                self.list(&c.children, depth + 1);
            }
        }
    }

    /// Go `table`: the caption as a bold paragraph, then the table after
    /// the pending text.
    fn table(&mut self, b: &'a BoxNode) {
        if let Some(cap) = b
            .children
            .iter()
            .find(|c| c.display == DisplayKind::TableCaption)
        {
            let (mut runs, _) = self.inline_runs(cap, &|_| true);
            for r in &mut runs {
                r.state.bold = true;
            }
            self.add_para(Para {
                align: align_of(cap),
                ..Para::plain(runs)
            });
        }
        let grid = build_occupancy_grid(b);
        if grid.cols == 0 || grid.slots.is_empty() {
            return;
        }
        self.flush_text();
        self.cur().shapes.push(Shape::Table(grid));
    }

    /// Go `inlineRuns`: the runs of `b`, coalesced, with the spaces
    /// collapsed, no empty run and no space at the two ends. The alt text of
    /// an image that is not embedded is a plain run. A link target is
    /// dropped (logged). The flag tells if the tree had a run at all: Go
    /// makes a heading with none an untitled slide.
    fn inline_runs(&self, b: &BoxNode, keep: &dyn Fn(&BoxNode) -> bool) -> (Vec<StyledRun>, bool) {
        let mut raw = Vec::new();
        collect_runs_of(
            b,
            InlineState::default(),
            &|r| self.image_run(r),
            &mut raw,
            keep,
        );
        let raw = coalesce(raw);
        let any = !raw.is_empty();
        let mut runs = Vec::with_capacity(raw.len());
        for mut r in raw {
            if r.literal.is_empty() {
                r.text = collapse_ws(&r.text);
            } else {
                r.text = std::mem::take(&mut r.literal);
            }
            if r.text.is_empty() {
                continue;
            }
            if !r.state.href.is_empty() {
                crate::warn(&format!(
                    "pptxwrite: hyperlink target {} dropped (text kept)",
                    omnidoc_gostd::quote(&r.state.href)
                ));
            }
            runs.push(r);
        }
        if let Some(first) = runs.first_mut() {
            first.text = first.text.trim_start_matches(' ').to_string();
        }
        if let Some(last) = runs.last_mut() {
            last.text = last.text.trim_end_matches(' ').to_string();
            if last.text.is_empty() {
                runs.pop();
            }
        }
        (runs, any)
    }

    /// Go `imageRun`: the image as a media part (once for each `src`) and a
    /// queued picture, or its alt text when it cannot be embedded.
    fn image_run(&self, rc: &ReplacedContent) -> String {
        if rc.tag != "img" {
            return String::new();
        }
        let attr = |k: &str| rc.attrs.get(k).map_or("", String::as_str);
        let (src, alt) = (attr("src"), attr("alt"));
        let q = omnidoc_gostd::quote;
        let fail = |msg: String| {
            crate::warn(&format!("pptxwrite: {msg}; keeping alt text"));
            alt.to_string()
        };
        if src.is_empty() {
            return fail("image with no src".into());
        }
        let known = self.media.borrow().by_src.get(src).copied();
        let idx = match known {
            Some(idx) => idx,
            None => {
                let loaded = if src.starts_with("data:") {
                    load_data_url(src)
                } else if let Some(loader) = self.loader {
                    loader.load(src)
                } else {
                    return fail(format!("no resource loader to fetch image {}", q(src)));
                };
                let data = match loaded {
                    Ok(r) => r.data,
                    Err(e) => {
                        return fail(format!("fetching image {}: {}", q(src), ErrorChain(&e)))
                    }
                };
                let cfg = match decode_config(&data) {
                    Ok(cfg) => cfg,
                    Err(e) => {
                        return fail(format!("decoding image {}: {}", q(src), ErrorChain(&e)))
                    }
                };
                let (ext, data, cfg) = match cfg.format {
                    f @ ("png" | "jpeg" | "gif") => (f, data, cfg),
                    format => match transcode_to_png(&data) {
                        Ok((png, cfg)) => ("png", png, cfg),
                        Err(_) => {
                            return fail(format!(
                                "image {} has unsupported format {}",
                                q(src),
                                q(format)
                            ))
                        }
                    },
                };
                let mut m = self.media.borrow_mut();
                let idx = m.parts.len();
                let name = format!("image{}.{ext}", idx + 1);
                m.parts
                    .push((name, data, i64::from(cfg.width), i64::from(cfg.height)));
                m.by_src.insert(src.into(), idx);
                idx
            }
        };
        let mut m = self.media.borrow_mut();
        let (_, _, nat_w, nat_h) = m.parts[idx];
        // The width and height attributes (CSS pixels), else the size of the
        // image.
        let px = |k: &str, natural: i64| match attr(k).parse::<i64>() {
            Ok(v) if v > 0 => v,
            _ => natural,
        };
        let (mut w, mut h) = (px("width", nat_w), px("height", nat_h));
        if w <= 0 || h <= 0 {
            (w, h) = (1, 1);
        }
        m.pending.push(Pic {
            media: idx,
            alt: alt.into(),
            w,
            h,
        });
        String::new()
    }

    /// Go `assemble`: the parts in a fixed order with fixed times.
    fn assemble(&self) -> Result<Vec<u8>, omnidoc_zip::Error> {
        let mut parts: Vec<(String, Vec<u8>)> = Vec::new();
        let n = self.slides.len();
        let mut ct = format!("{XML_DECL}{CT_HEAD}");
        for i in 1..=n {
            let _ = writeln!(ct, "<Override PartName=\"/ppt/slides/slide{i}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slide+xml\"/>");
        }
        ct.push_str("</Types>\n");
        parts.push(("[Content_Types].xml".into(), ct.into_bytes()));
        parts.push((
            "_rels/.rels".into(),
            format!("{XML_DECL}{ROOT_RELS}").into_bytes(),
        ));
        let (mut sld_ids, mut pres_rels) = (String::new(), String::new());
        for i in 0..n {
            let _ = write!(
                sld_ids,
                "<p:sldId id=\"{}\" r:id=\"rId{}\"/>",
                256 + i,
                i + 1
            );
            let _ = writeln!(pres_rels, "<Relationship Id=\"rId{0}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide\" Target=\"slides/slide{0}.xml\"/>", i + 1);
        }
        parts.push((
            "ppt/presentation.xml".into(),
            format!(
                "{XML_DECL}<p:presentation xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"><p:sldIdLst>{sld_ids}</p:sldIdLst><p:sldSz cx=\"{}\" cy=\"{}\"/></p:presentation>",
                emu(self.slide_w),
                emu(self.slide_h)
            )
            .into_bytes(),
        ));
        parts.push((
            "ppt/_rels/presentation.xml.rels".into(),
            format!("{XML_DECL}{RELS_OPEN}\n{pres_rels}</Relationships>\n").into_bytes(),
        ));
        for (name, data) in FIXED_PARTS {
            parts.push((name.into(), format!("{XML_DECL}{data}").into_bytes()));
        }
        for (i, s) in self.slides.iter().enumerate() {
            let (xml, refs) = self.slide_xml(s);
            parts.push((format!("ppt/slides/slide{}.xml", i + 1), xml.into_bytes()));
            let mut rels = format!("{XML_DECL}{RELS_OPEN}\n<Relationship Id=\"rIdL\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideLayout\" Target=\"../slideLayouts/slideLayout1.xml\"/>\n");
            let media = self.media.borrow();
            for mi in refs {
                let _ = writeln!(rels, "<Relationship Id=\"rId{}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/image\" Target=\"../media/{}\"/>", 100 + mi, media.parts[mi].0);
            }
            rels.push_str("</Relationships>\n");
            parts.push((
                format!("ppt/slides/_rels/slide{}.xml.rels", i + 1),
                rels.into_bytes(),
            ));
        }
        for (name, data, _, _) in &self.media.borrow().parts {
            parts.push((format!("ppt/media/{name}"), data.clone()));
        }
        let (time, date) = omnidoc_zip::dos_time(2000, 1, 1, 0, 0, 0);
        let mut zw = omnidoc_zip::Writer::new();
        for (name, data) in &parts {
            zw.add_deflated(name.as_bytes(), data, time, date)?;
        }
        zw.finish()
    }

    /// Go `slideXML`: the title, then the shapes from top to bottom. The
    /// result has the media indices of the slide, each once.
    fn slide_xml(&self, s: &Slide) -> (String, Vec<usize>) {
        let (slide_w, slide_h) = (self.slide_w, self.slide_h);
        let (margin_x, margin_y) = (slide_w * 0.05, slide_h * 0.05);
        let content_w = slide_w - 2.0 * margin_x;
        let mut sb = format!("{XML_DECL}<p:sld xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\" xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"><p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/>");
        let mut id = 2;
        let mut y = margin_y;
        let mut refs: Vec<usize> = Vec::new();
        if let Some(title) = &s.title {
            let title_h = slide_h * 0.12;
            let _ = write!(sb, "<p:sp><p:nvSpPr><p:cNvPr id=\"{id}\" name=\"Title\"/><p:cNvSpPr/><p:nvPr><p:ph type=\"title\"/></p:nvPr></p:nvSpPr>");
            id += 1;
            sb.push_str(&frame_xml(margin_x, y, content_w, title_h));
            sb.push_str("<p:txBody><a:bodyPr/><a:lstStyle/>");
            write_para(&mut sb, Bullet::None, 0, "", title, 30.0);
            sb.push_str("</p:txBody></p:sp>");
            y += title_h + margin_y;
        }
        let mut pic = |sb: &mut String, p: &Pic, y: &mut f64, id: &mut i64| {
            let mut w_pt = p.w as f64 * 0.75;
            let mut h_pt = p.h as f64 * 0.75;
            if w_pt > content_w && w_pt > 0.0 {
                h_pt *= content_w / w_pt;
                w_pt = content_w;
            }
            let _ = write!(
                sb,
                "<p:pic><p:nvPicPr><p:cNvPr id=\"{id}\" name=\"Picture\" descr=\"{}\"/><p:cNvPicPr/><p:nvPr/></p:nvPicPr><p:blipFill><a:blip r:embed=\"rId{}\"/><a:stretch><a:fillRect/></a:stretch></p:blipFill><p:spPr><a:xfrm><a:off x=\"{}\" y=\"{}\"/><a:ext cx=\"{}\" cy=\"{}\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></p:spPr></p:pic>",
                escape(&p.alt, true),
                100 + p.media,
                emu(margin_x),
                emu(*y),
                emu(w_pt),
                emu(h_pt)
            );
            *id += 1;
            if !refs.contains(&p.media) {
                refs.push(p.media);
            }
            *y += h_pt + margin_y / 2.0;
        };
        for shape in &s.shapes {
            match shape {
                Shape::Text(paras) => {
                    let h = paras.len() as f64 * 24.0;
                    let _ = write!(sb, "<p:sp><p:nvSpPr><p:cNvPr id=\"{id}\" name=\"Content\"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr>");
                    id += 1;
                    sb.push_str(&frame_xml(margin_x, y, content_w, h));
                    sb.push_str("<p:txBody><a:bodyPr/><a:lstStyle/>");
                    for p in paras {
                        write_para(&mut sb, p.bullet, p.level, p.align, &p.runs, 0.0);
                    }
                    sb.push_str("</p:txBody></p:sp>");
                    y += h + margin_y / 2.0;
                }
                Shape::Table(grid) => {
                    let h = grid.slots.len() as f64 * 28.0;
                    let _ = write!(sb, "<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id=\"{id}\" name=\"Table\"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x=\"{}\" y=\"{}\"/><a:ext cx=\"{}\" cy=\"{}\"/></p:xfrm><a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/table\">", emu(margin_x), emu(y), emu(content_w), emu(h));
                    id += 1;
                    self.table_xml(&mut sb, grid, content_w);
                    sb.push_str("</a:graphicData></a:graphic></p:graphicFrame>");
                    y += h + margin_y / 2.0;
                    // The images of the cells follow the table: a cell holds
                    // text only. Go drops them (rule pptx-cell-image).
                    let cell_pics = std::mem::take(&mut self.media.borrow_mut().pending);
                    for p in &cell_pics {
                        pic(&mut sb, p, &mut y, &mut id);
                    }
                }
                Shape::Pic(p) => pic(&mut sb, p, &mut y, &mut id),
            }
        }
        if y > slide_h {
            crate::warn("pptxwrite: slide content overflows its frame (clipped visually; content preserved)");
        }
        sb.push_str("</p:spTree></p:cSld></p:sld>");
        (sb, refs)
    }

    /// Go `writeTableXML`: the first slot of a cell has its spans and its
    /// paragraphs; the other slots of a span are merge cells. A cell that does
    /// not own all the slots of its spans has no span, and its other slots
    /// are empty cells (Go writes spans that overlap, rule pptx-overlap).
    fn table_xml(&self, sb: &mut String, grid: &Grid, width_pt: f64) {
        sb.push_str("<a:tbl><a:tblPr/><a:tblGrid>");
        let col_w = emu(width_pt) / grid.cols as i64;
        for _ in 0..grid.cols {
            let _ = write!(sb, "<a:gridCol w=\"{col_w}\"/>");
        }
        sb.push_str("</a:tblGrid>");
        const EMPTY: &str = "<a:tc><a:txBody><a:bodyPr/><a:p/></a:txBody><a:tcPr/></a:tc>";
        for (r, line) in grid.slots.iter().enumerate() {
            let _ = write!(sb, "<a:tr h=\"{}\">", emu(28.0));
            for (c, slot) in line.iter().enumerate() {
                let Some(idx) = *slot else {
                    sb.push_str(EMPTY);
                    continue;
                };
                let cell = &grid.cells[idx];
                let origin = cell.row == r && cell.col == c;
                let spans = grid.owns_rect(idx);
                if !origin && !spans {
                    sb.push_str(EMPTY);
                    continue;
                }
                sb.push_str("<a:tc");
                if origin && spans {
                    if cell.col_span > 1 {
                        let _ = write!(sb, " gridSpan=\"{}\"", cell.col_span);
                    }
                    if cell.row_span > 1 {
                        let _ = write!(sb, " rowSpan=\"{}\"", cell.row_span);
                    }
                } else if !origin {
                    if cell.col_span > 1 && c > cell.col {
                        sb.push_str(" hMerge=\"1\"");
                    }
                    if cell.row_span > 1 && r > cell.row {
                        sb.push_str(" vMerge=\"1\"");
                    }
                }
                sb.push('>');
                if origin {
                    sb.push_str("<a:txBody><a:bodyPr/>");
                    let mut paras = Vec::new();
                    self.cell_paras(cell.cell, &mut paras);
                    if paras.is_empty() {
                        paras.push(Vec::new());
                    }
                    let header = grid.header_rows.get(r).copied().unwrap_or(false);
                    for mut runs in paras {
                        if header {
                            for run in &mut runs {
                                run.state.bold = true;
                            }
                        }
                        write_para(sb, Bullet::None, 0, "", &runs, 0.0);
                    }
                    sb.push_str("</a:txBody>");
                } else {
                    sb.push_str("<a:txBody><a:bodyPr/><a:p/></a:txBody>");
                }
                sb.push_str("<a:tcPr/></a:tc>");
            }
            sb.push_str("</a:tr>");
        }
        sb.push_str("</a:tbl>");
    }
}

impl Writer<'_> {
    /// The paragraphs of a table cell: one for each block with inline
    /// content. Go makes one paragraph of all the text of the cell, with
    /// nothing between the blocks (rule pptx-cell-blocks).
    fn cell_paras(&self, b: &BoxNode, out: &mut Vec<Vec<StyledRun>>) {
        for c in cell_blocks(b) {
            let runs = self.inline_runs(c, &|_| true).0;
            // An empty box (no image) is no paragraph.
            if !runs.is_empty() || !c.children.is_empty() {
                out.push(runs);
            }
        }
    }
}

/// Go `alignOf`.
fn align_of(b: &BoxNode) -> &'static str {
    match b.style.text_align.as_str() {
        "center" => "center",
        "right" => "right",
        "justify" => "justify",
        _ => "",
    }
}

/// Go `emu`: points to EMU (12700 for each point), with Go's truncation.
fn emu(pt: f64) -> i64 {
    (pt * 12700.0 + 0.5) as i64
}

/// A character that XML 1.0 allows. Go writes the others, and a consumer
/// cannot read the part (rule xml-chars).
fn is_xml_char(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\r' | '\u{20}'..='\u{D7FF}' | '\u{E000}'..='\u{FFFD}' | '\u{10000}'..)
}

fn escape(s: &str, attr: bool) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars().filter(|&c| is_xml_char(c)) {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' if attr => out.push_str("&quot;"),
            _ => out.push(c),
        }
    }
    out
}

fn frame_xml(x: f64, y: f64, w: f64, h: f64) -> String {
    format!(
        "<p:spPr><a:xfrm><a:off x=\"{}\" y=\"{}\"/><a:ext cx=\"{}\" cy=\"{}\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></p:spPr>",
        emu(x),
        emu(y),
        emu(w),
        emu(h)
    )
}

/// Go `writeParaXML`. `size_pt` above 0 gives each run a font size.
fn write_para(
    sb: &mut String,
    bullet: Bullet,
    level: usize,
    align: &str,
    runs: &[StyledRun],
    size_pt: f64,
) {
    sb.push_str("<a:p><a:pPr");
    if level > 0 {
        let _ = write!(sb, " lvl=\"{level}\"");
    }
    let algn = match align {
        "center" => "ctr",
        "right" => "r",
        "justify" => "just",
        _ => "",
    };
    if !algn.is_empty() {
        let _ = write!(sb, " algn=\"{algn}\"");
    }
    sb.push('>');
    sb.push_str(match bullet {
        Bullet::Char => "<a:buChar char=\"•\"/>",
        Bullet::Auto => "<a:buAutoNum type=\"arabicPeriod\"/>",
        Bullet::None => "<a:buNone/>",
    });
    sb.push_str("</a:pPr>");
    for r in runs {
        sb.push_str("<a:r><a:rPr lang=\"en-US\"");
        if size_pt > 0.0 {
            let _ = write!(sb, " sz=\"{}\"", (size_pt * 100.0) as i64);
        }
        if r.state.bold {
            sb.push_str(" b=\"1\"");
        }
        if r.state.italic {
            sb.push_str(" i=\"1\"");
        }
        let _ = write!(sb, "/><a:t>{}</a:t></a:r>", escape(&r.text, false));
    }
    sb.push_str("</a:p>");
}

const XML_DECL: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n";
const RELS_OPEN: &str =
    "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">";
const CT_HEAD: &str = r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
<Default Extension="xml" ContentType="application/xml"/>
<Default Extension="png" ContentType="image/png"/>
<Default Extension="jpeg" ContentType="image/jpeg"/>
<Default Extension="gif" ContentType="image/gif"/>
<Override PartName="/ppt/presentation.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml"/>
<Override PartName="/ppt/slideLayouts/slideLayout1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slideLayout+xml"/>
<Override PartName="/ppt/slideMasters/slideMaster1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slideMaster+xml"/>
"#;
const ROOT_RELS: &str = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="ppt/presentation.xml"/>
</Relationships>
"#;

/// The layout and the master: no placeholders, as each shape has its own
/// transform.
const FIXED_PARTS: [(&str, &str); 3] = [
    (
        "ppt/slideLayouts/slideLayout1.xml",
        r#"<p:sldLayout xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/></p:spTree></p:cSld></p:sldLayout>"#,
    ),
    (
        "ppt/slideLayouts/_rels/slideLayout1.xml.rels",
        r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideMaster" Target="../slideMasters/slideMaster1.xml"/>
</Relationships>
"#,
    ),
    (
        "ppt/slideMasters/slideMaster1.xml",
        r#"<p:sldMaster xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/></p:spTree></p:cSld><p:sldLayoutIdLst/></p:sldMaster>"#,
    ),
];
