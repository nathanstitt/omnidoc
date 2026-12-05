//! The structure of the box tree as an EPUB 3 book. Port of Go
//! `pkg/internal/epubwrite` and `epubwrite_backend.go`.
//!
//! The document is cut into chapters at each `h1` (the content before the
//! first is an untitled chapter), with a `nav.xhtml` table of contents. Each
//! chapter is written by the HTML writer in its XHTML form. An image that
//! the resource loader fetches is an item of the book; a `data:` image
//! stays inline.

use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt::Write as _;
use std::io::Write;

use omnidoc_layout_css::{BoxNode, DisplayKind};
use omnidoc_resource::ResourceLoader;

use super::boxwalk::{
    collapse_spaces, collect_runs, has_inline_content, is_block_container, is_list_container,
    InlineState,
};
use super::html;
use super::imageconv::{decode_config, transcode_to_png};
use crate::{Document, Error, Logf};

/// Go `EPUBOptions`.
#[derive(Clone, Default)]
pub struct EpubOptions {
    /// The `dc:title` of the book; when empty, the text of the first `h1`
    /// that has text, else "Document".
    pub title: String,
    /// Receives the notes of what the format cannot hold.
    pub logf: Option<Logf>,
}

impl Document {
    /// Go `WriteEPUB`: the structure of the document as an EPUB 3 book, a
    /// chapter for each `h1`.
    pub fn write_epub(&self, out: &mut dyn Write, opts: &EpubOptions) -> Result<(), Error> {
        let root = self.structure_root("WriteEPUB")?;
        let log = |m: &str| {
            if let Some(f) = &opts.logf {
                f(m);
            }
        };
        let w = Writer {
            loader: self.source_loader(),
            log: &log,
            media: RefCell::default(),
        };
        let mut blocks = Vec::new();
        collect_blocks(root, &mut blocks);
        let mut chapters = split_chapters(&blocks);
        if chapters.is_empty() {
            chapters.push(Chapter::default());
        }
        let mut title = opts.title.clone();
        for (i, ch) in chapters.iter_mut().enumerate() {
            let t = ch.heading.map(heading_text).unwrap_or_default();
            if t.is_empty() {
                ch.title = format!("Chapter {}", i + 1);
            } else {
                if title.is_empty() {
                    title.clone_from(&t);
                }
                ch.title = t;
            }
        }
        if title.is_empty() {
            title = "Document".into();
        }
        let image_src = |src: &str| w.image_src(src);
        let bodies: Vec<String> = chapters
            .iter()
            .map(|ch| {
                // A container of the blocks of the chapter, as Go makes.
                let container = BoxNode {
                    children: ch.blocks.iter().map(|b| (*b).clone()).collect(),
                    ..BoxNode::default()
                };
                let body = html::write(
                    &container,
                    &html::Options {
                        fragment: true,
                        xhtml: true,
                        image_src: &image_src,
                        log: &log,
                    },
                );
                // XML has no form for some characters (rule xml-chars).
                body.trim_end_matches('\n')
                    .chars()
                    .filter(|&c| is_xml_char(c))
                    .collect()
            })
            .collect();
        let err = |e: String| Error::other(format!("omnidoc: write epub: epubwrite: {e}"));
        let data = w.assemble(&title, &chapters, &bodies).map_err(err)?;
        out.write_all(&data).map_err(|e| err(e.to_string()))
    }
}

/// Go `chapter`: the heading (none for the untitled first chapter) and
/// the blocks.
#[derive(Default)]
struct Chapter<'a> {
    heading: Option<&'a BoxNode>,
    title: String,
    blocks: Vec<&'a BoxNode>,
}

/// Go `collectBlocks`: the blocks of the tree in order, through the
/// wrappers, as the structure writers walk them.
fn collect_blocks<'a>(b: &'a BoxNode, out: &mut Vec<&'a BoxNode>) {
    let whole = (1..=6).contains(&b.heading_lvl)
        || matches!(b.sem_tag, "blockquote" | "pre" | "hr")
        || b.display == DisplayKind::Table
        || is_list_container(b)
        || b.display == DisplayKind::ListItem
        || (is_block_container(b) && has_inline_content(b));
    if whole {
        out.push(b);
        return;
    }
    for c in &b.children {
        collect_blocks(c, out);
    }
}

/// Go `splitChapters`: a chapter starts at each `h1`; the blocks before
/// the first are an untitled chapter.
fn split_chapters<'a>(blocks: &[&'a BoxNode]) -> Vec<Chapter<'a>> {
    let mut out: Vec<Chapter> = Vec::new();
    for &b in blocks {
        if b.heading_lvl == 1 {
            out.push(Chapter {
                heading: Some(b),
                title: String::new(),
                blocks: vec![b],
            });
            continue;
        }
        if out.is_empty() {
            out.push(Chapter::default());
        }
        out.last_mut().expect("a chapter").blocks.push(b);
    }
    out
}

/// Go `headingText`: the plain text of a heading.
fn heading_text(h: &BoxNode) -> String {
    let mut runs = Vec::new();
    collect_runs(h, InlineState::default(), &|_| String::new(), &mut runs);
    let text: String = runs.iter().map(|r| r.text.as_str()).collect();
    collapse_spaces(&text)
}

/// A character that XML 1.0 allows. Go writes the others, and a reader
/// cannot read the part (rule xml-chars).
fn is_xml_char(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\r' | '\u{20}'..='\u{D7FF}' | '\u{E000}'..='\u{FFFD}' | '\u{10000}'..)
}

/// Go `escXML`.
fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars().filter(|&c| is_xml_char(c)) {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(c),
        }
    }
    out
}

/// The images of the book: the `href` of each fetched `src`, and the
/// parts (href, media type, data).
#[derive(Default)]
struct Media {
    by_src: HashMap<String, String>,
    parts: Vec<(String, &'static str, Vec<u8>)>,
}

struct Writer<'a> {
    loader: Option<&'a dyn ResourceLoader>,
    log: &'a dyn Fn(&str),
    media: RefCell<Media>,
}

const XML_DECL: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n";

impl Writer<'_> {
    /// Go `imageSrc`: a `data:` URL stays inline; another reference is
    /// fetched and embedded once, and the result is its `href`. A reference
    /// that cannot be embedded is kept (logged).
    fn image_src(&self, src: &str) -> String {
        if src.starts_with("data:") {
            return src.into();
        }
        if let Some(href) = self.media.borrow().by_src.get(src) {
            return href.clone();
        }
        let q = omnidoc_gostd::quote;
        let keep = |msg: String| {
            (self.log)(&format!(
                "epubwrite: {msg}; keeping the reference (it will not resolve inside the container)"
            ));
            src.to_string()
        };
        let Some(loader) = self.loader else {
            return keep(format!("no resource loader to fetch image {}", q(src)));
        };
        let data = match loader.load(src) {
            Ok(r) => r.data,
            Err(e) => return keep(format!("fetching image {}: {e}", q(src))),
        };
        let cfg = match decode_config(&data) {
            Ok(cfg) => cfg,
            Err(e) => return keep(format!("decoding image {}: {e}", q(src))),
        };
        let (ext, mt, data) = match cfg.format {
            "png" => ("png", "image/png", data),
            "jpeg" => ("jpeg", "image/jpeg", data),
            "gif" => ("gif", "image/gif", data),
            format => match transcode_to_png(&data) {
                Ok((png, _)) => ("png", "image/png", png),
                Err(_) => {
                    return keep(format!(
                        "image {} has unsupported format {}",
                        q(src),
                        q(format)
                    ))
                }
            },
        };
        let mut m = self.media.borrow_mut();
        let href = format!("images/img{}.{ext}", m.parts.len() + 1);
        m.parts.push((href.clone(), mt, data));
        m.by_src.insert(src.into(), href.clone());
        href
    }

    /// Go `assemble`: the `mimetype` entry first and stored, then the parts
    /// in a fixed order with fixed times.
    fn assemble(
        &self,
        title: &str,
        chapters: &[Chapter],
        bodies: &[String],
    ) -> Result<Vec<u8>, String> {
        let media = self.media.borrow();
        let mut parts: Vec<(String, String)> = vec![(
            "META-INF/container.xml".into(),
            format!("{XML_DECL}<container version=\"1.0\" xmlns=\"urn:oasis:names:tc:opendocument:xmlns:container\">\n<rootfiles><rootfile full-path=\"OEBPS/content.opf\" media-type=\"application/oebps-package+xml\"/></rootfiles>\n</container>\n"),
        )];
        let mut opf = format!(
            "{XML_DECL}<package xmlns=\"http://www.idpf.org/2007/opf\" version=\"3.0\" unique-identifier=\"pub-id\">\n<metadata xmlns:dc=\"http://purl.org/dc/elements/1.1/\">\n<dc:identifier id=\"pub-id\">urn:omnidoc:generated</dc:identifier>\n<dc:title>{}</dc:title>\n<dc:language>en</dc:language>\n<meta property=\"dcterms:modified\">2000-01-01T00:00:00Z</meta>\n</metadata>\n<manifest>\n<item id=\"nav\" href=\"nav.xhtml\" media-type=\"application/xhtml+xml\" properties=\"nav\"/>\n",
            esc(title)
        );
        for i in 1..=chapters.len() {
            let _ = writeln!(opf, "<item id=\"chap{i}\" href=\"chap{i}.xhtml\" media-type=\"application/xhtml+xml\"/>");
        }
        for (i, (href, mt, _)) in media.parts.iter().enumerate() {
            let _ = writeln!(
                opf,
                "<item id=\"img{}\" href=\"{href}\" media-type=\"{mt}\"/>",
                i + 1
            );
        }
        opf.push_str("</manifest>\n<spine>\n");
        for i in 1..=chapters.len() {
            let _ = writeln!(opf, "<itemref idref=\"chap{i}\"/>");
        }
        opf.push_str("</spine>\n</package>\n");
        parts.push(("OEBPS/content.opf".into(), opf));

        let mut nav = format!(
            "{XML_DECL}<!DOCTYPE html>\n<html xmlns=\"http://www.w3.org/1999/xhtml\" xmlns:epub=\"http://www.idpf.org/2007/ops\">\n<head><title>{}</title></head>\n<body><nav epub:type=\"toc\"><ol>\n",
            esc(title)
        );
        for (i, ch) in chapters.iter().enumerate() {
            let _ = writeln!(
                nav,
                "<li><a href=\"chap{}.xhtml\">{}</a></li>",
                i + 1,
                esc(&ch.title)
            );
        }
        nav.push_str("</ol></nav></body>\n</html>\n");
        parts.push(("OEBPS/nav.xhtml".into(), nav));

        for (i, (ch, body)) in chapters.iter().zip(bodies).enumerate() {
            let mut doc = format!(
                "{XML_DECL}<!DOCTYPE html>\n<html xmlns=\"http://www.w3.org/1999/xhtml\">\n<head><title>{}</title></head>\n<body>\n",
                esc(&ch.title)
            );
            if !body.is_empty() {
                doc.push_str(body);
                doc.push('\n');
            }
            doc.push_str("</body>\n</html>\n");
            parts.push((format!("OEBPS/chap{}.xhtml", i + 1), doc));
        }

        let (time, date) = omnidoc_zip::dos_time(2000, 1, 1, 0, 0, 0);
        let mut zw = omnidoc_zip::Writer::new();
        let e = |e: omnidoc_zip::Error| e.to_string();
        zw.add_stored(b"mimetype", b"application/epub+zip", time, date)
            .map_err(e)?;
        for (name, data) in &parts {
            zw.add_deflated(name.as_bytes(), data.as_bytes(), time, date)
                .map_err(e)?;
        }
        for (href, _, data) in &media.parts {
            zw.add_deflated(format!("OEBPS/{href}").as_bytes(), data, time, date)
                .map_err(e)?;
        }
        zw.finish().map_err(e)
    }
}
