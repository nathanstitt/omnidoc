//! The OPC package: the parts of the archive and their relationships.

use std::collections::HashMap;

use crate::dom::Part;
use crate::unmarshal;

/// The limit of one decompressed part.
pub(crate) const MAX_PART_SIZE: u64 = 256 << 20;

pub(crate) const NS_RELATIONSHIPS: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
pub(crate) const NS_RELATIONSHIPS_STRICT: &str =
    "http://purl.oclc.org/ooxml/officeDocument/relationships";

/// A transitional or strict relationships namespace.
pub(crate) fn is_rel_namespace(ns: &str) -> bool {
    ns == NS_RELATIONSHIPS || ns == NS_RELATIONSHIPS_STRICT
}

/// One entry of a `.rels` part.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Relationship {
    pub id: String,
    pub rel_type: String,
    pub target: String,
    pub target_mode: String,
}

impl Relationship {
    pub(crate) fn external(&self) -> bool {
        self.target_mode == "External"
    }
}

pub(crate) struct Package<'a> {
    archive: omnidoc_zip::Archive<'a>,
    /// The cleaned part name and the index of its file. A later file with
    /// the same name replaces an earlier one.
    parts: HashMap<Vec<u8>, usize>,
}

impl<'a> Package<'a> {
    pub(crate) fn new(archive: omnidoc_zip::Archive<'a>) -> Self {
        let mut parts = HashMap::new();
        for (i, f) in archive.files.iter().enumerate() {
            parts.insert(clean_part(&f.name), i);
        }
        Package { archive, parts }
    }

    pub(crate) fn has(&self, name: &str) -> bool {
        self.parts.contains_key(name.as_bytes())
    }

    /// The bytes of a part; `None` when it is absent, cannot be read, or is
    /// over the size limit.
    pub(crate) fn read(&self, name: &str) -> Option<Vec<u8>> {
        let &i = self.parts.get(&clean_part(name.as_bytes()))?;
        let data = self
            .archive
            .read(&self.archive.files[i], MAX_PART_SIZE + 1)
            .ok()?;
        (data.len() as u64 <= MAX_PART_SIZE).then_some(data)
    }

    /// The relationships of a part, in file order. `None` when the `.rels`
    /// part is absent or is not well-formed.
    fn rels_list(&self, part_name: &str) -> Option<(String, Vec<Relationship>)> {
        let clean = String::from_utf8_lossy(&clean_part(part_name.as_bytes())).into_owned();
        let (dir, base) = split_path(&clean);
        let data = self.read(&format!("{dir}_rels/{base}.rels"))?;
        let part = Part::parse(&data).ok()?;
        let root = part.root()?;
        let rels = root
            .children_named("Relationship")
            .map(|r| Relationship {
                id: unmarshal::attr_str(r, "Id"),
                rel_type: unmarshal::attr_str(r, "Type"),
                target: unmarshal::attr_str(r, "Target"),
                target_mode: unmarshal::attr_str(r, "TargetMode"),
            })
            .collect();
        Some((dir.to_string(), rels))
    }

    /// The relationships of a part by id. An internal target
    /// that is not a hyperlink is resolved against the directory of the
    /// part.
    pub(crate) fn rels_of(&self, part_name: &str) -> HashMap<String, Relationship> {
        let Some((dir, rels)) = self.rels_list(part_name) else {
            return HashMap::new();
        };
        let mut out = HashMap::with_capacity(rels.len());
        for mut r in rels {
            if !r.external() && !crate::hyperlinks::is_hyperlink_rel(&r.rel_type) {
                r.target = join_part(&dir, &r.target);
            }
            out.insert(r.id.clone(), r);
        }
        out
    }

    /// The first relationship of the type, its target
    /// resolved against the directory of the part.
    pub(crate) fn first_rel_of_type(
        &self,
        part_name: &str,
        rel_type: &str,
    ) -> Option<Relationship> {
        let (dir, rels) = self.rels_list(part_name)?;
        let mut r = rels.into_iter().find(|r| r.rel_type == rel_type)?;
        r.target = join_part(&dir, &r.target);
        Some(r)
    }
}

/// A slash path split after its last slash: the directory with its slash,
/// and the last element.
fn split_path(p: &str) -> (&str, &str) {
    match p.rfind('/') {
        Some(i) => (&p[..=i], &p[i + 1..]),
        None => ("", p),
    }
}

/// The part name of a target relative to the directory of the source part.
pub(crate) fn join_part(dir: &str, target: &str) -> String {
    let target = target.replace('\\', "/");
    let joined = if target.starts_with('/') || dir.is_empty() {
        target
    } else {
        format!("{dir}/{target}")
    };
    String::from_utf8_lossy(&clean_part(joined.as_bytes())).into_owned()
}

/// A part name: forward slashes, the lexical clean of [`path_clean`], no
/// leading slash.
pub(crate) fn clean_part(name: &[u8]) -> Vec<u8> {
    let slashed: Vec<u8> = name
        .iter()
        .map(|&b| if b == b'\\' { b'/' } else { b })
        .collect();
    let mut clean = path_clean(&slashed);
    if clean.first() == Some(&b'/') {
        clean.remove(0);
    }
    clean
}

/// The shortest lexical form of a slash path, on bytes: no repeated slash,
/// no `.` element, no `name/..` pair, and "." for an empty result.
pub(crate) fn path_clean(p: &[u8]) -> Vec<u8> {
    omnidoc_zip::path::clean_bytes(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean() {
        for (input, want) in [
            ("", "."),
            ("/", ""),
            ("a/b/../c", "a/c"),
            ("../a", "../a"),
            ("/../a", "a"),
            ("a/./b//", "a/b"),
            ("a/../..", ".."),
            ("xl\\worksheets\\sheet1.xml", "xl/worksheets/sheet1.xml"),
        ] {
            assert_eq!(clean_part(input.as_bytes()), want.as_bytes(), "{input}");
        }
        assert_eq!(join_part("xl/", "../docProps/app.xml"), "docProps/app.xml");
        assert_eq!(join_part("xl/", "/xl/styles.xml"), "xl/styles.xml");
    }
}
