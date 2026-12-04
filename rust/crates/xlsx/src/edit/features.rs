//! The writers of the sheet features that the reader also gives: notes,
//! hyperlinks, conditional formats and the auto filter (the write half of
//! Go `comments.go`, `hyperlinks.go`, `cf.go`, `autofilter.go` and
//! `rels.go`).

use std::collections::HashMap;

use super::sheet::{quote_sheet_name, SheetEdit, WORKSHEET_ORDER};
use super::{next_rel_id, part_error_text, rel_id_attr, File, CONTENT_TYPES, WORKBOOK};
use crate::autofilter::{parse_auto_filter, parse_filter_column, strip_anchors};
use crate::cf::parse_cf;
use crate::comments::{parse_comments_part, REL_COMMENTS};
use crate::coords::{column_name, parse_range, Range};
use crate::dom::{equal, Element, Part};
use crate::hyperlinks::{is_hyperlink_rel, parse_hyperlinks};
use crate::package::{Relationship, NS_RELATIONSHIPS, NS_RELATIONSHIPS_STRICT};
use crate::unmarshal::{attr_str, kids};
use crate::{
    AutoFilter, CfRule, Comment, ConditionalFormatting, DateGroupItem, Error, FilterColumn,
    Hyperlink,
};

const REL_VML_DRAWING: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/vmlDrawing";
const CT_COMMENTS: &str =
    "application/vnd.openxmlformats-officedocument.spreadsheetml.comments+xml";
const CT_VML_DRAWING: &str = "application/vnd.openxmlformats-officedocument.vmlDrawing";
const COMMENTS_NS_MAIN: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const FILTER_DATABASE_NAME: &str = "_xlnm._FilterDatabase";

/// Excel's limit on a hyperlink address, in characters.
const MAX_HYPERLINK_LEN: usize = 2079;

/// A rels part with no relationships.
const EMPTY_RELS: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\n</Relationships>\n";

/// The child sequence of `CT_Workbook`.
pub(crate) const WORKBOOK_ORDER: &[&str] = &[
    "fileVersion",
    "fileSharing",
    "workbookPr",
    "workbookProtection",
    "bookViews",
    "sheets",
    "functionGroups",
    "externalReferences",
    "definedNames",
    "calcPr",
    "oleSize",
    "customWorkbookViews",
    "pivotCaches",
    "smartTagPr",
    "smartTagTypes",
    "webPublishing",
    "fileRecoveryPr",
    "webPublishObjects",
    "extLst",
];

/// Go `path.Dir`.
pub(crate) fn path_dir(p: &str) -> String {
    let dir = match p.rfind('/') {
        Some(i) => &p[..=i],
        None => "",
    };
    path_clean(dir)
}

/// Go `path.Base`.
pub(crate) fn path_base(p: &str) -> &str {
    if p.is_empty() {
        return ".";
    }
    let p = p.trim_end_matches('/');
    if p.is_empty() {
        return "/";
    }
    match p.rfind('/') {
        Some(i) => &p[i + 1..],
        None => p,
    }
}

/// Go `path.Clean`.
pub(crate) fn path_clean(p: &str) -> String {
    String::from_utf8(crate::package::path_clean(p.as_bytes())).expect("clean of UTF-8")
}

/// Go `path.Join`: the elements that are not empty, joined and cleaned.
pub(crate) fn path_join(elems: &[&str]) -> String {
    let parts: Vec<&str> = elems.iter().copied().filter(|e| !e.is_empty()).collect();
    if parts.is_empty() {
        return String::new();
    }
    path_clean(&parts.join("/"))
}

/// Go `sheetRelsName`: the rels part of a part.
pub(crate) fn sheet_rels_name(sheet_part: &str) -> String {
    path_join(&[
        &path_dir(sheet_part),
        "_rels",
        &format!("{}.rels", path_base(sheet_part)),
    ])
}

/// Go `relPath`: `target` relative to `dir` (both part paths).
pub(crate) fn rel_path(dir: &str, target: &str) -> String {
    let dir = path_clean(dir);
    let target = path_clean(target);
    let dir_parts: Vec<&str> = dir.split('/').collect();
    let tgt_parts: Vec<&str> = target.split('/').collect();
    let mut common = 0;
    while common < dir_parts.len()
        && common + 1 < tgt_parts.len()
        && dir_parts[common] == tgt_parts[common]
    {
        common += 1;
    }
    let mut out: Vec<&str> = vec![".."; dir_parts.len() - common];
    out.extend_from_slice(&tgt_parts[common..]);
    path_join(&out)
}

/// Go `strictRels`: `root` binds the strict relationships namespace.
fn strict_rels(root: &Element) -> bool {
    root.attrs
        .iter()
        .any(|a| a.space == "xmlns" && a.value == NS_RELATIONSHIPS_STRICT)
}

/// Go `escapeURL`: the bytes a URI may not hold (space, controls,
/// `" < > \ ^ ` { | }`) percent-escaped; `%` escapes and other text stay.
pub(crate) fn escape_url(u: &str) -> String {
    let mut out = Vec::with_capacity(u.len());
    for &c in u.as_bytes() {
        if c < 0x20 || c == 0x7f || b" \"<>\\^`{|}".contains(&c) {
            out.extend_from_slice(format!("%{c:02X}").as_bytes());
        } else {
            out.push(c);
        }
    }
    String::from_utf8(out).expect("escapes of ASCII bytes")
}

/// Go `xmlEscape`.
pub(super) fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Go `absoluteRange`: `$A$1:$C$5`.
fn absolute_range(r: &Range) -> String {
    let abs = |row: i64, col: i64| format!("${}${row}", column_name(col));
    format!(
        "{}:{}",
        abs(r.start_row, r.start_col),
        abs(r.end_row, r.end_col)
    )
}

/// The root element of an `xmlpart.Parse` of a fragment (a raw rule or
/// filter column), as Go copies it. A fragment with no root element is an
/// error (Go panics on it).
fn fragment_root(raw: &[u8]) -> Result<Element, Error> {
    let part = Part::parse(raw).map_err(|e| Error::Other(part_error_text(&e)))?;
    part.root()
        .cloned()
        .ok_or_else(|| Error::Other("xmlpart: the fragment has no root element".into()))
}

/// Inserts `els` at the schema place of `name` (a placeholder that is then
/// removed), after the old elements with the tag were removed.
fn insert_in_order(root: &mut Element, name: &str, els: Vec<Element>) {
    root.ensure_child_in_order(name, WORKSHEET_ORDER);
    let at = root.index_of(name).expect("just ensured");
    let n = els.len();
    for (k, el) in els.into_iter().enumerate() {
        root.insert_child_at(at + k, el);
    }
    root.remove_at(at + n);
}

/// Go `DateGroupItem.grouping`.
fn grouping(g: &DateGroupItem) -> &str {
    if !g.grouping.is_empty() {
        return &g.grouping;
    }
    for (name, v) in [
        ("second", g.second),
        ("minute", g.minute),
        ("hour", g.hour),
        ("day", g.day),
        ("month", g.month),
    ] {
        if v != 0 {
            return name;
        }
    }
    "year"
}

/// Go `sameFilterCriteria`: equal with the column and the raw form left
/// out.
fn same_filter_criteria(a: &FilterColumn, b: &FilterColumn) -> bool {
    let strip = |c: &FilterColumn| FilterColumn {
        col_id: 0,
        raw: Vec::new(),
        ..c.clone()
    };
    strip(a) == strip(b)
}

impl File {
    /// Go `rawPartCurrent`: the bytes of a part as Save would write it now.
    pub(crate) fn raw_part_current(&self, name: &str) -> Option<Vec<u8>> {
        if self.dirty.contains(name) {
            if let Some(p) = self.parsed.get(name) {
                return Some(p.to_bytes());
            }
        }
        self.raw_part(name)
    }

    /// Go `sheetRelTarget`: the target part of the first relationship of a
    /// type on a sheet, from the current state.
    pub(crate) fn sheet_rel_target(&self, sheet_part: &str, rel_type: &str) -> Option<String> {
        let data = self.raw_part_current(&sheet_rels_name(sheet_part))?;
        let part = Part::parse(&data).ok()?;
        let root = part.root()?;
        let target = kids(root, "Relationship")
            .find(|r| attr_str(r, "Type") == rel_type)
            .map(|r| attr_str(r, "Target"))?;
        Some(path_clean(&path_join(&[&path_dir(sheet_part), &target])))
    }
}

impl SheetEdit<'_> {
    /// Go `sheetRels`: the rels tree of the sheet, for a change (created
    /// when absent).
    fn sheet_rels(&mut self) -> Result<&mut Element, Error> {
        let name = sheet_rels_name(&self.part);
        if !self.file.part_exists(&name) {
            self.file
                .added
                .insert(name.clone(), EMPTY_RELS.as_bytes().to_vec());
        }
        self.file.root_mut(&name)
    }

    /// Go `sheetRelsByID`: the relationships of the sheet by id, from the
    /// current state; targets are not resolved.
    fn sheet_rels_by_id(&self) -> HashMap<String, Relationship> {
        let mut out = HashMap::new();
        let Some(data) = self.file.raw_part_current(&sheet_rels_name(&self.part)) else {
            return out;
        };
        let Ok(part) = Part::parse(&data) else {
            return out;
        };
        let Some(root) = part.root() else {
            return out;
        };
        for ch in root.children_named("Relationship") {
            let r = Relationship {
                id: ch.attr_or("Id", "").into(),
                rel_type: ch.attr_or("Type", "").into(),
                target: ch.attr_or("Target", "").into(),
                target_mode: ch.attr_or("TargetMode", "").into(),
            };
            out.insert(r.id.clone(), r);
        }
        out
    }

    /// Go `addSheetRel`: a relationship to a part on the rels of the sheet;
    /// its id.
    pub(super) fn add_sheet_rel(&mut self, rel_type: &str, target: &str) -> Result<String, Error> {
        let rel_target = rel_path(&path_dir(&self.part), target);
        let rels = self.sheet_rels()?;
        let id = next_rel_id(rels);
        let mut el = Element::new("Relationship");
        el.create_attr("Id", &id);
        el.create_attr("Type", rel_type);
        el.create_attr("Target", &rel_target);
        rels.add_child(el);
        Ok(id)
    }

    /// Go `Comments`: the notes of the sheet.
    pub fn comments(&mut self) -> Vec<Comment> {
        match self.file.sheet_rel_target(&self.part, REL_COMMENTS) {
            Some(target) => parse_comments_part(self.file.raw_part_current(&target).as_deref()),
            None => Vec::new(),
        }
    }

    /// Go `SetComment`: the note of a cell (in place of the one it has),
    /// with the comments and VML parts created on first use.
    pub fn set_comment(&mut self, c: Comment) -> Result<(), Error> {
        if c.row < 1 || c.col < 1 {
            return Err(Error::BadRef(format!("({}, {})", c.row, c.col)));
        }
        let mut comments = self.comments();
        match comments
            .iter_mut()
            .find(|x| x.row == c.row && x.col == c.col)
        {
            Some(x) => *x = c,
            None => comments.push(c),
        }
        self.write_comments(&comments)
    }

    /// Go `RemoveComment`: no change when the cell has no note.
    pub fn remove_comment(&mut self, row: i64, col: i64) -> Result<(), Error> {
        let comments = self.comments();
        let kept: Vec<Comment> = comments
            .iter()
            .filter(|c| c.row != row || c.col != col)
            .cloned()
            .collect();
        if kept.len() == comments.len() {
            return Ok(());
        }
        self.write_comments(&kept)
    }

    fn write_comments(&mut self, comments: &[Comment]) -> Result<(), Error> {
        let (comments_part, vml_part) = self.ensure_comment_parts()?;
        self.file
            .set_part(&comments_part, comments_xml(comments).as_bytes())?;
        self.file.set_part(&vml_part, vml_xml(comments).as_bytes())
    }

    /// Go `ensureCommentParts`: the comments and VML parts of the sheet,
    /// with their relationships, content types and `legacyDrawing`.
    fn ensure_comment_parts(&mut self) -> Result<(String, String), Error> {
        if let Some(target) = self.file.sheet_rel_target(&self.part, REL_COMMENTS) {
            let vml = self
                .file
                .sheet_rel_target(&self.part, REL_VML_DRAWING)
                .unwrap_or_default();
            return Ok((target, vml));
        }
        let mut n = 1;
        while self.file.part_exists(&format!("xl/comments{n}.xml")) {
            n += 1;
        }
        let comments_part = format!("xl/comments{n}.xml");
        let mut v = 1;
        while self
            .file
            .part_exists(&format!("xl/drawings/vmlDrawing{v}.vml"))
        {
            v += 1;
        }
        let vml_part = format!("xl/drawings/vmlDrawing{v}.vml");
        let vml_rel_id = self.add_sheet_rel(REL_VML_DRAWING, &vml_part)?;
        self.add_sheet_rel(REL_COMMENTS, &comments_part)?;

        let ct = self.file.root_mut(CONTENT_TYPES)?;
        let has_vml_default = ct
            .children_named("Default")
            .any(|ch| omnidoc_gostd::equal_fold(ch.attr_or("Extension", ""), "vml"));
        if !has_vml_default {
            let def = ct.create_element("Default");
            def.create_attr("Extension", "vml");
            def.create_attr("ContentType", CT_VML_DRAWING);
        }
        let over = ct.create_element("Override");
        over.create_attr("PartName", &format!("/{comments_part}"));
        over.create_attr("ContentType", CT_COMMENTS);

        let root = self.doc_mut()?;
        let attr = rel_id_attr(root);
        root.ensure_child_in_order("legacyDrawing", WORKSHEET_ORDER)
            .create_attr(&attr, &vml_rel_id);
        Ok((comments_part, vml_part))
    }

    /// Go `Hyperlinks`.
    pub fn hyperlinks(&mut self) -> Vec<Hyperlink> {
        let rels = self.sheet_rels_by_id();
        match self.doc() {
            Ok(root) => parse_hyperlinks(root, &rels),
            Err(_) => Vec::new(),
        }
    }

    /// Go `SetHyperlinks`: these links in place of all the links of the
    /// sheet, each URL with a new external relationship. A URL is stored
    /// with the characters a URI may not hold escaped; one longer than
    /// 2079 characters is refused.
    pub fn set_hyperlinks(&mut self, links: &[Hyperlink]) -> Result<(), Error> {
        let mut refs = Vec::with_capacity(links.len());
        for (i, h) in links.iter().enumerate() {
            let rng = parse_range(&strip_anchors(&h.r#ref))
                .map_err(|e| Error::Other(format!("xlsx: hyperlink {i}: {e}")))?;
            if h.url.is_empty() && h.location.is_empty() {
                return Err(Error::Other(format!(
                    "hyperlink {i} ({rng}): xlsx: a hyperlink needs a URL or a location"
                )));
            }
            let n = h.url.chars().count();
            if n > MAX_HYPERLINK_LEN {
                return Err(Error::Other(format!(
                    "xlsx: hyperlink {i} ({rng}) URL is {n} characters; Excel's limit is {MAX_HYPERLINK_LEN}"
                )));
            }
            refs.push(rng.to_string());
        }
        let rels_by_id = self.sheet_rels_by_id();
        let root = self.doc()?;
        let has_old_links = root.child("hyperlinks").is_some();
        let has_old_rels = rels_by_id.values().any(|r| is_hyperlink_rel(&r.rel_type));
        if links.is_empty() && !has_old_links && !has_old_rels {
            return Ok(());
        }
        let cur = parse_hyperlinks(root, &rels_by_id);
        if !links.is_empty() && cur.len() == links.len() {
            let same = links.iter().zip(&refs).zip(&cur).all(|((h, r), c)| {
                let want = Hyperlink {
                    r#ref: r.clone(),
                    url: escape_url(&h.url),
                    ..h.clone()
                };
                *c == want
            });
            if same {
                return Ok(());
            }
        }
        let link_type = if strict_rels(root) {
            format!("{NS_RELATIONSHIPS_STRICT}/hyperlink")
        } else {
            format!("{NS_RELATIONSHIPS}/hyperlink")
        };

        let need_rels = has_old_rels || links.iter().any(|h| !h.url.is_empty());
        let mut ids = Vec::new();
        if need_rels {
            let rels = self.sheet_rels()?;
            super::remove_children(rels, |ch| {
                ch.tag == "Relationship" && is_hyperlink_rel(ch.attr_or("Type", ""))
            });
            for h in links.iter().filter(|h| !h.url.is_empty()) {
                let id = next_rel_id(rels);
                let rel = rels.create_element("Relationship");
                rel.create_attr("Id", &id);
                rel.create_attr("Type", &link_type);
                rel.create_attr("Target", &escape_url(&h.url));
                rel.create_attr("TargetMode", "External");
                ids.push(id);
            }
        }

        let root = self.doc_mut()?;
        root.remove_child_named("hyperlinks");
        if links.is_empty() {
            return Ok(());
        }
        let mut ids = ids.into_iter();
        let mut id_attr = String::new();
        let mut container = Element::new("hyperlinks");
        for (h, r) in links.iter().zip(&refs) {
            let mut el = Element::new("hyperlink");
            el.create_attr("ref", r);
            if !h.url.is_empty() {
                if id_attr.is_empty() {
                    id_attr = rel_id_attr(root);
                }
                el.create_attr(&id_attr, &ids.next().expect("one id per URL"));
            }
            if !h.location.is_empty() {
                el.create_attr("location", &h.location);
            }
            if !h.tooltip.is_empty() {
                el.create_attr("tooltip", &h.tooltip);
            }
            if !h.display.is_empty() {
                el.create_attr("display", &h.display);
            }
            container.add_child(el);
        }
        insert_in_order(root, "hyperlinks", vec![container]);
        Ok(())
    }

    /// Go `ConditionalFormats`.
    pub fn conditional_formats(&mut self) -> Vec<ConditionalFormatting> {
        let dxfs = self.file.resolved_styles().dxfs.clone();
        match self.doc() {
            Ok(root) => parse_cf(root, &dxfs),
            Err(_) => Vec::new(),
        }
    }

    /// Go `SetConditionalFormats`: these blocks in place of all the blocks
    /// of the sheet, with the priorities 1..N in order. A rule with `raw`
    /// is written as it is (a new `dxfId` when it has a style); a typed
    /// rule is built from its fields.
    pub fn set_conditional_formats(&mut self, cfs: &[ConditionalFormatting]) -> Result<(), Error> {
        self.doc_mut()?;
        let mut blocks = Vec::with_capacity(cfs.len());
        let mut priority = 0;
        let mut first_error = None;
        for cf in cfs {
            let mut cf_el = Element::new("conditionalFormatting");
            if !cf.ranges.is_empty() {
                cf_el.create_attr("sqref", &cf.ranges.join(" "));
            }
            for rule in &cf.rules {
                priority += 1;
                match self.file.cf_rule_element(rule, priority) {
                    Ok(el) => {
                        cf_el.add_child(el);
                    }
                    Err(e) => {
                        first_error = Some(e);
                        break;
                    }
                }
            }
            if first_error.is_some() {
                break;
            }
            blocks.push(cf_el);
        }
        let root = self.doc_mut()?;
        super::remove_children(root, |e| e.tag == "conditionalFormatting");
        if cfs.is_empty() {
            return Ok(());
        }
        // Go has inserted the placeholder and the blocks before the failing
        // rule when it returns the error.
        insert_in_order_keep(root, "conditionalFormatting", blocks, first_error.is_some());
        match first_error {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }

    /// Go `AutoFilter`.
    pub fn auto_filter(&mut self) -> Option<AutoFilter> {
        let dxfs = self.file.resolved_styles().dxfs.clone();
        parse_auto_filter(self.doc().ok()?, &dxfs)
    }

    /// Go `SetAutoFilter`: this filter in place of the filter of the sheet,
    /// and the hidden `_xlnm._FilterDatabase` name of the sheet set to its
    /// range. `None` removes the filter and the name.
    pub fn set_auto_filter(&mut self, af: Option<&AutoFilter>) -> Result<(), Error> {
        let has_old = self.doc()?.child("autoFilter").is_some();
        let Some(af) = af else {
            if !has_old {
                return Ok(());
            }
            let root = self.doc_mut()?;
            root.remove_child_named("autoFilter");
            if let Some(pr) = root.child_mut("sheetPr") {
                pr.remove_attr("filterMode");
            }
            return self.set_filter_database(None);
        };
        let rng =
            parse_range(&strip_anchors(&af.r#ref)).map_err(|e| Error::Other(e.to_string()))?;
        let el = self.file.auto_filter_element(af, &rng)?;
        let same = self.doc()?.child("autoFilter").is_some_and(|old| {
            let mut norm = old.clone();
            if let Some(r) = norm.attr("ref").map(strip_anchors) {
                norm.create_attr("ref", &r);
            }
            equal(&norm, &el)
        });
        if same {
            return self.set_filter_database(Some(&rng));
        }
        let root = self.doc_mut()?;
        root.remove_child_named("autoFilter");
        insert_in_order(root, "autoFilter", vec![el]);
        self.set_filter_database(Some(&rng))
    }

    /// Go `setFilterDatabase`: the `_xlnm._FilterDatabase` name of the
    /// sheet set to the absolute range, or removed.
    fn set_filter_database(&mut self, rng: Option<&Range>) -> Result<(), Error> {
        let name = self.name().to_string();
        let idx = self.file.sheet_index(&name)?.to_string();
        let wb = self.file.root(WORKBOOK)?;
        let existing = wb.child("definedNames").and_then(|dn| {
            dn.children_named("definedName")
                .position(|el| {
                    el.attr_or("name", "") == FILTER_DATABASE_NAME
                        && el.attr_or("localSheetId", "") == idx
                })
                .map(|i| {
                    (
                        i,
                        dn.children_named("definedName")
                            .nth(i)
                            .expect("found")
                            .text(),
                    )
                })
        });
        let refers_to = match rng {
            None if existing.is_none() => return Ok(()),
            None => String::new(),
            Some(r) => {
                let t = format!("{}!{}", quote_sheet_name(&name), absolute_range(r));
                if existing.as_ref().is_some_and(|(_, text)| text.trim() == t) {
                    return Ok(());
                }
                t
            }
        };
        let root = self.file.root_mut(WORKBOOK)?;
        let dn = root.ensure_child_in_order("definedNames", WORKBOOK_ORDER);
        let at = existing.map(|(i, _)| dn.indices_named("definedName")[i]);
        if rng.is_none() {
            if let Some(at) = at {
                dn.remove_at(at);
            }
            if dn.elements().next().is_none() {
                root.remove_child_named("definedNames");
            }
            return Ok(());
        }
        let el = match at {
            Some(at) => dn.element_at_mut(at),
            None => {
                let el = dn.create_element("definedName");
                el.create_attr("name", FILTER_DATABASE_NAME);
                el.create_attr("localSheetId", &idx);
                el.create_attr("hidden", "1");
                el
            }
        };
        el.set_text(&refers_to);
        Ok(())
    }
}

/// `insert_in_order`, or, when `keep` is set, the blocks with the
/// placeholder left in place (the state of Go after an error).
fn insert_in_order_keep(root: &mut Element, name: &str, els: Vec<Element>, keep: bool) {
    if !keep {
        insert_in_order(root, name, els);
        return;
    }
    root.ensure_child_in_order(name, WORKSHEET_ORDER);
    let at = root.index_of(name).expect("just ensured");
    for (k, el) in els.into_iter().enumerate() {
        root.insert_child_at(at + k, el);
    }
}

impl File {
    /// Go `cfRuleElement`.
    fn cf_rule_element(&mut self, rule: &CfRule, priority: i64) -> Result<Element, Error> {
        if !rule.raw.is_empty() {
            let mut el = fragment_root(&rule.raw)?;
            if let Some(st) = &rule.style {
                let id = self.dxf_id(st)?;
                el.create_attr("dxfId", &id.to_string());
            }
            el.create_attr("priority", &priority.to_string());
            return Ok(el);
        }
        let mut el = Element::new("cfRule");
        if !rule.rule_type.is_empty() {
            el.create_attr("type", &rule.rule_type);
        }
        if let Some(st) = &rule.style {
            let id = self.dxf_id(st)?;
            el.create_attr("dxfId", &id.to_string());
        }
        el.create_attr("priority", &priority.to_string());
        if rule.stop_if_true {
            el.create_attr("stopIfTrue", "1");
        }
        if !rule.operator.is_empty() {
            el.create_attr("operator", &rule.operator);
        }
        if !rule.text.is_empty() {
            el.create_attr("text", &rule.text);
        }
        for f in &rule.formulas {
            el.create_element("formula").set_text(f);
        }
        Ok(el)
    }

    /// Go `autoFilterElement`.
    fn auto_filter_element(&mut self, af: &AutoFilter, rng: &Range) -> Result<Element, Error> {
        let mut el = Element::new("autoFilter");
        el.create_attr("ref", &rng.to_string());
        let width = rng.end_col - rng.start_col + 1;
        let mut seen = std::collections::HashSet::new();
        for (i, col) in af.columns.iter().enumerate() {
            if col.col_id < 0 || col.col_id >= width {
                return Err(Error::Other(format!(
                    "xlsx: filter column {i}: ColID {} is outside the {width} columns of {rng}",
                    col.col_id
                )));
            }
            if !seen.insert(col.col_id) {
                return Err(Error::Other(format!(
                    "xlsx: filter column {i}: ColID {} is already filtered",
                    col.col_id
                )));
            }
            let ch = self
                .filter_column_element(col)
                .map_err(|e| Error::Other(format!("xlsx: filter column {i}: {e}")))?;
            el.add_child(ch);
        }
        for raw in &af.extra {
            el.add_child(fragment_root(raw)?);
        }
        Ok(el)
    }

    /// Go `filterColumnElement`: the raw form while the typed fields still
    /// say what it says, else the element from the typed fields.
    fn filter_column_element(&mut self, col: &FilterColumn) -> Result<Element, Error> {
        if !col.raw.is_empty() {
            let mut el = fragment_root(&col.raw)?;
            let dxfs = self.resolved_styles().dxfs.clone();
            if same_filter_criteria(&parse_filter_column(&el, &dxfs), col) {
                el.create_attr("colId", &col.col_id.to_string());
                return Ok(el);
            }
        }
        let filters = !col.values.is_empty() || col.blank || !col.date_groups.is_empty();
        let kinds = usize::from(filters)
            + [
                col.custom.is_some(),
                col.top10.is_some(),
                col.dynamic.is_some(),
                col.color.is_some(),
                col.icon.is_some(),
            ]
            .iter()
            .filter(|&&b| b)
            .count();
        if kinds > 1 {
            return Err(Error::Other(
                "xlsx: a filter column sets more than one filter kind".into(),
            ));
        }
        let general = crate::numfmt::general;
        let mut el = Element::new("filterColumn");
        el.create_attr("colId", &col.col_id.to_string());
        if col.hidden_button {
            el.create_attr("hiddenButton", "1");
        }
        if filters {
            let fe = el.create_element("filters");
            if col.blank {
                fe.create_attr("blank", "1");
            }
            for v in &col.values {
                fe.create_element("filter").create_attr("val", v);
            }
            for g in &col.date_groups {
                let ge = fe.create_element("dateGroupItem");
                ge.create_attr("year", &g.year.to_string());
                for (name, v) in [
                    ("month", g.month),
                    ("day", g.day),
                    ("hour", g.hour),
                    ("minute", g.minute),
                    ("second", g.second),
                ] {
                    if v != 0 {
                        ge.create_attr(name, &v.to_string());
                    }
                }
                ge.create_attr("dateTimeGrouping", grouping(g));
            }
        } else if let Some(c) = &col.custom {
            let n = c.filters.len();
            if !(1..=2).contains(&n) {
                return Err(Error::Other(format!(
                    "xlsx: customFilters holds {n} comparisons; the schema allows 1 or 2"
                )));
            }
            let ce = el.create_element("customFilters");
            if c.and {
                ce.create_attr("and", "1");
            }
            for f in &c.filters {
                let cfe = ce.create_element("customFilter");
                if !f.operator.is_empty() && f.operator != "equal" {
                    cfe.create_attr("operator", &f.operator);
                }
                cfe.create_attr("val", &f.val);
            }
        } else if let Some(t) = &col.top10 {
            let te = el.create_element("top10");
            if t.bottom {
                te.create_attr("top", "0");
            }
            if t.percent {
                te.create_attr("percent", "1");
            }
            te.create_attr("val", &general(t.val));
            if let Some(v) = t.filter_val {
                te.create_attr("filterVal", &general(v));
            }
        } else if let Some(d) = &col.dynamic {
            let de = el.create_element("dynamicFilter");
            de.create_attr("type", &d.filter_type);
            if let Some(v) = d.val {
                de.create_attr("val", &general(v));
            }
            if let Some(v) = d.max_val {
                de.create_attr("maxVal", &general(v));
            }
        } else if let Some(c) = &col.color {
            let dxf = match &c.style {
                Some(st) => Some(self.dxf_id(st)?),
                None => None,
            };
            let ce = el.create_element("colorFilter");
            if let Some(id) = dxf {
                ce.create_attr("dxfId", &id.to_string());
            }
            if c.font_color {
                ce.create_attr("cellColor", "0");
            }
        } else if let Some(ic) = &col.icon {
            let ie = el.create_element("iconFilter");
            ie.create_attr("iconSet", &ic.icon_set);
            if let Some(id) = ic.icon_id {
                ie.create_attr("iconId", &id.to_string());
            }
        }
        Ok(el)
    }
}

/// Go `commentsXML`.
fn comments_xml(comments: &[Comment]) -> String {
    let mut authors: Vec<&str> = Vec::new();
    let mut author_id: HashMap<&str, usize> = HashMap::new();
    for c in comments {
        if !author_id.contains_key(c.author.as_str()) {
            author_id.insert(&c.author, authors.len());
            authors.push(&c.author);
        }
    }
    let mut sb = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n");
    sb.push_str(&format!("<comments xmlns=\"{COMMENTS_NS_MAIN}\"><authors>"));
    for a in &authors {
        sb.push_str(&format!("<author>{}</author>", xml_escape(a)));
    }
    sb.push_str("</authors><commentList>");
    for c in comments {
        sb.push_str(&format!(
            "<comment ref=\"{}\" authorId=\"{}\">",
            crate::coords::cell_ref(c.row, c.col),
            author_id[c.author.as_str()]
        ));
        sb.push_str(&format!(
            "<text><t xml:space=\"preserve\">{}</t></text></comment>",
            xml_escape(&c.text)
        ));
    }
    sb.push_str("</commentList></comments>\n");
    sb
}

/// Go `vmlXML`: one hidden note shape for each note.
fn vml_xml(comments: &[Comment]) -> String {
    let mut sb = String::from("<xml xmlns:v=\"urn:schemas-microsoft-com:vml\" xmlns:o=\"urn:schemas-microsoft-com:office:office\" xmlns:x=\"urn:schemas-microsoft-com:office:excel\">\n");
    sb.push_str(
        "<o:shapelayout v:ext=\"edit\"><o:idmap v:ext=\"edit\" data=\"1\"/></o:shapelayout>\n",
    );
    sb.push_str("<v:shapetype id=\"_x0000_t202\" coordsize=\"21600,21600\" o:spt=\"202\" path=\"m,l,21600r21600,l21600,xe\"><v:stroke joinstyle=\"miter\"/><v:path gradientshapeok=\"t\" o:connecttype=\"rect\"/></v:shapetype>\n");
    for (i, c) in comments.iter().enumerate() {
        let (row0, col0) = (c.row.wrapping_sub(1), c.col.wrapping_sub(1));
        sb.push_str(&format!(
            "<v:shape id=\"_x0000_s{}\" type=\"#_x0000_t202\" style=\"position:absolute;margin-left:80pt;margin-top:{}pt;width:108pt;height:60pt;z-index:{};visibility:hidden\" fillcolor=\"#ffffe1\" o:insetmode=\"auto\">",
            1025 + i,
            row0.wrapping_mul(14).wrapping_add(2),
            i + 1
        ));
        sb.push_str("<v:fill color2=\"#ffffe1\"/><v:shadow on=\"t\" color=\"black\" obscured=\"t\"/><v:path o:connecttype=\"none\"/><v:textbox style=\"mso-direction-alt:auto\"/>");
        sb.push_str(&format!(
            "<x:ClientData ObjectType=\"Note\"><x:MoveWithCells/><x:SizeWithCells/><x:AutoFill>False</x:AutoFill><x:Row>{row0}</x:Row><x:Column>{col0}</x:Column></x:ClientData>"
        ));
        sb.push_str("</v:shape>\n");
    }
    sb.push_str("</xml>\n");
    sb
}
