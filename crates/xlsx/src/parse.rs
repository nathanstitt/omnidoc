//! The workbook, styles, shared strings and sheets.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::dom::{Element, Part, Token, Tokenizer};
use crate::package::Package;
use crate::unmarshal::{
    attr_float, attr_int, attr_last, attr_str, chardata, kids, kids2, one, NumError, Repeated,
    ShapeError,
};
use crate::{
    Alignment, Border, Cell, Cells, Color, DefinedName, Edge, Error, Fill, Font, Merge, NotXlsx,
    Protection, Sheet, Style, Visibility, Workbook,
};

const REL_OFFICE_DOCUMENT: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument";
const REL_STYLES: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles";
const REL_SHARED_STRINGS: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/sharedStrings";

/// The limits of a sheet (16384 columns, 1048576 rows).
pub(crate) const MAX_SHEET_COLS: i64 = 16384;
pub(crate) const MAX_SHEET_ROWS: i64 = 1_048_576;

/// An OOXML boolean: "1" and "true" are true.
pub(crate) fn on_off(v: &str) -> bool {
    v == "1" || v == "true"
}

/// A decimal integer, or the value the reader keeps for text that is not
/// one: 0 for other text, and the nearest limit of `i64` for a value out
/// of range.
pub(crate) fn int_or_limit(s: &str) -> i64 {
    match s.parse::<i64>() {
        Ok(n) => n,
        Err(e) => match e.kind() {
            std::num::IntErrorKind::PosOverflow => i64::MAX,
            std::num::IntErrorKind::NegOverflow => i64::MIN,
            _ => 0,
        },
    }
}

/// An OOXML boolean with a default for "" and other values.
pub(crate) fn on_off_default(v: &str, default: bool) -> bool {
    match v {
        "1" | "true" => true,
        "0" | "false" => false,
        _ => default,
    }
}

/// Keep the editor's tolerant read of a malformed sheet scope, while the
/// workbook reader reports the numeric error.
pub(crate) fn read_defined_name(el: &Element) -> (DefinedName, Result<Option<i64>, NumError>) {
    let mut name = DefinedName {
        refers_to: chardata(el).trim().to_string(),
        ..Default::default()
    };
    let mut scope = Ok(None);
    for attr in &el.attrs {
        match (attr.space.as_str(), attr.key.as_str()) {
            ("", "name") => name.name.clone_from(&attr.value),
            ("", "hidden") => name.hidden = on_off(&attr.value),
            ("", "localSheetId") => {
                name.local_sheet = attr.value.parse().ok();
                scope = crate::unmarshal::parse_int(&attr.value).map(Some);
            }
            _ => {
                name.extra_attributes
                    .insert(attr.full_key(), attr.value.clone());
            }
        }
    }
    (name, scope)
}

pub(crate) fn parse_workbook(pkg: &Package<'_>) -> Result<Workbook, Error> {
    let mut wb_part = "xl/workbook.xml".to_string();
    if let Some(rel) = pkg.first_rel_of_type("/", REL_OFFICE_DOCUMENT) {
        if pkg.read(&rel.target).is_some() {
            wb_part = rel.target;
        }
    }
    let wb_data = pkg.read(&wb_part).ok_or(NotXlsx::NoWorkbook)?;
    let part = Part::parse(&wb_data).map_err(NotXlsx::Workbook)?;
    let Some(root) = part.root() else {
        return Err(NotXlsx::WorkbookEmpty.into());
    };

    // CT_Workbook has at most one `workbookPr` and `definedNames`, and one
    // `sheets`.
    let single = |e: Repeated| NotXlsx::Workbook(e.into());
    let date1904 = one(root, "workbookPr")
        .map_err(single)?
        .and_then(|pr| attr_last(pr, "date1904"))
        .is_some_and(on_off);
    let mut defined_names = Vec::new();
    for dn in kids2(root, "definedNames", "definedName").map_err(single)? {
        let (mut name, scope) = read_defined_name(dn);
        name.local_sheet = scope.map_err(NotXlsx::WorkbookNumber)?;
        defined_names.push(name);
    }
    let sheet_list: Vec<(String, String, String)> = kids2(root, "sheets", "sheet")
        .map_err(single)?
        .map(|s| (attr_str(s, "name"), attr_str(s, "state"), attr_str(s, "id")))
        .collect();

    let rels = pkg.rels_of(&wb_part);
    let shared = parse_shared_strings(part_of_type(pkg, &wb_part, REL_SHARED_STRINGS).as_deref());
    let styles = parse_styles(part_of_type(pkg, &wb_part, REL_STYLES).as_deref());

    let mut wb = Workbook {
        date1904,
        defined_names,
        default_font: styles.default_font.clone(),
        sheets: Vec::new(),
    };
    for (name, state, rid) in sheet_list {
        let Some(rel) = rels.get(&rid) else {
            continue;
        };
        let Some(data) = pkg.read(&rel.target) else {
            continue;
        };
        let mut sheet = parse_sheet(&data, &shared, &styles, date1904);
        sheet.name = name;
        sheet.visibility = match state.as_str() {
            "hidden" => Visibility::Hidden,
            "veryHidden" => Visibility::VeryHidden,
            _ => Visibility::Visible,
        };
        let has = |needle: &[u8]| data.windows(needle.len()).any(|w| w == needle);
        let (has_cf, has_af, has_hl) = (
            has(b"conditionalFormatting"),
            has(b"autoFilter"),
            has(b"hyperlinks"),
        );
        if has_cf || has_af || has_hl {
            if let Ok(tree) = Part::parse(&data) {
                if let Some(root) = tree.root() {
                    if has_cf {
                        sheet.cond_fmts = crate::cf::parse_cf(root, &styles.dxfs);
                    }
                    if has_af {
                        sheet.auto_filter =
                            crate::autofilter::parse_auto_filter(root, &styles.dxfs);
                    }
                    if has_hl {
                        sheet.hyperlinks =
                            crate::hyperlinks::parse_hyperlinks(root, &pkg.rels_of(&rel.target));
                    }
                }
            }
        }
        if let Some(c) = pkg.first_rel_of_type(&rel.target, crate::comments::REL_COMMENTS) {
            sheet.comments = crate::comments::parse_comments_part(pkg.read(&c.target).as_deref());
        }
        wb.sheets.push(sheet);
    }
    Ok(wb)
}

/// The part behind the first relationship of the type on the workbook,
/// else the usual place.
fn part_of_type(pkg: &Package<'_>, wb_part: &str, rel_type: &str) -> Option<Vec<u8>> {
    if let Some(rel) = pkg.first_rel_of_type(wb_part, rel_type) {
        if let Some(data) = pkg.read(&rel.target) {
            return Some(data);
        }
    }
    match rel_type {
        REL_STYLES => pkg.read("xl/styles.xml"),
        REL_SHARED_STRINGS => pkg.read("xl/sharedStrings.xml"),
        _ => None,
    }
}

/// The shared strings: each `si` is a plain `t` or the `t` of its rich
/// runs, joined. A part that does not parse, or with a repeated `t` (CT_Rst
/// and CT_RElt have one), gives no strings.
pub(crate) fn parse_shared_strings(data: Option<&[u8]>) -> Vec<String> {
    let Some(data) = data else {
        return Vec::new();
    };
    let Ok(part) = Part::parse(data) else {
        return Vec::new();
    };
    let Some(root) = part.root() else {
        return Vec::new();
    };
    kids(root, "si")
        .map(rich_text)
        .collect::<Result<_, _>>()
        .unwrap_or_default()
}

/// The text of a CT_Rst: its `t`, else the `t` of each of its runs.
pub(crate) fn rich_text(rst: &Element) -> Result<String, Repeated> {
    if let Some(t) = one(rst, "t")? {
        return Ok(chardata(t));
    }
    kids(rst, "r")
        .map(|r| Ok(one(r, "t")?.map(chardata).unwrap_or_default()))
        .collect()
}

/// The style facts of each cell format.
#[derive(Default)]
pub(crate) struct StyleTable {
    num_fmt_by_xf: Vec<i64>,
    pub custom_fmt: HashMap<i64, String>,
    resolved: Vec<Arc<Style>>,
    pub dxfs: Vec<Arc<Style>>,
    pub default_font: Font,
    /// The zero style of a cell whose `xf` is not in the table.
    default_style: Arc<Style>,
}

impl StyleTable {
    /// The resolved style of an `xf`; the zero style when it is out of
    /// range.
    pub(crate) fn style_for(&self, xf: i64) -> Arc<Style> {
        usize::try_from(xf)
            .ok()
            .and_then(|i| self.resolved.get(i))
            .unwrap_or(&self.default_style)
            .clone()
    }

    /// The number of `xf` records.
    pub(crate) fn xf_count(&self) -> usize {
        self.resolved.len()
    }

    /// The number-format id of an `xf` (0: General).
    pub(crate) fn num_fmt_id(&self, xf: i64) -> i64 {
        usize::try_from(xf)
            .ok()
            .and_then(|i| self.num_fmt_by_xf.get(i))
            .copied()
            .unwrap_or(0)
    }

    /// The code that the display text uses for a format id.
    pub(crate) fn format_code(&self, id: i64) -> String {
        if let Some(code) = self.custom_fmt.get(&id) {
            return code.clone();
        }
        crate::numfmt::builtin_display(id)
            .unwrap_or_default()
            .to_string()
    }
}

/// A `color` element.
#[derive(Clone, Default)]
struct ColorDef {
    rgb: String,
    indexed: Option<i64>,
    theme: Option<i64>,
    tint: f64,
    auto: String,
}

fn merge_color(def: &mut Option<ColorDef>, el: &Element) -> Result<(), NumError> {
    let d = def.get_or_insert_with(ColorDef::default);
    if let Some(v) = attr_last(el, "rgb") {
        d.rgb = v.to_string();
    }
    if let Some(v) = attr_int(el, "indexed")? {
        d.indexed = Some(v);
    }
    if let Some(v) = attr_int(el, "theme")? {
        d.theme = Some(v);
    }
    if let Some(v) = attr_float(el, "tint")? {
        d.tint = v;
    }
    if let Some(v) = attr_last(el, "auto") {
        d.auto = v.to_string();
    }
    Ok(())
}

fn merge_colors(def: &mut Option<ColorDef>, parent: &Element, local: &str) -> Result<(), NumError> {
    for c in kids(parent, local) {
        merge_color(def, c)?;
    }
    Ok(())
}

/// The colour of a `color` element; the default colour when it is absent.
fn to_color(def: &Option<ColorDef>) -> Color {
    let Some(d) = def else {
        return Color::default();
    };
    Color {
        rgb: normalize_rgb(&d.rgb),
        indexed: d.indexed,
        theme: d.theme,
        tint: d.tint,
        auto: on_off(&d.auto),
    }
}

/// A `font` record.
#[derive(Clone, Default)]
struct FontDef {
    b: bool,
    i: bool,
    strike: bool,
    u: Option<String>,
    sz: Option<f64>,
    name: Option<String>,
    color: Option<ColorDef>,
}

fn merge_font(d: &mut FontDef, el: &Element) -> Result<(), NumError> {
    d.b |= kids(el, "b").next().is_some();
    d.i |= kids(el, "i").next().is_some();
    d.strike |= kids(el, "strike").next().is_some();
    for u in kids(el, "u") {
        let v = d.u.get_or_insert_with(String::new);
        if let Some(x) = attr_last(u, "val") {
            *v = x.to_string();
        }
    }
    for sz in kids(el, "sz") {
        let v = d.sz.get_or_insert(0.0);
        if let Some(x) = attr_float(sz, "val")? {
            *v = x;
        }
    }
    for n in kids(el, "name") {
        let v = d.name.get_or_insert_with(String::new);
        if let Some(x) = attr_last(n, "val") {
            *v = x.to_string();
        }
    }
    merge_colors(&mut d.color, el, "color")
}

/// The font of a `font` record. A `u` with no value is a single underline.
fn font_from(d: &FontDef) -> Font {
    Font {
        bold: d.b,
        italic: d.i,
        strike: d.strike,
        underline: match d.u.as_deref() {
            Some("") => "single".into(),
            Some(v) => v.into(),
            None => String::new(),
        },
        size: d.sz.unwrap_or(0.0),
        name: d.name.clone().unwrap_or_default(),
        color: to_color(&d.color),
    }
}

/// A `fill` record.
#[derive(Clone, Default)]
struct FillDef {
    pattern: String,
    fg: Option<ColorDef>,
    bg: Option<ColorDef>,
}

/// The colour child `local` that the schema allows at most once.
fn merge_one_color(
    def: &mut Option<ColorDef>,
    parent: &Element,
    local: &str,
) -> Result<(), ShapeError> {
    if let Some(c) = one(parent, local)? {
        merge_color(def, c)?;
    }
    Ok(())
}

/// A CT_Fill: at most one `patternFill`, with at most one `fgColor` and
/// `bgColor`.
fn merge_fill(d: &mut FillDef, el: &Element) -> Result<(), ShapeError> {
    if let Some(p) = one(el, "patternFill")? {
        if let Some(v) = attr_last(p, "patternType") {
            d.pattern = v.to_string();
        }
        merge_one_color(&mut d.fg, p, "fgColor")?;
        merge_one_color(&mut d.bg, p, "bgColor")?;
    }
    Ok(())
}

fn fill_from(d: &FillDef) -> Fill {
    Fill {
        pattern: d.pattern.clone(),
        fg: to_color(&d.fg),
        bg: to_color(&d.bg),
    }
}

/// A border edge.
#[derive(Clone, Default)]
struct EdgeDef {
    style: String,
    color: Option<ColorDef>,
}

/// A `border` record.
#[derive(Clone, Default)]
struct BorderDef {
    diagonal_up: String,
    diagonal_down: String,
    edges: [EdgeDef; 5],
}

const EDGE_NAMES: [&str; 5] = ["left", "right", "top", "bottom", "diagonal"];

/// A CT_Border: at most one of each edge, each with at most one `color`.
fn merge_border(d: &mut BorderDef, el: &Element) -> Result<(), ShapeError> {
    if let Some(v) = attr_last(el, "diagonalUp") {
        d.diagonal_up = v.to_string();
    }
    if let Some(v) = attr_last(el, "diagonalDown") {
        d.diagonal_down = v.to_string();
    }
    for (edge, name) in d.edges.iter_mut().zip(EDGE_NAMES) {
        if let Some(e) = one(el, name)? {
            if let Some(v) = attr_last(e, "style") {
                edge.style = v.to_string();
            }
            merge_one_color(&mut edge.color, e, "color")?;
        }
    }
    Ok(())
}

fn border_from(d: &BorderDef) -> Border {
    let edge = |i: usize| Edge {
        style: d.edges[i].style.clone(),
        color: to_color(&d.edges[i].color),
    };
    Border {
        left: edge(0),
        right: edge(1),
        top: edge(2),
        bottom: edge(3),
        diagonal: edge(4),
        diagonal_up: on_off(&d.diagonal_up),
        diagonal_down: on_off(&d.diagonal_down),
    }
}

/// An `xf` of `cellXfs`.
#[derive(Default)]
struct XfDef {
    num_fmt_id: i64,
    font_id: i64,
    fill_id: i64,
    border_id: i64,
    alignment: Option<AlignDef>,
    protection: Option<(Option<String>, Option<String>)>,
}

#[derive(Default)]
struct AlignDef {
    horizontal: String,
    vertical: String,
    wrap_text: String,
    indent: i64,
    text_rotation: i64,
    shrink_to_fit: String,
}

fn set_str(dst: &mut String, el: &Element, local: &str) {
    if let Some(v) = attr_last(el, local) {
        *dst = v.to_string();
    }
}

fn set_int(dst: &mut i64, el: &Element, local: &str) -> Result<(), NumError> {
    if let Some(v) = attr_int(el, local)? {
        *dst = v;
    }
    Ok(())
}

/// A CT_Xf: at most one `alignment` and one `protection`.
fn xf_def(el: &Element) -> Result<XfDef, ShapeError> {
    let mut d = XfDef::default();
    set_int(&mut d.num_fmt_id, el, "numFmtId")?;
    set_int(&mut d.font_id, el, "fontId")?;
    set_int(&mut d.fill_id, el, "fillId")?;
    set_int(&mut d.border_id, el, "borderId")?;
    if let Some(a) = one(el, "alignment")? {
        let x = d.alignment.get_or_insert_with(AlignDef::default);
        set_str(&mut x.horizontal, a, "horizontal");
        set_str(&mut x.vertical, a, "vertical");
        set_str(&mut x.wrap_text, a, "wrapText");
        set_int(&mut x.indent, a, "indent")?;
        set_int(&mut x.text_rotation, a, "textRotation")?;
        set_str(&mut x.shrink_to_fit, a, "shrinkToFit");
    }
    if let Some(p) = one(el, "protection")? {
        let x = d.protection.get_or_insert((None, None));
        if let Some(v) = attr_last(p, "locked") {
            x.0 = Some(v.to_string());
        }
        if let Some(v) = attr_last(p, "hidden") {
            x.1 = Some(v.to_string());
        }
    }
    Ok(d)
}

/// The records of the styles part that the reader uses. [`styles_doc`]
/// gives an error when a number in the part does not parse, or when an
/// element that CT_Stylesheet, CT_Dxf or CT_Xf allows once is repeated.
struct StylesDoc {
    num_fmts: Vec<(i64, String)>,
    fonts: Vec<FontDef>,
    fills: Vec<FillDef>,
    borders: Vec<BorderDef>,
    dxfs: Vec<(Option<FontDef>, Option<FillDef>, Option<BorderDef>)>,
    cell_style_xf_fonts: Vec<i64>,
    cell_styles: Vec<(i64, Option<i64>)>,
    cell_xfs: Vec<XfDef>,
}

fn styles_doc(root: &Element) -> Result<StylesDoc, ShapeError> {
    let mut num_fmts = Vec::new();
    for nf in kids2(root, "numFmts", "numFmt")? {
        let mut id = 0;
        set_int(&mut id, nf, "numFmtId")?;
        num_fmts.push((id, attr_str(nf, "formatCode")));
    }
    let mut fonts = Vec::new();
    for f in kids2(root, "fonts", "font")? {
        let mut d = FontDef::default();
        merge_font(&mut d, f)?;
        fonts.push(d);
    }
    let mut fills = Vec::new();
    for f in kids2(root, "fills", "fill")? {
        let mut d = FillDef::default();
        merge_fill(&mut d, f)?;
        fills.push(d);
    }
    let mut borders = Vec::new();
    for b in kids2(root, "borders", "border")? {
        let mut d = BorderDef::default();
        merge_border(&mut d, b)?;
        borders.push(d);
    }
    let mut dxfs = Vec::new();
    for dxf in kids2(root, "dxfs", "dxf")? {
        let (mut font, mut fill, mut border) = (None, None, None);
        if let Some(f) = one(dxf, "font")? {
            merge_font(font.insert(FontDef::default()), f)?;
        }
        if let Some(f) = one(dxf, "fill")? {
            merge_fill(fill.insert(FillDef::default()), f)?;
        }
        if let Some(b) = one(dxf, "border")? {
            merge_border(border.insert(BorderDef::default()), b)?;
        }
        dxfs.push((font, fill, border));
    }
    let mut cell_style_xf_fonts = Vec::new();
    for xf in kids2(root, "cellStyleXfs", "xf")? {
        let mut id = 0;
        set_int(&mut id, xf, "fontId")?;
        cell_style_xf_fonts.push(id);
    }
    let mut cell_styles = Vec::new();
    for cs in kids2(root, "cellStyles", "cellStyle")? {
        let mut xf_id = 0;
        set_int(&mut xf_id, cs, "xfId")?;
        cell_styles.push((xf_id, attr_int(cs, "builtinId")?));
    }
    let mut cell_xfs = Vec::new();
    for xf in kids2(root, "cellXfs", "xf")? {
        cell_xfs.push(xf_def(xf)?);
    }
    Ok(StylesDoc {
        num_fmts,
        fonts,
        fills,
        borders,
        dxfs,
        cell_style_xf_fonts,
        cell_styles,
        cell_xfs,
    })
}

/// An index of a table, when it is in range.
fn index<T>(table: &[T], i: i64) -> Option<&T> {
    usize::try_from(i).ok().and_then(|i| table.get(i))
}

/// The style table of the styles part. An absent part, or one that does
/// not parse, gives an empty table.
pub(crate) fn parse_styles(data: Option<&[u8]>) -> StyleTable {
    let mut st = StyleTable::default();
    let Some(data) = data else {
        return st;
    };
    let Ok(part) = Part::parse(data) else {
        return st;
    };
    let Some(Ok(doc)) = part.root().map(styles_doc) else {
        return st;
    };
    for (id, code) in doc.num_fmts {
        st.custom_fmt.insert(id, code);
    }
    let fonts: Vec<Font> = doc.fonts.iter().map(font_from).collect();

    // The default font is the font of the Normal cell style (the cellStyle
    // with builtinId 0 names its cellStyleXfs record), else fonts[0].
    let normal_xf = doc
        .cell_styles
        .iter()
        .find(|(_, builtin)| *builtin == Some(0))
        .map_or(0, |&(xf, _)| xf);
    let default_font_id = index(&doc.cell_style_xf_fonts, normal_xf)
        .copied()
        .unwrap_or(0);
    if let Some(f) = index(&fonts, default_font_id).or(fonts.first()) {
        st.default_font = f.clone();
    }

    let fills: Vec<Fill> = doc.fills.iter().map(fill_from).collect();
    let borders: Vec<Border> = doc.borders.iter().map(border_from).collect();
    for (font, fill, border) in &doc.dxfs {
        st.dxfs.push(Arc::new(Style {
            font: font.as_ref().map(font_from).unwrap_or_default(),
            fill: fill.as_ref().map(fill_from).unwrap_or_default(),
            border: border.as_ref().map(border_from).unwrap_or_default(),
            ..Default::default()
        }));
    }
    for xf in &doc.cell_xfs {
        st.num_fmt_by_xf.push(xf.num_fmt_id);
        let mut s = Style {
            num_fmt_id: xf.num_fmt_id,
            num_fmt: crate::value::resolve_num_fmt(xf.num_fmt_id, &st.custom_fmt),
            ..Default::default()
        };
        if let Some(f) = index(&fonts, xf.font_id) {
            s.font = f.clone();
        }
        // A font with no size or name shows in the size and family of the
        // default font.
        if s.font.size == 0.0 {
            s.font.size = st.default_font.size;
        }
        if s.font.name.is_empty() {
            s.font.name = st.default_font.name.clone();
        }
        if let Some(f) = index(&fills, xf.fill_id) {
            s.fill = f.clone();
        }
        if let Some(b) = index(&borders, xf.border_id) {
            s.border = b.clone();
        }
        if let Some(a) = &xf.alignment {
            s.alignment = Alignment {
                horizontal: a.horizontal.clone(),
                vertical: a.vertical.clone(),
                wrap_text: on_off(&a.wrap_text),
                indent: a.indent,
                text_rotation: a.text_rotation,
                shrink_to_fit: on_off(&a.shrink_to_fit),
            };
        }
        if let Some((locked, hidden)) = &xf.protection {
            s.protection = Some(Protection {
                locked: locked.as_deref().is_none_or(on_off),
                hidden: hidden.as_deref().is_some_and(on_off),
            });
        }
        st.resolved.push(Arc::new(s));
    }
    st
}

/// An `ARGB` or `RGB` hex as `RRGGBB` (upper case), or "" when the value is
/// not 6 or 8 hex digits (ECMA-376 `ST_UnsignedIntHex`).
pub(crate) fn normalize_rgb(v: &str) -> String {
    let v = v.trim();
    if !v.bytes().all(|b| b.is_ascii_hexdigit()) {
        return String::new();
    }
    match v.len() {
        8 => v[2..].to_ascii_uppercase(),
        6 => v.to_ascii_uppercase(),
        _ => String::new(),
    }
}

/// One `c` element before its value is resolved.
#[derive(Clone, Debug)]
pub(crate) struct RawCell {
    /// The zero-based (row, column) of `r`; `None` when it is not a cell
    /// of the sheet.
    pub pos: Option<(usize, usize)>,
    /// "" (a number), `s`, `str`, `inlineStr`, `b` or `e`.
    pub typ: String,
    pub value: String,
    pub style_idx: i64,
    pub formula: String,
    /// The `si` of a shared formula.
    pub shared_si: Option<i64>,
}

/// One worksheet, with the sheet facts. A part that is not well-formed
/// gives what was read before the error. The used range has no cap: the
/// cells are sparse (see [`Cells`]).
pub(crate) fn parse_sheet(
    data: &[u8],
    shared: &[String],
    styles: &StyleTable,
    date1904: bool,
) -> Sheet {
    let mut sheet = Sheet::default();
    let mut cells: Vec<(usize, usize, RawCell)> = Vec::new();
    // The last row and column of a cell, when there is one.
    let mut extent: Option<(usize, usize)> = None;
    let mut shared_masters: HashMap<i64, (usize, usize, String)> = HashMap::new();
    let mut seen_view = false;
    let mut col_styles: HashMap<usize, i64> = HashMap::new();
    let mut soft_widths: HashSet<usize> = HashSet::new();
    let mut row_xfs: HashMap<usize, i64> = HashMap::new();
    let mut base_col_width = crate::colwidth::DEFAULT_BASE_COL_WIDTH;

    let mut cur: Option<RawCell> = None;
    let (mut in_v, mut in_t, mut in_f) = (false, false, false);
    for token in Tokenizer::new(data) {
        let Ok(token) = token else {
            break;
        };
        match token {
            Token::Start { local, attrs, .. } => match local.as_str() {
                "c" => {
                    let mut c = RawCell {
                        pos: None,
                        typ: String::new(),
                        value: String::new(),
                        style_idx: 0,
                        formula: String::new(),
                        shared_si: None,
                    };
                    for a in &attrs {
                        match a.key.as_str() {
                            "r" => c.pos = parse_ref(&a.value),
                            "t" => c.typ = a.value.clone(),
                            "s" => c.style_idx = int_or_limit(&a.value),
                            _ => {}
                        }
                    }
                    cur = Some(c);
                }
                "v" => in_v = cur.is_some(),
                "t" => in_t = cur.as_ref().is_some_and(|c| c.typ == "inlineStr"),
                "f" => {
                    if let Some(c) = cur.as_mut() {
                        in_f = true;
                        for a in attrs.iter().filter(|a| a.key == "si") {
                            if let Ok(si) = a.value.parse::<i64>() {
                                c.shared_si = Some(si).filter(|&si| si >= 0);
                            }
                        }
                    }
                }
                "row" => parse_row_element(&attrs, &mut sheet, styles, &mut row_xfs),
                "col" => parse_col_element(&attrs, &mut sheet, &mut col_styles, &mut soft_widths),
                "sheetView" => {
                    if !seen_view {
                        seen_view = true;
                        for a in attrs.iter().filter(|a| a.key == "showGridLines") {
                            sheet.hide_grid_lines = !on_off_default(&a.value, true);
                        }
                    }
                }
                "pane" => parse_pane_element(&attrs, &mut sheet),
                "sheetFormatPr" => {
                    for a in &attrs {
                        match a.key.as_str() {
                            "defaultRowHeight" => {
                                sheet.default_row_height =
                                    omnidoc_xml::number::parse_float_or_inf(&a.value)
                                        .unwrap_or(0.0);
                            }
                            "defaultColWidth" => {
                                if let Some(w) = omnidoc_xml::number::parse_float(&a.value) {
                                    if w > 0.0 {
                                        sheet.default_col_width = w;
                                    }
                                }
                            }
                            "baseColWidth" => {
                                if let Ok(n @ 0..=255) = a.value.parse::<i64>() {
                                    base_col_width = n;
                                }
                            }
                            _ => {}
                        }
                    }
                }
                "tabColor" => {
                    for a in attrs.iter().filter(|a| a.key == "rgb") {
                        sheet.tab_color_rgb = normalize_rgb(&a.value);
                    }
                }
                "mergeCell" => {
                    for a in attrs.iter().filter(|a| a.key == "ref") {
                        if let Some(m) = parse_merge_ref(&a.value) {
                            sheet.merges.push(m);
                        }
                    }
                }
                _ => {}
            },
            Token::Text { data, .. } => {
                if let Some(c) = cur.as_mut() {
                    if in_f {
                        c.formula.push_str(&data);
                    } else if in_v || in_t {
                        c.value.push_str(&data);
                    }
                }
            }
            Token::End { local, .. } => match local.as_str() {
                "v" => in_v = false,
                "t" => in_t = false,
                "f" => in_f = false,
                "c" => {
                    if let Some(c) = cur.take() {
                        if let Some((row, col)) = c.pos {
                            if let Some(si) = c.shared_si.filter(|_| !c.formula.is_empty()) {
                                shared_masters
                                    .entry(si)
                                    .or_insert_with(|| (row, col, c.formula.clone()));
                            }
                            extent =
                                Some(extent.map_or((row, col), |(r, k)| (r.max(row), k.max(col))));
                            cells.push((row, col, c));
                        }
                    }
                }
                _ => {}
            },
            Token::Comment(_) | Token::ProcInst { .. } | Token::Directive(_) => {}
        }
    }

    if sheet.default_col_width == 0.0 {
        sheet.default_col_width =
            crate::colwidth::derived_default_col_width(base_col_width, &styles.default_font);
    }
    drop_default_widths(&mut sheet, &soft_widths);
    let Some((max_row, max_col)) = extent else {
        return sheet;
    };
    let (rows, cols) = (max_row + 1, max_col + 1);
    // A cell with no `c` element has the style of its row (custom format),
    // else of its column, else xf 0.
    let blank = |xf: i64| Cell::styled(xf, styles.style_for(xf));
    let mut grid = Cells::new(rows, cols, blank(0));
    for (&j, &xf) in col_styles.iter().filter(|(j, _)| **j < cols) {
        grid.set_col_blank(j, blank(xf));
    }
    for (&i, &xf) in row_xfs.iter().filter(|(i, _)| **i < rows) {
        grid.set_row_blank(i, blank(xf));
    }
    for (row, col, mut c) in cells {
        let master = c.shared_si.and_then(|si| shared_masters.get(&si));
        if let Some((m_row, m_col, src)) = master.filter(|_| c.formula.is_empty()) {
            // Rows and columns are at most 1048576 and 16384.
            let (dr, dc) = (row as i64 - *m_row as i64, col as i64 - *m_col as i64);
            c.formula = crate::formula::shift_formula(src, dr, dc);
        }
        let cell = Cell {
            text: crate::value::display_value(&c, shared, styles, date1904),
            value: crate::value::typed_value(&c, shared, styles, date1904),
            style_id: c.style_idx,
            style: styles.style_for(c.style_idx),
            formula: c.formula,
        };
        grid.insert(row, col, cell);
    }
    sheet.cells = grid;
    sheet
}

/// A one-based number of the file, 1 to `max`, as a zero-based index;
/// `None` for other text.
fn zero_based(v: &str, max: i64) -> Option<usize> {
    v.parse::<i64>()
        .ok()
        .filter(|n| (1..=max).contains(n))
        .and_then(|n| usize::try_from(n - 1).ok())
}

fn parse_row_element(
    attrs: &[crate::dom::Attr],
    sheet: &mut Sheet,
    styles: &StyleTable,
    row_xfs: &mut HashMap<usize, i64>,
) {
    let mut row_num = None;
    let mut ht = None;
    let mut hidden = false;
    let mut style_idx = None;
    let mut custom_format = false;
    for a in attrs {
        match a.key.as_str() {
            "r" => {
                if let Some(n) = zero_based(&a.value, MAX_SHEET_ROWS) {
                    row_num = Some(n);
                }
            }
            "ht" => {
                if let Some(f) = omnidoc_xml::number::parse_float(&a.value) {
                    ht = Some(f);
                }
            }
            "s" => style_idx = Some(int_or_limit(&a.value)),
            "customFormat" => custom_format = on_off(&a.value),
            "hidden" => hidden = on_off(&a.value),
            _ => {}
        }
    }
    let Some(row) = row_num else {
        return;
    };
    if hidden {
        sheet.hidden_rows.insert(row);
    }
    if let Some(ht) = ht {
        sheet.row_heights.insert(row, ht);
    }
    if let Some(style_idx) = style_idx.filter(|&s| custom_format && s >= 0) {
        row_xfs.insert(row, style_idx);
        sheet.row_styles.insert(row, styles.style_for(style_idx));
    }
}

/// Reads a `col` element. A column whose width has no `customWidth` goes
/// in `soft_widths`: a default width there is no width (see
/// `drop_default_widths`).
fn parse_col_element(
    attrs: &[crate::dom::Attr],
    sheet: &mut Sheet,
    col_styles: &mut HashMap<usize, i64>,
    soft_widths: &mut HashSet<usize>,
) {
    let (mut min_col, mut max_col) = (None, None);
    let mut width = None;
    let mut custom_width = false;
    let mut hidden = false;
    let mut style = None;
    for a in attrs {
        match a.key.as_str() {
            "min" => {
                if let Some(n) = zero_based(&a.value, MAX_SHEET_COLS) {
                    min_col = Some(n);
                }
            }
            "max" => {
                if let Some(n) = zero_based(&a.value, MAX_SHEET_COLS) {
                    max_col = Some(n);
                }
            }
            "width" => {
                if let Some(f) = omnidoc_xml::number::parse_float(&a.value) {
                    width = Some(f);
                }
            }
            "style" => {
                if let Ok(n) = a.value.parse::<i64>() {
                    if n > 0 {
                        style = Some(n);
                    }
                }
            }
            "hidden" => hidden = on_off(&a.value),
            "customWidth" => custom_width = on_off(&a.value),
            _ => {}
        }
    }
    let Some((min_col, max_col)) = min_col.zip(max_col).filter(|(lo, hi)| hi >= lo) else {
        return;
    };
    if width.is_none() && style.is_none() && !hidden {
        return;
    }
    for c in min_col..=max_col {
        if let Some(w) = width {
            sheet.col_widths.insert(c, w);
            if custom_width {
                soft_widths.remove(&c);
            } else {
                soft_widths.insert(c);
            }
        }
        if hidden {
            sheet.hidden_cols.insert(c);
        }
        if let Some(s) = style {
            col_styles.insert(c, s);
        }
    }
}

/// Removes the widths of `soft_widths` that are the default width of the
/// sheet. A `col` with a style or a hidden flag has a width so that no
/// reader takes it for width 0; with no `customWidth`, a default width
/// there says nothing, and the editor writes one for a model with none.
fn drop_default_widths(sheet: &mut Sheet, soft_widths: &HashSet<usize>) {
    let default = sheet.default_col_width;
    sheet.col_widths.retain(|c, w| {
        !(soft_widths.contains(c) && crate::colwidth::is_default_width(*w, default))
    });
}

fn parse_pane_element(attrs: &[crate::dom::Attr], sheet: &mut Sheet) {
    let (mut x, mut y) = (0i64, 0i64);
    let mut frozen = false;
    for a in attrs {
        match a.key.as_str() {
            "xSplit" => {
                if let Some(f) = omnidoc_xml::number::parse_float(&a.value) {
                    x = f as i64;
                }
            }
            "ySplit" => {
                if let Some(f) = omnidoc_xml::number::parse_float(&a.value) {
                    y = f as i64;
                }
            }
            "state" => frozen = a.value == "frozen" || a.value == "frozenSplit",
            _ => {}
        }
    }
    if frozen {
        (sheet.frozen_cols, sheet.frozen_rows) = (x, y);
    }
}

/// An A1 reference (upper-case letters) as a zero-based
/// (row, col); `None` when it is not valid or is outside the sheet.
pub(crate) fn parse_ref(r: &str) -> Option<(usize, usize)> {
    let b = r.as_bytes();
    let mut col = 0usize;
    let mut i = 0;
    while i < b.len() && b[i].is_ascii_uppercase() {
        col = col * 26 + usize::from(b[i] - b'A' + 1);
        if col > MAX_SHEET_COLS as usize {
            return None;
        }
        i += 1;
    }
    if i == 0 || i == b.len() {
        return None;
    }
    let row = r[i..].parse::<usize>().ok()?;
    (1..=MAX_SHEET_ROWS as usize)
        .contains(&row)
        .then(|| (row - 1, col - 1))
}

/// `A1:B2` as a merge; `None` when a corner is bad or the range is
/// reversed.
fn parse_merge_ref(r: &str) -> Option<Merge> {
    let (a, b) = r.split_once(':')?;
    let (r1, c1) = parse_ref(a)?;
    let (r2, c2) = parse_ref(b)?;
    if r2 < r1 || c2 < c1 {
        return None;
    }
    Some(Merge {
        row: r1,
        col: c1,
        row_span: r2 - r1 + 1,
        col_span: c2 - c1 + 1,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn workbook(wb: &str) -> Result<Workbook, Error> {
        let mut w = omnidoc_zip::Writer::new();
        let (time, date) = omnidoc_zip::dos_time(2000, 1, 1, 0, 0, 0);
        for (name, data) in [("[Content_Types].xml", "<Types/>"), ("xl/workbook.xml", wb)] {
            w.add_deflated(name.as_bytes(), data.as_bytes(), time, date)
                .unwrap();
        }
        Workbook::open_bytes(&w.finish().unwrap())
    }

    // An element that the schema allows once is an error when it is
    // repeated (CT_Workbook: `workbookPr`, `definedNames`, `sheets`); it is
    // not read again into the same value.
    #[test]
    fn repeated_single_elements_are_errors() {
        assert!(workbook("<workbook><workbookPr/><sheets/></workbook>").is_ok());
        for wb in [
            "<workbook><workbookPr/><workbookPr date1904=\"1\"/><sheets/></workbook>",
            "<workbook><sheets/><sheets/></workbook>",
            "<workbook><definedNames/><definedNames/><sheets/></workbook>",
            "<workbook><sheets/></workbook><workbook/>",
            "<workbook><sheets/></workbook>junk",
        ] {
            assert!(workbook(wb).is_err(), "{wb}");
        }

        let sst = |s: &str| parse_shared_strings(Some(s.as_bytes()));
        assert_eq!(
            sst("<sst><si><t>a</t></si><si><r><t>b</t></r><r><t>c</t></r></si></sst>"),
            ["a", "bc"]
        );
        assert!(sst("<sst><si><t>a</t><t>b</t></si></sst>").is_empty());
        assert!(sst("<sst><si><r><t>a</t><t>b</t></r></si></sst>").is_empty());

        let styles = |s: &str| {
            let part = Part::parse(s.as_bytes()).unwrap();
            styles_doc(part.root().unwrap()).map(|d| d.fonts.len())
        };
        assert_eq!(
            styles("<styleSheet><fonts><font/><font/></fonts></styleSheet>"),
            Ok(2)
        );
        for s in [
            "<styleSheet><fonts><font/></fonts><fonts><font/></fonts></styleSheet>",
            "<styleSheet><fills><fill><patternFill/><patternFill/></fill></fills></styleSheet>",
            "<styleSheet><cellXfs><xf><alignment/><alignment/></xf></cellXfs></styleSheet>",
            "<styleSheet><borders><border><left/><left/></border></borders></styleSheet>",
            "<styleSheet><dxfs><dxf><font/><font/></dxf></dxfs></styleSheet>",
        ] {
            assert!(matches!(styles(s), Err(ShapeError::Repeated(_))), "{s}");
        }
    }

    #[test]
    fn rgb_is_hex_only() {
        assert_eq!(normalize_rgb("FFff0000"), "FF0000");
        assert_eq!(normalize_rgb(" 00ff00 "), "00FF00");
        for bad in [
            "", "FFF", "F0000", "\"><b>x", "FF\"><b>", "ГГ0000", "GG0000",
        ] {
            assert_eq!(normalize_rgb(bad), "", "{bad}");
        }
    }

    #[test]
    fn refs_out_of_the_sheet_are_none() {
        assert_eq!(parse_ref("A1"), Some((0, 0)));
        assert_eq!(parse_ref("XFD1048576"), Some((1_048_575, 16_383)));
        for bad in ["", "A", "1", "A0", "XFE1", "A1048577", "a1", "A-1"] {
            assert_eq!(parse_ref(bad), None, "{bad}");
        }
        assert!(parse_merge_ref("B2:A1").is_none());
        let m = parse_merge_ref("A1:B3").map(|m| (m.row, m.col, m.row_span, m.col_span));
        assert_eq!(m, Some((0, 0, 3, 2)));
    }

    #[test]
    fn int_or_limit_keeps_the_limit_of_a_value_out_of_range() {
        for (s, want) in [
            ("42", 42),
            ("+7", 7),
            ("-7", -7),
            ("", 0),
            ("+", 0),
            (" 1", 0),
            ("1_0", 0),
            ("9223372036854775808", i64::MAX),
            ("-9223372036854775809", i64::MIN),
        ] {
            assert_eq!(int_or_limit(s), want, "{s}");
        }
    }

    fn attrs(list: &[(&str, &str)]) -> Vec<crate::dom::Attr> {
        list.iter()
            .map(|(k, v)| crate::dom::Attr {
                space: String::new(),
                key: (*k).into(),
                value: (*v).into(),
            })
            .collect()
    }

    // A row number is 1 to 1048576 and a column number 1 to 16384
    // (ECMA-376 Part 1 18.3.1.73, 18.3.1.13). A number out of that range,
    // also `r="-9223372036854775808"`, is ignored and does not wrap.
    #[test]
    fn row_and_column_numbers_out_of_the_sheet_are_ignored() {
        let mut sheet = Sheet::default();
        let styles = StyleTable::default();
        let mut row_xfs = HashMap::new();
        for r in ["-9223372036854775808", "0", "1048577"] {
            parse_row_element(
                &attrs(&[("r", r), ("hidden", "1")]),
                &mut sheet,
                &styles,
                &mut row_xfs,
            );
        }
        assert!(sheet.hidden_rows.is_empty());
        parse_row_element(
            &attrs(&[("r", "1048576"), ("hidden", "1")]),
            &mut sheet,
            &styles,
            &mut row_xfs,
        );
        assert_eq!(sheet.hidden_rows.iter().collect::<Vec<_>>(), [&1_048_575]);

        let mut col_styles = HashMap::new();
        let mut soft_widths = HashSet::new();
        for (min, max) in [("-9223372036854775808", "1"), ("1", "16385"), ("0", "2")] {
            parse_col_element(
                &attrs(&[("min", min), ("max", max), ("width", "5")]),
                &mut sheet,
                &mut col_styles,
                &mut soft_widths,
            );
        }
        assert!(sheet.col_widths.is_empty());
        parse_col_element(
            &attrs(&[("min", "16384"), ("max", "16384"), ("width", "5")]),
            &mut sheet,
            &mut col_styles,
            &mut soft_widths,
        );
        assert_eq!(sheet.col_widths.keys().collect::<Vec<_>>(), [&16_383]);
    }

    // A `col` gets the default width so that no reader takes it for width
    // 0 (the editor writes one for a column style or a hidden column). With
    // no `customWidth` it is no width of the model; with one, it is.
    #[test]
    fn a_default_width_with_no_custom_width_is_no_width() {
        let styles = StyleTable::default();
        let xml = "<worksheet><sheetFormatPr defaultColWidth=\"9.5\"/><cols>\
                   <col min=\"1\" max=\"1\" width=\"9.5\" style=\"1\"/>\
                   <col min=\"2\" max=\"2\" width=\"9.5\" customWidth=\"1\"/>\
                   <col min=\"3\" max=\"3\" width=\"12\"/>\
                   </cols><sheetData/></worksheet>";
        let sheet = parse_sheet(xml.as_bytes(), &[], &styles, false);
        let widths: Vec<_> = sheet.col_widths.iter().map(|(c, w)| (*c, *w)).collect();
        assert_eq!(widths, [(1, 9.5), (2, 12.0)]);

        // The default from the font, as the editor writes it.
        let derived = crate::colwidth::derived_default_col_width(
            crate::colwidth::DEFAULT_BASE_COL_WIDTH,
            &styles.default_font,
        );
        let xml = format!(
            "<worksheet><cols><col min=\"1\" max=\"1\" width=\"{}\" hidden=\"1\"/>\
             </cols><sheetData/></worksheet>",
            crate::numfmt::general(derived)
        );
        let sheet = parse_sheet(xml.as_bytes(), &[], &styles, false);
        assert!(sheet.col_widths.is_empty(), "{:?}", sheet.col_widths);
        assert_eq!(sheet.hidden_cols.iter().collect::<Vec<_>>(), [&0]);
    }

    /// A sheet whose two cells are at A1 and at row `rows`, column 200.
    fn far_apart(rows: usize) -> Vec<u8> {
        format!(
            "<worksheet><cols><col min=\"5\" max=\"5\" style=\"1\"/></cols><sheetData>\
             <row r=\"1\"><c r=\"A1\" t=\"inlineStr\"><is><t>a</t></is></c></row>\
             <row r=\"3\" s=\"1\" customFormat=\"1\"/>\
             <row r=\"{rows}\"><c r=\"GR{rows}\"/></row></sheetData></worksheet>"
        )
        .into_bytes()
    }

    // The reader keeps the cells of the file, and one blank cell for each
    // row or column style and for the rest: not a cell for each place of
    // the used range. An xls file of 11 KB had a range of 6 million cells.
    #[test]
    fn a_sparse_sheet_keeps_its_cells_and_its_blanks() {
        let styles = StyleTable::default();
        let sheet = parse_sheet(&far_apart(3000), &[], &styles, false);
        let cells = &sheet.cells;
        assert_eq!((cells.rows(), cells.cols()), (3000, 200));
        assert_eq!(cells.get(0, 0).map(|c| c.text.as_str()), Some("a"));
        let style_ids = |r: usize| cells.row(r).take(6).map(|c| c.style_id).collect::<Vec<_>>();
        assert_eq!(style_ids(1), [0, 0, 0, 0, 1, 0]);
        assert_eq!(style_ids(2), [1, 1, 1, 1, 1, 1]);
        assert!(
            cells.stored_len() <= 2,
            "{} cells stored",
            cells.stored_len()
        );
        let blank = cells.get(1, 1).map(|c| Arc::strong_count(&c.style));
        assert!(blank < Some(10), "the blank style is held {blank:?} times");
    }

    // The reader has no cap on the used range: the sheet is sparse, so a
    // cell at the last place of a sheet is one cell. The caller of the
    // reader caps the range that it lays out (`OpenOptions::
    // sheet_cell_budget` of omnidoc).
    #[test]
    fn a_cell_at_the_last_place_of_a_sheet_is_one_cell() {
        let styles = StyleTable::default();
        let xml = "<worksheet><sheetData><row r=\"1048576\">\
                   <c r=\"XFD1048576\" t=\"inlineStr\"><is><t>z</t></is></c>\
                   </row></sheetData></worksheet>";
        let sheet = parse_sheet(xml.as_bytes(), &[], &styles, false);
        let cells = &sheet.cells;
        assert_eq!((cells.rows(), cells.cols()), (1_048_576, 16_384));
        assert_eq!(cells.stored_len(), 1);
        assert_eq!(cells.get(1_048_575, 16_383).unwrap().text, "z");
    }
}
