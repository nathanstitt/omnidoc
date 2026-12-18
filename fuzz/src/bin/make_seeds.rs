//! Writes seed files for the formats that `testdata/` holds no file of
//! (rtf, pptx, epub, csv, tsv), and for more WebP seeds than `testdata/`
//! holds (one file), by converting fixed `testdata/` files with the writers
//! of omnidoc. It also writes a reduced copy (fewer rows) of each XLSX file
//! of `testdata/` that is over the seed cap. The file lists are sorted, so
//! the output is the same on each run.
//!
//! Usage: `make_seeds <repo root> <corpus dir>`

use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use omnidoc::{convert, ConvertOptions, Format};

/// Sources for each pair; a few files give a corpus that mutation can use.
const MAX_SOURCES: usize = 8;

/// The largest seed, the same as `max_bytes` in seed.sh. See the seed size
/// cap in fuzz/README.md.
const MAX_SEED_BYTES: usize = 64 * 1024;

/// The rows that a reduced XLSX seed keeps of each sheet.
const REDUCED_ROWS: u64 = 20;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    let [_, root, corpus] = args.as_slice() else {
        eprintln!("usage: make_seeds <repo root> <corpus dir>");
        return ExitCode::FAILURE;
    };
    let root = Path::new(root);
    let corpus = Path::new(corpus);
    let docx = sources(&root.join("testdata"), "docx");
    let xlsx = sources(&root.join("testdata"), "xlsx");
    let png = sources(&root.join("testdata"), "png");
    let jpeg = sources(&root.join("testdata"), "jpg");
    let svg = sources(&root.join("testdata"), "svg");
    // The tag keeps the file names of the jobs for one target apart.
    let jobs = [
        (&docx, Format::Docx, Format::Rtf, "open_rtf", "rtf", "docx"),
        (
            &docx,
            Format::Docx,
            Format::Pptx,
            "open_pptx",
            "pptx",
            "docx",
        ),
        (
            &docx,
            Format::Docx,
            Format::Epub,
            "open_epub",
            "epub",
            "docx",
        ),
        (&xlsx, Format::Xlsx, Format::Csv, "open_csv", "csv", "xlsx"),
        (&xlsx, Format::Xlsx, Format::Tsv, "open_tsv", "tsv", "xlsx"),
        (&png, Format::Png, Format::WebP, "open_webp", "webp", "png"),
        (
            &jpeg,
            Format::Jpeg,
            Format::WebP,
            "open_webp",
            "webp",
            "jpg",
        ),
        (&svg, Format::Svg, Format::WebP, "open_webp", "webp", "svg"),
        (
            &docx,
            Format::Docx,
            Format::WebP,
            "open_webp",
            "webp",
            "docx",
        ),
    ];
    for (files, from, to, target, ext, tag) in jobs {
        let dir = corpus.join(target);
        if let Err(err) = fs::create_dir_all(&dir) {
            eprintln!("{}: {err}", dir.display());
            return ExitCode::FAILURE;
        }
        let mut written = 0;
        for (i, file) in files.iter().enumerate() {
            match seed(file, from, to) {
                Ok(bytes) if bytes.len() > MAX_SEED_BYTES => eprintln!(
                    "skip {} -> {ext}: {} bytes, over the seed cap",
                    file.display(),
                    bytes.len()
                ),
                Ok(bytes) => {
                    let out = dir.join(format!("seed-{tag}-{i:03}.{ext}"));
                    if let Err(err) = fs::write(&out, bytes) {
                        eprintln!("{}: {err}", out.display());
                        return ExitCode::FAILURE;
                    }
                    written += 1;
                }
                Err(message) => eprintln!("skip {} -> {ext}: {message}", file.display()),
            }
        }
        if written == 0 {
            eprintln!("no seed for {target}");
            return ExitCode::FAILURE;
        }
    }
    if let Err(message) = reduced_xlsx_seeds(root, corpus) {
        eprintln!("{message}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

/// Writes a reduced copy of each XLSX file of `testdata/` that is over the
/// seed cap into the XLSX targets (seed.sh skips the full file).
fn reduced_xlsx_seeds(root: &Path, corpus: &Path) -> Result<(), String> {
    let mut files = Vec::new();
    walk(&root.join("testdata"), "xlsx", &mut files);
    files.sort();
    for file in files {
        let data = fs::read(&file).map_err(|e| format!("{}: {e}", file.display()))?;
        if data.len() <= MAX_SEED_BYTES {
            continue;
        }
        let reduced = reduce_xlsx(&data, REDUCED_ROWS)
            .map_err(|e| format!("reduce {}: {e}", file.display()))?;
        if reduced.len() > MAX_SEED_BYTES {
            eprintln!(
                "skip {}: {} bytes after the reduction to {REDUCED_ROWS} rows, over the seed cap",
                file.display(),
                reduced.len()
            );
            continue;
        }
        let Some(name) = file.file_name() else {
            continue;
        };
        for target in ["open_xlsx", "xlsx_reader", "xlsx_edit_save"] {
            let out = corpus
                .join(target)
                .join(format!("reduced-{}", name.to_string_lossy()));
            fs::write(&out, &reduced).map_err(|e| format!("{}: {e}", out.display()))?;
        }
    }
    Ok(())
}

fn seed(file: &Path, from: Format, to: Format) -> Result<Vec<u8>, String> {
    let data = fs::read(file).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    let opts = ConvertOptions {
        from,
        to,
        ..ConvertOptions::default()
    };
    convert(data.as_slice(), &mut out, &opts).map_err(|e| e.to_string())?;
    Ok(out)
}

/// The first files with extension `ext` under `dir`, in sorted path order,
/// without the snapshot copies.
fn sources(dir: &Path, ext: &str) -> Vec<PathBuf> {
    let mut found = Vec::new();
    walk(dir, ext, &mut found);
    found.sort();
    found.truncate(MAX_SOURCES);
    found
}

fn walk(dir: &Path, ext: &str, found: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if path.file_name().is_some_and(|n| n == "snapshots") {
                continue;
            }
            walk(&path, ext, found);
        } else if path.extension().is_some_and(|e| e == ext) {
            found.push(path);
        }
    }
}

/// An XLSX file with the rows past `keep` (one-based) taken out of each
/// worksheet, with the merges that reach past them. The styles, shared
/// strings, number formats and other parts stay as they are.
fn reduce_xlsx(data: &[u8], keep: u64) -> Result<Vec<u8>, String> {
    let archive = omnidoc_zip::Archive::new(data).map_err(|e| e.to_string())?;
    let mut out = omnidoc_zip::Writer::new();
    for f in &archive.files {
        let sheet = f.name.starts_with(b"xl/worksheets/") && f.name.ends_with(b".xml");
        let done = if sheet {
            let xml = archive.read(f, u64::MAX).map_err(|e| e.to_string())?;
            let xml = String::from_utf8(xml).map_err(|e| e.to_string())?;
            let reduced = clamp_dimension(&drop_merges(&cut_rows(&xml, keep), keep), keep);
            out.add_deflated(
                &f.name,
                reduced.as_bytes(),
                f.modified_time,
                f.modified_date,
            )
        } else {
            let raw = archive.raw(f).map_err(|e| e.to_string())?;
            out.copy(f, raw)
        };
        done.map_err(|e| e.to_string())?;
    }
    out.finish().map_err(|e| e.to_string())
}

/// The value of the attribute `name` in the start tag `tag`.
fn attr<'t>(tag: &'t str, name: &str) -> Option<&'t str> {
    let key = format!(" {name}=\"");
    let start = tag.find(&key)? + key.len();
    let len = tag[start..].find('"')?;
    Some(&tag[start..start + len])
}

/// The last row (one-based) of a cell reference or a range (`B7`,
/// `$A$1:$C$9`).
fn last_row(reference: &str) -> Option<u64> {
    let end = reference.rsplit(':').next()?;
    end.trim_start_matches(|c: char| c.is_ascii_alphabetic() || c == '$')
        .parse()
        .ok()
}

/// The sheet XML without the `row` elements past row `keep`.
fn cut_rows(xml: &str, keep: u64) -> String {
    let (Some(start), Some(end)) = (xml.find("<sheetData"), xml.find("</sheetData>")) else {
        return xml.to_string();
    };
    let mut pos = start;
    let mut row = 0;
    while pos < end {
        let Some(at) = xml[pos..end].find("<row").map(|i| pos + i) else {
            break;
        };
        let tag_end = xml[at..].find('>').map_or(end, |i| at + i);
        let tag = &xml[at..tag_end];
        pos = tag_end.max(at + 4);
        // `<row` and not the start of a longer name.
        if !matches!(
            tag.as_bytes().get(4),
            None | Some(b' ' | b'/' | b'\t' | b'\r' | b'\n')
        ) {
            continue;
        }
        row = attr(tag, "r")
            .and_then(|r| r.parse().ok())
            .unwrap_or(row + 1);
        if row > keep {
            return format!("{}{}", &xml[..at], &xml[end..]);
        }
    }
    xml.to_string()
}

/// The sheet XML without the `mergeCell` elements that reach past row
/// `keep`.
fn drop_merges(xml: &str, keep: u64) -> String {
    let mut out = String::with_capacity(xml.len());
    let mut kept = 0;
    let mut rest = xml;
    while let Some(at) = rest.find("<mergeCell ") {
        let len = rest[at..].find("/>").map_or(rest.len() - at, |i| i + 2);
        let element = &rest[at..at + len];
        out.push_str(&rest[..at]);
        if attr(element, "ref")
            .and_then(last_row)
            .is_some_and(|r| r <= keep)
        {
            out.push_str(element);
            kept += 1;
        }
        rest = &rest[at + len..];
    }
    out.push_str(rest);
    let key = " count=\"";
    let count = out.find("<mergeCells").and_then(|at| {
        let start = at + out[at..].find(key)? + key.len();
        let len = out[start..].find('"')?;
        Some(start..start + len)
    });
    if let Some(count) = count {
        out.replace_range(count, &kept.to_string());
    }
    out
}

/// The sheet XML with the declared used range ending at row `keep` or
/// before.
fn clamp_dimension(xml: &str, keep: u64) -> String {
    let Some(at) = xml.find("<dimension ") else {
        return xml.to_string();
    };
    let Some(range) = attr(&xml[at..], "ref") else {
        return xml.to_string();
    };
    if last_row(range).is_none_or(|r| r <= keep) {
        return xml.to_string();
    }
    let (first, last) = range.split_once(':').unwrap_or((range, range));
    let column = last.trim_end_matches(|c: char| c.is_ascii_digit());
    let old = format!("ref=\"{range}\"");
    let new = format!("ref=\"{first}:{column}{keep}\"");
    xml.replacen(&old, &new, 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use omnidoc_xlsx::{parse_range, File, Workbook};

    /// A sheet of `rows` rows of two cells, a merge in row 2 and one in
    /// the last row, and a dimension over all rows.
    fn workbook(rows: i64) -> Vec<u8> {
        let mut file = File::new();
        let Ok(mut sheet) = file.sheet("Sheet1") else {
            panic!("the new workbook has Sheet1");
        };
        for row in 1..=rows {
            sheet.set_string(row, 1, &format!("r{row}")).unwrap();
            sheet.set_number(row, 2, row as f64).unwrap();
        }
        let merges = [
            parse_range("A2:B2").unwrap(),
            parse_range(&format!("A{rows}:B{rows}")).unwrap(),
        ];
        sheet.set_merges(&merges);
        sheet.set_dimension(parse_range(&format!("A1:B{rows}")).unwrap());
        file.save().unwrap()
    }

    #[test]
    fn a_reduced_sheet_keeps_its_first_rows_and_their_merges() {
        let full = workbook(500);
        let reduced = reduce_xlsx(&full, 10).unwrap();
        let book = Workbook::open_bytes(&reduced).unwrap();
        let sheet = &book.sheets[0];
        assert_eq!(sheet.cells.len(), 10);
        assert_eq!(sheet.merges.len(), 1);
        assert_eq!((sheet.merges[0].row, sheet.merges[0].col_span), (1, 2));
        assert!(reduced.len() < full.len() / 2, "{} bytes", reduced.len());
    }

    #[test]
    fn a_sheet_with_few_rows_does_not_change() {
        let full = workbook(5);
        let reduced = reduce_xlsx(&full, 10).unwrap();
        let book = Workbook::open_bytes(&reduced).unwrap();
        assert_eq!(book.sheets[0].cells.len(), 5);
        assert_eq!(book.sheets[0].merges.len(), 2);
    }
}
