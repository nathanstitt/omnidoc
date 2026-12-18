//! The OpenDocument reader (odt, ods, odp). It reads `content.xml` of a
//! package as one stream of tokens and builds HTML, as the PPTX, RTF and
//! XLSX frontends do; the HTML pipeline lays the result out. From
//! `styles.xml` it reads the list styles (a numbered or a bulleted level),
//! the outline style, the page layouts of the master pages, and, for a
//! text document, the headers and footers of the master pages that the
//! body uses (a second pass over the part, after the body). The manifest
//! refuses an encrypted package. The pictures that the body names become
//! `data:` URLs.
//!
//! The styles of runs and paragraphs (fonts, colours, sizes) are not read.
//! Comments, tracked deletions, hidden sections and pictures that cannot
//! be shown are left out. Each such case gives a `tracing` WARN line that
//! names the ODF element: one line for each kind, with the count, at the
//! end of the document.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use omnidoc_xml::escape;
use omnidoc_xml::ns::{Name, NsDecoder, NsToken, StartElement};
use omnidoc_zip::path;

use crate::format::Format;
use base64::Engine as _;

use crate::frontends::{base64 as to_base64, escape_into};

/// The cap on one decompressed part.
pub(crate) const MAX_PART_SIZE: usize = 256 << 20;

/// The cap on `META-INF/manifest.xml`, as in detection: a manifest is
/// small.
const MAX_MANIFEST_SIZE: usize = 1 << 20;

/// The cap on the decompressed bytes of all the parts that are read.
pub(crate) const MAX_TOTAL_PART_BYTES: usize = 512 << 20;

/// The cap on the table cells of one document.
pub(crate) const MAX_EXPANDED_CELLS: usize = 1_000_000;

/// The cap on the bytes that the copies of repeated cells and rows add to
/// the output: a small cell that repeats a million times is within
/// [`MAX_EXPANDED_CELLS`], but a large one is not within memory.
const MAX_REPEATED_BYTES: usize = 64 << 20;

/// The cap on the depth of nested elements.
pub(crate) const MAX_DEPTH: usize = 256;

/// The cap on the nested output contexts (the body, and each open row,
/// cell, text box, shape, note citation and note body). The content of a
/// context is copied into its parent at its end, so each level copies the
/// content again; the cap bounds that work.
pub(crate) const MAX_CONTEXTS: usize = 16;

/// The cap on the spaces of one `text:s`.
const MAX_SPACES: usize = 1000;

/// The cap on the spaces that `text:s` gives in one document: past it,
/// each `text:s` gives one space.
const MAX_EXPANDED_SPACES: usize = 1 << 20;

/// The cap on the bytes of the `data:` URLs of the pictures in the HTML of
/// one document. A picture is read once, but each frame that names it
/// writes it again.
const MAX_PICTURE_BYTES: usize = 512 << 20;

/// The caps of one conversion: the constants of this module, which the
/// tests make small.
#[derive(Clone, Copy)]
struct Caps {
    /// [`MAX_EXPANDED_CELLS`].
    cells: usize,
    /// [`MAX_REPEATED_BYTES`].
    repeated_bytes: usize,
    /// [`MAX_EXPANDED_SPACES`].
    spaces: usize,
    /// [`MAX_PICTURE_BYTES`].
    pictures: usize,
}

impl Default for Caps {
    fn default() -> Caps {
        Caps {
            cells: MAX_EXPANDED_CELLS,
            repeated_bytes: MAX_REPEATED_BYTES,
            spaces: MAX_EXPANDED_SPACES,
            pictures: MAX_PICTURE_BYTES,
        }
    }
}

const OFFICE: &str = "urn:oasis:names:tc:opendocument:xmlns:office:1.0";
const STYLE: &str = "urn:oasis:names:tc:opendocument:xmlns:style:1.0";
const TEXT: &str = "urn:oasis:names:tc:opendocument:xmlns:text:1.0";
const TABLE: &str = "urn:oasis:names:tc:opendocument:xmlns:table:1.0";
const DRAW: &str = "urn:oasis:names:tc:opendocument:xmlns:drawing:1.0";
const SVG: &str = "urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0";
const XLINK: &str = "http://www.w3.org/1999/xlink";
const MANIFEST: &str = "urn:oasis:names:tc:opendocument:xmlns:manifest:1.0";
const PRESENTATION: &str = "urn:oasis:names:tc:opendocument:xmlns:presentation:1.0";

const FO: &str = "urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0";

/// The namespaces of the log lines and errors, with their usual prefix.
const PREFIXES: [(&str, &str); 10] = [
    (FO, "fo"),
    (OFFICE, "office"),
    (STYLE, "style"),
    (TEXT, "text"),
    (TABLE, "table"),
    (DRAW, "draw"),
    (SVG, "svg"),
    (XLINK, "xlink"),
    (MANIFEST, "manifest"),
    (PRESENTATION, "presentation"),
];

/// A package that cannot be read.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub(crate) enum OdfError {
    /// The data is not a ZIP archive, or `content.xml` cannot be
    /// decompressed.
    #[error("not an ODF file")]
    Zip(#[source] omnidoc_zip::Error),
    #[error("not an ODF file: no content.xml")]
    NoContent,
    /// The manifest gives encryption data for `content.xml`.
    #[error("the ODF file is encrypted")]
    Encrypted,
    /// `content.xml` is not well-formed XML. `element` is the last element
    /// that the reader started, or "" at the top of the part.
    #[error("malformed XML in {}", if element.is_empty() { "content.xml" } else { element.as_str() })]
    Xml {
        element: String,
        #[source]
        source: omnidoc_xml::dom::XmlError,
    },
    /// `content.xml` is larger than [`MAX_PART_SIZE`].
    #[error("content.xml is larger than {MAX_PART_SIZE} bytes")]
    TooLarge,
    /// `content.xml` would take the parts read past the budget (the
    /// value) of the package.
    #[error("the parts of the ODF file are larger than {0} bytes in all")]
    Budget(usize),
}

/// The HTML of a package, and the page size of a presentation.
pub(crate) struct OdfHtml {
    pub html: Vec<u8>,
    /// The width and the height in points, or `None`.
    pub page_size_pt: Option<(f64, f64)>,
}

/// The HTML of an ODF package of `format`, and the page size of a
/// presentation.
pub(crate) fn to_html(data: &[u8], format: Format) -> Result<OdfHtml, OdfError> {
    let mut pkg = Package::open(data)?;
    convert_package(&mut pkg, format, Caps::default())
}

/// [`to_html`] of an open package, with the caps `caps`.
fn convert_package(pkg: &mut Package, format: Format, caps: Caps) -> Result<OdfHtml, OdfError> {
    // A manifest that cannot be read leaves the check to content.xml:
    // encrypted bytes are not XML.
    match pkg.read_limited(b"META-INF/manifest.xml", MAX_MANIFEST_SIZE) {
        Ok(manifest) if is_encrypted(&manifest) => return Err(OdfError::Encrypted),
        Ok(_) | Err(PartError::Missing) => {}
        Err(e) => tracing::warn!(
            "odf: skipping META-INF/manifest.xml: {}; the check for encryption is not made",
            e.reason()
        ),
    }
    let content = match pkg.read(b"content.xml") {
        Ok(c) => c,
        Err(PartError::Missing) => return Err(OdfError::NoContent),
        Err(PartError::TooLarge(_)) => return Err(OdfError::TooLarge),
        Err(PartError::Budget(budget)) => return Err(OdfError::Budget(budget)),
        Err(PartError::Zip(e)) => return Err(OdfError::Zip(e)),
    };
    let mut styles = Styles::default();
    let styles_xml = match pkg.read(b"styles.xml") {
        Ok(s) => {
            read_styles(&s, &mut styles);
            Some(s)
        }
        Err(PartError::Missing) => None,
        Err(e) => {
            tracing::warn!("odf: skipping styles.xml: {}", e.reason());
            None
        }
    };
    let mut c = Converter::new(pkg, format, styles, caps);
    c.run(&content)?;
    if let Some(s) = &styles_xml {
        c.run_masters(s);
    }
    let page_size_pt = c.page_size();
    Ok(OdfHtml {
        html: c.finish(),
        page_size_pt,
    })
}

/// The parts of a package, read on demand within the caps.
struct Package<'a> {
    zip: omnidoc_zip::Archive<'a>,
    /// The index of each part name (with no leading `/`); the first entry
    /// of a name wins.
    index: HashMap<Vec<u8>, usize>,
    /// The decompressed bytes read so far.
    total: usize,
    /// The cap on `total`: [`MAX_TOTAL_PART_BYTES`], which the tests make
    /// small.
    budget: usize,
}

/// Why a part was not read.
#[derive(Debug)]
enum PartError {
    Missing,
    /// The part is larger than its cap (the value).
    TooLarge(usize),
    /// The part would take the total past the budget (the value) of the
    /// package.
    Budget(usize),
    Zip(omnidoc_zip::Error),
}

impl PartError {
    /// The reason, for a log line.
    fn reason(&self) -> String {
        match self {
            PartError::Missing => "not in the package".into(),
            PartError::TooLarge(cap) => format!("larger than {cap} bytes"),
            PartError::Budget(budget) => {
                format!("the parts read are larger than {budget} bytes in all")
            }
            PartError::Zip(e) => e.to_string(),
        }
    }
}

impl<'a> Package<'a> {
    fn open(data: &'a [u8]) -> Result<Package<'a>, OdfError> {
        let zip = omnidoc_zip::Archive::new(data).map_err(OdfError::Zip)?;
        let mut index = HashMap::new();
        for (i, f) in zip.files.iter().enumerate() {
            let name = f.name.strip_prefix(b"/").unwrap_or(&f.name);
            index.entry(name.to_vec()).or_insert(i);
        }
        Ok(Package {
            zip,
            index,
            total: 0,
            budget: MAX_TOTAL_PART_BYTES,
        })
    }

    /// The bytes of the part `name`, at most [`MAX_PART_SIZE`].
    fn read(&mut self, name: &[u8]) -> Result<Vec<u8>, PartError> {
        self.read_limited(name, MAX_PART_SIZE)
    }

    /// The bytes of the part `name`, at most `cap`. The declared size and
    /// the bytes read are both checked against the caps: a header can give
    /// a false size.
    fn read_limited(&mut self, name: &[u8], cap: usize) -> Result<Vec<u8>, PartError> {
        let f = self
            .index
            .get(name)
            .and_then(|&i| self.zip.files.get(i))
            .ok_or(PartError::Missing)?;
        if f.uncompressed_size > cap as u64 {
            return Err(PartError::TooLarge(cap));
        }
        let b = self.zip.read(f, cap as u64 + 1).map_err(PartError::Zip)?;
        if b.len() > cap {
            return Err(PartError::TooLarge(cap));
        }
        if self.total + b.len() > self.budget {
            return Err(PartError::Budget(self.budget));
        }
        self.total += b.len();
        Ok(b)
    }
}

/// Whether the manifest gives encryption data for `content.xml` (ODF 1.3
/// Part 2, 4.8), or for `encrypted-package`, which holds the whole package
/// of an ODF 1.4 file that is encrypted as a whole. A manifest that is not
/// well-formed gives what was read before the error.
fn is_encrypted(manifest: &[u8]) -> bool {
    let mut dec = NsDecoder::new(manifest);
    let mut entry: Option<String> = None;
    while let Ok(Some(tok)) = dec.token() {
        match tok {
            NsToken::Start(el) if is(&el.name, MANIFEST, "file-entry") => {
                entry = el.attr_in("full-path", &[MANIFEST]).map(str::to_string);
            }
            NsToken::Start(el) if is(&el.name, MANIFEST, "encryption-data") => {
                let name = entry.as_deref().map(|p| p.trim_start_matches(['.', '/']));
                if matches!(name, Some("content.xml" | "encrypted-package")) {
                    return true;
                }
            }
            NsToken::End(name) if is(&name, MANIFEST, "file-entry") => entry = None,
            _ => {}
        }
    }
    false
}

fn is(name: &Name, space: &str, local: &str) -> bool {
    name.space == space && name.local == local
}

/// The name with its usual prefix (`text:p`), for log lines and errors.
fn label(name: &Name) -> String {
    match PREFIXES.iter().find(|(uri, _)| *uri == name.space) {
        Some((_, prefix)) => format!("{prefix}:{}", name.local),
        None => name.local.clone(),
    }
}

/// One level of a list style.
#[derive(Debug, Clone, Default)]
struct ListLevel {
    /// `text:list-level-style-number`.
    number: bool,
    /// `text:start-value`, 1 when absent.
    start: i64,
    /// `style:num-format` ("1", "a", "A", "i", "I", or "" for no number).
    num_format: String,
}

/// What the reader takes from the styles.
#[derive(Debug, Default)]
struct Styles {
    /// The levels (1 to 10) of each list style.
    lists: HashMap<String, HashMap<usize, ListLevel>>,
    /// The package has paragraph or text styles, which are not read.
    has_styles: bool,
    /// The page layout of each master page.
    masters: HashMap<String, String>,
    /// The size in points of each page layout that has a valid width and
    /// height.
    layouts: HashMap<String, (f64, f64)>,
    /// The names of the master pages, in the order of `styles.xml`.
    master_order: Vec<String>,
    /// The master page that each paragraph or table style starts
    /// (`style:master-page-name`).
    style_masters: HashMap<String, String>,
    /// The levels of the outline style that have a number format.
    outline_numbered: HashSet<usize>,
}

impl Styles {
    /// The master page of a document that names none: "Standard" (the
    /// default page style of LibreOffice and of OpenOffice), else the
    /// first master page.
    fn default_master(&self) -> Option<String> {
        let standard = self.master_order.iter().find(|m| *m == "Standard");
        standard.or(self.master_order.first()).cloned()
    }

    /// Records the master page that a `style:style` starts, if it names
    /// one.
    fn take_master(&mut self, el: &StartElement) {
        let name = el.attr_in("name", &[STYLE]);
        let master = el
            .attr_in("master-page-name", &[STYLE])
            .filter(|m| !m.is_empty());
        if let (Some(name), Some(master)) = (name, master) {
            self.style_masters
                .insert(name.to_string(), master.to_string());
        }
    }

    /// Reads a list style element of the list style `current`: a level, or
    /// a paragraph or text style.
    fn take(&mut self, el: &StartElement, current: Option<&str>) {
        if el.name.space == STYLE && matches!(el.name.local.as_str(), "style" | "default-style") {
            self.has_styles = true;
            return;
        }
        if el.name.space != TEXT {
            return;
        }
        let number = match el.name.local.as_str() {
            "list-level-style-number" => true,
            "list-level-style-bullet" | "list-level-style-image" => false,
            _ => return,
        };
        let (Some(style), Some(level)) = (
            current,
            el.attr_in("level", &[TEXT])
                .and_then(|l| l.trim().parse::<usize>().ok()),
        ) else {
            return;
        };
        let start = el
            .attr_in("start-value", &[TEXT])
            .and_then(|v| v.trim().parse::<i64>().ok())
            .unwrap_or(1);
        let num_format = el
            .attr_in("num-format", &[STYLE])
            .unwrap_or("1")
            .to_string();
        self.lists.entry(style.to_string()).or_default().insert(
            level,
            ListLevel {
                number,
                start,
                num_format,
            },
        );
    }
}

/// Reads the list styles, the master pages of paragraph and table styles
/// and the outline style of `office:styles` in `styles.xml`: the body
/// cannot name the automatic styles of `styles.xml` (ODF 1.3 Part 3,
/// 3.15.3). Also the master pages and their page layouts. A part that is
/// not well-formed keeps the styles before the error, with a log line.
fn read_styles(data: &[u8], styles: &mut Styles) {
    let mut dec = NsDecoder::new(data);
    let mut current: Option<String> = None;
    let mut in_styles = false;
    let mut in_outline = false;
    let mut layout: Option<String> = None;
    loop {
        match dec.token() {
            Ok(Some(NsToken::Start(el))) => {
                if in_styles && is(&el.name, STYLE, "style") {
                    styles.take_master(&el);
                }
                if is(&el.name, STYLE, "master-page") {
                    let name = el.attr_in("name", &[STYLE]);
                    if let Some(name) = name {
                        styles.master_order.push(name.to_string());
                    }
                    if let (Some(name), Some(layout)) =
                        (name, el.attr_in("page-layout-name", &[STYLE]))
                    {
                        styles.masters.insert(name.to_string(), layout.to_string());
                    }
                } else if is(&el.name, TEXT, "outline-style") {
                    in_outline = in_styles;
                } else if in_outline && is(&el.name, TEXT, "outline-level-style") {
                    let level = el
                        .attr_in("level", &[TEXT])
                        .and_then(|l| l.trim().parse::<usize>().ok());
                    let numbered = el
                        .attr_in("num-format", &[STYLE])
                        .is_some_and(|f| !f.is_empty());
                    if let (Some(level), true) = (level, numbered) {
                        styles.outline_numbered.insert(level);
                    }
                } else if is(&el.name, STYLE, "page-layout") {
                    layout = el.attr_in("name", &[STYLE]).map(str::to_string);
                } else if is(&el.name, STYLE, "page-layout-properties") {
                    let size = (
                        el.attr_in("page-width", &[FO]).and_then(length_px),
                        el.attr_in("page-height", &[FO]).and_then(length_px),
                    );
                    if let (Some(name), (Some(w), Some(h))) = (layout.clone(), size) {
                        // CSS pixels are 1/96 inch; points are 1/72.
                        styles.layouts.insert(name, (w * 0.75, h * 0.75));
                    }
                } else if is(&el.name, OFFICE, "styles") {
                    in_styles = true;
                } else if is(&el.name, TEXT, "list-style") {
                    current = el
                        .attr_in("name", &[STYLE])
                        .filter(|_| in_styles)
                        .map(str::to_string);
                } else {
                    styles.take(&el, current.as_deref());
                }
            }
            Ok(Some(NsToken::End(name))) if is(&name, OFFICE, "styles") => in_styles = false,
            Ok(Some(NsToken::End(name))) if is(&name, TEXT, "list-style") => current = None,
            Ok(Some(NsToken::End(name))) if is(&name, TEXT, "outline-style") => in_outline = false,
            Ok(Some(NsToken::End(name))) if is(&name, STYLE, "page-layout") => layout = None,
            Ok(Some(_)) => {}
            Ok(None) => return,
            Err(e) => {
                tracing::warn!("odf: skipping the rest of styles.xml: {e}");
                return;
            }
        }
    }
}

/// A length of ODF (`2cm`, `0.5in`, `12pt`) in CSS pixels.
fn length_px(s: &str) -> Option<f64> {
    let s = s.trim();
    let split = s
        .find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-' || c == '+'))
        .unwrap_or(s.len());
    let v: f64 = s[..split].parse().ok()?;
    let px = match &s[split..] {
        "cm" => v * 96.0 / 2.54,
        "mm" => v * 96.0 / 25.4,
        "in" => v * 96.0,
        "pt" => v * 96.0 / 72.0,
        "pc" => v * 16.0,
        "px" => v,
        _ => return None,
    };
    (px.is_finite() && px > 0.0).then_some(px)
}

/// The MIME type of a picture that the HTML pipeline shows, or `None`. The
/// content decides, not the name: a name can be false.
fn picture_mime(data: &[u8]) -> Option<&'static str> {
    if data.starts_with(b"GIF87a") || data.starts_with(b"GIF89a") {
        return Some("image/gif");
    }
    match crate::detect::detect_format(data, "") {
        Format::Png => Some("image/png"),
        Format::Jpeg => Some("image/jpeg"),
        Format::Svg => Some("image/svg+xml"),
        _ => None,
    }
}

/// `%XX` escapes decoded, or `None` when the result is not UTF-8.
fn percent_decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |c: u8| (c as char).to_digit(16);
        if b[i] == b'%' && i + 2 < b.len() {
            if let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2])) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8(out).ok()
}

/// An output context: the body, the body of a note, the content of a text
/// box or a shape, or the citation of a note.
#[derive(Default)]
struct Ctx {
    out: Vec<u8>,
    /// The text of a citation, not escaped; `None` in the other contexts.
    raw: Option<String>,
    /// The open paragraphs and headings.
    paras: usize,
    /// The boxes of the open paragraph, given after it: a box holds
    /// blocks, which a paragraph cannot hold.
    pending: Vec<u8>,
    /// The open lists.
    lists: Vec<List>,
    /// The length of `out` after the last white-space span: a span that
    /// starts there continues it.
    ws_end: Option<usize>,
}

/// The span of the spaces and tabs of `text:s` and `text:tab`.
const WS_OPEN: &str = "<span style=\"white-space:pre-wrap\">";
const WS_CLOSE: &str = "</span>";

/// An open `text:list`.
struct List {
    /// The list style, given or of the enclosing list.
    style: Option<String>,
    level: usize,
    ordered: bool,
    /// The number of the next item.
    next: i64,
    /// The next item needs its number written (after a list header).
    write_value: bool,
}

/// An open `draw:frame`: its size, and whether one of its contents was
/// given. A frame holds alternatives; the first that can be shown wins.
struct Frame {
    width: Option<f64>,
    height: Option<f64>,
    done: bool,
    /// The first content that could not be shown.
    failure: Option<(PicKind, String)>,
}

/// The kinds of picture that the reader cannot show; each kind gives one
/// counted line for the document.
#[derive(Clone, Copy)]
enum PicKind {
    Image,
    Object,
}

/// An open `table:table`.
struct TableState {
    /// The open `table:table-header-rows`.
    header: usize,
    /// The empty rows after the last row that has content: they are given
    /// only when a later row has content, so that no repeat of empty rows
    /// is expanded for nothing.
    pending_rows: u64,
}

/// An open `table:table-row`.
struct RowState {
    repeat: u64,
    /// `cells` at the start: a copy of the row costs what the row added,
    /// the cells of its nested tables too.
    cells_before: usize,
    /// The cells given: those of a repeat count each.
    emitted: usize,
    /// The empty cells after the last cell that has content, given only
    /// when a later cell has content.
    pending: Vec<EmptyCells>,
}

/// A run of empty cells.
struct EmptyCells {
    tag: String,
    end: &'static str,
    count: u64,
}

/// Adds `count` empty cells of `tag` to the runs of a row.
/// A run of the same tag grows its count: a row of many single empty
/// cells keeps one entry, not one for each cell.
fn push_empty(pending: &mut Vec<EmptyCells>, tag: String, end: &'static str, count: u64) {
    match pending.last_mut() {
        Some(last) if last.tag == tag && last.end == end => {
            last.count = last.count.saturating_add(count);
        }
        _ => pending.push(EmptyCells { tag, end, count }),
    }
}

/// An open `table:table-cell`.
struct CellState {
    /// `cells` at the start, for the cells of nested tables.
    cells_before: usize,
    /// The start tag without its `>`, and the end tag.
    tag: String,
    end: &'static str,
    repeat: u64,
    /// The value of a cell that has no text.
    value: Option<String>,
}

/// An open `text:note`.
struct Note {
    id: usize,
    citation: String,
    body: Vec<u8>,
    marked: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SkipKind {
    Silent,
    /// `text:tracked-changes`: each deletion is logged.
    TrackedChanges,
    /// `presentation:notes`: counted when it holds text.
    Notes,
}

/// A subtree that the reader skips: tokens are dropped until an end tag
/// takes the depth back to `until`.
struct Skip {
    until: usize,
    kind: SkipKind,
}

/// What the end tag of an open element does.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Open {
    Nothing,
    Body,
    ListStyle,
    /// Writes the end tag.
    Close(&'static str),
    /// A paragraph or heading with its end tag.
    Para(&'static str),
    List,
    Note,
    Citation,
    NoteBody,
    /// A text box or a shape; `deferred` when it is given after the
    /// paragraph.
    Box {
        deferred: bool,
    },
    Frame,
    /// A `draw:image` with its data in `office:binary-data`.
    Image,
    BinaryData,
    Table,
    HeaderRows,
    Row,
    Cell,
    /// A `style:style`.
    StyleDef,
    /// A `style:master-page` of `styles.xml`.
    Master,
    /// A header or a footer of a master page that the document uses.
    Region {
        footer: bool,
        rank: u8,
    },
}

/// The HTML of a header or a footer of a master page.
struct Region {
    footer: bool,
    /// 0 for the first page, 1 for each page, 2 for the left pages.
    rank: u8,
    html: Rc<[u8]>,
}

#[cfg(test)]
thread_local! {
    /// The steps of the master-page code, for a test that its work is
    /// linear in the input.
    static MASTER_STEPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Counts one step of the master-page code (in tests only).
fn master_step() {
    #[cfg(test)]
    MASTER_STEPS.with(|s| s.set(s.get() + 1));
}

const HEADINGS: [(&str, &str); 6] = [
    ("<h1>", "</h1>"),
    ("<h2>", "</h2>"),
    ("<h3>", "</h3>"),
    ("<h4>", "</h4>"),
    ("<h5>", "</h5>"),
    ("<h6>", "</h6>"),
];

/// The elements that give nothing, with no log line: marks, declarations,
/// templates of indexes, column definitions and settings.
fn gives_nothing(name: &Name) -> bool {
    let l = name.local.as_str();
    match name.space.as_str() {
        TEXT => {
            matches!(
                l,
                "soft-page-break"
                    | "bookmark"
                    | "bookmark-start"
                    | "bookmark-end"
                    | "bookmark-ref-start"
                    | "reference-mark"
                    | "reference-mark-start"
                    | "reference-mark-end"
                    | "change"
                    | "change-start"
                    | "change-end"
                    | "sequence-decls"
                    | "variable-decls"
                    | "user-field-decls"
                    | "dde-connection-decls"
                    | "alphabetical-index-auto-mark-file"
                    | "toc-mark"
                    | "toc-mark-start"
                    | "toc-mark-end"
                    | "alphabetical-index-mark"
                    | "alphabetical-index-mark-start"
                    | "alphabetical-index-mark-end"
                    | "user-index-mark"
                    | "user-index-mark-start"
                    | "user-index-mark-end"
            ) || l.ends_with("-source")
        }
        OFFICE => matches!(
            l,
            "annotation-end" | "forms" | "scripts" | "event-listeners"
        ),
        TABLE => matches!(
            l,
            "table-column"
                | "table-columns"
                | "table-column-group"
                | "table-header-columns"
                | "covered-table-cell"
                | "named-expressions"
                | "database-ranges"
                | "content-validations"
                | "calculation-settings"
                | "label-ranges"
                | "dde-links"
                | "data-pilot-tables"
                | "consolidation"
        ),
        DRAW => matches!(
            l,
            "contour-polygon"
                | "contour-path"
                | "image-map"
                | "enhanced-geometry"
                | "glue-point"
                | "control"
        ),
        SVG => matches!(l, "title" | "desc"),
        // Settings hold no slide text.
        PRESENTATION => l == "settings",
        _ => false,
    }
}

/// The drawing shapes that can hold text.
fn is_shape(name: &Name) -> bool {
    name.space == DRAW
        && matches!(
            name.local.as_str(),
            "custom-shape"
                | "rect"
                | "line"
                | "polyline"
                | "polygon"
                | "regular-polygon"
                | "path"
                | "circle"
                | "ellipse"
                | "connector"
                | "caption"
                | "measure"
                | "g"
        )
}

/// The embedded objects of a frame, which the reader does not read.
fn is_object(name: &Name) -> bool {
    name.space == DRAW
        && matches!(
            name.local.as_str(),
            "object" | "object-ole" | "plugin" | "applet" | "floating-frame"
        )
}

/// The number in a `number-*-repeated` attribute: 1 when it is absent or
/// not a positive number.
fn repeat_of(el: &StartElement, key: &str) -> u64 {
    el.attr_in(key, &[TABLE])
        .and_then(|v| v.trim().parse::<u64>().ok())
        .filter(|n| *n > 0)
        .unwrap_or(1)
}

/// Whether the HTML of a cell has no content: nothing but empty
/// paragraphs.
fn is_blank(html: &[u8]) -> bool {
    let mut rest = html;
    loop {
        rest = rest.trim_ascii_start();
        match rest.strip_prefix(b"<p></p>") {
            Some(r) => rest = r,
            None => return rest.is_empty(),
        }
    }
}

/// The HTML of one cell.
fn cell_html(tag: &str, inner: &[u8], end: &str) -> Vec<u8> {
    let mut b = Vec::with_capacity(tag.len() + inner.len() + end.len() + 1);
    b.extend_from_slice(tag.as_bytes());
    b.push(b'>');
    b.extend_from_slice(inner);
    b.extend_from_slice(end.as_bytes());
    b
}

/// The body element that a format has.
fn body_of(format: Format) -> &'static str {
    match format {
        Format::Ods => "spreadsheet",
        Format::Odp => "presentation",
        _ => "text",
    }
}

/// The stream converter from `content.xml` to HTML.
struct Converter<'p, 'a> {
    pkg: &'p mut Package<'a>,
    format: Format,
    styles: Styles,
    /// Never empty: the first is the body.
    ctx: Vec<Ctx>,
    /// One for each open element that is not skipped.
    opens: Vec<Open>,
    depth: usize,
    skip: Option<Skip>,
    in_body: bool,
    /// The `text:list-style` of the automatic styles that is being read.
    list_style: Option<String>,
    notes: Vec<Note>,
    open_notes: Vec<Note>,
    frames: Vec<Frame>,
    tables: Vec<TableState>,
    rows: Vec<RowState>,
    cell_states: Vec<CellState>,
    /// The cells given, for the cap `caps.cells`.
    cells: usize,
    caps: Caps,
    /// The bytes that copies of repeats added.
    repeated_bytes: usize,
    /// Set while a table is cut: no more cells are given, and the open
    /// rows and the table are closed with what they have.
    cutting: bool,
    repeat_logged: bool,
    /// The automatic style that is being read, when it is a table style.
    table_style: Option<String>,
    /// The table styles with `table:display="false"`.
    hidden_styles: HashSet<String>,
    /// The sheets of a spreadsheet so far, for the name of a sheet that
    /// has none.
    sheets: usize,
    /// A cap cut a table: this table and the later tables give no more
    /// cells.
    truncated: bool,
    hidden_sheets: usize,
    /// For each [`PicKind`]: the number skipped and the first.
    pic_skips: [(usize, Option<String>); 2],
    /// The last number of each (list style, level), for a list that
    /// continues the numbering.
    counters: HashMap<(String, usize), i64>,
    /// The text of an `office:binary-data`.
    binary: String,
    depth_logged: bool,
    cap_logged: bool,
    /// The spaces that `text:s` gave, for the cap `caps.spaces`.
    spaces: usize,
    spaces_logged: bool,
    /// The `office:annotation` and the `text:deletion` that were skipped.
    annotations: usize,
    deletions: usize,
    /// The last element started, for an error.
    element: String,
    /// The `draw:page` elements so far.
    pages: usize,
    /// The master page of the first `draw:page`.
    first_master: Option<String>,
    /// The `presentation:notes` with text that were skipped. LibreOffice
    /// writes notes for each page, most with no text: those skip nothing.
    speaker_notes: usize,
    /// The skipped `presentation:notes` has text.
    notes_text: bool,
    /// The header, footer and date declarations that were skipped: master
    /// pages are not read, so their text shows nowhere.
    declarations: usize,
    /// The elements skipped by [`MAX_CONTEXTS`].
    deep_contexts: usize,
    /// The `data:` URL of each picture read, by its part name, or why it
    /// cannot be shown.
    pictures: HashMap<String, Result<Rc<str>, String>>,
    /// The bytes of the `data:` URLs written, for the cap `caps.pictures`.
    picture_bytes: usize,
    /// The pass over the master pages of `styles.xml` is running.
    styles_pass: bool,
    /// The master page of the styles pass, when the document uses it: its
    /// index in `used_masters`.
    master: Option<usize>,
    /// The master pages that a text document uses, in the order of use,
    /// with the index of each by its name. A hostile file can use one
    /// master page for each paragraph, so a look-up must not scan.
    used_masters: Vec<String>,
    master_index: HashMap<String, usize>,
    /// A paragraph, heading or table of the body was started.
    first_block_seen: bool,
    /// The headers and footers of the used master pages, one list for each
    /// index of `used_masters`.
    regions: Vec<Vec<Region>>,
    /// Each region kept, by (master page, footer, HTML), to give the same
    /// one once.
    region_set: HashSet<(usize, bool, Rc<[u8]>)>,
    /// The number of `notes` when the region that is open started: an
    /// error drops the notes of that region.
    region_notes: usize,
    /// The sections with `text:display="none"` that were skipped.
    hidden_sections: usize,
    /// The sections with `text:display="condition"` that were given.
    condition_sections: usize,
    /// The headings that the outline style numbers, given with no number.
    outline_unnumbered: usize,
    /// The heading that is open is counted in `outline_unnumbered`; a
    /// `text:number` in it gives its number.
    outline_pending: bool,
}

impl<'p, 'a> Converter<'p, 'a> {
    fn new(
        pkg: &'p mut Package<'a>,
        format: Format,
        styles: Styles,
        caps: Caps,
    ) -> Converter<'p, 'a> {
        Converter {
            pkg,
            format,
            styles,
            ctx: vec![Ctx::default()],
            opens: Vec::new(),
            depth: 0,
            skip: None,
            in_body: false,
            list_style: None,
            notes: Vec::new(),
            open_notes: Vec::new(),
            frames: Vec::new(),
            tables: Vec::new(),
            rows: Vec::new(),
            cell_states: Vec::new(),
            cells: 0,
            caps,
            repeated_bytes: 0,
            cutting: false,
            repeat_logged: false,
            table_style: None,
            hidden_styles: HashSet::new(),
            sheets: 0,
            truncated: false,
            hidden_sheets: 0,
            pic_skips: [(0, None), (0, None)],
            counters: HashMap::new(),
            binary: String::new(),
            depth_logged: false,
            cap_logged: false,
            spaces: 0,
            spaces_logged: false,
            annotations: 0,
            deletions: 0,
            element: String::new(),
            pages: 0,
            first_master: None,
            speaker_notes: 0,
            notes_text: false,
            declarations: 0,
            deep_contexts: 0,
            pictures: HashMap::new(),
            picture_bytes: 0,
            styles_pass: false,
            master: None,
            used_masters: Vec::new(),
            master_index: HashMap::new(),
            first_block_seen: false,
            regions: Vec::new(),
            region_set: HashSet::new(),
            region_notes: 0,
            hidden_sections: 0,
            condition_sections: 0,
            outline_unnumbered: 0,
            outline_pending: false,
        }
    }

    /// The size in points of the page layout of the master page of the
    /// first `draw:page`; `None` when a link of that chain is missing or
    /// the size is not a length.
    fn page_size(&self) -> Option<(f64, f64)> {
        let layout = self.styles.masters.get(self.first_master.as_deref()?)?;
        self.styles.layouts.get(layout).copied()
    }

    fn run(&mut self, content: &[u8]) -> Result<(), OdfError> {
        let mut dec = NsDecoder::new(content);
        loop {
            let tok = dec.token().map_err(|source| OdfError::Xml {
                element: self.element.clone(),
                source,
            })?;
            match tok {
                None => return Ok(()),
                Some(NsToken::Start(el)) => {
                    self.depth += 1;
                    if let Some(skip) = &self.skip {
                        if skip.kind == SkipKind::TrackedChanges && is(&el.name, TEXT, "deletion") {
                            self.deletions += 1;
                        }
                        continue;
                    }
                    self.element = label(&el.name);
                    self.start(&el);
                }
                Some(NsToken::End(_)) => {
                    if self.skip.is_none() {
                        if let Some(open) = self.opens.pop() {
                            self.end(open);
                        }
                    }
                    self.depth = self.depth.saturating_sub(1);
                    if let Some(skip) = self.skip.take_if(|s| s.until == self.depth) {
                        if skip.kind == SkipKind::Notes && self.notes_text {
                            self.speaker_notes += 1;
                        }
                    }
                }
                Some(NsToken::Text(t)) => match &self.skip {
                    None if self.in_body => self.text(&t),
                    Some(s) if s.kind == SkipKind::Notes && !t.trim().is_empty() => {
                        self.notes_text = true;
                    }
                    _ => {}
                },
                Some(NsToken::Other) => {}
            }
        }
    }

    /// The current output context.
    fn cur(&mut self) -> &mut Ctx {
        if self.ctx.is_empty() {
            self.ctx.push(Ctx::default());
        }
        let last = self.ctx.len() - 1;
        &mut self.ctx[last]
    }

    fn write(&mut self, s: &str) {
        self.cur().out.extend_from_slice(s.as_bytes());
    }

    /// Skips the element that just started, and its content.
    fn skip_element(&mut self, kind: SkipKind) {
        self.skip = Some(Skip {
            until: self.depth - 1,
            kind,
        });
    }

    fn text(&mut self, t: &str) {
        if self.opens.last() == Some(&Open::BinaryData) {
            self.binary.push_str(t);
            return;
        }
        let ctx = self.cur();
        escape_into(&mut ctx.out, t.as_bytes());
        if let Some(raw) = &mut ctx.raw {
            raw.push_str(t);
        }
    }

    fn start(&mut self, el: &StartElement) {
        if !self.in_body {
            let open = if self.styles_pass {
                self.start_master(el)
            } else {
                self.start_prelude(el)
            };
            self.opens.push(open);
            return;
        }
        if self.depth > MAX_DEPTH {
            if !self.depth_logged {
                tracing::warn!(
                    "odf: skipping {} and the content nested deeper than {MAX_DEPTH} elements",
                    label(&el.name)
                );
                self.depth_logged = true;
            }
            self.skip_element(SkipKind::Silent);
            return;
        }
        if gives_nothing(&el.name) || (is(&el.name, TEXT, "number") && !self.cur().lists.is_empty())
        {
            self.skip_element(SkipKind::Silent);
            return;
        }
        let open = match (el.name.space.as_str(), el.name.local.as_str()) {
            (OFFICE, "text" | "spreadsheet" | "presentation" | "drawing" | "chart" | "image")
                if self.opens.last() == Some(&Open::Body) =>
            {
                let want = body_of(self.format);
                if el.name.local != want {
                    tracing::warn!(
                        "odf: the body is office:{}, not office:{want} of a {} file; it is read as it is",
                        el.name.local,
                        self.format
                    );
                }
                Open::Nothing
            }
            // One section for each page; each page after the first starts
            // a new page of the output.
            (DRAW, "page") => {
                if self.pages == 0 {
                    self.first_master = el.attr_in("master-page-name", &[DRAW]).map(str::to_string);
                    self.write("<section>\n");
                } else {
                    self.write("<section style=\"break-before: page\">\n");
                }
                self.pages += 1;
                Open::Close("</section>\n")
            }
            (PRESENTATION, "header-decl" | "footer-decl" | "date-time-decl") => {
                self.declarations += 1;
                self.skip_element(SkipKind::Silent);
                return;
            }
            (PRESENTATION, "notes") => {
                self.notes_text = false;
                self.skip_element(SkipKind::Notes);
                return;
            }
            (OFFICE, "annotation") => {
                self.annotations += 1;
                self.skip_element(SkipKind::Silent);
                return;
            }
            (OFFICE, "binary-data") if self.opens.last() == Some(&Open::Image) => Open::BinaryData,
            // Data that is not of a picture is not text.
            (OFFICE, "binary-data") => {
                self.skip_element(SkipKind::Silent);
                return;
            }
            (TEXT, "tracked-changes") => {
                self.skip_element(SkipKind::TrackedChanges);
                return;
            }
            (TEXT, "p") => {
                self.note_master(el, TEXT);
                self.outline_pending = false;
                self.para("<p>", "</p>")
            }
            (TEXT, "h") => {
                self.note_master(el, TEXT);
                let level = el
                    .attr_in("outline-level", &[TEXT])
                    .and_then(|l| l.trim().parse::<usize>().ok())
                    .unwrap_or(1);
                // A heading in a list has the number of the list; a list
                // header has no number.
                self.outline_pending = self.cur().lists.is_empty()
                    && el.attr_in("is-list-header", &[TEXT]) != Some("true")
                    && self.styles.outline_numbered.contains(&level);
                if self.outline_pending {
                    self.outline_unnumbered = self.outline_unnumbered.saturating_add(1);
                }
                let (start, end) = HEADINGS[level.clamp(1, 6) - 1];
                self.para(start, end)
            }
            // A stored number of a heading is its text: the heading is
            // numbered.
            (TEXT, "number") => {
                if self.outline_pending {
                    self.outline_unnumbered = self.outline_unnumbered.saturating_sub(1);
                    self.outline_pending = false;
                }
                Open::Nothing
            }
            (TEXT, "section") => match el.attr_in("display", &[TEXT]) {
                Some("none") => {
                    self.hidden_sections = self.hidden_sections.saturating_add(1);
                    self.skip_element(SkipKind::Silent);
                    return;
                }
                Some("condition") => {
                    self.condition_sections = self.condition_sections.saturating_add(1);
                    Open::Nothing
                }
                _ => Open::Nothing,
            },
            (TEXT, "s") => {
                let n = el
                    .attr_in("c", &[TEXT])
                    .and_then(|c| c.trim().parse::<usize>().ok())
                    .unwrap_or(1)
                    .clamp(1, MAX_SPACES);
                self.white_space(b' ', n);
                Open::Nothing
            }
            (TEXT, "tab") => {
                self.white_space(b'\t', 1);
                Open::Nothing
            }
            (TEXT, "line-break") => {
                self.write("<br>");
                Open::Nothing
            }
            (TEXT, "list") => self.list(el),
            (TEXT, "list-item") => self.list_item(el, false),
            (TEXT, "list-header") => self.list_item(el, true),
            (TEXT, "note") => {
                let id = self.notes.len() + self.open_notes.len() + 1;
                self.open_notes.push(Note {
                    id,
                    citation: String::new(),
                    body: Vec::new(),
                    marked: false,
                });
                Open::Note
            }
            (TEXT, "note-citation" | "note-body") if !self.context_fits() => return,
            (TEXT, "note-citation") => {
                self.ctx.push(Ctx {
                    raw: Some(String::new()),
                    ..Ctx::default()
                });
                Open::Citation
            }
            (TEXT, "note-body") => {
                self.ctx.push(Ctx::default());
                Open::NoteBody
            }
            (TEXT, "a") | (DRAW, "a") => {
                let href = el.attr_in("href", &[XLINK]).unwrap_or("");
                self.write(&format!("<a href=\"{}\">", escape::attr(href)));
                Open::Close("</a>")
            }
            (TEXT, "ruby") => {
                self.write("<ruby>");
                Open::Close("</ruby>")
            }
            (TEXT, "ruby-text") => {
                self.write("<rt>");
                Open::Close("</rt>")
            }
            (TABLE, "table") => {
                if self.cells_capped() {
                    self.skip_element(SkipKind::Silent);
                    return;
                }
                self.note_master(el, TABLE);
                self.table_start(el);
                Open::Table
            }
            (TABLE, "table-header-rows") => {
                // The empty rows before the group stay before it.
                if !self.flush_pending_rows() {
                    self.cut_table(true);
                    return;
                }
                if let Some(t) = self.tables.last_mut() {
                    t.header += 1;
                }
                self.write("<thead>");
                Open::HeaderRows
            }
            (TABLE, "table-row") => {
                // At the cap, the row is not opened: no empty row.
                if self.cells_capped() {
                    self.cut_table(true);
                    return;
                }
                if !self.context_fits() {
                    return;
                }
                self.rows.push(RowState {
                    repeat: repeat_of(el, "number-rows-repeated"),
                    cells_before: self.cells,
                    emitted: 0,
                    pending: Vec::new(),
                });
                self.ctx.push(Ctx::default());
                Open::Row
            }
            (TABLE, "table-cell") => match self.cell(el) {
                Some(open) => open,
                None => return,
            },
            (DRAW, "frame") => {
                self.frames.push(Frame {
                    width: el.attr_in("width", &[SVG]).and_then(length_px),
                    height: el.attr_in("height", &[SVG]).and_then(length_px),
                    done: false,
                    failure: None,
                });
                Open::Frame
            }
            (DRAW, "text-box") if !self.context_fits() => return,
            _ if is_shape(&el.name) && !self.context_fits() => return,
            (DRAW, "text-box") => {
                if self.opens.last() == Some(&Open::Frame) {
                    match self.frames.last_mut() {
                        Some(f) if f.done => {
                            self.skip_element(SkipKind::Silent);
                            return;
                        }
                        Some(f) => f.done = true,
                        None => {}
                    }
                }
                self.open_box()
            }
            (DRAW, "image") => match self.image(el) {
                Some(open) => open,
                None => return,
            },
            _ if is_shape(&el.name) => self.open_box(),
            _ if is_object(&el.name) => {
                self.frame_failure(PicKind::Object, label(&el.name));
                self.skip_element(SkipKind::Silent);
                return;
            }
            _ => Open::Nothing,
        };
        self.opens.push(open);
    }

    /// The elements before the body: the list styles of the automatic
    /// styles.
    fn start_prelude(&mut self, el: &StartElement) -> Open {
        if is(&el.name, OFFICE, "body") {
            self.in_body = true;
            return Open::Body;
        }
        if is(&el.name, TEXT, "list-style") {
            self.list_style = el.attr_in("name", &[STYLE]).map(str::to_string);
            // A list style of content.xml replaces one of styles.xml with
            // the same name as a whole: its levels are not mixed in.
            if let Some(name) = &self.list_style {
                self.styles.lists.remove(name);
            }
            return Open::ListStyle;
        }
        if is(&el.name, STYLE, "style") {
            self.styles.take_master(el);
            // A table style is not a text style: it gives no line.
            self.table_style = el
                .attr_in("name", &[STYLE])
                .filter(|_| el.attr_in("family", &[STYLE]) == Some("table"))
                .map(str::to_string);
            if self.table_style.is_none() {
                self.styles.take(el, None);
            }
            return Open::StyleDef;
        }
        if is(&el.name, STYLE, "table-properties")
            && el.attr_in("display", &[TABLE]) == Some("false")
        {
            if let Some(name) = self.table_style.clone() {
                self.hidden_styles.insert(name);
            }
        }
        self.styles.take(el, self.list_style.as_deref());
        Open::Nothing
    }

    /// Records the master page that a paragraph, heading or table of the
    /// body (not of a cell, box or note) starts. The first of them starts
    /// the first page: with no master page of its own, it uses the default
    /// one. `space` is the namespace of its `style-name`. A presentation
    /// has its master pages on its pages, not here.
    fn note_master(&mut self, el: &StartElement, space: &str) {
        if self.format == Format::Odp || self.styles_pass || self.ctx.len() != 1 {
            return;
        }
        let named = el
            .attr_in("style-name", &[space])
            .and_then(|s| self.styles.style_masters.get(s))
            .cloned();
        let master = match named {
            Some(m) => Some(m),
            None if !self.first_block_seen => self.styles.default_master(),
            None => None,
        };
        self.first_block_seen = true;
        if let Some(m) = master {
            self.use_master(m);
        }
    }

    /// Adds the master page `m` to the used ones, once.
    fn use_master(&mut self, m: String) {
        master_step();
        if !self.master_index.contains_key(&m) {
            self.master_index.insert(m.clone(), self.used_masters.len());
            self.used_masters.push(m);
            self.regions.push(Vec::new());
        }
    }

    /// Reads the headers and footers of the master pages that a text
    /// document or a spreadsheet uses, from `styles` (`styles.xml`), after
    /// the body. An error of the part was logged when its styles were
    /// read: the header or footer open at the error is dropped, the others
    /// are kept.
    fn run_masters(&mut self, styles: &[u8]) {
        if self.format == Format::Odp {
            return;
        }
        // A body with no paragraph still has a first page.
        if !self.first_block_seen {
            self.first_block_seen = true;
            if let Some(m) = self.styles.default_master() {
                self.use_master(m);
            }
        }
        if self.used_masters.is_empty() {
            return;
        }
        self.styles_pass = true;
        self.in_body = false;
        self.depth = 0;
        self.skip = None;
        self.opens.clear();
        let open_notes = self.open_notes.len();
        let frames = self.frames.len();
        let tables = self.tables.len();
        let rows = self.rows.len();
        let cell_states = self.cell_states.len();
        let cutting = self.cutting;
        if self.run(styles).is_err() {
            // The region open at the error is dropped, and with it each
            // note, table, row, cell and frame that it opened: the end of
            // the document must not give them.
            if self.opens.iter().any(|o| matches!(o, Open::Region { .. })) {
                self.notes.truncate(self.region_notes);
            }
            self.open_notes.truncate(open_notes);
            self.frames.truncate(frames);
            self.tables.truncate(tables);
            self.rows.truncate(rows);
            self.cell_states.truncate(cell_states);
            self.cutting = cutting;
            self.ctx.truncate(1);
            self.in_body = false;
            self.skip = None;
            self.opens.clear();
            self.master = None;
        }
        self.styles_pass = false;
    }

    /// The elements of `styles.xml` in the pass over the master pages: a
    /// header or a footer of a used master page opens a region, which is
    /// read as a body. One with `style:display="false"` is not shown.
    fn start_master(&mut self, el: &StartElement) -> Open {
        if is(&el.name, STYLE, "master-page") {
            master_step();
            self.master = el
                .attr_in("name", &[STYLE])
                .and_then(|n| self.master_index.get(n))
                .copied();
            return Open::Master;
        }
        let rank = match el.name.local.as_str() {
            "header-first" | "footer-first" => 0,
            "header" | "footer" => 1,
            "header-left" | "footer-left" => 2,
            _ => return Open::Nothing,
        };
        if el.name.space != STYLE
            || self.master.is_none()
            || self.opens.last() != Some(&Open::Master)
            || el.attr_in("display", &[STYLE]) == Some("false")
        {
            return Open::Nothing;
        }
        self.ctx.push(Ctx::default());
        self.in_body = true;
        self.region_notes = self.notes.len();
        Open::Region {
            footer: el.name.local.starts_with("footer"),
            rank,
        }
    }

    /// The end of a header or a footer: its HTML is kept, once.
    fn end_region(&mut self, footer: bool, rank: u8) {
        let ctx = self.pop_ctx();
        self.in_body = false;
        let Some(master) = self.master else {
            return;
        };
        if is_blank(&ctx.out) {
            return;
        }
        master_step();
        let html: Rc<[u8]> = ctx.out.into();
        if self.region_set.insert((master, footer, html.clone())) {
            if let Some(of) = self.regions.get_mut(master) {
                of.push(Region { footer, rank, html });
            }
        }
    }

    /// The headers and footers kept, of all the master pages.
    fn region_count(&self) -> usize {
        self.region_set.len()
    }

    /// The headers (or the footers) of the used master pages, in the order
    /// of use: for each, the first page, each page, then the left pages.
    fn regions_html(&self, footer: bool) -> Vec<u8> {
        let (open, close) = if footer {
            ("<footer>\n", "</footer>\n")
        } else {
            ("<header>\n", "</header>\n")
        };
        let mut b = Vec::new();
        if self.format != Format::Odt {
            return b;
        }
        for regions in &self.regions {
            let mut of: Vec<&Region> = regions
                .iter()
                .filter(|r| {
                    master_step();
                    r.footer == footer
                })
                .collect();
            of.sort_by_key(|r| r.rank);
            for r in of {
                b.extend_from_slice(open.as_bytes());
                b.extend_from_slice(&r.html);
                b.extend_from_slice(close.as_bytes());
            }
        }
        b
    }

    /// Writes `n` of the space or tab `c` in a span that keeps them; a span
    /// right after the last one continues it. Past the cap of the
    /// document, one plain `c` is written: a hostile file of `text:s` and
    /// `text:tab` would grow its HTML many times.
    fn white_space(&mut self, c: u8, n: usize) {
        if self.spaces_logged || self.spaces + n > self.caps.spaces {
            if !self.spaces_logged {
                tracing::warn!(
                    "odf: text:s and text:tab give one plain space or tab after {} spaces and tabs in the document",
                    self.caps.spaces
                );
                self.spaces_logged = true;
            }
            self.cur().out.push(c);
            return;
        }
        self.spaces += n;
        let ctx = self.cur();
        if ctx.ws_end == Some(ctx.out.len()) {
            ctx.out.truncate(ctx.out.len() - WS_CLOSE.len());
        } else {
            ctx.out.extend_from_slice(WS_OPEN.as_bytes());
        }
        ctx.out.resize(ctx.out.len() + n, c);
        ctx.out.extend_from_slice(WS_CLOSE.as_bytes());
        ctx.ws_end = Some(ctx.out.len());
    }

    fn para(&mut self, start: &str, end: &'static str) -> Open {
        self.write(start);
        self.cur().paras += 1;
        Open::Para(end)
    }

    fn list(&mut self, el: &StartElement) -> Open {
        let parent_style = self.cur().lists.last().and_then(|l| l.style.clone());
        let style = el
            .attr_in("style-name", &[TEXT])
            .map(str::to_string)
            .or(parent_style);
        let level = self.cur().lists.len() + 1;
        let lvl = style
            .as_ref()
            .and_then(|s| self.styles.lists.get(s))
            .and_then(|levels| levels.get(&level))
            .cloned()
            .unwrap_or_default();
        let ordered = lvl.number;
        let mut next = if ordered { lvl.start } else { 1 };
        let continues = el.attr_in("continue-numbering", &[TEXT]) == Some("true")
            || el.attr_in("continue-list", &[TEXT]).is_some();
        if ordered && continues {
            let key = (style.clone().unwrap_or_default(), level);
            if let Some(n) = self.counters.get(&key) {
                next = n.saturating_add(1);
            }
        }
        let tag = if ordered {
            let mut tag = String::from("<ol");
            if next != 1 {
                tag.push_str(&format!(" start=\"{next}\""));
            }
            match lvl.num_format.as_str() {
                f @ ("a" | "A" | "i" | "I") => tag.push_str(&format!(" type=\"{f}\"")),
                "" => tag.push_str(" style=\"list-style-type:none\""),
                _ => {}
            }
            tag.push_str(">\n");
            tag
        } else {
            "<ul>\n".to_string()
        };
        self.write(&tag);
        self.cur().lists.push(List {
            style,
            level,
            ordered,
            next,
            write_value: false,
        });
        Open::List
    }

    fn list_item(&mut self, el: &StartElement, header: bool) -> Open {
        let start = el
            .attr_in("start-value", &[TEXT])
            .and_then(|v| v.trim().parse::<i64>().ok());
        let tag = match self.cur().lists.last_mut() {
            Some(list) if header => {
                list.write_value = list.ordered;
                "<li style=\"list-style-type:none\">".to_string()
            }
            Some(list) => {
                let value = start.unwrap_or(list.next);
                let write = list.ordered && (start.is_some() || list.write_value);
                list.next = value.saturating_add(1);
                list.write_value = false;
                if write {
                    format!("<li value=\"{value}\">")
                } else {
                    "<li>".to_string()
                }
            }
            None => "<li>".to_string(),
        };
        self.write(&tag);
        Open::Close("</li>\n")
    }

    /// Writes the start of a table: for a sheet, its name first.
    fn table_start(&mut self, el: &StartElement) {
        let hidden = el
            .attr_in("style-name", &[TABLE])
            .is_some_and(|n| self.hidden_styles.contains(n));
        if hidden {
            self.hidden_sheets += 1;
        }
        if self.format == Format::Ods && self.tables.is_empty() {
            self.sheets += 1;
            let name = match el
                .attr_in("name", &[TABLE])
                .filter(|n| !n.trim().is_empty())
            {
                Some(name) => name.to_string(),
                None => format!("Sheet {}", self.sheets),
            };
            let mut b = b"<h2>".to_vec();
            escape_into(&mut b, name.as_bytes());
            b.extend_from_slice(b"</h2>\n");
            self.cur().out.extend_from_slice(&b);
        }
        self.write("<table>\n");
        self.tables.push(TableState {
            header: 0,
            pending_rows: 0,
        });
    }

    /// How many of `copies` copies of `cells_each` cells and `bytes_each`
    /// bytes the caps allow, decided before any is written. The first time
    /// that a cap cuts, its line is written. `bytes_each` is 0 for content
    /// that is not a copy: only copies count against the byte cap.
    fn afford(&mut self, copies: u64, cells_each: usize, bytes_each: usize) -> u64 {
        if self.cutting {
            return 0;
        }
        let cells_each = cells_each.max(1) as u64;
        let by_cells = (self.caps.cells.saturating_sub(self.cells) as u64) / cells_each;
        let by_bytes = match bytes_each as u64 {
            0 => u64::MAX,
            each => (self.caps.repeated_bytes.saturating_sub(self.repeated_bytes) as u64) / each,
        };
        let bytes_each = bytes_each as u64;
        let n = copies.min(by_cells).min(by_bytes);
        if n < copies {
            self.truncated = true;
            if by_cells <= by_bytes {
                self.cells_capped_line();
            } else if !self.repeat_logged {
                tracing::warn!(
                    "odf: skipping the rest of table:table and the later tables: repeated cells and rows add more than {} bytes",
                    self.caps.repeated_bytes
                );
                self.repeat_logged = true;
            }
        }
        self.cells += (n * cells_each) as usize;
        self.repeated_bytes += (n * bytes_each) as usize;
        n
    }

    /// Whether the cap on cells is reached; the first time, the line for
    /// the document is written.
    fn cells_capped(&mut self) -> bool {
        // A cut by a repeat leaves room in the count, but the line says
        // that the later tables are skipped.
        if self.truncated {
            return true;
        }
        if self.cells < self.caps.cells {
            return false;
        }
        self.cells_capped_line();
        true
    }

    fn cells_capped_line(&mut self) {
        if !self.cap_logged {
            tracing::warn!(
                "odf: skipping the rest of table:table and the later tables: more than {} cells in the document",
                self.caps.cells
            );
            self.cap_logged = true;
        }
    }

    /// Closes the innermost open table with what it has, and skips the
    /// rest of it. `at_start`: the element that just started (a row or a
    /// cell) is skipped too; else an end tag is being read.
    fn cut_table(&mut self, at_start: bool) {
        let Some(table) = self.opens.iter().rposition(|o| *o == Open::Table) else {
            if at_start {
                self.skip_element(SkipKind::Silent);
            }
            return;
        };
        self.cutting = true;
        while self.opens.len() > table {
            if let Some(open) = self.opens.pop() {
                self.end(open);
            }
        }
        self.cutting = false;
        // The table is at depth `table + 1`: its end tag ends the skip.
        self.skip = Some(Skip {
            until: table,
            kind: SkipKind::Silent,
        });
    }

    /// A table cell, or `None` when the cap on cells is reached: then the
    /// rest of the table is skipped.
    fn cell(&mut self, el: &StartElement) -> Option<Open> {
        if self.cells_capped() {
            self.cut_table(true);
            return None;
        }
        if !self.context_fits() {
            return None;
        }
        let header = self.tables.last().is_some_and(|t| t.header > 0);
        let (start, end) = if header {
            ("<th", "</th>")
        } else {
            ("<td", "</td>")
        };
        let mut tag = String::from(start);
        let span = |key| {
            el.attr_in(key, &[TABLE])
                .and_then(|v| v.trim().parse::<u32>().ok())
                .filter(|n| *n > 1)
        };
        if let Some(n) = span("number-columns-spanned") {
            tag.push_str(&format!(" colspan=\"{n}\""));
        }
        if let Some(n) = span("number-rows-spanned") {
            tag.push_str(&format!(" rowspan=\"{n}\""));
        }
        let value = [
            "value",
            "date-value",
            "time-value",
            "boolean-value",
            "string-value",
        ]
        .iter()
        .find_map(|k| el.attr_in(k, &[OFFICE]))
        .map(str::to_string);
        self.cell_states.push(CellState {
            cells_before: self.cells,
            tag,
            end,
            repeat: repeat_of(el, "number-columns-repeated"),
            value,
        });
        self.ctx.push(Ctx::default());
        Some(Open::Cell)
    }

    /// The end of a cell: an empty cell waits in its row, because the
    /// empty cells at the end of a row are dropped; a cell with content
    /// gives the empty cells before it, then its copies.
    fn end_cell(&mut self) {
        let ctx = self.pop_ctx();
        let Some(cell) = self.cell_states.pop() else {
            return;
        };
        let mut inner = ctx.out;
        if is_blank(&inner) {
            inner = match &cell.value {
                Some(v) => {
                    let mut b = b"<p>".to_vec();
                    escape_into(&mut b, v.as_bytes());
                    b.extend_from_slice(b"</p>\n");
                    b
                }
                None => Vec::new(),
            };
        }
        if self.cutting {
            return;
        }
        let nested = self.cells.saturating_sub(cell.cells_before);
        let html = cell_html(&cell.tag, &inner, cell.end);
        let Some(row) = self.rows.last_mut() else {
            // A cell outside a row is written as it is.
            self.cur().out.extend_from_slice(&html);
            return;
        };
        if inner.is_empty() {
            push_empty(&mut row.pending, cell.tag, cell.end, cell.repeat);
            return;
        }
        for run in std::mem::take(&mut row.pending) {
            let empty = cell_html(&run.tag, &[], run.end);
            let n = self.afford(run.count, 1, empty.len());
            self.give(&empty, n);
            if n < run.count {
                self.cut_table(false);
                return;
            }
        }
        // The first copy counts only itself as one cell: its nested cells
        // are counted, and it is not a copy, so its bytes do not count.
        // Each other copy has them again.
        let n = self.afford(1, 1, 0);
        self.give(&html, n);
        if n == 0 {
            self.cut_table(false);
            return;
        }
        let copies = cell.repeat - 1;
        if copies > 0 {
            let n = self.afford(copies, 1 + nested, html.len());
            self.give(&html, n);
            if n < copies {
                self.cut_table(false);
            }
        }
    }

    /// Writes `html` `n` times into the current context, and counts the
    /// cells of the open row.
    fn give(&mut self, html: &[u8], n: u64) {
        for _ in 0..n {
            self.cur().out.extend_from_slice(html);
        }
        if let Some(row) = self.rows.last_mut() {
            row.emitted += n as usize;
        }
    }

    /// The end of a row. A row with no cells waits in its table, because
    /// the empty rows at the end of a table are dropped; a row with cells
    /// gives the empty rows before it, then its copies.
    fn end_row(&mut self) {
        let ctx = self.pop_ctx();
        let Some(row) = self.rows.pop() else {
            return;
        };
        if row.emitted == 0 {
            if !self.cutting {
                if let Some(t) = self.tables.last_mut() {
                    t.pending_rows = t.pending_rows.saturating_add(row.repeat);
                }
            }
            return;
        }
        let row_cells = self.cells.saturating_sub(row.cells_before);
        if !self.cutting && !self.flush_pending_rows() {
            self.cut_table(false);
            return;
        }
        let mut html = b"<tr>".to_vec();
        html.extend_from_slice(&ctx.out);
        html.extend_from_slice(b"</tr>\n");
        self.cur().out.extend_from_slice(&html);
        if row.repeat > 1 && !self.cutting {
            let copies = row.repeat - 1;
            let n = self.afford(copies, row_cells, html.len());
            for _ in 0..n {
                self.cur().out.extend_from_slice(&html);
            }
            if n < copies {
                self.cut_table(false);
            }
        }
    }

    /// Gives the empty rows that wait in the table. An empty row has no
    /// cell, so that a row under a `rowspan` gets no stray cell; it counts
    /// as one cell in the cap. False when a cap cut them.
    fn flush_pending_rows(&mut self) -> bool {
        let pending = self
            .tables
            .last_mut()
            .map_or(0, |t| std::mem::take(&mut t.pending_rows));
        if pending == 0 {
            return true;
        }
        let blank = b"<tr></tr>\n";
        let n = self.afford(pending, 1, blank.len());
        for _ in 0..n {
            self.cur().out.extend_from_slice(blank);
        }
        n == pending
    }

    /// Whether a new context fits under [`MAX_CONTEXTS`]. When not, the
    /// element that just started is skipped with its content, and counted.
    fn context_fits(&mut self) -> bool {
        if self.ctx.len() < MAX_CONTEXTS {
            return true;
        }
        self.deep_contexts = self.deep_contexts.saturating_add(1);
        self.skip_element(SkipKind::Silent);
        false
    }

    /// A text box or a shape: a new context, given in place or after the
    /// open paragraph.
    fn open_box(&mut self) -> Open {
        let deferred = self.cur().paras > 0;
        self.ctx.push(Ctx::default());
        Open::Box { deferred }
    }

    /// Records the first content of the frame that could not be shown; the
    /// line is written at the end of the frame when no content was given.
    /// Outside a frame, the line is written now.
    fn frame_failure(&mut self, kind: PicKind, detail: String) {
        let in_frame = self.opens.last() == Some(&Open::Frame);
        match self.frames.last_mut() {
            Some(f) if in_frame => {
                if f.failure.is_none() {
                    f.failure = Some((kind, detail));
                }
            }
            _ => self.count_pic_skip(kind, detail),
        }
    }

    /// Counts a picture that was skipped; the line is written at the end
    /// of the document, with the first detail.
    fn count_pic_skip(&mut self, kind: PicKind, detail: String) {
        let slot = &mut self.pic_skips[kind as usize];
        slot.0 += 1;
        slot.1.get_or_insert(detail);
    }

    /// A `draw:image`: the picture of the package that it names, or its
    /// `office:binary-data`.
    fn image(&mut self, el: &StartElement) -> Option<Open> {
        let in_frame = self.opens.last() == Some(&Open::Frame);
        if in_frame && self.frames.last().is_some_and(|f| f.done) {
            self.skip_element(SkipKind::Silent);
            return None;
        }
        let href = el
            .attr_in("href", &[XLINK])
            .unwrap_or("")
            .trim()
            .to_string();
        if href.is_empty() {
            self.binary.clear();
            return Some(Open::Image);
        }
        // The name is quoted and escaped: a new line in it cannot start a
        // false log line.
        let quoted = format!("{href:?}");
        match self.picture(&href) {
            Ok(url) => self.give_image(&url, &quoted),
            Err(reason) => self.frame_failure(PicKind::Image, format!("{quoted}: {reason}")),
        }
        self.skip_element(SkipKind::Silent);
        None
    }

    /// The `data:` URL of the picture `href`, or why not. Each part is
    /// read once: a picture that many frames name is decompressed once
    /// and counts once against the budget of the package.
    fn picture(&mut self, href: &str) -> Result<Rc<str>, String> {
        let external = href.contains(':') || href.starts_with('/');
        let name = path::clean(href);
        if external || name == ".." || name.starts_with("../") {
            return Err("not in the package".into());
        }
        if let Some(known) = self.pictures.get(&name) {
            return known.clone();
        }
        let url = self.read_picture(&name);
        self.pictures.insert(name, url.clone());
        url
    }

    fn read_picture(&mut self, name: &str) -> Result<Rc<str>, String> {
        let mut data = self.pkg.read(name.as_bytes());
        if matches!(data, Err(PartError::Missing)) {
            if let Some(decoded) = percent_decode(name).filter(|d| d != name) {
                data = self.pkg.read(path::clean(&decoded).as_bytes());
            }
        }
        let data = data.map_err(|e| e.reason())?;
        let mime = picture_mime(&data).ok_or("not a PNG, JPEG, GIF or SVG picture")?;
        Ok(format!("data:{mime};base64,{}", to_base64(&data)).into())
    }

    /// Writes an `img` of the `data:` URL `url`, at the size of its frame.
    /// A picture past the cap of the document is not written: `name` is
    /// for its line.
    fn give_image(&mut self, url: &str, name: &str) {
        if self.picture_bytes.saturating_add(url.len()) > self.caps.pictures {
            self.frame_failure(
                PicKind::Image,
                format!(
                    "{name}: the pictures of the document are larger than {} bytes in all",
                    self.caps.pictures
                ),
            );
            return;
        }
        self.picture_bytes += url.len();
        let mut style = String::new();
        let in_frame = self.opens.last() == Some(&Open::Frame);
        if let Some(f) = self.frames.last_mut().filter(|_| in_frame) {
            f.done = true;
            if let Some(w) = f.width {
                style.push_str(&format!("width:{w:.2}px;"));
            }
            if let Some(h) = f.height {
                style.push_str(&format!("height:{h:.2}px;"));
            }
        }
        let style = if style.is_empty() {
            String::new()
        } else {
            format!(" style=\"{style}\"")
        };
        self.write(&format!("<img src=\"{url}\" alt=\"\"{style}>"));
    }

    fn end(&mut self, open: Open) {
        match open {
            Open::Nothing => {}
            Open::Body => self.in_body = false,
            Open::ListStyle => self.list_style = None,
            Open::Close(tag) => self.write(tag),
            Open::Para(tag) => {
                self.write(tag);
                self.write("\n");
                let ctx = self.cur();
                ctx.paras = ctx.paras.saturating_sub(1);
                if ctx.paras == 0 && !ctx.pending.is_empty() {
                    let pending = std::mem::take(&mut ctx.pending);
                    ctx.out.extend_from_slice(&pending);
                }
            }
            Open::List => {
                let list = self.cur().lists.pop();
                match list {
                    Some(l) if l.ordered => {
                        let key = (l.style.unwrap_or_default(), l.level);
                        self.counters.insert(key, l.next.saturating_sub(1));
                        self.write("</ol>\n");
                    }
                    _ => self.write("</ul>\n"),
                }
            }
            Open::Note => {
                if let Some(note) = self.open_notes.pop() {
                    if !note.marked {
                        self.write_note_marker(note.id, &note.id.to_string());
                    }
                    self.notes.push(note);
                }
            }
            Open::Citation => {
                let ctx = self.pop_ctx();
                let citation = ctx.raw.unwrap_or_default().trim().to_string();
                if let Some(note) = self.open_notes.last_mut() {
                    let id = note.id;
                    note.citation = citation.clone();
                    note.marked = true;
                    self.write_note_marker(id, &citation);
                }
            }
            Open::NoteBody => {
                let ctx = self.pop_ctx();
                if let Some(note) = self.open_notes.last_mut() {
                    note.body.extend_from_slice(&ctx.out);
                }
            }
            Open::Box { deferred } => {
                let ctx = self.pop_ctx();
                let mut html = b"<div>\n".to_vec();
                html.extend_from_slice(&ctx.out);
                html.extend_from_slice(b"</div>\n");
                let parent = self.cur();
                if deferred {
                    parent.pending.extend_from_slice(&html);
                } else {
                    parent.out.extend_from_slice(&html);
                }
            }
            Open::Frame => {
                if let Some(f) = self.frames.pop() {
                    if let (false, Some((kind, detail))) = (f.done, f.failure) {
                        self.count_pic_skip(kind, detail);
                    }
                }
            }
            Open::Image => {
                let text: String = self
                    .binary
                    .chars()
                    .filter(|c| !c.is_ascii_whitespace())
                    .collect();
                self.binary.clear();
                let data = base64::engine::general_purpose::STANDARD.decode(text.as_bytes());
                let mime = data.as_deref().ok().and_then(picture_mime);
                match (data, mime) {
                    (Ok(d), Some(mime)) => {
                        let url = format!("data:{mime};base64,{}", to_base64(&d));
                        self.give_image(&url, "(embedded data)");
                    }
                    (Err(_), _) => {
                        self.frame_failure(PicKind::Image, "(embedded data): not base64".into())
                    }
                    (Ok(_), None) => self.frame_failure(
                        PicKind::Image,
                        "(embedded data): not a PNG, JPEG, GIF or SVG picture".into(),
                    ),
                }
            }
            Open::BinaryData => {}
            Open::Table => {
                self.tables.pop();
                self.write("</table>\n");
            }
            Open::HeaderRows => {
                if let Some(t) = self.tables.last_mut() {
                    t.header = t.header.saturating_sub(1);
                    // The empty rows of a header do not move into the body.
                    t.pending_rows = 0;
                }
                self.write("</thead>\n");
            }
            Open::Row => self.end_row(),
            Open::Cell => self.end_cell(),
            Open::StyleDef => self.table_style = None,
            Open::Master => self.master = None,
            Open::Region { footer, rank } => self.end_region(footer, rank),
        }
    }

    /// Pops a context; the body is never popped.
    fn pop_ctx(&mut self) -> Ctx {
        if self.ctx.len() > 1 {
            let mut ctx = self.ctx.pop().unwrap_or_default();
            let pending = std::mem::take(&mut ctx.pending);
            ctx.out.extend_from_slice(&pending);
            ctx
        } else {
            Ctx::default()
        }
    }

    fn write_note_marker(&mut self, id: usize, citation: &str) {
        let mut b = format!("<sup><a href=\"#odf-note-{id}\">").into_bytes();
        escape_into(&mut b, citation.as_bytes());
        b.extend_from_slice(b"</a></sup>");
        self.cur().out.extend_from_slice(&b);
    }

    /// The HTML document: the body, then the notes.
    fn finish(mut self) -> Vec<u8> {
        // One line for each kind, with the count: a hostile file of many
        // comments does not flood the log.
        if self.deletions > 0 {
            tracing::warn!(
                "odf: skipping {} text:deletion (tracked deletions)",
                self.deletions
            );
        }
        if self.annotations > 0 {
            tracing::warn!(
                "odf: skipping {} office:annotation (comments)",
                self.annotations
            );
        }
        let [(images, first_image), (objects, first_object)] = &self.pic_skips;
        if let Some(first) = first_image {
            tracing::warn!(
                "odf: skipping {images} draw:image (pictures that cannot be shown), the first: {first}"
            );
        }
        if let Some(first) = first_object {
            tracing::warn!(
                "odf: skipping {objects} embedded object(s) with no picture, the first: {first}"
            );
        }
        if self.hidden_sections > 0 {
            tracing::warn!(
                "odf: skipping {} text:section with text:display=\"none\" (hidden sections)",
                self.hidden_sections
            );
        }
        if self.condition_sections > 0 {
            tracing::warn!(
                "odf: giving {} text:section with text:display=\"condition\"; the condition is not evaluated",
                self.condition_sections
            );
        }
        if self.outline_unnumbered > 0 {
            tracing::warn!(
                "odf: skipping the outline numbering of {} text:h (the headings are given with no number)",
                self.outline_unnumbered
            );
        }
        if self.deep_contexts > 0 {
            tracing::warn!(
                "odf: skipping {} table rows, cells, text boxes, shapes and notes nested more than {MAX_CONTEXTS} deep, with their content",
                self.deep_contexts
            );
        }
        if self.declarations > 0 {
            tracing::warn!(
                "odf: skipping {} presentation header, footer and date declarations",
                self.declarations
            );
        }
        if self.speaker_notes > 0 {
            tracing::warn!(
                "odf: skipping {} presentation:notes (speaker notes)",
                self.speaker_notes
            );
        }
        if self.hidden_sheets > 0 {
            tracing::warn!(
                "odf: giving {} table:table with table:display=\"false\" (hidden); its text is in the output",
                self.hidden_sheets
            );
        }
        // The headers and footers of a sheet hold the sheet name and the
        // page number of a print, not text of the sheet.
        if self.format == Format::Ods && self.region_count() > 0 {
            tracing::warn!(
                "odf: skipping {} headers and footers of the master pages of a spreadsheet (print headers)",
                self.region_count()
            );
        }
        if self.styles.has_styles {
            tracing::warn!(
                "odf: the styles of text and paragraphs (fonts, colours, sizes) are not read"
            );
        }
        // The part is well-formed, so each context but the body is closed.
        let mut root = if self.ctx.is_empty() {
            Ctx::default()
        } else {
            self.ctx.swap_remove(0)
        };
        let pending = std::mem::take(&mut root.pending);
        root.out.extend_from_slice(&pending);

        let mut b = Vec::with_capacity(root.out.len() + 512);
        b.extend_from_slice(
            b"<!DOCTYPE html>\n<html>\n<head>\n<meta charset=\"utf-8\">\n<style>\n",
        );
        b.extend_from_slice(b"body { margin: 32px; }\n");
        b.extend_from_slice(b"table { border-collapse: collapse; }\n");
        b.extend_from_slice(
            b"th, td { border: 1px solid #d0d7de; padding: 4px 8px; vertical-align: top; }\n",
        );
        b.extend_from_slice(b"</style>\n</head>\n<body>\n");
        // A header or footer is given once for the document, not on each
        // page: the HTML has no running content of ODF.
        b.extend_from_slice(&self.regions_html(false));
        b.extend_from_slice(&root.out);
        self.notes.append(&mut self.open_notes);
        if !self.notes.is_empty() {
            self.notes.sort_by_key(|n| n.id);
            b.extend_from_slice(b"<section class=\"notes\">\n<ol>\n");
            for n in &self.notes {
                let numeric = !n.citation.is_empty()
                    && n.citation.bytes().all(|c| c.is_ascii_digit())
                    && n.citation.parse::<u32>().is_ok();
                if numeric {
                    b.extend_from_slice(
                        format!("<li id=\"odf-note-{}\" value=\"{}\">", n.id, n.citation)
                            .as_bytes(),
                    );
                } else {
                    b.extend_from_slice(
                        format!(
                            "<li id=\"odf-note-{}\" style=\"list-style-type:none\"><sup>",
                            n.id
                        )
                        .as_bytes(),
                    );
                    escape_into(&mut b, n.citation.as_bytes());
                    b.extend_from_slice(b"</sup> ");
                }
                b.extend_from_slice(&n.body);
                b.extend_from_slice(b"</li>\n");
            }
            b.extend_from_slice(b"</ol>\n</section>\n");
        }
        b.extend_from_slice(&self.regions_html(true));
        b.extend_from_slice(b"</body>\n</html>\n");
        b
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use omnidoc_zip::{dos_time, Writer};

    const NS: &str = concat!(
        r#"xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" "#,
        r#"xmlns:style="urn:oasis:names:tc:opendocument:xmlns:style:1.0" "#,
        r#"xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0" "#,
        r#"xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0" "#,
        r#"xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" "#,
        r#"xmlns:xlink="http://www.w3.org/1999/xlink" "#,
        r#"xmlns:svg="urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0""#,
    );

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";

    fn package(parts: &[(&str, &[u8])]) -> Vec<u8> {
        let (t, d) = dos_time(2026, 12, 18, 0, 0, 0);
        let mut w = Writer::new();
        w.add_stored(
            b"mimetype",
            b"application/vnd.oasis.opendocument.text",
            t,
            d,
        )
        .unwrap();
        for (name, data) in parts {
            w.add_deflated(name.as_bytes(), data, t, d).unwrap();
        }
        w.finish().unwrap()
    }

    fn content(styles: &str, body: &str) -> String {
        format!(
            r#"<office:document-content {NS}><office:automatic-styles>{styles}</office:automatic-styles><office:body><office:text>{body}</office:text></office:body></office:document-content>"#
        )
    }

    /// The `<body>` of the HTML of a package with `content.xml` and
    /// `parts`, and the log lines.
    fn convert(
        format: Format,
        content: &str,
        parts: &[(&str, &[u8])],
        cap: usize,
    ) -> (String, Vec<String>) {
        let caps = Caps {
            cells: cap,
            ..Caps::default()
        };
        convert_caps(format, content, parts, caps)
    }

    /// `convert` with the caps `caps`.
    fn convert_caps(
        format: Format,
        content: &str,
        parts: &[(&str, &[u8])],
        caps: Caps,
    ) -> (String, Vec<String>) {
        let mut all = vec![("content.xml", content.as_bytes())];
        all.extend_from_slice(parts);
        let data = package(&all);
        omnidoc_testlog::messages(|| {
            let mut pkg = Package::open(&data).unwrap();
            let odf = convert_package(&mut pkg, format, caps).unwrap();
            let html = String::from_utf8(odf.html).unwrap();
            let start = html.find("<body>\n").unwrap() + 7;
            let end = html.find("</body>").unwrap();
            html[start..end].to_string()
        })
    }

    fn body(styles: &str, body: &str) -> (String, Vec<String>) {
        convert(Format::Odt, &content(styles, body), &[], MAX_EXPANDED_CELLS)
    }

    #[test]
    fn headings_spaces_tabs_and_breaks() {
        let (html, log) = body(
            "",
            concat!(
                r#"<text:h text:outline-level="1">Report</text:h>"#,
                r#"<text:h text:outline-level="3">Part <text:span>one</text:span></text:h>"#,
                r#"<text:h text:outline-level="9">Deep</text:h><text:h>None</text:h>"#,
                r#"<text:p>Alpha<text:s text:c="3"/>beta<text:tab/>gamma<text:line-break/>"#,
                r#"delta<text:s/><text:s text:c="5000"/>&amp;<text:soft-page-break/><text:bookmark text:name="b"/></text:p>"#,
            ),
        );
        let spaces = " ".repeat(MAX_SPACES);
        assert_eq!(
            html,
            format!(
                concat!(
                    "<h1>Report</h1>\n<h3>Part one</h3>\n<h6>Deep</h6>\n<h1>None</h1>\n",
                    "<p>Alpha<span style=\"white-space:pre-wrap\">   </span>beta",
                    "<span style=\"white-space:pre-wrap\">\t</span>gamma<br>delta",
                    "<span style=\"white-space:pre-wrap\"> {}</span>&amp;</p>\n",
                ),
                spaces
            )
        );
        assert_eq!(log, Vec::<String>::new());
    }

    #[test]
    fn list_kinds_starts_and_headers() {
        let styles_xml = format!(
            r#"<office:document-styles {NS}><office:styles><text:list-style style:name="S"><text:list-level-style-number text:level="1" style:num-format="a" text:start-value="3"/></text:list-style></office:styles></office:document-styles>"#
        );
        let auto = concat!(
            r#"<text:list-style style:name="N"><text:list-level-style-number text:level="1" style:num-format="1"/></text:list-style>"#,
            r#"<text:list-style style:name="E"><text:list-level-style-number text:level="1" style:num-format=""/></text:list-style>"#,
        );
        let body = concat!(
            r#"<text:list text:style-name="S"><text:list-item><text:p>c</text:p></text:list-item></text:list>"#,
            r#"<text:list text:style-name="N"><text:list-header><text:p>Head</text:p></text:list-header>"#,
            r#"<text:list-item><text:p>one</text:p></text:list-item>"#,
            r#"<text:list-item text:start-value="7"><text:number>7.</text:number><text:p>seven</text:p></text:list-item></text:list>"#,
            r#"<text:p>Between</text:p>"#,
            r#"<text:list text:style-name="N" text:continue-numbering="true"><text:list-item><text:p>eight</text:p></text:list-item></text:list>"#,
            r#"<text:list text:style-name="E"><text:list-item><text:p>none</text:p></text:list-item></text:list>"#,
            r#"<text:list text:style-name="Unknown"><text:list-item><text:p>bullet</text:p></text:list-item></text:list>"#,
        );
        let (html, log) = convert(
            Format::Odt,
            &content(auto, body),
            &[("styles.xml", styles_xml.as_bytes())],
            MAX_EXPANDED_CELLS,
        );
        assert_eq!(
            html,
            concat!(
                "<ol start=\"3\" type=\"a\">\n<li><p>c</p>\n</li>\n</ol>\n",
                "<ol>\n<li style=\"list-style-type:none\"><p>Head</p>\n</li>\n",
                "<li value=\"1\"><p>one</p>\n</li>\n",
                "<li value=\"7\"><p>seven</p>\n</li>\n</ol>\n",
                "<p>Between</p>\n",
                "<ol start=\"8\">\n<li><p>eight</p>\n</li>\n</ol>\n",
                "<ol style=\"list-style-type:none\">\n<li><p>none</p>\n</li>\n</ol>\n",
                "<ul>\n<li><p>bullet</p>\n</li>\n</ul>\n",
            )
        );
        assert_eq!(log, Vec::<String>::new());
    }

    #[test]
    fn tables_spans_and_header_rows() {
        let (html, _) = body(
            "",
            concat!(
                r#"<table:table table:name="T"><table:table-column table:number-columns-repeated="2"/>"#,
                r#"<table:table-header-rows><table:table-row><table:table-cell><text:p>H</text:p></table:table-cell></table:table-row></table:table-header-rows>"#,
                r#"<table:table-row><table:table-cell table:number-columns-spanned="2" table:number-rows-spanned="3"><text:p>A</text:p></table:table-cell>"#,
                r#"<table:covered-table-cell><text:p>hidden</text:p></table:covered-table-cell></table:table-row>"#,
                r#"</table:table>"#,
            ),
        );
        assert_eq!(
            html,
            concat!(
                "<table>\n<thead><tr><th><p>H</p>\n</th></tr>\n</thead>\n",
                "<tr><td colspan=\"2\" rowspan=\"3\"><p>A</p>\n</td></tr>\n</table>\n",
            )
        );
    }

    #[test]
    fn pictures_become_data_urls() {
        let body = concat!(
            r#"<text:p><draw:frame svg:width="2.54cm" svg:height="72pt"><draw:image xlink:href="Pictures/a%20b.png"/></draw:frame></text:p>"#,
            // The first alternative is missing; the second is given, with
            // no line.
            r#"<text:p><draw:frame><draw:image xlink:href="./Pictures/none.svg"/><draw:image xlink:href="Pictures/a b.png"/><draw:image xlink:href="Pictures/third.png"/></draw:frame></text:p>"#,
            r#"<text:p><draw:frame><draw:image><office:binary-data>iVBORw0K
            GgoAAAANSUhEUg==</office:binary-data></draw:image></draw:frame></text:p>"#,
        );
        let (html, log) = convert(
            Format::Odt,
            &content("", body),
            &[("Pictures/a b.png", PNG)],
            MAX_EXPANDED_CELLS,
        );
        let url = format!("data:image/png;base64,{}", to_base64(PNG));
        assert_eq!(
            html,
            format!(
                concat!(
                    "<p><img src=\"{url}\" alt=\"\" style=\"width:96.00px;height:96.00px;\"></p>\n",
                    "<p><img src=\"{url}\" alt=\"\"></p>\n",
                    "<p><img src=\"{url}\" alt=\"\"></p>\n",
                ),
                url = url
            )
        );
        assert_eq!(log, Vec::<String>::new());
    }

    #[test]
    fn pictures_that_cannot_be_shown_have_lines() {
        let body = concat!(
            r#"<text:p><draw:frame><draw:image xlink:href="Pictures/a.bmp"/></draw:frame></text:p>"#,
            r#"<text:p><draw:frame><draw:image xlink:href="https://example.org/a.png"/></draw:frame></text:p>"#,
            r#"<text:p><draw:frame><draw:image xlink:href="../outside.png"/></draw:frame></text:p>"#,
            // A new line in the name cannot start a false log line.
            r#"<text:p><draw:frame><draw:image xlink:href="a&#10;odf: forged"/></draw:frame></text:p>"#,
            r#"<text:p><draw:frame><draw:object xlink:href="./Object 1"/></draw:frame></text:p>"#,
            r#"<text:p><draw:frame><draw:image><office:binary-data>@@</office:binary-data></draw:image></draw:frame></text:p>"#,
            r#"<text:p><draw:frame><draw:image><office:binary-data>Qk0=</office:binary-data></draw:image></draw:frame></text:p>"#,
            // A replacement picture after the object: no line.
            r#"<text:p><draw:frame><draw:object xlink:href="./Object 2"/><draw:image xlink:href="Pictures/p.png"/></draw:frame></text:p>"#,
        );
        let (html, log) = convert(
            Format::Odt,
            &content("", body),
            &[("Pictures/a.bmp", b"BM\0\0"), ("Pictures/p.png", PNG)],
            MAX_EXPANDED_CELLS,
        );
        assert_eq!(
            log,
            [
                "odf: skipping 6 draw:image (pictures that cannot be shown), the first: \"Pictures/a.bmp\": not a PNG, JPEG, GIF or SVG picture",
                "odf: skipping 1 embedded object(s) with no picture, the first: draw:object",
            ]
        );
        // The first of a kind is named, even when it is a odd name.
        let body = r#"<text:p><draw:frame><draw:image xlink:href="a&#10;odf: forged"/></draw:frame></text:p>"#;
        let (_, log) = convert(Format::Odt, &content("", body), &[], MAX_EXPANDED_CELLS);
        assert_eq!(
            log,
            ["odf: skipping 1 draw:image (pictures that cannot be shown), the first: \"a\\nodf: forged\": not in the package"]
        );
        assert_eq!(html.matches("<img").count(), 1, "{html}");
    }

    #[test]
    fn a_box_in_a_paragraph_follows_it() {
        let (html, _) = body(
            "",
            concat!(
                r#"<text:p>Before<draw:frame><draw:text-box><text:p>Boxed</text:p></draw:text-box></draw:frame> after</text:p>"#,
                r#"<draw:custom-shape><text:p>Shape</text:p></draw:custom-shape>"#,
            ),
        );
        assert_eq!(
            html,
            concat!(
                "<p>Before after</p>\n<div>\n<p>Boxed</p>\n</div>\n",
                "<div>\n<p>Shape</p>\n</div>\n",
            )
        );
    }

    #[test]
    fn notes_go_to_the_end_in_order() {
        let (html, _) = body(
            "",
            concat!(
                r#"<text:p>A<text:note><text:note-citation>*</text:note-citation><text:note-body><text:p>Star</text:p></text:note-body></text:note>"#,
                r#" B<text:note><text:note-citation text:label="x">2</text:note-citation><text:note-body><text:p>Two</text:p></text:note-body></text:note></text:p>"#,
            ),
        );
        assert_eq!(
            html,
            concat!(
                "<p>A<sup><a href=\"#odf-note-1\">*</a></sup> B<sup><a href=\"#odf-note-2\">2</a></sup></p>\n",
                "<section class=\"notes\">\n<ol>\n",
                "<li id=\"odf-note-1\" style=\"list-style-type:none\"><sup>*</sup> <p>Star</p>\n</li>\n",
                "<li id=\"odf-note-2\" value=\"2\"><p>Two</p>\n</li>\n",
                "</ol>\n</section>\n",
            )
        );
    }

    /// The cap on cells skips the rest of the table and each later table,
    /// with one line for the document; the table is closed and the text
    /// after it is read. The twin at the cap keeps each cell.
    #[test]
    fn the_cell_cap_cuts_the_table() {
        let table = concat!(
            r#"<table:table><table:table-row><table:table-cell><text:p>1</text:p></table:table-cell>"#,
            r#"<table:table-cell><text:p>2</text:p></table:table-cell></table:table-row>"#,
            r#"<table:table-row><table:table-cell><text:p>3</text:p></table:table-cell></table:table-row>"#,
            r#"<table:table-row><table:table-cell><text:p>4</text:p></table:table-cell></table:table-row>"#,
            r#"<table:table-row><table:table-cell><text:p>5</text:p></table:table-cell></table:table-row></table:table>"#,
            r#"<text:p>Between</text:p>"#,
            r#"<table:table><table:table-row><table:table-cell><text:p>6</text:p></table:table-cell></table:table-row></table:table>"#,
            r#"<text:p>After</text:p>"#,
        );
        let (html, log) = convert(Format::Odt, &content("", table), &[], 2);
        assert_eq!(
            html,
            "<table>\n<tr><td><p>1</p>\n</td><td><p>2</p>\n</td></tr>\n</table>\n<p>Between</p>\n<p>After</p>\n"
        );
        assert_eq!(
            log,
            ["odf: skipping the rest of table:table and the later tables: more than 2 cells in the document"]
        );
        // The cap reached in a row: the row keeps its cells before the cap.
        let (html, log) = convert(Format::Odt, &content("", table), &[], 1);
        assert_eq!(
            html,
            "<table>\n<tr><td><p>1</p>\n</td></tr>\n</table>\n<p>Between</p>\n<p>After</p>\n"
        );
        assert_eq!(log.len(), 1, "{log:?}");
        let (html, log) = convert(Format::Odt, &content("", table), &[], 6);
        assert!(html.contains("<td><p>6</p>"), "{html}");
        assert_eq!(log, Vec::<String>::new());
    }

    /// A picture that many frames name is read once, so it counts once
    /// against the budget of the package.
    #[test]
    fn a_picture_is_read_once() {
        let frame = r#"<text:p><draw:frame><draw:image xlink:href="Pictures/p.png"/></draw:frame></text:p>"#;
        let content = content("", &frame.repeat(3));
        let data = package(&[("content.xml", content.as_bytes()), ("Pictures/p.png", PNG)]);
        let mut pkg = Package::open(&data).unwrap();
        let bytes = pkg.read(b"content.xml").unwrap();
        let mut c = Converter::new(&mut pkg, Format::Odt, Styles::default(), Caps::default());
        c.run(&bytes).unwrap();
        let html = String::from_utf8(c.finish()).unwrap();
        assert_eq!(html.matches("<img").count(), 3, "{html}");
        assert_eq!(pkg.total, content.len() + PNG.len());
    }

    /// The `data:` URLs of the pictures have a cap for each document: a
    /// picture that does not fit is skipped with the counted line. The
    /// twin at the cap gives each picture.
    #[test]
    fn the_pictures_have_a_cap() {
        let url = format!("data:image/png;base64,{}", to_base64(PNG));
        let frame = r#"<text:p><draw:frame><draw:image xlink:href="Pictures/p.png"/></draw:frame></text:p>"#;
        let content = content("", &frame.repeat(3));
        let parts: &[(&str, &[u8])] = &[("Pictures/p.png", PNG)];
        let cap = 2 * url.len() + url.len() / 2;
        let caps = Caps {
            pictures: cap,
            ..Caps::default()
        };
        let (html, log) = convert_caps(Format::Odt, &content, parts, caps);
        assert_eq!(html.matches("<img").count(), 2, "{html}");
        assert_eq!(
            log,
            [format!("odf: skipping 1 draw:image (pictures that cannot be shown), the first: \"Pictures/p.png\": the pictures of the document are larger than {cap} bytes in all")]
        );
        let caps = Caps {
            pictures: 3 * url.len(),
            ..Caps::default()
        };
        let (html, log) = convert_caps(Format::Odt, &content, parts, caps);
        assert_eq!(html.matches("<img").count(), 3, "{html}");
        assert_eq!(log, Vec::<String>::new());
    }

    /// A picture is known by its content, not by its name.
    #[test]
    fn a_picture_is_known_by_its_content() {
        let svg = br#"<?xml version="1.0"?><svg xmlns="http://www.w3.org/2000/svg" width="1" height="1"/>"#;
        let body = concat!(
            r#"<text:p><draw:frame><draw:image xlink:href="Pictures/fake.png"/></draw:frame></text:p>"#,
            r#"<text:p><draw:frame><draw:image xlink:href="Pictures/real.png"/></draw:frame></text:p>"#,
            r#"<text:p><draw:frame><draw:image xlink:href="Pictures/real.bin"/></draw:frame></text:p>"#,
        );
        let (html, log) = convert(
            Format::Odt,
            &content("", body),
            &[
                ("Pictures/fake.png", b"random bytes, not a picture"),
                ("Pictures/real.png", PNG),
                ("Pictures/real.bin", svg),
            ],
            MAX_EXPANDED_CELLS,
        );
        assert_eq!(
            log,
            ["odf: skipping 1 draw:image (pictures that cannot be shown), the first: \"Pictures/fake.png\": not a PNG, JPEG, GIF or SVG picture"]
        );
        assert_eq!(html.matches("data:image/png;base64,").count(), 1, "{html}");
        assert_eq!(
            html.matches("data:image/svg+xml;base64,").count(),
            1,
            "{html}"
        );
    }

    /// The spaces of `text:s` have a cap for each document; past it each
    /// `text:s` gives one plain space, with one line. The twin under the
    /// cap has each space and no line.
    #[test]
    fn the_spaces_have_a_cap() {
        let count = |html: &str| html.bytes().filter(|b| *b == b' ').count();
        let spaces = |n: usize| r#"<text:s text:c="1000"/>"#.repeat(n);
        let under = MAX_EXPANDED_SPACES / 1000;
        let (html, log) = body("", &format!("<text:p>{}</text:p>", spaces(under)));
        // The adjacent spaces are one span, with one space in its tag.
        assert_eq!(count(&html), under * 1000 + 1);
        assert_eq!(log, Vec::<String>::new());
        let (html, log) = body("", &format!("<text:p>{}</text:p>", spaces(under + 3)));
        assert_eq!(count(&html), under * 1000 + 3 + 1);
        assert_eq!(
            log,
            [format!(
                "odf: text:s and text:tab give one plain space or tab after {MAX_EXPANDED_SPACES} spaces and tabs in the document"
            )]
        );
    }

    /// Adjacent spaces and tabs are one span; past the cap they are plain
    /// characters, so the HTML is not much larger than the input.
    #[test]
    fn spaces_and_tabs_merge_and_have_a_cap() {
        let caps = Caps {
            spaces: 10,
            ..Caps::default()
        };
        let input = format!(
            "<text:p>a{}b<text:tab/></text:p>",
            "<text:s/><text:tab/>".repeat(10)
        );
        let (html, log) = convert_caps(Format::Odt, &content("", &input), &[], caps);
        assert_eq!(
            html,
            "<p>a<span style=\"white-space:pre-wrap\"> \t \t \t \t \t</span> \t \t \t \t \tb\t</p>\n"
        );
        assert!(html.len() < input.len(), "{} {}", html.len(), input.len());
        assert_eq!(
            log,
            ["odf: text:s and text:tab give one plain space or tab after 10 spaces and tabs in the document"]
        );
        // The twin under the cap: each is in a span, and no line.
        let (html, log) = convert_caps(
            Format::Odt,
            &content("", "<text:p>a<text:s/>b<text:tab/></text:p>"),
            &[],
            caps,
        );
        assert_eq!(
            html,
            "<p>a<span style=\"white-space:pre-wrap\"> </span>b<span style=\"white-space:pre-wrap\">\t</span></p>\n"
        );
        assert_eq!(log, Vec::<String>::new());
    }

    /// `office:binary-data` that is not the data of a picture is not text.
    #[test]
    fn stray_binary_data_is_not_text() {
        let (html, log) = body(
            "",
            "<text:p>a<office:binary-data>QUJD</office:binary-data>b</text:p>",
        );
        assert_eq!(html, "<p>ab</p>\n");
        assert_eq!(log, Vec::<String>::new());
    }

    /// The list styles of `styles.xml` are those of `office:styles`; a
    /// list style of `content.xml` with the same name replaces one of
    /// them as a whole.
    #[test]
    fn list_styles_of_content_win() {
        let styles_xml = format!(
            concat!(
                r#"<office:document-styles {}><office:styles>"#,
                r#"<text:list-style style:name="S"><text:list-level-style-bullet text:level="1"/>"#,
                r#"<text:list-level-style-number text:level="2"/></text:list-style></office:styles>"#,
                r#"<office:automatic-styles><text:list-style style:name="A">"#,
                r#"<text:list-level-style-number text:level="1"/></text:list-style></office:automatic-styles>"#,
                r#"</office:document-styles>"#,
            ),
            NS
        );
        let auto = r#"<text:list-style style:name="S"><text:list-level-style-number text:level="1"/></text:list-style>"#;
        let body = concat!(
            r#"<text:list text:style-name="S"><text:list-item><text:p>s</text:p>"#,
            r#"<text:list><text:list-item><text:p>s2</text:p></text:list-item></text:list></text:list-item></text:list>"#,
            r#"<text:list text:style-name="A"><text:list-item><text:p>a</text:p></text:list-item></text:list>"#,
        );
        let (html, _) = convert(
            Format::Odt,
            &content(auto, body),
            &[("styles.xml", styles_xml.as_bytes())],
            MAX_EXPANDED_CELLS,
        );
        assert_eq!(
            html,
            concat!(
                "<ol>\n<li><p>s</p>\n<ul>\n<li><p>s2</p>\n</li>\n</ul>\n</li>\n</ol>\n",
                "<ul>\n<li><p>a</p>\n</li>\n</ul>\n",
            )
        );
    }

    #[test]
    fn extreme_start_values_do_not_overflow() {
        // An empty list that starts at the least number, then a list that
        // continues it.
        let auto = r#"<text:list-style style:name="M"><text:list-level-style-number text:level="1" text:start-value="-9223372036854775808"/></text:list-style>"#;
        let lists = concat!(
            r#"<text:list text:style-name="M"></text:list>"#,
            r#"<text:list text:style-name="M" text:continue-numbering="true"><text:list-item><text:p>x</text:p></text:list-item></text:list>"#,
        );
        let (html, _) = body(auto, lists);
        assert_eq!(
            html,
            concat!(
                "<ol start=\"-9223372036854775808\">\n</ol>\n",
                "<ol start=\"-9223372036854775807\">\n<li><p>x</p>\n</li>\n</ol>\n",
            )
        );
    }

    #[test]
    fn deep_nesting_is_cut() {
        let n = 300;
        let mut body = String::from("<text:p>");
        for i in 0..n {
            body.push_str(&format!("<text:span>[{i}]"));
        }
        body.push_str(&"</text:span>".repeat(n));
        body.push_str("</text:p><text:p>After</text:p>");
        let (html, log) = convert(Format::Odt, &content("", &body), &[], MAX_EXPANDED_CELLS);
        // document-content, body, text and p are the first four levels.
        let last = MAX_DEPTH - 5;
        assert!(html.contains(&format!("[{last}]")), "{html}");
        assert!(!html.contains(&format!("[{}]", last + 1)), "{html}");
        assert!(html.ends_with("<p>After</p>\n"), "{html}");
        assert_eq!(
            log,
            ["odf: skipping text:span and the content nested deeper than 256 elements"]
        );
    }

    /// The `styles.xml` of the tests of headers and footers.
    fn master_styles() -> String {
        format!(
            concat!(
                r#"<office:document-styles {}><office:styles>"#,
                r#"<style:style style:name="Break" style:family="paragraph" style:master-page-name="Other"/>"#,
                r#"</office:styles><office:master-styles>"#,
                r#"<style:master-page style:name="Standard" style:page-layout-name="pm1">"#,
                r#"<style:header><text:p>Head <text:page-number>1</text:page-number></text:p></style:header>"#,
                r#"<style:header-left style:display="false"><text:p>Hidden left</text:p></style:header-left>"#,
                r#"<style:header-first><text:p>First head</text:p></style:header-first>"#,
                r#"<style:footer><text:p>Foot</text:p></style:footer>"#,
                r#"<style:footer-left><text:p>Foot</text:p></style:footer-left>"#,
                r#"</style:master-page>"#,
                r#"<style:master-page style:name="Other"><style:header><text:p>Other head</text:p></style:header><style:footer/></style:master-page>"#,
                r#"<style:master-page style:name="Unused"><style:header><text:p>Unused head</text:p></style:header></style:master-page>"#,
                r#"</office:master-styles></office:document-styles>"#,
            ),
            NS
        )
    }

    /// A text document gives the headers and footers of the master pages
    /// that it uses: the headers before the body, the footers after it,
    /// once for each document. The first page uses the master page of the
    /// first paragraph, else "Standard".
    #[test]
    fn headers_and_footers_of_the_used_master_pages() {
        let styles_xml = master_styles();
        let parts: &[(&str, &[u8])] = &[("styles.xml", styles_xml.as_bytes())];
        let auto = r#"<style:style style:name="P9" style:family="paragraph" style:master-page-name="Other"/>"#;
        let text = |body: &str| {
            let (html, log) = convert(Format::Odt, &content(auto, body), parts, MAX_EXPANDED_CELLS);
            assert_eq!(
                log,
                ["odf: the styles of text and paragraphs (fonts, colours, sizes) are not read"]
            );
            html
        };
        assert_eq!(
            text(r#"<text:p>One</text:p><text:p text:style-name="Break">Two</text:p>"#),
            concat!(
                "<header>\n<p>First head</p>\n</header>\n<header>\n<p>Head 1</p>\n</header>\n",
                "<header>\n<p>Other head</p>\n</header>\n",
                "<p>One</p>\n<p>Two</p>\n",
                "<footer>\n<p>Foot</p>\n</footer>\n",
            )
        );
        // The first paragraph names the master page of the automatic
        // styles: "Standard" is not used.
        assert_eq!(
            text(r#"<text:p text:style-name="P9">One</text:p>"#),
            "<header>\n<p>Other head</p>\n</header>\n<p>One</p>\n"
        );
        // The twin with no styles.xml has no header and no footer.
        let (html, _) = convert(
            Format::Odt,
            &content(auto, "<text:p>One</text:p>"),
            &[],
            MAX_EXPANDED_CELLS,
        );
        assert_eq!(html, "<p>One</p>\n");
    }

    /// The work of the master-page code is linear in the input: a body
    /// with one master page for each paragraph, each with a header and a
    /// footer, counts a fixed number of steps for each paragraph. A scan of
    /// the used master pages or of the kept regions would count about
    /// n * n / 2.
    #[test]
    fn master_page_work_is_linear() {
        let n = 2000;
        let mut auto = String::new();
        let mut body = String::new();
        let mut masters = String::new();
        for i in 0..n {
            auto.push_str(&format!(
                r#"<style:style style:name="P{i}" style:family="paragraph" style:master-page-name="M{i}"/>"#
            ));
            body.push_str(&format!(r#"<text:p text:style-name="P{i}">b{i}</text:p>"#));
            masters.push_str(&format!(
                r#"<style:master-page style:name="M{i}"><style:header><text:p>h{i}</text:p></style:header><style:footer><text:p>f{i}</text:p></style:footer></style:master-page>"#
            ));
        }
        let styles_xml = format!(
            r#"<office:document-styles {NS}><office:master-styles>{masters}</office:master-styles></office:document-styles>"#
        );
        let parts: &[(&str, &[u8])] = &[("styles.xml", styles_xml.as_bytes())];
        MASTER_STEPS.with(|s| s.set(0));
        let (html, _) = convert(
            Format::Odt,
            &content(&auto, &body),
            parts,
            MAX_EXPANDED_CELLS,
        );
        // For each master page: one use, one master-page element, two
        // regions kept, and its two regions seen by each of the two
        // passes of `regions_html`.
        assert_eq!(MASTER_STEPS.with(|s| s.get()), 8 * n);
        assert_eq!(html.matches("<header>").count(), n);
        assert_eq!(html.matches("<footer>").count(), n);
        assert!(
            html.starts_with("<header>\n<p>h0</p>\n</header>\n<header>\n<p>h1</p>"),
            "{}",
            &html[..80]
        );
    }

    /// An error of `styles.xml` in a header drops that header with the
    /// notes, tables and frames that it opened: no state of the pass is
    /// left for the end of the document. The header before it is kept.
    #[test]
    fn an_error_in_a_header_drops_its_state() {
        let styles_xml = |tail: &str| {
            format!(
                concat!(
                    r#"<office:document-styles {}><office:master-styles>"#,
                    r#"<style:master-page style:name="Standard">"#,
                    r#"<style:header-first><text:p>Kept</text:p></style:header-first>"#,
                    r#"<style:header><text:p>Head<text:note text:id="n1" text:note-class="footnote">"#,
                    r#"<text:note-citation>1</text:note-citation><text:note-body><text:p>Header note</text:p>"#,
                    r#"<table:table><table:table-row><table:table-cell><draw:frame><draw:text-box><text:p>x"#,
                    "{}",
                ),
                NS, tail
            )
        };
        let text = |tail: &str| {
            let s = styles_xml(tail);
            let parts: &[(&str, &[u8])] = &[("styles.xml", s.as_bytes())];
            convert(
                Format::Odt,
                &content("", "<text:p>Body</text:p>"),
                parts,
                MAX_EXPANDED_CELLS,
            )
        };
        let (html, log) = text("</office:text>");
        assert_eq!(html, "<header>\n<p>Kept</p>\n</header>\n<p>Body</p>\n");
        assert_eq!(log, ["odf: skipping the rest of styles.xml: malformed XML"]);
        // A note that closed in the header is dropped with it too.
        let (html, _) = text(concat!(
            r#"</text:p></draw:text-box></draw:frame></table:table-cell></table:table-row></table:table>"#,
            r#"</text:note-body></text:note></office:text>"#,
        ));
        assert_eq!(html, "<header>\n<p>Kept</p>\n</header>\n<p>Body</p>\n");
        // The twin with no error gives the header and its note.
        let (html, _) = text(concat!(
            r#"</text:p></draw:text-box></draw:frame></table:table-cell></table:table-row></table:table>"#,
            r#"</text:note-body></text:note></text:p></style:header></style:master-page>"#,
            r#"</office:master-styles></office:document-styles>"#,
        ));
        assert!(html.contains("Header note"), "{html}");
        assert!(
            html.contains("<header>\n<p>Kept</p>\n</header>\n<header>\n<p>Head"),
            "{html}"
        );
    }

    /// The headers and footers of a spreadsheet are print headers (the
    /// sheet name and the page number): they are not given, with one
    /// counted line. The twin with empty ones has no line.
    #[test]
    fn spreadsheet_print_headers_are_counted() {
        let styles = |header: &str| {
            format!(
                concat!(
                    r#"<office:document-styles {}><office:master-styles>"#,
                    r#"<style:master-page style:name="Default" style:page-layout-name="pm1">"#,
                    r#"<style:header>{}</style:header><style:footer><text:p>Page <text:page-number>1</text:page-number></text:p></style:footer></style:master-page>"#,
                    r#"<style:master-page style:name="Report"><style:header><text:p>Report</text:p></style:header></style:master-page>"#,
                    r#"</office:master-styles></office:document-styles>"#,
                ),
                NS, header
            )
        };
        let sheet = sheet(
            r#"<table:table table:name="S"><table:table-row><table:table-cell><text:p>a</text:p></table:table-cell></table:table-row></table:table>"#,
        );
        let with = styles(r#"<text:p><text:sheet-name>???</text:sheet-name></text:p>"#);
        let (html, log) = convert(
            Format::Ods,
            &sheet,
            &[("styles.xml", with.as_bytes())],
            MAX_EXPANDED_CELLS,
        );
        assert_eq!(
            html,
            "<h2>S</h2>\n<table>\n<tr><td><p>a</p>\n</td></tr>\n</table>\n"
        );
        assert_eq!(
            log,
            ["odf: skipping 2 headers and footers of the master pages of a spreadsheet (print headers)"]
        );
        let without = styles("").replace(
            r#"<style:footer><text:p>Page <text:page-number>1</text:page-number></text:p></style:footer>"#,
            "<style:footer/>",
        );
        let (_, log) = convert(
            Format::Ods,
            &sheet,
            &[("styles.xml", without.as_bytes())],
            MAX_EXPANDED_CELLS,
        );
        assert_eq!(log, Vec::<String>::new());
    }

    /// A section with `text:display="none"` is hidden: it is skipped, with
    /// one counted line. A section with a condition is given, with a
    /// line: the condition is not evaluated. The twin of a plain section
    /// is given with no line.
    #[test]
    fn hidden_sections_are_skipped() {
        let (html, log) = body(
            "",
            concat!(
                r#"<text:section text:name="A"><text:p>Shown</text:p></text:section>"#,
                r#"<text:section text:name="B" text:display="none"><text:p>Hidden</text:p></text:section>"#,
                r#"<text:section text:name="C" text:display="none"><text:p>Hidden too</text:p></text:section>"#,
                r#"<text:section text:name="D" text:display="condition" text:condition="ooow:x"><text:p>Maybe</text:p></text:section>"#,
            ),
        );
        assert_eq!(html, "<p>Shown</p>\n<p>Maybe</p>\n");
        assert_eq!(
            log,
            [
                "odf: skipping 2 text:section with text:display=\"none\" (hidden sections)",
                "odf: giving 1 text:section with text:display=\"condition\"; the condition is not evaluated",
            ]
        );
        let (html, log) = body(
            "",
            r#"<text:section text:name="A" text:display="true"><text:p>Shown</text:p></text:section>"#,
        );
        assert_eq!(html, "<p>Shown</p>\n");
        assert_eq!(log, Vec::<String>::new());
    }

    /// A heading at a level of the outline style that has a number format
    /// is given with no number, with one counted line. A heading with a
    /// stored `text:number`, a heading in a list (the list numbers it) and
    /// a heading of a level with no number format count nothing.
    #[test]
    fn outline_numbering_is_counted() {
        let styles_xml = format!(
            concat!(
                r#"<office:document-styles {}><office:styles><text:outline-style style:name="Outline">"#,
                r#"<text:outline-level-style text:level="1" style:num-format="1"/>"#,
                r#"<text:outline-level-style text:level="2" style:num-format=""/>"#,
                r#"</text:outline-style></office:styles></office:document-styles>"#,
            ),
            NS
        );
        let parts: &[(&str, &[u8])] = &[("styles.xml", styles_xml.as_bytes())];
        let body = concat!(
            r#"<text:h text:outline-level="1">A</text:h>"#,
            r#"<text:h text:outline-level="2">B</text:h>"#,
            r#"<text:h text:outline-level="1"><text:number>2.</text:number>C</text:h>"#,
            r#"<text:h text:outline-level="1" text:is-list-header="true">D</text:h>"#,
            r#"<text:list><text:list-item><text:h text:outline-level="1">E</text:h></text:list-item></text:list>"#,
            r#"<text:h text:outline-level="1">F</text:h>"#,
        );
        let (html, log) = convert(Format::Odt, &content("", body), parts, MAX_EXPANDED_CELLS);
        assert!(
            html.starts_with("<h1>A</h1>\n<h2>B</h2>\n<h1>2.C</h1>\n<h1>D</h1>\n"),
            "{html}"
        );
        assert_eq!(
            log,
            ["odf: skipping the outline numbering of 2 text:h (the headings are given with no number)"]
        );
        // The twin with no outline style has no line.
        let (_, log) = convert(Format::Odt, &content("", body), &[], MAX_EXPANDED_CELLS);
        assert_eq!(log, Vec::<String>::new());
    }

    /// Each nested row, cell, box and note is copied into its parent at
    /// its end, so their nesting has a cap: the deeper ones are skipped
    /// with one counted line. The twin at the cap keeps each box.
    #[test]
    fn nested_contexts_have_a_cap() {
        let boxes = |n: usize, tail: &str| {
            let mut s = String::new();
            for i in 0..n {
                s.push_str(&format!("<draw:frame><draw:text-box><text:p>L{i}</text:p>"));
            }
            s.push_str(tail);
            s.push_str(&"</draw:text-box></draw:frame>".repeat(n));
            s
        };
        let deep = boxes(
            MAX_CONTEXTS - 1,
            &format!("{}{}", boxes(3, ""), boxes(1, "")),
        );
        let (html, log) = body("", &deep);
        let last = MAX_CONTEXTS - 2;
        let mut want = String::new();
        for i in 0..=last {
            want.push_str(&format!("<div>\n<p>L{i}</p>\n"));
        }
        want.push_str(&"</div>\n".repeat(last + 1));
        assert_eq!(html, want);
        assert_eq!(
            log,
            ["odf: skipping 2 table rows, cells, text boxes, shapes and notes nested more than 16 deep, with their content"]
        );
        let (html, log) = body("", &boxes(MAX_CONTEXTS - 1, ""));
        assert_eq!(html, want);
        assert_eq!(log, Vec::<String>::new());
        // A row and a cell are contexts too: in 14 boxes, the row fits and
        // its cell does not.
        let table = r#"<table:table><table:table-row><table:table-cell><text:p>C</text:p></table:table-cell></table:table-row></table:table>"#;
        let (html, log) = body("", &boxes(MAX_CONTEXTS - 2, table));
        assert!(html.contains("<p>L13</p>\n<table>\n</table>\n"), "{html}");
        assert!(!html.contains("<p>C</p>"), "{html}");
        assert_eq!(
            log,
            ["odf: skipping 1 table rows, cells, text boxes, shapes and notes nested more than 16 deep, with their content"]
        );
    }

    #[test]
    fn another_body_is_read_with_a_line() {
        let (html, log) = convert(
            Format::Ods,
            &content("", "<text:p>Text</text:p>"),
            &[],
            MAX_EXPANDED_CELLS,
        );
        assert_eq!(html, "<p>Text</p>\n");
        assert_eq!(
            log,
            ["odf: the body is office:text, not office:spreadsheet of a ods file; it is read as it is"]
        );
    }

    #[test]
    fn malformed_styles_keep_what_was_read() {
        let styles_xml = format!(
            r#"<office:document-styles {NS}><office:styles><text:list-style style:name="S"><text:list-level-style-number text:level="1"/></text:list-style><broken"#
        );
        let (html, log) = convert(
            Format::Odt,
            &content(
                "",
                r#"<text:list text:style-name="S"><text:list-item><text:p>x</text:p></text:list-item></text:list>"#,
            ),
            &[("styles.xml", styles_xml.as_bytes())],
            MAX_EXPANDED_CELLS,
        );
        assert!(html.starts_with("<ol>"), "{html}");
        assert_eq!(log.len(), 1, "{log:?}");
        assert!(
            log[0].starts_with("odf: skipping the rest of styles.xml: "),
            "{log:?}"
        );
    }

    #[test]
    fn lengths() {
        for (s, px) in [
            ("2.54cm", 96.0),
            ("1in", 96.0),
            ("72pt", 96.0),
            ("25.4mm", 96.0),
            ("1pc", 16.0),
            ("10px", 10.0),
        ] {
            let got = length_px(s).unwrap_or(0.0);
            assert!((got - px).abs() < 1e-9, "{s}: {got}");
        }
        assert_eq!(length_px("-1cm"), None);
        assert_eq!(length_px("3em"), None);
        assert_eq!(length_px("cm"), None);
    }

    /// A manifest with encryption data for `content.xml`, padded with
    /// `pad` spaces.
    fn encrypted_manifest(pad: usize) -> String {
        format!(
            r#"<manifest:manifest xmlns:manifest="{MANIFEST}"><manifest:file-entry manifest:full-path="content.xml"><manifest:encryption-data/></manifest:file-entry>{}</manifest:manifest>"#,
            " ".repeat(pad)
        )
    }

    /// The manifest is read with the cap of detection (1 MiB): a larger
    /// one is skipped with a line, and the check for encryption is not
    /// made. The twin under the cap is read.
    #[test]
    fn the_manifest_has_a_cap() {
        let content = content("", "<text:p>Text</text:p>");
        let run = |manifest: &str| {
            let data = package(&[
                ("META-INF/manifest.xml", manifest.as_bytes()),
                ("content.xml", content.as_bytes()),
            ]);
            omnidoc_testlog::messages(|| {
                let mut pkg = Package::open(&data).unwrap();
                convert_package(&mut pkg, Format::Odt, Caps::default())
                    .map(|_| ())
                    .map_err(|e| e.to_string())
            })
        };
        let small = encrypted_manifest(0);
        let large = encrypted_manifest(MAX_MANIFEST_SIZE + 1 - small.len());
        assert_eq!(large.len(), MAX_MANIFEST_SIZE + 1);
        let (result, log) = run(&large);
        assert_eq!(result, Ok(()));
        assert_eq!(
            log,
            ["odf: skipping META-INF/manifest.xml: larger than 1048576 bytes; the check for encryption is not made"]
        );
        let (result, log) = run(&encrypted_manifest(MAX_MANIFEST_SIZE - small.len()));
        assert_eq!(result, Err("the ODF file is encrypted".to_string()));
        assert_eq!(log, Vec::<String>::new());
    }

    /// The budget of the parts gives its own error for `content.xml`, not
    /// the error of a part that is too large.
    #[test]
    fn the_budget_has_its_own_error() {
        let content = content("", "<text:p>Text</text:p>");
        let data = package(&[("content.xml", content.as_bytes())]);
        let mut pkg = Package::open(&data).unwrap();
        pkg.budget = content.len() - 1;
        let err = convert_package(&mut pkg, Format::Odt, Caps::default())
            .err()
            .map(|e| e.to_string());
        assert_eq!(
            err.as_deref(),
            Some(
                format!(
                    "the parts of the ODF file are larger than {} bytes in all",
                    content.len() - 1
                )
                .as_str()
            )
        );
        // The twin: a budget of the size of the part reads it.
        let mut pkg = Package::open(&data).unwrap();
        pkg.budget = content.len();
        assert!(convert_package(&mut pkg, Format::Odt, Caps::default()).is_ok());
    }

    #[test]
    fn manifest_encryption_is_for_content_or_the_package() {
        let manifest = |path: &str| {
            format!(
                r#"<manifest:manifest xmlns:manifest="{MANIFEST}"><manifest:file-entry manifest:full-path="{path}"><manifest:encryption-data/></manifest:file-entry></manifest:manifest>"#
            )
        };
        assert!(is_encrypted(manifest("content.xml").as_bytes()));
        assert!(is_encrypted(manifest("./content.xml").as_bytes()));
        assert!(is_encrypted(manifest("encrypted-package").as_bytes()));
        assert!(!is_encrypted(manifest("Pictures/a.png").as_bytes()));
        assert!(!is_encrypted(b"<not xml"));
    }

    fn sheet(body: &str) -> String {
        format!(
            r#"<office:document-content {NS}><office:body><office:spreadsheet>{body}</office:spreadsheet></office:body></office:document-content>"#
        )
    }

    // O7
    #[test]
    fn spans_values_and_repeats() {
        let table = concat!(
            r#"<table:table table:name="S"><table:table-row>"#,
            r#"<table:table-cell table:number-columns-spanned="2"><text:p>A</text:p></table:table-cell>"#,
            r#"<table:covered-table-cell><text:p>hidden</text:p></table:covered-table-cell>"#,
            r#"<table:table-cell office:value-type="float" office:value="3.5"/>"#,
            r#"<table:table-cell table:number-columns-repeated="3"><text:p>R</text:p></table:table-cell>"#,
            r#"<table:table-cell table:number-columns-repeated="5"/></table:table-row>"#,
            r#"<table:table-row table:number-rows-repeated="2"><table:table-cell table:number-columns-repeated="4"/></table:table-row>"#,
            r#"<table:table-row table:number-rows-repeated="2"><table:table-cell/>"#,
            r#"<table:table-cell><text:p>Z</text:p></table:table-cell><table:table-cell/></table:table-row>"#,
            r#"<table:table-row table:number-rows-repeated="1000000000"><table:table-cell table:number-columns-repeated="1000"/></table:table-row>"#,
            r#"</table:table>"#,
        );
        let (html, log) = convert(Format::Ods, &sheet(table), &[], MAX_EXPANDED_CELLS);
        let r = "<td><p>R</p>\n</td>";
        let z = "<tr><td></td><td><p>Z</p>\n</td></tr>\n";
        assert_eq!(
            html,
            format!(
                concat!(
                    "<h2>S</h2>\n<table>\n",
                    "<tr><td colspan=\"2\"><p>A</p>\n</td><td><p>3.5</p>\n</td>{r}{r}{r}</tr>\n",
                    "<tr></tr>\n<tr></tr>\n{z}{z}</table>\n",
                ),
                r = r,
                z = z
            )
        );
        assert_eq!(log, Vec::<String>::new());
    }

    // O8
    #[test]
    fn a_huge_repeat_is_not_expanded() {
        let cap = MAX_EXPANDED_CELLS;
        let huge = r#"<table:table-row table:number-rows-repeated="1048576"><table:table-cell table:number-columns-repeated="16384"><text:p>x</text:p></table:table-cell></table:table-row>"#;
        let later = r#"<table:table table:name="T"><table:table-row><table:table-cell><text:p>late</text:p></table:table-cell></table:table-row></table:table>"#;
        let body = format!(
            r#"<table:table table:name="S">{huge}</table:table>{later}<text:p>After</text:p>"#
        );
        let (html, log) = convert(Format::Ods, &sheet(&body), &[], cap);
        // The first row and 60 copies: 61 x 16384, with room for less than
        // one more row in the cap.
        assert_eq!(html.matches("<td>").count(), 61 * 16384);
        // The cut leaves room in the count, but the line says that the
        // later tables are skipped.
        assert!(!html.contains("late") && !html.contains("<h2>T"), "later");
        assert!(html.ends_with("<p>After</p>\n"));
        assert_eq!(
            log,
            [format!("odf: skipping the rest of table:table and the later tables: more than {cap} cells in the document")]
        );
        // The same repeats with empty cells give nothing, and no line.
        let empty = r#"<table:table-row table:number-rows-repeated="1048576"><table:table-cell table:number-columns-repeated="16384"/></table:table-row>"#;
        let body = format!(r#"<table:table table:name="S">{empty}</table:table>"#);
        let (html, log) = convert(Format::Ods, &sheet(&body), &[], cap);
        assert_eq!(html, "<h2>S</h2>\n<table>\n</table>\n");
        assert_eq!(log, Vec::<String>::new());
        // Twin: one cell less than the cap is all given.
        let n = cap - 1;
        let body = format!(
            r#"<table:table table:name="S"><table:table-row><table:table-cell table:number-columns-repeated="{n}"><text:p>x</text:p></table:table-cell></table:table-row></table:table>"#
        );
        let (html, log) = convert(Format::Ods, &sheet(&body), &[], cap);
        assert_eq!(html.matches("<td>").count(), n);
        assert_eq!(log, Vec::<String>::new());
    }

    #[test]
    fn large_repeats_have_a_byte_cap() {
        let text = "y".repeat(1000);
        let later = r#"<table:table table:name="T"><table:table-row><table:table-cell><text:p>late</text:p></table:table-cell></table:table-row></table:table>"#;
        let body = format!(
            r#"<table:table table:name="S"><table:table-row><table:table-cell table:number-columns-repeated="100000"><text:p>{text}</text:p></table:table-cell></table:table-row></table:table>{later}"#
        );
        let (html, log) = convert(Format::Ods, &sheet(&body), &[], MAX_EXPANDED_CELLS);
        // A cell is 1017 bytes: `<td>`, `<p>`, the text, `</p>\n`, `</td>`.
        // The first cell is not a copy, so it does not count.
        assert_eq!(html.matches("<td>").count(), 1 + MAX_REPEATED_BYTES / 1017);
        assert!(!html.contains("late"), "the later table is skipped");
        assert_eq!(
            log,
            [format!("odf: skipping the rest of table:table and the later tables: repeated cells and rows add more than {MAX_REPEATED_BYTES} bytes")]
        );
        // Twin: a large repeat under the cap is all given.
        let body = format!(
            r#"<table:table table:name="S"><table:table-row><table:table-cell table:number-columns-repeated="60000"><text:p>{text}</text:p></table:table-cell></table:table-row></table:table>{later}"#
        );
        let (html, log) = convert(Format::Ods, &sheet(&body), &[], MAX_EXPANDED_CELLS);
        assert_eq!(html.matches("<td>").count(), 60_001);
        assert!(html.contains("late"));
        assert_eq!(log, Vec::<String>::new());
    }

    /// Cells that are not copies do not count against the cap on repeated
    /// bytes: a large table with no repeat is not cut. The twin repeats
    /// one cell and is cut at the cap.
    #[test]
    fn distinct_cells_are_not_repeats() {
        let caps = Caps {
            repeated_bytes: 1000,
            ..Caps::default()
        };
        let text = "z".repeat(200);
        let cell = format!(r#"<table:table-cell><text:p>{text}</text:p></table:table-cell>"#);
        let nested = format!(
            r#"<table:table-cell><table:table><table:table-row>{}</table:table-row></table:table></table:table-cell>"#,
            cell.repeat(3)
        );
        let body = format!(
            r#"<table:table table:name="S"><table:table-row>{}{nested}</table:table-row></table:table>"#,
            cell.repeat(10)
        );
        let (html, log) = convert_caps(Format::Ods, &sheet(&body), &[], caps);
        assert_eq!(html.matches(text.as_str()).count(), 13, "{html}");
        assert_eq!(log, Vec::<String>::new());

        // The twin: a cell is 217 bytes, so 4 copies fit in 1000 bytes.
        let body = format!(
            r#"<table:table table:name="S"><table:table-row><table:table-cell table:number-columns-repeated="10"><text:p>{text}</text:p></table:table-cell></table:table-row></table:table>"#
        );
        let (html, log) = convert_caps(Format::Ods, &sheet(&body), &[], caps);
        assert_eq!(html.matches(text.as_str()).count(), 5, "{html}");
        assert_eq!(
            log,
            ["odf: skipping the rest of table:table and the later tables: repeated cells and rows add more than 1000 bytes"]
        );
    }

    /// A run of empty cells with the same tag is one entry with a count.
    #[test]
    fn empty_cells_of_one_tag_merge() {
        let mut pending = Vec::new();
        push_empty(&mut pending, "<td".into(), "</td>", 2);
        push_empty(&mut pending, "<td".into(), "</td>", u64::MAX);
        push_empty(&mut pending, "<td colspan=\"2\"".into(), "</td>", 1);
        push_empty(&mut pending, "<td".into(), "</td>", 1);
        let runs: Vec<(&str, u64)> = pending.iter().map(|r| (r.tag.as_str(), r.count)).collect();
        assert_eq!(
            runs,
            [("<td", u64::MAX), ("<td colspan=\"2\"", 1), ("<td", 1)]
        );
    }

    #[test]
    fn copies_count_their_nested_cells() {
        let nested = r#"<table:table><table:table-row><table:table-cell><text:p>n</text:p></table:table-cell><table:table-cell><text:p>n</text:p></table:table-cell></table:table-row></table:table>"#;
        let cell = format!(
            r#"<table:table-cell table:number-columns-repeated="3">{nested}</table:table-cell>"#
        );
        let body = format!(
            r#"<table:table table:name="S"><table:table-row>{cell}</table:table-row></table:table>"#
        );
        // A copy is 3 cells: two copies fit in 6.
        let (html, log) = convert(Format::Ods, &sheet(&body), &[], 6);
        assert_eq!(html.matches("<p>n</p>").count(), 4, "{html}");
        assert_eq!(log.len(), 1, "{log:?}");
        let row = format!(
            r#"<table:table-row table:number-rows-repeated="3"><table:table-cell>{nested}</table:table-cell></table:table-row>"#
        );
        let body = format!(r#"<table:table table:name="S">{row}</table:table>"#);
        let (html, log) = convert(Format::Ods, &sheet(&body), &[], 6);
        assert_eq!(html.matches("<p>n</p>").count(), 4, "{html}");
        assert_eq!(log.len(), 1, "{log:?}");
        // Twin: the cap of 9 gives all three.
        let (html, log) = convert(Format::Ods, &sheet(&body), &[], 9);
        assert_eq!(html.matches("<p>n</p>").count(), 6, "{html}");
        assert_eq!(log, Vec::<String>::new());
    }

    #[test]
    fn empty_rows_stay_before_a_header_and_a_sheet_has_a_name() {
        let body = concat!(
            r#"<table:table><table:table-row table:number-rows-repeated="2"><table:table-cell/></table:table-row>"#,
            r#"<table:table-header-rows><table:table-row><table:table-cell><text:p>H</text:p></table:table-cell></table:table-row></table:table-header-rows>"#,
            r#"</table:table>"#,
            r#"<table:table table:name="Named"/><table:table table:name=" "/>"#,
        );
        let (html, log) = convert(Format::Ods, &sheet(body), &[], MAX_EXPANDED_CELLS);
        assert_eq!(
            html,
            concat!(
                "<h2>Sheet 1</h2>\n<table>\n<tr></tr>\n<tr></tr>\n",
                "<thead><tr><th><p>H</p>\n</th></tr>\n</thead>\n</table>\n",
                "<h2>Named</h2>\n<table>\n</table>\n<h2>Sheet 3</h2>\n<table>\n</table>\n",
            )
        );
        assert_eq!(log, Vec::<String>::new());
    }

    #[test]
    fn pages_are_sections_and_notes_are_counted() {
        let page = |t: &str| {
            format!(
                r#"<draw:page draw:master-page-name="M"><draw:frame><draw:text-box><text:p>{t}</text:p></draw:text-box></draw:frame><presentation:notes><draw:frame><draw:text-box><text:p>note {t}</text:p></draw:text-box></draw:frame></presentation:notes></draw:page>"#
            )
        };
        let content = format!(
            r#"<office:document-content {NS} xmlns:presentation="urn:oasis:names:tc:opendocument:xmlns:presentation:1.0"><office:body><office:presentation><presentation:footer-decl presentation:name="f">Footer text</presentation:footer-decl><presentation:date-time-decl presentation:name="d">Date text</presentation:date-time-decl><presentation:settings presentation:force-manual="true">Settings text</presentation:settings>{}{}</office:presentation></office:body></office:document-content>"#,
            page("one"),
            page("two")
        );
        let (html, log) = convert(Format::Odp, &content, &[], MAX_EXPANDED_CELLS);
        assert_eq!(
            html,
            "<section>\n<div>\n<p>one</p>\n</div>\n</section>\n<section style=\"break-before: page\">\n<div>\n<p>two</p>\n</div>\n</section>\n"
        );
        assert!(
            !html.contains("Footer text")
                && !html.contains("Date text")
                && !html.contains("Settings text")
        );
        assert_eq!(
            log,
            [
                "odf: skipping 2 presentation header, footer and date declarations",
                "odf: skipping 2 presentation:notes (speaker notes)",
            ]
        );

        // The twin: no declarations, no line for them.
        let plain = format!(
            r#"<office:document-content {NS} xmlns:presentation="urn:oasis:names:tc:opendocument:xmlns:presentation:1.0"><office:body><office:presentation><presentation:settings/>{}</office:presentation></office:body></office:document-content>"#,
            page("one")
        );
        let (_, log) = convert(Format::Odp, &plain, &[], MAX_EXPANDED_CELLS);
        assert_eq!(log, ["odf: skipping 1 presentation:notes (speaker notes)"]);

        // Notes with no text (LibreOffice writes one for each page) skip
        // nothing, so they are not counted.
        let empty = r#"<draw:page><presentation:notes><draw:page-thumbnail/><draw:frame><draw:text-box> <text:p/> </draw:text-box></draw:frame></presentation:notes></draw:page>"#;
        let doc = |pages: &str| {
            format!(
                r#"<office:document-content {NS} xmlns:presentation="urn:oasis:names:tc:opendocument:xmlns:presentation:1.0"><office:body><office:presentation>{pages}</office:presentation></office:body></office:document-content>"#
            )
        };
        let (_, log) = convert(Format::Odp, &doc(empty), &[], MAX_EXPANDED_CELLS);
        assert_eq!(log, Vec::<String>::new());
        let (_, log) = convert(
            Format::Odp,
            &doc(&format!("{empty}{}{empty}", page("x"))),
            &[],
            MAX_EXPANDED_CELLS,
        );
        assert_eq!(log, ["odf: skipping 1 presentation:notes (speaker notes)"]);
    }

    #[test]
    fn a_hidden_sheet_is_given_with_a_line() {
        let styles = r#"<style:style style:name="ta1" style:family="table"><style:table-properties table:display="true"/></style:style><style:style style:name="ta2" style:family="table"><style:table-properties table:display="false"/></style:style>"#;
        let content = format!(
            r#"<office:document-content {NS}><office:automatic-styles>{styles}</office:automatic-styles><office:body><office:spreadsheet><table:table table:name="Shown" table:style-name="ta1"><table:table-row><table:table-cell><text:p>a</text:p></table:table-cell></table:table-row></table:table><table:table table:name="Hid &amp; den" table:style-name="ta2"><table:table-row><table:table-cell><text:p>b</text:p></table:table-cell></table:table-row></table:table></office:spreadsheet></office:body></office:document-content>"#
        );
        let (html, log) = convert(Format::Ods, &content, &[], MAX_EXPANDED_CELLS);
        assert!(html.contains("<h2>Hid &amp; den</h2>") && html.contains("<p>b</p>"));
        assert_eq!(
            log,
            [
                "odf: giving 1 table:table with table:display=\"false\" (hidden); its text is in the output",
            ]
        );
    }
}
