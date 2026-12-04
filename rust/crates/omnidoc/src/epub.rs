//! The EPUB reader (Go `pkg/internal/epub`) and the EPUB frontend (Go
//! `epub_frontend.go`). The reader opens the container, follows
//! `META-INF/container.xml` to the package document, and takes the body
//! markup of the spine documents in reading order with their stylesheets.
//! The content is XHTML, so the HTML pipeline lays it out. The NCX is not
//! read (the spine gives the same order). The cover image of the manifest
//! is found by the EPUB 3 and the EPUB 2 conventions. A book with
//! `META-INF/encryption.xml` (DRM) is refused.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use omnidoc_gostd::path;
use omnidoc_resource::{LoadError, Resource, ResourceLoader};
use omnidoc_xml::unmarshal::{attr_str, chardata, kids2};
use regex::bytes::Regex;

use crate::frontends::escape_into;

/// The cap on one decompressed part.
const MAX_PART_SIZE: usize = 256 << 20;

/// The cap on the decompressed bytes of all the parts of a book.
const MAX_TOTAL_PART_BYTES: usize = 512 << 20;

/// The errors of the reader (Go `ErrNotEPUB` with its detail, and
/// `ErrEncrypted`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EpubError {
    NotEpub(String),
    Encrypted,
}

impl std::fmt::Display for EpubError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            EpubError::NotEpub(d) => write!(f, "epub: not an epub file: {d}"),
            EpubError::Encrypted => {
                f.write_str("epub: encrypted (DRM-protected) books are not supported")
            }
        }
    }
}

impl std::error::Error for EpubError {}

/// A parsed book. Chapter markup is bytes: Go keeps the bytes of a part as
/// they are, valid UTF-8 or not.
#[derive(Debug, Clone, Default)]
pub struct Book {
    /// The first `dc:title` of the package, trimmed, or "".
    pub title: String,
    /// The body markup of each spine document, in reading order.
    pub chapters: Vec<Vec<u8>>,
    /// The `href` of each `<link rel=stylesheet>` of the chapters, with no
    /// fragment or query, each once, in the order of first use.
    pub stylesheet_refs: Vec<Vec<u8>>,
    /// The content of each `<style>` block of the chapters, in order.
    pub inline_css: Vec<Vec<u8>>,
    /// The `href` of the cover image in the manifest (relative to the
    /// directory of the package document), or "". It is kept when the
    /// part is missing.
    pub cover_href: String,
    /// The media type of the cover item, or "".
    pub cover_media_type: String,
    /// The cover is also in the reading order: a spine document, or an
    /// image that a spine document refers to.
    pub cover_in_spine: bool,
    parts: HashMap<Vec<u8>, Vec<u8>>,
    content_dir: String,
}

impl Book {
    /// Go `OpenBytes`.
    pub fn open_bytes(data: &[u8]) -> Result<Book, EpubError> {
        Self::open_with_budget(data, MAX_TOTAL_PART_BYTES)
    }

    /// `open_bytes` with another cap on the total part bytes (Go
    /// `totalPartBudget`, which only a test lowers).
    #[doc(hidden)]
    pub fn open_with_budget(data: &[u8], budget: usize) -> Result<Book, EpubError> {
        let zr = omnidoc_zip::Archive::new(data).map_err(|e| EpubError::NotEpub(e.to_string()))?;
        // Each part is read into memory, so the total is capped as well as
        // each part: many parts just under the part cap would multiply.
        // A part past a cap is left out, so the book loses an image or a
        // chapter; a lost container.xml still gives an error below.
        let mut parts = HashMap::new();
        let mut total = 0;
        for f in &zr.files {
            let Ok(b) = zr.read(f, MAX_PART_SIZE as u64 + 1) else {
                continue;
            };
            if b.len() > MAX_PART_SIZE || total + b.len() > budget {
                continue;
            }
            total += b.len();
            let name = f.name.strip_prefix(b"/").unwrap_or(&f.name).to_vec();
            parts.insert(name, b);
        }
        if !parts.contains_key(&b"META-INF/container.xml"[..]) {
            return Err(EpubError::NotEpub("missing META-INF/container.xml".into()));
        }
        if parts.contains_key(&b"META-INF/encryption.xml"[..]) {
            return Err(EpubError::Encrypted);
        }
        parse_book(parts)
    }

    /// The bytes of a reference of a chapter (an image, a font, a linked
    /// stylesheet), relative to the directory of the package document,
    /// with no fragment or query.
    pub fn resource(&self, reference: &str) -> Option<&[u8]> {
        let reference = strip_fragment(reference);
        if reference.is_empty() {
            return None;
        }
        let name = path::join(&[&self.content_dir, reference]);
        if let Some(data) = self.parts.get(name.as_bytes()) {
            return Some(data);
        }
        // A part name from the root, or already absolute.
        let clean = path::clean(reference);
        self.parts
            .get(clean.strip_prefix('/').unwrap_or(&clean).as_bytes())
            .map(Vec::as_slice)
    }
}

/// The text before the first `#` or `?`.
fn strip_fragment(s: &str) -> &str {
    s.find(['#', '?']).map_or(s, |i| &s[..i])
}

fn strip_fragment_bytes(s: &[u8]) -> &[u8] {
    s.iter()
        .position(|&b| b == b'#' || b == b'?')
        .map_or(s, |i| &s[..i])
}

/// A manifest item.
struct Item {
    id: String,
    href: String,
    media_type: String,
    properties: String,
}

/// Go `parseBook`: container.xml, the package document, the spine.
fn parse_book(parts: HashMap<Vec<u8>, Vec<u8>>) -> Result<Book, EpubError> {
    let not_epub = |d: String| EpubError::NotEpub(d);
    let malformed = || not_epub("malformed container.xml".into());
    let container = omnidoc_xml::unmarshal::root(&parts[&b"META-INF/container.xml"[..]])
        .map_err(|_| malformed())?;
    let first = kids2(&container, "rootfiles", "rootfile")
        .next()
        .ok_or_else(malformed)?;
    let full_path = attr_str(first, "full-path");
    let opf_name = full_path.strip_prefix('/').unwrap_or(&full_path);
    let opf_data = parts
        .get(opf_name.as_bytes())
        .ok_or_else(|| not_epub(format!("missing package document {opf_name}")))?;
    let opf = omnidoc_xml::unmarshal::root(opf_data)
        .map_err(|e| not_epub(format!("malformed package document: {e}")))?;

    let titles: Vec<String> = kids2(&opf, "metadata", "title").map(chardata).collect();
    let metas: Vec<(String, String)> = kids2(&opf, "metadata", "meta")
        .map(|m| (attr_str(m, "name"), attr_str(m, "content")))
        .collect();
    let items: Vec<Item> = kids2(&opf, "manifest", "item")
        .map(|i| Item {
            id: attr_str(i, "id"),
            href: attr_str(i, "href"),
            media_type: attr_str(i, "media-type"),
            properties: attr_str(i, "properties"),
        })
        .collect();
    let item_refs: Vec<(String, String)> = kids2(&opf, "spine", "itemref")
        .map(|r| (attr_str(r, "idref"), attr_str(r, "linear")))
        .collect();

    let content_dir = match path::dir(opf_name) {
        d if d == "." => String::new(),
        d => d,
    };
    let mut book = Book {
        title: titles
            .first()
            .map(|t| t.trim().to_string())
            .unwrap_or_default(),
        parts,
        content_dir,
        ..Book::default()
    };

    // A later item with the same id wins, as in the Go map.
    let href_by_id: HashMap<&str, &str> = items
        .iter()
        .map(|i| (i.id.as_str(), i.href.as_str()))
        .collect();

    // The cover item. The EPUB 3 manifest property wins over the EPUB 2
    // `<meta name="cover">`, which a book with only that still uses.
    let cover_id = items
        .iter()
        .find(|i| has_property(&i.properties, "cover-image"))
        .map(|i| i.id.as_str())
        .or_else(|| {
            metas
                .iter()
                .find(|(name, content)| {
                    omnidoc_gostd::equal_fold(name.trim(), "cover") && !content.is_empty()
                })
                .map(|(_, content)| content.as_str())
        })
        .unwrap_or("");
    if !cover_id.is_empty() {
        if let Some(href) = href_by_id.get(cover_id) {
            book.cover_href = href.to_string();
            if let Some(item) = items.iter().find(|i| i.id == cover_id) {
                book.cover_media_type.clone_from(&item.media_type);
            }
        }
        // A cover that is a spine document would show twice if a caller
        // also put it first.
        book.cover_in_spine = item_refs.iter().any(|(idref, _)| idref == cover_id);
    }

    let mut seen_css: HashSet<Vec<u8>> = HashSet::new();
    for (idref, linear) in &item_refs {
        if linear == "no" {
            continue; // content outside the reading order
        }
        let Some(href) = href_by_id.get(idref.as_str()) else {
            continue;
        };
        let Some(data) = book.resource(href) else {
            continue;
        };
        let chapter = extract_chapter(data);
        if !book.cover_href.is_empty()
            && !book.cover_in_spine
            && chapter_references_cover(&chapter.body, href, &book.cover_href)
        {
            book.cover_in_spine = true;
        }
        for link in chapter.links {
            // A stylesheet href is relative to the chapter, and chapters are
            // in the content directory: it resolves like each resource.
            let link = strip_fragment_bytes(&link);
            if link.is_empty() || !seen_css.insert(link.to_vec()) {
                continue;
            }
            book.stylesheet_refs.push(link.to_vec());
        }
        book.inline_css.extend(chapter.styles);
        book.chapters.push(chapter.body);
    }
    if book.chapters.is_empty() {
        return Err(not_epub(
            "the spine references no readable documents".into(),
        ));
    }
    Ok(book)
}

/// A list of EPUB properties (tokens split by white space) has `token`,
/// with ASCII and Unicode case folded.
fn has_property(list: &str, token: &str) -> bool {
    list.split_whitespace()
        .any(|f| omnidoc_gostd::equal_fold(f, token))
}

/// Go regular expressions in `regex::bytes` form: `[^…]` and `.` match any
/// byte (Go matches an invalid byte as U+FFFD), `\s` is the Go set, and
/// `\b` is ASCII. `(?i)` folds as Go does (`k` matches U+212A).
fn go_regex(re: &str) -> Regex {
    Regex::new(re).expect("valid pattern")
}

static SRC_OR_HREF: LazyLock<Regex> = LazyLock::new(|| {
    go_regex(r#"(?is)(?-u:\b)(src|href)[\t\n\f\r ]*=[\t\n\f\r ]*["']((?-u:[^"'])*)["']"#)
});
static BODY_OPEN: LazyLock<Regex> = LazyLock::new(|| go_regex(r"(?is)<body(?-u:[^>])*>"));
static BODY_CLOSE: LazyLock<Regex> = LazyLock::new(|| go_regex(r"(?is)</body[\t\n\f\r ]*>"));
static LINK: LazyLock<Regex> = LazyLock::new(|| go_regex(r"(?is)<link(?-u:[^>])*>"));
static HREF: LazyLock<Regex> =
    LazyLock::new(|| go_regex(r#"(?is)href[\t\n\f\r ]*=[\t\n\f\r ]*["']((?-u:[^"'])+)["']"#));
static REL_STYLE: LazyLock<Regex> =
    LazyLock::new(|| go_regex(r#"(?is)rel[\t\n\f\r ]*=[\t\n\f\r ]*["']?stylesheet"#));
static STYLE: LazyLock<Regex> =
    LazyLock::new(|| go_regex(r"(?is)<style(?-u:[^>])*>((?s-u:.)*?)</style>"));

/// Go `chapterReferencesCover`: a `src` or `href` of the body markup is the
/// cover. The chapter refers relative to itself (`chapter_href`); the cover
/// href is relative to the content directory. The scan does not parse, so
/// it misses a reference that a script makes: then the cover shows twice,
/// which is better than no cover.
fn chapter_references_cover(body: &[u8], chapter_href: &str, cover_href: &str) -> bool {
    let want = path::clean(cover_href).into_bytes();
    let base = path::dir(chapter_href);
    SRC_OR_HREF.captures_iter(body).any(|m| {
        let reference = strip_fragment_bytes(&m[2]);
        !reference.is_empty()
            && (join_bytes(base.as_bytes(), reference) == want
                || path::clean_bytes(reference) == want)
    })
}

/// Go `path.Join` of two elements, on bytes: a reference in markup need not
/// be UTF-8.
fn join_bytes(a: &[u8], b: &[u8]) -> Vec<u8> {
    match (a.is_empty(), b.is_empty()) {
        (true, true) => Vec::new(),
        (true, false) => path::clean_bytes(b),
        (false, true) => path::clean_bytes(a),
        (false, false) => path::clean_bytes(&[a, b"/", b].concat()),
    }
}

/// The parts of a chapter: the body markup, the stylesheet links and the
/// style blocks of its head.
struct Chapter {
    body: Vec<u8>,
    links: Vec<Vec<u8>>,
    styles: Vec<Vec<u8>>,
}

/// Go `extractChapter`: a scan of the tags. The HTML parser later takes the
/// XHTML as it is, so the markup is not written again.
fn extract_chapter(src: &[u8]) -> Chapter {
    let (head, body) = match BODY_OPEN.find(src) {
        Some(open) => {
            let rest = &src[open.end()..];
            let body = BODY_CLOSE
                .find(rest)
                .map_or(rest, |end| &rest[..end.start()]);
            (&src[..open.start()], body)
        }
        // A fragment with no head: all of it is content.
        None => (src, src),
    };
    let links = LINK
        .find_iter(head)
        .filter(|link| REL_STYLE.is_match(link.as_bytes()))
        .filter_map(|link| HREF.captures(link.as_bytes()).map(|m| m[1].to_vec()))
        .collect();
    let styles = STYLE.captures_iter(head).map(|m| m[1].to_vec()).collect();
    Chapter {
        body: body.to_vec(),
        links,
        styles,
    }
}

/// The HTML of a book: Go `OpenEPUBBytes` before the HTML pipeline. The
/// sheet names are not used (the signature of the frontend tests).
#[doc(hidden)]
pub fn epub_html(data: &[u8], _sheets: &[String]) -> Result<Vec<u8>, crate::Error> {
    let book = Book::open_bytes(data).map_err(|e| crate::Error::other(format!("omnidoc: {e}")))?;
    Ok(book_to_html(&book))
}

/// Go `bookToHTML`: the styles in the head, then each chapter in a
/// section that starts a page.
pub fn book_to_html(b: &Book) -> Vec<u8> {
    let mut out = b"<!DOCTYPE html>\n<html>\n<head>\n<meta charset=\"utf-8\">\n".to_vec();
    if !b.title.is_empty() {
        out.extend_from_slice(b"<title>");
        escape_into(&mut out, b.title.as_bytes());
        out.extend_from_slice(b"</title>\n");
    }
    for r in &b.stylesheet_refs {
        out.extend_from_slice(b"<link rel=\"stylesheet\" href=\"");
        escape_into(&mut out, r);
        out.extend_from_slice(b"\">\n");
    }
    for css in &b.inline_css {
        out.extend_from_slice(b"<style>\n");
        out.extend_from_slice(css);
        out.extend_from_slice(b"\n</style>\n");
    }
    out.extend_from_slice(b"</head>\n<body>\n");
    let cover = cover_section(b);
    let has_cover = !cover.is_empty();
    out.extend_from_slice(&cover);
    for (i, chapter) in b.chapters.iter().enumerate() {
        out.extend_from_slice(if i > 0 || has_cover {
            b"<section style=\"break-before: page\">\n"
        } else {
            b"<section>\n"
        });
        out.extend_from_slice(chapter);
        out.extend_from_slice(b"\n</section>\n");
    }
    out.extend_from_slice(b"</body>\n</html>\n");
    out
}

/// Go `coverSection`: the cover image as the first section, or nothing
/// when the book has no cover or shows it in the reading order. Only the
/// width is limited (`max-width: 100%`): the engine has no `vh`, and a
/// cover taller than the page goes on to the next page, which is better
/// than a crop.
fn cover_section(b: &Book) -> Vec<u8> {
    if b.cover_href.is_empty() || b.cover_in_spine {
        return Vec::new();
    }
    let alt = if b.title.is_empty() {
        "Cover".to_string()
    } else {
        format!("{} cover", b.title)
    };
    let mut out =
        b"<section class=\"epub-cover\" style=\"text-align: center\">\n<img src=\"".to_vec();
    escape_into(&mut out, b.cover_href.as_bytes());
    out.extend_from_slice(b"\" alt=\"");
    escape_into(&mut out, alt.as_bytes());
    out.extend_from_slice(b"\" style=\"max-width: 100%\">\n</section>\n");
    out
}

/// The container of a book as the resource loader.
pub(crate) struct EpubLoader(pub(crate) std::sync::Arc<Book>);

impl ResourceLoader for EpubLoader {
    fn load(&self, reference: &str) -> Result<Resource, LoadError> {
        let data = self.0.resource(reference).ok_or_else(|| {
            LoadError::NotFound(format!("epub resource {}", omnidoc_gostd::quote(reference)))
        })?;
        Ok(Resource {
            data: data.to_vec(),
            content_type: content_type(reference).to_string(),
        })
    }
}

/// Go `epubContentType`: the content type of an extension, or "" (the
/// engine sniffs).
fn content_type(reference: &str) -> &'static str {
    match omnidoc_gostd::to_lower(path::ext(reference)).as_str() {
        ".css" => "text/css",
        ".png" => "image/png",
        ".jpg" | ".jpeg" => "image/jpeg",
        ".heic" | ".heif" => "image/heic",
        ".gif" => "image/gif",
        ".svg" => "image/svg+xml",
        _ => "",
    }
}
