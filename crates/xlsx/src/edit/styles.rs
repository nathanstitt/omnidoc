//! Style changes through the editor. A patch copies
//! the records of the current style, changes only the leaves it names,
//! and reuses an equal record when there is one, so the facets that the
//! editor does not model stay.

use super::sheet::{check_cell, check_col, check_row, ensure_cell, find_cell, SheetEdit};
use super::{next_free_id, next_rel_id, File, CONTENT_TYPES, MINIMAL_STYLES, WORKBOOK_RELS};
use crate::dom::{equal, Element};
use crate::parse::{on_off, StyleTable};
use crate::{numfmt, Border, Color, Error, Fill, Font, Style};

const STYLES: &str = "xl/styles.xml";
const REL_STYLES: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles";

/// The child sequence of `CT_Stylesheet`.
const STYLE_SHEET_ORDER: &[&str] = &[
    "numFmts",
    "fonts",
    "fills",
    "borders",
    "cellStyleXfs",
    "cellXfs",
    "cellStyles",
    "dxfs",
    "tableStyles",
    "colors",
    "extLst",
];

/// The child sequence of `CT_Font` that Excel writes.
const FONT_CHILD_ORDER: &[&str] = &[
    "b",
    "i",
    "strike",
    "condense",
    "extend",
    "outline",
    "shadow",
    "u",
    "vertAlign",
    "sz",
    "color",
    "name",
    "family",
    "charset",
    "scheme",
];

const PATTERN_FILL_ORDER: &[&str] = &["fgColor", "bgColor"];
const BORDER_EDGE_ORDER: &[&str] = &[
    "left",
    "right",
    "top",
    "bottom",
    "diagonal",
    "vertical",
    "horizontal",
];
const XF_CHILD_ORDER: &[&str] = &["alignment", "protection", "extLst"];

/// A partial style change: `None` leaves a facet as it is.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StylePatch {
    pub font: Option<FontPatch>,
    pub fill: Option<FillPatch>,
    pub alignment: Option<AlignmentPatch>,
    pub border: Option<BorderPatch>,
    /// The format code; "" is General (id 0).
    pub num_fmt: Option<String>,
}

/// The font leaves of a patch. An empty string removes the leaf.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FontPatch {
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub strike: Option<bool>,
    /// The `u` style ("single", "double", …).
    pub underline: Option<String>,
    pub size: Option<f64>,
    pub name: Option<String>,
    /// "RRGGBB".
    pub color: Option<String>,
}

/// The pattern fill of a patch. A pattern of "" is no fill.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FillPatch {
    pub pattern: Option<String>,
    /// "RRGGBB".
    pub fg: Option<String>,
    pub bg: Option<String>,
}

/// The alignment of a patch ("" removes an axis; `false` removes the wrap).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AlignmentPatch {
    pub horizontal: Option<String>,
    pub vertical: Option<String>,
    pub wrap_text: Option<bool>,
}

/// The four edges of a patch.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BorderPatch {
    pub top: Option<EdgePatch>,
    pub right: Option<EdgePatch>,
    pub bottom: Option<EdgePatch>,
    pub left: Option<EdgePatch>,
}

/// One edge: a style and colour, or `clear` to remove the edge.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EdgePatch {
    /// The OOXML edge style ("thin", "medium", "dashed", …).
    pub style: Option<String>,
    /// "RRGGBB".
    pub color: Option<String>,
    pub clear: bool,
}

impl StylePatch {
    fn is_empty(&self) -> bool {
        self.font.is_none()
            && self.fill.is_none()
            && self.alignment.is_none()
            && self.border.is_none()
            && self.num_fmt.is_none()
    }
}

/// An integer attribute: 0 when it is absent or not a number.
fn attr_int(el: &Element, name: &str) -> i64 {
    crate::parse::int_or_limit(el.attr_or(name, "0"))
}

impl File {
    /// The style table of the current styles tree,
    /// built again after each change through `styles_root`.
    pub(crate) fn resolved_styles(&mut self) -> &StyleTable {
        if self
            .style_cache
            .as_ref()
            .is_none_or(|(g, _)| *g != self.style_gen)
        {
            let data = match self.parsed.get(STYLES) {
                Some(p) => Some(p.to_bytes()),
                None => self.raw_part(STYLES),
            };
            self.style_cache = Some((self.style_gen, crate::parse::parse_styles(data.as_deref())));
        }
        &self.style_cache.as_ref().expect("set above").1
    }

    /// The default font of the workbook (the font of the Normal style).
    pub fn default_font(&mut self) -> Font {
        self.resolved_styles().default_font.clone()
    }

    /// The styles tree for a change (a styles part is
    /// added when the workbook has none).
    pub(super) fn styles_root(&mut self) -> Result<&mut Element, Error> {
        if !self.part_exists(STYLES) {
            self.add_styles_part()?;
        }
        self.root_mut(STYLES)?;
        self.style_gen += 1;
        self.root_mut(STYLES)
    }

    /// Adds the minimal `xl/styles.xml` with its relationship and content
    /// type.
    fn add_styles_part(&mut self) -> Result<(), Error> {
        self.root_mut(WORKBOOK_RELS)?;
        self.root_mut(CONTENT_TYPES)?;
        self.set_part(STYLES, MINIMAL_STYLES.as_bytes())?;
        let rels = self.root_mut(WORKBOOK_RELS)?;
        rels.create_element("Relationship");
        let id = next_rel_id(rels);
        let rel = rels.elements_mut().last().expect("just added");
        rel.create_attr("Id", &id);
        rel.create_attr("Type", REL_STYLES);
        rel.create_attr("Target", "styles.xml");
        let over = self.root_mut(CONTENT_TYPES)?.create_element("Override");
        over.create_attr("PartName", "/xl/styles.xml");
        over.create_attr(
            "ContentType",
            "application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml",
        );
        self.style_gen += 1;
        Ok(())
    }

    /// Applies the patch to a copy of xf `cur`, and gives the index of an
    /// equal xf or of the added one.
    fn patch_xf(&mut self, cur: i64, p: &StylePatch) -> Result<i64, Error> {
        let root = self.styles_root()?;
        let cell_xfs = root.ensure_child_in_order("cellXfs", STYLE_SHEET_ORDER);
        let mut xf = usize::try_from(cur)
            .ok()
            .and_then(|i| cell_xfs.children_named("xf").nth(i))
            .cloned()
            .unwrap_or_else(default_xf);
        if let Some(fp) = &p.font {
            let id = patch_style_record(root, "fonts", "font", attr_int(&xf, "fontId"), |f| {
                apply_font_patch(f, fp)
            });
            xf.create_attr("fontId", &id.to_string());
            xf.create_attr("applyFont", "1");
        }
        if let Some(fp) = &p.fill {
            let id = patch_style_record(root, "fills", "fill", attr_int(&xf, "fillId"), |f| {
                apply_fill_patch(f, fp)
            });
            xf.create_attr("fillId", &id.to_string());
            xf.create_attr("applyFill", "1");
        }
        if let Some(bp) = &p.border {
            let id =
                patch_style_record(root, "borders", "border", attr_int(&xf, "borderId"), |b| {
                    apply_border_patch(b, bp)
                });
            xf.create_attr("borderId", &id.to_string());
            xf.create_attr("applyBorder", "1");
        }
        if let Some(ap) = &p.alignment {
            apply_alignment_patch(&mut xf, ap);
            xf.create_attr("applyAlignment", "1");
        }
        if let Some(code) = &p.num_fmt {
            let id = num_fmt_id_for(root, code);
            xf.create_attr("numFmtId", &id.to_string());
            if id != 0 {
                xf.create_attr("applyNumberFormat", "1");
            } else {
                xf.remove_attr("applyNumberFormat");
            }
        }
        let cell_xfs = root.ensure_child_in_order("cellXfs", STYLE_SHEET_ORDER);
        Ok(dedupe_append(cell_xfs, "xf", xf))
    }

    /// Finds or adds the records of a whole style, and gives the index of
    /// its xf.
    fn xf_for_style(&mut self, st: &Style) -> Result<i64, Error> {
        let root = self.styles_root()?;
        root.ensure_child_in_order("cellXfs", STYLE_SHEET_ORDER);
        let fonts = root.ensure_child_in_order("fonts", STYLE_SHEET_ORDER);
        let font_id = dedupe_append(fonts, "font", build_font(&st.font));
        let fills = root.ensure_child_in_order("fills", STYLE_SHEET_ORDER);
        let fill_id = dedupe_append(fills, "fill", build_fill(&st.fill));
        let borders = root.ensure_child_in_order("borders", STYLE_SHEET_ORDER);
        let border_id = dedupe_append(borders, "border", build_border(&st.border));
        let num_id = if st.num_fmt.is_empty() {
            st.num_fmt_id
        } else {
            num_fmt_id_for(root, &st.num_fmt)
        };
        let mut xf = default_xf();
        xf.create_attr("numFmtId", &num_id.to_string());
        xf.create_attr("fontId", &font_id.to_string());
        xf.create_attr("fillId", &fill_id.to_string());
        xf.create_attr("borderId", &border_id.to_string());
        if font_id != 0 {
            xf.create_attr("applyFont", "1");
        }
        if fill_id != 0 {
            xf.create_attr("applyFill", "1");
        }
        if border_id != 0 {
            xf.create_attr("applyBorder", "1");
        }
        if num_id != 0 {
            xf.create_attr("applyNumberFormat", "1");
        }
        let a = &st.alignment;
        if *a != crate::Alignment::default() {
            let al = xf.create_element("alignment");
            if !a.horizontal.is_empty() {
                al.create_attr("horizontal", &a.horizontal);
            }
            if !a.vertical.is_empty() {
                al.create_attr("vertical", &a.vertical);
            }
            if a.wrap_text {
                al.create_attr("wrapText", "1");
            }
            if a.indent != 0 {
                al.create_attr("indent", &a.indent.to_string());
            }
            if a.text_rotation != 0 {
                al.create_attr("textRotation", &a.text_rotation.to_string());
            }
            if a.shrink_to_fit {
                al.create_attr("shrinkToFit", "1");
            }
            xf.create_attr("applyAlignment", "1");
        }
        if let Some(pr) = &st.protection {
            let pe = xf.create_element("protection");
            if !pr.locked {
                pe.create_attr("locked", "0");
            }
            if pr.hidden {
                pe.create_attr("hidden", "1");
            }
            xf.create_attr("applyProtection", "1");
        }
        let cell_xfs = root.ensure_child_in_order("cellXfs", STYLE_SHEET_ORDER);
        Ok(dedupe_append(cell_xfs, "xf", xf))
    }
}

impl File {
    /// The index of an equal differential format in `dxfs`,
    /// or of the one added.
    pub(super) fn dxf_id(&mut self, st: &Style) -> Result<i64, Error> {
        let root = self.styles_root()?;
        let dxfs = root.ensure_child_in_order("dxfs", STYLE_SHEET_ORDER);
        Ok(dedupe_append(dxfs, "dxf", build_dxf(st)))
    }
}

/// A `dxf` element with only the facets that the style declares.
fn build_dxf(st: &Style) -> Element {
    let mut dxf = Element::new("dxf");
    let font = &st.font;
    if *font != Font::default() {
        let fe = dxf.create_element("font");
        if font.bold {
            fe.create_element("b");
        }
        if font.italic {
            fe.create_element("i");
        }
        if font.strike {
            fe.create_element("strike");
        }
        if !font.underline.is_empty() {
            fe.create_element("u").create_attr("val", &font.underline);
        }
        if !color_empty(&font.color) {
            build_color_attrs(fe.create_element("color"), &font.color);
        }
        if font.size != 0.0 {
            fe.create_element("sz")
                .create_attr("val", &numfmt::general(font.size));
        }
        if !font.name.is_empty() {
            fe.create_element("name").create_attr("val", &font.name);
        }
    }
    let fill = &st.fill;
    if !fill.pattern.is_empty() || !color_empty(&fill.fg) || !color_empty(&fill.bg) {
        let pf = dxf.create_element("fill").create_element("patternFill");
        if !fill.pattern.is_empty() {
            pf.create_attr("patternType", &fill.pattern);
        }
        if !color_empty(&fill.fg) {
            build_color_attrs(pf.create_element("fgColor"), &fill.fg);
        }
        if !color_empty(&fill.bg) {
            build_color_attrs(pf.create_element("bgColor"), &fill.bg);
        }
    }
    if st.border != Border::default() {
        dxf.add_child(build_border(&st.border));
    }
    dxf
}

impl SheetEdit<'_> {
    /// The resolved style of an xf (with the edits).
    fn style_at(&mut self, xf: i64) -> Style {
        (*self.file.resolved_styles().style_for(xf)).clone()
    }

    /// The resolved style of a cell.
    pub fn cell_style(&mut self, row: i64, col: i64) -> Style {
        let id = self.cell(row, col).style_id;
        self.style_at(id)
    }

    /// The `s` of a cell, created when absent, and whether it had one.
    pub(super) fn cell_style_index(&mut self, row: i64, col: i64) -> Result<(i64, bool), Error> {
        check_cell(row, col)?;
        let row_el = self.ensure_row(row)?;
        let c = ensure_cell(row_el, row, col);
        Ok((attr_int(c, "s"), c.has_attr("s")))
    }

    pub(super) fn set_cell_s(&mut self, row: i64, col: i64, s: i64) -> Result<(), Error> {
        let row_el = self.ensure_row(row)?;
        if let Some(i) = find_cell(row_el, row, col) {
            super::found_mut(row_el, i).create_attr("s", &s.to_string());
        }
        Ok(())
    }

    /// Applies the patch over the style of a cell. A cell out of the sheet
    /// is an error.
    pub fn patch_cell_style(&mut self, row: i64, col: i64, p: &StylePatch) -> Result<(), Error> {
        check_cell(row, col)?;
        if p.is_empty() {
            return Ok(());
        }
        let (cur, has) = self.cell_style_index(row, col)?;
        let next = self.file.patch_xf(cur, p)?;
        if next != cur || !has {
            self.set_cell_s(row, col, next)?;
        }
        Ok(())
    }

    /// Gives a cell exactly this style (the facets of the old style
    /// that it does not have go). A cell out of the sheet is an error.
    pub fn set_cell_style(&mut self, row: i64, col: i64, st: &Style) -> Result<(), Error> {
        self.cell_style_index(row, col)?;
        let idx = self.file.xf_for_style(st)?;
        self.set_cell_s(row, col, idx)
    }

    /// The style of a row with `customFormat`; `None` for another row.
    pub fn row_style(&mut self, row: i64) -> Option<Style> {
        let el = self.find_row(row)?;
        if !on_off(el.attr_or("customFormat", "")) {
            return None;
        }
        let xf = attr_int(el, "s");
        Some(self.style_at(xf))
    }

    /// Applies the patch over the style of a row (the default style when
    /// the row has no `customFormat`). A row out of the sheet is an error.
    pub fn patch_row_style(&mut self, row: i64, p: &StylePatch) -> Result<(), Error> {
        check_row(row)?;
        if p.is_empty() {
            return Ok(());
        }
        let el = self.ensure_row(row)?;
        let cur = if on_off(el.attr_or("customFormat", "")) {
            attr_int(el, "s")
        } else {
            0
        };
        let next = self.file.patch_xf(cur, p)?;
        self.set_row_style_index(row, next)
    }

    /// Gives a row exactly this style, with `customFormat`. A row out of
    /// the sheet is an error.
    pub fn set_row_style(&mut self, row: i64, st: &Style) -> Result<(), Error> {
        self.ensure_row(row)?;
        let idx = self.file.xf_for_style(st)?;
        self.set_row_style_index(row, idx)
    }

    /// Gives a column exactly this style: the blank places of the column
    /// take it. A column out of the sheet is an error.
    pub fn set_col_style(&mut self, col: i64, st: &Style) -> Result<(), Error> {
        check_col(col)?;
        let idx = self.file.xf_for_style(st)?;
        self.set_col_style_index(col, idx)
    }

    fn set_row_style_index(&mut self, row: i64, idx: i64) -> Result<(), Error> {
        let el = self.ensure_row(row)?;
        el.create_attr("s", &idx.to_string());
        el.create_attr("customFormat", "1");
        Ok(())
    }

    /// Removes the style and `customFormat` of a row. A row out of the
    /// sheet is an error.
    pub fn clear_row_style(&mut self, row: i64) -> Result<(), Error> {
        check_row(row)?;
        if self.find_row(row).is_none() {
            return Ok(());
        }
        let el = self.ensure_row(row)?;
        el.remove_attr("s");
        el.remove_attr("customFormat");
        Ok(())
    }
}

/// Applies `edit` to a copy of record `id` of a table, and gives the index
/// of an equal record or of the added one.
fn patch_style_record(
    root: &mut Element,
    table: &str,
    tag: &str,
    id: i64,
    edit: impl FnOnce(&mut Element),
) -> i64 {
    let container = root.ensure_child_in_order(table, STYLE_SHEET_ORDER);
    let mut rec = usize::try_from(id)
        .ok()
        .and_then(|i| container.children_named(tag).nth(i))
        .cloned()
        .unwrap_or_else(|| default_style_record(tag));
    edit(&mut rec);
    dedupe_append(container, tag, rec)
}

/// An empty style record: a fill with no pattern, a border with five empty
/// edges, else an element with no content.
fn default_style_record(tag: &str) -> Element {
    let mut el = Element::new(tag);
    match tag {
        "fill" => el
            .create_element("patternFill")
            .create_attr("patternType", "none"),
        "border" => {
            for edge in ["left", "right", "top", "bottom", "diagonal"] {
                el.create_element(edge);
            }
        }
        _ => {}
    }
    el
}

/// An xf with format, font, fill and border 0.
fn default_xf() -> Element {
    let mut xf = Element::new("xf");
    for k in ["numFmtId", "fontId", "fillId", "borderId"] {
        xf.create_attr(k, "0");
    }
    xf
}

/// The index of an equal record, or of `el` appended
/// (with the `count` of the container).
fn dedupe_append(container: &mut Element, tag: &str, el: Element) -> i64 {
    let n = container.children_named(tag).count();
    if let Some(i) = container.children_named(tag).position(|e| equal(e, &el)) {
        return i as i64;
    }
    container.add_child(el);
    container.create_attr("count", &(n + 1).to_string());
    n as i64
}

/// Makes a flag child (`<b/>`, `<i/>`, …) present or absent.
fn set_toggle_child(font: &mut Element, name: &str, on: bool) {
    if on {
        font.ensure_child_in_order(name, FONT_CHILD_ORDER);
    } else {
        font.remove_child_named(name);
    }
}

/// Sets the child `<name val="…"/>`; "" removes it.
fn set_val_child(font: &mut Element, name: &str, val: &str, order: &[&str]) {
    if val.is_empty() {
        font.remove_child_named(name);
        return;
    }
    font.ensure_child_in_order(name, order)
        .create_attr("val", val);
}

/// Sets an explicit RGB colour in place of an indexed or
/// theme colour ("" removes the colour).
fn set_color_child(parent: &mut Element, name: &str, rgb: &str, order: &[&str]) {
    if rgb.is_empty() {
        parent.remove_child_named(name);
        return;
    }
    let el = parent.ensure_child_in_order(name, order);
    for k in ["indexed", "theme", "tint", "auto"] {
        el.remove_attr(k);
    }
    el.create_attr("rgb", &format!("FF{}", omnidoc_xml::case::to_upper(rgb)));
}

fn apply_font_patch(font: &mut Element, p: &FontPatch) {
    if let Some(b) = p.bold {
        set_toggle_child(font, "b", b);
    }
    if let Some(b) = p.italic {
        set_toggle_child(font, "i", b);
    }
    if let Some(b) = p.strike {
        set_toggle_child(font, "strike", b);
    }
    if let Some(u) = &p.underline {
        if u.is_empty() {
            set_toggle_child(font, "u", false);
        } else {
            font.ensure_child_in_order("u", FONT_CHILD_ORDER)
                .create_attr("val", u);
        }
    }
    if let Some(sz) = p.size {
        set_val_child(font, "sz", &numfmt::general(sz), FONT_CHILD_ORDER);
    }
    if let Some(name) = &p.name {
        set_val_child(font, "name", name, FONT_CHILD_ORDER);
    }
    if let Some(c) = &p.color {
        set_color_child(font, "color", c, FONT_CHILD_ORDER);
    }
}

fn apply_fill_patch(fill: &mut Element, p: &FillPatch) {
    // The first child with the local tag `patternFill`.
    let pf = match fill.index_of("patternFill") {
        Some(i) => super::found_mut(fill, i),
        None => fill.create_element("patternFill"),
    };
    if let Some(pattern) = &p.pattern {
        if pattern.is_empty() {
            pf.create_attr("patternType", "none");
            for name in PATTERN_FILL_ORDER {
                pf.remove_child_named(name);
            }
        } else {
            pf.create_attr("patternType", pattern);
        }
    }
    if let Some(c) = &p.fg {
        set_color_child(pf, "fgColor", c, PATTERN_FILL_ORDER);
    }
    if let Some(c) = &p.bg {
        set_color_child(pf, "bgColor", c, PATTERN_FILL_ORDER);
    }
}

fn apply_border_patch(border: &mut Element, p: &BorderPatch) {
    let mut apply = |name: &str, ep: &Option<EdgePatch>| {
        let Some(ep) = ep else {
            return;
        };
        let edge = border.ensure_child_in_order(name, BORDER_EDGE_ORDER);
        if ep.clear {
            edge.remove_attr("style");
            edge.children
                .retain(|n| !matches!(n, crate::dom::Node::Element(_)));
            return;
        }
        if let Some(s) = &ep.style {
            if s.is_empty() {
                edge.remove_attr("style");
            } else {
                edge.create_attr("style", s);
            }
        }
        if let Some(c) = &ep.color {
            set_color_child(edge, "color", c, &[]);
        }
    };
    apply("top", &p.top);
    apply("right", &p.right);
    apply("bottom", &p.bottom);
    apply("left", &p.left);
}

fn apply_alignment_patch(xf: &mut Element, p: &AlignmentPatch) {
    let al = xf.ensure_child_in_order("alignment", XF_CHILD_ORDER);
    for (attr, v) in [("horizontal", &p.horizontal), ("vertical", &p.vertical)] {
        match v.as_deref() {
            None => {}
            Some("") => al.remove_attr(attr),
            Some(v) => al.create_attr(attr, v),
        }
    }
    match p.wrap_text {
        Some(true) => al.create_attr("wrapText", "1"),
        Some(false) => al.remove_attr("wrapText"),
        None => {}
    }
    if al.attrs.is_empty() && al.elements().next().is_none() {
        xf.remove_child_named("alignment");
    }
}

/// The builtin id of a format code: 0 for "" and General, else the lowest builtin id
/// with the code; `None` for a custom code.
pub(super) fn builtin_num_fmt_id(code: &str) -> Option<i64> {
    if code.is_empty() || code.eq_ignore_ascii_case("General") {
        return Some(0);
    }
    (1..=49).find(|&id| numfmt::builtin(id) == Some(code))
}

/// The id of a format code: a builtin id, the id of a custom format with
/// the code, or a new custom format with an id from 164.
pub(super) fn num_fmt_id_for(root: &mut Element, code: &str) -> i64 {
    if let Some(id) = builtin_num_fmt_id(code) {
        return id;
    }
    let mut used = Vec::new();
    match root.child("numFmts") {
        Some(nfs) => {
            for nf in nfs.children_named("numFmt") {
                let id = attr_int(nf, "numFmtId");
                if nf.attr_or("formatCode", "") == code {
                    return id;
                }
                used.push(id);
            }
        }
        None => {
            root.ensure_child_in_order("numFmts", STYLE_SHEET_ORDER);
        }
    }
    // `numFmtId` is an `xsd:unsignedInt`; the ids below 164 are builtin.
    let id = next_free_id(used, 164, i64::from(u32::MAX));
    let nfs = root.child_mut("numFmts").expect("present or added");
    let nf = nfs.create_element("numFmt");
    nf.create_attr("numFmtId", &id.to_string());
    nf.create_attr("formatCode", code);
    let n = nfs.children_named("numFmt").count();
    nfs.create_attr("count", &n.to_string());
    id
}

/// Sets the attributes of one colour kind on `el`, in this order of
/// preference: RGB, indexed, theme (with its tint), auto.
fn build_color_attrs(el: &mut Element, c: &Color) {
    if !c.rgb.is_empty() {
        el.create_attr("rgb", &format!("FF{}", omnidoc_xml::case::to_upper(&c.rgb)));
    } else if let Some(i) = c.indexed {
        el.create_attr("indexed", &i.to_string());
    } else if let Some(t) = c.theme {
        el.create_attr("theme", &t.to_string());
        if c.tint != 0.0 {
            el.create_attr("tint", &numfmt::general(c.tint));
        }
    } else if c.auto {
        el.create_attr("auto", "1");
    }
}

/// True for a colour with no RGB, index, theme or auto.
fn color_empty(c: &Color) -> bool {
    c.rgb.is_empty() && c.indexed.is_none() && c.theme.is_none() && !c.auto
}

fn build_font(ft: &Font) -> Element {
    let mut font = Element::new("font");
    if ft.bold {
        font.create_element("b");
    }
    if ft.italic {
        font.create_element("i");
    }
    if ft.strike {
        font.create_element("strike");
    }
    if !ft.underline.is_empty() {
        font.create_element("u").create_attr("val", &ft.underline);
    }
    if ft.size != 0.0 {
        font.create_element("sz")
            .create_attr("val", &numfmt::general(ft.size));
    }
    if !color_empty(&ft.color) {
        build_color_attrs(font.create_element("color"), &ft.color);
    }
    if !ft.name.is_empty() {
        font.create_element("name").create_attr("val", &ft.name);
    }
    font
}

fn build_fill(fl: &Fill) -> Element {
    let mut fill = Element::new("fill");
    let pf = fill.create_element("patternFill");
    let pattern = if fl.pattern.is_empty() {
        "none"
    } else {
        &fl.pattern
    };
    pf.create_attr("patternType", pattern);
    if !color_empty(&fl.fg) {
        build_color_attrs(pf.create_element("fgColor"), &fl.fg);
    }
    if !color_empty(&fl.bg) {
        build_color_attrs(pf.create_element("bgColor"), &fl.bg);
    }
    fill
}

fn build_border(bd: &Border) -> Element {
    let mut border = Element::new("border");
    if bd.diagonal_up {
        border.create_attr("diagonalUp", "1");
    }
    if bd.diagonal_down {
        border.create_attr("diagonalDown", "1");
    }
    for (name, e) in [
        ("left", &bd.left),
        ("right", &bd.right),
        ("top", &bd.top),
        ("bottom", &bd.bottom),
        ("diagonal", &bd.diagonal),
    ] {
        let el = border.create_element(name);
        if !e.style.is_empty() {
            el.create_attr("style", &e.style);
        }
        if !color_empty(&e.color) {
            build_color_attrs(el.create_element("color"), &e.color);
        }
    }
    border
}

#[cfg(test)]
mod tests {
    use super::*;

    fn styles(ids: &[&str]) -> Element {
        let mut root = Element::new("styleSheet");
        let nfs = root.create_element("numFmts");
        for (i, id) in ids.iter().enumerate() {
            let nf = nfs.create_element("numFmt");
            nf.create_attr("numFmtId", id);
            nf.create_attr("formatCode", &format!("0.{i}"));
        }
        root
    }

    #[test]
    fn custom_format_id_after_the_largest() {
        assert_eq!(num_fmt_id_for(&mut styles(&[]), "0.000x"), 164);
        assert_eq!(num_fmt_id_for(&mut styles(&["170", "165"]), "0.000x"), 171);
        assert_eq!(num_fmt_id_for(&mut styles(&["170"]), "0.0"), 170);
        assert_eq!(num_fmt_id_for(&mut styles(&["170"]), "0.00"), 2);
    }

    // `numFmtId` is an `xsd:unsignedInt` (ECMA-376 Part 1 18.8.30), and a
    // custom id is 164 or more (the ids below are builtin). A new id stays
    // in that range.
    #[test]
    fn custom_format_id_stays_an_unsigned_int() {
        let mut root = styles(&["4294967295", "9223372036854775807", "-4"]);
        assert_eq!(num_fmt_id_for(&mut root, "0.000x"), 164);
        let mut root = styles(&["164", "4294967295"]);
        assert_eq!(num_fmt_id_for(&mut root, "0.000x"), 165);
    }
}
