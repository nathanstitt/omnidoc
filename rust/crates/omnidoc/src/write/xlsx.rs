//! The tables of the box tree as an XLSX workbook. Port of Go
//! `pkg/internal/xlsxwrite` and `xlsxwrite_backend.go`.
//!
//! One worksheet for each table, with the name of its caption; a span is a
//! merged range, a header cell is bold, and a text that is a number in its
//! shortest form is a number cell. Other content is not written (the count
//! is logged); a document with no table gives one empty sheet.

use std::collections::HashSet;
use std::fmt::Write as _;
use std::io::Write;

use omnidoc_gostd::format_g;
use omnidoc_layout_css::{BoxNode, DisplayKind};
use omnidoc_xlsx::column_name;

use super::boxwalk::{build_occupancy_grid, cell_plain_text, collect_tables, Grid};
use crate::{Document, Error, Logf};

/// Go `XLSXOptions`.
#[derive(Clone, Default)]
pub struct XlsxOptions {
    /// Receives the notes of what the format cannot hold.
    pub logf: Option<Logf>,
}

impl Document {
    /// Go `WriteXLSX`: the tables of the document as a workbook, one sheet
    /// for each table.
    pub fn write_xlsx(&self, out: &mut dyn Write, opts: &XlsxOptions) -> Result<(), Error> {
        let root = self.structure_root("WriteXLSX")?;
        let log = |m: &str| {
            if let Some(f) = &opts.logf {
                f(m);
            }
        };
        let (tables, dropped) = collect_tables(root);
        if tables.is_empty() {
            log("xlsxwrite: document has no tables; writing a workbook with one empty sheet");
        } else if dropped > 0 {
            log(&format!(
                "xlsxwrite: dropped {dropped} non-table block(s); XLSX carries tables only"
            ));
        }
        let mut names = SheetNamer::default();
        let mut sheets: Vec<(String, String)> = tables
            .iter()
            .enumerate()
            .map(|(i, t)| (names.pick(&caption_text(t), i), sheet_xml(t)))
            .collect();
        if sheets.is_empty() {
            sheets.push((
                "Sheet1".into(),
                format!("{SHEET_OPEN}<sheetData/></worksheet>"),
            ));
        }
        let err = |e: String| Error::other(format!("omnidoc: write xlsx: xlsxwrite: {e}"));
        let data = package(&sheets).map_err(err)?;
        out.write_all(&data).map_err(|e| err(e.to_string()))
    }
}

fn caption_text(table: &BoxNode) -> String {
    table
        .children
        .iter()
        .find(|c| c.display == DisplayKind::TableCaption)
        .map(cell_plain_text)
        .unwrap_or_default()
}

/// A character that XML 1.0 allows. Go writes the others, and Excel then
/// cannot read the part (rule xml-chars of `tests/write.rs`).
fn is_xml_char(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\r' | '\u{20}'..='\u{D7FF}' | '\u{E000}'..='\u{FFFD}' | '\u{10000}'..)
}

fn escape(s: &str, attr: bool) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars().filter(|&c| is_xml_char(c)) {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' if attr => out.push_str("&quot;"),
            _ => out.push(c),
        }
    }
    out
}

/// The most characters of a sheet name (Excel counts UTF-16 units).
const MAX_SHEET_NAME: usize = 31;

/// `s` cut to `max` UTF-16 units at a character boundary. Go cuts at a
/// byte, which can split a character (rule `fixed/xlsx-sheet-names`).
fn cut_utf16(s: &str, max: usize) -> &str {
    let mut units = 0;
    for (i, c) in s.char_indices() {
        units += c.len_utf16();
        if units > max {
            return &s[..i];
        }
    }
    s
}

/// The ends that a sheet name cannot have: white space, and an apostrophe,
/// which Excel does not accept at an end (Go keeps it).
fn trim_name(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_whitespace() || c == '\'')
}

/// Go `sheetNamer`: valid names that are not the same with case ignored.
#[derive(Default)]
struct SheetNamer {
    used: HashSet<String>,
}

impl SheetNamer {
    fn pick(&mut self, caption: &str, index: usize) -> String {
        let clean: String = caption
            .chars()
            .filter(|&c| is_xml_char(c))
            .map(|c| match c {
                '[' | ']' | ':' | '*' | '?' | '/' | '\\' => ' ',
                c => c,
            })
            .collect();
        let mut name = trim_name(&clean).to_string();
        if name.is_empty() {
            name = format!("Table {}", index + 1);
        }
        name = trim_name(cut_utf16(&name, MAX_SHEET_NAME)).to_string();
        let base = name.clone();
        let mut i = 2;
        while self.used.contains(&name.to_lowercase()) {
            let suffix = format!(" {i}");
            let room = MAX_SHEET_NAME - suffix.len();
            name = format!("{}{suffix}", trim_name(cut_utf16(&base, room)));
            i += 1;
        }
        self.used.insert(name.to_lowercase());
        name
    }
}

const XML_HEAD: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n";
const SHEET_OPEN: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\">";

/// A cell of the grid is a merged range only when every slot of its
/// rectangle is still its own. A later cell can take slots of an earlier
/// one; Go then writes two ranges that overlap, which Excel does not
/// accept (rule `fixed/xlsx-overlap`).
fn owns_rect(grid: &Grid, idx: usize, r: usize, c: usize) -> bool {
    let cell = &grid.cells[idx];
    grid.slots[r..r + cell.row_span]
        .iter()
        .all(|line| line[c..c + cell.col_span].iter().all(|&s| s == Some(idx)))
}

/// Go `sheetXML`: the first slot of each cell has its value; the slots of
/// a span are empty and the span is a merged range.
fn sheet_xml(table: &BoxNode) -> String {
    let grid = build_occupancy_grid(table);
    let mut sb = format!("{SHEET_OPEN}<sheetData>");
    let mut merges = Vec::new();
    for (r, row) in grid.slots.iter().enumerate() {
        let _ = write!(sb, "<row r=\"{}\">", r + 1);
        for (c, slot) in row.iter().enumerate() {
            let Some(idx) = *slot else {
                continue;
            };
            let cell = &grid.cells[idx];
            if cell.row != r || cell.col != c {
                continue;
            }
            if (cell.row_span > 1 || cell.col_span > 1) && owns_rect(&grid, idx, r, c) {
                merges.push(format!(
                    "{}{}:{}{}",
                    column_name(c as i64 + 1),
                    r + 1,
                    column_name((c + cell.col_span) as i64),
                    r + cell.row_span
                ));
            }
            write_cell(&mut sb, r, c, &cell_plain_text(cell.cell), cell.header);
        }
        sb.push_str("</row>");
    }
    sb.push_str("</sheetData>");
    if !merges.is_empty() {
        let _ = write!(sb, "<mergeCells count=\"{}\">", merges.len());
        for m in &merges {
            let _ = write!(sb, "<mergeCell ref=\"{m}\"/>");
        }
        sb.push_str("</mergeCells>");
    }
    sb.push_str("</worksheet>");
    sb
}

/// Go `writeCell`: a number cell when the text is the shortest form of a
/// finite number (so "007" stays text), else an inline string. A header
/// cell has the bold style (xf 1).
fn write_cell(sb: &mut String, r: usize, c: usize, text: &str, header: bool) {
    if text.is_empty() && !header {
        return;
    }
    let at = format!("{}{}", column_name(c as i64 + 1), r + 1);
    let style = if header { " s=\"1\"" } else { "" };
    // Go also writes NaN and ±Inf as numbers, which Excel cannot read (rule
    // fixed/xlsx-non-finite).
    if let Some(f) = text.parse::<f64>().ok().filter(|f| f.is_finite()) {
        if format_g(f) == text || (f as i64).to_string() == text {
            let _ = write!(sb, "<c r=\"{at}\"{style}><v>{text}</v></c>");
            return;
        }
    }
    let _ = write!(
        sb,
        "<c r=\"{at}\"{style} t=\"inlineStr\"><is><t xml:space=\"preserve\">{}</t></is></c>",
        escape(text, false)
    );
}

const STYLES_XML: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
<fonts count="2"><font><sz val="11"/><name val="Calibri"/></font><font><b/><sz val="11"/><name val="Calibri"/></font></fonts>
<fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills>
<borders count="1"><border/></borders>
<cellXfs count="2"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/><xf numFmtId="0" fontId="1" fillId="0" borderId="0" applyFont="1"/></cellXfs>
</styleSheet>
"#;

/// Go `assemblePackage`: the parts in a fixed order with fixed times.
fn package(sheets: &[(String, String)]) -> Result<Vec<u8>, String> {
    let (mut wb_sheets, mut wb_rels, mut ct_sheets) = (String::new(), String::new(), String::new());
    for (i, (name, _)) in sheets.iter().enumerate() {
        let n = i + 1;
        let _ = write!(
            wb_sheets,
            "<sheet name=\"{}\" sheetId=\"{n}\" r:id=\"rId{n}\"/>",
            escape(name, true)
        );
        let _ = writeln!(wb_rels, "<Relationship Id=\"rId{n}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" Target=\"worksheets/sheet{n}.xml\"/>");
        let _ = writeln!(ct_sheets, "<Override PartName=\"/xl/worksheets/sheet{n}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/>");
    }
    let _ = writeln!(wb_rels, "<Relationship Id=\"rId{}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles\" Target=\"styles.xml\"/>", sheets.len() + 1);
    let mut parts: Vec<(String, String)> = vec![
        (
            "[Content_Types].xml".into(),
            format!("{XML_HEAD}<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\n<Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\n<Default Extension=\"xml\" ContentType=\"application/xml\"/>\n<Override PartName=\"/xl/workbook.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml\"/>\n{ct_sheets}<Override PartName=\"/xl/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml\"/>\n</Types>\n"),
        ),
        (
            "_rels/.rels".into(),
            format!("{XML_HEAD}<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\n<Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"xl/workbook.xml\"/>\n</Relationships>\n"),
        ),
        (
            "xl/workbook.xml".into(),
            format!("{XML_HEAD}<workbook xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"><sheets>{wb_sheets}</sheets></workbook>"),
        ),
        (
            "xl/_rels/workbook.xml.rels".into(),
            format!("{XML_HEAD}<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\n{wb_rels}</Relationships>"),
        ),
    ];
    for (i, (_, xml)) in sheets.iter().enumerate() {
        parts.push((format!("xl/worksheets/sheet{}.xml", i + 1), xml.clone()));
    }
    parts.push(("xl/styles.xml".into(), STYLES_XML.into()));

    let (time, date) = omnidoc_zip::dos_time(2000, 1, 1, 0, 0, 0);
    let mut zw = omnidoc_zip::Writer::new();
    for (name, data) in &parts {
        zw.add_deflated(name.as_bytes(), data.as_bytes(), time, date)
            .map_err(|e| format!("create part {name}: {e}"))?;
    }
    zw.finish().map_err(|e| format!("close package: {e}"))
}
