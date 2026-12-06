//! The OPC package: the parts of the ZIP archive and the relationship
//! lookups.

use std::collections::{BTreeMap, HashMap};

use omnidoc_xml::unmarshal::{attr_str, kids, root};
use omnidoc_zip::path;
use omnidoc_zip::Archive;

use crate::{Error, Relationship};

/// The cap on one part, against a zip bomb; a part over it is absent.
const MAX_PART_SIZE: usize = 256 << 20;

/// The cap on the bytes of all the parts of one bulk read (the media);
/// the parts after it are absent.
const MAX_TOTAL_PART_BYTES: usize = 512 << 20;

pub(crate) struct Package<'a> {
    zip: Archive<'a>,
    /// Part name (no leading `/`) to the index of its entry; a later entry
    /// with the same name wins.
    files: HashMap<Vec<u8>, usize>,
}

fn clean_part(name: &[u8]) -> &[u8] {
    name.strip_prefix(b"/").unwrap_or(name)
}

/// The elements joined and cleaned, with no leading `/`.
fn join_part(elems: &[&str]) -> String {
    let joined = path::join(elems);
    joined.strip_prefix('/').unwrap_or(&joined).to_string()
}

/// A part name as a directory (with its `/`) and a base name.
fn split_part(name: &str) -> (&str, &str) {
    match name.rfind('/') {
        Some(i) => (&name[..=i], &name[i + 1..]),
        None => ("", name),
    }
}

/// The part that an internal target names. A target that starts with `/`
/// is from the root of the package; another target is from the directory
/// of the source part.
fn resolve_target(dir: &str, target: &str) -> String {
    if target.starts_with('/') {
        join_part(&[target])
    } else {
        join_part(&[dir, target])
    }
}

impl<'a> Package<'a> {
    pub(crate) fn open(data: &'a [u8]) -> Result<Package<'a>, Error> {
        let zip = Archive::new(data).map_err(Error::NotZip)?;
        let mut files = HashMap::with_capacity(zip.files.len());
        for (i, f) in zip.files.iter().enumerate() {
            files.insert(clean_part(&f.name).to_vec(), i);
        }
        if !files.contains_key(b"[Content_Types].xml".as_slice()) {
            return Err(Error::NoContentTypes);
        }
        Ok(Package { zip, files })
    }

    pub(crate) fn has(&self, name: &str) -> bool {
        self.files.contains_key(clean_part(name.as_bytes()))
    }

    /// The bytes of a part; `None` when it is absent, cannot be read, or is
    /// over the cap.
    pub(crate) fn part(&self, name: &str) -> Option<Vec<u8>> {
        let &i = self.files.get(clean_part(name.as_bytes()))?;
        let data = self
            .zip
            .read(&self.zip.files[i], MAX_PART_SIZE as u64 + 1)
            .ok()?;
        (data.len() <= MAX_PART_SIZE).then_some(data)
    }

    /// Every part under a name prefix, in name order, up to the total cap.
    pub(crate) fn parts_with_prefix(&self, prefix: &str) -> BTreeMap<String, Vec<u8>> {
        let mut names: Vec<&Vec<u8>> = self
            .files
            .keys()
            .filter(|n| n.starts_with(prefix.as_bytes()))
            .collect();
        names.sort();
        let mut out = BTreeMap::new();
        let mut total = 0usize;
        for name in names {
            let name = String::from_utf8_lossy(name).into_owned();
            let Some(data) = self.part(&name) else {
                continue;
            };
            if total + data.len() > MAX_TOTAL_PART_BYTES {
                break;
            }
            total += data.len();
            out.insert(name, data);
        }
        out
    }

    /// The directory of a part and its relationship elements: (Id, Type,
    /// Target, TargetMode), an absent attribute as ""; `None` when the
    /// relationship part is absent or does not parse.
    fn rels_elements(&self, part_name: &str) -> Option<(String, Vec<[String; 4]>)> {
        let part_name = clean_part(part_name.as_bytes());
        let part_name = String::from_utf8_lossy(part_name).into_owned();
        let (dir, base) = split_part(&part_name);
        let rels_name = join_part(&[dir, "_rels", &format!("{base}.rels")]);
        let doc = root(&self.part(&rels_name)?).ok()?;
        let rels = kids(&doc, "Relationship")
            .map(|r| {
                [
                    attr_str(r, "Id"),
                    attr_str(r, "Type"),
                    attr_str(r, "Target"),
                    attr_str(r, "TargetMode"),
                ]
            })
            .collect();
        Some((dir.to_string(), rels))
    }

    /// The main document part: the officeDocument target of the package
    /// relationships when it exists, else `word/document.xml`.
    pub(crate) fn main_document_part(&self) -> Result<String, Error> {
        const OFFICE_DOC: &str =
            "http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument";
        if let Some(doc) = self.part("_rels/.rels").and_then(|d| root(&d).ok()) {
            for r in kids(&doc, "Relationship") {
                if attr_str(r, "Type") == OFFICE_DOC {
                    let target = attr_str(r, "Target");
                    let name = target.strip_prefix('/').unwrap_or(&target);
                    let name = String::from_utf8_lossy(clean_part(name.as_bytes())).into_owned();
                    if self.has(&name) {
                        return Ok(name);
                    }
                }
            }
        }
        if self.has("word/document.xml") {
            return Ok("word/document.xml".into());
        }
        Err(Error::MissingPart("word/document.xml".into()))
    }

    /// The target part of the first relationship of a type from a part, or
    /// "".
    pub(crate) fn rel_by_type(&self, part_name: &str, kind: &str) -> String {
        let Some((dir, rels)) = self.rels_elements(part_name) else {
            return String::new();
        };
        rels.iter()
            .find(|r| r[1] == kind)
            .map(|r| resolve_target(&dir, &r[2]))
            .unwrap_or_default()
    }

    /// The target part of the first relationship of a type from `main`, or
    /// `fallback` when there is none.
    pub(crate) fn part_by_type(&self, main: &str, kind: &str, fallback: &str) -> String {
        let name = self.rel_by_type(main, kind);
        if name.is_empty() {
            fallback.to_string()
        } else {
            name
        }
    }

    /// Each relationship of a part by id (a later one with the same id
    /// wins), internal targets as part names.
    pub(crate) fn all_rels(&self, part_name: &str) -> BTreeMap<String, Relationship> {
        let Some((dir, rels)) = self.rels_elements(part_name) else {
            return BTreeMap::new();
        };
        let mut out = BTreeMap::new();
        for [id, kind, target, mode] in rels {
            let external = mode == "External";
            let target = if external {
                target
            } else {
                resolve_target(&dir, &target)
            };
            out.insert(
                id.clone(),
                Relationship {
                    id,
                    target,
                    external,
                    kind,
                },
            );
        }
        out
    }
}
