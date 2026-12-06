//! The editor (Go `edit.go`): a workbook opened for changes. Save writes
//! each part that no edit touched with its stored bytes, and the changed
//! parts through the XML tree, so the parts and the XML that the editor
//! does not know stay as they were.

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
use crate::Error;

use omnidoc_gostd::atoi;

const CALC_CHAIN: &str = "xl/calcChain.xml";
const WORKBOOK: &str = "xl/workbook.xml";
const WORKBOOK_RELS: &str = "xl/_rels/workbook.xml.rels";
const CONTENT_TYPES: &str = "[Content_Types].xml";

/// The smallest valid styles part: Calibri 11, the two required fills, one
/// empty border, and xf 0.
pub(crate) const MINIMAL_STYLES: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<styleSheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><fonts count=\"1\"><font><sz val=\"11\"/><name val=\"Calibri\"/></font></fonts><fills count=\"2\"><fill><patternFill patternType=\"none\"/></fill><fill><patternFill patternType=\"gray125\"/></fill></fills><borders count=\"1\"><border><left/><right/><top/><bottom/><diagonal/></border></borders><cellXfs count=\"1\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\"/></cellXfs></styleSheet>\n";

/// A workbook opened for changes (Go `File`). Rows and columns are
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
    /// Go `Edit`: the workbook in `data`, for changes.
    pub fn edit(data: Vec<u8>) -> Result<File, Error> {
        let zip = OwnedArchive::new(data).map_err(|e| Error::NotXlsx(e.to_string()))?;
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
            return Err(Error::NotXlsx("missing xl/workbook.xml".into()));
        }
        Ok(f)
    }

    /// Go `New`: a blank workbook with one visible sheet, "Sheet1".
    pub fn new() -> File {
        File::edit(blank_workbook()).expect("the blank workbook opens")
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

    /// Go `partExists`: an input part not deleted, or a new part.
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
            .ok_or_else(|| Error::Other(format!("xlsx: missing part {name}")))?;
        let p = Part::parse(&data).map_err(|e| part_error(name, &e))?;
        self.parsed.insert(name.to_string(), p);
        Ok(())
    }

    /// The root of a part, for reading.
    pub(crate) fn root(&mut self, name: &str) -> Result<&Element, Error> {
        self.part(name)?
            .root()
            .ok_or_else(|| Error::Other(format!("xlsx: part {name} has no root element")))
    }

    /// The root of a part, for a change: the part becomes dirty.
    pub(crate) fn root_mut(&mut self, name: &str) -> Result<&mut Element, Error> {
        self.load(name)?;
        self.dirty.insert(name.to_string());
        self.parsed
            .get_mut(name)
            .and_then(Part::root_mut)
            .ok_or_else(|| Error::Other(format!("xlsx: part {name} has no root element")))
    }

    /// Go `setPart`: the whole content of a part.
    pub(crate) fn set_part(&mut self, name: &str, data: &[u8]) -> Result<(), Error> {
        let p = Part::parse(data).map_err(|e| part_error(name, &e))?;
        self.parsed.insert(name.to_string(), p);
        self.dirty.insert(name.to_string());
        self.deleted.remove(name);
        if !self.added.contains_key(name) && !self.original_part(name) {
            self.added.insert(name.to_string(), data.to_vec());
        }
        Ok(())
    }

    /// Go `Save`: the package. The parts that no edit touched keep their
    /// stored bytes; the new parts follow in name order.
    pub fn save(&self) -> Result<Vec<u8>, Error> {
        let mut w = Writer::new();
        let mut written: HashSet<&[u8]> = HashSet::new();
        let zip_err = |what: &str, name: &str, e: omnidoc_zip::Error| {
            Error::Other(format!("xlsx: {what} {name}: {e}"))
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
        w.finish()
            .map_err(|e| Error::Other(format!("xlsx: close package: {e}")))
    }

    /// Go `invalidateCalc`: the first change of a value or formula drops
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

    /// Go `workbookSheets`: the `sheet` elements of the workbook.
    fn sheet_elements(&mut self) -> Result<Vec<Element>, Error> {
        let root = self.root(WORKBOOK)?;
        let sheets = root
            .child("sheets")
            .ok_or_else(|| Error::NotXlsx("workbook has no sheets element".into()))?;
        Ok(sheets.elements().cloned().collect())
    }

    /// Go `SheetNames`: the names in workbook order.
    pub fn sheet_names(&mut self) -> Vec<String> {
        self.sheet_elements()
            .map(|s| {
                s.iter()
                    .map(|e| e.attr_or("name", "").to_string())
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Go `Date1904`.
    pub fn date1904(&mut self) -> bool {
        self.root(WORKBOOK)
            .ok()
            .and_then(|r| r.child("workbookPr"))
            .is_some_and(|pr| on_off(pr.attr_or("date1904", "")))
    }

    /// Go `sheetElement`: the workbook element of a sheet.
    fn sheet_element(&mut self, name: &str) -> Result<Element, Error> {
        self.sheet_elements()?
            .into_iter()
            .find(|s| s.attr_or("name", "") == name)
            .ok_or_else(|| Error::sheet_not_found(name))
    }

    /// The workbook `sheet` element with the name, for a change (the
    /// workbook becomes dirty).
    fn sheet_element_mut(&mut self, name: &str) -> Result<&mut Element, Error> {
        self.sheet_element(name)?;
        let sheets = self
            .root_mut(WORKBOOK)?
            .child_mut("sheets")
            .expect("checked by sheet_element");
        Ok(sheets
            .elements_mut()
            .find(|s| s.attr_or("name", "") == name)
            .expect("checked by sheet_element"))
    }

    /// Go `sheetPartName`: the worksheet part of a sheet element.
    fn sheet_part_name(&mut self, sheet: &Element) -> Result<String, Error> {
        // r:id, by the local name.
        let rid = sheet
            .attrs
            .iter()
            .rfind(|a| a.key == "id")
            .map(|a| a.value.clone())
            .unwrap_or_default();
        if rid.is_empty() {
            return Err(Error::NotXlsx(format!(
                "sheet {} has no relationship id",
                omnidoc_gostd::quote(sheet.attr_or("name", ""))
            )));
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
        Err(Error::NotXlsx(format!(
            "sheet relationship {rid} unresolved"
        )))
    }

    /// Go `Sheet`: the editor of a sheet.
    pub fn sheet(&mut self, name: &str) -> Result<SheetEdit<'_>, Error> {
        let el = self.sheet_element(name)?;
        let part = self.sheet_part_name(&el)?;
        Ok(SheetEdit::new(self, part, name.to_string()))
    }

    /// Go `visibleCount`.
    fn visible_count(&mut self) -> usize {
        self.sheet_elements()
            .map(|s| s.iter().filter(|e| is_visible(e)).count())
            .unwrap_or(0)
    }

    /// Go `AddSheet`: a new empty sheet at the end.
    pub fn add_sheet(&mut self, name: &str) -> Result<SheetEdit<'_>, Error> {
        if self.sheet_element(name).is_ok() {
            return Err(Error::Other(format!(
                "xlsx: sheet {} already exists",
                omnidoc_gostd::quote(name)
            )));
        }
        let sheets = self.sheet_elements()?;
        let mut part_num = 1;
        while self.part_exists(&format!("xl/worksheets/sheet{part_num}.xml")) {
            part_num += 1;
        }
        let part_name = format!("xl/worksheets/sheet{part_num}.xml");
        // `sheetId` is an `xsd:unsignedInt`, 1 or more.
        let sheet_id = next_free_id(
            sheets
                .iter()
                .filter_map(|s| atoi(s.attr_or("sheetId", "0"))),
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
            .expect("checked by sheet_elements")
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

    /// Go `DeleteSheet`: the sheet, its relationship, its content type and
    /// its part. The last visible sheet cannot be deleted.
    pub fn delete_sheet(&mut self, name: &str) -> Result<(), Error> {
        let el = self.sheet_element(name)?;
        if is_visible(&el) && self.visible_count() <= 1 {
            return Err(Error::LastVisibleSheet);
        }
        let part_name = self.sheet_part_name(&el)?;
        let rid = el.attr_or("id", "").to_string();
        let idx = self.sheet_index(name)?;

        let sheets = self
            .root_mut(WORKBOOK)?
            .child_mut("sheets")
            .expect("checked by sheet_element");
        if let Some(i) = sheets
            .element_indices()
            .into_iter()
            .find(|&i| sheets.element_at(i) == Some(&el))
        {
            sheets.remove_at(i);
        }
        // The names of the sheet go; the indexes of the later sheets move.
        self.remap_local_sheet_ids(|old| match old {
            o if o == idx => -1,
            o if o > idx => o - 1,
            o => o,
        });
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
        });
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

    /// Go `MoveSheet`: the sheet to a zero-based position.
    pub fn move_sheet(&mut self, name: &str, index: i64) -> Result<(), Error> {
        self.sheet_element(name)?;
        let before = self.sheet_elements()?;
        if index < 0 || index >= before.len() as i64 {
            return Err(Error::BadRef(format!(
                "sheet index {index} of {}",
                before.len()
            )));
        }
        let sheets = self
            .root_mut(WORKBOOK)?
            .child_mut("sheets")
            .expect("checked by sheet_element");
        let positions = sheets.element_indices();
        // The first element with the name (Go `sheetElement`).
        let from = positions
            .iter()
            .position(|&i| {
                sheets
                    .element_at(i)
                    .is_some_and(|e| e.attr_or("name", "") == name)
            })
            .expect("the sheet is in the list");
        let crate::dom::Node::Element(moved) = sheets.remove_at(positions[from]) else {
            unreachable!()
        };
        let remaining = sheets.element_indices();
        match remaining.get(index as usize) {
            Some(&i) => {
                sheets.insert_child_at(i, moved);
            }
            None => {
                sheets.add_child(moved);
            }
        }
        // The old position (among all the child elements) of each element
        // in the new order; Go maps by element identity.
        let mut order: Vec<i64> = (0..positions.len() as i64).collect();
        let m = order.remove(from);
        order.insert((index as usize).min(order.len()), m);
        let mut moved_map: HashMap<i64, i64> = HashMap::new();
        let tags: Vec<bool> = sheets.elements().map(|e| e.tag == "sheet").collect();
        for (i, old) in order
            .iter()
            .zip(&tags)
            .filter(|(_, is_sheet)| **is_sheet)
            .map(|(o, _)| *o)
            .enumerate()
        {
            moved_map.insert(old, i as i64);
        }
        let remap = |old: i64| moved_map.get(&old).copied().unwrap_or(old);
        self.remap_local_sheet_ids(remap);
        self.remap_book_views(remap);
        Ok(())
    }

    /// Go `activeTab`: the `activeTab` of the first workbook view.
    fn active_tab(&mut self) -> i64 {
        self.root(WORKBOOK)
            .ok()
            .and_then(|r| r.child("bookViews"))
            .and_then(|v| v.child("workbookView"))
            .map_or(0, |v| omnidoc_gostd::atoi_go(v.attr_or("activeTab", "0")).0)
    }

    /// Go `selectTab`: `tabSelected="1"` on the first view of the sheet.
    fn select_tab(&mut self, name: &str) {
        let Ok(mut sh) = self.sheet(name) else {
            return;
        };
        sh.select_tab();
    }

    /// Go `remapBookViews`: `activeTab` and `firstSheet` of each workbook
    /// view through `remap`; an absent attribute is 0.
    fn remap_book_views(&mut self, remap: impl Fn(i64) -> i64) {
        let Ok(root) = self.root(WORKBOOK) else {
            return;
        };
        let Some(views) = root.child("bookViews") else {
            return;
        };
        let mut changes = Vec::new();
        for (vi, view) in views.children_named("workbookView").enumerate() {
            for attr in ["activeTab", "firstSheet"] {
                let raw = view.attr_or(attr, "");
                let old = if raw.is_empty() {
                    0
                } else {
                    match omnidoc_gostd::atoi_go(raw) {
                        (n, true) => n,
                        _ => continue,
                    }
                };
                let n = remap(old).max(0);
                if n != old {
                    changes.push((vi, attr, n));
                }
            }
        }
        if changes.is_empty() {
            return;
        }
        let Ok(root) = self.root_mut(WORKBOOK) else {
            return;
        };
        let views = root.child_mut("bookViews").expect("read above");
        let idx = views.indices_named("workbookView");
        for (vi, attr, n) in changes {
            found_mut(views, idx[vi]).create_attr(attr, &n.to_string());
        }
    }

    /// Go `remapLocalSheetIDs`: `localSheetId` of each defined name through
    /// `remap`; a negative result drops the name.
    fn remap_local_sheet_ids(&mut self, remap: impl Fn(i64) -> i64) {
        let Ok(root) = self.root(WORKBOOK) else {
            return;
        };
        let Some(dn) = root.child("definedNames") else {
            return;
        };
        let mut changes: Vec<(usize, i64)> = Vec::new();
        for (i, el) in dn.children_named("definedName").enumerate() {
            let (old, ok) = omnidoc_gostd::atoi_go(el.attr_or("localSheetId", ""));
            let n = remap(old);
            if ok && (n < 0 || n != old) {
                changes.push((i, n));
            }
        }
        let empty = dn.elements().next().is_none();
        if changes.is_empty() && !empty {
            return;
        }
        // Go removes an empty definedNames without marking the part dirty.
        let dirty = !changes.is_empty() || self.dirty.contains(WORKBOOK);
        let root = match self.root_mut(WORKBOOK) {
            Ok(r) => r,
            Err(_) => return,
        };
        let dn = root.child_mut("definedNames").expect("read above");
        let idx = dn.indices_named("definedName");
        let mut drop = Vec::new();
        for (i, n) in changes {
            if n < 0 {
                drop.push(idx[i]);
            } else {
                found_mut(dn, idx[i]).create_attr("localSheetId", &n.to_string());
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
    }

    /// Go `sheetIndex`: the zero-based position of a sheet.
    pub(crate) fn sheet_index(&mut self, name: &str) -> Result<i64, Error> {
        self.sheet_elements()?
            .iter()
            .position(|e| e.attr_or("name", "") == name)
            .map(|i| i as i64)
            .ok_or_else(|| Error::sheet_not_found(name))
    }

    /// Go `sharedString`.
    pub(crate) fn shared_string(&mut self, idx: i64) -> String {
        if self.shared.is_none() {
            let data = self.raw_part("xl/sharedStrings.xml");
            self.shared = Some(crate::parse::parse_shared_strings(data.as_deref()));
        }
        let shared = self.shared.as_ref().expect("set above");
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

/// The child element at a token index that a search of the children of
/// `parent` gave (`index_of`, `indices_named`, `element_indices`). Such an
/// index holds an element until the children change.
pub(crate) fn found(parent: &Element, index: usize) -> &Element {
    parent
        .element_at(index)
        .expect("a found token index holds an element")
}

/// [`found`], for a change.
pub(crate) fn found_mut(parent: &mut Element, index: usize) -> &mut Element {
    parent
        .element_at_mut(index)
        .expect("a found token index holds an element")
}

/// Removes the child elements that `drop` selects.
pub(crate) fn remove_children(parent: &mut Element, drop: impl Fn(&Element) -> bool) {
    parent
        .children
        .retain(|n| !matches!(n, crate::dom::Node::Element(e) if drop(e)));
}

/// Go `nextRelID`: the first "rIdN" after each id of a rels tree.
pub(crate) fn next_rel_id(rels: &Element) -> String {
    let used = rels
        .children_named("Relationship")
        .filter_map(|ch| ch.attr_or("Id", "").strip_prefix("rId").and_then(atoi));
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

/// Go `relIDAttr`: the name of a relationship-id attribute under `root`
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

/// Go `blankWorkbook`: the package that `New` edits.
fn blank_workbook() -> Vec<u8> {
    let parts: [(&str, &str); 6] = [
        ("[Content_Types].xml", "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\n<Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\n<Default Extension=\"xml\" ContentType=\"application/xml\"/>\n<Override PartName=\"/xl/workbook.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml\"/>\n<Override PartName=\"/xl/worksheets/sheet1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/>\n<Override PartName=\"/xl/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml\"/>\n</Types>\n"),
        ("_rels/.rels", "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\n<Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"xl/workbook.xml\"/>\n</Relationships>\n"),
        ("xl/workbook.xml", "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<workbook xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"><sheets><sheet name=\"Sheet1\" sheetId=\"1\" r:id=\"rId1\"/></sheets></workbook>\n"),
        ("xl/_rels/workbook.xml.rels", "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\n<Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" Target=\"worksheets/sheet1.xml\"/>\n<Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles\" Target=\"styles.xml\"/>\n</Relationships>\n"),
        ("xl/worksheets/sheet1.xml", "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><sheetData/></worksheet>\n"),
        ("xl/styles.xml", MINIMAL_STYLES),
    ];
    let mut w = Writer::new();
    let (time, date) = dos_time(2000, 1, 1, 0, 0, 0);
    for (name, data) in parts {
        w.add_deflated(name.as_bytes(), data.as_bytes(), time, date)
            .expect("a small archive");
    }
    w.finish().expect("a small archive")
}

/// Go `fmt.Errorf("xlsx: part %s: %w", name, err)` of an `xmlpart.Parse`
/// error: the DOCTYPE refusal has the `xmlpart: ` prefix already, and a
/// tokenizer error gets it.
fn part_error(name: &str, e: &crate::dom::XmlError) -> Error {
    Error::Other(format!("xlsx: part {name}: {}", part_error_text(e)))
}

/// The text of a Go `xmlpart.Parse` error.
pub(crate) fn part_error_text(e: &crate::dom::XmlError) -> String {
    if e.0.starts_with("xmlpart: ") {
        e.0.clone()
    } else {
        format!("xmlpart: {}", e.0)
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

    // Go `nextRelID` wrapped past the largest `int` to a negative id. The
    // id after `i64::MAX` is the first free one.
    #[test]
    fn next_rel_id_does_not_wrap() {
        let p = rels(&["rId1", "rId9223372036854775807", "rId3"]);
        assert_eq!(next_rel_id(p.root().unwrap()), "rId2");
    }

    fn sheet_ids(f: &mut File) -> Vec<String> {
        f.sheet_elements()
            .unwrap()
            .iter()
            .map(|s| s.attr_or("sheetId", "").to_string())
            .collect()
    }

    // `sheetId` is an `xsd:unsignedInt` (ECMA-376 Part 1 18.2.19). Go
    // took the largest id plus one with wrapping `int` arithmetic.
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
