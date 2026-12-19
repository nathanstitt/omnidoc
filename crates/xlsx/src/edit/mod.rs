//! The editor: a workbook opened for changes. Save writes
//! each part that no edit touched with its stored bytes, and the changed
//! parts through the XML tree, so the parts and the XML that the editor
//! does not know stay as they were.

mod apply;
mod features;
mod pivots;
mod sheet;
mod styles;

use std::collections::{HashMap, HashSet};

use omnidoc_zip::{dos_time, OwnedArchive, Writer};

pub use pivots::{PivotLocation, PivotTable, PivotValueField};
pub use sheet::{CellData, SheetEdit};
pub use styles::{AlignmentPatch, BorderPatch, EdgePatch, FillPatch, FontPatch, StylePatch};

use crate::dom::{Element, Part};
use crate::package::{MAX_PART_SIZE, NS_RELATIONSHIPS};
use crate::parse::{on_off, StyleTable};
use crate::{Error, NotXlsx};

const CALC_CHAIN: &str = "xl/calcChain.xml";
const WORKBOOK: &str = "xl/workbook.xml";
const WORKBOOK_RELS: &str = "xl/_rels/workbook.xml.rels";
const CONTENT_TYPES: &str = "[Content_Types].xml";

/// The smallest valid styles part: Calibri 11, the two required fills, one
/// empty border, and xf 0.
pub(crate) const MINIMAL_STYLES: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<styleSheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><fonts count=\"1\"><font><sz val=\"11\"/><name val=\"Calibri\"/></font></fonts><fills count=\"2\"><fill><patternFill patternType=\"none\"/></fill><fill><patternFill patternType=\"gray125\"/></fill></fills><borders count=\"1\"><border><left/><right/><top/><bottom/><diagonal/></border></borders><cellXfs count=\"1\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\"/></cellXfs></styleSheet>\n";

/// A workbook opened for changes. Rows and columns are
/// one-based in the editor.
pub struct File {
    zip: OwnedArchive,
    /// The parsed parts. Parsing does not make a part dirty.
    parsed: HashMap<String, Part>,
    /// The parts that Save writes from the tree.
    dirty: HashSet<String>,
    /// The new parts with their bytes (a dirty tree wins at Save).
    added: HashMap<String, Vec<u8>>,
    /// The parts of the input that Save leaves out.
    deleted: HashSet<String>,
    calc_invalidated: bool,
    shared: Option<Vec<String>>,
    /// The number of changes to the styles part, and the style table of
    /// the last change that `resolved_styles` read.
    style_gen: u64,
    style_cache: Option<(u64, StyleTable)>,
}

impl Default for File {
    /// A blank workbook, as [`File::new`] makes it.
    fn default() -> File {
        File::new()
    }
}

impl File {
    /// Opens the workbook in `data` for changes. A package with no
    /// `xl/workbook.xml` is an error.
    pub fn edit(data: Vec<u8>) -> Result<File, Error> {
        let zip = OwnedArchive::new(data).map_err(NotXlsx::Zip)?;
        let f = File {
            zip,
            parsed: HashMap::new(),
            dirty: HashSet::new(),
            added: HashMap::new(),
            deleted: HashSet::new(),
            calc_invalidated: false,
            shared: None,
            style_gen: 0,
            style_cache: None,
        };
        if f.raw_part(WORKBOOK).is_none() {
            return Err(NotXlsx::NoWorkbook.into());
        }
        Ok(f)
    }

    /// A blank workbook with one visible sheet, "Sheet1".
    pub fn new() -> File {
        // The parts are new parts of an empty package, so no archive has to
        // be written and read back.
        File {
            zip: OwnedArchive::default(),
            parsed: HashMap::new(),
            dirty: HashSet::new(),
            added: BLANK_PARTS
                .iter()
                .map(|(name, data)| (name.to_string(), data.as_bytes().to_vec()))
                .collect(),
            deleted: HashSet::new(),
            calc_invalidated: false,
            shared: None,
            style_gen: 0,
            style_cache: None,
        }
    }

    /// The current bytes of a part: a new part, else the first entry of
    /// the input with the name.
    pub(crate) fn raw_part(&self, name: &str) -> Option<Vec<u8>> {
        if let Some(data) = self.added.get(name) {
            return Some(data.clone());
        }
        let zf = self.zip.files.iter().find(|f| f.name == name.as_bytes())?;
        let data = self.zip.read(zf, MAX_PART_SIZE + 1).ok()?;
        (data.len() as u64 <= MAX_PART_SIZE).then_some(data)
    }

    fn original_part(&self, name: &str) -> bool {
        self.zip.files.iter().any(|f| f.name == name.as_bytes())
    }

    /// True for an input part that is not deleted, or a new part.
    pub(crate) fn part_exists(&self, name: &str) -> bool {
        !self.deleted.contains(name) && (self.added.contains_key(name) || self.original_part(name))
    }

    /// The tree of a part, for reading.
    pub(crate) fn part(&mut self, name: &str) -> Result<&Part, Error> {
        self.load(name)?;
        Ok(&self.parsed[name])
    }

    fn load(&mut self, name: &str) -> Result<(), Error> {
        if self.parsed.contains_key(name) {
            return Ok(());
        }
        let data = self
            .raw_part(name)
            .ok_or_else(|| Error::MissingPart(name.to_string()))?;
        let p = Part::parse(&data).map_err(|e| part_error(name, e))?;
        self.parsed.insert(name.to_string(), p);
        Ok(())
    }

    /// The root of a part, for reading.
    pub(crate) fn root(&mut self, name: &str) -> Result<&Element, Error> {
        self.part(name)?
            .root()
            .ok_or_else(|| Error::NoRoot(name.to_string()))
    }

    /// The root of a part, for a change: the part becomes dirty.
    pub(crate) fn root_mut(&mut self, name: &str) -> Result<&mut Element, Error> {
        self.load(name)?;
        self.dirty.insert(name.to_string());
        self.parsed
            .get_mut(name)
            .and_then(Part::root_mut)
            .ok_or_else(|| Error::NoRoot(name.to_string()))
    }

    /// Sets the whole content of a part. Data that does not parse is an
    /// error.
    pub(crate) fn set_part(&mut self, name: &str, data: &[u8]) -> Result<(), Error> {
        let p = Part::parse(data).map_err(|e| part_error(name, e))?;
        self.parsed.insert(name.to_string(), p);
        self.dirty.insert(name.to_string());
        self.deleted.remove(name);
        if !self.added.contains_key(name) && !self.original_part(name) {
            self.added.insert(name.to_string(), data.to_vec());
        }
        Ok(())
    }

    /// The bytes of the package. The parts that no edit touched keep their
    /// stored bytes; the new parts follow in name order.
    pub fn save(&self) -> Result<Vec<u8>, Error> {
        let mut w = Writer::new();
        let mut written: HashSet<&[u8]> = HashSet::new();
        let zip_err = |op: &'static str, name: &str, source: omnidoc_zip::Error| Error::Zip {
            op,
            name: name.to_string(),
            source,
        };
        for zf in &self.zip.files {
            let name = String::from_utf8_lossy(&zf.name);
            if self.deleted.contains(name.as_ref()) || !written.insert(&zf.name) {
                continue;
            }
            if self.dirty.contains(name.as_ref()) {
                let data = self.parsed[name.as_ref()].to_bytes();
                w.add_deflated(&zf.name, &data, zf.modified_time, zf.modified_date)
                    .map_err(|e| zip_err("write", &name, e))?;
                continue;
            }
            let raw = self.zip.raw(zf).map_err(|e| zip_err("copy", &name, e))?;
            w.copy(zf, raw).map_err(|e| zip_err("copy", &name, e))?;
        }
        let mut names: Vec<&String> = self
            .added
            .keys()
            .filter(|n| !written.contains(n.as_bytes()) && !self.deleted.contains(*n))
            .collect();
        names.sort();
        let (time, date) = dos_time(2000, 1, 1, 0, 0, 0);
        for name in names {
            let data = if self.dirty.contains(name) {
                self.parsed[name].to_bytes()
            } else {
                self.added[name].clone()
            };
            w.add_deflated(name.as_bytes(), &data, time, date)
                .map_err(|e| zip_err("write", name, e))?;
        }
        w.finish().map_err(|e| zip_err("close", "package", e))
    }

    /// The first change of a value or formula drops
    /// `xl/calcChain.xml` and the references to it.
    pub(crate) fn invalidate_calc(&mut self) {
        if self.calc_invalidated {
            return;
        }
        self.calc_invalidated = true;
        if self.raw_part(CALC_CHAIN).is_none() {
            return;
        }
        self.deleted.insert(CALC_CHAIN.into());
        if let Ok(root) = self.root_mut(CONTENT_TYPES) {
            root.children.retain(|n| {
                !matches!(n, crate::dom::Node::Element(e)
                    if e.tag == "Override" && e.attr_or("PartName", "") == "/xl/calcChain.xml")
            });
        }
        if let Ok(root) = self.root_mut(WORKBOOK_RELS) {
            root.children.retain(|n| {
                !matches!(n, crate::dom::Node::Element(e)
                    if e.tag == "Relationship" && e.attr_or("Target", "") == "calcChain.xml")
            });
        }
    }

    /// The `sheet` elements of the workbook.
    fn sheet_elements(&mut self) -> Result<Vec<Element>, Error> {
        let root = self.root(WORKBOOK)?;
        let sheets = root.child("sheets").ok_or(NotXlsx::NoSheets)?;
        Ok(sheets.children_named("sheet").cloned().collect())
    }

    /// The sheet names in workbook order.
    pub fn sheet_names(&mut self) -> Vec<String> {
        self.sheet_elements()
            .map(|s| {
                s.iter()
                    .map(|e| e.attr_or("name", "").to_string())
                    .collect()
            })
            .unwrap_or_default()
    }

    /// True when the workbook uses the 1904 date system.
    pub fn date1904(&mut self) -> bool {
        self.root(WORKBOOK)
            .ok()
            .and_then(|r| r.child("workbookPr"))
            .is_some_and(|pr| on_off(pr.attr_or("date1904", "")))
    }

    /// The first workbook `sheet` element with the name.
    fn sheet_element(&mut self, name: &str) -> Result<Element, Error> {
        self.sheet_elements()?
            .into_iter()
            .find(|s| s.attr_or("name", "") == name)
            .ok_or_else(|| Error::SheetNotFound(name.to_string()))
    }

    /// The workbook `sheet` element with the name, for a change (the
    /// workbook becomes dirty).
    fn sheet_element_mut(&mut self, name: &str) -> Result<&mut Element, Error> {
        // The check first, so that a missing sheet does not dirty the part.
        self.sheet_element(name)?;
        self.root_mut(WORKBOOK)?
            .child_mut("sheets")
            .and_then(|sheets| {
                sheets
                    .elements_mut()
                    .find(|s| s.tag == "sheet" && s.attr_or("name", "") == name)
            })
            .ok_or_else(|| Error::SheetNotFound(name.to_string()))
    }

    /// The worksheet part of a sheet element.
    fn sheet_part_name(&mut self, sheet: &Element) -> Result<String, Error> {
        // r:id, by the local name.
        let rid = sheet
            .attrs
            .iter()
            .rfind(|a| a.key == "id")
            .map(|a| a.value.clone())
            .unwrap_or_default();
        if rid.is_empty() {
            return Err(NotXlsx::SheetRelId(sheet.attr_or("name", "").to_string()).into());
        }
        let rels = self.root(WORKBOOK_RELS)?;
        for ch in rels.children_named("Relationship") {
            if ch.attr_or("Id", "") == rid {
                let target = ch.attr_or("Target", "");
                return Ok(match target.strip_prefix('/') {
                    Some(t) => t.to_string(),
                    None => format!("xl/{target}"),
                });
            }
        }
        Err(NotXlsx::SheetRel(rid).into())
    }

    /// The editor of a sheet.
    pub fn sheet(&mut self, name: &str) -> Result<SheetEdit<'_>, Error> {
        let el = self.sheet_element(name)?;
        let part = self.sheet_part_name(&el)?;
        Ok(SheetEdit::new(self, part, name.to_string()))
    }

    /// The number of visible sheets.
    fn visible_count(&mut self) -> usize {
        self.sheet_elements()
            .map(|s| s.iter().filter(|e| is_visible(e)).count())
            .unwrap_or(0)
    }

    /// Adds a new empty sheet at the end. A name that a sheet has is
    /// refused.
    pub fn add_sheet(&mut self, name: &str) -> Result<SheetEdit<'_>, Error> {
        if self.sheet_element(name).is_ok() {
            return Err(Error::SheetExists(name.to_string()));
        }
        let sheets = self.sheet_elements()?;
        let mut part_num = 1;
        // A part that this session deleted keeps its name: `save` leaves out
        // each part of that name, so a new sheet there would be lost.
        while {
            let taken = format!("xl/worksheets/sheet{part_num}.xml");
            self.part_exists(&taken) || self.deleted.contains(&taken)
        } {
            part_num += 1;
        }
        let part_name = format!("xl/worksheets/sheet{part_num}.xml");
        // `sheetId` is an `xsd:unsignedInt`, 1 or more.
        let sheet_id = next_free_id(
            sheets
                .iter()
                .filter_map(|s| s.attr_or("sheetId", "0").parse().ok()),
            1,
            i64::from(u32::MAX),
        );
        let rels = self.root_mut(WORKBOOK_RELS)?;
        let rid = next_rel_id(rels);
        self.added.insert(
            part_name.clone(),
            b"<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><sheetData/></worksheet>\n".to_vec(),
        );
        let rels = self.root_mut(WORKBOOK_RELS)?;
        let rel = rels.create_element("Relationship");
        rel.create_attr("Id", &rid);
        rel.create_attr(
            "Type",
            "http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet",
        );
        rel.create_attr("Target", part_name.trim_start_matches("xl/"));

        let wb = self.root_mut(WORKBOOK)?;
        let attr = rel_id_attr(wb);
        let el = wb
            .child_mut("sheets")
            .ok_or(NotXlsx::NoSheets)?
            .create_element("sheet");
        el.create_attr("name", name);
        el.create_attr("sheetId", &sheet_id.to_string());
        el.create_attr(&attr, &rid);

        if let Ok(ct) = self.root_mut(CONTENT_TYPES) {
            let over = ct.create_element("Override");
            over.create_attr("PartName", &format!("/{part_name}"));
            over.create_attr(
                "ContentType",
                "application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml",
            );
        }
        self.sheet(name)
    }

    /// Deletes the sheet, its relationship, its content type and its part.
    /// The last visible sheet cannot be deleted.
    pub fn delete_sheet(&mut self, name: &str) -> Result<(), Error> {
        let el = self.sheet_element(name)?;
        // The workbook must have a visible sheet after the delete; this also
        // refuses the only sheet when it is hidden.
        let visible_after = self.visible_count() - usize::from(is_visible(&el));
        if visible_after == 0 {
            return Err(Error::LastVisibleSheet);
        }
        let part_name = self.sheet_part_name(&el)?;
        let rid = el.attr_or("id", "").to_string();
        let idx = self.sheet_index(name)?;

        let sheets = self
            .root_mut(WORKBOOK)?
            .child_mut("sheets")
            .ok_or(NotXlsx::NoSheets)?;
        let at = indexed(sheets, "sheet")
            .find(|(_, e)| *e == &el)
            .map(|(i, _)| i);
        if let Some(i) = at {
            sheets.remove_at(i);
        }
        // The names of the sheet go; the indexes of the later sheets move.
        self.remap_local_sheet_ids(|old| match old {
            o if o == idx => None,
            o if o > idx => Some(o - 1),
            o => Some(o),
        })?;
        // The active tab passes to the next visible sheet (the previous one
        // when none follows), which also becomes the selected tab.
        let remaining: Vec<Element> = self.sheet_elements()?;
        let len = remaining.len() as i64;
        let mut successor = idx.min(len - 1);
        let mut found = false;
        let mut i = idx;
        while i < len && !found {
            if is_visible(&remaining[i as usize]) {
                (successor, found) = (i, true);
            }
            i += 1;
        }
        let mut i = idx.min(len) - 1;
        while i >= 0 && !found {
            if is_visible(&remaining[i as usize]) {
                (successor, found) = (i, true);
            }
            i -= 1;
        }
        let was_active = self.active_tab() == idx;
        self.remap_book_views(|old| match old {
            o if o > idx => o - 1,
            o if o == idx => successor,
            o => o,
        })?;
        if was_active && successor >= 0 && successor < len {
            let next = remaining[successor as usize]
                .attr_or("name", "")
                .to_string();
            self.select_tab(&next);
        }
        if let Ok(rels) = self.root_mut(WORKBOOK_RELS) {
            remove_children(rels, |e| {
                e.tag == "Relationship" && e.attr_or("Id", "") == rid
            });
        }
        if let Ok(ct) = self.root_mut(CONTENT_TYPES) {
            let pn = format!("/{part_name}");
            remove_children(ct, |e| {
                e.tag == "Override" && e.attr_or("PartName", "") == pn
            });
        }
        self.deleted.insert(part_name.clone());
        self.added.remove(&part_name);
        self.dirty.remove(&part_name);
        self.parsed.remove(&part_name);
        Ok(())
    }

    /// Moves the sheet to a zero-based position.
    pub fn move_sheet(&mut self, name: &str, index: i64) -> Result<(), Error> {
        self.sheet_element(name)?;
        let before = self.sheet_elements()?;
        if index < 0 || index >= before.len() as i64 {
            return Err(Error::SheetIndex {
                index,
                count: before.len(),
            });
        }
        let sheets = self
            .root_mut(WORKBOOK)?
            .child_mut("sheets")
            .ok_or(NotXlsx::NoSheets)?;
        // The first `sheet` with the name, as `sheet_element` finds it, with
        // its token index.
        let (from, at) = indexed(sheets, "sheet")
            .enumerate()
            .find(|(_, (_, e))| e.attr_or("name", "") == name)
            .map(|(n, (i, _))| (n, i))
            .ok_or_else(|| Error::SheetNotFound(name.to_string()))?;
        let crate::dom::Node::Element(moved) = sheets.remove_at(at) else {
            return Err(Error::StaleIndex);
        };
        let place = indexed(sheets, "sheet").nth(index as usize).map(|(i, _)| i);
        match place {
            Some(i) => {
                sheets.insert_child_at(i, moved);
            }
            None => {
                sheets.add_child(moved);
            }
        }
        // The old position (among the sheets) of each sheet in the new
        // order.
        let mut order: Vec<i64> = (0..before.len() as i64).collect();
        let m = order.remove(from);
        order.insert((index as usize).min(order.len()), m);
        let moved_map: HashMap<i64, i64> = order
            .into_iter()
            .enumerate()
            .map(|(i, old)| (old, i as i64))
            .collect();
        let remap = |old: i64| moved_map.get(&old).copied().unwrap_or(old);
        self.remap_local_sheet_ids(|old| Some(remap(old)))?;
        self.remap_book_views(remap)
    }

    /// The `activeTab` of the first workbook view; 0 when there is none.
    fn active_tab(&mut self) -> i64 {
        self.root(WORKBOOK)
            .ok()
            .and_then(|r| r.child("bookViews"))
            .and_then(|v| v.child("workbookView"))
            .map_or(0, |v| {
                crate::parse::int_or_limit(v.attr_or("activeTab", "0"))
            })
    }

    /// Sets `tabSelected="1"` on the first view of the sheet.
    fn select_tab(&mut self, name: &str) {
        let Ok(mut sh) = self.sheet(name) else {
            return;
        };
        sh.select_tab();
    }

    /// Sends `activeTab` and `firstSheet` of each workbook view through
    /// `remap`; an absent attribute is 0.
    fn remap_book_views(&mut self, remap: impl Fn(i64) -> i64) -> Result<(), Error> {
        let Some(views) = self.root(WORKBOOK)?.child("bookViews") else {
            return Ok(());
        };
        // Token indices, which stay valid until the children change.
        let mut changes = Vec::new();
        for (vi, view) in indexed(views, "workbookView") {
            for attr in ["activeTab", "firstSheet"] {
                let raw = view.attr_or(attr, "");
                let old = if raw.is_empty() {
                    0
                } else {
                    match raw.parse() {
                        Ok(n) => n,
                        Err(_) => continue,
                    }
                };
                let n = remap(old).max(0);
                if n != old {
                    changes.push((vi, attr, n));
                }
            }
        }
        if changes.is_empty() {
            return Ok(());
        }
        let views = self
            .root_mut(WORKBOOK)?
            .child_mut("bookViews")
            .ok_or(Error::StaleIndex)?;
        for (vi, attr, n) in changes {
            found_mut(views, vi)?.create_attr(attr, &n.to_string());
        }
        Ok(())
    }

    /// Sends the `localSheetId` of each defined name through `remap`;
    /// `None` (or a negative id) drops the name.
    fn remap_local_sheet_ids(&mut self, remap: impl Fn(i64) -> Option<i64>) -> Result<(), Error> {
        let Some(dn) = self.root(WORKBOOK)?.child("definedNames") else {
            return Ok(());
        };
        let mut changes: Vec<(usize, Option<i64>)> = Vec::new();
        for (i, el) in indexed(dn, "definedName") {
            let Ok(old) = el.attr_or("localSheetId", "").parse::<i64>() else {
                continue;
            };
            let n = remap(old).filter(|&n| n >= 0);
            if n != Some(old) {
                changes.push((i, n));
            }
        }
        let empty = dn.elements().next().is_none();
        if changes.is_empty() && !empty {
            return Ok(());
        }
        // An empty definedNames goes, and the dirty state of the part does
        // not change.
        let dirty = !changes.is_empty() || self.dirty.contains(WORKBOOK);
        let root = self.root_mut(WORKBOOK)?;
        let dn = root.child_mut("definedNames").ok_or(Error::StaleIndex)?;
        let mut drop = Vec::new();
        for (i, n) in changes {
            match n {
                None => drop.push(i),
                Some(n) => found_mut(dn, i)?.create_attr("localSheetId", &n.to_string()),
            }
        }
        for i in drop.into_iter().rev() {
            dn.remove_at(i);
        }
        if dn.elements().next().is_none() {
            root.remove_child_named("definedNames");
        }
        if !dirty {
            self.dirty.remove(WORKBOOK);
        }
        Ok(())
    }

    /// The zero-based position of a sheet.
    pub(crate) fn sheet_index(&mut self, name: &str) -> Result<i64, Error> {
        self.sheet_elements()?
            .iter()
            .position(|e| e.attr_or("name", "") == name)
            .map(|i| i as i64)
            .ok_or_else(|| Error::SheetNotFound(name.to_string()))
    }

    /// The shared string at `idx`; "" for an index out of the table.
    pub(crate) fn shared_string(&mut self, idx: i64) -> String {
        if self.shared.is_none() {
            let data = self.raw_part("xl/sharedStrings.xml");
            self.shared = Some(crate::parse::parse_shared_strings(data.as_deref()));
        }
        let shared = self.shared.as_deref().unwrap_or_default();
        usize::try_from(idx)
            .ok()
            .and_then(|i| shared.get(i))
            .cloned()
            .unwrap_or_default()
    }
}

/// A sheet element with no `state`, or `state="visible"`.
fn is_visible(el: &Element) -> bool {
    matches!(el.attr_or("state", ""), "" | "visible")
}

/// The child elements with the local name, each with its token index.
pub(crate) fn indexed<'a>(
    parent: &'a Element,
    local: &'a str,
) -> impl Iterator<Item = (usize, &'a Element)> {
    parent
        .children
        .iter()
        .enumerate()
        .filter_map(move |(i, n)| match n {
            crate::dom::Node::Element(e) if e.tag == local => Some((i, e)),
            _ => None,
        })
}

/// The child element at a token index that a search of the children of
/// `parent` gave (`index_of`, `indices_named`, `element_indices`). Such an
/// index holds an element until the children change; an index that does
/// not is [`Error::StaleIndex`].
pub(crate) fn found_mut(parent: &mut Element, index: usize) -> Result<&mut Element, Error> {
    parent.element_at_mut(index).ok_or(Error::StaleIndex)
}

/// Removes the child elements that `drop` selects.
pub(crate) fn remove_children(parent: &mut Element, drop: impl Fn(&Element) -> bool) {
    parent
        .children
        .retain(|n| !matches!(n, crate::dom::Node::Element(e) if drop(e)));
}

/// A new "rIdN" for a rels tree (see [`next_free_id`]).
pub(crate) fn next_rel_id(rels: &Element) -> String {
    let used = rels.children_named("Relationship").filter_map(|ch| {
        ch.attr_or("Id", "")
            .strip_prefix("rId")
            .and_then(|n| n.parse().ok())
    });
    format!("rId{}", next_free_id(used, 1, i64::MAX))
}

/// A new id in `first..=limit`: the one after the largest of `used`, or,
/// when that is past `limit`, the smallest id that is not used. The ids
/// out of the range take no place.
pub(crate) fn next_free_id(used: impl IntoIterator<Item = i64>, first: i64, limit: i64) -> i64 {
    let used: std::collections::BTreeSet<i64> = used
        .into_iter()
        .filter(|n| (first..=limit).contains(n))
        .collect();
    match used.last() {
        None => first,
        Some(&max) if max < limit => max + 1,
        // A gap is at most `first + used.len()`, which is in the range.
        Some(_) => {
            let mut n = first;
            while used.contains(&n) {
                n += 1;
            }
            n
        }
    }
}

/// The name of a relationship-id attribute under `root`
/// ("r:id"), with the prefix that `root` binds to the relationships
/// namespace; else a new binding of "r" (or the first free "rN").
pub(crate) fn rel_id_attr(root: &mut Element) -> String {
    let mut taken = HashSet::new();
    for a in &root.attrs {
        if a.space == "xmlns" {
            if crate::package::is_rel_namespace(&a.value) {
                return format!("{}:id", a.key);
            }
            taken.insert(a.key.clone());
        }
    }
    let mut prefix = "r".to_string();
    let mut n = 1;
    while taken.contains(&prefix) {
        prefix = format!("r{n}");
        n += 1;
    }
    root.create_attr(&format!("xmlns:{prefix}"), NS_RELATIONSHIPS);
    format!("{prefix}:id")
}

/// The parts of the package that [`File::new`] makes.
const BLANK_PARTS: [(&str, &str); 6] = [
        ("[Content_Types].xml", "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\n<Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\n<Default Extension=\"xml\" ContentType=\"application/xml\"/>\n<Override PartName=\"/xl/workbook.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml\"/>\n<Override PartName=\"/xl/worksheets/sheet1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/>\n<Override PartName=\"/xl/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml\"/>\n</Types>\n"),
        ("_rels/.rels", "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\n<Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"xl/workbook.xml\"/>\n</Relationships>\n"),
        ("xl/workbook.xml", "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<workbook xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"><sheets><sheet name=\"Sheet1\" sheetId=\"1\" r:id=\"rId1\"/></sheets></workbook>\n"),
        ("xl/_rels/workbook.xml.rels", "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\n<Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" Target=\"worksheets/sheet1.xml\"/>\n<Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles\" Target=\"styles.xml\"/>\n</Relationships>\n"),
        ("xl/worksheets/sheet1.xml", "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><sheetData/></worksheet>\n"),
        ("xl/styles.xml", MINIMAL_STYLES),
];

fn part_error(name: &str, source: crate::dom::XmlError) -> Error {
    Error::Part {
        name: name.to_string(),
        source,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rels(ids: &[&str]) -> Part {
        let body: String = ids
            .iter()
            .map(|id| format!("<Relationship Id=\"{id}\" Type=\"t\" Target=\"x\"/>"))
            .collect();
        Part::parse(format!("<Relationships>{body}</Relationships>").as_bytes()).unwrap()
    }

    #[test]
    fn next_rel_id_after_the_largest() {
        assert_eq!(next_rel_id(rels(&[]).root().unwrap()), "rId1");
        assert_eq!(
            next_rel_id(rels(&["rId3", "rId1", "other"]).root().unwrap()),
            "rId4"
        );
    }

    // The id after `i64::MAX` is the first free one, not a negative id.
    #[test]
    fn next_rel_id_does_not_wrap() {
        let p = rels(&["rId1", "rId9223372036854775807", "rId3"]);
        assert_eq!(next_rel_id(p.root().unwrap()), "rId2");
    }

    // The blank workbook is built from its parts, not from an archive that is
    // read back; the saved package opens, with every part.
    #[test]
    fn blank_workbook_saves_and_opens() {
        let saved = File::new().save().unwrap();
        let mut back = File::edit(saved.clone()).unwrap();
        assert_eq!(back.sheet_names(), ["Sheet1"]);
        for (name, _) in BLANK_PARTS {
            assert!(back.part_exists(name), "{name}");
        }
        let wb = crate::Workbook::open_bytes(&saved).unwrap();
        assert_eq!(wb.sheets.len(), 1);
    }

    fn workbook_with_sheets(f: &mut File, sheets: &str) {
        let wb = format!(
            "<workbook xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"><sheets>{sheets}</sheets></workbook>"
        );
        f.set_part(WORKBOOK, wb.as_bytes()).unwrap();
    }

    // Only `sheet` elements are sheets: another element of `<sheets>` that
    // has a `name` does not hide the sheet of that name.
    #[test]
    fn a_foreign_element_of_sheets_is_not_a_sheet() {
        let mut f = File::new();
        workbook_with_sheets(
            &mut f,
            "<foo name=\"A\"/><sheet name=\"A\" sheetId=\"1\" r:id=\"rId1\"/>",
        );
        assert_eq!(f.sheet_names(), ["A"]);
        assert!(f.sheet("A").is_ok());
        f.add_sheet("B").unwrap();
        f.move_sheet("B", 0).unwrap();
        assert_eq!(f.sheet_names(), ["B", "A"]);
    }

    // A hidden sheet that is the only sheet is the last sheet: deleting it
    // would leave a workbook with no sheet.
    #[test]
    fn the_only_sheet_cannot_be_deleted_when_it_is_hidden() {
        let mut f = File::new();
        workbook_with_sheets(
            &mut f,
            "<sheet name=\"A\" sheetId=\"1\" state=\"hidden\" r:id=\"rId1\"/>",
        );
        let r = f.delete_sheet("A");
        assert!(matches!(r, Err(Error::LastVisibleSheet)), "{r:?}");
        assert_eq!(f.sheet_names(), ["A"]);
    }

    fn sheet_ids(f: &mut File) -> Vec<String> {
        f.sheet_elements()
            .unwrap()
            .iter()
            .map(|s| s.attr_or("sheetId", "").to_string())
            .collect()
    }

    // `sheetId` is an `xsd:unsignedInt` (ECMA-376 Part 1 18.2.19). A new
    // id stays in that range.
    #[test]
    fn sheet_id_stays_an_unsigned_int() {
        let mut f = File::new();
        f.add_sheet("Two").unwrap();
        assert_eq!(sheet_ids(&mut f), ["1", "2"]);
        let wb = "<workbook xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"><sheets><sheet name=\"Sheet1\" sheetId=\"4294967295\" r:id=\"rId1\"/><sheet name=\"B\" sheetId=\"9223372036854775807\" r:id=\"rId1\"/></sheets></workbook>";
        f.set_part(WORKBOOK, wb.as_bytes()).unwrap();
        f.add_sheet("C").unwrap();
        assert_eq!(
            sheet_ids(&mut f),
            ["4294967295", "9223372036854775807", "1"]
        );
    }
}
