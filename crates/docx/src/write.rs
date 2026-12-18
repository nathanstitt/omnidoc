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

use crate::keep;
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

/// The relationships part of the part `name`: internal targets relative to
/// its directory.
fn rels_xml(name: &str, rels: &BTreeMap<String, Relationship>) -> String {
    let mut sb = String::from(XML_HEAD);
    sb.push_str(
        "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\n",
    );
    let mut ids: Vec<&String> = rels.keys().collect();
    ids.sort_by_key(|id| rel_order(id));
    for id in ids {
        let Some(rel) = rels.get(id) else {
            continue;
        };
        let target = if rel.external {
            rel.target.clone()
        } else {
            relative_to(part_dir(name), &rel.target)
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

fn part_open(root: &str) -> String {
    format!("{XML_HEAD}<w:{root} xmlns:w=\"{W_NS}\" xmlns:r=\"{R_NS}\">")
}

/// What a styles or numbering part that the writer writes from the model
/// loses.
const FORMATTING_LOSS: &str = "the markup that the model of the part does not read";

/// The content controls that each item is written in: its own (`own`
/// gives them), or, for an item with none of its own (kept XML, a comment
/// mark), those of the item before it that the next item with its own has
/// too.
fn sdt_plan<'k, T>(
    items: &'k [T],
    own: impl Fn(&'k T) -> Option<&'k Vec<SdtWrap>>,
) -> Vec<&'k [SdtWrap]> {
    let mut next: Vec<&[SdtWrap]> = vec![&[]; items.len()];
    let mut after: &[SdtWrap] = &[];
    for (i, item) in items.iter().enumerate().rev() {
        next[i] = after;
        if let Some(s) = own(item) {
            after = s;
        }
    }
    let mut out = Vec::with_capacity(items.len());
    let mut prev: &[SdtWrap] = &[];
    for (item, next) in items.iter().zip(next) {
        let want = match own(item) {
            Some(s) => s.as_slice(),
            None => &next[..common(prev, next)],
        };
        out.push(want);
        prev = want;
    }
    out
}

fn common(a: &[SdtWrap], b: &[SdtWrap]) -> usize {
    a.iter().zip(b).take_while(|(x, y)| x == y).count()
}

/// Closes the content controls of `from` that `to` does not have, and
/// opens those of `to` that are not open.
fn sdt_move(sb: &mut String, from: &[SdtWrap], to: &[SdtWrap]) {
    let c = common(from, to);
    for w in from[c..].iter().rev() {
        sb.push_str(&w.close);
    }
    for w in &to[c..] {
        sb.push_str(&w.open);
    }
}

/// The kept frame of an image with the values of `dr`: its size, image
/// and alt text set in it. `None` when the placement of `dr` (anchor, wrap,
/// alignment) changed, or the frame does not have the elements to set.
fn frame_xml(frame: &KeptFrame, dr: &Drawing) -> Option<String> {
    let read = &frame.read;
    if (read.anchored, read.wrap, &read.align_h) != (dr.anchored, dr.wrap, &dr.align_h) {
        return None;
    }
    let mut xml = frame.xml.clone();
    if (read.width_emu, read.height_emu) != (dr.width_emu, dr.height_emu) {
        let (cx, cy) = (dr.width_emu.to_string(), dr.height_emu.to_string());
        xml = keep::set_attr(&xml, "", "wp:extent", "cx", &cx)?;
        xml = keep::set_attr(&xml, "", "wp:extent", "cy", &cy)?;
        // The size of the picture in the frame, when it has one.
        if let Some(x) = keep::set_attr(&xml, "<pic:spPr", "a:ext", "cx", &cx) {
            xml = keep::set_attr(&x, "<pic:spPr", "a:ext", "cy", &cy)?;
        }
    }
    if read.description != dr.description {
        xml = keep::set_attr(&xml, "", "wp:docPr", "descr", &dr.description)?;
    }
    if read.title != dr.title {
        xml = keep::set_attr(&xml, "", "wp:docPr", "title", &dr.title)?;
    }
    if read.rel_id != dr.rel_id {
        xml = keep::set_attr(&xml, "", "a:blip", "r:embed", &dr.rel_id)?;
    }
    Some(xml)
}

const W_NS: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const R_NS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

/// Each prefix that a kept root declares, with its URI (the first one when
/// two roots bind it to two namespaces), but the default namespace.
fn root_bindings(doc: &Document) -> Vec<(String, String)> {
    let mut out: BTreeMap<String, String> = BTreeMap::new();
    for p in doc.source_formatting.parts.values() {
        if p.root.is_empty() {
            continue;
        }
        for (prefix, uri) in &p.bindings {
            if !prefix.is_empty() {
                out.entry(prefix.clone()).or_insert_with(|| uri.clone());
            }
        }
    }
    out.into_iter().collect()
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
    /// The relationships of the part that the writer writes now (first the
    /// main part, then each header, footer, notes and comments part in
    /// [`DocWriter::in_part`]): those of the model and those that the
    /// writer adds.
    rels: BTreeMap<String, Relationship>,
    /// The relationship of each hyperlink URL that the writer added to
    /// `rels`.
    link_rel: BTreeMap<String, String>,
    next_rel: u64,
    drawings: i64,
    /// The `docPr` ids of the kept frames written so far: a host that copies
    /// an image copies its frame, and the copy needs an id of its own.
    frame_ids: BTreeSet<i64>,
    /// What the part that the writer writes now loses of its source: the
    /// names of the elements and the kinds of markup.
    lost: BTreeSet<String>,
    /// What each part loses, by part name.
    notes: Vec<(String, String)>,
    /// The namespace declarations of the kept roots of all parts: a root
    /// declares them all, so that kept XML can move between parts.
    bindings: Vec<(String, String)>,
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
            drawings: keep::max_drawing_id(doc),
            frame_ids: BTreeSet::new(),
            lost: BTreeSet::new(),
            notes: Vec::new(),
            bindings: root_bindings(doc),
        }
    }

    /// `xml` of a kept frame, with a new `docPr` id above all the ids that
    /// the writer knows when an earlier frame has its id.
    fn unique_frame_id(&mut self, xml: String) -> String {
        let Some(id) = keep::docpr_ids(&xml).next() else {
            return xml;
        };
        if self.frame_ids.insert(id) {
            return xml;
        }
        let new = self.drawings + 1;
        match keep::set_attr(&xml, "", "wp:docPr", "id", &new.to_string()) {
            Some(changed) => {
                self.drawings = new;
                self.frame_ids.insert(new);
                changed
            }
            None => xml,
        }
    }

    /// The start tag of the root `w:{local}` of a part: the kept root of
    /// `role`, or the root of the writer; with the declarations of the
    /// other kept roots that it does not have.
    fn root(&self, role: &str, local: &str) -> String {
        let source = self
            .doc
            .source_formatting
            .parts
            .get(role)
            .filter(|p| !p.root.is_empty());
        let (mut tag, own) = match source {
            Some(p) => (p.root.clone(), p.bindings.clone()),
            None => (
                format!("<w:{local} xmlns:w=\"{W_NS}\" xmlns:r=\"{R_NS}\">"),
                vec![("r".into(), R_NS.into()), ("w".into(), W_NS.into())],
            ),
        };
        let mut extra = String::new();
        for (prefix, uri) in &self.bindings {
            if own.iter().any(|(p, _)| p == prefix) {
                continue;
            }
            let _ = write!(extra, " xmlns:{prefix}=\"{}\"", escape::attr(uri));
        }
        if !extra.is_empty() {
            let at = tag.len() - 1;
            tag.insert_str(at, &extra);
        }
        tag
    }

    /// Ends the part `name`: what it lost goes into the notes, with what
    /// the reader could not keep of `role`.
    fn end_part(&mut self, name: &str, role: &str) {
        if let Some(p) = self.doc.source_formatting.parts.get(role) {
            self.lost.extend(p.losses.iter().cloned());
        }
        for note in std::mem::take(&mut self.lost) {
            self.notes.push((name.to_string(), note));
        }
    }

    /// Writes the part `name` (`role` as in [`DocWriter::end_part`]) with
    /// `write`, with the relationships `rels` of that part in place of
    /// those of the main part, so that its drawings and hyperlinks name the
    /// ids of their own part. Adds the part to `parts`, and its
    /// relationships part when it has relationships.
    fn in_part(
        &mut self,
        parts: &mut Vec<(String, Vec<u8>)>,
        (name, role): (&str, &str),
        rels: &BTreeMap<String, Relationship>,
        write: impl FnOnce(&mut Self) -> Result<String, Error>,
    ) -> Result<(), Error> {
        let main_rels = std::mem::replace(&mut self.rels, rels.clone());
        let main_links = std::mem::take(&mut self.link_rel);
        let main_next = std::mem::replace(&mut self.next_rel, next_rel_num(rels.keys()));
        let written = write(self);
        let part_rels = std::mem::replace(&mut self.rels, main_rels);
        self.link_rel = main_links;
        self.next_rel = main_next;
        let xml = written?;
        self.end_part(name, role);
        parts.push((name.to_string(), xml.into_bytes()));
        if !part_rels.is_empty() {
            parts.push((
                rels_part_name(name),
                rels_xml(name, &part_rels).into_bytes(),
            ));
        }
        Ok(())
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
        let main = self.main;
        self.end_part(main, "document");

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
            let name = self.part_target(REL_STYLES, "word/styles.xml").to_string();
            let data = match &doc.source_formatting.styles {
                Some(source) if crate::parse::parse_styles(source)?.eq(st) => source.clone(),
                source => {
                    if source.is_some() {
                        self.notes.push((name.clone(), FORMATTING_LOSS.into()));
                    }
                    self.styles_xml(st).into_bytes()
                }
            };
            parts.push((name, data));
        }
        if let Some(num) = &doc.numbering {
            let name = self
                .part_target(REL_NUMBERING, "word/numbering.xml")
                .to_string();
            let data = match &doc.source_formatting.numbering {
                Some(source) if crate::parse::parse_numbering(source)?.eq(num) => source.clone(),
                source => {
                    if source.is_some() {
                        self.notes.push((name.clone(), FORMATTING_LOSS.into()));
                    }
                    numbering_xml(num).into_bytes()
                }
            };
            parts.push((name, data));
        }
        // The part names come from the main relationships, which `in_part`
        // replaces while it writes a part.
        let [footnotes, endnotes, comments_name] = self.story_names();
        if let Some(n) = &doc.footnotes {
            self.in_part(&mut parts, (&footnotes, "footnotes"), &n.rels, |w| {
                w.notes_xml(n, "footnotes", "footnote")
            })?;
        }
        if let Some(n) = &doc.endnotes {
            self.in_part(&mut parts, (&endnotes, "endnotes"), &n.rels, |w| {
                w.notes_xml(n, "endnotes", "endnote")
            })?;
        }
        if let Some(comments) = doc.comments.as_ref().filter(|c| !c.is_empty()) {
            let part = (comments_name.as_str(), "comments");
            self.in_part(&mut parts, part, &doc.comment_rels, |w| {
                w.comments_xml(comments)
            })?;
        }
        for (list, map, root) in [
            (headers, &doc.headers, "hdr"),
            (footers, &doc.footers, "ftr"),
        ] {
            for hp in list {
                let role = format!("{root}:{}", hp.rel_id);
                let Some(hf) = map.get(&hp.rel_id) else {
                    continue;
                };
                self.in_part(&mut parts, (&hp.name, &role), &hf.rels, |w| {
                    w.hdr_ftr_xml(hf, root, &role)
                })?;
            }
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

    /// The names of the footnotes, endnotes and comments parts: the targets
    /// of their main relationships (a package read from a file keeps its
    /// names), else the names of the writer.
    fn story_names(&self) -> [String; 3] {
        [
            (REL_FOOTNOTES, "word/footnotes.xml"),
            (REL_ENDNOTES, "word/endnotes.xml"),
            (REL_COMMENTS, "word/comments.xml"),
        ]
        .map(|(kind, fallback)| self.part_target(kind, fallback).to_string())
    }

    fn document_rels_xml(&self) -> String {
        rels_xml(self.main, &self.rels)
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
        let [footnotes, endnotes, comments] = self.story_names();
        if doc.footnotes.is_some() {
            over(&escape::attr(&footnotes), "footnotes+xml");
        }
        if doc.endnotes.is_some() {
            over(&escape::attr(&endnotes), "endnotes+xml");
        }
        if self.has_comments() {
            over(&escape::attr(&comments), "comments+xml");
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
        sb.push_str(&self.root("document", "document"));
        let doc = self.doc;
        if let Some(p) = doc.source_formatting.parts.get("document") {
            sb.push_str(&p.lead);
        }
        sb.push_str("<w:body>");
        self.blocks(&mut sb, &doc.body)?;
        sect_pr(&mut sb, &doc.section, &mut self.lost);
        sb.push_str("</w:body></w:document>\n");
        Ok(sb)
    }

    /// The block grammar of the body, cells, notes, comments, headers and
    /// footers.
    fn blocks(&mut self, sb: &mut String, blocks: &[Block]) -> Result<(), Error> {
        let plan = sdt_plan(blocks, |b| match b {
            Block::Paragraph(p) => Some(&keep::kept(&p.kept).sdt),
            Block::Table(t) => Some(&keep::kept(&t.kept).sdt),
            Block::Unknown(_) => None,
        });
        let mut open: &[SdtWrap] = &[];
        for (b, want) in blocks.iter().zip(plan) {
            sdt_move(sb, open, want);
            open = want;
            match b {
                Block::Paragraph(p) => self.paragraph(sb, p)?,
                Block::Table(t) => self.table(sb, t)?,
                Block::Unknown(xml) => sb.push_str(&xml.0),
            }
        }
        sdt_move(sb, open, &[]);
        Ok(())
    }

    fn paragraph(&mut self, sb: &mut String, p: &Paragraph) -> Result<(), Error> {
        let k = keep::kept(&p.kept);
        let _ = write!(sb, "<w:p{}>", k.attrs);
        let now = ppr_children(&p.props, true, &mut self.lost);
        props_element(sb, "pPr", &now, k, keep::PPR_ORDER, &mut self.lost);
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
        let plan = sdt_plan(children, |c| match c {
            ParaChild::Run(r) => Some(&keep::kept(&r.kept).sdt),
            ParaChild::Hyperlink(h) => Some(&keep::kept(&h.kept).sdt),
            ParaChild::Drawing(d) => Some(&keep::kept(&d.kept).sdt),
            ParaChild::Revision(rev) => Some(&keep::kept(&rev.kept).sdt),
            ParaChild::CommentStart(_) | ParaChild::CommentEnd(_) | ParaChild::Unknown(_) => None,
        });
        let mut open: &[SdtWrap] = &[];
        for (ch, want) in children.iter().zip(plan) {
            sdt_move(sb, open, want);
            open = want;
            match ch {
                ParaChild::Run(r) => run(sb, r, in_delete, &mut self.lost),
                ParaChild::Hyperlink(h) => self.hyperlink(sb, h, in_delete)?,
                ParaChild::Drawing(d) => self.drawing_run(sb, d)?,
                ParaChild::Revision(rev) => {
                    let (el, in_delete) = match rev.kind {
                        RevisionKind::Insert => ("ins", in_delete),
                        RevisionKind::Delete => ("del", true),
                    };
                    let _ = write!(sb, "<w:{el}");
                    rev_attrs(sb, rev.id, &rev.author, &rev.date);
                    sb.push_str(&keep::kept(&rev.kept).attrs);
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
        sdt_move(sb, open, &[]);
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
        sb.push_str(&keep::kept(&h.kept).attrs);
        sb.push('>');
        for r in &h.runs {
            run(sb, r, in_delete, &mut self.lost);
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
        let k = keep::kept(&dr.kept);
        let _ = write!(sb, "<w:r{}>", k.attrs);
        if !k.props.is_empty() {
            let _ = write!(sb, "<w:rPr>{}</w:rPr>", k.props.concat());
        }
        if let Some(frame) = &k.frame {
            if let Some(xml) = frame_xml(frame, dr) {
                let xml = self.unique_frame_id(xml);
                sb.push_str(&xml);
                sb.push_str("</w:r>");
                return Ok(());
            }
            self.lost.insert(format!(
                "the frame of image {} (its position, crop and effects)",
                dr.rel_id
            ));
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
        sb.push_str("<w:drawing>");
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
        let k = keep::kept(&t.kept);
        let _ = write!(sb, "<w:tbl{}>", k.attrs);
        let now = tbl_pr_children(&t.props);
        props_element(sb, "tblPr", &now, k, keep::TBL_ORDER, &mut self.lost);
        if !t.grid.is_empty() {
            sb.push_str("<w:tblGrid>");
            for w in &t.grid {
                let _ = write!(sb, "<w:gridCol w:w=\"{}\"/>", w.0);
            }
            sb.push_str("</w:tblGrid>");
        }
        sb.push_str(&k.lead);
        for row in &t.rows {
            let rk = keep::kept(&row.kept);
            let _ = write!(sb, "<w:tr{}>", rk.attrs);
            sb.push_str(&rk.lead);
            let now = tr_pr_children(&row.props);
            props_element(sb, "trPr", &now, rk, keep::TR_ORDER, &mut self.lost);
            for cell in &row.cells {
                let ck = keep::kept(&cell.kept);
                let _ = write!(sb, "<w:tc{}>", ck.attrs);
                let now = tc_pr_children(cell);
                props_element(sb, "tcPr", &now, ck, keep::TC_ORDER, &mut self.lost);
                if cell.blocks.is_empty() {
                    // A cell holds one block at least.
                    sb.push_str("<w:p/>");
                } else {
                    self.blocks(sb, &cell.blocks)?;
                }
                sb.push_str("</w:tc>");
                sb.push_str(&ck.tail);
            }
            sb.push_str("</w:tr>");
            sb.push_str(&rk.tail);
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
        let mut sb = format!("{XML_HEAD}{}", self.root(root, root));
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
        let mut sb = format!("{XML_HEAD}{}", self.root("comments", "comments"));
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

    fn hdr_ftr_xml(&mut self, hf: &HeaderFooter, root: &str, role: &str) -> Result<String, Error> {
        let mut sb = format!("{XML_HEAD}{}", self.root(role, root));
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
fn run(sb: &mut String, r: &Run, in_delete: bool, lost: &mut BTreeSet<String>) {
    if matches!(&r.content, RunContent::Text(t) if t.is_empty()) {
        return;
    }
    let k = keep::kept(&r.kept);
    let _ = write!(sb, "<w:r{}>", k.attrs);
    let now = rpr_children(&r.props, true);
    props_element(sb, "rPr", &now, k, keep::RPR_ORDER, lost);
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

/// A properties element `w:{name}` with the children `now` that the writer
/// gives for the model, merged with the children that the element had in
/// the source ([`keep::merge`]); not written when it has no children.
fn props_element(
    sb: &mut String,
    name: &str,
    now: &str,
    k: &Kept,
    order: &[&str],
    lost: &mut BTreeSet<String>,
) {
    let merged;
    let inner = if k.props.is_empty() && k.props_read.is_empty() {
        now
    } else {
        merged = keep::merge(&k.props, &k.props_read, now, order, lost);
        &merged
    };
    if !inner.is_empty() {
        let _ = write!(sb, "<w:{name}>{inner}</w:{name}>");
    }
}

/// Run properties in schema order. The previous state in a `w:rPrChange`
/// has no change of its own (`with_change` false).
fn rpr(sb: &mut String, p: &RunProps, with_change: bool) {
    let b = rpr_children(p, with_change);
    if !b.is_empty() {
        let _ = write!(sb, "<w:rPr>{b}</w:rPr>");
    }
}

/// The children of the `w:rPr` of `p`.
pub(crate) fn rpr_children(p: &RunProps, with_change: bool) -> String {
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
    b
}

/// Paragraph properties in schema order. With `with_change` the result is
/// in a `w:pPr`; the previous state of a `w:pPrChange` is written bare.
fn ppr(sb: &mut String, p: &ParagraphProps, with_change: bool) {
    let b = ppr_children(p, with_change, &mut BTreeSet::new());
    if b.is_empty() {
        return;
    }
    if with_change {
        let _ = write!(sb, "<w:pPr>{b}</w:pPr>");
    } else {
        sb.push_str(&b);
    }
}

/// The children of the `w:pPr` of `p`.
pub(crate) fn ppr_children(
    p: &ParagraphProps,
    with_change: bool,
    lost: &mut BTreeSet<String>,
) -> String {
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
        sect_pr(&mut b, s, lost);
    }
    if let Some(ch) = p.change.as_deref().filter(|_| with_change) {
        b.push_str("<w:pPrChange");
        mark_attrs(&mut b, &ch.mark);
        b.push_str("><w:pPr>");
        ppr(&mut b, &ch.previous, false);
        b.push_str("</w:pPr></w:pPrChange>");
    }
    b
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
fn sect_pr(sb: &mut String, s: &SectionProps, lost: &mut BTreeSet<String>) {
    let k = keep::kept(&s.kept);
    let _ = write!(sb, "<w:sectPr{}>", k.attrs);
    let now = sect_children(s);
    if k.props.is_empty() && k.props_read.is_empty() {
        sb.push_str(&now);
    } else {
        sb.push_str(&keep::merge(
            &k.props,
            &k.props_read,
            &now,
            keep::SECT_ORDER,
            lost,
        ));
    }
    sb.push_str("</w:sectPr>");
}

/// A `w:footnotePr` or `w:endnotePr` (`name`), its children in schema
/// order (§17.11.11).
fn note_pr(sb: &mut String, name: &str, p: &NoteProps) {
    let _ = write!(sb, "<w:{name}>");
    if !p.pos.is_empty() {
        let _ = write!(sb, "<w:pos w:val=\"{}\"/>", escape::attr(&p.pos));
    }
    if !p.num_fmt.is_empty() {
        let _ = write!(sb, "<w:numFmt w:val=\"{}\"/>", escape::attr(&p.num_fmt));
    }
    if let Some(start) = p.num_start {
        let _ = write!(sb, "<w:numStart w:val=\"{start}\"/>");
    }
    if !p.num_restart.is_empty() {
        let _ = write!(
            sb,
            "<w:numRestart w:val=\"{}\"/>",
            escape::attr(&p.num_restart)
        );
    }
    let _ = write!(sb, "</w:{name}>");
}

/// The children of the `w:sectPr` of `s`.
pub(crate) fn sect_children(s: &SectionProps) -> String {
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
        footnote_pr: s.footnote_pr.clone(),
        endnote_pr: s.endnote_pr.clone(),
        kept: s.kept.clone(),
    };
    let default = SectionProps {
        footnote_pr: s.footnote_pr.clone(),
        endnote_pr: s.endnote_pr.clone(),
        ..SectionProps::default()
    };
    let s = if *s == zero { &default } else { s };
    let mut sb = String::new();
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
    for (name, p) in [("footnotePr", &s.footnote_pr), ("endnotePr", &s.endnote_pr)] {
        if let Some(p) = p {
            note_pr(&mut sb, name, p);
        }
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
    sb.push_str("/>");
    sb
}

/// The children of the `w:tblPr` of `p`.
pub(crate) fn tbl_pr_children(p: &TableProps) -> String {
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
    b
}

/// The children of the `w:trPr` of `p`.
pub(crate) fn tr_pr_children(p: &RowProps) -> String {
    let mut b = String::new();
    if p.is_header {
        b.push_str("<w:tblHeader/>");
    }
    if p.height.0 != 0 {
        let _ = write!(b, "<w:trHeight w:val=\"{}\"/>", p.height.0);
    }
    b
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

/// The children of the `w:tcPr` of `cell`.
pub(crate) fn tc_pr_children(cell: &TableCell) -> String {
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
    b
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
    Ok(parts_noted(doc, main)?.0)
}

/// The parts as [`parts_for`] gives them, and for each part that the
/// writer writes from the model what it loses of its source (part name,
/// note).
pub(crate) type Noted = (Vec<(String, Vec<u8>)>, Vec<(String, String)>);

pub(crate) fn parts_noted(doc: &Document, main: &str) -> Result<Noted, Error> {
    let mut w = DocWriter::new(doc, main);
    let parts = w.assemble()?;
    Ok((parts, w.notes))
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
        add_image_to(&mut self.rels, &mut self.media, name, data)
    }

    /// As [`Document::add_image`], with the relationship in the
    /// relationships of the part `story`: a drawing in a header, a footer,
    /// a note or a comment names an id of its own part. `None` when the
    /// document does not have that part. The media part is shared: an add
    /// of a name that another part added gives a relationship to its
    /// bytes.
    pub fn add_image_in(&mut self, story: &Story, name: &str, data: Vec<u8>) -> Option<String> {
        let rels = match story {
            Story::Body => &mut self.rels,
            Story::Header(id) => &mut self.headers.get_mut(id)?.rels,
            Story::Footer(id) => &mut self.footers.get_mut(id)?.rels,
            Story::Footnotes => &mut self.footnotes.as_mut()?.rels,
            Story::Endnotes => &mut self.endnotes.as_mut()?.rels,
            Story::Comments => {
                self.comments.as_ref()?;
                &mut self.comment_rels
            }
        };
        Some(add_image_to(rels, &mut self.media, name, data))
    }
}

/// The media part `word/media/<name>` (the first bytes when it is there)
/// and an image relationship to it in `rels` (the one that is there, if
/// any).
fn add_image_to(
    rels: &mut BTreeMap<String, Relationship>,
    media: &mut BTreeMap<String, Vec<u8>>,
    name: &str,
    data: Vec<u8>,
) -> String {
    let part = format!("word/media/{name}");
    if media.contains_key(&part) {
        if let Some((id, _)) = rels
            .iter()
            .find(|(_, r)| r.kind == REL_IMAGE && r.target == part)
        {
            return id.clone();
        }
    }
    media.entry(part.clone()).or_insert(data);
    let next = free_rel_num(rels, next_rel_num(rels.keys()));
    let id = format!("rId{next}");
    rels.insert(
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
