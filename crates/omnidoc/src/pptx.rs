//! The PPTX reader and the PPTX frontend. The reader takes the shapes of each visible slide:
//! text frames with the format of their paragraphs and runs, pictures, and
//! tables, with the frames of placeholders from the layout and the master
//! when the slide gives none. Animations, transitions, SmartArt, charts
//! and the theme are not read. The frontend lays each slide out as one
//! page of the slide size, with each shape at its position.

use std::collections::HashMap;

use omnidoc_xml::decoder::Decoder;
use omnidoc_xml::dom::{Attr, Token};
use omnidoc_xml::unmarshal::{attr_str, kids, kids2, one, parse_int, root, Repeated};
use omnidoc_zip::path;

use crate::frontends::{base64, escape_into};

/// The cap on one decompressed part.
const MAX_PART_SIZE: usize = 256 << 20;

/// EMU in a point (914400 EMU and 72 pt in an inch).
const EMU_PER_PT: f64 = 12700.0;

const REL_OFFICE_DOCUMENT: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument";
const REL_SLIDE: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide";
const REL_SLIDE_LAYOUT: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideLayout";
const REL_SLIDE_MASTER: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideMaster";
const REL_IMAGE: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/image";

/// A presentation that cannot be read.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub(crate) enum PptxError {
    /// The data is not a ZIP archive.
    #[error("not a PPTX file")]
    Zip(#[source] omnidoc_zip::Error),
    #[error("not a PPTX file: no [Content_Types].xml")]
    NoContentTypes,
    /// A part has more than one relationship of a type that must be single.
    #[error("{part} has {count} relationships of type {typ}")]
    Relationships {
        part: String,
        count: usize,
        typ: String,
    },
    #[error("not a PPTX file: no presentation part")]
    NoPresentation,
    #[error("presentation part")]
    Presentation(#[source] omnidoc_xml::dom::XmlError),
    #[error("slide size")]
    SlideSize(#[source] omnidoc_xml::unmarshal::NumError),
    /// A part is not well-formed XML. `element` is the element that the
    /// reader was in, or "" at the top of the part.
    #[error("malformed XML in {}", if element.is_empty() { "slide" } else { element.as_str() })]
    Xml {
        element: String,
        #[source]
        source: omnidoc_xml::dom::XmlError,
    },
    /// A part ends inside an element.
    #[error("slide ends inside {0}")]
    Cut(String),
}

/// A parsed presentation: the slide size and the visible slides in order.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Presentation {
    pub slide_w_pt: f64,
    pub slide_h_pt: f64,
    pub slides: Vec<Slide>,
}

/// The shapes of a slide in document order (a later shape paints on top).
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct Slide {
    pub shapes: Vec<Shape>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ShapeKind {
    /// A text frame (`p:sp`).
    Text,
    /// An embedded image (`p:pic`).
    Picture,
    /// A table (`p:graphicFrame` with an `a:tbl`).
    Table,
}

/// A shape at its frame in points. A zero width or height is a frame that
/// the source does not give.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Shape {
    pub kind: ShapeKind,
    pub x_pt: f64,
    pub y_pt: f64,
    pub w_pt: f64,
    pub h_pt: f64,
    /// A `title` or `ctrTitle` placeholder.
    pub is_title: bool,
    pub paragraphs: Vec<Paragraph>,
    /// The picture (`ShapeKind::Picture`).
    pub image: Option<ImageRef>,
    /// The cells (`ShapeKind::Table`).
    pub table: Vec<Vec<TableCell>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Bullet {
    #[default]
    None,
    /// A glyph bullet (`a:buChar`).
    Char,
    /// A numbered bullet (`a:buAutoNum`).
    Auto,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Align {
    Center,
    Right,
    Justify,
}

impl Align {
    fn css(self) -> &'static str {
        match self {
            Align::Center => "center",
            Align::Right => "right",
            Align::Justify => "justify",
        }
    }
}

/// An `a:p`.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct Paragraph {
    /// The indent level, 0 to [`MAX_INDENT_LEVEL`]: the decimal `lvl`
    /// clamped to that range (0 for text that is not a number).
    pub level: usize,
    pub bullet: Bullet,
    pub align: Option<Align>,
    pub runs: Vec<Run>,
}

/// An `a:r`, or an `a:fld` with its text. A line break (`a:br`) is a run
/// with `line_break` and no text.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct Run {
    pub text: String,
    pub line_break: bool,
    pub bold: bool,
    pub italic: bool,
    /// The font size in points, 0 when not set.
    pub size_pt: f64,
    /// The solid fill as "RRGGBB", or "".
    pub color_rgb: String,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ImageRef {
    pub data: Vec<u8>,
    /// The part name (`ppt/media/image1.png`).
    pub name: String,
}

/// An `a:tc`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TableCell {
    pub paragraphs: Vec<Paragraph>,
    /// The spans, 1 or more.
    pub grid_span: i64,
    pub row_span: i64,
    /// A cell that the span of another cell covers.
    pub merged: bool,
}

impl Presentation {
    /// Reads a presentation from the bytes of a PPTX file.
    pub(crate) fn open_bytes(data: &[u8]) -> Result<Presentation, PptxError> {
        let zr = omnidoc_zip::Archive::new(data).map_err(PptxError::Zip)?;
        let mut parts = HashMap::new();
        for (i, f) in zr.files.iter().enumerate() {
            parts.insert(clean_part(&f.name).to_vec(), i);
        }
        if !parts.contains_key(&b"[Content_Types].xml"[..]) {
            return Err(PptxError::NoContentTypes);
        }
        Package { zr, parts }.presentation()
    }
}

fn clean_part(name: &[u8]) -> &[u8] {
    name.strip_prefix(b"/").unwrap_or(name)
}

/// A relationship; the target of an internal one is a part name.
#[derive(Debug, Clone)]
struct Rel {
    id: String,
    typ: String,
    target: String,
}

/// The relationships of a part, one for each id (a later one replaces an
/// earlier one with the same id).
#[derive(Default)]
struct Rels(Vec<Rel>);

impl Rels {
    fn get(&self, id: &str) -> Option<&Rel> {
        self.0.iter().find(|r| r.id == id)
    }

    /// The relationship of a type that a part has at most once (the main
    /// part, the layout of a slide, the master of a layout). Two are an
    /// error (ECMA-376 Part 1 13.3).
    fn single_of_type(&self, part: &str, typ: &str) -> Result<Option<&Rel>, PptxError> {
        let mut of_type = self.0.iter().filter(|r| r.typ == typ);
        let first = of_type.next();
        match of_type.count() {
            0 => Ok(first),
            n => Err(PptxError::Relationships {
                part: part.to_string(),
                count: n + 1,
                typ: typ.to_string(),
            }),
        }
    }
}

/// A placeholder key: its type and its index.
type PhKey = (String, String);

#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Frame {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    has: bool,
}

struct Package<'a> {
    zr: omnidoc_zip::Archive<'a>,
    parts: HashMap<Vec<u8>, usize>,
}

impl Package<'_> {
    /// The bytes of a part, or `None` when it is missing, does not read,
    /// or is over the cap.
    fn read(&self, name: &str) -> Option<Vec<u8>> {
        let &i = self.parts.get(clean_part(name.as_bytes()))?;
        let data = self
            .zr
            .read(&self.zr.files[i], MAX_PART_SIZE as u64 + 1)
            .ok()?;
        (data.len() <= MAX_PART_SIZE).then_some(data)
    }

    /// The relationships of a part ("" is the package), with
    /// internal targets resolved against the directory of the part. `None`
    /// when the relationship part is missing or does not parse.
    fn rels_of(&self, part: &str) -> Option<Rels> {
        let part = part.strip_prefix('/').unwrap_or(part);
        let (dir, rels_name) = if part.is_empty() {
            (".".to_string(), "_rels/.rels".to_string())
        } else {
            let dir = path::dir(part);
            let name = path::join(&[&dir, "_rels", &format!("{}.rels", path::base(part))]);
            (dir, name)
        };
        let doc = root(&self.read(&rels_name)?).ok()?;
        let mut rels = Rels::default();
        for r in kids(&doc, "Relationship") {
            let mut target = attr_str(r, "Target");
            if attr_str(r, "TargetMode") != "External" {
                let joined = path::clean(&path::join(&[&dir, &target]));
                target = joined.strip_prefix('/').unwrap_or(&joined).to_string();
            }
            let rel = Rel {
                id: attr_str(r, "Id"),
                typ: attr_str(r, "Type"),
                target,
            };
            match rels.0.iter_mut().find(|r| r.id == rel.id) {
                Some(old) => *old = rel,
                None => rels.0.push(rel),
            }
        }
        Some(rels)
    }

    /// The relationship of `typ` of a part, for a type that a part has at
    /// most once. `None` when the part has none or has no relationship part.
    fn single_rel_of_type(&self, part: &str, typ: &str) -> Result<Option<Rel>, PptxError> {
        let Some(rels) = self.rels_of(part) else {
            return Ok(None);
        };
        Ok(rels.single_of_type(part, typ)?.cloned())
    }

    /// The presentation from the main part and its slides.
    fn presentation(&self) -> Result<Presentation, PptxError> {
        let main = self
            .single_rel_of_type("/", REL_OFFICE_DOCUMENT)?
            .filter(|r| self.read(&r.target).is_some())
            .map_or_else(|| "ppt/presentation.xml".to_string(), |r| r.target);
        let data = self.read(&main).ok_or(PptxError::NoPresentation)?;
        let doc = root(&data).map_err(PptxError::Presentation)?;
        // CT_Presentation (ECMA-376 Part 1) has at most one `sldSz` and one
        // `sldIdLst`; a value that does not parse fails.
        let single = |e: Repeated| PptxError::Presentation(e.into());
        let (mut cx, mut cy) = (0i64, 0i64);
        if let Some(sz) = one(&doc, "sldSz").map_err(single)? {
            for a in &sz.attrs {
                let field = match a.key.as_str() {
                    "cx" => &mut cx,
                    "cy" => &mut cy,
                    _ => continue,
                };
                *field = parse_int(&a.value).map_err(PptxError::SlideSize)?;
            }
        }
        let mut pres = Presentation {
            slide_w_pt: cx as f64 / EMU_PER_PT,
            slide_h_pt: cy as f64 / EMU_PER_PT,
            slides: Vec::new(),
        };
        if pres.slide_w_pt <= 0.0 || pres.slide_h_pt <= 0.0 {
            // The default of the standard (4:3, 10in × 7.5in).
            (pres.slide_w_pt, pres.slide_h_pt) = (720.0, 540.0);
        }

        let rels = self.rels_of(&main).unwrap_or_default();
        // `r:id` and `id` have the same local name: the later one is read.
        for sld in kids2(&doc, "sldIdLst", "sldId").map_err(single)? {
            let Some(rel) = rels.get(&attr_str(sld, "id")) else {
                continue;
            };
            if rel.typ != REL_SLIDE {
                continue;
            }
            let Some(slide_data) = self.read(&rel.target) else {
                continue;
            };
            if slide_hidden(&slide_data) {
                continue;
            }
            let frames = self.placeholder_frames(&rel.target)?;
            let slide_rels = self.rels_of(&rel.target).unwrap_or_default();
            pres.slides
                .push(self.slide(&slide_data, &frames, &slide_rels)?);
        }
        Ok(pres)
    }

    /// The frames of the placeholders of the layout of a slide, over those
    /// of its master.
    fn placeholder_frames(&self, slide_part: &str) -> Result<HashMap<PhKey, Frame>, PptxError> {
        let mut frames = HashMap::new();
        let Some(layout) = self.single_rel_of_type(slide_part, REL_SLIDE_LAYOUT)? else {
            return Ok(frames);
        };
        if let Some(master) = self.single_rel_of_type(&layout.target, REL_SLIDE_MASTER)? {
            collect_placeholders(self.read(&master.target), &mut frames);
        }
        collect_placeholders(self.read(&layout.target), &mut frames);
        Ok(frames)
    }

    /// The shapes of a slide, with the inherited
    /// frames and the image bytes.
    fn slide(
        &self,
        data: &[u8],
        inherited: &HashMap<PhKey, Frame>,
        rels: &Rels,
    ) -> Result<Slide, PptxError> {
        let mut slide = Slide::default();
        for sh in scan_shapes(data)? {
            let mut frame = sh.frame;
            if let (false, Some((typ, idx))) = (frame.has, &sh.ph) {
                // The exact key, then the type only, then the index only.
                let keys = [
                    (typ.clone(), idx.clone()),
                    (typ.clone(), String::new()),
                    (String::new(), idx.clone()),
                ];
                if let Some(f) = keys.iter().find_map(|k| inherited.get(k).filter(|f| f.has)) {
                    frame = *f;
                }
            }
            let image = (sh.kind == ShapeKind::Picture && !sh.blip_rel.is_empty())
                .then(|| rels.get(&sh.blip_rel))
                .flatten()
                .filter(|r| r.typ == REL_IMAGE)
                .and_then(|r| {
                    self.read(&r.target).map(|data| ImageRef {
                        data,
                        name: r.target.clone(),
                    })
                });
            // Keep text frames with text, pictures with bytes, and tables
            // with rows.
            let keep = match sh.kind {
                ShapeKind::Text => has_text(&sh.paras),
                ShapeKind::Picture => image.is_some(),
                ShapeKind::Table => !sh.table.is_empty(),
            };
            if !keep {
                continue;
            }
            slide.shapes.push(Shape {
                kind: sh.kind,
                x_pt: frame.x,
                y_pt: frame.y,
                w_pt: frame.w,
                h_pt: frame.h,
                is_title: sh
                    .ph
                    .as_ref()
                    .is_some_and(|(typ, _)| typ == "title" || typ == "ctrTitle"),
                paragraphs: sh.paras,
                image,
                table: sh.table,
            });
        }
        Ok(slide)
    }
}

/// Whether a slide is hidden: `show="0"` (or "false") on a `sld` root.
fn slide_hidden(data: &[u8]) -> bool {
    let mut dec = Decoder::new(data);
    loop {
        match dec.token() {
            Ok(Some(Token::Start { local, attrs, .. })) => {
                return local == "sld"
                    && attrs
                        .iter()
                        .any(|a| a.key == "show" && (a.value == "0" || a.value == "false"));
            }
            Ok(Some(_)) => {}
            Ok(None) | Err(_) => return false,
        }
    }
}

/// The placeholders with a frame of a layout or a master. Each frame is
/// also kept under its type alone and its index alone, so a slide
/// placeholder that gives one of them finds it.
fn collect_placeholders(data: Option<Vec<u8>>, frames: &mut HashMap<PhKey, Frame>) {
    let Some(Ok(shapes)) = data.map(|d| scan_shapes(&d)) else {
        return;
    };
    for sh in shapes {
        let (Some((typ, idx)), true) = (sh.ph, sh.frame.has) else {
            continue;
        };
        frames.insert((typ.clone(), idx.clone()), sh.frame);
        if !typ.is_empty() {
            frames.insert((typ, String::new()), sh.frame);
        }
        if !idx.is_empty() {
            frames.insert((String::new(), idx), sh.frame);
        }
    }
}

/// A shape as scanned.
struct RawShape {
    kind: ShapeKind,
    ph: Option<PhKey>,
    frame: Frame,
    paras: Vec<Paragraph>,
    blip_rel: String,
    table: Vec<Vec<TableCell>>,
}

impl RawShape {
    fn new(kind: ShapeKind) -> Self {
        RawShape {
            kind,
            ph: None,
            frame: Frame::default(),
            paras: Vec::new(),
            blip_rel: String::new(),
            table: Vec::new(),
        }
    }

    /// An `xfrm` (its start is read): the `a:off` and `a:ext` of the
    /// transform are the frame (ECMA-376 Part 1 20.1.7.6). An element of
    /// another name `ext` (an `a:extLst` entry) is not.
    fn xfrm(&mut self, dec: &mut Decoder) -> Result<(), PptxError> {
        consume(dec, "xfrm", |_, local, attrs| {
            match local {
                "off" => {
                    (self.frame.x, self.frame.y) = (emu_attr(attrs, "x"), emu_attr(attrs, "y"));
                    self.frame.has = true;
                }
                "ext" => {
                    (self.frame.w, self.frame.h) = (emu_attr(attrs, "cx"), emu_attr(attrs, "cy"));
                    self.frame.has = true;
                }
                _ => {}
            }
            Ok(())
        })
    }
}

/// Each `sp`, `pic` and `graphicFrame` of a part, at any
/// depth.
fn scan_shapes(data: &[u8]) -> Result<Vec<RawShape>, PptxError> {
    let mut dec = Decoder::new(data);
    let mut shapes = Vec::new();
    loop {
        let token = dec.token().map_err(|source| PptxError::Xml {
            element: String::new(),
            source,
        })?;
        let Some(token) = token else {
            return Ok(shapes);
        };
        let Token::Start { local, .. } = token else {
            continue;
        };
        let shape = match local.as_str() {
            "sp" => parse_sp(&mut dec)?,
            "pic" => parse_pic(&mut dec)?,
            "graphicFrame" => parse_graphic_frame(&mut dec)?,
            _ => continue,
        };
        shapes.push(shape);
    }
}

/// Reads the tokens up to the end of the element `end` (its
/// start is read), with `handle` called on each start element.
fn consume(
    dec: &mut Decoder,
    end: &str,
    mut handle: impl FnMut(&mut Decoder, &str, &[Attr]) -> Result<(), PptxError>,
) -> Result<(), PptxError> {
    let mut depth = 1usize;
    while depth > 0 {
        let token = dec
            .token()
            .map_err(|source| PptxError::Xml {
                element: end.to_string(),
                source,
            })?
            .ok_or_else(|| PptxError::Cut(end.to_string()))?;
        match token {
            Token::Start { local, attrs, .. } => {
                handle(dec, &local, &attrs)?;
                if local == end {
                    depth += 1;
                }
            }
            Token::End { local, .. } if local == end => depth -= 1,
            _ => {}
        }
    }
    Ok(())
}

fn parse_sp(dec: &mut Decoder) -> Result<RawShape, PptxError> {
    let mut sh = RawShape::new(ShapeKind::Text);
    consume(dec, "sp", |dec, local, attrs| {
        match local {
            "ph" => {
                let mut key = PhKey::default();
                for a in attrs {
                    match a.key.as_str() {
                        "type" => key.0.clone_from(&a.value),
                        "idx" => key.1.clone_from(&a.value),
                        _ => {}
                    }
                }
                sh.ph = Some(key);
            }
            "p" => sh.paras.push(parse_paragraph(dec)?),
            "xfrm" => sh.xfrm(dec)?,
            _ => {}
        }
        Ok(())
    })?;
    Ok(sh)
}

fn parse_pic(dec: &mut Decoder) -> Result<RawShape, PptxError> {
    let mut sh = RawShape::new(ShapeKind::Picture);
    consume(dec, "pic", |dec, local, attrs| {
        match local {
            "blip" => {
                for a in attrs.iter().filter(|a| a.key == "embed") {
                    sh.blip_rel.clone_from(&a.value);
                }
            }
            "xfrm" => sh.xfrm(dec)?,
            _ => {}
        }
        Ok(())
    })?;
    Ok(sh)
}

fn parse_graphic_frame(dec: &mut Decoder) -> Result<RawShape, PptxError> {
    let mut sh = RawShape::new(ShapeKind::Table);
    consume(dec, "graphicFrame", |dec, local, _| {
        match local {
            "tr" => sh.table.push(parse_table_row(dec)?),
            "xfrm" => sh.xfrm(dec)?,
            _ => {}
        }
        Ok(())
    })?;
    Ok(sh)
}

fn parse_table_row(dec: &mut Decoder) -> Result<Vec<TableCell>, PptxError> {
    let mut row = Vec::new();
    consume(dec, "tr", |dec, local, attrs| {
        if local != "tc" {
            return Ok(());
        }
        let mut cell = TableCell {
            paragraphs: Vec::new(),
            grid_span: 1,
            row_span: 1,
            merged: false,
        };
        for a in attrs {
            match a.key.as_str() {
                "gridSpan" | "rowSpan" => {
                    if let Some(n) = a.value.parse::<i64>().ok().filter(|&n| n > 1) {
                        if a.key == "gridSpan" {
                            cell.grid_span = n;
                        } else {
                            cell.row_span = n;
                        }
                    }
                }
                "hMerge" | "vMerge" if a.value == "1" || a.value == "true" => cell.merged = true,
                _ => {}
            }
        }
        consume(dec, "tc", |dec, inner, _| {
            if inner == "p" {
                cell.paragraphs.push(parse_paragraph(dec)?);
            }
            Ok(())
        })?;
        row.push(cell);
        Ok(())
    })?;
    Ok(row)
}

fn is_true(v: &str) -> bool {
    v == "1" || v == "true"
}

/// The largest paragraph indent level (ECMA-376 Part 1 20.1.10.65,
/// ST_TextIndentLevelType: 0 to 8).
const MAX_INDENT_LEVEL: usize = 8;

/// A decimal `lvl` clamped to 0..=[`MAX_INDENT_LEVEL`]; 0 for text that is
/// not a number.
fn indent_level(s: &str) -> usize {
    use std::num::IntErrorKind;
    match s.parse::<i64>() {
        Ok(n) if n <= 0 => 0,
        Ok(n) => usize::try_from(n).map_or(MAX_INDENT_LEVEL, |n| n.min(MAX_INDENT_LEVEL)),
        Err(e) if *e.kind() == IntErrorKind::PosOverflow => MAX_INDENT_LEVEL,
        Err(_) => 0,
    }
}

/// An `a:p` (its start is read), its properties and
/// its runs.
fn parse_paragraph(dec: &mut Decoder) -> Result<Paragraph, PptxError> {
    let mut para = Paragraph::default();
    let mut depth = 1usize;
    let mut cur: Option<usize> = None;
    let mut in_text = false;
    while depth > 0 {
        let token = dec
            .token()
            .map_err(|source| PptxError::Xml {
                element: "a:p".into(),
                source,
            })?
            .ok_or_else(|| PptxError::Cut("a:p".into()))?;
        match token {
            Token::Start { local, attrs, .. } => match local.as_str() {
                "p" => depth += 1,
                "pPr" => {
                    for a in &attrs {
                        match (a.key.as_str(), a.value.as_str()) {
                            ("lvl", v) => para.level = indent_level(v),
                            ("algn", "ctr") => para.align = Some(Align::Center),
                            ("algn", "r") => para.align = Some(Align::Right),
                            ("algn", "just") => para.align = Some(Align::Justify),
                            _ => {}
                        }
                    }
                }
                "buNone" => para.bullet = Bullet::None,
                "buChar" => para.bullet = Bullet::Char,
                "buAutoNum" => para.bullet = Bullet::Auto,
                // A text field holds a run: its value when the file was
                // saved.
                "r" | "fld" => {
                    para.runs.push(Run::default());
                    cur = Some(para.runs.len() - 1);
                }
                "br" => {
                    para.runs.push(Run {
                        line_break: true,
                        ..Run::default()
                    });
                    cur = None;
                }
                "rPr" => {
                    if let Some(run) = cur.map(|i| &mut para.runs[i]) {
                        for a in &attrs {
                            match a.key.as_str() {
                                "b" => run.bold = is_true(&a.value),
                                "i" => run.italic = is_true(&a.value),
                                "sz" => {
                                    if let Ok(n) = a.value.parse::<i64>() {
                                        run.size_pt = n as f64 / 100.0;
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                }
                "srgbClr" => {
                    if let Some(run) = cur.map(|i| &mut para.runs[i]) {
                        if run.color_rgb.is_empty() {
                            for a in attrs
                                .iter()
                                .filter(|a| a.key == "val" && a.value.len() == 6)
                            {
                                run.color_rgb = omnidoc_xml::case::to_upper(&a.value);
                            }
                        }
                    }
                }
                "t" => in_text = cur.is_some(),
                _ => {}
            },
            Token::Text { data, .. } => {
                if let (true, Some(i)) = (in_text, cur) {
                    para.runs[i].text.push_str(&data);
                }
            }
            Token::End { local, .. } => match local.as_str() {
                "t" => in_text = false,
                "r" | "fld" => cur = None,
                "p" => depth -= 1,
                _ => {}
            },
            _ => {}
        }
    }
    Ok(para)
}

/// The first attribute `name` that parses as an `i64` (in EMU), in points,
/// or 0.
fn emu_attr(attrs: &[Attr], name: &str) -> f64 {
    attrs
        .iter()
        .filter(|a| a.key == name)
        .find_map(|a| a.value.parse::<i64>().ok())
        .map_or(0.0, |n| n as f64 / EMU_PER_PT)
}

/// A run has text other than white space.
fn has_text(paras: &[Paragraph]) -> bool {
    paras
        .iter()
        .flat_map(|p| &p.runs)
        .any(|r| !r.text.trim().is_empty())
}

/// A number of points with the shortest digits and no exponent.
fn pt(v: f64) -> String {
    v.to_string()
}

/// The HTML of a presentation: each slide as a page, with each shape at its
/// position.
pub(crate) fn presentation_to_html(p: &Presentation) -> Vec<u8> {
    let (w, h) = (pt(p.slide_w_pt), pt(p.slide_h_pt));
    let mut b =
        String::from("<!DOCTYPE html>\n<html>\n<head>\n<meta charset=\"utf-8\">\n<style>\n");
    b.push_str("body { margin: 0; font-family: sans-serif; }\n");
    b.push_str(&format!("@page {{ size: {w}px {h}px; margin: 0 }}\n"));
    b.push_str(&format!(
        ".slide {{ position: relative; width: {w}px; height: {h}px; overflow: hidden }}\n"
    ));
    b.push_str(".shape { position: absolute }\n");
    b.push_str("table { border-collapse: collapse; width: 100% }\n");
    b.push_str("td, th { border: 1px solid #b0b6bc; padding: 2px 6px; vertical-align: top }\n");
    b.push_str("ul, ol { margin: 0; padding-left: 1.2em }\n");
    b.push_str("h2, p { margin: 0 }\n");
    b.push_str("</style>\n</head>\n<body>\n");
    let mut out = b.into_bytes();
    for (i, slide) in p.slides.iter().enumerate() {
        out.extend_from_slice(if i > 0 {
            b"<div class=\"slide\" style=\"break-before: page\">\n"
        } else {
            b"<div class=\"slide\">\n"
        });
        for sh in reading_order(&slide.shapes) {
            write_shape(&mut out, sh);
        }
        out.extend_from_slice(b"</div>\n");
    }
    out.extend_from_slice(b"</body>\n</html>\n");
    out
}

/// The shapes in reading order: titles first, then from the top, then from the left
/// (a stable sort). The paint is absolute, so the order only changes the
/// structure writers and the stacking.
fn reading_order(shapes: &[Shape]) -> Vec<&Shape> {
    let less = |a: &Shape, b: &Shape| {
        if a.is_title != b.is_title {
            return a.is_title;
        }
        if a.y_pt != b.y_pt {
            return a.y_pt < b.y_pt;
        }
        a.x_pt < b.x_pt
    };
    let mut out: Vec<&Shape> = shapes.iter().collect();
    out.sort_by(|a, b| {
        if less(a, b) {
            std::cmp::Ordering::Less
        } else if less(b, a) {
            std::cmp::Ordering::Greater
        } else {
            std::cmp::Ordering::Equal
        }
    });
    out
}

fn write_shape(b: &mut Vec<u8>, sh: &Shape) {
    let mut pos = format!("left:{}px;top:{}px", pt(sh.x_pt), pt(sh.y_pt));
    if sh.w_pt > 0.0 {
        pos.push_str(&format!(";width:{}px", pt(sh.w_pt)));
    }
    // A text frame keeps the height of its content (the page clips it).
    if sh.h_pt > 0.0 && sh.kind != ShapeKind::Text {
        pos.push_str(&format!(";height:{}px", pt(sh.h_pt)));
    }
    b.extend_from_slice(format!("<div class=\"shape\" style=\"{pos}\">").as_bytes());
    match sh.kind {
        ShapeKind::Text => write_text_shape(b, sh),
        ShapeKind::Picture => {
            let data = sh.image.as_ref().map_or(&[][..], |i| &i.data);
            b.extend_from_slice(
                format!(
                    "<img src=\"data:{};base64,{}\" width=\"{}\" height=\"{}\">",
                    crate::sniff::detect_content_type(data),
                    base64(data),
                    pt(sh.w_pt),
                    pt(sh.h_pt)
                )
                .as_bytes(),
            );
        }
        ShapeKind::Table => write_table_shape(b, sh),
    }
    b.extend_from_slice(b"</div>\n");
}

/// Writes a text shape: a title as a heading, consecutive bulleted
/// paragraphs as (nested) lists, the others as paragraphs.
fn write_text_shape(b: &mut Vec<u8>, sh: &Shape) {
    let paras = &sh.paragraphs;
    let mut i = 0;
    while i < paras.len() {
        let para = &paras[i];
        if sh.is_title || para.bullet == Bullet::None {
            let tag = if sh.is_title { "h2" } else { "p" };
            b.extend_from_slice(format!("<{tag}{}>", align_attr(para.align)).as_bytes());
            write_runs(b, &para.runs);
            b.extend_from_slice(format!("</{tag}>").as_bytes());
            i += 1;
            continue;
        }
        let j = i + paras[i..]
            .iter()
            .take_while(|p| p.bullet != Bullet::None)
            .count();
        write_bullet_run(b, &paras[i..j]);
        i = j;
    }
}

/// Writes consecutive bulleted paragraphs nested by level. A
/// deeper list opens in the open `<li>` (a nested list is a child of its
/// item), so an item closes when the walk comes back to its level or above.
fn write_bullet_run(b: &mut Vec<u8>, paras: &[Paragraph]) {
    let tag = |p: &Paragraph| if p.bullet == Bullet::Auto { "ol" } else { "ul" };
    let mut stack: Vec<&str> = Vec::new();
    let mut open_li = false;
    let close_one = |b: &mut Vec<u8>, stack: &mut Vec<&str>, open_li: &mut bool| {
        if *open_li {
            b.extend_from_slice(b"</li>");
        }
        let t = stack.pop().expect("a list is open");
        b.extend_from_slice(format!("</{t}>").as_bytes());
        *open_li = !stack.is_empty();
    };
    for p in paras {
        // The level is at most `MAX_INDENT_LEVEL`, so at most 9 lists nest.
        let want = p.level.min(MAX_INDENT_LEVEL) + 1;
        let len = |s: &Vec<&str>| s.len();
        while len(&stack) > want {
            close_one(b, &mut stack, &mut open_li);
        }
        // A switch of the bullet kind at the open level starts a new list.
        if len(&stack) == want && stack.last().is_some_and(|&t| t != tag(p)) {
            close_one(b, &mut stack, &mut open_li);
        }
        if len(&stack) == want && open_li {
            b.extend_from_slice(b"</li>");
        }
        while len(&stack) < want {
            let t = tag(p);
            b.extend_from_slice(format!("<{t}>").as_bytes());
            stack.push(t);
        }
        b.extend_from_slice(b"<li>");
        write_runs(b, &p.runs);
        open_li = true;
    }
    while !stack.is_empty() {
        close_one(b, &mut stack, &mut open_li);
    }
}

fn write_table_shape(b: &mut Vec<u8>, sh: &Shape) {
    b.extend_from_slice(b"<table>");
    for row in &sh.table {
        b.extend_from_slice(b"<tr>");
        for cell in row.iter().filter(|c| !c.merged) {
            b.extend_from_slice(b"<td");
            if cell.grid_span > 1 {
                b.extend_from_slice(format!(" colspan=\"{}\"", cell.grid_span).as_bytes());
            }
            if cell.row_span > 1 {
                b.extend_from_slice(format!(" rowspan=\"{}\"", cell.row_span).as_bytes());
            }
            b.push(b'>');
            for para in &cell.paragraphs {
                write_runs(b, &para.runs);
            }
            b.extend_from_slice(b"</td>");
        }
        b.extend_from_slice(b"</tr>");
    }
    b.extend_from_slice(b"</table>");
}

/// Writes each run with its direct format.
fn write_runs(b: &mut Vec<u8>, runs: &[Run]) {
    for r in runs {
        if r.line_break {
            b.extend_from_slice(b"<br>");
            continue;
        }
        let mut styles = Vec::new();
        if r.size_pt > 0.0 {
            styles.push(format!("font-size:{}px", pt(r.size_pt)));
        }
        if !r.color_rgb.is_empty() {
            styles.push(format!("color:#{}", r.color_rgb));
        }
        let (mut open, mut closer) = (String::new(), String::new());
        if !styles.is_empty() {
            open.push_str(&format!("<span style=\"{}\">", styles.join(";")));
            closer.insert_str(0, "</span>");
        }
        if r.bold {
            open.push_str("<b>");
            closer.insert_str(0, "</b>");
        }
        if r.italic {
            open.push_str("<i>");
            closer.insert_str(0, "</i>");
        }
        b.extend_from_slice(open.as_bytes());
        escape_into(b, r.text.as_bytes());
        b.extend_from_slice(closer.as_bytes());
    }
}

fn align_attr(align: Option<Align>) -> String {
    align.map_or_else(String::new, |a| {
        format!(" style=\"text-align:{}\"", a.css())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use omnidoc_xml::dom::XmlError;

    const NS: &str = "xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\" xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"";

    fn rels(list: &[(&str, &str, &str)]) -> String {
        let body: String = list
            .iter()
            .map(|(id, typ, target)| {
                format!("<Relationship Id=\"{id}\" Type=\"{typ}\" Target=\"{target}\"/>")
            })
            .collect();
        format!("<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">{body}</Relationships>")
    }

    /// A package with one slide whose shape tree is `shapes`, and `extra`
    /// parts (name, content), which replace the parts of the same name.
    fn package(shapes: &str, extra: &[(&str, String)]) -> Vec<u8> {
        let mut parts: Vec<(&str, String)> = vec![
            ("[Content_Types].xml", "<Types/>".into()),
            (
                "_rels/.rels",
                rels(&[("rId1", REL_OFFICE_DOCUMENT, "ppt/presentation.xml")]),
            ),
            (
                "ppt/presentation.xml",
                format!("<p:presentation {NS}><p:sldIdLst><p:sldId id=\"256\" r:id=\"rId1\"/></p:sldIdLst><p:sldSz cx=\"9144000\" cy=\"6858000\"/></p:presentation>"),
            ),
            (
                "ppt/_rels/presentation.xml.rels",
                rels(&[("rId1", REL_SLIDE, "slides/slide1.xml")]),
            ),
            (
                "ppt/slides/slide1.xml",
                format!("<p:sld {NS}><p:cSld><p:spTree>{shapes}</p:spTree></p:cSld></p:sld>"),
            ),
        ];
        for (name, data) in extra {
            parts.retain(|(n, _)| n != name);
            parts.push((name, data.clone()));
        }
        let mut w = omnidoc_zip::Writer::new();
        let (time, date) = omnidoc_zip::dos_time(2000, 1, 1, 0, 0, 0);
        for (name, data) in parts {
            w.add_deflated(name.as_bytes(), data.as_bytes(), time, date)
                .unwrap();
        }
        w.finish().unwrap()
    }

    fn open(shapes: &str) -> Presentation {
        Presentation::open_bytes(&package(shapes, &[])).unwrap()
    }

    /// A text shape at (1pt, 2pt), 100pt × 50pt, with `body` as its text
    /// body, and an extension list after the transform.
    fn text_shape(body: &str) -> String {
        format!("<p:sp><p:spPr><a:xfrm><a:off x=\"12700\" y=\"25400\"/><a:ext cx=\"1270000\" cy=\"635000\"/></a:xfrm><a:prstGeom prst=\"rect\"/><a:extLst><a:ext uri=\"{{X}}\"/></a:extLst></p:spPr><p:txBody>{body}</p:txBody></p:sp>")
    }

    fn runs(p: &Presentation) -> Vec<(String, bool)> {
        p.slides[0].shapes[0].paragraphs[0]
            .runs
            .iter()
            .map(|r| (r.text.clone(), r.bold))
            .collect()
    }

    // ECMA-376 Part 1 21.1.2.2.4: a text field (`a:fld`) holds a run of
    // text, the value of the field when the file was saved.
    #[test]
    fn field_text_is_a_run() {
        let p = open(&text_shape(
            "<a:p><a:r><a:t>Slide </a:t></a:r><a:fld id=\"{1}\" type=\"slidenum\"><a:rPr b=\"1\"/><a:t>3</a:t></a:fld></a:p>",
        ));
        assert_eq!(
            runs(&p),
            [("Slide ".to_string(), false), ("3".to_string(), true)]
        );
    }

    // A line break is the `a:br` element (ECMA-376 Part 1 21.1.2.2.1). A
    // run whose text is a line feed is text, which HTML shows as a space.
    #[test]
    fn only_a_break_element_is_a_line_break() {
        let html = |body: &str| {
            let p = open(&text_shape(body));
            let mut b = Vec::new();
            write_runs(&mut b, &p.slides[0].shapes[0].paragraphs[0].runs);
            String::from_utf8(b).unwrap()
        };
        assert_eq!(
            html("<a:p><a:r><a:t>a</a:t></a:r><a:br/><a:r><a:t>b</a:t></a:r></a:p>"),
            "a<br>b"
        );
        assert_eq!(
            html("<a:p><a:r><a:t>a</a:t></a:r><a:r><a:t>&#10;</a:t></a:r><a:r><a:t>b</a:t></a:r></a:p>"),
            "a\nb"
        );
    }

    // A package has one main part, a slide one layout and a layout one
    // master (ECMA-376 Part 1 13.3). Two relationships of such a type are
    // an error.
    #[test]
    fn two_relationships_of_a_single_type_are_an_error() {
        let layout =
            "http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideLayout";
        let shape = text_shape("<a:p><a:r><a:t>Hi</a:t></a:r></a:p>");
        let two_layouts = rels(&[
            ("rId1", layout, "../slideLayouts/slideLayout1.xml"),
            ("rId2", layout, "../slideLayouts/slideLayout2.xml"),
        ]);
        let err = Presentation::open_bytes(&package(
            &shape,
            &[("ppt/slides/_rels/slide1.xml.rels", two_layouts)],
        ))
        .unwrap_err();
        assert!(
            matches!(err, PptxError::Relationships { count: 2, .. }),
            "{err}"
        );
        let two_mains = rels(&[
            ("rId1", REL_OFFICE_DOCUMENT, "ppt/presentation.xml"),
            ("rId2", REL_OFFICE_DOCUMENT, "ppt/presentation.xml"),
        ]);
        assert!(Presentation::open_bytes(&package(&shape, &[("_rels/.rels", two_mains)])).is_err());
        let one_layout = rels(&[("rId1", layout, "../slideLayouts/slideLayout1.xml")]);
        assert!(Presentation::open_bytes(&package(
            &shape,
            &[("ppt/slides/_rels/slide1.xml.rels", one_layout)],
        ))
        .is_ok());
    }

    // ECMA-376 Part 1 20.1.7.6: the frame is the `a:off` and `a:ext` of the
    // `xfrm` of the shape. An extension list entry (`a:extLst/a:ext`) after
    // the transform does not change the size.
    #[test]
    fn extension_list_is_not_the_frame() {
        let p = open(&text_shape("<a:p><a:r><a:t>Hi</a:t></a:r></a:p>"));
        let sh = &p.slides[0].shapes[0];
        assert_eq!(
            (sh.x_pt, sh.y_pt, sh.w_pt, sh.h_pt),
            (1.0, 2.0, 100.0, 50.0)
        );
        // An `off` or `ext` out of the transform is not the frame either.
        let p = open(
            "<p:sp><p:nvSpPr><p:nvPr><p:extLst><p:ext uri=\"{Y}\"/></p:extLst></p:nvPr></p:nvSpPr><p:txBody><a:p><a:r><a:t>Hi</a:t></a:r></a:p></p:txBody><a:off x=\"12700\" y=\"12700\"/></p:sp>",
        );
        let sh = &p.slides[0].shapes[0];
        assert_eq!((sh.x_pt, sh.y_pt, sh.w_pt, sh.h_pt), (0.0, 0.0, 0.0, 0.0));
    }

    // CT_Presentation has at most one `sldSz` and one `sldIdLst`: a second
    // one is an error, not a value read again. A presentation part with
    // content after its root element is not well-formed XML.
    #[test]
    fn repeated_presentation_elements_are_errors() {
        let pres = |body: &str| {
            let part = format!("<p:presentation {NS}>{body}</p:presentation>");
            let shape = text_shape("<a:p><a:r><a:t>Hi</a:t></a:r></a:p>");
            Presentation::open_bytes(&package(&shape, &[("ppt/presentation.xml", part)]))
        };
        let list = "<p:sldIdLst><p:sldId id=\"256\" r:id=\"rId1\"/></p:sldIdLst>";
        let size = "<p:sldSz cx=\"12700\" cy=\"25400\"/>";
        let p = pres(&format!("{list}{size}")).unwrap();
        assert_eq!((p.slide_w_pt, p.slide_h_pt, p.slides.len()), (1.0, 2.0, 1));
        for body in [format!("{list}{size}{size}"), format!("{list}{list}{size}")] {
            let err = pres(&body).unwrap_err();
            assert!(
                matches!(&err, PptxError::Presentation(XmlError::Repeated(_))),
                "{err:?}"
            );
        }
        let trailing = format!("<p:presentation {NS}>{list}</p:presentation><x/>");
        let shape = text_shape("<a:p><a:r><a:t>Hi</a:t></a:r></a:p>");
        let err = Presentation::open_bytes(&package(&shape, &[("ppt/presentation.xml", trailing)]))
            .unwrap_err();
        assert!(
            matches!(&err, PptxError::Presentation(XmlError::AfterRoot(_))),
            "{err:?}"
        );
    }

    // ECMA-376 Part 1 20.1.10.65 (ST_TextIndentLevelType): `lvl` is 0 to 8.
    // A value out of the range is the nearest end of it, so a negative level
    // is a list item at level 0 and a large level opens at most 9 lists.
    #[test]
    fn level_is_in_the_drawingml_range() {
        let levels = |body: &str| -> Vec<usize> {
            open(&text_shape(body)).slides[0].shapes[0]
                .paragraphs
                .iter()
                .map(|p| p.level)
                .collect()
        };
        let para = |lvl: &str| format!("<a:p><a:pPr lvl=\"{lvl}\"/><a:r><a:t>x</a:t></a:r></a:p>");
        let body: String = ["3", "-2", "9", "99999999999999999999", "x"]
            .iter()
            .map(|l| para(l))
            .collect();
        assert_eq!(levels(&body), [3, 0, 8, 8, 0]);

        let item = |level, bullet| Paragraph {
            level,
            bullet,
            runs: vec![Run {
                text: "x".into(),
                ..Run::default()
            }],
            ..Paragraph::default()
        };
        let mut b = Vec::new();
        write_bullet_run(
            &mut b,
            &[
                item(1, Bullet::Char),
                item(0, Bullet::Char),
                item(MAX_INDENT_LEVEL, Bullet::Auto),
            ],
        );
        let html = String::from_utf8(b).unwrap();
        assert_eq!(
            html,
            format!(
                "<ul><ul><li>x</li></ul></li><li>x{}<li>x{}</li></ul>",
                "<ol>".repeat(8),
                "</li></ol>".repeat(8)
            )
        );
    }
}
