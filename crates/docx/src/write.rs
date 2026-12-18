//! The writer: a [`Document`] as a WordprocessingML package.
//!
//! The parts are built as text with explicit escapes, in a fixed order, and
//! each map is written in key order, so two writes of one document give
//! the same bytes. A run with no content is not written: the reader drops
//! it.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use omnidoc_xml::escape;
use omnidoc_zip::path;

use crate::model::*;
use crate::parse::highlight_color;
use crate::Error;

pub(crate) const REL_STYLES: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles";
pub(crate) const REL_NUMBERING: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/numbering";
pub(crate) const REL_FOOTNOTES: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/footnotes";
pub(crate) const REL_ENDNOTES: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/endnotes";
pub(crate) const REL_COMMENTS: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/comments";
pub(crate) const REL_HYPERLINK: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink";
pub(crate) const REL_IMAGE: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/image";
pub(crate) const REL_HEADER: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/header";
pub(crate) const REL_FOOTER: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/footer";
pub(crate) const REL_CUSTOM_XML: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/customXml";

const ROOT_RELS: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\n<Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"word/document.xml\"/>\n</Relationships>\n";

const XML_HEAD: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n";

/// The number of an "rIdN" relationship id, or `None` if the text after
/// "rId" is not a decimal integer.
pub(crate) fn rel_num(id: &str) -> Option<i64> {
    id.strip_prefix("rId")?.parse().ok()
}

/// The order of the relationships part: the "rIdN" ids by number, and the
/// other ids as text. An id that starts with "rId" but is not a number
/// ("rId1x") goes before or after the numbered ids by its fourth
/// character, so that the order is total.
fn rel_order(id: &str) -> (u8, i64, &str) {
    if let Some(n) = rel_num(id) {
        return (2, n, "");
    }
    if let Some(rest) = id.strip_prefix("rId") {
        return match rest.bytes().next() {
            Some(c) if c >= b'0' => (3, 0, id),
            _ => (1, 0, id),
        };
    }
    if id < "rId" {
        (0, 0, id)
    } else {
        (4, 0, id)
    }
}

fn rgb_hex(c: Color) -> String {
    format!("{:02X}{:02X}{:02X}", c.r, c.g, c.b)
}

const HIGHLIGHT_NAMES: [&str; 16] = [
    "yellow",
    "green",
    "cyan",
    "magenta",
    "blue",
    "red",
    "darkBlue",
    "darkCyan",
    "darkGreen",
    "darkMagenta",
    "darkRed",
    "darkYellow",
    "darkGray",
    "lightGray",
    "black",
    "white",
];

fn is_highlight_name(name: &str) -> bool {
    name == "none" || highlight_color(name).is_some()
}

/// The highlight name of a colour of the palette.
fn highlight_name(c: Color) -> Option<&'static str> {
    HIGHLIGHT_NAMES
        .into_iter()
        .find(|n| highlight_color(n) == Some(c))
}

fn justify_val(j: Justify) -> &'static str {
    match j {
        Justify::Center => "center",
        Justify::Right => "right",
        Justify::Both => "both",
        Justify::Left => "left",
    }
}

fn num_fmt_val(f: NumFmt) -> &'static str {
    match f {
        NumFmt::Bullet => "bullet",
        NumFmt::LowerRoman => "lowerRoman",
        NumFmt::UpperRoman => "upperRoman",
        NumFmt::LowerLetter => "lowerLetter",
        NumFmt::UpperLetter => "upperLetter",
        NumFmt::None => "none",
        NumFmt::Decimal => "decimal",
    }
}

/// A part name relative to `word/`, the form of the relationships part.
fn relative_to_word(target: &str) -> String {
    match target.strip_prefix("word/") {
        Some(rest) => rest.to_string(),
        None => format!("../{}", path::clean(target)),
    }
}

/// A part name relative to the directory `dir` (with its `/`, or "" for
/// the root) of the main part.
fn relative_to(dir: &str, target: &str) -> String {
    if dir == "word/" {
        return relative_to_word(target);
    }
    let target = path::clean(target);
    let from: Vec<&str> = dir.split('/').filter(|s| !s.is_empty()).collect();
    let to: Vec<&str> = target.split('/').filter(|s| !s.is_empty()).collect();
    let common = from
        .iter()
        .zip(to.iter().take(to.len().saturating_sub(1)))
        .take_while(|(a, b)| a == b)
        .count();
    let mut out = "../".repeat(from.len() - common);
    out.push_str(&to[common..].join("/"));
    out
}

/// The directory of a part name, with its `/` ("" at the root).
fn part_dir(name: &str) -> &str {
    name.rfind('/').map_or("", |i| &name[..=i])
}

/// The relationships part of a part.
pub(crate) fn rels_part_name(name: &str) -> String {
    let dir = part_dir(name);
    format!("{dir}_rels/{}.rels", &name[dir.len()..])
}

fn part_open(root: &str) -> String {
    format!("{XML_HEAD}<w:{root} xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\">")
}

/// A header or footer part and the relationship that names it.
struct HfPart {
    name: String,
    rel_id: String,
}

struct DocWriter<'d> {
    doc: &'d Document,
    /// The name of the main part.
    main: &'d str,
    /// The relationships of the main part: those of the document and those
    /// that the writer adds.
    rels: BTreeMap<String, Relationship>,
    /// The relationship of each hyperlink URL that the writer added.
    link_rel: BTreeMap<String, String>,
    next_rel: u64,
    drawings: i64,
}

/// The number after the largest "rIdN" id, at least 1 (N is at most
/// `i64::MAX`, so the sum fits a `u64`).
fn next_rel_num<'a>(ids: impl Iterator<Item = &'a String>) -> u64 {
    ids.filter_map(|id| rel_num(id))
        .filter_map(|n| u64::try_from(n).ok())
        .map(|n| n + 1)
        .fold(1, u64::max)
}

/// The first number from `from` (then from 1) whose "rIdN" id is not in
/// `rels`. The relationships are finite, so one is free.
fn free_rel_num(rels: &BTreeMap<String, Relationship>, from: u64) -> u64 {
    (from..=u64::MAX)
        .chain(1..from)
        .find(|n| !rels.contains_key(&format!("rId{n}")))
        .unwrap_or(from)
}

impl<'d> DocWriter<'d> {
    fn new(doc: &'d Document, main: &'d str) -> DocWriter<'d> {
        DocWriter {
            doc,
            main,
            rels: doc.rels.clone(),
            link_rel: BTreeMap::new(),
            next_rel: next_rel_num(doc.rels.keys()),
            drawings: 0,
        }
    }

    fn alloc_rel(&mut self, kind: &str, target: &str, external: bool) -> String {
        let n = free_rel_num(&self.rels, self.next_rel);
        let id = format!("rId{n}");
        self.next_rel = n.checked_add(1).unwrap_or(1);
        self.rels.insert(
            id.clone(),
            Relationship {
                id: id.clone(),
                target: target.to_string(),
                external,
                kind: kind.to_string(),
            },
        );
        id
    }

    fn ensure_rel_of_type(&mut self, kind: &str, target: &str) {
        if !self.rels.values().any(|r| r.kind == kind) {
            self.alloc_rel(kind, target, false);
        }
    }

    fn hyperlink_rel_id(&mut self, h: &Hyperlink) -> Result<String, Error> {
        if !h.rel_id.is_empty() {
            if !self.rels.contains_key(&h.rel_id) {
                return Err(Error::HyperlinkRelationship(h.rel_id.clone()));
            }
            return Ok(h.rel_id.clone());
        }
        if h.target.is_empty() {
            return Ok(String::new());
        }
        if let Some(id) = self.link_rel.get(&h.target) {
            return Ok(id.clone());
        }
        let id = self.alloc_rel(REL_HYPERLINK, &h.target, true);
        self.link_rel.insert(h.target.clone(), id.clone());
        Ok(id)
    }

    fn header_footer_parts(
        &mut self,
        m: &BTreeMap<String, HeaderFooter>,
        kind: &str,
        base: &str,
    ) -> Vec<HfPart> {
        let mut out = Vec::new();
        for (n, id) in m.keys().enumerate() {
            let target = match self.rels.get(id) {
                Some(rel) if rel.kind == kind => rel.target.clone(),
                _ => {
                    let target = format!("word/{base}{}.xml", n + 1);
                    self.rels.insert(
                        id.clone(),
                        Relationship {
                            id: id.clone(),
                            target: target.clone(),
                            external: false,
                            kind: kind.to_string(),
                        },
                    );
                    target
                }
            };
            out.push(HfPart {
                name: target,
                rel_id: id.clone(),
            });
        }
        out
    }

    fn has_comments(&self) -> bool {
        self.doc.comments.as_ref().is_some_and(|c| !c.is_empty())
    }

    fn assemble(&mut self) -> Result<Vec<(String, Vec<u8>)>, Error> {
        let doc = self.doc;
        if doc.styles.is_some() {
            self.ensure_rel_of_type(REL_STYLES, "word/styles.xml");
        }
        if doc.numbering.is_some() {
            self.ensure_rel_of_type(REL_NUMBERING, "word/numbering.xml");
        }
        if doc.footnotes.is_some() {
            self.ensure_rel_of_type(REL_FOOTNOTES, "word/footnotes.xml");
        }
        if doc.endnotes.is_some() {
            self.ensure_rel_of_type(REL_ENDNOTES, "word/endnotes.xml");
        }
        if self.has_comments() {
            self.ensure_rel_of_type(REL_COMMENTS, "word/comments.xml");
        }
        // Word keeps a customXml part only when a relationship names it.
        for name in doc.extra_parts.keys() {
            let found = self
                .rels
                .values()
                .any(|r| r.kind == REL_CUSTOM_XML && r.target == *name);
            if !found {
                self.alloc_rel(REL_CUSTOM_XML, name, false);
            }
        }
        let headers = self.header_footer_parts(&doc.headers, REL_HEADER, "header");
        let footers = self.header_footer_parts(&doc.footers, REL_FOOTER, "footer");

        // The body adds the hyperlink relationships, so it is written before
        // the relationships part.
        let body = self.document_xml()?;

        let mut parts = vec![
            (
                "[Content_Types].xml".to_string(),
                self.content_types_xml(&headers, &footers).into_bytes(),
            ),
            ("_rels/.rels".to_string(), ROOT_RELS.as_bytes().to_vec()),
            (self.main.to_string(), body.into_bytes()),
            (
                rels_part_name(self.main),
                self.document_rels_xml().into_bytes(),
            ),
        ];
        if let Some(st) = &doc.styles {
            let data = match &doc.source_formatting.styles {
                Some(source) if crate::parse::parse_styles(source)?.eq(st) => source.clone(),
                _ => self.styles_xml(st).into_bytes(),
            };
            let name = self.part_target(REL_STYLES, "word/styles.xml");
            parts.push((name.into(), data));
        }
        if let Some(num) = &doc.numbering {
            let data = match &doc.source_formatting.numbering {
                Some(source) if crate::parse::parse_numbering(source)?.eq(num) => source.clone(),
                _ => numbering_xml(num).into_bytes(),
            };
            let name = self.part_target(REL_NUMBERING, "word/numbering.xml");
            parts.push((name.into(), data));
        }
        if let Some(n) = &doc.footnotes {
            let p = self.notes_xml(n, "footnotes", "footnote")?;
            parts.push(("word/footnotes.xml".into(), p.into_bytes()));
        }
        if let Some(n) = &doc.endnotes {
            let p = self.notes_xml(n, "endnotes", "endnote")?;
            parts.push(("word/endnotes.xml".into(), p.into_bytes()));
        }
        if let Some(comments) = doc.comments.as_ref().filter(|c| !c.is_empty()) {
            let p = self.comments_xml(comments)?;
            parts.push(("word/comments.xml".into(), p.into_bytes()));
        }
        for hp in headers {
            let p = self.hdr_ftr_xml(&doc.headers[&hp.rel_id], "hdr")?;
            parts.push((hp.name, p.into_bytes()));
        }
        for fp in footers {
            let p = self.hdr_ftr_xml(&doc.footers[&fp.rel_id], "ftr")?;
            parts.push((fp.name, p.into_bytes()));
        }
        for (name, part) in &doc.layout_parts {
            parts.push((name.clone(), part.data.clone()));
        }
        for (name, data) in &doc.media {
            parts.push((name.clone(), data.clone()));
        }
        for (name, data) in &doc.extra_parts {
            parts.push((name.clone(), data.clone()));
        }
        Ok(parts)
    }

    fn document_rels_xml(&self) -> String {
        let mut sb = String::from(XML_HEAD);
        sb.push_str("<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\n");
        let mut ids: Vec<&str> = self.rels.keys().map(String::as_str).collect();
        ids.sort_by_key(|id| rel_order(id));
        for id in ids {
            let rel = &self.rels[id];
            let target = if rel.external {
                rel.target.clone()
            } else {
                relative_to(part_dir(self.main), &rel.target)
            };
            let _ = write!(
                sb,
                "<Relationship Id=\"{}\" Type=\"{}\" Target=\"{}\"",
                escape::attr(id),
                escape::attr(&rel.kind),
                escape::attr(&target)
            );
            if rel.external {
                sb.push_str(" TargetMode=\"External\"");
            }
            sb.push_str("/>\n");
        }
        sb.push_str("</Relationships>\n");
        sb
    }

    fn part_target<'a>(&'a self, kind: &str, fallback: &'a str) -> &'a str {
        self.rels
            .values()
            .find(|rel| rel.kind == kind && !rel.external)
            .map_or(fallback, |rel| rel.target.as_str())
    }

    fn content_types_xml(&self, headers: &[HfPart], footers: &[HfPart]) -> String {
        let doc = self.doc;
        let mut sb = String::from(XML_HEAD);
        sb.push_str("<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\n<Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\n<Default Extension=\"xml\" ContentType=\"application/xml\"/>\n");
        let mut seen = BTreeSet::new();
        for name in doc.media.keys() {
            let ext = path::ext(name).to_lowercase();
            let ext = ext.strip_prefix('.').unwrap_or(&ext).to_string();
            if ext.is_empty() || ext == "xml" || ext == "rels" || !seen.insert(ext.clone()) {
                continue;
            }
            let ct = if ext == "jpg" {
                "image/jpeg".to_string()
            } else {
                format!("image/{ext}")
            };
            let _ = writeln!(sb, "<Default Extension=\"{ext}\" ContentType=\"{ct}\"/>");
        }
        const CT: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml.";
        let mut over = |part: &str, ct: &str| {
            let _ = writeln!(
                sb,
                "<Override PartName=\"/{part}\" ContentType=\"{CT}{ct}\"/>"
            );
        };
        over(&escape::attr(self.main), "document.main+xml");
        if doc.styles.is_some() {
            over(
                &escape::attr(self.part_target(REL_STYLES, "word/styles.xml")),
                "styles+xml",
            );
        }
        if doc.numbering.is_some() {
            over(
                &escape::attr(self.part_target(REL_NUMBERING, "word/numbering.xml")),
                "numbering+xml",
            );
        }
        if doc.footnotes.is_some() {
            over("word/footnotes.xml", "footnotes+xml");
        }
        if doc.endnotes.is_some() {
            over("word/endnotes.xml", "endnotes+xml");
        }
        if self.has_comments() {
            over("word/comments.xml", "comments+xml");
        }
        for hp in headers {
            over(&hp.name, "header+xml");
        }
        for fp in footers {
            over(&fp.name, "footer+xml");
        }
        for (name, part) in &doc.layout_parts {
            let _ = writeln!(
                sb,
                "<Override PartName=\"/{}\" ContentType=\"{}\"/>",
                escape::attr(name),
                escape::attr(&part.content_type)
            );
        }
        sb.push_str("</Types>\n");
        sb
    }

    fn document_xml(&mut self) -> Result<String, Error> {
        let mut sb = String::from(XML_HEAD);
        sb.push_str("<w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"><w:body>");
        let doc = self.doc;
        self.blocks(&mut sb, &doc.body)?;
        sect_pr(&mut sb, &doc.section);
        sb.push_str("</w:body></w:document>\n");
        Ok(sb)
    }

    /// The block grammar of the body, cells, notes, comments, headers and
    /// footers.
    fn blocks(&mut self, sb: &mut String, blocks: &[Block]) -> Result<(), Error> {
        for b in blocks {
            match b {
                Block::Paragraph(p) => self.paragraph(sb, p)?,
                Block::Table(t) => self.table(sb, t)?,
                Block::Unknown(xml) => sb.push_str(&xml.0),
            }
        }
        Ok(())
    }

    fn paragraph(&mut self, sb: &mut String, p: &Paragraph) -> Result<(), Error> {
        sb.push_str("<w:p>");
        ppr(sb, &p.props, true);
        self.para_children(sb, &p.content, false)?;
        sb.push_str("</w:p>");
        Ok(())
    }

    /// Inline content; `in_delete` writes run text as `w:delText`.
    fn para_children(
        &mut self,
        sb: &mut String,
        children: &[ParaChild],
        in_delete: bool,
    ) -> Result<(), Error> {
        for ch in children {
            match ch {
                ParaChild::Run(r) => run(sb, r, in_delete),
                ParaChild::Hyperlink(h) => self.hyperlink(sb, h, in_delete)?,
                ParaChild::Drawing(d) => self.drawing_run(sb, d)?,
                ParaChild::Revision(rev) => {
                    let (el, in_delete) = match rev.kind {
                        RevisionKind::Insert => ("ins", in_delete),
                        RevisionKind::Delete => ("del", true),
                    };
                    let _ = write!(sb, "<w:{el}");
                    rev_attrs(sb, rev.id, &rev.author, &rev.date);
                    sb.push('>');
                    self.para_children(sb, &rev.content, in_delete)?;
                    let _ = write!(sb, "</w:{el}>");
                }
                ParaChild::CommentStart(id) => {
                    let _ = write!(sb, "<w:commentRangeStart w:id=\"{id}\"/>");
                }
                ParaChild::CommentEnd(id) => {
                    let _ = write!(sb, "<w:commentRangeEnd w:id=\"{id}\"/>");
                }
                ParaChild::Unknown(xml) => sb.push_str(&xml.0),
            }
        }
        Ok(())
    }

    fn hyperlink(&mut self, sb: &mut String, h: &Hyperlink, in_delete: bool) -> Result<(), Error> {
        let rel_id = self.hyperlink_rel_id(h)?;
        sb.push_str("<w:hyperlink");
        if !rel_id.is_empty() {
            let _ = write!(sb, " r:id=\"{}\"", escape::attr(&rel_id));
        }
        if !h.anchor.is_empty() {
            let _ = write!(sb, " w:anchor=\"{}\"", escape::attr(&h.anchor));
        }
        sb.push('>');
        for r in &h.runs {
            run(sb, r, in_delete);
        }
        sb.push_str("</w:hyperlink>");
        Ok(())
    }

    /// A drawing in its own run, inline (`wp:inline`) or floating
    /// (`wp:anchor`), with the frame that Word needs.
    fn drawing_run(&mut self, sb: &mut String, dr: &Drawing) -> Result<(), Error> {
        if dr.rel_id.is_empty() {
            return Err(Error::DrawingNoRelationship);
        }
        let Some(rel) = self.rels.get(&dr.rel_id) else {
            return Err(Error::DrawingRelationship(dr.rel_id.clone()));
        };
        if !self.doc.media.contains_key(&rel.target) {
            return Err(Error::DrawingMedia {
                rel_id: dr.rel_id.clone(),
                target: rel.target.clone(),
            });
        }
        self.drawings += 1;
        let id = self.drawings;
        let name = escape::attr(&format!("Picture {id}"));
        let desc = escape::attr(&dr.description);
        let title = if dr.title.is_empty() {
            String::new()
        } else {
            format!(" title=\"{}\"", escape::attr(&dr.title))
        };
        let (cx, cy) = (dr.width_emu, dr.height_emu);
        sb.push_str("<w:r><w:drawing>");
        if dr.anchored {
            sb.push_str("<wp:anchor distT=\"0\" distB=\"0\" distL=\"114300\" distR=\"114300\" simplePos=\"0\" relativeHeight=\"0\" behindDoc=\"0\" locked=\"0\" layoutInCell=\"1\" allowOverlap=\"1\" xmlns:wp=\"http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing\">");
            sb.push_str("<wp:simplePos x=\"0\" y=\"0\"/>");
            let align = if dr.align_h.is_empty() {
                "left"
            } else {
                &dr.align_h
            };
            let _ = write!(
                sb,
                "<wp:positionH relativeFrom=\"margin\"><wp:align>{}</wp:align></wp:positionH>",
                escape::text(align)
            );
            sb.push_str("<wp:positionV relativeFrom=\"paragraph\"><wp:posOffset>0</wp:posOffset></wp:positionV>");
            let _ = write!(sb, "<wp:extent cx=\"{cx}\" cy=\"{cy}\"/>");
            sb.push_str(match dr.wrap {
                Some(Wrap::TopAndBottom) => "<wp:wrapTopAndBottom/>",
                Some(Wrap::Tight) => "<wp:wrapTight wrapText=\"bothSides\"/>",
                Some(Wrap::Through) => "<wp:wrapThrough wrapText=\"bothSides\"/>",
                Some(Wrap::None) => "<wp:wrapNone/>",
                Some(Wrap::Square) | None => "<wp:wrapSquare wrapText=\"bothSides\"/>",
            });
        } else {
            sb.push_str("<wp:inline distT=\"0\" distB=\"0\" distL=\"0\" distR=\"0\" xmlns:wp=\"http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing\">");
            let _ = write!(sb, "<wp:extent cx=\"{cx}\" cy=\"{cy}\"/>");
        }
        let _ = write!(
            sb,
            "<wp:docPr id=\"{id}\" name=\"{name}\" descr=\"{desc}\"{title}/>"
        );
        let _ = write!(
            sb,
            "<a:graphic xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\">\
<a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/picture\">\
<pic:pic xmlns:pic=\"http://schemas.openxmlformats.org/drawingml/2006/picture\">\
<pic:nvPicPr><pic:cNvPr id=\"{id}\" name=\"{name}\"/><pic:cNvPicPr/></pic:nvPicPr>\
<pic:blipFill><a:blip r:embed=\"{}\"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill>\
<pic:spPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"{cx}\" cy=\"{cy}\"/></a:xfrm>\
<a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></pic:spPr>\
</pic:pic></a:graphicData></a:graphic>",
            escape::attr(&dr.rel_id)
        );
        sb.push_str(if dr.anchored {
            "</wp:anchor>"
        } else {
            "</wp:inline>"
        });
        sb.push_str("</w:drawing></w:r>");
        Ok(())
    }

    fn table(&mut self, sb: &mut String, t: &Table) -> Result<(), Error> {
        sb.push_str("<w:tbl>");
        tbl_pr(sb, &t.props);
        if !t.grid.is_empty() {
            sb.push_str("<w:tblGrid>");
            for w in &t.grid {
                let _ = write!(sb, "<w:gridCol w:w=\"{}\"/>", w.0);
            }
            sb.push_str("</w:tblGrid>");
        }
        for row in &t.rows {
            sb.push_str("<w:tr>");
            if row.props.is_header || row.props.height.0 != 0 {
                sb.push_str("<w:trPr>");
                if row.props.is_header {
                    sb.push_str("<w:tblHeader/>");
                }
                if row.props.height.0 != 0 {
                    let _ = write!(sb, "<w:trHeight w:val=\"{}\"/>", row.props.height.0);
                }
                sb.push_str("</w:trPr>");
            }
            for cell in &row.cells {
                sb.push_str("<w:tc>");
                tc_pr(sb, cell);
                if cell.blocks.is_empty() {
                    // A cell holds one block at least.
                    sb.push_str("<w:p/>");
                } else {
                    self.blocks(sb, &cell.blocks)?;
                }
                sb.push_str("</w:tc>");
            }
            sb.push_str("</w:tr>");
        }
        sb.push_str("</w:tbl>");
        Ok(())
    }

    fn styles_xml(&self, st: &Styles) -> String {
        let mut sb = part_open("styles");
        sb.push_str("<w:docDefaults><w:rPrDefault>");
        rpr(&mut sb, &st.doc_default_run, false);
        sb.push_str("</w:rPrDefault><w:pPrDefault>");
        ppr(&mut sb, &st.doc_default_para, true);
        sb.push_str("</w:pPrDefault></w:docDefaults>");
        for s in st.by_id.values() {
            let kind = if s.kind.is_empty() {
                "paragraph"
            } else {
                &s.kind
            };
            let _ = write!(sb, "<w:style w:type=\"{}\"", escape::attr(kind));
            if s.id == st.default_para_id && kind == "paragraph" {
                sb.push_str(" w:default=\"1\"");
            }
            let _ = write!(sb, " w:styleId=\"{}\">", escape::attr(&s.id));
            if !s.name.is_empty() {
                let _ = write!(sb, "<w:name w:val=\"{}\"/>", escape::attr(&s.name));
            }
            if !s.based_on.is_empty() {
                let _ = write!(sb, "<w:basedOn w:val=\"{}\"/>", escape::attr(&s.based_on));
            }
            ppr(&mut sb, &s.para, true);
            rpr(&mut sb, &s.run, true);
            sb.push_str("</w:style>");
        }
        sb.push_str("</w:styles>\n");
        sb
    }

    fn notes_xml(&mut self, n: &Notes, root: &str, element: &str) -> Result<String, Error> {
        let mut sb = part_open(root);
        for (id, blocks) in &n.by_id {
            let _ = write!(sb, "<w:{element} w:id=\"{id}\"");
            if let Some(kind) = n.types_by_id.get(id) {
                let _ = write!(sb, " w:type=\"{}\"", escape::attr(kind));
            }
            sb.push('>');
            self.blocks(&mut sb, blocks)?;
            let _ = write!(sb, "</w:{element}>");
        }
        let _ = writeln!(sb, "</w:{root}>");
        Ok(sb)
    }

    fn comments_xml(&mut self, comments: &BTreeMap<i64, Comment>) -> Result<String, Error> {
        let mut sb = part_open("comments");
        for c in comments.values() {
            let _ = write!(sb, "<w:comment w:id=\"{}\"", c.id);
            for (attr, v) in [
                ("author", &c.author),
                ("initials", &c.initials),
                ("date", &c.date),
            ] {
                if !v.is_empty() {
                    let _ = write!(sb, " w:{attr}=\"{}\"", escape::attr(v));
                }
            }
            sb.push('>');
            self.blocks(&mut sb, &c.body)?;
            sb.push_str("</w:comment>");
        }
        sb.push_str("</w:comments>\n");
        Ok(sb)
    }

    fn hdr_ftr_xml(&mut self, hf: &HeaderFooter, root: &str) -> Result<String, Error> {
        let mut sb = part_open(root);
        self.blocks(&mut sb, &hf.blocks)?;
        let _ = writeln!(sb, "</w:{root}>");
        Ok(sb)
    }
}

fn rev_attrs(sb: &mut String, id: i64, author: &str, date: &str) {
    let _ = write!(sb, " w:id=\"{id}\"");
    if !author.is_empty() {
        let _ = write!(sb, " w:author=\"{}\"", escape::attr(author));
    }
    if !date.is_empty() {
        let _ = write!(sb, " w:date=\"{}\"", escape::attr(date));
    }
}

fn mark_attrs(sb: &mut String, m: &RevisionMark) {
    rev_attrs(sb, m.id, &m.author, &m.date);
}

/// A `w:r`; a run with empty text is not written.
fn run(sb: &mut String, r: &Run, in_delete: bool) {
    if matches!(&r.content, RunContent::Text(t) if t.is_empty()) {
        return;
    }
    sb.push_str("<w:r>");
    rpr(sb, &r.props, true);
    match &r.content {
        RunContent::AlternateContent(xml) => sb.push_str(&xml.0),
        RunContent::Unknown(xml) => sb.push_str(&xml.0),
        RunContent::NoteSep(NoteSep::Separator) => sb.push_str("<w:separator/>"),
        RunContent::NoteSep(NoteSep::Continuation) => sb.push_str("<w:continuationSeparator/>"),
        RunContent::Text(t) => run_text(sb, t, in_delete),
        RunContent::Break(BreakKind::Line) => sb.push_str("<w:br/>"),
        RunContent::Break(BreakKind::Page) => sb.push_str("<w:br w:type=\"page\"/>"),
        RunContent::Break(BreakKind::Column) => sb.push_str("<w:br w:type=\"column\"/>"),
        RunContent::FootnoteRef(id) => {
            let _ = write!(sb, "<w:footnoteReference w:id=\"{id}\"/>");
        }
        RunContent::EndnoteRef(id) => {
            let _ = write!(sb, "<w:endnoteReference w:id=\"{id}\"/>");
        }
        RunContent::CommentRef(id) => {
            let _ = write!(sb, "<w:commentReference w:id=\"{id}\"/>");
        }
    }
    sb.push_str("</w:r>");
}

/// Run text, with each tab as `w:tab` and `xml:space="preserve"` on a
/// segment with space at an end.
fn run_text(sb: &mut String, text: &str, in_delete: bool) {
    let el = if in_delete { "w:delText" } else { "w:t" };
    for (i, seg) in text.split('\t').enumerate() {
        if i > 0 {
            sb.push_str("<w:tab/>");
        }
        if seg.is_empty() {
            continue;
        }
        let _ = write!(sb, "<{el}");
        if seg.trim() != seg {
            sb.push_str(" xml:space=\"preserve\"");
        }
        let _ = write!(sb, ">{}</{el}>", escape::text(seg));
    }
}

fn toggle(b: &mut String, el: &str, v: Option<bool>) {
    match v {
        Some(true) => {
            let _ = write!(b, "<{el}/>");
        }
        Some(false) => {
            let _ = write!(b, "<{el} w:val=\"0\"/>");
        }
        None => {}
    }
}

/// Run properties in schema order. The previous state in a `w:rPrChange`
/// has no change of its own (`with_change` false).
fn rpr(sb: &mut String, p: &RunProps, with_change: bool) {
    let mut b = String::new();
    if !p.style_id.is_empty() {
        let _ = write!(b, "<w:rStyle w:val=\"{}\"/>", escape::attr(&p.style_id));
    }
    if let Some(f) = p.family.as_deref().filter(|f| !f.is_empty()) {
        let f = escape::attr(f);
        let _ = write!(b, "<w:rFonts w:ascii=\"{f}\" w:hAnsi=\"{f}\"/>");
    }
    toggle(&mut b, "w:b", p.bold);
    toggle(&mut b, "w:i", p.italic);
    toggle(&mut b, "w:caps", p.caps);
    toggle(&mut b, "w:smallCaps", p.small_caps);
    toggle(&mut b, "w:strike", p.strike);
    if let Some(c) = p.color {
        let _ = write!(b, "<w:color w:val=\"{}\"/>", rgb_hex(c));
    }
    if let Some(sz) = p.size_half_pts {
        let _ = write!(b, "<w:sz w:val=\"{sz}\"/>");
    }
    if let Some(c) = p.highlight {
        // The name as read, when it is a name of the palette; else the
        // name of the colour.
        if is_highlight_name(&p.highlight_name) {
            let _ = write!(
                b,
                "<w:highlight w:val=\"{}\"/>",
                escape::attr(&p.highlight_name)
            );
        } else if let Some(name) = highlight_name(c) {
            let _ = write!(b, "<w:highlight w:val=\"{name}\"/>");
        }
    }
    match p.underline {
        Some(false) => b.push_str("<w:u w:val=\"none\"/>"),
        Some(true) => {
            let style = if p.underline_style.is_empty() {
                "single"
            } else {
                &p.underline_style
            };
            let _ = write!(b, "<w:u w:val=\"{}\"", escape::attr(style));
            if let Some(c) = p.underline_color {
                let _ = write!(b, " w:color=\"{}\"", rgb_hex(c));
            }
            b.push_str("/>");
        }
        None => {}
    }
    if let Some(c) = p.shading {
        let _ = write!(b, "<w:shd w:val=\"clear\" w:fill=\"{}\"/>", rgb_hex(c));
    }
    match p.vert_align {
        VertAlign::Superscript => b.push_str("<w:vertAlign w:val=\"superscript\"/>"),
        VertAlign::Subscript => b.push_str("<w:vertAlign w:val=\"subscript\"/>"),
        VertAlign::Baseline => {}
    }
    if let Some(ch) = p.change.as_deref().filter(|_| with_change) {
        b.push_str("<w:rPrChange");
        mark_attrs(&mut b, &ch.mark);
        b.push('>');
        let pre = b.len();
        rpr(&mut b, &ch.previous, false);
        if b.len() == pre {
            // The schema needs the child also for an empty previous state.
            b.push_str("<w:rPr/>");
        }
        b.push_str("</w:rPrChange>");
    }
    if !b.is_empty() {
        let _ = write!(sb, "<w:rPr>{b}</w:rPr>");
    }
}

/// Paragraph properties in schema order. With `with_change` the result is
/// in a `w:pPr`; the previous state of a `w:pPrChange` is written bare.
fn ppr(sb: &mut String, p: &ParagraphProps, with_change: bool) {
    let mut b = String::new();
    if !p.style_id.is_empty() {
        let _ = write!(b, "<w:pStyle w:val=\"{}\"/>", escape::attr(&p.style_id));
    }
    if p.page_break_before {
        b.push_str("<w:pageBreakBefore/>");
    }
    if let Some(f) = &p.frame {
        frame_pr(&mut b, f);
    }
    if let Some(num_id) = p.num_id {
        let _ = write!(
            b,
            "<w:numPr><w:ilvl w:val=\"{}\"/><w:numId w:val=\"{num_id}\"/></w:numPr>",
            p.ilvl
        );
    } else if p.ilvl != 0 {
        // A level with no instance, as in the Subtitle style of Word.
        let _ = write!(b, "<w:numPr><w:ilvl w:val=\"{}\"/></w:numPr>", p.ilvl);
    }
    if let Some(bd) = &p.borders {
        borders(&mut b, "pBdr", bd);
    }
    if !p.tab_stops.is_empty() {
        b.push_str("<w:tabs>");
        for ts in &p.tab_stops {
            let align = if ts.align.is_empty() {
                "left"
            } else {
                &ts.align
            };
            let _ = write!(
                b,
                "<w:tab w:val=\"{}\" w:pos=\"{}\"/>",
                escape::attr(align),
                ts.pos.0
            );
        }
        b.push_str("</w:tabs>");
    }
    let write_line_rule = p.line.is_some() || p.line_rule != LineRule::Auto;
    if p.spacing_before.is_some() || p.spacing_after.is_some() || write_line_rule {
        b.push_str("<w:spacing");
        if let Some(v) = p.spacing_before {
            let _ = write!(b, " w:before=\"{}\"", v.0);
        }
        if let Some(v) = p.spacing_after {
            let _ = write!(b, " w:after=\"{}\"", v.0);
        }
        if let Some(v) = p.line {
            let _ = write!(b, " w:line=\"{}\"", v.0);
        }
        if write_line_rule {
            let rule = match p.line_rule {
                LineRule::Exact => "exact",
                LineRule::AtLeast => "atLeast",
                LineRule::Auto => "auto",
            };
            let _ = write!(b, " w:lineRule=\"{rule}\"");
        }
        b.push_str("/>");
    }
    if p.indent_left.is_some() || p.indent_right.is_some() || p.first_line.is_some() {
        b.push_str("<w:ind");
        if let Some(v) = p.indent_left {
            let _ = write!(b, " w:left=\"{}\"", v.0);
        }
        if let Some(v) = p.indent_right {
            let _ = write!(b, " w:right=\"{}\"", v.0);
        }
        match p.first_line {
            Some(v) if v.0 < 0 => {
                let _ = write!(b, " w:hanging=\"{}\"", v.0.unsigned_abs());
            }
            Some(v) => {
                let _ = write!(b, " w:firstLine=\"{}\"", v.0);
            }
            None => {}
        }
        b.push_str("/>");
    }
    if let Some(j) = p.justify {
        let _ = write!(b, "<w:jc w:val=\"{}\"/>", justify_val(j));
    }
    if let Some(s) = &p.sect_pr {
        sect_pr(&mut b, s);
    }
    if let Some(ch) = p.change.as_deref().filter(|_| with_change) {
        b.push_str("<w:pPrChange");
        mark_attrs(&mut b, &ch.mark);
        b.push_str("><w:pPr>");
        ppr(&mut b, &ch.previous, false);
        b.push_str("</w:pPr></w:pPrChange>");
    }
    if b.is_empty() {
        return;
    }
    if with_change {
        let _ = write!(sb, "<w:pPr>{b}</w:pPr>");
    } else {
        sb.push_str(&b);
    }
}

fn frame_pr(sb: &mut String, f: &FramePr) {
    sb.push_str("<w:framePr");
    if !f.drop_cap.is_empty() {
        let _ = write!(sb, " w:dropCap=\"{}\"", escape::attr(&f.drop_cap));
    }
    for (attr, v) in [
        ("lines", f.lines),
        ("w", f.w.0),
        ("h", f.h.0),
        ("hSpace", f.h_space.0),
    ] {
        if v != 0 {
            let _ = write!(sb, " w:{attr}=\"{v}\"");
        }
    }
    for (attr, v) in [
        ("wrap", &f.wrap),
        ("hAnchor", &f.h_anchor),
        ("vAnchor", &f.v_anchor),
    ] {
        if !v.is_empty() {
            let _ = write!(sb, " w:{attr}=\"{}\"", escape::attr(v));
        }
    }
    sb.push_str("/>");
}

/// The section properties. A section of all zeros is not set and gives
/// Word's US Letter page, as the reader does.
fn sect_pr(sb: &mut String, s: &SectionProps) {
    let zero = SectionProps {
        break_type: String::new(),
        page_w: Twips(0),
        page_h: Twips(0),
        margin_top: Twips(0),
        margin_bottom: Twips(0),
        margin_left: Twips(0),
        margin_right: Twips(0),
        header: Twips(0),
        footer: Twips(0),
        gutter: Twips(0),
        header_ref_default: String::new(),
        footer_ref_default: String::new(),
    };
    let default = SectionProps::default();
    let s = if *s == zero { &default } else { s };
    sb.push_str("<w:sectPr>");
    if !s.header_ref_default.is_empty() {
        let _ = write!(
            sb,
            "<w:headerReference w:type=\"default\" r:id=\"{}\"/>",
            escape::attr(&s.header_ref_default)
        );
    }
    if !s.footer_ref_default.is_empty() {
        let _ = write!(
            sb,
            "<w:footerReference w:type=\"default\" r:id=\"{}\"/>",
            escape::attr(&s.footer_ref_default)
        );
    }
    if !s.break_type.is_empty() {
        let _ = write!(sb, "<w:type w:val=\"{}\"/>", escape::attr(&s.break_type));
    }
    let _ = write!(
        sb,
        "<w:pgSz w:w=\"{}\" w:h=\"{}\"/><w:pgMar w:top=\"{}\" w:right=\"{}\" w:bottom=\"{}\" w:left=\"{}\" w:header=\"{}\" w:footer=\"{}\"",
        s.page_w.0,
        s.page_h.0,
        s.margin_top.0,
        s.margin_right.0,
        s.margin_bottom.0,
        s.margin_left.0,
        s.header.0,
        s.footer.0
    );
    if s.gutter.0 != 0 {
        let _ = write!(sb, " w:gutter=\"{}\"", s.gutter.0);
    }
    sb.push_str("/></w:sectPr>");
}

fn tbl_pr(sb: &mut String, p: &TableProps) {
    let mut b = String::new();
    if !p.style_id.is_empty() {
        let _ = write!(b, "<w:tblStyle w:val=\"{}\"/>", escape::attr(&p.style_id));
    }
    match p.width {
        Some(TableWidth::Dxa(w)) => {
            let _ = write!(b, "<w:tblW w:w=\"{}\" w:type=\"dxa\"/>", w.0);
        }
        Some(TableWidth::Pct(w)) => {
            let _ = write!(b, "<w:tblW w:w=\"{w}\" w:type=\"pct\"/>");
        }
        None => {}
    }
    if p.justify != Justify::Left {
        let _ = write!(b, "<w:jc w:val=\"{}\"/>", justify_val(p.justify));
    }
    borders(&mut b, "tblBorders", &p.borders);
    shd(&mut b, p.shading);
    if p.layout_fixed {
        b.push_str("<w:tblLayout w:type=\"fixed\"/>");
    }
    if !b.is_empty() {
        let _ = write!(sb, "<w:tblPr>{b}</w:tblPr>");
    }
}

/// The width, borders, shading and vertical alignment of a cell.
fn cell_props(b: &mut String, p: &CellProps) {
    if let Some(w) = p.width_dxa {
        let _ = write!(b, "<w:tcW w:w=\"{}\" w:type=\"dxa\"/>", w.0);
    }
}

fn cell_look(b: &mut String, p: &CellProps) {
    borders(b, "tcBorders", &p.borders);
    shd(b, p.shading);
    match p.v_align {
        CellVAlign::Center => b.push_str("<w:vAlign w:val=\"center\"/>"),
        CellVAlign::Bottom => b.push_str("<w:vAlign w:val=\"bottom\"/>"),
        CellVAlign::Top => {}
    }
}

fn tc_pr(sb: &mut String, cell: &TableCell) {
    let mut b = String::new();
    cell_props(&mut b, &cell.props);
    if cell.grid_span > 1 {
        let _ = write!(b, "<w:gridSpan w:val=\"{}\"/>", cell.grid_span);
    }
    match cell.v_merge {
        VMerge::Restart => b.push_str("<w:vMerge w:val=\"restart\"/>"),
        VMerge::Continue => b.push_str("<w:vMerge w:val=\"continue\"/>"),
        VMerge::None => {}
    }
    cell_look(&mut b, &cell.props);
    if let Some(m) = &cell.ins {
        b.push_str("<w:cellIns");
        mark_attrs(&mut b, m);
        b.push_str("/>");
    }
    if let Some(m) = &cell.del {
        b.push_str("<w:cellDel");
        mark_attrs(&mut b, m);
        b.push_str("/>");
    }
    if let Some(ch) = &cell.props.change {
        b.push_str("<w:tcPrChange");
        mark_attrs(&mut b, &ch.mark);
        b.push_str("><w:tcPr>");
        cell_props(&mut b, &ch.previous);
        cell_look(&mut b, &ch.previous);
        b.push_str("</w:tcPr></w:tcPrChange>");
    }
    if !b.is_empty() {
        let _ = write!(sb, "<w:tcPr>{b}</w:tcPr>");
    }
}

/// A set of four edges; an edge that is not set is not written.
fn borders(sb: &mut String, wrapper: &str, b: &BoxBorders) {
    let mut inner = String::new();
    for (side, bd) in [
        ("top", &b.top),
        ("left", &b.left),
        ("bottom", &b.bottom),
        ("right", &b.right),
    ] {
        border_edge(&mut inner, side, bd);
    }
    if !inner.is_empty() {
        let _ = write!(sb, "<w:{wrapper}>{inner}</w:{wrapper}>");
    }
}

fn border_edge(sb: &mut String, side: &str, bd: &Border) {
    if !bd.none && bd.style.is_empty() && bd.size_eighth_pt == 0 && bd.color.is_none() {
        return;
    }
    if bd.none {
        let _ = write!(sb, "<w:{side} w:val=\"nil\"/>");
        return;
    }
    let style = if bd.style.is_empty() {
        "single"
    } else {
        &bd.style
    };
    let _ = write!(sb, "<w:{side} w:val=\"{}\"", escape::attr(style));
    if bd.size_eighth_pt != 0 {
        let _ = write!(sb, " w:sz=\"{}\"", bd.size_eighth_pt);
    }
    if let Some(c) = bd.color {
        let _ = write!(sb, " w:color=\"{}\"", rgb_hex(c));
    }
    sb.push_str("/>");
}

fn shd(sb: &mut String, fill: Option<Color>) {
    if let Some(c) = fill {
        let _ = write!(sb, "<w:shd w:val=\"clear\" w:fill=\"{}\"/>", rgb_hex(c));
    }
}

fn numbering_level(sb: &mut String, ilvl: i64, lvl: &NumLevel) {
    let _ = write!(sb, "<w:lvl w:ilvl=\"{ilvl}\">");
    if let Some(start) = lvl.start {
        let _ = write!(sb, "<w:start w:val=\"{start}\"/>");
    }
    let _ = write!(sb, "<w:numFmt w:val=\"{}\"/>", num_fmt_val(lvl.format));
    if !lvl.text.is_empty() {
        let _ = write!(sb, "<w:lvlText w:val=\"{}\"/>", escape::attr(&lvl.text));
    }
    if lvl.indent_left.is_some() || lvl.hanging.is_some() {
        sb.push_str("<w:pPr><w:ind");
        if let Some(v) = lvl.indent_left {
            let _ = write!(sb, " w:left=\"{}\"", v.0);
        }
        if let Some(v) = lvl.hanging {
            let _ = write!(sb, " w:hanging=\"{}\"", v.0);
        }
        sb.push_str("/></w:pPr>");
    }
    sb.push_str("</w:lvl>");
}

fn numbering_xml(num: &Numbering) -> String {
    let mut sb = part_open("numbering");
    for (abs_id, levels) in &num.abstract_nums {
        let _ = write!(sb, "<w:abstractNum w:abstractNumId=\"{abs_id}\">");
        for (ilvl, lvl) in levels {
            numbering_level(&mut sb, *ilvl, lvl);
        }
        sb.push_str("</w:abstractNum>");
    }
    for (num_id, inst) in &num.instances {
        let _ = write!(sb, "<w:num w:numId=\"{num_id}\">");
        if let Some(id) = inst.abstract_id {
            let _ = write!(sb, "<w:abstractNumId w:val=\"{id}\"/>");
        }
        for (ilvl, ov) in &inst.overrides {
            let _ = write!(sb, "<w:lvlOverride w:ilvl=\"{ilvl}\">");
            if let Some(start) = ov.start {
                let _ = write!(sb, "<w:startOverride w:val=\"{start}\"/>");
            }
            if let Some(level) = &ov.level {
                numbering_level(&mut sb, *ilvl, level);
            }
            sb.push_str("</w:lvlOverride>");
        }
        sb.push_str("</w:num>");
    }
    sb.push_str("</w:numbering>\n");
    sb
}

/// The parts of the package of `doc`, in the order of the archive.
pub(crate) fn parts(doc: &Document) -> Result<Vec<(String, Vec<u8>)>, Error> {
    parts_for(doc, MAIN_PART)
}

/// The main part of a package that the writer makes.
pub(crate) const MAIN_PART: &str = "word/document.xml";

/// The parts of the package of `doc` with the main part at `main` (a
/// package read from a file keeps its name): the relationships of the main
/// part are relative to its directory. The package relationships part
/// names `word/document.xml`.
pub(crate) fn parts_for(doc: &Document, main: &str) -> Result<Vec<(String, Vec<u8>)>, Error> {
    DocWriter::new(doc, main).assemble()
}

/// The package of `doc`.
pub(crate) fn package(doc: &Document) -> Result<Vec<u8>, Error> {
    let parts = parts(doc)?;
    let (time, date) = omnidoc_zip::dos_time(2000, 1, 1, 0, 0, 0);
    let mut zw = omnidoc_zip::Writer::new();
    for (name, data) in &parts {
        zw.add_deflated(name.as_bytes(), data, time, date)
            .map_err(Error::TooLarge)?;
    }
    zw.finish().map_err(Error::TooLarge)
}

/// The curated style table of a new document: the
/// style ids that the reader maps back to headings, quotes, code and rules,
/// with the look of the DOCX export.
pub fn default_styles() -> Styles {
    let rgb = |r, g, b| Some(Color { r, g, b });
    let mut st = Styles {
        doc_default_run: RunProps {
            family: Some("Calibri".into()),
            size_half_pts: Some(22),
            ..RunProps::default()
        },
        doc_default_para: ParagraphProps {
            spacing_after: Some(Twips(160)),
            ..ParagraphProps::default()
        },
        by_id: BTreeMap::new(),
        default_para_id: "Normal".into(),
    };
    let mut add = |s: Style| {
        st.by_id.insert(s.id.clone(), s);
    };
    let style = |id: &str, name: &str, kind: &str, based_on: &str| Style {
        id: id.into(),
        name: name.into(),
        kind: kind.into(),
        based_on: based_on.into(),
        ..Style::default()
    };
    add(style("Normal", "Normal", "paragraph", ""));
    // The sizes of the heading scale (32/24/19/16/13/11 pt) in half points.
    for (i, sz) in [64, 48, 38, 32, 26, 22].into_iter().enumerate() {
        let n = i + 1;
        add(Style {
            para: ParagraphProps {
                spacing_before: Some(Twips(240)),
                spacing_after: Some(Twips(120)),
                ..ParagraphProps::default()
            },
            run: RunProps {
                bold: Some(true),
                size_half_pts: Some(sz),
                ..RunProps::default()
            },
            ..style(
                &format!("Heading{n}"),
                &format!("heading {n}"),
                "paragraph",
                "Normal",
            )
        });
    }
    add(Style {
        run: RunProps {
            bold: Some(true),
            ..RunProps::default()
        },
        ..style("Caption", "caption", "paragraph", "Normal")
    });
    add(Style {
        para: ParagraphProps {
            indent_left: Some(Twips(720)),
            ..ParagraphProps::default()
        },
        run: RunProps {
            color: rgb(0x59, 0x59, 0x59),
            ..RunProps::default()
        },
        ..style("Quote", "Quote", "paragraph", "Normal")
    });
    add(Style {
        para: ParagraphProps {
            indent_left: Some(Twips(720)),
            ..ParagraphProps::default()
        },
        ..style("ListParagraph", "List Paragraph", "paragraph", "Normal")
    });
    let courier = || Some("Courier New".to_string());
    add(Style {
        para: ParagraphProps {
            spacing_after: Some(Twips(0)),
            ..ParagraphProps::default()
        },
        run: RunProps {
            family: courier(),
            size_half_pts: Some(20),
            ..RunProps::default()
        },
        ..style("CodeBlock", "Code Block", "paragraph", "Normal")
    });
    add(Style {
        para: ParagraphProps {
            borders: Some(Box::new(BoxBorders {
                bottom: Border {
                    style: "single".into(),
                    size_eighth_pt: 6,
                    color: rgb(0xD8, 0xDE, 0xE4),
                    none: false,
                },
                ..BoxBorders::default()
            })),
            ..ParagraphProps::default()
        },
        ..style("HorizontalRule", "Horizontal Rule", "paragraph", "Normal")
    });
    add(Style {
        run: RunProps {
            family: courier(),
            ..RunProps::default()
        },
        ..style("CodeChar", "Code Char", "character", "")
    });
    // The inline-code style of pandoc and of HTML exports: a synonym of
    // CodeChar that other readers know.
    add(Style {
        run: RunProps {
            family: courier(),
            ..RunProps::default()
        },
        ..style("VerbatimChar", "Verbatim Char", "character", "")
    });
    add(Style {
        run: RunProps {
            color: rgb(0x05, 0x63, 0xC1),
            underline: Some(true),
            underline_style: "single".into(),
            ..RunProps::default()
        },
        ..style("Hyperlink", "Hyperlink", "character", "")
    });
    st
}

impl Document {
    /// Adds an image as the media part `word/media/<name>` with an image
    /// relationship, and returns the relationship id for a [`Drawing`]. A
    /// second add of one name gives the relationship of
    /// the first and keeps the first bytes.
    pub fn add_image(&mut self, name: &str, data: Vec<u8>) -> String {
        let part = format!("word/media/{name}");
        if self.media.contains_key(&part) {
            if let Some((id, _)) = self
                .rels
                .iter()
                .find(|(_, r)| r.kind == REL_IMAGE && r.target == part)
            {
                return id.clone();
            }
        }
        self.media.insert(part.clone(), data);
        let next = free_rel_num(&self.rels, next_rel_num(self.rels.keys()));
        let id = format!("rId{next}");
        self.rels.insert(
            id.clone(),
            Relationship {
                id: id.clone(),
                target: part,
                external: false,
                kind: REL_IMAGE.into(),
            },
        );
        id
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note_ref_doc(refs: &[RunContent]) -> Document {
        let content = refs
            .iter()
            .map(|c| {
                ParaChild::Run(Run {
                    content: c.clone(),
                    ..Run::default()
                })
            })
            .collect();
        let note = |id| Notes {
            by_id: BTreeMap::from([(id, Vec::new())]),
            ..Default::default()
        };
        Document {
            body: vec![Block::Paragraph(Paragraph {
                content,
                ..Paragraph::default()
            })],
            footnotes: Some(note(0)),
            endnotes: Some(note(0)),
            ..Document::default()
        }
    }

    #[test]
    fn line_rule_roundtrips_without_a_line_height() {
        for rule in [LineRule::Exact, LineRule::AtLeast] {
            let doc = Document {
                body: vec![Block::Paragraph(Paragraph {
                    props: ParagraphProps {
                        line_rule: rule,
                        ..Default::default()
                    },
                    ..Default::default()
                })],
                ..Default::default()
            };
            let reopened = Document::open_bytes(&doc.to_bytes().unwrap()).unwrap();
            assert_eq!(doc.body, reopened.body);
        }
    }

    // ECMA-376 Part 1 17.11.14 and 17.11.7: the `w:id` of a note reference
    // is an ST_DecimalNumber that names a note of the notes part; 0 is an id
    // like any other (Word gives its separator notes -1 and 0 only by
    // convention, and their `w:type` marks them). The writer writes each
    // reference that the model has, so a read of the result gives it again.
    #[test]
    fn note_reference_of_id_0_is_written() {
        let refs = [RunContent::FootnoteRef(0), RunContent::EndnoteRef(0)];
        let bytes = note_ref_doc(&refs).to_bytes().unwrap();
        let back = Document::open_bytes(&bytes).unwrap();
        let Some(Block::Paragraph(p)) = back.body.first() else {
            panic!("no paragraph: {:?}", back.body);
        };
        let got: Vec<&RunContent> = p
            .content
            .iter()
            .filter_map(|c| match c {
                ParaChild::Run(r) => Some(&r.content),
                _ => None,
            })
            .collect();
        assert_eq!(got, refs.iter().collect::<Vec<_>>());
    }

    // A new relationship id is one that the part does not have; the number
    // after the largest "rIdN" does not wrap to a negative number.
    #[test]
    fn new_relationship_ids_do_not_wrap() {
        let mut doc = Document::default();
        let max = format!("rId{}", i64::MAX);
        doc.rels.insert(
            max.clone(),
            Relationship {
                id: max,
                target: "x".into(),
                external: true,
                kind: "k".into(),
            },
        );
        let a = doc.add_image("a.png", vec![1]);
        let b = doc.add_image("b.png", vec![2]);
        assert_eq!(a, "rId9223372036854775808");
        assert_eq!(b, "rId9223372036854775809");
        let mut rels = BTreeMap::new();
        for n in [1, 2, u64::MAX] {
            let id = format!("rId{n}");
            rels.insert(
                id.clone(),
                Relationship {
                    id,
                    ..Relationship::default()
                },
            );
        }
        assert_eq!(free_rel_num(&rels, u64::MAX), 3);
        assert_eq!(free_rel_num(&rels, 2), 3);
    }

    // A hanging indent of the largest size is written as its magnitude; the
    // negation does not wrap.
    #[test]
    fn relationship_targets_are_relative_to_the_main_part() {
        assert_eq!(relative_to("word/", "word/media/a.png"), "media/a.png");
        assert_eq!(
            relative_to("word/", "customXml/item1.xml"),
            "../customXml/item1.xml"
        );
        assert_eq!(relative_to("", "word/media/a.png"), "word/media/a.png");
        assert_eq!(relative_to("doc/sub/", "doc/media/a.png"), "../media/a.png");
        assert_eq!(relative_to("doc/", "doc"), "../doc");
        assert_eq!(
            rels_part_name("word/document2.xml"),
            "word/_rels/document2.xml.rels"
        );
        assert_eq!(rels_part_name("main.xml"), "_rels/main.xml.rels");
    }

    #[test]
    fn hanging_indent_does_not_wrap() {
        let mut s = String::new();
        let p = ParagraphProps {
            first_line: Some(Twips(i64::MIN)),
            ..ParagraphProps::default()
        };
        ppr(&mut s, &p, true);
        assert!(s.contains("w:hanging=\"9223372036854775808\""), "{s}");
    }
}
