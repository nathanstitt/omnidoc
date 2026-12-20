//! Pivot tables (read, add, remove) and the defined names of the workbook.

use std::collections::{BTreeMap, HashMap};

use super::features::{
    path_base, path_clean, path_dir, path_join, rel_path, xml_escape, WORKBOOK_ORDER,
};
use super::{
    next_free_id, next_rel_id, rel_id_attr, File, SheetEdit, CONTENT_TYPES, WORKBOOK, WORKBOOK_RELS,
};
use crate::dom::{Element, Part};
use crate::parse::{on_off, on_off_default, RawCell};
use crate::unmarshal::{attr_int, attr_last, attr_str, kids, kids2, one, ShapeError};
use crate::{parse_range, DefinedName, Error, Value};

/// One pivot table: its source data, place and field layout. The cache has
/// `refreshOnLoad`, so a consumer computes the values again on open: the
/// definition, not the computed results, is what a save keeps.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PivotTable {
    pub name: String,
    /// The sheet and range of the source data; the first row of the range
    /// is the header row with the field names.
    pub source_sheet: String,
    pub source_range: String,
    /// The sheet and the anchor range of the pivot table.
    pub target_sheet: String,
    pub location: String,
    /// The names of the source columns of the cache, in order: the names
    /// that `rows`, `cols`, `filters`, `values` and `axis_sort` use. A read
    /// leaves out the calculated and grouping fields (`databaseField="0"`).
    /// On write, each column is named by the display text of its header,
    /// unless this list has a producer name for the column that still names
    /// the header (the same text, the text with a repeat count, or the same
    /// number or date in another format).
    pub cache_fields: Vec<String>,
    /// The axis fields, by source-column name.
    pub rows: Vec<String>,
    pub cols: Vec<String>,
    pub filters: Vec<String>,
    /// The aggregated data fields.
    pub values: Vec<PivotValueField>,
    pub row_grand_totals: bool,
    pub col_grand_totals: bool,
    /// The pivot style (`PivotStyleLight16` when empty on write).
    pub style_name: String,
    /// The axis of the "Values" placeholder: `col`, `row`, or "" for none.
    /// On write the placeholder is written only for two or more values;
    /// "" then puts it last on the column axis. Another text is an error.
    pub values_axis: String,
    /// The index of the placeholder on its axis (clamped on write).
    pub values_position: i64,
    /// The sort order (`ascending` or `descending`) of the items of an axis
    /// field, by source-column name.
    pub axis_sort: BTreeMap<String, String>,
    /// The band offsets of `<location>`. A read always sets them; `None` on
    /// write gives the single-header layout (1, 2, 1). Set it to `None`
    /// after a change of the fields: the writer does not compute it.
    pub location_info: Option<PivotLocation>,
    /// The "Values" caption ("Values" when empty on write).
    pub data_caption: String,
    pub row_header_caption: String,
    pub col_header_caption: String,
    pub grand_total_caption: String,
    /// The text of an empty value cell; `hide_missing` is `showMissing="0"`.
    pub missing_caption: String,
    pub hide_missing: bool,
    /// The text of an error value cell when `show_error` is set.
    pub error_caption: String,
    pub show_error: bool,
}

/// The band layout of the `<location>` of a pivot table: offsets from the
/// top-left cell of the location range.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PivotLocation {
    pub first_header_row: i64,
    pub first_data_row: i64,
    pub first_data_col: i64,
    pub row_page_count: i64,
    pub col_page_count: i64,
}

/// One aggregated field.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PivotValueField {
    /// The source-column name.
    pub field: String,
    /// The subtotal function (`sum`, `count`, `average`, ...; `sum` when
    /// empty).
    pub aggregation: String,
    /// The shown name ("Sum of X" when empty).
    pub display_name: String,
    /// The number format code of the value cells, or "" for General.
    pub num_fmt: String,
}

const REL_PIVOT_TABLE: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/pivotTable";
const REL_PIVOT_CACHE_DEF: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/pivotCacheDefinition";
const REL_PIVOT_CACHE_RECS: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/pivotCacheRecords";
const CT_PIVOT_TABLE: &str =
    "application/vnd.openxmlformats-officedocument.spreadsheetml.pivotTable+xml";
const CT_PIVOT_CACHE_DEF: &str =
    "application/vnd.openxmlformats-officedocument.spreadsheetml.pivotCacheDefinition+xml";
const CT_PIVOT_CACHE_RECS: &str =
    "application/vnd.openxmlformats-officedocument.spreadsheetml.pivotCacheRecords+xml";
const DEFAULT_PIVOT_STYLE: &str = "PivotStyleLight16";
const SPREADSHEET_MAIN_XNS: &str =
    r#"xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main""#;
const RELATIONSHIPS_XNS: &str =
    r#"xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships""#;
const XML_HEADER: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#;
const RELS_OPEN: &str =
    r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#;

/// The `x` of the "Values" placeholder in `rowFields` and `colFields`.
const VALUES_FIELD_INDEX: i64 = -2;

/// The date forms a producer names a date header by, as layouts of
/// `parse_date` (`crate::time`).
const CACHE_NAME_LAYOUTS: &[&str] = &[
    "1/2/06",
    "01/02/06",
    "1/2/2006",
    "01/02/2006",
    "2006-01-02",
    "2-Jan-06",
    "02-Jan-06",
    "2-Jan-2006",
    "Jan 2, 2006",
    "January 2, 2006",
    "2006/01/02",
    "2.1.2006",
    "02.01.2006",
];

/// The rels part of a part.
fn rels_name_of(part: &str) -> String {
    path_join(&[
        &path_dir(part),
        "_rels",
        &format!("{}.rels", path_base(part)),
    ])
}

/// The parsed part; `None` when it does not parse or has no root element.
fn unmarshal(data: &[u8]) -> Option<Part> {
    Part::parse(data).ok().filter(|p| p.root().is_some())
}

impl File {
    /// The target parts of every relationship of a
    /// type on a part, from the current state.
    fn rel_targets(&self, part: &str, rel_type: &str) -> Vec<String> {
        let doc = self
            .raw_part_current(&rels_name_of(part))
            .and_then(|d| unmarshal(&d));
        let Some(root) = doc.as_ref().and_then(Part::root) else {
            return Vec::new();
        };
        let dir = path_dir(part);
        kids(root, "Relationship")
            .filter(|r| attr_str(r, "Type") == rel_type)
            .map(|r| path_clean(&path_join(&[&dir, &attr_str(r, "Target")])))
            .collect()
    }

    /// The part name of each sheet, in workbook order, with the sheet name.
    fn sheet_parts(&mut self) -> Vec<(String, String)> {
        let names = self.sheet_names();
        names
            .into_iter()
            .filter_map(|n| self.sheet(&n).ok().map(|s| s.part.clone()).map(|p| (n, p)))
            .collect()
    }

    /// The pivot tables of every sheet. A table that does not read is
    /// skipped.
    pub fn pivot_tables(&mut self) -> Vec<PivotTable> {
        let mut out = Vec::new();
        for (name, part) in self.sheet_parts() {
            for pt_part in self.rel_targets(&part, REL_PIVOT_TABLE) {
                if let Some(pt) = self.read_pivot_table(&pt_part, &name) {
                    out.push(pt);
                }
            }
        }
        out
    }

    /// Reads one pivot table part with its cache definition.
    fn read_pivot_table(&mut self, part_name: &str, target_sheet: &str) -> Option<PivotTable> {
        let doc = unmarshal(&self.raw_part_current(part_name)?)?;
        let def = PivotDef::read(doc.root()?).ok()?;

        let mut pt = PivotTable {
            name: def.name,
            target_sheet: target_sheet.to_string(),
            location: def.location_ref,
            style_name: def.style_name,
            // The OOXML default of the grand-total attributes is true.
            row_grand_totals: def.row_grand_totals.is_empty() || on_off(&def.row_grand_totals),
            col_grand_totals: def.col_grand_totals.is_empty() || on_off(&def.col_grand_totals),
            data_caption: def.data_caption,
            row_header_caption: def.row_header_caption,
            col_header_caption: def.col_header_caption,
            grand_total_caption: def.grand_total_caption,
            missing_caption: def.missing_caption,
            hide_missing: !on_off_default(&def.show_missing, true),
            error_caption: def.error_caption,
            show_error: on_off(&def.show_error),
            location_info: Some(def.location),
            ..Default::default()
        };

        let mut fields = Vec::new();
        if let Some(cache_part) = self.cache_def_for(part_name, def.cache_id) {
            let cache = self
                .raw_part_current(&cache_part)
                .and_then(|d| unmarshal(&d));
            if let Some(root) = cache.as_ref().and_then(Part::root) {
                // CT_PivotCacheDefinition has one `cacheSource`, with at
                // most one `worksheetSource`, and one `cacheFields`.
                let ws = match one(root, "cacheSource").ok()? {
                    Some(source) => one(source, "worksheetSource").ok()?,
                    None => None,
                };
                if let Some(ws) = ws {
                    if let Some(v) = attr_last(ws, "sheet") {
                        pt.source_sheet = v.to_string();
                    }
                    if let Some(v) = attr_last(ws, "ref") {
                        pt.source_range = v.to_string();
                    }
                }
                for cf in kids2(root, "cacheFields", "cacheField").ok()? {
                    let name = attr_str(cf, "name");
                    // A calculated or grouping field is not a source column.
                    if on_off_default(&attr_str(cf, "databaseField"), true) {
                        pt.cache_fields.push(name.clone());
                    }
                    fields.push(name);
                }
            }
        }
        let field_name = |idx: i64| -> String {
            usize::try_from(idx)
                .ok()
                .and_then(|i| fields.get(i))
                .cloned()
                .unwrap_or_default()
        };
        // x="-2" is the "Values" placeholder: where the data-field captions
        // go, not a field of the axis.
        for &x in &def.row_fields {
            if x == VALUES_FIELD_INDEX {
                pt.values_axis = "row".into();
                pt.values_position = pt.rows.len() as i64;
                continue;
            }
            pt.rows.push(field_name(x));
        }
        for &x in &def.col_fields {
            if x == VALUES_FIELD_INDEX {
                pt.values_axis = "col".into();
                pt.values_position = pt.cols.len() as i64;
                continue;
            }
            pt.cols.push(field_name(x));
        }
        if pt.values_axis.is_empty() && on_off(&def.data_on_rows) && def.data_fields.len() > 1 {
            // No placeholder, but the table puts the values on the rows.
            pt.values_axis = "row".into();
            pt.values_position = pt.rows.len() as i64;
            if let Some(p) = def
                .data_position
                .filter(|&p| p >= 0 && p < pt.rows.len() as i64)
            {
                pt.values_position = p;
            }
        }
        pt.filters = def.page_fields.iter().map(|&f| field_name(f)).collect();
        for (i, pf) in def.pivot_fields.iter().enumerate() {
            if !pf.axis.is_empty() && (pf.sort_type == "ascending" || pf.sort_type == "descending")
            {
                pt.axis_sort
                    .insert(field_name(i as i64), pf.sort_type.clone());
            }
        }
        let custom = &self.resolved_styles().custom_fmt;
        for df in &def.data_fields {
            let agg = if df.subtotal.is_empty() {
                "sum".to_string()
            } else {
                df.subtotal.clone()
            };
            let fmt_id = df.num_fmt_id.or_else(|| {
                usize::try_from(df.fld)
                    .ok()
                    .and_then(|i| def.pivot_fields.get(i))
                    .and_then(|pf| pf.num_fmt_id)
            });
            pt.values.push(PivotValueField {
                field: field_name(df.fld),
                aggregation: agg,
                display_name: df.name.clone(),
                num_fmt: fmt_id
                    .map(|id| crate::value::resolve_num_fmt(id, custom))
                    .unwrap_or_default(),
            });
        }
        Some(pt)
    }

    /// The cache definition part of a pivot table, through the
    /// rels of the pivot part, else the `pivotCaches` of the workbook by
    /// `cacheId`.
    fn cache_def_for(&mut self, pt_part: &str, cache_id: i64) -> Option<String> {
        if let Some(t) = self
            .rel_targets(pt_part, REL_PIVOT_CACHE_DEF)
            .into_iter()
            .next()
        {
            return Some(t);
        }
        let wb = self.part(WORKBOOK).ok()?.root()?;
        let rids: Vec<String> = wb
            .child("pivotCaches")?
            .children_named("pivotCache")
            .filter(|pc| crate::parse::int_or_limit(pc.attr_or("cacheId", "-1")) == cache_id)
            .map(|pc| pc.attr_or("id", "").to_string())
            .collect();
        for rid in rids {
            let rels = self.part(WORKBOOK_RELS).ok()?.root()?;
            if let Some(ch) = rels
                .children_named("Relationship")
                .find(|ch| ch.attr_or("Id", "") == rid)
            {
                return Some(path_clean(&path_join(&["xl", ch.attr_or("Target", "")])));
            }
        }
        None
    }

    /// Leaves a part out of the save, and removes its content-type
    /// override.
    fn drop_part(&mut self, name: &str) -> Result<(), Error> {
        self.deleted.insert(name.to_string());
        self.added.remove(name);
        self.parsed.remove(name);
        self.dirty.remove(name);
        let ct = self.root_mut(CONTENT_TYPES)?;
        let part_name = format!("/{name}");
        super::remove_children(ct, |ch| {
            ch.tag == "Override" && ch.attr_or("PartName", "") == part_name
        });
        Ok(())
    }

    /// Removes every pivot table and cache, with their relationships and
    /// workbook entries.
    pub fn remove_pivot_tables(&mut self) -> Result<(), Error> {
        self.root_mut(CONTENT_TYPES)?;
        for (_, part) in self.sheet_parts() {
            let pt_parts = self.rel_targets(&part, REL_PIVOT_TABLE);
            if pt_parts.is_empty() {
                continue;
            }
            for pt_part in pt_parts {
                for cache in self.rel_targets(&pt_part, REL_PIVOT_CACHE_DEF) {
                    for recs in self.rel_targets(&cache, REL_PIVOT_CACHE_RECS) {
                        self.drop_part(&recs)?;
                    }
                    self.drop_part(&rels_name_of(&cache))?;
                    self.drop_part(&cache)?;
                }
                self.drop_part(&rels_name_of(&pt_part))?;
                self.drop_part(&pt_part)?;
            }
            if let Ok(rels) = self.root_mut(&rels_name_of(&part)) {
                super::remove_children(rels, |ch| {
                    ch.tag == "Relationship" && ch.attr_or("Type", "") == REL_PIVOT_TABLE
                });
            }
        }

        let rids: Vec<String> = match self.root_mut(WORKBOOK)?.child("pivotCaches") {
            Some(pcs) => pcs
                .children_named("pivotCache")
                .map(|pc| pc.attr_or("id", "").to_string())
                .collect(),
            None => return Ok(()),
        };
        self.root_mut(WORKBOOK_RELS)?;
        for rid in rids {
            let targets: Vec<String> = self
                .root_mut(WORKBOOK_RELS)?
                .children_named("Relationship")
                .filter(|ch| ch.attr_or("Id", "") == rid)
                .map(|ch| path_clean(&path_join(&["xl", ch.attr_or("Target", "")])))
                .collect();
            for target in targets {
                self.drop_part(&target)?;
                self.drop_part(&rels_name_of(&target))?;
            }
            let rels = self.root_mut(WORKBOOK_RELS)?;
            super::remove_children(rels, |ch| {
                ch.tag == "Relationship" && ch.attr_or("Id", "") == rid
            });
        }
        super::remove_children(self.root_mut(WORKBOOK)?, |e| e.tag == "pivotCaches");
        Ok(())
    }

    /// Adds a pivot table: the cache definition (field names from the
    /// header row of the source, `refreshOnLoad` so a consumer computes the
    /// values), empty cache records, the table definition, and their
    /// relationships and content types.
    pub fn add_pivot_table(&mut self, pt: &PivotTable) -> Result<(), Error> {
        self.sheet(&pt.source_sheet)?;
        let src = parse_range(&pt.source_range)?;
        self.sheet(&pt.target_sheet)?;
        if pt.location.is_empty() {
            return Err(Error::PivotLocation(pt.name.clone()));
        }
        // Every part that the wiring changes must exist before the first
        // change, so that a failure leaves the file as it was.
        for part in [WORKBOOK, WORKBOOK_RELS, CONTENT_TYPES] {
            self.part(part)?;
        }

        // The field names of the header row: a repeat gets the lowest count
        // from 2 that makes it unique.
        let mut fields: Vec<String> = Vec::new();
        let mut field_idx: HashMap<String, usize> = HashMap::new();
        let mut source = self.sheet(&pt.source_sheet)?;
        for col in src.start_col..=src.end_col {
            let i = (col - src.start_col) as usize;
            let text = source.header_text(src.start_row, col);
            let mut name = if text.is_empty() {
                format!("Field{}", i + 1)
            } else {
                text.clone()
            };
            if let Some(producer) = pt.cache_fields.get(i) {
                if source.cache_name_matches(producer, &text, src.start_row, col) {
                    name = producer.clone();
                }
            }
            let base = name.clone();
            let mut k = 2;
            while field_idx.contains_key(&name) {
                name = format!("{base}{k}");
                k += 1;
            }
            field_idx.insert(name.clone(), fields.len());
            fields.push(name);
        }
        let resolve = |names: &[String], axis: &'static str| -> Result<Vec<usize>, Error> {
            names
                .iter()
                .map(|n| {
                    field_idx.get(n).copied().ok_or_else(|| Error::PivotField {
                        axis,
                        name: n.clone(),
                    })
                })
                .collect()
        };
        let row_idx = resolve(&pt.rows, "row")?;
        let col_idx = resolve(&pt.cols, "column")?;
        let page_idx = resolve(&pt.filters, "filter")?;
        if !matches!(pt.values_axis.as_str(), "" | "row" | "col") {
            return Err(Error::PivotValuesAxis(pt.values_axis.clone()));
        }
        let mut sort_of: HashMap<usize, &str> = HashMap::new();
        let on_axis =
            |n: &String| pt.rows.contains(n) || pt.cols.contains(n) || pt.filters.contains(n);
        for (name, order) in &pt.axis_sort {
            if order != "ascending" && order != "descending" {
                return Err(Error::PivotSortOrder {
                    order: order.clone(),
                    field: name.clone(),
                });
            }
            if !on_axis(name) {
                return Err(Error::PivotSortField(name.clone()));
            }
            sort_of.insert(field_idx[name], order);
        }
        let mut data_fields = Vec::with_capacity(pt.values.len());
        for v in &pt.values {
            let idx = *field_idx.get(&v.field).ok_or_else(|| Error::PivotField {
                axis: "value",
                name: v.field.clone(),
            })?;
            let agg = if v.aggregation.is_empty() {
                "sum"
            } else {
                v.aggregation.as_str()
            };
            data_fields.push(DataField {
                idx,
                agg: agg.to_string(),
                display: display_name(&v.display_name, agg, &v.field),
                fmt_id: 0,
            });
        }
        // The number formats resolve only after every check, so a refused
        // table leaves the styles part as it was.
        for (df, v) in data_fields.iter_mut().zip(&pt.values) {
            df.fmt_id = match super::styles::builtin_num_fmt_id(&v.num_fmt) {
                Some(id) => id,
                None => super::styles::num_fmt_id_for(self.styles_root()?, &v.num_fmt),
            };
        }

        let mut n = 1;
        while self.part_exists(&format!("xl/pivotCache/pivotCacheDefinition{n}.xml")) {
            n += 1;
        }
        let cache_part = format!("xl/pivotCache/pivotCacheDefinition{n}.xml");
        let recs_part = format!("xl/pivotCache/pivotCacheRecords{n}.xml");
        let mut tn = 1;
        while self.part_exists(&format!("xl/pivotTables/pivotTable{tn}.xml")) {
            tn += 1;
        }
        let table_part = format!("xl/pivotTables/pivotTable{tn}.xml");

        let mut cd = format!(
            "{XML_HEADER}\n<pivotCacheDefinition {SPREADSHEET_MAIN_XNS} {RELATIONSHIPS_XNS} r:id=\"rId1\" refreshOnLoad=\"1\" recordCount=\"0\">\
             <cacheSource type=\"worksheet\"><worksheetSource ref=\"{}\" sheet=\"{}\"/></cacheSource><cacheFields count=\"{}\">",
            xml_escape(&pt.source_range),
            xml_escape(&pt.source_sheet),
            fields.len()
        );
        for name in &fields {
            cd.push_str(&format!(
                "<cacheField name=\"{}\" numFmtId=\"0\"><sharedItems/></cacheField>",
                xml_escape(name)
            ));
        }
        cd.push_str("</cacheFields></pivotCacheDefinition>\n");
        self.set_part(&cache_part, cd.as_bytes())?;
        self.set_part(
            &recs_part,
            format!("{XML_HEADER}\n<pivotCacheRecords {SPREADSHEET_MAIN_XNS} count=\"0\"/>\n")
                .as_bytes(),
        )?;
        self.set_part(
            &format!("{}/_rels/{}.rels", path_dir(&cache_part), path_base(&cache_part)),
            format!(
                "{XML_HEADER}\n{RELS_OPEN}\n<Relationship Id=\"rId1\" Type=\"{REL_PIVOT_CACHE_RECS}\" Target=\"{}\"/>\n</Relationships>\n",
                path_base(&recs_part)
            )
            .as_bytes(),
        )?;

        let cache_id = self.register_pivot_cache(&cache_part)?;

        let layout = PivotLayout {
            fields: &fields,
            row_idx: &row_idx,
            col_idx: &col_idx,
            page_idx: &page_idx,
            sort_of: &sort_of,
            data_fields: &data_fields,
        };
        let table = pivot_table_xml(pt, cache_id, &layout);
        match table {
            Some(t) => self.set_part(&table_part, t.as_bytes())?,
            // A field name that is not UTF-8 cannot be written.
            None => return Err(Error::PartUtf8(table_part)),
        }
        let rel_to_cache = rel_path(&path_dir(&table_part), &cache_part);
        self.set_part(
            &format!("{}/_rels/{}.rels", path_dir(&table_part), path_base(&table_part)),
            format!(
                "{XML_HEADER}\n{RELS_OPEN}\n<Relationship Id=\"rId1\" Type=\"{REL_PIVOT_CACHE_DEF}\" Target=\"{rel_to_cache}\"/>\n</Relationships>\n"
            )
            .as_bytes(),
        )?;

        self.sheet(&pt.target_sheet)?
            .add_sheet_rel(REL_PIVOT_TABLE, &table_part)?;
        let ct = self.root_mut(CONTENT_TYPES)?;
        for (part, ctype) in [
            (&cache_part, CT_PIVOT_CACHE_DEF),
            (&recs_part, CT_PIVOT_CACHE_RECS),
            (&table_part, CT_PIVOT_TABLE),
        ] {
            let over = ct.create_element("Override");
            over.create_attr("PartName", &format!("/{part}"));
            over.create_attr("ContentType", ctype);
        }
        Ok(())
    }

    /// Adds a `pivotCaches` entry of the workbook (the next `cacheId` and a
    /// new relationship) for a cache definition, and gives the `cacheId`.
    fn register_pivot_cache(&mut self, cache_part: &str) -> Result<i64, Error> {
        self.root_mut(WORKBOOK)?;
        let rels = self.root_mut(WORKBOOK_RELS)?;
        let rid = next_rel_id(rels);
        let rel = rels.create_element("Relationship");
        rel.create_attr("Id", &rid);
        rel.create_attr("Type", REL_PIVOT_CACHE_DEF);
        rel.create_attr(
            "Target",
            cache_part.strip_prefix("xl/").unwrap_or(cache_part),
        );

        let wb = self.root_mut(WORKBOOK)?;
        let id_attr = rel_id_attr(wb);
        let pcs = wb.ensure_child_in_order("pivotCaches", WORKBOOK_ORDER);
        // `cacheId` is an `xsd:unsignedInt`.
        let cache_id = next_free_id(
            pcs.children_named("pivotCache")
                .filter_map(|pc| pc.attr_or("cacheId", "0").parse().ok()),
            1,
            i64::from(u32::MAX),
        );
        let pc = pcs.create_element("pivotCache");
        pc.create_attr("cacheId", &cache_id.to_string());
        pc.create_attr(&id_attr, &rid);
        Ok(cache_id)
    }

    /// Puts these names in place of the defined names of the workbook.
    pub fn set_defined_names(&mut self, names: &[DefinedName]) -> Result<(), Error> {
        let wb = self.root_mut(WORKBOOK)?;
        if names.is_empty() {
            super::remove_children(wb, |e| e.tag == "definedNames");
            return Ok(());
        }
        // One container holds the names; the repeats of a damaged file go.
        let repeats: Vec<usize> = super::indexed(wb, "definedNames")
            .skip(1)
            .map(|(i, _)| i)
            .collect();
        for at in repeats.into_iter().rev() {
            wb.remove_at(at);
        }
        let container_prefix = wb.child("definedNames").unwrap_or(wb).space.clone();
        let dn = wb.ensure_child_in_order("definedNames", WORKBOOK_ORDER);
        dn.space.clone_from(&container_prefix);
        dn.children.retain(
            |node| !matches!(node, crate::dom::Node::Element(el) if el.tag == "definedName"),
        );
        for n in names {
            let el = dn.create_element("definedName");
            el.space.clone_from(&container_prefix);
            for (key, value) in &n.extra_attributes {
                if !matches!(key.as_str(), "name" | "localSheetId" | "hidden") {
                    el.create_attr(key, value);
                }
            }
            el.create_attr("name", &n.name);
            if let Some(ls) = n.local_sheet {
                el.create_attr("localSheetId", &ls.to_string());
            }
            if n.hidden {
                el.create_attr("hidden", "1");
            }
            el.set_text(&n.refers_to);
        }
        Ok(())
    }

    /// The defined names of the workbook, with the
    /// changes of this session.
    pub fn defined_names(&mut self) -> Vec<DefinedName> {
        let Some(dn) = self
            .root(WORKBOOK)
            .ok()
            .and_then(|r| r.child("definedNames"))
        else {
            return Vec::new();
        };
        dn.children_named("definedName")
            .map(|el| crate::parse::read_defined_name(el).0)
            .collect()
    }
}

/// A data field of a table that `add_pivot_table` writes.
struct DataField {
    idx: usize,
    agg: String,
    /// `None` when the default name is not UTF-8 (see `display_name`).
    display: Option<String>,
    fmt_id: i64,
}

/// The name of a data field: the given name, else the aggregation with its
/// first byte in upper case, " of " and the field. The default name changes
/// only the first byte, so it is not UTF-8 when the aggregation starts with
/// a character of more than one byte: `None`.
fn display_name(given: &str, agg: &str, field: &str) -> Option<String> {
    if !given.is_empty() {
        return Some(given.to_string());
    }
    let first = agg.as_bytes()[0];
    if !first.is_ascii() {
        return None;
    }
    Some(format!(
        "{}{} of {field}",
        char::from(first.to_ascii_uppercase()),
        &agg[1..]
    ))
}

/// The fields of a pivot table and where they go: the cache field names,
/// the field indices on the row, column and page axes, the sort order of
/// each sorted field, and the value fields.
#[derive(Clone, Copy)]
struct PivotLayout<'a> {
    fields: &'a [String],
    row_idx: &'a [usize],
    col_idx: &'a [usize],
    page_idx: &'a [usize],
    sort_of: &'a HashMap<usize, &'a str>,
    data_fields: &'a [DataField],
}

/// The `pivotTableDefinition` part, or `None` when a data field name is not
/// UTF-8.
fn pivot_table_xml(pt: &PivotTable, cache_id: i64, layout: &PivotLayout<'_>) -> Option<String> {
    let PivotLayout {
        fields,
        row_idx,
        col_idx,
        page_idx,
        sort_of,
        data_fields,
    } = *layout;
    let style = if pt.style_name.is_empty() {
        DEFAULT_PIVOT_STYLE
    } else {
        &pt.style_name
    };
    let data_caption = if pt.data_caption.is_empty() {
        "Values"
    } else {
        &pt.data_caption
    };
    // The "Values" placeholder: only for two or more value fields; where
    // asked, else last on the column axis.
    let (values_axis, mut values_pos) = match pt.values_axis.as_str() {
        _ if data_fields.len() < 2 => ("", pt.values_position),
        "" => ("col", col_idx.len() as i64),
        a => (a, pt.values_position),
    };
    let axis_len = if values_axis == "row" {
        row_idx.len()
    } else {
        col_idx.len()
    } as i64;
    values_pos = values_pos.clamp(0, axis_len);

    let mut tb = format!(
        "{XML_HEADER}\n<pivotTableDefinition {SPREADSHEET_MAIN_XNS} name=\"{}\" cacheId=\"{cache_id}\" dataCaption=\"{}\"",
        xml_escape(&pt.name),
        xml_escape(data_caption)
    );
    let opt_attr = |tb: &mut String, name: &str, v: &str| {
        if !v.is_empty() {
            tb.push_str(&format!(" {name}=\"{}\"", xml_escape(v)));
        }
    };
    opt_attr(&mut tb, "grandTotalCaption", &pt.grand_total_caption);
    if pt.show_error {
        tb.push_str(" showError=\"1\"");
    }
    opt_attr(&mut tb, "errorCaption", &pt.error_caption);
    if pt.hide_missing {
        tb.push_str(" showMissing=\"0\"");
    }
    opt_attr(&mut tb, "missingCaption", &pt.missing_caption);
    if values_axis == "row" {
        tb.push_str(" dataOnRows=\"1\"");
    }
    if !values_axis.is_empty() && values_pos < axis_len {
        tb.push_str(&format!(" dataPosition=\"{values_pos}\""));
    }
    opt_attr(&mut tb, "rowHeaderCaption", &pt.row_header_caption);
    opt_attr(&mut tb, "colHeaderCaption", &pt.col_header_caption);
    let gt = |on: bool| if on { "1" } else { "0" };
    tb.push_str(&format!(
        " rowGrandTotals=\"{}\" colGrandTotals=\"{}\">",
        gt(pt.row_grand_totals),
        gt(pt.col_grand_totals)
    ));
    let loc = pt.location_info.unwrap_or(PivotLocation {
        first_header_row: 1,
        first_data_row: 2,
        first_data_col: 1,
        ..Default::default()
    });
    tb.push_str(&format!(
        "<location ref=\"{}\" firstHeaderRow=\"{}\" firstDataRow=\"{}\" firstDataCol=\"{}\"",
        xml_escape(&pt.location),
        loc.first_header_row,
        loc.first_data_row,
        loc.first_data_col
    ));
    if loc.row_page_count > 0 {
        tb.push_str(&format!(" rowPageCount=\"{}\"", loc.row_page_count));
    }
    if loc.col_page_count > 0 {
        tb.push_str(&format!(" colPageCount=\"{}\"", loc.col_page_count));
    }
    tb.push_str("/>");

    // The last axis that names a field wins.
    let mut axis: HashMap<usize, &str> = HashMap::new();
    for (idxs, name) in [
        (row_idx, "axisRow"),
        (col_idx, "axisCol"),
        (page_idx, "axisPage"),
    ] {
        for &i in idxs {
            axis.insert(i, name);
        }
    }
    tb.push_str(&format!("<pivotFields count=\"{}\">", fields.len()));
    for i in 0..fields.len() {
        tb.push_str("<pivotField");
        if let Some(ax) = axis.get(&i) {
            tb.push_str(&format!(" axis=\"{ax}\""));
        }
        if data_fields.iter().any(|df| df.idx == i) {
            tb.push_str(" dataField=\"1\"");
        }
        if let Some(order) = sort_of.get(&i) {
            tb.push_str(&format!(" sortType=\"{order}\""));
        }
        tb.push_str(" showAll=\"0\"/>");
    }
    tb.push_str("</pivotFields>");

    let pos = values_pos as usize;
    let with_values = |idxs: &[usize], ax: &str| -> Vec<i64> {
        let mut out: Vec<i64> = idxs.iter().map(|&i| i as i64).collect();
        if values_axis == ax {
            out.insert(pos, VALUES_FIELD_INDEX);
        }
        out
    };
    let write_axis = |tb: &mut String, el: &str, idxs: &[i64]| {
        if idxs.is_empty() {
            return;
        }
        tb.push_str(&format!("<{el} count=\"{}\">", idxs.len()));
        for i in idxs {
            tb.push_str(&format!("<field x=\"{i}\"/>"));
        }
        tb.push_str(&format!("</{el}>"));
    };
    write_axis(&mut tb, "rowFields", &with_values(row_idx, "row"));
    write_axis(&mut tb, "colFields", &with_values(col_idx, "col"));
    if !page_idx.is_empty() {
        tb.push_str(&format!("<pageFields count=\"{}\">", page_idx.len()));
        for i in page_idx {
            tb.push_str(&format!("<pageField fld=\"{i}\" hier=\"-1\"/>"));
        }
        tb.push_str("</pageFields>");
    }
    if !data_fields.is_empty() {
        tb.push_str(&format!("<dataFields count=\"{}\">", data_fields.len()));
        for df in data_fields {
            tb.push_str(&format!(
                "<dataField name=\"{}\" fld=\"{}\"",
                xml_escape(df.display.as_deref()?),
                df.idx
            ));
            if df.agg != "sum" {
                tb.push_str(&format!(" subtotal=\"{}\"", xml_escape(&df.agg)));
            }
            tb.push_str(" baseField=\"0\" baseItem=\"0\"");
            if df.fmt_id != 0 {
                tb.push_str(&format!(" numFmtId=\"{}\"", df.fmt_id));
            }
            tb.push_str("/>");
        }
        tb.push_str("</dataFields>");
    }
    tb.push_str(&format!(
        "<pivotTableStyleInfo name=\"{}\" showRowHeaders=\"1\" showColHeaders=\"1\" showLastColumn=\"1\"/>",
        xml_escape(style)
    ));
    tb.push_str("</pivotTableDefinition>\n");
    Some(tb)
}

/// The attributes and lists of a `pivotTableDefinition` that
/// `read_pivot_table` uses.
#[derive(Default)]
struct PivotDef {
    name: String,
    cache_id: i64,
    row_grand_totals: String,
    col_grand_totals: String,
    data_on_rows: String,
    data_position: Option<i64>,
    data_caption: String,
    row_header_caption: String,
    col_header_caption: String,
    grand_total_caption: String,
    missing_caption: String,
    show_missing: String,
    error_caption: String,
    show_error: String,
    location_ref: String,
    location: PivotLocation,
    pivot_fields: Vec<PivotFieldDef>,
    row_fields: Vec<i64>,
    col_fields: Vec<i64>,
    page_fields: Vec<i64>,
    data_fields: Vec<DataFieldDef>,
    style_name: String,
}

struct PivotFieldDef {
    axis: String,
    num_fmt_id: Option<i64>,
    sort_type: String,
}

struct DataFieldDef {
    name: String,
    fld: i64,
    subtotal: String,
    num_fmt_id: Option<i64>,
}

impl PivotDef {
    /// An attribute that is not a number is an error of the whole read, and
    /// so is a repeated element that CT_pivotTableDefinition allows once.
    fn read(root: &Element) -> Result<PivotDef, ShapeError> {
        let int = |el: &Element, k: &str| attr_int(el, k).map(Option::unwrap_or_default);
        let mut d = PivotDef {
            name: attr_str(root, "name"),
            cache_id: int(root, "cacheId")?,
            row_grand_totals: attr_str(root, "rowGrandTotals"),
            col_grand_totals: attr_str(root, "colGrandTotals"),
            data_on_rows: attr_str(root, "dataOnRows"),
            data_position: attr_int(root, "dataPosition")?,
            data_caption: attr_str(root, "dataCaption"),
            row_header_caption: attr_str(root, "rowHeaderCaption"),
            col_header_caption: attr_str(root, "colHeaderCaption"),
            grand_total_caption: attr_str(root, "grandTotalCaption"),
            missing_caption: attr_str(root, "missingCaption"),
            show_missing: attr_str(root, "showMissing"),
            error_caption: attr_str(root, "errorCaption"),
            show_error: attr_str(root, "showError"),
            ..Default::default()
        };
        if let Some(loc) = one(root, "location")? {
            if let Some(v) = attr_last(loc, "ref") {
                d.location_ref = v.to_string();
            }
            let l = &mut d.location;
            for (k, slot) in [
                ("firstHeaderRow", &mut l.first_header_row),
                ("firstDataRow", &mut l.first_data_row),
                ("firstDataCol", &mut l.first_data_col),
                ("rowPageCount", &mut l.row_page_count),
                ("colPageCount", &mut l.col_page_count),
            ] {
                if let Some(v) = attr_int(loc, k)? {
                    *slot = v;
                }
            }
        }
        for pf in kids2(root, "pivotFields", "pivotField")? {
            d.pivot_fields.push(PivotFieldDef {
                axis: attr_str(pf, "axis"),
                num_fmt_id: attr_int(pf, "numFmtId")?,
                sort_type: attr_str(pf, "sortType"),
            });
        }
        for f in kids2(root, "rowFields", "field")? {
            d.row_fields.push(int(f, "x")?);
        }
        for f in kids2(root, "colFields", "field")? {
            d.col_fields.push(int(f, "x")?);
        }
        for f in kids2(root, "pageFields", "pageField")? {
            d.page_fields.push(int(f, "fld")?);
        }
        for df in kids2(root, "dataFields", "dataField")? {
            d.data_fields.push(DataFieldDef {
                name: attr_str(df, "name"),
                fld: int(df, "fld")?,
                subtotal: attr_str(df, "subtotal"),
                num_fmt_id: attr_int(df, "numFmtId")?,
            });
        }
        if let Some(st) = one(root, "pivotTableStyleInfo")? {
            if let Some(v) = attr_last(st, "name") {
                d.style_name = v.to_string();
            }
        }
        Ok(d)
    }
}

impl SheetEdit<'_> {
    /// The display text of a header cell of a pivot
    /// source (the rule of `Cell::text` of the reader).
    fn header_text(&mut self, row: i64, col: i64) -> String {
        let cd = self.cell(row, col);
        let f = match cd.value {
            Value::Empty => return String::new(),
            Value::String(s) | Value::Error(s) => return s,
            Value::Bool(b) => return if b { "TRUE" } else { "FALSE" }.into(),
            Value::Number(f) | Value::Date { serial: f, .. } => f,
        };
        let raw = RawCell {
            pos: Some((0, 0)),
            typ: String::new(),
            value: omnidoc_xml::number::format_g(f),
            style_idx: cd.style_id,
            formula: String::new(),
            shared_si: None,
        };
        let date1904 = self.file.date1904();
        crate::value::display_value(&raw, &[], self.file.resolved_styles(), date1904)
    }

    /// True when a producer's cache field name still names the header cell
    /// with the display text `text`: the same text, the text with a repeat
    /// count from 2, or the same number or date in another format.
    fn cache_name_matches(&mut self, name: &str, text: &str, row: i64, col: i64) -> bool {
        if name == text || text.is_empty() {
            return true;
        }
        if let Some(rest) = name.strip_prefix(text).filter(|r| !r.is_empty()) {
            if rest
                .parse::<i64>()
                .is_ok_and(|n| n >= 2 && n.to_string() == rest)
            {
                return true;
            }
        }
        match self.cell(row, col).value {
            Value::Number(f) => {
                omnidoc_xml::number::parse_float(&name.replace(',', "")).is_some_and(|v| v == f)
            }
            Value::Date { time, .. } => {
                let (y, m, d) = time.ymd();
                CACHE_NAME_LAYOUTS
                    .iter()
                    .any(|l| crate::time::parse_date(l, name) == Some((y, m, d)))
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn workbook_with(f: &mut File, body: &str) {
        let wb = format!(r#"<workbook {SPREADSHEET_MAIN_XNS}><sheets/>{body}</workbook>"#);
        f.set_part(WORKBOOK, wb.as_bytes()).unwrap();
    }

    fn count(f: &mut File, tag: &str) -> usize {
        f.root(WORKBOOK).unwrap().children_named(tag).count()
    }

    #[test]
    fn removing_pivot_tables_removes_repeated_pivot_caches() {
        let mut f = File::new();
        workbook_with(
            &mut f,
            r#"<pivotCaches/><pivotCaches><pivotCache cacheId="1" r:id="rId9"/></pivotCaches>"#,
        );
        f.remove_pivot_tables().unwrap();
        assert_eq!(count(&mut f, "pivotCaches"), 0);
    }

    #[test]
    fn setting_no_defined_names_removes_repeated_containers() {
        let mut f = File::new();
        workbook_with(
            &mut f,
            r#"<definedNames><definedName name="A">1</definedName></definedNames><definedNames><definedName name="B">2</definedName></definedNames>"#,
        );
        f.set_defined_names(&[]).unwrap();
        assert_eq!(count(&mut f, "definedNames"), 0);
    }

    #[test]
    fn setting_defined_names_leaves_one_container() {
        let mut f = File::new();
        workbook_with(
            &mut f,
            r#"<definedNames><definedName name="A">1</definedName></definedNames><definedNames><definedName name="B">2</definedName></definedNames>"#,
        );
        let names = [DefinedName {
            name: "C".into(),
            refers_to: "3".into(),
            ..DefinedName::default()
        }];
        f.set_defined_names(&names).unwrap();
        assert_eq!(count(&mut f, "definedNames"), 1);
        assert_eq!(f.defined_names(), names);
    }

    #[test]
    fn editing_a_range_preserves_attributes_on_each_defined_name() {
        let mut file = File::new();
        let wb = format!(
            r#"<workbook {SPREADSHEET_MAIN_XNS}><sheets/>
            <definedNames xmlns:ext="urn:producer">
              <definedName name="Rate" comment="A &amp; B" function="1" ext:name="metadata">1</definedName>
              <definedName name="_xlnm.Print_Area" localSheetId="0" hidden="1" publishToServer="0" shortcutKey="P">Sheet1!$A$1</definedName>
            </definedNames></workbook>"#
        );
        file.set_part(WORKBOOK, wb.as_bytes()).unwrap();
        let mut names = file.defined_names();
        let saved = file.save().unwrap();
        assert_eq!(
            crate::Workbook::open_bytes(&saved).unwrap().defined_names,
            names
        );
        assert_eq!(names[0].name, "Rate");
        assert_eq!(names[0].extra_attributes["ext:name"], "metadata");
        assert_eq!(names[0].extra_attributes["comment"], "A & B");
        assert_eq!(names[0].extra_attributes["function"], "1");
        assert_eq!(names[1].extra_attributes["publishToServer"], "0");
        assert_eq!(names[1].extra_attributes["shortcutKey"], "P");
        assert!(names[1].hidden);
        assert_eq!(names[1].local_sheet, Some(0));
        names[0].refers_to = "2".into();
        file.set_defined_names(&names).unwrap();
        let mut reopened = File::edit(file.save().unwrap()).unwrap();
        assert_eq!(reopened.defined_names(), names);
        assert_eq!(
            reopened
                .root(WORKBOOK)
                .unwrap()
                .child("definedNames")
                .unwrap()
                .attr("xmlns:ext"),
            Some("urn:producer")
        );
    }

    // Each layout is a date layout: written in its own form, the reference
    // date reads back.
    #[test]
    fn cache_name_layouts_are_date_layouts() {
        for layout in CACHE_NAME_LAYOUTS {
            assert_eq!(
                crate::time::parse_date(layout, layout),
                Some((2006, 1, 2)),
                "{layout}"
            );
        }
    }

    fn with_caches(ids: &[&str]) -> File {
        let mut f = File::new();
        let caches: String = ids
            .iter()
            .map(|id| format!("<pivotCache cacheId=\"{id}\" r:id=\"rId1\"/>"))
            .collect();
        let wb = format!(
            "<workbook {SPREADSHEET_MAIN_XNS} xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"><sheets><sheet name=\"Sheet1\" sheetId=\"1\" r:id=\"rId1\"/></sheets><pivotCaches>{caches}</pivotCaches></workbook>"
        );
        f.set_part(WORKBOOK, wb.as_bytes()).unwrap();
        f
    }

    #[test]
    fn cache_id_after_the_largest() {
        let mut f = with_caches(&["1", "7"]);
        assert_eq!(f.register_pivot_cache("xl/pivotCache/c.xml").unwrap(), 8);
    }

    // `cacheId` is an `xsd:unsignedInt` (ECMA-376 Part 1, `pivotCache`). An
    // id out of that range takes no place, and the id after the largest
    // valid id is the first free one when that is past the range.
    #[test]
    fn cache_id_stays_an_unsigned_int() {
        let mut f = with_caches(&["1", "4294967295", "9223372036854775807", "-4"]);
        assert_eq!(f.register_pivot_cache("xl/pivotCache/c.xml").unwrap(), 2);
        let mut f = with_caches(&["4294967294"]);
        assert_eq!(
            f.register_pivot_cache("xl/pivotCache/c.xml").unwrap(),
            4294967295
        );
    }

    /// A pivot table added after the pivot tables were removed in the same
    /// session gets parts that `save` writes: a removed part name is not
    /// used again, since `save` leaves out each part of that name.
    #[test]
    fn a_pivot_table_added_after_a_remove_is_saved() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../testdata/external/xlsx/ExcelPivotTableSample.xlsx"
        );
        let mut file = File::edit(std::fs::read(path).unwrap()).unwrap();
        let tables = file.pivot_tables();
        assert_eq!(tables.len(), 2);
        file.remove_pivot_tables().unwrap();
        file.add_pivot_table(&tables[0]).unwrap();
        let saved = file.save().unwrap();
        let back = File::edit(saved).unwrap().pivot_tables();
        assert_eq!(back.len(), 1);
        assert_eq!(back[0].name, tables[0].name);
    }
}
