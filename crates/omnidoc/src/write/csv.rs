//! The tables of a document as delimiter-separated values. Port of Go
//! `pkg/internal/csvwrite` and `csvwrite_backend.go`.

use std::io::Write;

use omnidoc_layout_css::BoxNode;

use super::boxwalk::{build_occupancy_grid, cell_plain_text, collect_tables};
use crate::error::Repr;
use crate::{Document, Error, Format};

/// Go `CSVOptions`. It has no field now; the count of the blocks that are
/// not tables, or the note that the document has no table, is a `tracing`
/// warning.
#[derive(Clone, Default)]
pub struct CsvOptions {}

impl Document {
    /// Go `WriteCSV`: the tables of the document in document order, with
    /// one blank line between two tables. A spanned cell is written in each
    /// slot that it covers; the content that is not a table is dropped.
    pub fn write_csv(&self, out: &mut dyn Write, opts: &CsvOptions) -> Result<(), Error> {
        self.write_separated(out, b',', opts)
    }

    /// Go `WriteTSV`: `write_csv` with a tab.
    pub fn write_tsv(&self, out: &mut dyn Write, opts: &CsvOptions) -> Result<(), Error> {
        self.write_separated(out, b'\t', opts)
    }

    fn write_separated(
        &self,
        out: &mut dyn Write,
        comma: u8,
        _opts: &CsvOptions,
    ) -> Result<(), Error> {
        let format = if comma == b',' {
            Format::Csv
        } else {
            Format::Tsv
        };
        let _span = tracing::info_span!("omnidoc.write", to = format.as_str()).entered();
        let root = self.structure_root(format)?;
        write(root, out, comma).map_err(|source| Repr::Output { format, source }.into())
    }
}

fn write(root: &BoxNode, out: &mut dyn Write, comma: u8) -> std::io::Result<()> {
    let (tables, dropped) = collect_tables(root);
    if tables.is_empty() {
        tracing::warn!("csvwrite: document has no tables; output is empty");
        return Ok(());
    }
    if dropped > 0 {
        tracing::warn!("csvwrite: dropped {dropped} non-table block(s); CSV carries tables only");
    }
    let mut buf = Vec::new();
    for (i, table) in tables.into_iter().enumerate() {
        if i > 0 {
            buf.push(b'\n');
        }
        let grid = build_occupancy_grid(table);
        let texts: Vec<String> = grid.cells.iter().map(|c| cell_plain_text(c.cell)).collect();
        // Go writes no row for a table with no column.
        for row in grid.slots.iter().filter(|_| grid.cols > 0) {
            for (c, slot) in row.iter().enumerate() {
                if c > 0 {
                    buf.push(comma);
                }
                write_field(&mut buf, slot.map_or("", |i| &texts[i]), comma);
            }
            buf.push(b'\n');
        }
        out.write_all(&buf)?;
        buf.clear();
    }
    Ok(())
}

/// Go `csv.Writer`: a field in quotes when it has the separator, a quote,
/// a line end, or a white space first, or is `\.`.
fn write_field(buf: &mut Vec<u8>, field: &str, comma: u8) {
    let quote = field == r"\."
        || field
            .bytes()
            .any(|c| matches!(c, b'\n' | b'\r' | b'"') || c == comma)
        || field.chars().next().is_some_and(char::is_whitespace);
    if !quote {
        buf.extend_from_slice(field.as_bytes());
        return;
    }
    buf.push(b'"');
    for c in field.bytes() {
        if c == b'"' {
            buf.push(b'"');
        }
        buf.push(c);
    }
    buf.push(b'"');
}
