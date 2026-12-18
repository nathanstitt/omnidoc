//! The document model: the body, the styles, the numbering, the notes and
//! the other parts. A property that can be absent is an `Option`; a value
//! that is one of several kinds is an enum.
//!
//! With the feature `serde`, each public type has a JSON form: camelCase
//! field names, enums tagged with `"type"` (a variant with a value keeps it
//! in `"value"`), and byte fields as base64 text. A field that is missing
//! is an error, except an `Option` field, which reads as `None`; a key that
//! the type does not have is an error, in a struct and in an enum object.
//! `tests/serde_golden.json` pins the form.

use std::collections::BTreeMap;

/// The WordprocessingML length unit: 1/20 point, 1/1440 inch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Twips(pub i64);

impl Twips {
    pub fn points(self) -> f64 {
        self.0 as f64 / 20.0
    }

    pub fn inches(self) -> f64 {
        self.0 as f64 / 1440.0
    }
}

/// An RRGGBB colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "camelCase", deny_unknown_fields)
)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

/// A parsed document. A caller may change it and write it again
/// ([`Document::to_bytes`], or [`crate::Editor`] to keep the parts that
/// did not change).
#[derive(Debug, Clone, Default, PartialEq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "camelCase", deny_unknown_fields)
)]
pub struct Document {
    pub body: Vec<Block>,
    /// `None` when the package has no styles part.
    pub styles: Option<Styles>,
    /// Original formatting parts, used while their respective models are unchanged.
    pub source_formatting: SourceFormatting,
    /// Theme, settings and font table parts referenced by the main document.
    pub layout_parts: BTreeMap<String, LayoutPart>,
    pub numbering: Option<Numbering>,
    /// The relationships of the main part by id: internal targets are part
    /// names, external targets are as written.
    pub rels: BTreeMap<String, Relationship>,
    /// The `word/media/` parts by part name.
    #[cfg_attr(feature = "serde", serde(with = "crate::serde_bytes_b64::map"))]
    pub media: BTreeMap<String, Vec<u8>>,
    /// The header and footer parts by relationship id.
    pub headers: BTreeMap<String, HeaderFooter>,
    pub footers: BTreeMap<String, HeaderFooter>,
    pub footnotes: Option<Notes>,
    pub endnotes: Option<Notes>,
    pub comments: Option<BTreeMap<i64, Comment>>,
    /// The relationships of the comments part by id, as
    /// [`HeaderFooter::rels`].
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "BTreeMap::is_empty")
    )]
    pub comment_rels: BTreeMap<String, Relationship>,
    /// The `customXml/` parts, kept as they are for a writer.
    #[cfg_attr(feature = "serde", serde(with = "crate::serde_bytes_b64::map"))]
    pub extra_parts: BTreeMap<String, Vec<u8>>,
    /// The last (body) section; US Letter when the document has none.
    pub section: SectionProps,
    /// Each section in document order.
    pub sections: Vec<SectionProps>,
}

/// Complete formatting XML, including properties outside the layout model.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "camelCase", deny_unknown_fields)
)]
pub struct SourceFormatting {
    #[cfg_attr(
        feature = "serde",
        serde(default, with = "crate::serde_bytes_b64::opt")
    )]
    pub(crate) styles: Option<Vec<u8>>,
    #[cfg_attr(
        feature = "serde",
        serde(default, with = "crate::serde_bytes_b64::opt")
    )]
    pub(crate) numbering: Option<Vec<u8>>,
    /// What the read mode `keep_unknown` keeps of each part that the model
    /// reads and that the writer writes ("document", "hdr:rId1",
    /// "ftr:rId2", "footnotes", "endnotes", "comments").
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "BTreeMap::is_empty")
    )]
    pub(crate) parts: BTreeMap<String, PartSource>,
}

/// The root of a part as read, for a writer that writes the part again.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "camelCase", deny_unknown_fields)
)]
pub(crate) struct PartSource {
    /// The start tag of the root element as written (all its namespace
    /// declarations and attributes), with `xmlns:r` added when it did not
    /// have it; "" when the root cannot be kept (the `w` or `r` prefix of
    /// the part is bound to another namespace).
    pub(crate) root: String,
    /// The namespace declarations of the root.
    pub(crate) bindings: Vec<(String, String)>,
    /// The children of the root before `w:body` (`w:background`).
    pub(crate) lead: String,
    /// What the model does not keep of the part, for the warning of a
    /// writer that writes it again.
    pub(crate) losses: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "camelCase", deny_unknown_fields)
)]
pub struct LayoutPart {
    pub content_type: String,
    #[cfg_attr(feature = "serde", serde(with = "crate::serde_bytes_b64"))]
    pub data: Vec<u8>,
}

#[derive(Debug, Clone, Default, PartialEq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "camelCase", deny_unknown_fields)
)]
pub struct Comment {
    pub id: i64,
    pub author: String,
    pub initials: String,
    pub date: String,
    pub body: Vec<Block>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "camelCase", deny_unknown_fields)
)]
pub struct Relationship {
    pub id: String,
    pub target: String,
    pub external: bool,
    /// The relationship type URI.
    pub kind: String,
}

/// A part of the document that holds blocks and has relationships of its
/// own: the body (the main part), a header or footer (by its relationship
/// id in [`Document::headers`] / [`Document::footers`]), the notes, or the
/// comments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Story {
    Body,
    Header(String),
    Footer(String),
    Footnotes,
    Endnotes,
    Comments,
}

#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(
        tag = "type",
        content = "value",
        rename_all = "camelCase",
        deny_unknown_fields
    )
)]
pub enum Block {
    Paragraph(Paragraph),
    Table(Table),
    /// An element that the model does not read, kept as its XML (read
    /// mode `keep_unknown` only).
    Unknown(RawXml),
}

/// An element that the model does not read, as the XML of the source: the
/// element with its children, and the namespaces that it uses declared on
/// it. Only the read mode `keep_unknown` makes one; the writer writes it
/// back at its place, and the layout skips it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct RawXml(pub(crate) String);

impl RawXml {
    /// The XML text of the element.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// What the read mode `keep_unknown` keeps of an element that the model
/// reads, so that a writer gives it back: the attributes and the
/// properties that the model does not read, the content controls around
/// the element, and the frame of an image. Only the reader makes one; a
/// host keeps it with its element, or drops it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "camelCase", deny_unknown_fields)
)]
pub struct Kept {
    /// The attributes of the element that the model does not read, as
    /// written, each after a space, with the declarations of their
    /// prefixes.
    pub(crate) attrs: String,
    /// The children of the properties element (`w:pPr`, `w:rPr`,
    /// `w:sectPr`, `w:tblPr`, `w:trPr`, `w:tcPr`) as written.
    pub(crate) props: Vec<String>,
    /// The children that the writer gives for the properties as read.
    pub(crate) props_read: Vec<String>,
    /// Elements that the model does not read at the start of the element:
    /// `w:tblPrEx` in a row; in a table, the elements before the first row.
    pub(crate) lead: String,
    /// Elements that the model does not read after the element, in its
    /// parent (between the rows of a table, the cells of a row).
    pub(crate) tail: String,
    /// The content controls around the element, the outer one first.
    pub(crate) sdt: Vec<SdtWrap>,
    /// The `w:drawing` of an image as read.
    pub(crate) frame: Option<KeptFrame>,
}

/// A content control (`w:sdt`) around blocks or inline content.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "camelCase", deny_unknown_fields)
)]
pub(crate) struct SdtWrap {
    /// Tells two controls with the same markup apart (one part).
    pub(crate) id: u64,
    /// The XML to the start of the content: `<w:sdt>`, `w:sdtPr`,
    /// `w:sdtEndPr`, `<w:sdtContent>`.
    pub(crate) open: String,
    /// The XML from the end of the content.
    pub(crate) close: String,
}

/// The `w:drawing` of an image as read, and the image as read: a writer
/// gives back the XML while the image is the same.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "camelCase", deny_unknown_fields)
)]
pub(crate) struct KeptFrame {
    pub(crate) xml: String,
    pub(crate) read: Box<Drawing>,
}

#[derive(Debug, Clone, Default, PartialEq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "camelCase", deny_unknown_fields)
)]
pub struct Paragraph {
    pub props: ParagraphProps,
    pub content: Vec<ParaChild>,
    /// The markup that the model does not read (read mode `keep_unknown`).
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub kept: Option<Box<Kept>>,
}

/// One inline member of a paragraph.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(
        tag = "type",
        content = "value",
        rename_all = "camelCase",
        deny_unknown_fields
    )
)]
pub enum ParaChild {
    Run(Run),
    Hyperlink(Hyperlink),
    Drawing(Drawing),
    /// A tracked change (`w:ins`, `w:del`) around inline content.
    Revision(Revision),
    /// The start of the range of a comment (`w:commentRangeStart`). A
    /// marker in a hyperlink moves to just before the link.
    CommentStart(i64),
    /// The end of the range of a comment; in a hyperlink it moves to just
    /// after the link.
    CommentEnd(i64),
    /// An inline element that the model does not read (read mode
    /// `keep_unknown` only).
    Unknown(RawXml),
}

#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "camelCase", deny_unknown_fields)
)]
pub struct Revision {
    pub kind: RevisionKind,
    pub id: i64,
    pub author: String,
    pub date: String,
    pub content: Vec<ParaChild>,
    /// The markup that the model does not read (read mode `keep_unknown`).
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub kept: Option<Box<Kept>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(
        tag = "type",
        content = "value",
        rename_all = "camelCase",
        deny_unknown_fields
    )
)]
pub enum RevisionKind {
    Insert,
    Delete,
}

/// The identity of a revision with no content: a cell mark, a property
/// change.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "camelCase", deny_unknown_fields)
)]
pub struct RevisionMark {
    pub id: i64,
    pub author: String,
    pub date: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "camelCase", deny_unknown_fields)
)]
pub struct Hyperlink {
    /// The `r:id` of an external target, or "".
    pub rel_id: String,
    /// The bookmark of an internal link, or "".
    pub anchor: String,
    /// The external URL, from the relationships.
    pub target: String,
    pub runs: Vec<Run>,
    /// The markup that the model does not read (read mode `keep_unknown`).
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub kept: Option<Box<Kept>>,
}

/// An image (`w:drawing` with an `a:blip`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "camelCase", deny_unknown_fields)
)]
pub struct Drawing {
    pub rel_id: String,
    /// 914400 EMU are one inch.
    pub width_emu: i64,
    pub height_emu: i64,
    /// A floating `wp:anchor` (else `wp:inline`).
    pub anchored: bool,
    pub wrap: Option<Wrap>,
    /// `wp:positionH/wp:align` ("left", "right", "center"), or "".
    pub align_h: String,
    /// The alt text (`wp:docPr` `descr`).
    pub description: String,
    pub title: String,
    /// The frame as read and the markup of its run (read mode
    /// `keep_unknown`): a writer keeps the frame while the fields above do
    /// not change, and sets its size, image and alt text when they do.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub kept: Option<Box<Kept>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(
        tag = "type",
        content = "value",
        rename_all = "camelCase",
        deny_unknown_fields
    )
)]
pub enum Wrap {
    Square,
    TopAndBottom,
    Tight,
    Through,
    None,
}

#[derive(Debug, Clone, Default, PartialEq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "camelCase", deny_unknown_fields)
)]
pub struct Table {
    /// The `w:gridCol` widths.
    pub grid: Vec<Twips>,
    pub rows: Vec<TableRow>,
    pub props: TableProps,
    /// The markup that the model does not read (read mode `keep_unknown`).
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub kept: Option<Box<Kept>>,
}

#[derive(Debug, Clone, Default, PartialEq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "camelCase", deny_unknown_fields)
)]
pub struct TableRow {
    pub cells: Vec<TableCell>,
    pub props: RowProps,
    /// The markup that the model does not read (read mode `keep_unknown`).
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub kept: Option<Box<Kept>>,
}

#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "camelCase", deny_unknown_fields)
)]
pub struct TableCell {
    pub blocks: Vec<Block>,
    /// `w:gridSpan`, 1 at least.
    pub grid_span: i64,
    pub v_merge: VMerge,
    pub props: CellProps,
    pub ins: Option<RevisionMark>,
    pub del: Option<RevisionMark>,
    /// The markup that the model does not read (read mode `keep_unknown`).
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub kept: Option<Box<Kept>>,
}

impl Default for TableCell {
    fn default() -> Self {
        TableCell {
            blocks: Vec::new(),
            grid_span: 1,
            v_merge: VMerge::None,
            props: CellProps::default(),
            ins: None,
            del: None,
            kept: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(
        tag = "type",
        content = "value",
        rename_all = "camelCase",
        deny_unknown_fields
    )
)]
pub enum VMerge {
    #[default]
    None,
    Restart,
    Continue,
}

#[derive(Debug, Clone, Default, PartialEq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "camelCase", deny_unknown_fields)
)]
pub struct TableProps {
    pub style_id: String,
    pub borders: BoxBorders,
    pub shading: Option<Color>,
    /// `w:tblW`; `None` when not set (or 0).
    pub width: Option<TableWidth>,
    pub justify: Justify,
    /// `w:tblLayout type="fixed"`.
    pub layout_fixed: bool,
}

/// The width of a table (`w:tblW`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(
        tag = "type",
        content = "value",
        rename_all = "camelCase",
        deny_unknown_fields
    )
)]
pub enum TableWidth {
    /// `type="dxa"` (and a type that is not `pct`).
    Dxa(Twips),
    /// `type="pct"`, in 1/50 percent.
    Pct(i64),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "camelCase", deny_unknown_fields)
)]
pub struct RowProps {
    pub is_header: bool,
    pub height: Twips,
}

#[derive(Debug, Clone, Default, PartialEq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "camelCase", deny_unknown_fields)
)]
pub struct CellProps {
    pub borders: BoxBorders,
    pub shading: Option<Color>,
    /// `w:tcW type="dxa"`; `None` when not set (or 0).
    pub width_dxa: Option<Twips>,
    pub v_align: CellVAlign,
    pub change: Option<Box<CellPropsChange>>,
}

#[derive(Debug, Clone, Default, PartialEq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "camelCase", deny_unknown_fields)
)]
pub struct CellPropsChange {
    pub mark: RevisionMark,
    pub previous: CellProps,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(
        tag = "type",
        content = "value",
        rename_all = "camelCase",
        deny_unknown_fields
    )
)]
pub enum CellVAlign {
    #[default]
    Top,
    Center,
    Bottom,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "camelCase", deny_unknown_fields)
)]
pub struct BoxBorders {
    pub top: Border,
    pub bottom: Border,
    pub left: Border,
    pub right: Border,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "camelCase", deny_unknown_fields)
)]
pub struct Border {
    /// `val="nil"` or `"none"`.
    pub none: bool,
    /// The border style as written ("single", "dashed", …), "" for none.
    pub style: String,
    /// `w:sz`, in 1/8 point.
    pub size_eighth_pt: i64,
    pub color: Option<Color>,
}

/// A `w:r`. The reader makes one run for the text between two breaks or
/// references, and one run for each break or reference.
#[derive(Debug, Clone, Default, PartialEq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "camelCase", deny_unknown_fields)
)]
pub struct Run {
    pub props: RunProps,
    pub content: RunContent,
    /// The markup that the model does not read (read mode `keep_unknown`).
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub kept: Option<Box<Kept>>,
}

#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(
        tag = "type",
        content = "value",
        rename_all = "camelCase",
        deny_unknown_fields
    )
)]
pub enum RunContent {
    /// Markup compatibility choices (e.g. grouped shapes) preserved for Office.
    AlternateContent(AlternateContent),
    /// The `w:t` and `w:delText` text, with `w:tab` as a tab.
    Text(String),
    Break(BreakKind),
    FootnoteRef(i64),
    EndnoteRef(i64),
    /// A comment reference; the run shows nothing.
    CommentRef(i64),
    /// A separator mark in a note body.
    NoteSep(NoteSep),
    /// A run child that the model does not read (read mode `keep_unknown`
    /// only); the run shows nothing.
    Unknown(RawXml),
}

/// A self-contained mc:AlternateContent subtree read from a run.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct AlternateContent(pub(crate) String);

impl Default for RunContent {
    fn default() -> Self {
        RunContent::Text(String::new())
    }
}

impl Run {
    /// The text of a text run, or "".
    pub fn text(&self) -> &str {
        match &self.content {
            RunContent::Text(t) => t,
            _ => "",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(
        tag = "type",
        content = "value",
        rename_all = "camelCase",
        deny_unknown_fields
    )
)]
pub enum NoteSep {
    Separator,
    Continuation,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(
        tag = "type",
        content = "value",
        rename_all = "camelCase",
        deny_unknown_fields
    )
)]
pub enum BreakKind {
    Line,
    Page,
    Column,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(
        tag = "type",
        content = "value",
        rename_all = "camelCase",
        deny_unknown_fields
    )
)]
pub enum Justify {
    #[default]
    Left,
    Center,
    Right,
    Both,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(
        tag = "type",
        content = "value",
        rename_all = "camelCase",
        deny_unknown_fields
    )
)]
pub enum VertAlign {
    #[default]
    Baseline,
    Superscript,
    Subscript,
}

/// How `w:spacing w:line` is read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(
        tag = "type",
        content = "value",
        rename_all = "camelCase",
        deny_unknown_fields
    )
)]
pub enum LineRule {
    /// A multiple of the natural line height, in 1/240 line.
    #[default]
    Auto,
    Exact,
    AtLeast,
}

/// The paragraph properties as written (`w:pPr`); `None` is not set.
#[derive(Debug, Clone, Default, PartialEq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "camelCase", deny_unknown_fields)
)]
pub struct ParagraphProps {
    pub style_id: String,
    pub justify: Option<Justify>,
    pub spacing_before: Option<Twips>,
    pub spacing_after: Option<Twips>,
    pub line: Option<Twips>,
    /// Set by `w:lineRule` also when `w:line` is not set.
    pub line_rule: LineRule,
    pub indent_left: Option<Twips>,
    pub indent_right: Option<Twips>,
    /// Negative for a hanging indent.
    pub first_line: Option<Twips>,
    pub page_break_before: bool,
    pub borders: Option<Box<BoxBorders>>,
    /// `w:numPr`: a paragraph with a `num_id` is a list item.
    pub num_id: Option<i64>,
    pub ilvl: i64,
    pub tab_stops: Vec<TabStop>,
    pub frame: Option<Box<FramePr>>,
    pub change: Option<Box<ParaPropsChange>>,
    /// The section that this paragraph ends (its `w:sectPr`).
    pub sect_pr: Option<Box<SectionProps>>,
}

#[derive(Debug, Clone, Default, PartialEq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "camelCase", deny_unknown_fields)
)]
pub struct ParaPropsChange {
    pub mark: RevisionMark,
    pub previous: ParagraphProps,
}

/// A text frame (`w:framePr`), most often a drop cap.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "camelCase", deny_unknown_fields)
)]
pub struct FramePr {
    pub drop_cap: String,
    pub lines: i64,
    pub wrap: String,
    pub h_anchor: String,
    pub v_anchor: String,
    pub w: Twips,
    pub h: Twips,
    pub h_space: Twips,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "camelCase", deny_unknown_fields)
)]
pub struct TabStop {
    pub pos: Twips,
    /// "left" (or ""), "center", "right", "decimal", "clear".
    pub align: String,
}

/// The run properties as written (`w:rPr`); `None` is not set.
#[derive(Debug, Clone, Default, PartialEq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "camelCase", deny_unknown_fields)
)]
pub struct RunProps {
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub underline: Option<bool>,
    /// In half points.
    pub size_half_pts: Option<i64>,
    pub color: Option<Color>,
    /// `w:rFonts` `ascii`, else `hAnsi`.
    pub family: Option<String>,
    pub strike: Option<bool>,
    pub vert_align: VertAlign,
    pub highlight: Option<Color>,
    /// The `w:highlight` name, for a writer.
    pub highlight_name: String,
    pub caps: Option<bool>,
    pub small_caps: Option<bool>,
    /// The `w:u` value ("single", "double", …), "" when not set or off.
    pub underline_style: String,
    pub underline_color: Option<Color>,
    /// The character style (`w:rStyle`): identity only.
    pub style_id: String,
    /// The background (`w:shd`).
    pub shading: Option<Color>,
    pub change: Option<Box<RunPropsChange>>,
}

#[derive(Debug, Clone, Default, PartialEq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "camelCase", deny_unknown_fields)
)]
pub struct RunPropsChange {
    pub mark: RevisionMark,
    pub previous: RunProps,
}

/// The page geometry of a `w:sectPr`.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "camelCase", deny_unknown_fields)
)]
pub struct SectionProps {
    /// How this section starts relative to the preceding section.
    /// An omitted type defaults to "nextPage".
    pub break_type: String,
    pub page_w: Twips,
    pub page_h: Twips,
    pub margin_top: Twips,
    pub margin_bottom: Twips,
    pub margin_left: Twips,
    pub margin_right: Twips,
    pub header: Twips,
    pub footer: Twips,
    pub gutter: Twips,
    /// The `r:id` of the default header and footer, or "".
    pub header_ref_default: String,
    pub footer_ref_default: String,
    /// The `w:footnotePr` of the section; `None` when it has none.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub footnote_pr: Option<NoteProps>,
    /// The `w:endnotePr` of the section; `None` when it has none.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub endnote_pr: Option<NoteProps>,
    /// The markup that the model does not read (read mode `keep_unknown`):
    /// the other references, the columns, the grid and the rest.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub kept: Option<Box<Kept>>,
}

/// The note properties of a section (`w:footnotePr`, `w:endnotePr`,
/// ECMA-376 Part 1, 17.11.11 and 17.11.4) or of the document (the same
/// elements in `settings.xml`). Each value is as written; "" or `None`
/// when the element does not set it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "camelCase", deny_unknown_fields)
)]
pub struct NoteProps {
    /// `w:pos`: `pageBottom`, `beneathText`, `sectEnd` or `docEnd`.
    #[cfg_attr(feature = "serde", serde(default))]
    pub pos: String,
    /// `w:numFmt` (ST_NumberFormat): `decimal`, `lowerRoman`, `chicago`, ….
    #[cfg_attr(feature = "serde", serde(default))]
    pub num_fmt: String,
    /// `w:numStart`: the number of the first note.
    #[cfg_attr(feature = "serde", serde(default))]
    pub num_start: Option<i64>,
    /// `w:numRestart`: `continuous`, `eachSect` or `eachPage`.
    #[cfg_attr(feature = "serde", serde(default))]
    pub num_restart: String,
}

impl Default for SectionProps {
    /// US Letter with 1 inch margins, Word's default.
    fn default() -> Self {
        SectionProps {
            break_type: String::new(),
            page_w: Twips(12240),
            page_h: Twips(15840),
            margin_top: Twips(1440),
            margin_bottom: Twips(1440),
            margin_left: Twips(1440),
            margin_right: Twips(1440),
            header: Twips(720),
            footer: Twips(720),
            gutter: Twips(0),
            header_ref_default: String::new(),
            footer_ref_default: String::new(),
            footnote_pr: None,
            endnote_pr: None,
            kept: None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "camelCase", deny_unknown_fields)
)]
pub struct HeaderFooter {
    pub blocks: Vec<Block>,
    /// The relationships of the part (`word/_rels/header1.xml.rels`) by
    /// id: the images and hyperlinks of its blocks name these, not those
    /// of the main part.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "BTreeMap::is_empty")
    )]
    pub rels: BTreeMap<String, Relationship>,
}

/// A footnotes or endnotes part.
#[derive(Debug, Clone, Default, PartialEq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "camelCase", deny_unknown_fields)
)]
pub struct Notes {
    pub by_id: BTreeMap<i64, Vec<Block>>,
    /// The explicit `w:type` of each typed note, keyed by `w:id`.
    /// An absent attribute denotes a normal note.
    pub types_by_id: BTreeMap<i64, String>,
    /// The relationships of the part by id, as [`HeaderFooter::rels`].
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "BTreeMap::is_empty")
    )]
    pub rels: BTreeMap<String, Relationship>,
}

impl Notes {
    pub fn note(&self, id: i64) -> Option<&[Block]> {
        self.by_id.get(&id).map(Vec::as_slice)
    }
}

/// The style table (`word/styles.xml`).
#[derive(Debug, Clone, Default, PartialEq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "camelCase", deny_unknown_fields)
)]
pub struct Styles {
    pub doc_default_run: RunProps,
    pub doc_default_para: ParagraphProps,
    pub by_id: BTreeMap<String, Style>,
    /// The paragraph style with `w:default="1"`, or "".
    pub default_para_id: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "camelCase", deny_unknown_fields)
)]
pub struct Style {
    pub id: String,
    pub name: String,
    /// "paragraph", "character", "table" or "numbering".
    pub kind: String,
    pub based_on: String,
    pub run: RunProps,
    pub para: ParagraphProps,
}

/// The list definitions (`word/numbering.xml`).
#[derive(Debug, Clone, Default, PartialEq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "camelCase", deny_unknown_fields)
)]
pub struct Numbering {
    /// The levels of each `w:abstractNum`, by `ilvl`.
    pub abstract_nums: BTreeMap<i64, BTreeMap<i64, NumLevel>>,
    /// The `w:num` instances by `numId`.
    pub instances: BTreeMap<i64, NumInstance>,
}

impl Numbering {
    /// The level of (`num_id`, `ilvl`).
    pub fn level(&self, num_id: i64, ilvl: i64) -> Option<&NumLevel> {
        let inst = self.instances.get(&num_id)?;
        if let Some(level) = inst.overrides.get(&ilvl).and_then(|o| o.level.as_ref()) {
            return Some(level);
        }
        self.abstract_nums.get(&inst.abstract_id?)?.get(&ilvl)
    }

    /// The first counter value: the `w:startOverride` of the instance, the
    /// `w:start` of the level, else 1.
    pub fn start_at(&self, num_id: i64, ilvl: i64) -> i64 {
        let Some(inst) = self.instances.get(&num_id) else {
            return 1;
        };
        if let Some(start) = inst.overrides.get(&ilvl).and_then(|o| o.start) {
            return start;
        }
        self.level(num_id, ilvl).and_then(|l| l.start).unwrap_or(1)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "camelCase", deny_unknown_fields)
)]
pub struct NumInstance {
    /// `None` when the instance names none.
    pub abstract_id: Option<i64>,
    pub overrides: BTreeMap<i64, LevelOverride>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "camelCase", deny_unknown_fields)
)]
pub struct LevelOverride {
    /// Replacement numbering level for this list instance.
    pub level: Option<NumLevel>,
    pub start: Option<i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "camelCase", deny_unknown_fields)
)]
pub struct NumLevel {
    pub format: NumFmt,
    /// The `w:lvlText` pattern ("%1.", "•").
    pub text: String,
    pub start: Option<i64>,
    pub indent_left: Option<Twips>,
    pub hanging: Option<Twips>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(
        tag = "type",
        content = "value",
        rename_all = "camelCase",
        deny_unknown_fields
    )
)]
pub enum NumFmt {
    #[default]
    Decimal,
    Bullet,
    LowerRoman,
    UpperRoman,
    LowerLetter,
    UpperLetter,
    None,
}
