//! An existing package opened for changes.
//!
//! The editor reads the package with the read mode `keep_unknown`, and keeps
//! that model as read. A save renders each part from the current model and
//! from the model as read, and compares the bytes: a part that renders the
//! same keeps its stored bytes (its ZIP entry is copied, not decompressed).
//! A part that the model does not read (document properties, custom XML, a
//! glossary) is copied as stored. The relationships of each part that the
//! model reads (the main part, a header, a footer, the notes, the comments)
//! are in the model, and their parts are compared as the others. A part
//! that changed is written from the model with the markup that the model
//! keeps ([`crate::Kept`]); each thing that it still loses is a WARN line.
//! `[Content_Types].xml` changes only when a part is added or removed.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;

use omnidoc_xml::escape;
use omnidoc_xml::unmarshal::{attr_str, kids, root};
use omnidoc_zip::{path, Archive, Writer};

use crate::keep;
use crate::package::Package;
use crate::write::{
    self, rels_part_name, REL_COMMENTS, REL_ENDNOTES, REL_FOOTER, REL_FOOTNOTES, REL_HEADER,
};
use crate::{Block, Document, Error, ReadOptions, SectionProps};

const CONTENT_TYPES: &str = "[Content_Types].xml";

/// The cap on the content types part, as on each part that the reader reads.
const MAX_CONTENT_TYPES: u64 = 256 << 20;

/// An existing package opened for changes: `save` keeps each part whose
/// rendering did not change, and keeps unknown XML.
pub struct Editor {
    /// The package as it was read.
    data: Vec<u8>,
    /// The name of the main part.
    main: String,
    /// The model as read (with the unknown elements).
    original: Document,
    current: Document,
}

/// The name of a ZIP entry as a part name: no leading `/`.
fn part_name(name: &[u8]) -> String {
    let name = name.strip_prefix(b"/").unwrap_or(name);
    String::from_utf8_lossy(name).into_owned()
}

impl Editor {
    /// Opens a .docx package; the model keeps the elements that it does not
    /// read ([`ReadOptions::keep_unknown`]).
    pub fn open(data: &[u8]) -> Result<Editor, Error> {
        let pkg = Package::open(data)?;
        let original = crate::parse::parse_package(&pkg, ReadOptions { keep_unknown: true })?;
        let main = pkg.main_document_part()?;
        Ok(Editor {
            data: data.to_vec(),
            main,
            current: original.clone(),
            original,
        })
    }

    /// The current model.
    pub fn document(&self) -> &Document {
        &self.current
    }

    /// Replaces the model.
    pub fn set_document(&mut self, document: Document) {
        self.current = document;
    }

    /// The package with the current model. Each part whose rendering did
    /// not change keeps its stored bytes; each part that the model does not
    /// read is kept; a part that the model no longer has is removed with
    /// its relationships part and its content type.
    pub fn save(&self) -> Result<Vec<u8>, Error> {
        let (current, companions) = self.prepared();
        let (old, _) = self.rendered(&self.original)?;
        let (new, notes) = self.rendered(&current)?;
        let old_map: HashMap<&str, &[u8]> = old
            .iter()
            .map(|(n, d)| (n.as_str(), d.as_slice()))
            .collect();
        let new_map: HashMap<&str, &[u8]> = new
            .iter()
            .map(|(n, d)| (n.as_str(), d.as_slice()))
            .collect();
        let names = |m: &HashMap<&str, &[u8]>| -> BTreeSet<String> {
            m.keys()
                .filter(|n| **n != CONTENT_TYPES)
                .map(|n| n.to_string())
                .collect()
        };
        let (old_names, new_names) = (names(&old_map), names(&new_map));
        let added: Vec<&String> = new_names.difference(&old_names).collect();
        let mut removed: BTreeSet<String> = old_names.difference(&new_names).cloned().collect();
        removed.extend(companions);
        // The relationships of a removed part (a header with an image) go
        // with it.
        let removed_rels: Vec<String> = removed.iter().map(|n| rels_part_name(n)).collect();
        removed.extend(removed_rels);

        let zip = Archive::new(&self.data).map_err(Error::NotZip)?;
        // The entry that the reader read for each name: the last one.
        let mut read_entry = HashMap::new();
        for (i, f) in zip.files.iter().enumerate() {
            read_entry.insert(part_name(&f.name), i);
        }
        let mut w = Writer::new();
        for (i, f) in zip.files.iter().enumerate() {
            let name = part_name(&f.name);
            if read_entry.get(&name) != Some(&i) || removed.contains(&name) {
                continue;
            }
            let replacement = if name == CONTENT_TYPES {
                if added.is_empty() && removed.is_empty() {
                    None
                } else {
                    let source = zip.read(f, MAX_CONTENT_TYPES).map_err(Error::NotZip)?;
                    let rendered = new_map.get(CONTENT_TYPES).copied().unwrap_or_default();
                    Some(content_types(&source, rendered, &added, &removed)?)
                }
            } else {
                match new_map.get(name.as_str()) {
                    Some(data) if old_map.get(name.as_str()) != Some(data) => {
                        warn_lost(&name, &notes);
                        Some(data.to_vec())
                    }
                    _ => None,
                }
            };
            match replacement {
                Some(data) => w
                    .add_deflated(&f.name, &data, f.modified_time, f.modified_date)
                    .map_err(Error::TooLarge)?,
                None => {
                    let raw = zip.raw(f).map_err(Error::NotZip)?;
                    w.copy(f, raw).map_err(Error::TooLarge)?;
                }
            }
        }
        let (time, date) = omnidoc_zip::dos_time(2000, 1, 1, 0, 0, 0);
        for (name, data) in &new {
            let unchanged = old_map.get(name.as_str()) == Some(&data.as_slice());
            if name == CONTENT_TYPES || read_entry.contains_key(name) || unchanged {
                continue;
            }
            w.add_deflated(name.as_bytes(), data, time, date)
                .map_err(Error::TooLarge)?;
        }
        w.finish().map_err(Error::TooLarge)
    }

    /// The parts of a model as the writer gives them, and what each part
    /// that it writes from the model loses. The writer names each part as
    /// the relationships of the model do, so these are the names of this
    /// package.
    fn rendered(&self, doc: &Document) -> Result<write::Noted, Error> {
        write::parts_noted(doc, &self.main)
    }

    /// The current model with the main relationships of the parts that it
    /// removed taken away: the headers and footers (and the section
    /// references to them), the notes and the comments. With it, the names
    /// of the parts that go with removed comments (`commentsExtended`,
    /// `commentsIds`, `commentsExtensible`): the model does not read them,
    /// and they describe comments that are no longer there.
    fn prepared(&self) -> (Cow<'_, Document>, Vec<String>) {
        let gone: BTreeSet<&String> = (self.original.headers.keys())
            .filter(|id| !self.current.headers.contains_key(*id))
            .chain(
                self.original
                    .footers
                    .keys()
                    .filter(|id| !self.current.footers.contains_key(*id)),
            )
            .collect();
        let (old, new) = (&self.original, &self.current);
        let has_comments = |d: &Document| d.comments.as_ref().is_some_and(|c| !c.is_empty());
        let mut gone_kinds: Vec<&str> = Vec::new();
        if old.footnotes.is_some() && new.footnotes.is_none() {
            gone_kinds.push(REL_FOOTNOTES);
        }
        if old.endnotes.is_some() && new.endnotes.is_none() {
            gone_kinds.push(REL_ENDNOTES);
        }
        if has_comments(old) && !has_comments(new) {
            gone_kinds.extend([REL_COMMENTS].iter().chain(COMMENT_COMPANIONS));
        }
        if gone.is_empty() && gone_kinds.is_empty() {
            return (Cow::Borrowed(&self.current), Vec::new());
        }
        let companions = (self.current.rels.values())
            .filter(|r| !r.external && COMMENT_COMPANIONS.contains(&r.kind.as_str()))
            .filter(|r| gone_kinds.contains(&r.kind.as_str()))
            .map(|r| r.target.clone())
            .collect();
        let mut doc = self.current.clone();
        doc.rels.retain(|id, rel| {
            let part = gone.contains(id) && (rel.kind == REL_HEADER || rel.kind == REL_FOOTER);
            !part && !gone_kinds.contains(&rel.kind.as_str())
        });
        let clear = |s: &mut SectionProps| {
            if gone.contains(&s.header_ref_default) {
                s.header_ref_default.clear();
            }
            if gone.contains(&s.footer_ref_default) {
                s.footer_ref_default.clear();
            }
            // The kept references of the other types.
            if let Some(k) = s.kept.as_deref_mut() {
                k.props.retain(|xml| {
                    let reference = matches!(
                        keep::child_key(xml).split(' ').next(),
                        Some("headerReference" | "footerReference")
                    );
                    !(reference && keep::attr_value(xml, "id").is_some_and(|id| gone.contains(&id)))
                });
            }
        };
        clear(&mut doc.section);
        doc.sections.iter_mut().for_each(clear);
        for b in &mut doc.body {
            if let Block::Paragraph(p) = b {
                if let Some(s) = p.props.sect_pr.as_deref_mut() {
                    clear(s);
                }
            }
        }
        (Cow::Owned(doc), companions)
    }
}

/// The relationship types of the parts that Word writes next to the
/// comments part, about the same comments.
const COMMENT_COMPANIONS: &[&str] = &[
    "http://schemas.microsoft.com/office/2011/relationships/commentsExtended",
    "http://schemas.microsoft.com/office/2016/09/relationships/commentsIds",
    "http://schemas.microsoft.com/office/2018/08/relationships/commentsExtensible",
];

/// Tells what the part `name`, written again from the model, loses of its
/// source: one line for each note of the writer.
fn warn_lost(name: &str, notes: &[(String, String)]) {
    for (_, note) in notes.iter().filter(|(n, _)| n == name) {
        tracing::warn!("docx editor: {name} is written from the model and loses {note}");
    }
}

/// The content types of the package: those of `source`, without the
/// overrides of the `removed` parts, and with those of the `added` parts
/// from `rendered` (an override, or the default of the extension).
fn content_types(
    source: &[u8],
    rendered: &[u8],
    added: &[&String],
    removed: &BTreeSet<String>,
) -> Result<Vec<u8>, Error> {
    let malformed = |source| Error::MalformedXml {
        context: CONTENT_TYPES.into(),
        source,
    };
    let src = root(source).map_err(malformed)?;
    let mut defaults: Vec<(String, String)> = kids(&src, "Default")
        .map(|e| (attr_str(e, "Extension"), attr_str(e, "ContentType")))
        .collect();
    // OPC part names compare without ASCII case.
    let same = |a: &str, b: &str| part_name(a.as_bytes()).eq_ignore_ascii_case(b);
    let mut overrides: Vec<(String, String)> = kids(&src, "Override")
        .map(|e| (attr_str(e, "PartName"), attr_str(e, "ContentType")))
        .filter(|(part, _)| !removed.iter().any(|r| same(part, r)))
        .collect();
    let new = root(rendered).map_err(malformed)?;
    let new_overrides: BTreeMap<String, String> = kids(&new, "Override")
        .map(|e| {
            (
                part_name(attr_str(e, "PartName").as_bytes()),
                attr_str(e, "ContentType"),
            )
        })
        .collect();
    let new_defaults: BTreeMap<String, String> = kids(&new, "Default")
        .map(|e| {
            (
                attr_str(e, "Extension").to_lowercase(),
                attr_str(e, "ContentType"),
            )
        })
        .collect();
    for name in added {
        if let Some(ct) = new_overrides.get(name.as_str()) {
            let has = overrides.iter().any(|(p, _)| same(p, name));
            if !has {
                overrides.push((format!("/{name}"), ct.clone()));
            }
            continue;
        }
        let ext = path::ext(name).trim_start_matches('.').to_lowercase();
        let known = defaults.iter().any(|(e, _)| e.to_lowercase() == ext);
        if let (false, Some(ct)) = (known, new_defaults.get(&ext)) {
            defaults.push((ext, ct.clone()));
        }
    }
    let mut sb = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">",
    );
    for (ext, ct) in &defaults {
        let _ = write!(
            sb,
            "<Default Extension=\"{}\" ContentType=\"{}\"/>",
            escape::attr(ext),
            escape::attr(ct)
        );
    }
    for (part, ct) in &overrides {
        let _ = write!(
            sb,
            "<Override PartName=\"{}\" ContentType=\"{}\"/>",
            escape::attr(part),
            escape::attr(ct)
        );
    }
    sb.push_str("</Types>");
    Ok(sb.into_bytes())
}
