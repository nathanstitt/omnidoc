//! The parts of a package to the model: the body, the styles, the
//! numbering, the notes and the other parts. Each reader takes the tokens
//! of one element to its end; an element of another namespace, or an
//! unknown one, is skipped. In the mode `keep_unknown`, such an element at
//! body, cell, paragraph, revision or run level is kept as a [`RawXml`]
//! node instead, and each element that the model reads keeps in a [`Kept`]
//! what the model does not read of it; each part keeps its root.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use omnidoc_xml::dom::{Token, Tokenizer, XmlError};
use omnidoc_xml::ns::{NsDecoder, NsToken, StartElement};

use crate::model::*;
use crate::package::Package;
use crate::{keep, write};
use crate::{Error, MAX_NESTING};

const W_NS: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const R_NS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/";

type Result<T> = std::result::Result<T, Error>;

fn malformed(context: &str, source: XmlError) -> Error {
    Error::MalformedXml {
        context: context.to_string(),
        source,
    }
}

pub(crate) fn parse_package(pkg: &Package, options: crate::ReadOptions) -> Result<Document> {
    let keep = options.keep_unknown;
    let main = pkg.main_document_part()?;
    let data = pkg
        .part(&main)
        .ok_or_else(|| Error::MissingPart(main.clone()))?;
    let mut doc = Document::default();
    parse_document(&data, &mut doc, keep)?;

    let styles = pkg.part_by_type(&main, &format!("{REL}styles"), "word/styles.xml");
    if let Some(data) = pkg.part(&styles) {
        doc.styles = Some(parse_styles(&data)?);
        doc.source_formatting.styles = Some(data);
    }
    let numbering = pkg.part_by_type(&main, &format!("{REL}numbering"), "word/numbering.xml");
    if let Some(data) = pkg.part(&numbering) {
        doc.numbering = Some(parse_numbering(&data)?);
        doc.source_formatting.numbering = Some(data);
    }
    doc.rels = pkg.all_rels(&main);
    doc.media = pkg.parts_with_prefix("word/media/");
    // A document has at most one main theme, settings part and font table.
    for (kind, content_type) in [
        (
            "theme",
            "application/vnd.openxmlformats-officedocument.theme+xml",
        ),
        (
            "settings",
            "application/vnd.openxmlformats-officedocument.wordprocessingml.settings+xml",
        ),
        (
            "fontTable",
            "application/vnd.openxmlformats-officedocument.wordprocessingml.fontTable+xml",
        ),
    ] {
        let Some(rel) = doc
            .rels
            .values()
            .find(|rel| !rel.external && rel.kind.strip_prefix(REL) == Some(kind))
        else {
            continue;
        };
        if let Some(data) = pkg.part(&rel.target) {
            doc.layout_parts.insert(
                rel.target.clone(),
                LayoutPart {
                    data,
                    content_type: content_type.into(),
                },
            );
        }
    }
    let mut sources = Vec::new();
    for (id, rel) in &doc.rels {
        let (root, map) = match rel.kind.strip_prefix(REL) {
            Some("header") => ("hdr", &mut doc.headers),
            Some("footer") => ("ftr", &mut doc.footers),
            _ => continue,
        };
        if let Some(data) = pkg.part(&rel.target) {
            let (mut hf, src) = parse_hdr_ftr(&data, root, keep)?;
            hf.rels = pkg.all_rels(&rel.target);
            map.insert(id.clone(), hf);
            sources.push((format!("{root}:{id}"), src));
        }
    }
    let footnotes = pkg.part_by_type(&main, &format!("{REL}footnotes"), "word/footnotes.xml");
    if let Some(data) = pkg.part(&footnotes) {
        let (mut notes, src) = parse_notes(&data, "footnote", keep)?;
        notes.rels = pkg.all_rels(&footnotes);
        doc.footnotes = Some(notes);
        sources.push(("footnotes".into(), src));
    }
    let endnotes = pkg.part_by_type(&main, &format!("{REL}endnotes"), "word/endnotes.xml");
    if let Some(data) = pkg.part(&endnotes) {
        let (mut notes, src) = parse_notes(&data, "endnote", keep)?;
        notes.rels = pkg.all_rels(&endnotes);
        doc.endnotes = Some(notes);
        sources.push(("endnotes".into(), src));
    }
    let comments = pkg.part_by_type(&main, &format!("{REL}comments"), "word/comments.xml");
    if let Some(data) = pkg.part(&comments) {
        let (comments_map, src) = parse_comments(&data, keep)?;
        doc.comments = Some(comments_map);
        doc.comment_rels = pkg.all_rels(&comments);
        sources.push(("comments".into(), src));
    }
    if keep {
        doc.source_formatting.parts.extend(sources);
    }
    doc.extra_parts = pkg.parts_with_prefix("customXml/");
    resolve_hyperlink_targets(&mut doc);
    Ok(doc)
}

/// Each external hyperlink gets the URL of its relationship, in the
/// relationships of its own part.
fn resolve_hyperlink_targets(doc: &mut Document) {
    fn children(list: &mut [ParaChild], rels: &BTreeMap<String, Relationship>) {
        for c in list {
            match c {
                ParaChild::Hyperlink(h) if h.target.is_empty() && !h.rel_id.is_empty() => {
                    if let Some(rel) = rels.get(&h.rel_id).filter(|r| r.external) {
                        h.target = rel.target.clone();
                    }
                }
                ParaChild::Revision(r) => children(&mut r.content, rels),
                _ => {}
            }
        }
    }
    fn blocks(list: &mut [Block], rels: &BTreeMap<String, Relationship>) {
        for b in list {
            match b {
                Block::Paragraph(p) => children(&mut p.content, rels),
                Block::Table(t) => {
                    for cell in t.rows.iter_mut().flat_map(|r| &mut r.cells) {
                        blocks(&mut cell.blocks, rels);
                    }
                }
                Block::Unknown(_) => {}
            }
        }
    }
    blocks(&mut doc.body, &doc.rels);
    for notes in [&mut doc.footnotes, &mut doc.endnotes]
        .into_iter()
        .flatten()
    {
        for list in notes.by_id.values_mut() {
            blocks(list, &notes.rels);
        }
    }
    for c in doc.comments.iter_mut().flat_map(|c| c.values_mut()) {
        blocks(&mut c.body, &doc.comment_rels);
    }
    for hf in doc.headers.values_mut().chain(doc.footers.values_mut()) {
        blocks(&mut hf.blocks, &hf.rels);
    }
}

// ------------------------------------------------------------ attributes

fn is_w(e: &StartElement) -> bool {
    e.name.space == W_NS
}

/// A `w:` attribute, or one with no prefix.
fn w_attr<'e>(e: &'e StartElement, local: &str) -> Option<&'e str> {
    e.attr_in(local, &[W_NS, ""])
}

fn w_str(e: &StartElement, local: &str) -> String {
    w_attr(e, local).unwrap_or_default().to_string()
}

fn w_val(e: &StartElement) -> &str {
    w_attr(e, "val").unwrap_or_default()
}

/// An `r:` attribute, or one with no prefix.
fn r_attr<'e>(e: &'e StartElement, local: &str) -> Option<&'e str> {
    e.attr_in(local, &[R_NS, ""])
}

/// The trimmed value as a decimal integer.
fn atoi(v: &str) -> Option<i64> {
    v.trim().parse().ok()
}

fn w_int(e: &StartElement, local: &str) -> Option<i64> {
    w_attr(e, local).and_then(atoi)
}

fn w_twips(e: &StartElement, local: &str) -> Option<Twips> {
    w_int(e, local).map(Twips)
}

fn on_off(v: &str) -> bool {
    matches!(
        omnidoc_xml::case::to_lower(v.trim()).as_str(),
        "" | "1" | "true" | "on" | "yes"
    )
}

fn justify(v: &str) -> Justify {
    match omnidoc_xml::case::to_lower(v.trim()).as_str() {
        "center" => Justify::Center,
        "right" | "end" => Justify::Right,
        "both" | "distribute" => Justify::Both,
        _ => Justify::Left,
    }
}

/// An RRGGBB colour; "auto" and other text are not a colour.
fn color(v: &str) -> Option<Color> {
    let v = v.trim();
    if v.len() != 6 || !v.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let n = u32::from_str_radix(v, 16).ok()?;
    Some(Color {
        r: (n >> 16) as u8,
        g: (n >> 8) as u8,
        b: n as u8,
    })
}

pub(crate) fn highlight_color(name: &str) -> Option<Color> {
    let (r, g, b) = match name {
        "yellow" => (0xFF, 0xFF, 0x00),
        "green" => (0x00, 0xFF, 0x00),
        "cyan" => (0x00, 0xFF, 0xFF),
        "magenta" => (0xFF, 0x00, 0xFF),
        "blue" => (0x00, 0x00, 0xFF),
        "red" => (0xFF, 0x00, 0x00),
        "darkBlue" => (0x00, 0x00, 0x8B),
        "darkCyan" => (0x00, 0x8B, 0x8B),
        "darkGreen" => (0x00, 0x64, 0x00),
        "darkMagenta" => (0x8B, 0x00, 0x8B),
        "darkRed" => (0x8B, 0x00, 0x00),
        "darkYellow" => (0x80, 0x80, 0x00),
        "darkGray" => (0xA9, 0xA9, 0xA9),
        "lightGray" => (0xD3, 0xD3, 0xD3),
        "black" => (0x00, 0x00, 0x00),
        "white" => (0xFF, 0xFF, 0xFF),
        _ => return None,
    };
    Some(Color { r, g, b })
}

fn revision_mark(e: &StartElement) -> RevisionMark {
    RevisionMark {
        id: w_int(e, "id").unwrap_or(0),
        author: w_str(e, "author"),
        date: w_str(e, "date"),
    }
}

fn shading(e: &StartElement) -> Option<Color> {
    color(w_attr(e, "fill").unwrap_or_default())
}

fn border(e: &StartElement) -> Border {
    let v = w_val(e);
    let none = matches!(v, "nil" | "none");
    Border {
        none,
        style: if none { String::new() } else { v.to_string() },
        size_eighth_pt: w_int(e, "sz").unwrap_or(0),
        color: color(w_attr(e, "color").unwrap_or_default()),
    }
}

/// The width of a `w:tblW` or `w:tcW`: a `pct` width or a `dxa` (or
/// untyped) width; a width of 0 is not set.
fn table_width(e: &StartElement) -> Option<TableWidth> {
    let v = w_int(e, "w").filter(|&v| v != 0)?;
    Some(if w_attr(e, "type") == Some("pct") {
        TableWidth::Pct(v)
    } else {
        TableWidth::Dxa(Twips(v))
    })
}

// ---------------------------------------------------------------- reader

struct Reader<'a> {
    dec: NsDecoder<'a>,
    /// The nesting of tables, content controls and revisions.
    depth: usize,
    /// Keep the unknown elements at body, paragraph and run level as
    /// [`RawXml`], and the markup that the model does not read in a
    /// [`Kept`] (else they are skipped).
    keep: bool,
    /// The bindings of the root of the part that the writer writes: kept
    /// XML does not declare them again.
    bound: Vec<(String, String)>,
    /// The content controls read so far, for their ids.
    sdts: u64,
    /// What the mode `keep_unknown` does not keep of the part.
    losses: BTreeSet<String>,
}

/// What a block context gives for one child element.
type Sect = Option<SectionProps>;

/// The bindings of the root element of each part that the writer writes: a
/// kept element does not declare them again.
const WRITER_BINDINGS: [(&str, &str); 2] = [("w", W_NS), ("r", R_NS)];

/// The children of a properties element that the writer gives, one text
/// each.
fn split(xml: &str) -> Vec<String> {
    keep::split_children(xml)
        .into_iter()
        .map(String::from)
        .collect()
}

/// `kept` when it is not empty.
fn boxed(kept: Kept) -> Option<Box<Kept>> {
    (kept != Kept::default()).then(|| Box::new(kept))
}

impl<'a> Reader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Reader::with(data, false)
    }

    fn with(data: &'a [u8], keep: bool) -> Self {
        Reader {
            dec: NsDecoder::new(data),
            depth: 0,
            keep,
            bound: WRITER_BINDINGS
                .iter()
                .map(|(p, u)| (p.to_string(), u.to_string()))
                .collect(),
            sdts: 0,
            losses: BTreeSet::new(),
        }
    }

    /// A reader of `data`, a fragment that [`Reader::wrapped`] made, in the
    /// mode and the scope of this one.
    fn sub<'b>(&self, data: &'b [u8]) -> Reader<'b> {
        let mut r = Reader::with(data, self.keep);
        r.bound = self.bound.clone();
        r.depth = self.depth;
        r
    }

    /// `xml` in an element that declares the bindings of the part root.
    fn wrapped(&self, xml: &str) -> String {
        let mut out = String::from("<x");
        for (prefix, uri) in &self.bound {
            let uri = omnidoc_xml::escape::attr(uri);
            if prefix.is_empty() {
                let _ = write!(out, " xmlns=\"{uri}\"");
            } else {
                let _ = write!(out, " xmlns:{prefix}=\"{uri}\"");
            }
        }
        let _ = write!(out, ">{xml}</x>");
        out
    }

    /// The XML of the element whose start was read last, to its end.
    fn capture(&mut self, context: &str) -> Result<String> {
        let bound: Vec<(&str, &str)> = self
            .bound
            .iter()
            .map(|(p, u)| (p.as_str(), u.as_str()))
            .collect();
        self.dec
            .capture_element_in(&bound)
            .map_err(|e| malformed(context, e))
    }

    /// The attributes of the start element read last that the model does
    /// not read (`read`: namespace and local name), as written, each after
    /// a space, with the declarations of their prefixes that the part root
    /// does not have; "" when the mode is not `keep_unknown`.
    fn unread_attrs(&self, read: &[(&str, &str)]) -> String {
        if !self.keep {
            return String::new();
        }
        let tag = self.dec.start_tag();
        let Some(Ok(Token::Start { attrs, .. })) = Tokenizer::new(tag.as_bytes()).next() else {
            return String::new();
        };
        let (mut decls, mut out) = (String::new(), String::new());
        let mut declared: Vec<String> = Vec::new();
        for a in attrs {
            if a.space == "xmlns" || (a.space.is_empty() && a.key == "xmlns") {
                continue;
            }
            let uri = match a.space.as_str() {
                "" => None,
                "xml" => Some("http://www.w3.org/XML/1998/namespace"),
                p => self.dec.binding(p),
            };
            if read.contains(&(uri.unwrap_or(""), a.key.as_str())) {
                continue;
            }
            // A prefix that is not bound has nothing to declare.
            let declare = uri.filter(|uri| {
                a.space != "xml"
                    && !declared.contains(&a.space)
                    && !self.bound.iter().any(|(p, u)| *p == a.space && u == uri)
            });
            if let Some(uri) = declare {
                let _ = write!(
                    decls,
                    " xmlns:{}=\"{}\"",
                    a.space,
                    omnidoc_xml::escape::attr(uri)
                );
                declared.push(a.space.clone());
            }
            let _ = write!(
                out,
                " {}=\"{}\"",
                a.full_key(),
                omnidoc_xml::escape::attr(&a.value)
            );
        }
        decls + &out
    }

    /// Notes what the mode `keep_unknown` does not keep of the part.
    fn lose(&mut self, what: impl Into<String>) {
        if self.keep {
            self.losses.insert(what.into());
        }
    }

    /// The root of a part, `w:{local}`, whose start was read last, in the
    /// mode `keep_unknown`: the start tag and its bindings, which kept XML
    /// then does not declare again. A root that binds `w` or `r` to
    /// another namespace is not kept.
    fn part_root(&mut self, local: &str) -> PartSource {
        let mut src = PartSource::default();
        if !self.keep {
            return src;
        }
        let tag = self.dec.start_tag();
        let named = tag
            .strip_prefix("<w:")
            .and_then(|rest| rest.strip_prefix(local))
            .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_whitespace() || c == '>'));
        let r = self.dec.binding("r");
        if !named
            || tag.ends_with("/>")
            || self.dec.binding("w") != Some(W_NS)
            || r.is_some_and(|u| u != R_NS)
        {
            return src;
        }
        let mut root = tag;
        let mut bindings = self.dec.bindings();
        if r.is_none() {
            root.insert_str(3 + local.len(), &format!(" xmlns:r=\"{R_NS}\""));
            bindings.push(("r".into(), R_NS.into()));
            bindings.sort_unstable();
        }
        self.bound = bindings.clone();
        src.root = root;
        src.bindings = bindings;
        src
    }

    /// The children of a properties element to its end, as
    /// [`Reader::children`] gives them. In the mode `keep_unknown` each
    /// child is also kept in `kept` as written, and `on` reads it from that
    /// text.
    fn props_children(
        &mut self,
        end: &str,
        kept: &mut Vec<String>,
        mut on: impl FnMut(&mut Reader<'_>, &StartElement) -> Result<bool>,
    ) -> Result<()> {
        if !self.keep {
            return self.children(end, on);
        }
        loop {
            match self.next(end)? {
                NsToken::Start(_) => {
                    let xml = self.capture(end)?;
                    let wrapped = self.wrapped(&xml);
                    let mut r = self.sub(wrapped.as_bytes());
                    r.next_start(end)?;
                    if let Some(s) = r.next_start(end)? {
                        if !on(&mut r, &s)? {
                            r.skip(end)?;
                        }
                    }
                    kept.push(xml);
                }
                NsToken::End(n) if n.local == end => return Ok(()),
                _ => {}
            }
        }
    }

    /// The element whose start was read last: its XML in the mode
    /// `keep_unknown`, else it is skipped and the result is `None`.
    fn unknown(&mut self, context: &str) -> Result<Option<RawXml>> {
        if !self.keep {
            self.skip(context)?;
            return Ok(None);
        }
        Ok(Some(RawXml(self.capture(context)?)))
    }

    fn unknown_block(&mut self, context: &str, blocks: &mut Vec<Block>) -> Result<()> {
        blocks.extend(self.unknown(context)?.map(Block::Unknown));
        Ok(())
    }

    fn unknown_child(&mut self, context: &str, children: &mut Vec<ParaChild>) -> Result<()> {
        children.extend(self.unknown(context)?.map(ParaChild::Unknown));
        Ok(())
    }

    fn next(&mut self, context: &str) -> Result<NsToken> {
        self.dec.next_token().map_err(|e| malformed(context, e))
    }

    fn skip(&mut self, context: &str) -> Result<()> {
        self.dec.skip().map_err(|e| malformed(context, e))
    }

    /// The next start element of a part at any depth; `None` at the end.
    fn next_start(&mut self, context: &str) -> Result<Option<StartElement>> {
        loop {
            match self.dec.token().map_err(|e| malformed(context, e))? {
                None => return Ok(None),
                Some(NsToken::Start(s)) => return Ok(Some(s)),
                Some(_) => {}
            }
        }
    }

    fn enter(&mut self) -> Result<()> {
        self.depth += 1;
        if self.depth > MAX_NESTING {
            return Err(Error::TooDeeplyNested);
        }
        Ok(())
    }

    fn leave(&mut self) {
        self.depth -= 1;
    }

    /// The `w:` children of an element to its end: `on` takes each start
    /// element and reports whether it read the element to its end (else it
    /// is skipped). The end element matches by local name, in any
    /// namespace.
    fn children(
        &mut self,
        end: &str,
        mut on: impl FnMut(&mut Self, &StartElement) -> Result<bool>,
    ) -> Result<()> {
        loop {
            match self.next(end)? {
                NsToken::Start(s) => {
                    if !on(self, &s)? {
                        self.skip(end)?;
                    }
                }
                NsToken::End(n) if n.local == end => return Ok(()),
                _ => {}
            }
        }
    }

    // ------------------------------------------------------------ blocks

    fn parse_body(&mut self, doc: &mut Document) -> Result<()> {
        loop {
            match self.next("body")? {
                NsToken::Start(s) => {
                    if !is_w(&s) {
                        self.unknown_block("body", &mut doc.body)?;
                        continue;
                    }
                    let sect = if s.name.local == "sectPr" {
                        Some(self.parse_sect_pr()?)
                    } else {
                        self.append_block(&s, &mut doc.body)?
                    };
                    if let Some(sect) = sect {
                        doc.section = sect.clone();
                        doc.sections.push(sect);
                    }
                }
                NsToken::End(n) if n.space == W_NS && n.local == "body" => return Ok(()),
                _ => {}
            }
        }
    }

    /// Appends a block child: a paragraph, a table, or the blocks of a
    /// content control; the section that a paragraph ends.
    fn append_block(&mut self, s: &StartElement, blocks: &mut Vec<Block>) -> Result<Sect> {
        match s.name.local.as_str() {
            "sdt" => {
                self.enter()?;
                let sect = if self.keep {
                    self.parse_sdt_kept_blocks(blocks)
                } else {
                    self.parse_sdt_blocks(blocks)
                };
                self.leave();
                sect
            }
            "p" => {
                let (p, sect) = self.parse_paragraph()?;
                blocks.push(Block::Paragraph(p));
                Ok(sect)
            }
            "tbl" => {
                self.enter()?;
                let t = self.parse_tbl();
                self.leave();
                blocks.push(Block::Table(t?));
                Ok(None)
            }
            _ => {
                self.unknown_block("block", blocks)?;
                Ok(None)
            }
        }
    }

    /// The blocks of `w:sdtContent` as if the control
    /// were not there.
    fn parse_sdt_blocks(&mut self, blocks: &mut Vec<Block>) -> Result<Sect> {
        let mut last = None;
        loop {
            match self.next("sdt")? {
                NsToken::Start(s) if is_w(&s) && s.name.local == "sdtContent" => {
                    loop {
                        match self.next("sdtContent")? {
                            NsToken::Start(c) => {
                                if !is_w(&c) {
                                    self.unknown_block("sdtContent", blocks)?;
                                    continue;
                                }
                                if let Some(sect) = self.append_block(&c, blocks)? {
                                    last = Some(sect);
                                }
                            }
                            NsToken::End(n) if n.local == "sdtContent" => break,
                            _ => {}
                        }
                    }
                    // The rest of the control, to its end.
                    loop {
                        if let NsToken::End(n) = self.next("sdt")? {
                            if n.local == "sdt" {
                                return Ok(last);
                            }
                        }
                    }
                }
                NsToken::Start(_) => self.skip("sdt")?,
                NsToken::End(n) if n.local == "sdt" => return Ok(last),
                _ => {}
            }
        }
    }

    /// A content control whose start was read last, in the mode
    /// `keep_unknown`: its markup to the start of the content, and from the
    /// end of the content. `content` reads the content.
    fn parse_sdt(&mut self, mut content: impl FnMut(&mut Self) -> Result<()>) -> Result<SdtWrap> {
        let attrs = self.unread_attrs(&[]);
        let (mut head, mut foot, mut content_attrs) = (String::new(), String::new(), None);
        loop {
            match self.next("sdt")? {
                NsToken::Start(s) if is_w(&s) && s.name.local == "sdtContent" => {
                    content_attrs = Some(self.unread_attrs(&[]));
                    content(self)?;
                }
                NsToken::Start(_) => {
                    let xml = self.capture("sdt")?;
                    if content_attrs.is_some() {
                        foot.push_str(&xml);
                    } else {
                        head.push_str(&xml);
                    }
                }
                NsToken::End(n) if n.local == "sdt" => break,
                _ => {}
            }
        }
        self.sdts += 1;
        let (open, close) = match content_attrs {
            Some(ca) => (
                format!("<w:sdt{attrs}>{head}<w:sdtContent{ca}>"),
                format!("</w:sdtContent>{foot}</w:sdt>"),
            ),
            None => (format!("<w:sdt{attrs}>{head}"), "</w:sdt>".into()),
        };
        Ok(SdtWrap {
            id: self.sdts,
            open,
            close,
        })
    }

    /// The blocks of a content control, in the mode `keep_unknown`: each
    /// paragraph and table keeps the control. A control with no paragraph
    /// or table is kept as XML.
    fn parse_sdt_kept_blocks(&mut self, blocks: &mut Vec<Block>) -> Result<Sect> {
        let from = blocks.len();
        let mut last = None;
        let wrap = self.parse_sdt(|r| loop {
            match r.next("sdtContent")? {
                NsToken::Start(c) => {
                    if !is_w(&c) {
                        r.unknown_block("sdtContent", blocks)?;
                        continue;
                    }
                    if let Some(sect) = r.append_block(&c, blocks)? {
                        last = Some(sect);
                    }
                }
                NsToken::End(n) if n.local == "sdtContent" => return Ok(()),
                _ => {}
            }
        })?;
        let mut tagged = 0;
        for b in &mut blocks[from..] {
            let kept = match b {
                Block::Paragraph(p) => &mut p.kept,
                Block::Table(t) => &mut t.kept,
                Block::Unknown(_) => continue,
            };
            keep::kept_mut(kept).sdt.insert(0, wrap.clone());
            tagged += 1;
        }
        if tagged == 0 {
            let inner: String = blocks
                .drain(from..)
                .filter_map(|b| match b {
                    Block::Unknown(x) => Some(x.0),
                    _ => None,
                })
                .collect();
            blocks.push(Block::Unknown(RawXml(format!(
                "{}{inner}{}",
                wrap.open, wrap.close
            ))));
        }
        Ok(last)
    }

    /// The blocks of a container (a header, a note, a comment) to its end.
    fn fill_blocks(&mut self, end: &str, blocks: &mut Vec<Block>) -> Result<()> {
        loop {
            match self.next(end)? {
                NsToken::Start(s) => {
                    if !is_w(&s) {
                        self.unknown_block(end, blocks)?;
                        continue;
                    }
                    self.append_block(&s, blocks)?;
                }
                NsToken::End(n) if n.local == end => return Ok(()),
                _ => {}
            }
        }
    }

    fn parse_paragraph(&mut self) -> Result<(Paragraph, Sect)> {
        let mut p = Paragraph::default();
        let mut kept = Kept {
            attrs: self.unread_attrs(&[]),
            ..Kept::default()
        };
        let mut sect = None;
        loop {
            match self.next("p")? {
                NsToken::Start(s) => {
                    if !is_w(&s) {
                        self.unknown_child("p", &mut p.content)?;
                        continue;
                    }
                    if s.name.local == "pPr" {
                        let (props, s, children) = self.parse_ppr()?;
                        p.props = props;
                        p.props.sect_pr = s.clone().map(Box::new);
                        kept.props = children;
                        sect = s;
                    } else {
                        let children = self.parse_para_child(&s)?;
                        p.content.extend(children);
                    }
                }
                NsToken::End(n) if n.local == "p" => break,
                _ => {}
            }
        }
        if self.keep {
            let read = write::ppr_children(&p.props, true, &mut BTreeSet::new());
            kept.props_read = split(&read);
            p.kept = boxed(kept);
        }
        Ok((p, sect))
    }

    /// A child of a paragraph: a run (with its drawings), a hyperlink (with
    /// the comment markers moved out of it), a revision, a comment marker,
    /// or the children of an inline content control. Another child is
    /// skipped.
    fn parse_para_child(&mut self, s: &StartElement) -> Result<Vec<ParaChild>> {
        match s.name.local.as_str() {
            "r" => {
                let (runs, drawings) = self.parse_run()?;
                let mut out: Vec<ParaChild> = runs.into_iter().map(ParaChild::Run).collect();
                out.extend(drawings.into_iter().map(ParaChild::Drawing));
                Ok(out)
            }
            "hyperlink" => {
                let (h, before, after) = self.parse_hyperlink(s)?;
                let mut out = before;
                out.push(ParaChild::Hyperlink(h));
                out.extend(after);
                Ok(out)
            }
            "ins" | "del" => {
                self.enter()?;
                let rev = self.parse_revision(s);
                self.leave();
                Ok(vec![ParaChild::Revision(rev?)])
            }
            "commentRangeStart" | "commentRangeEnd" => {
                let id = w_int(s, "id").unwrap_or(0);
                self.skip(&s.name.local)?;
                Ok(vec![if s.name.local == "commentRangeStart" {
                    ParaChild::CommentStart(id)
                } else {
                    ParaChild::CommentEnd(id)
                }])
            }
            "sdt" => {
                self.enter()?;
                let out = if self.keep {
                    self.parse_inline_sdt_kept()
                } else {
                    self.parse_inline_sdt()
                };
                self.leave();
                out
            }
            _ => {
                let mut out = Vec::new();
                self.unknown_child("p", &mut out)?;
                Ok(out)
            }
        }
    }

    /// The paragraph children of an inline `w:sdtContent`, as if the
    /// control were not there.
    fn parse_inline_sdt(&mut self) -> Result<Vec<ParaChild>> {
        let mut out = Vec::new();
        loop {
            match self.next("sdt")? {
                NsToken::Start(s) if is_w(&s) && s.name.local == "sdtContent" => {
                    loop {
                        match self.next("sdtContent")? {
                            NsToken::Start(c) => {
                                if !is_w(&c) {
                                    self.unknown_child("sdtContent", &mut out)?;
                                    continue;
                                }
                                let children = self.parse_para_child(&c)?;
                                out.extend(children);
                            }
                            NsToken::End(n) if n.local == "sdtContent" => break,
                            _ => {}
                        }
                    }
                    loop {
                        if let NsToken::End(n) = self.next("sdt")? {
                            if n.local == "sdt" {
                                return Ok(out);
                            }
                        }
                    }
                }
                NsToken::Start(_) => self.skip("sdt")?,
                NsToken::End(n) if n.local == "sdt" => return Ok(out),
                _ => {}
            }
        }
    }

    /// The paragraph children of an inline content control, in the mode
    /// `keep_unknown`: each run, link, image and revision keeps the
    /// control. A control with only kept XML in it is kept as XML.
    fn parse_inline_sdt_kept(&mut self) -> Result<Vec<ParaChild>> {
        let mut out = Vec::new();
        let wrap = self.parse_sdt(|r| loop {
            match r.next("sdtContent")? {
                NsToken::Start(c) => {
                    if !is_w(&c) {
                        r.unknown_child("sdtContent", &mut out)?;
                        continue;
                    }
                    let children = r.parse_para_child(&c)?;
                    out.extend(children);
                }
                NsToken::End(n) if n.local == "sdtContent" => return Ok(()),
                _ => {}
            }
        })?;
        let mut tagged = 0;
        for c in &mut out {
            let kept = match c {
                ParaChild::Run(r) => &mut r.kept,
                ParaChild::Hyperlink(h) => &mut h.kept,
                ParaChild::Drawing(d) => &mut d.kept,
                ParaChild::Revision(rev) => &mut rev.kept,
                ParaChild::CommentStart(_) | ParaChild::CommentEnd(_) | ParaChild::Unknown(_) => {
                    continue
                }
            };
            keep::kept_mut(kept).sdt.insert(0, wrap.clone());
            tagged += 1;
        }
        if tagged > 0 {
            return Ok(out);
        }
        if out.iter().all(|c| matches!(c, ParaChild::Unknown(_))) {
            let inner: String = out
                .into_iter()
                .filter_map(|c| match c {
                    ParaChild::Unknown(x) => Some(x.0),
                    _ => None,
                })
                .collect();
            let xml = format!("{}{inner}{}", wrap.open, wrap.close);
            return Ok(vec![ParaChild::Unknown(RawXml(xml))]);
        }
        self.lose("a content control around comment marks");
        Ok(out)
    }

    fn parse_revision(&mut self, start: &StartElement) -> Result<Revision> {
        let end = start.name.local.clone();
        let mut rev = Revision {
            kind: if end == "del" {
                RevisionKind::Delete
            } else {
                RevisionKind::Insert
            },
            id: w_int(start, "id").unwrap_or(0),
            author: w_str(start, "author"),
            date: w_str(start, "date"),
            content: Vec::new(),
            kept: boxed(Kept {
                attrs: self.unread_attrs(&[(W_NS, "id"), (W_NS, "author"), (W_NS, "date")]),
                ..Kept::default()
            }),
        };
        loop {
            match self.next(&end)? {
                NsToken::Start(s) => {
                    if !is_w(&s) {
                        self.unknown_child(&end, &mut rev.content)?;
                        continue;
                    }
                    let children = self.parse_para_child(&s)?;
                    rev.content.extend(children);
                }
                NsToken::End(n) if n.local == end => return Ok(rev),
                _ => {}
            }
        }
    }

    // -------------------------------------------------------- properties

    /// The properties and the section of a `w:pPr`, and its children as
    /// written (mode `keep_unknown`).
    fn parse_ppr(&mut self) -> Result<(ParagraphProps, Sect, Vec<String>)> {
        let mut props = ParagraphProps::default();
        let mut sect = None;
        let mut kept = Vec::new();
        self.props_children("pPr", &mut kept, |r, s| {
            if !is_w(s) {
                return Ok(false);
            }
            apply_ppr_child(&mut props, s);
            match s.name.local.as_str() {
                "sectPr" => sect = Some(r.parse_sect_pr()?),
                "numPr" => r.apply_num_pr(&mut props),
                "pBdr" => {
                    let b = r.parse_borders("pBdr")?;
                    if b != BoxBorders::default() {
                        props.borders = Some(Box::new(b));
                    }
                }
                "tabs" => r.apply_tabs(&mut props),
                "pPrChange" => {
                    let mut ch = ParaPropsChange {
                        mark: revision_mark(s),
                        previous: ParagraphProps::default(),
                    };
                    r.children("pPrChange", |r, s| {
                        if is_w(s) && s.name.local == "pPr" {
                            ch.previous = r.parse_ppr()?.0;
                            return Ok(true);
                        }
                        Ok(false)
                    })?;
                    props.change = Some(Box::new(ch));
                }
                _ => return Ok(false),
            }
            Ok(true)
        })?;
        Ok((props, sect, kept))
    }

    /// Reads the `w:ilvl` and `w:numId` of a `w:numPr` into `props`. An
    /// error ends the element; it stays in the decoder for the caller.
    fn apply_num_pr(&mut self, props: &mut ParagraphProps) {
        loop {
            match self.dec.next_token() {
                Err(_) => return,
                Ok(NsToken::Start(s)) => {
                    if is_w(&s) {
                        match s.name.local.as_str() {
                            "ilvl" => {
                                if let Some(v) = w_int(&s, "val") {
                                    props.ilvl = v;
                                }
                            }
                            "numId" => {
                                if let Some(v) = w_int(&s, "val") {
                                    props.num_id = Some(v);
                                }
                            }
                            _ => {}
                        }
                    }
                    let _ = self.dec.skip();
                }
                Ok(NsToken::End(n)) if n.local == "numPr" => return,
                Ok(_) => {}
            }
        }
    }

    /// Appends the `w:tab` stops of a `w:tabs` to `props`. An error ends the
    /// element; it stays in the decoder for the caller.
    fn apply_tabs(&mut self, props: &mut ParagraphProps) {
        loop {
            match self.dec.next_token() {
                Err(_) => return,
                Ok(NsToken::Start(s)) => {
                    if is_w(&s) && s.name.local == "tab" {
                        props.tab_stops.push(TabStop {
                            pos: w_twips(&s, "pos").unwrap_or_default(),
                            align: w_str(&s, "val"),
                        });
                    }
                    let _ = self.dec.skip();
                }
                Ok(NsToken::End(n)) if n.local == "tabs" => return,
                Ok(_) => {}
            }
        }
    }

    /// The properties of a `w:rPr`, with the previous properties of a
    /// `w:rPrChange`; and its children as written (mode `keep_unknown`).
    fn parse_rpr(&mut self) -> Result<(RunProps, Vec<String>)> {
        let mut props = RunProps::default();
        let mut kept = Vec::new();
        self.props_children("rPr", &mut kept, |r, s| {
            if !is_w(s) {
                return Ok(false);
            }
            if s.name.local == "rPrChange" {
                let mut ch = RunPropsChange {
                    mark: revision_mark(s),
                    previous: RunProps::default(),
                };
                r.children("rPrChange", |r, s| {
                    if is_w(s) && s.name.local == "rPr" {
                        ch.previous = r.parse_rpr()?.0;
                        return Ok(true);
                    }
                    Ok(false)
                })?;
                props.change = Some(Box::new(ch));
                return Ok(true);
            }
            apply_rpr_child(&mut props, s);
            Ok(false)
        })?;
        Ok((props, kept))
    }

    /// The four edges of a border element that ends at `end` (`start` and
    /// `end` are left and right).
    fn parse_borders(&mut self, end: &str) -> Result<BoxBorders> {
        let mut b = BoxBorders::default();
        self.children(end, |_, s| {
            if is_w(s) {
                let edge = border(s);
                match s.name.local.as_str() {
                    "top" => b.top = edge,
                    "bottom" => b.bottom = edge,
                    "left" | "start" => b.left = edge,
                    "right" | "end" => b.right = edge,
                    _ => {}
                }
            }
            Ok(false)
        })?;
        Ok(b)
    }

    fn parse_sect_pr(&mut self) -> Result<SectionProps> {
        let mut sect = SectionProps::default();
        let mut kept = Kept {
            attrs: self.unread_attrs(&[]),
            ..Kept::default()
        };
        self.props_children("sectPr", &mut kept.props, |r, s| {
            if !is_w(s) {
                return Ok(false);
            }
            match s.name.local.as_str() {
                "type" => sect.break_type = w_val(s).into(),
                "pgSz" => {
                    if let Some(v) = w_twips(s, "w") {
                        sect.page_w = v;
                    }
                    if let Some(v) = w_twips(s, "h") {
                        sect.page_h = v;
                    }
                }
                "pgMar" => {
                    for (key, field) in [
                        ("top", &mut sect.margin_top),
                        ("bottom", &mut sect.margin_bottom),
                        ("left", &mut sect.margin_left),
                        ("right", &mut sect.margin_right),
                        ("header", &mut sect.header),
                        ("footer", &mut sect.footer),
                        ("gutter", &mut sect.gutter),
                    ] {
                        if let Some(v) = w_twips(s, key) {
                            *field = v;
                        }
                    }
                }
                "headerReference" | "footerReference" => {
                    if matches!(w_attr(s, "type").unwrap_or_default(), "default" | "") {
                        if let Some(id) = r_attr(s, "id") {
                            if s.name.local == "headerReference" {
                                sect.header_ref_default = id.to_string();
                            } else {
                                sect.footer_ref_default = id.to_string();
                            }
                        }
                    }
                }
                "footnotePr" => {
                    sect.footnote_pr = Some(r.parse_note_pr("footnotePr")?);
                    return Ok(true);
                }
                "endnotePr" => {
                    sect.endnote_pr = Some(r.parse_note_pr("endnotePr")?);
                    return Ok(true);
                }
                _ => {}
            }
            Ok(false)
        })?;
        if self.keep {
            kept.props_read = split(&write::sect_children(&sect));
            sect.kept = boxed(kept);
        }
        Ok(sect)
    }

    /// The children of a `w:footnotePr` or `w:endnotePr` that the model
    /// reads; the `w:footnote`/`w:endnote` ids of the settings are not read.
    fn parse_note_pr(&mut self, end: &str) -> Result<NoteProps> {
        let mut p = NoteProps::default();
        self.children(end, |_, s| {
            if is_w(s) {
                match s.name.local.as_str() {
                    "pos" => p.pos = w_val(s).into(),
                    "numFmt" => p.num_fmt = w_val(s).into(),
                    "numStart" => p.num_start = w_int(s, "val"),
                    "numRestart" => p.num_restart = w_val(s).into(),
                    _ => {}
                }
            }
            Ok(false)
        })?;
        Ok(p)
    }

    // -------------------------------------------------------------- runs

    /// A `w:r`: the text between breaks and references as runs, and
    /// the drawings of the run.
    fn parse_run(&mut self) -> Result<(Vec<Run>, Vec<Drawing>)> {
        let mut props = RunProps::default();
        let mut kept = Kept {
            attrs: self.unread_attrs(&[]),
            ..Kept::default()
        };
        let mut text = String::new();
        let mut out = Vec::new();
        let mut drawings = Vec::new();
        let flush = |out: &mut Vec<Run>, text: &mut String, props: &RunProps| {
            if !text.is_empty() {
                out.push(Run {
                    props: props.clone(),
                    content: RunContent::Text(std::mem::take(text)),
                    kept: None,
                });
            }
        };
        loop {
            let s = match self.next("r")? {
                NsToken::Start(s) => s,
                NsToken::End(n) if n.local == "r" => {
                    flush(&mut out, &mut text, &props);
                    break;
                }
                _ => continue,
            };
            if s.name.space == "http://schemas.openxmlformats.org/markup-compatibility/2006"
                && s.name.local == "AlternateContent"
            {
                flush(&mut out, &mut text, &props);
                let xml = self
                    .dec
                    .capture_element()
                    .map_err(|e| malformed("AlternateContent", e))?;
                out.push(Run {
                    props: props.clone(),
                    content: RunContent::AlternateContent(AlternateContent(xml)),
                    kept: None,
                });
                continue;
            }
            if !is_w(&s) {
                if let Some(xml) = self.unknown("r")? {
                    flush(&mut out, &mut text, &props);
                    out.push(Run {
                        props: props.clone(),
                        content: RunContent::Unknown(xml),
                        kept: None,
                    });
                }
                continue;
            }
            let content = match s.name.local.as_str() {
                "rPr" => {
                    let (p, children) = self.parse_rpr()?;
                    props = p;
                    kept.props = children;
                    continue;
                }
                "t" | "delText" => {
                    let t = self.parse_text(&s.name.local)?;
                    text.push_str(&t);
                    continue;
                }
                "drawing" if self.keep => {
                    // A drawing that is not an image (a chart, a shape) is
                    // kept as it is.
                    match self.kept_drawing()? {
                        Ok(d) => drawings.push(d),
                        Err(xml) => {
                            flush(&mut out, &mut text, &props);
                            out.push(Run {
                                props: props.clone(),
                                content: RunContent::Unknown(xml),
                                kept: None,
                            });
                        }
                    }
                    continue;
                }
                "drawing" => {
                    if let Some(d) = self.parse_drawing()? {
                        drawings.push(d);
                    }
                    continue;
                }
                "tab" => {
                    text.push('\t');
                    self.skip("r")?;
                    continue;
                }
                "br" => Some(RunContent::Break(match w_attr(&s, "type") {
                    Some("page") => BreakKind::Page,
                    Some("column") => BreakKind::Column,
                    _ => BreakKind::Line,
                })),
                "footnoteReference" => w_int(&s, "id").map(RunContent::FootnoteRef),
                "endnoteReference" => w_int(&s, "id").map(RunContent::EndnoteRef),
                "commentReference" => w_int(&s, "id").map(RunContent::CommentRef),
                "separator" => Some(RunContent::NoteSep(NoteSep::Separator)),
                "continuationSeparator" => Some(RunContent::NoteSep(NoteSep::Continuation)),
                _ => None,
            };
            let content = match content {
                Some(c) => {
                    let read: &[(&str, &str)] = match s.name.local.as_str() {
                        "br" => &[(W_NS, "type")],
                        "separator" | "continuationSeparator" => &[],
                        _ => &[(W_NS, "id")],
                    };
                    if !self.unread_attrs(read).is_empty() {
                        self.lose(format!("attributes of w:{}", s.name.local));
                    }
                    self.skip("r")?;
                    Some(c)
                }
                // An element that the model does not read (or a reference
                // with no id).
                None => self.unknown("r")?.map(RunContent::Unknown),
            };
            if let Some(content) = content {
                flush(&mut out, &mut text, &props);
                out.push(Run {
                    props: props.clone(),
                    content,
                    kept: None,
                });
            }
        }
        if self.keep {
            kept.props_read = split(&write::rpr_children(&props, true));
            for d in &mut drawings {
                let k = keep::kept_mut(&mut d.kept);
                k.attrs = kept.attrs.clone();
                k.props = kept.props.clone();
            }
            let kept = boxed(kept);
            for r in &mut out {
                r.kept = kept.clone();
            }
        }
        Ok((out, drawings))
    }

    /// A `w:drawing` in the mode `keep_unknown`: the image, or the XML of a
    /// drawing that is not an image.
    fn kept_drawing(&mut self) -> Result<std::result::Result<Drawing, RawXml>> {
        let xml = self.capture("drawing")?;
        // The fragment in an element that binds what it does not declare.
        let wrapped = self.wrapped(&xml);
        let mut r = Reader::new(wrapped.as_bytes());
        r.next_start("drawing")?;
        r.next_start("drawing")?;
        Ok(match r.parse_drawing()? {
            Some(mut d) => {
                d.kept = Some(Box::new(Kept {
                    frame: Some(KeptFrame {
                        read: Box::new(d.clone()),
                        xml,
                    }),
                    ..Kept::default()
                }));
                Ok(d)
            }
            None => Err(RawXml(xml)),
        })
    }

    /// The character data of a `w:t` as it is (`xml:space` is not read).
    fn parse_text(&mut self, end: &str) -> Result<String> {
        let mut out = String::new();
        loop {
            match self.next(end)? {
                NsToken::Text(t) => out.push_str(&t),
                NsToken::End(n) if n.local == end => return Ok(out),
                _ => {}
            }
        }
    }

    /// A `w:drawing`: the elements are matched by local name in any
    /// namespace. `None` when there is no `blip` with an `embed`.
    fn parse_drawing(&mut self) -> Result<Option<Drawing>> {
        let mut dr = Drawing::default();
        let mut has_blip = false;
        let mut in_position_h = false;
        let mut in_align = false;
        loop {
            match self.next("drawing")? {
                NsToken::Start(s) => match s.name.local.as_str() {
                    "anchor" => dr.anchored = true,
                    "extent" => {
                        if let Some(v) = attr_i64(&s, "cx") {
                            dr.width_emu = v;
                        }
                        if let Some(v) = attr_i64(&s, "cy") {
                            dr.height_emu = v;
                        }
                    }
                    "blip" => {
                        if let Some(id) = r_attr(&s, "embed") {
                            dr.rel_id = id.to_string();
                            has_blip = true;
                        }
                    }
                    "docPr" => {
                        if let Some(v) = w_attr(&s, "descr") {
                            dr.description = v.to_string();
                        }
                        if let Some(v) = w_attr(&s, "title") {
                            dr.title = v.to_string();
                        }
                    }
                    "wrapSquare" => dr.wrap = Some(Wrap::Square),
                    "wrapTopAndBottom" => dr.wrap = Some(Wrap::TopAndBottom),
                    "wrapTight" => dr.wrap = Some(Wrap::Tight),
                    "wrapThrough" => dr.wrap = Some(Wrap::Through),
                    "wrapNone" => dr.wrap = Some(Wrap::None),
                    "positionH" => in_position_h = true,
                    "align" => in_align = in_position_h,
                    _ => {}
                },
                NsToken::Text(t) if in_align => {
                    let v = t.trim();
                    if !v.is_empty() {
                        dr.align_h = v.to_string();
                    }
                }
                NsToken::End(n) => match n.local.as_str() {
                    "align" => in_align = false,
                    "positionH" => in_position_h = false,
                    "drawing" => return Ok(has_blip.then_some(dr)),
                    _ => {}
                },
                _ => {}
            }
        }
    }

    /// A `w:hyperlink`: the runs, and the comment markers in the link
    /// moved to before and after it.
    fn parse_hyperlink(
        &mut self,
        start: &StartElement,
    ) -> Result<(Hyperlink, Vec<ParaChild>, Vec<ParaChild>)> {
        let mut h = Hyperlink {
            rel_id: r_attr(start, "id").unwrap_or_default().to_string(),
            anchor: w_attr(start, "anchor").unwrap_or_default().to_string(),
            kept: boxed(Kept {
                attrs: self.unread_attrs(&[(R_NS, "id"), (W_NS, "anchor")]),
                ..Kept::default()
            }),
            ..Hyperlink::default()
        };
        let (mut before, mut after) = (Vec::new(), Vec::new());
        self.children("hyperlink", |r, s| {
            let local = if is_w(s) { s.name.local.as_str() } else { "" };
            match local {
                "r" => {
                    let (runs, _) = r.parse_run()?;
                    h.runs.extend(runs);
                    return Ok(true);
                }
                "commentRangeStart" => {
                    if let Some(id) = w_int(s, "id") {
                        before.push(ParaChild::CommentStart(id));
                    }
                }
                "commentRangeEnd" => {
                    if let Some(id) = w_int(s, "id") {
                        after.push(ParaChild::CommentEnd(id));
                    }
                }
                _ => r.lose("the elements in a hyperlink that are not runs"),
            }
            Ok(false)
        })?;
        Ok((h, before, after))
    }

    // ------------------------------------------------------------ tables

    fn parse_tbl(&mut self) -> Result<Table> {
        let mut tb = Table::default();
        let mut kept = Kept {
            attrs: self.unread_attrs(&[]),
            ..Kept::default()
        };
        self.children("tbl", |r, s| {
            let local = if is_w(s) { s.name.local.as_str() } else { "" };
            match local {
                "tblGrid" => {
                    let mut grid = Vec::new();
                    r.children("tblGrid", |r, s| {
                        if is_w(s) && s.name.local == "gridCol" {
                            if let Some(v) = w_twips(s, "w") {
                                grid.push(v);
                            }
                        } else {
                            r.lose(format!("{} in a table grid", s.name.local));
                        }
                        Ok(false)
                    })?;
                    tb.grid = grid;
                }
                "tblPr" => (tb.props, kept.props) = r.parse_tbl_pr()?,
                "tr" => {
                    let row = r.parse_tr()?;
                    tb.rows.push(row);
                }
                // In the mode `keep_unknown`, an element between the rows
                // goes with the row before it.
                _ if r.keep => {
                    let xml = r.capture("tbl")?;
                    match tb.rows.last_mut() {
                        Some(row) => keep::kept_mut(&mut row.kept).tail.push_str(&xml),
                        None => kept.lead.push_str(&xml),
                    }
                }
                _ => return Ok(false),
            }
            Ok(true)
        })?;
        if self.keep {
            kept.props_read = split(&write::tbl_pr_children(&tb.props));
            tb.kept = boxed(kept);
        }
        Ok(tb)
    }

    fn parse_tbl_pr(&mut self) -> Result<(TableProps, Vec<String>)> {
        let mut props = TableProps::default();
        let mut kept = Vec::new();
        self.props_children("tblPr", &mut kept, |r, s| {
            if !is_w(s) {
                return Ok(false);
            }
            match s.name.local.as_str() {
                "tblStyle" => props.style_id = w_val(s).to_owned(),
                "tblW" => props.width = table_width(s),
                "jc" => props.justify = justify(w_val(s)),
                "tblBorders" => {
                    props.borders = r.parse_borders("tblBorders")?;
                    return Ok(true);
                }
                "shd" => props.shading = shading(s),
                "tblLayout" if w_attr(s, "type") == Some("fixed") => props.layout_fixed = true,
                _ => {}
            }
            Ok(false)
        })?;
        Ok((props, kept))
    }

    fn parse_tr(&mut self) -> Result<TableRow> {
        let mut row = TableRow::default();
        let mut kept = Kept {
            attrs: self.unread_attrs(&[]),
            ..Kept::default()
        };
        self.children("tr", |r, s| {
            let local = if is_w(s) { s.name.local.as_str() } else { "" };
            match local {
                "trPr" => {
                    r.props_children("trPr", &mut kept.props, |_, s| {
                        if is_w(s) {
                            match s.name.local.as_str() {
                                "tblHeader" => row.props.is_header = on_off(w_val(s)),
                                "trHeight" => {
                                    if let Some(v) = w_twips(s, "val") {
                                        row.props.height = v;
                                    }
                                }
                                _ => {}
                            }
                        }
                        Ok(false)
                    })?;
                }
                "tc" => {
                    let cell = r.parse_tc()?;
                    row.cells.push(cell);
                }
                // In the mode `keep_unknown`, `w:tblPrEx` and an element
                // between the cells go with the cell before it (or the
                // start of the row).
                _ if r.keep => {
                    let xml = r.capture("tr")?;
                    match row.cells.last_mut() {
                        Some(cell) => keep::kept_mut(&mut cell.kept).tail.push_str(&xml),
                        None => kept.lead.push_str(&xml),
                    }
                }
                _ => return Ok(false),
            }
            Ok(true)
        })?;
        if self.keep {
            kept.props_read = split(&write::tr_pr_children(&row.props));
            row.kept = boxed(kept);
        }
        Ok(row)
    }

    fn parse_tc(&mut self) -> Result<TableCell> {
        let mut cell = TableCell::default();
        let mut kept = Kept {
            attrs: self.unread_attrs(&[]),
            ..Kept::default()
        };
        loop {
            match self.next("tc")? {
                NsToken::Start(s) => {
                    if !is_w(&s) {
                        self.unknown_block("tc", &mut cell.blocks)?;
                        continue;
                    }
                    if s.name.local == "tcPr" {
                        kept.props = self.parse_tc_pr(&mut cell)?;
                    } else {
                        self.append_block(&s, &mut cell.blocks)?;
                    }
                }
                NsToken::End(n) if n.local == "tc" => break,
                _ => {}
            }
        }
        if self.keep {
            kept.props_read = split(&write::tc_pr_children(&cell));
            cell.kept = boxed(kept);
        }
        Ok(cell)
    }

    /// A `w:tcPr`: the properties, the span, the vertical merge and the
    /// revision marks of a cell; and its children as written (mode
    /// `keep_unknown`).
    fn parse_tc_pr(&mut self, cell: &mut TableCell) -> Result<Vec<String>> {
        let mut kept = Vec::new();
        self.props_children("tcPr", &mut kept, |r, s| {
            if !is_w(s) {
                return Ok(false);
            }
            match s.name.local.as_str() {
                "gridSpan" => {
                    if let Some(v) = w_int(s, "val").filter(|&v| v > 0) {
                        cell.grid_span = v;
                    }
                }
                // A `w:vMerge` with no value continues the merge
                // (ECMA-376 §17.4.85).
                "vMerge" => {
                    cell.v_merge = match w_attr(s, "val") {
                        None | Some("continue") => VMerge::Continue,
                        Some(_) => VMerge::Restart,
                    }
                }
                "tcW" => {
                    // A cell keeps only a `dxa` width.
                    if let Some(TableWidth::Dxa(w)) = table_width(s) {
                        cell.props.width_dxa = Some(w);
                    }
                }
                "vAlign" => {
                    cell.props.v_align = match w_val(s) {
                        "center" => CellVAlign::Center,
                        "bottom" => CellVAlign::Bottom,
                        _ => CellVAlign::Top,
                    }
                }
                "tcBorders" => {
                    cell.props.borders = r.parse_borders("tcBorders")?;
                    return Ok(true);
                }
                "shd" => cell.props.shading = shading(s),
                "cellIns" => cell.ins = Some(revision_mark(s)),
                "cellDel" => cell.del = Some(revision_mark(s)),
                "tcPrChange" => {
                    let mut ch = CellPropsChange {
                        mark: revision_mark(s),
                        previous: CellProps::default(),
                    };
                    r.children("tcPrChange", |r, s| {
                        if is_w(s) && s.name.local == "tcPr" {
                            let mut prev = TableCell::default();
                            r.parse_tc_pr(&mut prev)?;
                            ch.previous = prev.props;
                            return Ok(true);
                        }
                        Ok(false)
                    })?;
                    cell.props.change = Some(Box::new(ch));
                    return Ok(true);
                }
                _ => {}
            }
            Ok(false)
        })?;
        Ok(kept)
    }
}

/// An `int64` attribute by local name in any namespace (the first one).
fn attr_i64(e: &StartElement, local: &str) -> Option<i64> {
    atoi(e.attr_any(local)?)
}

/// Applies a child of a `w:pPr` whose properties are attributes of the one
/// element.
fn apply_ppr_child(props: &mut ParagraphProps, e: &StartElement) {
    match e.name.local.as_str() {
        "pStyle" => props.style_id = w_val(e).to_string(),
        "jc" => props.justify = Some(justify(w_val(e))),
        "pageBreakBefore" => props.page_break_before = on_off(w_val(e)),
        "spacing" => {
            if let Some(v) = w_twips(e, "before") {
                props.spacing_before = Some(v);
            }
            if let Some(v) = w_twips(e, "after") {
                props.spacing_after = Some(v);
            }
            if let Some(v) = w_twips(e, "line") {
                props.line = Some(v);
                props.line_rule = LineRule::Auto;
            }
            if let Some(rule) = w_attr(e, "lineRule") {
                props.line_rule = match rule {
                    "exact" => LineRule::Exact,
                    "atLeast" => LineRule::AtLeast,
                    _ => LineRule::Auto,
                };
            }
        }
        "ind" => {
            if let Some(v) = w_twips(e, "left") {
                props.indent_left = Some(v);
            }
            if let Some(v) = w_twips(e, "right") {
                props.indent_right = Some(v);
            }
            if let Some(v) = w_twips(e, "firstLine") {
                props.first_line = Some(v);
            }
            // `hanging` is an ST_TwipsMeasure, a non-negative number; a
            // negative one is not a valid value and is not read.
            if let Some(v) = w_int(e, "hanging").filter(|v| *v >= 0) {
                props.first_line = Some(Twips(-v));
            }
        }
        "framePr" => {
            props.frame = Some(Box::new(FramePr {
                drop_cap: w_str(e, "dropCap"),
                lines: w_int(e, "lines").unwrap_or(0),
                wrap: w_str(e, "wrap"),
                h_anchor: w_str(e, "hAnchor"),
                v_anchor: w_str(e, "vAnchor"),
                w: w_twips(e, "w").unwrap_or_default(),
                h: w_twips(e, "h").unwrap_or_default(),
                h_space: w_twips(e, "hSpace").unwrap_or_default(),
            }))
        }
        _ => {}
    }
}

/// Applies a child of a `w:rPr` (bold, italic, underline, size, colour,
/// fonts and the other run properties) to `props`.
fn apply_rpr_child(props: &mut RunProps, e: &StartElement) {
    match e.name.local.as_str() {
        "b" => props.bold = Some(on_off(w_val(e))),
        "i" => props.italic = Some(on_off(w_val(e))),
        "u" => {
            // A `w:u` with no value is a single underline.
            let v = w_val(e);
            let on = v != "none" && v != "off";
            props.underline = Some(on);
            if on && !v.is_empty() {
                props.underline_style = v.to_string();
            }
            if let Some(c) = color(w_attr(e, "color").unwrap_or_default()) {
                props.underline_color = Some(c);
            }
        }
        "sz" => {
            if let Some(v) = w_int(e, "val") {
                props.size_half_pts = Some(v);
            }
        }
        "color" => {
            if let Some(c) = color(w_val(e)) {
                props.color = Some(c);
            }
        }
        "rFonts" => {
            let family = w_attr(e, "ascii")
                .filter(|v| !v.is_empty())
                .or_else(|| w_attr(e, "hAnsi").filter(|v| !v.is_empty()));
            if let Some(f) = family {
                props.family = Some(f.to_string());
            }
        }
        "rStyle" => props.style_id = w_val(e).to_string(),
        "strike" | "dstrike" => props.strike = Some(on_off(w_val(e))),
        "vertAlign" => {
            props.vert_align = match w_val(e) {
                "superscript" => VertAlign::Superscript,
                "subscript" => VertAlign::Subscript,
                _ => VertAlign::Baseline,
            }
        }
        "highlight" => {
            if let Some(c) = highlight_color(w_val(e)) {
                props.highlight = Some(c);
                props.highlight_name = w_val(e).to_string();
            }
        }
        "caps" => props.caps = Some(on_off(w_val(e))),
        "smallCaps" => props.small_caps = Some(on_off(w_val(e))),
        "shd" => props.shading = shading(e),
        _ => {}
    }
}

// ----------------------------------------------------------------- parts

impl Reader<'_> {
    /// The root of the part when `s`, the start read last, is `w:{local}`.
    fn root_of(&mut self, s: &StartElement, local: &str) -> PartSource {
        if is_w(s) && s.name.local == local {
            self.part_root(local)
        } else {
            PartSource::default()
        }
    }

    /// `src` with what the mode `keep_unknown` did not keep of the part.
    fn finish(&mut self, mut src: PartSource) -> PartSource {
        src.losses = std::mem::take(&mut self.losses).into_iter().collect();
        src
    }
}

fn parse_document(data: &[u8], doc: &mut Document, keep: bool) -> Result<()> {
    let mut r = Reader::with(data, keep);
    let mut src = PartSource::default();
    let mut first = true;
    while let Some(s) = r.next_start("document")? {
        if first {
            first = false;
            src = r.root_of(&s, "document");
            if !src.root.is_empty() {
                break;
            }
        }
        if is_w(&s) && s.name.local == "body" {
            r.parse_body(doc)?;
        }
    }
    if !src.root.is_empty() {
        // The children of the kept root: the body, and the elements before
        // it (`w:background`), which are kept as they are.
        loop {
            match r.dec.token().map_err(|e| malformed("document", e))? {
                None => break,
                Some(NsToken::Start(s)) if is_w(&s) && s.name.local == "body" => {
                    r.parse_body(doc)?;
                }
                Some(NsToken::Start(_)) => src.lead.push_str(&r.capture("document")?),
                Some(_) => {}
            }
        }
    }
    if keep {
        let src = r.finish(src);
        doc.source_formatting.parts.insert("document".into(), src);
    }
    Ok(())
}

/// A header or footer part; `root` is "hdr" or "ftr".
fn parse_hdr_ftr(data: &[u8], root: &str, keep: bool) -> Result<(HeaderFooter, PartSource)> {
    let mut r = Reader::with(data, keep);
    let mut hf = HeaderFooter::default();
    let mut src = PartSource::default();
    while let Some(s) = r.next_start(root)? {
        if is_w(&s) && s.name.local == root {
            src = r.root_of(&s, root);
            r.fill_blocks(root, &mut hf.blocks)?;
            break;
        }
    }
    Ok((hf, r.finish(src)))
}

/// A footnotes or endnotes part; `element` is "footnote" or "endnote".
fn parse_notes(data: &[u8], element: &str, keep: bool) -> Result<(Notes, PartSource)> {
    let mut r = Reader::with(data, keep);
    let mut notes = Notes::default();
    let context = format!("{element}s");
    let mut src = None;
    while let Some(s) = r.next_start(&context)? {
        if src.is_none() {
            src = Some(r.root_of(&s, &context));
        }
        if is_w(&s) && s.name.local == element {
            if !r.unread_attrs(&[(W_NS, "id"), (W_NS, "type")]).is_empty() {
                r.lose(format!("attributes of w:{element}"));
            }
            let mut blocks = Vec::new();
            r.fill_blocks(element, &mut blocks)?;
            let id = w_int(&s, "id").unwrap_or(0);
            notes.by_id.insert(id, blocks);
            if let Some(kind) = w_attr(&s, "type") {
                notes.types_by_id.insert(id, kind.to_string());
            } else {
                notes.types_by_id.remove(&id);
            }
        }
    }
    let src = src.unwrap_or_default();
    Ok((notes, r.finish(src)))
}

/// The `w:footnotePr` and the `w:endnotePr` of a settings part.
pub(crate) fn parse_note_settings(data: &[u8]) -> Result<(Option<NoteProps>, Option<NoteProps>)> {
    let mut r = Reader::with(data, false);
    let (mut foot, mut end) = (None, None);
    while let Some(s) = r.next_start("settings")? {
        if !is_w(&s) {
            continue;
        }
        match s.name.local.as_str() {
            "footnotePr" => foot = Some(r.parse_note_pr("footnotePr")?),
            "endnotePr" => end = Some(r.parse_note_pr("endnotePr")?),
            _ => {}
        }
    }
    Ok((foot, end))
}

fn parse_comments(data: &[u8], keep: bool) -> Result<(BTreeMap<i64, Comment>, PartSource)> {
    let mut r = Reader::with(data, keep);
    let mut out = BTreeMap::new();
    let mut src = None;
    while let Some(s) = r.next_start("comments")? {
        if src.is_none() {
            src = Some(r.root_of(&s, "comments"));
        }
        if is_w(&s) && s.name.local == "comment" {
            let read = [
                (W_NS, "id"),
                (W_NS, "author"),
                (W_NS, "initials"),
                (W_NS, "date"),
            ];
            if !r.unread_attrs(&read).is_empty() {
                r.lose("attributes of w:comment");
            }
            let mut c = Comment {
                id: w_int(&s, "id").unwrap_or(0),
                author: w_str(&s, "author"),
                initials: w_str(&s, "initials"),
                date: w_str(&s, "date"),
                body: Vec::new(),
            };
            r.fill_blocks("comment", &mut c.body)?;
            out.insert(c.id, c);
        }
    }
    let src = src.unwrap_or_default();
    Ok((out, r.finish(src)))
}

pub(crate) fn parse_styles(data: &[u8]) -> Result<Styles> {
    let mut r = Reader::new(data);
    let mut styles = Styles::default();
    while let Some(s) = r.next_start("styles")? {
        if !is_w(&s) {
            continue;
        }
        match s.name.local.as_str() {
            "docDefaults" => {
                r.children("docDefaults", |r, s| {
                    if !is_w(s) {
                        return Ok(false);
                    }
                    match s.name.local.as_str() {
                        "rPrDefault" => {
                            styles.doc_default_run = RunProps::default();
                            r.children("rPrDefault", |r, s| {
                                if is_w(s) && s.name.local == "rPr" {
                                    styles.doc_default_run = r.parse_rpr()?.0;
                                    return Ok(true);
                                }
                                Ok(false)
                            })?;
                        }
                        "pPrDefault" => {
                            styles.doc_default_para = ParagraphProps::default();
                            r.children("pPrDefault", |r, s| {
                                if is_w(s) && s.name.local == "pPr" {
                                    styles.doc_default_para = r.parse_ppr()?.0;
                                    return Ok(true);
                                }
                                Ok(false)
                            })?;
                        }
                        _ => return Ok(false),
                    }
                    Ok(true)
                })?;
            }
            "style" => {
                let mut st = Style {
                    kind: w_str(&s, "type"),
                    id: w_str(&s, "styleId"),
                    ..Style::default()
                };
                r.children("style", |r, c| {
                    if !is_w(c) {
                        return Ok(false);
                    }
                    match c.name.local.as_str() {
                        "basedOn" => st.based_on = w_val(c).to_string(),
                        "name" => st.name = w_val(c).to_string(),
                        "rPr" => {
                            st.run = r.parse_rpr()?.0;
                            return Ok(true);
                        }
                        "pPr" => {
                            st.para = r.parse_ppr()?.0;
                            return Ok(true);
                        }
                        _ => {}
                    }
                    Ok(false)
                })?;
                let default = w_attr(&s, "default").unwrap_or_default();
                if st.kind == "paragraph" && on_off(default) && !default.is_empty() {
                    styles.default_para_id = st.id.clone();
                }
                styles.by_id.insert(st.id.clone(), st);
            }
            _ => {}
        }
    }
    Ok(styles)
}

pub(crate) fn parse_numbering(data: &[u8]) -> Result<Numbering> {
    let mut r = Reader::new(data);
    let mut n = Numbering::default();
    while let Some(s) = r.next_start("numbering")? {
        if !is_w(&s) {
            continue;
        }
        match s.name.local.as_str() {
            "abstractNum" => {
                let id = w_int(&s, "abstractNumId").unwrap_or(0);
                let mut levels = BTreeMap::new();
                r.children("abstractNum", |r, s| {
                    if is_w(s) && s.name.local == "lvl" {
                        let ilvl = w_int(s, "ilvl").unwrap_or(0);
                        levels.insert(ilvl, r.parse_lvl()?);
                        return Ok(true);
                    }
                    Ok(false)
                })?;
                n.abstract_nums.insert(id, levels);
            }
            "num" => {
                let id = w_int(&s, "numId").unwrap_or(0);
                let mut inst = NumInstance {
                    abstract_id: None,
                    overrides: BTreeMap::new(),
                };
                r.children("num", |r, s| {
                    if !is_w(s) {
                        return Ok(false);
                    }
                    match s.name.local.as_str() {
                        "abstractNumId" => {
                            if let Some(v) = w_int(s, "val") {
                                inst.abstract_id = Some(v);
                            }
                        }
                        "lvlOverride" => {
                            let ilvl = w_int(s, "ilvl").unwrap_or(0);
                            let mut ov = LevelOverride::default();
                            r.children("lvlOverride", |r, s| {
                                if is_w(s) {
                                    match s.name.local.as_str() {
                                        "startOverride" => ov.start = w_int(s, "val"),
                                        "lvl" if w_int(s, "ilvl").unwrap_or(ilvl) == ilvl => {
                                            ov.level = Some(r.parse_lvl()?);
                                            return Ok(true);
                                        }
                                        _ => {}
                                    }
                                }
                                Ok(false)
                            })?;
                            inst.overrides.insert(ilvl, ov);
                            return Ok(true);
                        }
                        _ => {}
                    }
                    Ok(false)
                })?;
                n.instances.insert(id, inst);
            }
            _ => {}
        }
    }
    Ok(n)
}

impl Reader<'_> {
    /// A `w:lvl` of a numbering definition: the format, the text, the start
    /// and the indents.
    fn parse_lvl(&mut self) -> Result<NumLevel> {
        let mut lvl = NumLevel::default();
        self.children("lvl", |r, s| {
            if !is_w(s) {
                return Ok(false);
            }
            match s.name.local.as_str() {
                "numFmt" => {
                    lvl.format = match w_val(s) {
                        "bullet" => NumFmt::Bullet,
                        "lowerRoman" => NumFmt::LowerRoman,
                        "upperRoman" => NumFmt::UpperRoman,
                        "lowerLetter" => NumFmt::LowerLetter,
                        "upperLetter" => NumFmt::UpperLetter,
                        "none" => NumFmt::None,
                        _ => NumFmt::Decimal,
                    }
                }
                "lvlText" => lvl.text = w_val(s).to_string(),
                "start" => {
                    if let Some(v) = w_int(s, "val") {
                        lvl.start = Some(v);
                    }
                }
                "pPr" => {
                    // The `w:ind` of the level; an error ends the element.
                    loop {
                        match r.dec.next_token() {
                            Err(_) => break,
                            Ok(NsToken::Start(s)) => {
                                if is_w(&s) && s.name.local == "ind" {
                                    if let Some(v) = w_twips(&s, "left") {
                                        lvl.indent_left = Some(v);
                                    }
                                    if let Some(v) = w_twips(&s, "hanging") {
                                        lvl.hanging = Some(v);
                                    }
                                }
                                let _ = r.dec.skip();
                            }
                            Ok(NsToken::End(n)) if n.local == "pPr" => break,
                            Ok(_) => {}
                        }
                    }
                    return Ok(true);
                }
                _ => {}
            }
            Ok(false)
        })?;
        Ok(lvl)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn note_types_roundtrip_independently_of_ids() {
        let cases = [
            (-1, None),
            (0, Some("normal")),
            (17, Some("separator")),
            (42, Some("continuationSeparator")),
            (5, Some("continuationNotice")),
        ];
        for element in ["footnote", "endnote"] {
            let mut xml = format!("<w:{element}s xmlns:w=\"{W_NS}\">");
            for (id, kind) in cases {
                let attr = kind.map_or(String::new(), |v| format!(" w:type=\"{v}\""));
                xml += &format!("<w:{element} w:id=\"{id}\"{attr}><w:p/></w:{element}>");
            }
            xml += &format!("</w:{element}s>");
            let notes = parse_notes(xml.as_bytes(), element, false).unwrap().0;
            for (id, kind) in cases {
                assert!(notes.note(id).is_some());
                assert_eq!(notes.types_by_id.get(&id).map(String::as_str), kind);
            }
            let mut doc = Document::default();
            if element == "footnote" {
                doc.footnotes = Some(notes);
            } else {
                doc.endnotes = Some(notes);
            }
            let back = Document::open_bytes(&doc.to_bytes().unwrap()).unwrap();
            assert_eq!(back.footnotes, doc.footnotes);
            assert_eq!(back.endnotes, doc.endnotes);
        }
    }

    fn first_line(ind: &str) -> Option<i64> {
        let xml = format!(
            "<w:document xmlns:w=\"{W_NS}\"><w:body><w:p><w:pPr><w:ind {ind}/></w:pPr></w:p></w:body></w:document>"
        );
        let mut doc = Document::default();
        parse_document(xml.as_bytes(), &mut doc, false).unwrap();
        match doc.body.first() {
            Some(Block::Paragraph(p)) => p.props.first_line.map(|t| t.0),
            other => panic!("{other:?}"),
        }
    }

    // `w:hanging` is an ST_TwipsMeasure (a non-negative number) that
    // becomes a negative first-line indent. A negative value is not valid
    // and is not read; the largest value does not wrap.
    #[test]
    fn hanging_is_a_non_negative_measure() {
        assert_eq!(first_line("w:hanging=\"360\""), Some(-360));
        assert_eq!(first_line("w:firstLine=\"5\" w:hanging=\"-360\""), Some(5));
        assert_eq!(first_line(&format!("w:hanging=\"{}\"", i64::MIN)), None);
        assert_eq!(
            first_line(&format!("w:hanging=\"{}\"", i64::MAX)),
            Some(-i64::MAX)
        );
    }
}
