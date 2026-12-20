//! `File::apply_workbook`: the file holds a whole model, and a part that the
//! model does not change keeps its stored bytes.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use omnidoc_xlsx::{
    Cell, Cells, DateTime, File, Fill, Font, Merge, Sheet, Style, Value, Visibility, Workbook,
};

/// The cell at a place of the range, by 0-based row and column.
trait At {
    fn at(&self, row: usize, col: usize) -> &Cell;
    fn at_mut(&mut self, row: usize, col: usize) -> &mut Cell;
}

impl At for Cells {
    fn at(&self, row: usize, col: usize) -> &Cell {
        self.get(row, col).unwrap()
    }

    fn at_mut(&mut self, row: usize, col: usize) -> &mut Cell {
        self.get_mut(row, col).unwrap()
    }
}

fn testdata() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata")
}

/// The real workbooks of the repository, by name.
fn fixtures() -> Vec<(String, Vec<u8>)> {
    let root = testdata();
    let mut paths: Vec<PathBuf> = std::fs::read_dir(root.join("external/xlsx"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "xlsx"))
        .collect();
    paths.push(root.join("xlsx/google-export.xlsx"));
    paths.sort();
    paths
        .into_iter()
        .map(|path| {
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            (name, std::fs::read(path).unwrap())
        })
        .collect()
}

/// An entry of a package: its stored bytes and its content.
struct Entry {
    raw: Vec<u8>,
    content: Vec<u8>,
}

/// The entries of a package, in order.
fn entries(bytes: &[u8]) -> Vec<(String, Entry)> {
    let archive = omnidoc_zip::Archive::new(bytes).unwrap();
    archive
        .files
        .iter()
        .map(|f| {
            let entry = Entry {
                raw: archive.raw(f).unwrap().to_vec(),
                content: archive.read(f, u64::MAX).unwrap(),
            };
            (String::from_utf8_lossy(&f.name).into_owned(), entry)
        })
        .collect()
}

fn contents(bytes: &[u8]) -> BTreeMap<String, Vec<u8>> {
    entries(bytes)
        .into_iter()
        .map(|(name, e)| (name, e.content))
        .collect()
}

/// The text of a part.
fn part_text(bytes: &[u8], name: &str) -> String {
    String::from_utf8(contents(bytes)[name].clone()).unwrap()
}

/// The names of the parts whose content differs, or that one package lacks.
fn differing(before: &[u8], after: &[u8]) -> Vec<String> {
    let (a, b) = (contents(before), contents(after));
    let mut names: Vec<String> = a
        .keys()
        .chain(b.keys())
        .filter(|name| a.get(*name) != b.get(*name))
        .cloned()
        .collect();
    names.sort();
    names.dedup();
    names
}

/// The text after `key="` up to the next quote, from `from`.
fn attr_after(text: &str, from: usize, key: &str) -> (String, usize) {
    let pat = format!("{key}=\"");
    let at = from + text[from..].find(&pat).unwrap() + pat.len();
    let end = at + text[at..].find('"').unwrap();
    (text[at..end].to_string(), end)
}

/// The part of the first sheet of a package.
fn first_sheet_part(bytes: &[u8]) -> String {
    let book = part_text(bytes, "xl/workbook.xml");
    let at = book.find("<sheet ").unwrap();
    let (name, _) = attr_after(&book, at, "name");
    sheet_part(bytes, &name)
}

/// The part of the sheet with the name.
fn sheet_part(bytes: &[u8], name: &str) -> String {
    let book = part_text(bytes, "xl/workbook.xml");
    let tag = book
        .match_indices("<sheet ")
        .map(|(at, _)| &book[at..at + book[at..].find('>').unwrap()])
        .find(|tag| attr_after(tag, 0, "name").0 == name)
        .unwrap();
    let (rid, _) = attr_after(tag, 0, ":id");
    let rels = part_text(bytes, "xl/_rels/workbook.xml.rels");
    let mut from = 0;
    while let Some(i) = rels[from..].find("<Relationship ") {
        let start = from + i;
        let stop = start + rels[start..].find('>').unwrap();
        let rel = &rels[start..stop];
        if attr_after(rel, 0, "Id").0 == rid {
            let (target, _) = attr_after(rel, 0, "Target");
            return match target.strip_prefix('/') {
                Some(t) => t.to_string(),
                None => format!("xl/{target}"),
            };
        }
        from = stop;
    }
    panic!("no relationship {rid}");
}

/// The default font of a blank file.
fn calibri() -> Font {
    Font {
        size: 11.0,
        name: "Calibri".into(),
        ..Font::default()
    }
}

fn book_base() -> Workbook {
    Workbook {
        default_font: calibri(),
        ..Workbook::default()
    }
}

/// The style that a file gives a cell with no format.
fn plain_style() -> Arc<Style> {
    Arc::new(Style {
        font: calibri(),
        fill: Fill {
            pattern: "none".into(),
            ..Fill::default()
        },
        ..Style::default()
    })
}

fn plain_cell() -> Cell {
    Cell {
        style: plain_style(),
        ..Cell::default()
    }
}

/// Where two parts first differ, with some text around it.
fn first_difference(a: &[u8], b: &[u8]) -> String {
    let at = a
        .iter()
        .zip(b)
        .position(|(x, y)| x != y)
        .unwrap_or(a.len().min(b.len()));
    let around = |v: &[u8]| {
        String::from_utf8_lossy(&v[at.saturating_sub(120)..(at + 120).min(v.len())]).into_owned()
    };
    format!("at {at}\n was: {}\n now: {}", around(a), around(b))
}

fn string_cell(text: &str) -> Cell {
    Cell {
        text: text.into(),
        value: Value::String(text.into()),
        ..plain_cell()
    }
}

fn sheet_of(name: &str, texts: &[&str]) -> Sheet {
    Sheet {
        name: name.into(),
        cells: Cells::from_rows(vec![texts.iter().map(|t| string_cell(t)).collect()]),
        default_row_height: 15.0,
        default_col_width: 8.43,
        ..Sheet::default()
    }
}

/// A blank file that holds `book`, saved.
fn saved_from(book: &Workbook) -> Vec<u8> {
    let mut file = File::new();
    file.apply_workbook(book).unwrap();
    file.save().unwrap()
}

fn values(sheet: &Sheet) -> Vec<Vec<Value>> {
    sheet
        .cells
        .iter_rows()
        .map(|row| row.map(|c| c.value.clone()).collect())
        .collect()
}

/// The package with the text of `xl/worksheets/sheet1.xml` changed by `f`.
fn with_sheet1(bytes: &[u8], f: impl Fn(&str) -> String) -> Vec<u8> {
    let mut w = omnidoc_zip::Writer::new();
    let (time, date) = omnidoc_zip::dos_time(2000, 1, 1, 0, 0, 0);
    for (name, e) in entries(bytes) {
        let content = if name == "xl/worksheets/sheet1.xml" {
            let text = String::from_utf8(e.content).unwrap();
            let changed = f(&text);
            assert_ne!(changed, text, "the change must apply");
            changed.into_bytes()
        } else {
            e.content
        };
        w.add_deflated(name.as_bytes(), &content, time, date)
            .unwrap();
    }
    w.finish().unwrap()
}

/// B2, test W0: a setter that writes the value that the part already holds
/// still makes the part dirty, so `apply_workbook` has to compare first.
#[test]
fn an_equal_set_still_dirties() {
    // The source writes the number as `1.50`; the editor writes `1.5`, so a
    // part that the editor writes differs from the source in its content.
    let mut file = File::new();
    file.sheet("Sheet1").unwrap().set_number(1, 1, 1.5).unwrap();
    let plain = file.save().unwrap();
    let source = with_sheet1(&plain, |t| t.replace("<v>1.5</v>", "<v>1.50</v>"));
    assert!(part_text(&source, "xl/worksheets/sheet1.xml").contains("<v>1.50</v>"));

    let mut file = File::edit(source.clone()).unwrap();
    assert_eq!(
        file.sheet("Sheet1").unwrap().cell(1, 1).value,
        Value::Number(1.5)
    );
    file.sheet("Sheet1").unwrap().set_number(1, 1, 1.5).unwrap();
    let after = file.save().unwrap();
    assert_eq!(differing(&source, &after), ["xl/worksheets/sheet1.xml"]);
}

/// W1: the model that the reader gave, applied to the file it came from,
/// changes no part.
#[test]
fn apply_of_the_read_model_changes_nothing() {
    for (name, bytes) in fixtures() {
        let book = Workbook::open_bytes(&bytes).unwrap();
        let mut file = File::edit(bytes.clone()).unwrap();
        file.apply_workbook(&book).unwrap();
        let saved = file.save().unwrap();
        let (before, after) = (entries(&bytes), entries(&saved));
        let names =
            |list: &[(String, Entry)]| list.iter().map(|(n, _)| n.clone()).collect::<Vec<_>>();
        assert_eq!(names(&before), names(&after), "{name}: the parts");
        for ((part, was), (_, now)) in before.iter().zip(&after) {
            assert!(
                was.content == now.content,
                "{name}: the content of {part}: {}",
                first_difference(&was.content, &now.content)
            );
            assert_eq!(was.raw, now.raw, "{name}: the stored bytes of {part}");
        }
    }
}

/// W2: the twin of W1. One changed cell dirties its sheet and the parts that
/// a change of a value touches, and no other part.
#[test]
fn one_changed_cell_dirties_one_sheet() {
    let mut checked = 0;
    for (name, bytes) in fixtures() {
        let mut book = Workbook::open_bytes(&bytes).unwrap();
        let Some(cell) = book.sheets.first_mut().and_then(|s| s.cells.get_mut(0, 0)) else {
            continue;
        };
        cell.value = Value::String("changed by the test".into());
        cell.formula = String::new();
        let mut file = File::edit(bytes.clone()).unwrap();
        file.apply_workbook(&book).unwrap();
        let saved = file.save().unwrap();

        let sheet = first_sheet_part(&bytes);
        let allowed = [
            sheet.as_str(),
            "xl/calcChain.xml",
            "[Content_Types].xml",
            "xl/_rels/workbook.xml.rels",
        ];
        let changed = differing(&bytes, &saved);
        assert!(changed.contains(&sheet), "{name}: {sheet} must change");
        for part in &changed {
            assert!(allowed.contains(&part.as_str()), "{name}: {part} changed");
        }
        let reread = Workbook::open_bytes(&saved).unwrap();
        assert_eq!(
            reread.sheets[0].cells.at(0, 0).value,
            Value::String("changed by the test".into()),
            "{name}"
        );
        checked += 1;
    }
    assert!(checked >= 5, "{checked} files checked");
}

/// A change of a shared formula master must not leave its members with no
/// formula.
#[test]
fn a_changed_shared_formula_master_keeps_its_members() {
    let bytes = std::fs::read(testdata().join("xlsx/google-export.xlsx")).unwrap();
    let mut book = Workbook::open_bytes(&bytes).unwrap();
    // BC2 is the master of `BC2:BC33`; BC3 and BC33 are members.
    let (master, member, last) = ((1, 54), (2, 54), (32, 54));
    let cells = &mut book.sheets[0].cells;
    assert_eq!(cells.at(master.0, master.1).formula, "SUM(C2:BB2)");
    assert_eq!(cells.at(member.0, member.1).formula, "SUM(C3:BB3)");
    let member_value = cells.at(member.0, member.1).value.clone();
    cells.at_mut(master.0, master.1).formula = "SUM(C2:BA2)".into();

    let mut file = File::edit(bytes).unwrap();
    file.apply_workbook(&book).unwrap();
    let reread = Workbook::open_bytes(&file.save().unwrap()).unwrap();
    let cells = &reread.sheets[0].cells;
    assert_eq!(cells.at(master.0, master.1).formula, "SUM(C2:BA2)");
    assert_eq!(cells.at(member.0, member.1).formula, "SUM(C3:BB3)");
    assert_eq!(cells.at(member.0, member.1).value, member_value);
    assert_eq!(cells.at(last.0, last.1).formula, "SUM(C33:BB33)");
}

/// The golden workbook is a fixture of the JSON form, not a consistent file.
/// The changes keep every field that the editor writes, and drop what no
/// file can hold: the bytes of a rule are not XML, a number with a date
/// format reads back as a date, the serial of a date follows the date
/// system, and an empty padding cell has no element.
#[cfg(feature = "serde")]
fn golden_workbook() -> Workbook {
    let text = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/serde_golden.json"),
    )
    .unwrap();
    let mut book: Workbook = serde_json::from_str(&text).unwrap();
    let plain = Arc::new(Style {
        num_fmt_id: 0,
        num_fmt: String::new(),
        ..(*book.sheets[0].cells.at(0, 0).style).clone()
    });
    let sheet = &mut book.sheets[0];
    // The golden sheet has one row; its last cell is the empty padding cell.
    let cols = sheet.cells.cols() - 1;
    sheet.cells.truncate(1, cols);
    for col in 0..cols {
        let cell = sheet.cells.at_mut(0, col);
        if !matches!(cell.value, Value::Date { .. }) {
            cell.style = Arc::clone(&plain);
        }
    }
    // The code `m/d/yy` is not a builtin code of the editor: it is a custom format.
    let date_style = Arc::new(Style {
        num_fmt_id: 164,
        ..(*sheet.cells.at(0, 3).style).clone()
    });
    sheet.cells.at_mut(0, 3).style = Arc::clone(&date_style);
    sheet
        .row_styles
        .values_mut()
        .for_each(|s| *s = Arc::clone(&date_style));
    for rule in sheet.cond_fmts.iter_mut().flat_map(|c| c.rules.iter_mut()) {
        // A differential format holds no number format, and the reader fills `raw`.
        rule.style = rule.style.as_ref().map(|s| {
            Arc::new(Style {
                num_fmt_id: 0,
                num_fmt: String::new(),
                ..(**s).clone()
            })
        });
    }
    sheet.cells.at_mut(0, 3).value = Value::Date {
        serial: 43831.0,
        time: DateTime::new(2024, 1, 2, 0, 0, 0, 0).unwrap(),
    };
    // A blank file declares a default row height of 15, and no editor call removes it.
    sheet.default_row_height = 15.0;
    sheet.cond_fmts[0].rules[0].raw.clear();
    sheet.cond_fmts[0].rules[0].operator = "greaterThan".into();
    sheet.cond_fmts[0].rules[0].formulas = vec!["1".into()];
    if let Some(af) = sheet.auto_filter.as_mut() {
        af.extra.clear();
    }
    // The golden sheet keeps the default of these fields; this sheet does not.
    let mut other = sheet_of("Other", &["x", "y"]);
    other.hide_grid_lines = true;
    other.frozen_cols = 2;
    other.default_col_width = 10.0;
    let col = other.cells.cols();
    other.cells.insert(
        0,
        col,
        Cell {
            value: Value::Number(2.0),
            formula: "1+1".into(),
            ..plain_cell()
        },
    );
    book.sheets.push(other);
    book
}

/// Cells hold a display text and an xf index that the file derives.
#[cfg(feature = "serde")]
fn without_derived(mut book: Workbook) -> Workbook {
    for sheet in &mut book.sheets {
        sheet
            .cond_fmts
            .iter_mut()
            .flat_map(|c| c.rules.iter_mut())
            .for_each(|r| r.raw.clear());
        for cell in sheet.cells.cells_mut() {
            cell.text.clear();
            cell.style_id = 0;
        }
    }
    book
}

/// W3: a blank file that holds the golden workbook reads back as that
/// workbook, for each field of the model.
#[cfg(feature = "serde")]
#[test]
fn a_new_file_holds_the_model() {
    let book = golden_workbook();
    let saved = saved_from(&book);
    let back = Workbook::open_bytes(&saved).unwrap();
    assert_eq!(back.date1904, book.date1904);
    assert_eq!(back.defined_names, book.defined_names);
    assert_eq!(back.default_font, book.default_font);
    assert_eq!(back.sheets.len(), book.sheets.len());
    for (got, want) in back.sheets.iter().zip(&book.sheets) {
        let name = &want.name;
        assert_eq!(got.name, want.name);
        assert_eq!(got.visibility, want.visibility, "{name}");
        assert_eq!(values(got), values(want), "{name}: the values");
        let formulas = |s: &Sheet| -> Vec<Vec<String>> {
            s.cells
                .iter_rows()
                .map(|r| r.map(|c| c.formula.clone()).collect())
                .collect()
        };
        assert_eq!(formulas(got), formulas(want), "{name}: the formulas");
        let styles = |s: &Sheet| -> Vec<Vec<Arc<Style>>> {
            s.cells
                .iter_rows()
                .map(|r| r.map(|c| Arc::clone(&c.style)).collect())
                .collect()
        };
        for (g, w) in styles(got)
            .iter()
            .flatten()
            .zip(styles(want).iter().flatten())
        {
            if g != w {
                let (g, w) = (format!("{g:#?}"), format!("{w:#?}"));
                let line = g.lines().zip(w.lines()).find(|(a, b)| a != b);
                panic!("{name}: a style differs at {line:?}");
            }
        }
        assert_eq!(got.merges, want.merges, "{name}");
        assert_eq!(got.tab_color_rgb, want.tab_color_rgb, "{name}");
        assert_eq!(got.frozen_rows, want.frozen_rows, "{name}");
        assert_eq!(got.frozen_cols, want.frozen_cols, "{name}");
        assert_eq!(got.hide_grid_lines, want.hide_grid_lines, "{name}");
        assert_eq!(got.row_heights, want.row_heights, "{name}");
        assert_eq!(got.row_styles, want.row_styles, "{name}");
        assert_eq!(got.col_widths, want.col_widths, "{name}");
        assert_eq!(got.hidden_rows, want.hidden_rows, "{name}");
        assert_eq!(got.hidden_cols, want.hidden_cols, "{name}");
        assert_eq!(got.default_row_height, want.default_row_height, "{name}");
        assert_eq!(got.default_col_width, want.default_col_width, "{name}");
        let unraw = |s: &Sheet| {
            let mut cfs = s.cond_fmts.clone();
            cfs.iter_mut()
                .flat_map(|c| c.rules.iter_mut())
                .for_each(|r| r.raw.clear());
            cfs
        };
        assert_eq!(unraw(got), unraw(want), "{name}");
        assert_eq!(got.comments, want.comments, "{name}");
        assert_eq!(got.auto_filter, want.auto_filter, "{name}");
        assert_eq!(got.hyperlinks, want.hyperlinks, "{name}");
    }
    assert_eq!(without_derived(back), without_derived(book));
}

/// W3, twin: the file that holds the model takes the model again with no
/// change in any part.
#[cfg(feature = "serde")]
#[test]
fn a_file_that_holds_the_model_does_not_change() {
    let book = golden_workbook();
    let saved = saved_from(&book);
    // The model that the reader gives holds the `raw` of each rule.
    let read = Workbook::open_bytes(&saved).unwrap();
    let mut file = File::edit(saved.clone()).unwrap();
    file.apply_workbook(&read).unwrap();
    assert!(differing(&saved, &file.save().unwrap()).is_empty());
}

/// W4: sheets are added, removed, renamed and moved. A sheet is matched by
/// its name, else by its position among the sheets with no name match, and
/// the order of the file follows the model.
#[test]
fn sheets_are_added_removed_renamed_and_moved() {
    let mut file = File::new();
    let three = Workbook {
        sheets: vec![
            sheet_of("A", &["a"]),
            sheet_of("B", &["b"]),
            sheet_of("C", &["c"]),
        ],
        ..book_base()
    };
    file.apply_workbook(&three).unwrap();
    assert_eq!(file.sheet_names(), ["A", "B", "C"]);

    // A name that moves to a position that another sheet holds.
    let swapped = Workbook {
        sheets: vec![
            sheet_of("C", &["c"]),
            sheet_of("B", &["b"]),
            sheet_of("A", &["a"]),
        ],
        ..book_base()
    };
    file.apply_workbook(&swapped).unwrap();
    assert_eq!(file.sheet_names(), ["C", "B", "A"]);

    // One sheet goes, one is renamed, one is hidden.
    let mut smaller = Workbook {
        sheets: vec![sheet_of("Z", &["z"]), sheet_of("B", &["b"])],
        ..book_base()
    };
    smaller.sheets[1].visibility = Visibility::Hidden;
    file.apply_workbook(&smaller).unwrap();
    let back = Workbook::open_bytes(&file.save().unwrap()).unwrap();
    let names: Vec<&str> = back.sheets.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["Z", "B"]);
    assert_eq!(back.sheets[1].visibility, Visibility::Hidden);
    assert_eq!(values(&back.sheets[0]), values(&smaller.sheets[0]));
    assert_eq!(values(&back.sheets[1]), values(&smaller.sheets[1]));

    // A sheet moves to the front with its content, and one is added.
    let moved = Workbook {
        sheets: vec![
            sheet_of("B", &["b"]),
            sheet_of("Z", &["z"]),
            sheet_of("N", &["n", "m"]),
        ],
        ..book_base()
    };
    file.apply_workbook(&moved).unwrap();
    let back = Workbook::open_bytes(&file.save().unwrap()).unwrap();
    for (got, want) in back.sheets.iter().zip(&moved.sheets) {
        assert_eq!(got.name, want.name);
        assert_eq!(values(got), values(want), "{}", want.name);
        assert_eq!(got.visibility, Visibility::Visible, "{}", want.name);
    }
    assert_eq!(back.sheets.len(), 3);
}

fn bold_style() -> Arc<Style> {
    Arc::new(Style {
        font: Font {
            bold: true,
            ..calibri()
        },
        ..(*plain_style()).clone()
    })
}

fn book_with_style(style: &Arc<Style>, style_id: i64) -> Workbook {
    let mut sheet = sheet_of("Sheet1", &["a"]);
    sheet.cells.at_mut(0, 0).style = Arc::clone(style);
    sheet.cells.at_mut(0, 0).style_id = style_id;
    Workbook {
        sheets: vec![sheet],
        ..book_base()
    }
}

/// W5: a style that the file does not hold is written as a new xf.
#[test]
fn a_changed_style_writes_an_xf() {
    let blank = File::new().save().unwrap();
    let saved = saved_from(&book_with_style(&bold_style(), 7));
    assert!(differing(&blank, &saved).contains(&"xl/styles.xml".to_string()));
    let back = Workbook::open_bytes(&saved).unwrap();
    assert_eq!(*back.sheets[0].cells.at(0, 0).style, *bold_style());
    assert_ne!(back.sheets[0].cells.at(0, 0).style_id, 0);
}

/// W5, twin: a style that the cell already has keeps its xf, whatever
/// `style_id` the model names; a model with a style id that the file holds
/// and a style that equals it also keeps it.
#[test]
fn an_equal_style_keeps_the_style_id() {
    let saved = saved_from(&book_with_style(&bold_style(), 7));
    let id = Workbook::open_bytes(&saved).unwrap().sheets[0]
        .cells
        .at(0, 0)
        .style_id;

    let mut file = File::edit(saved.clone()).unwrap();
    file.apply_workbook(&book_with_style(&bold_style(), 99))
        .unwrap();
    let again = file.save().unwrap();
    assert!(differing(&saved, &again).is_empty());
    assert_eq!(
        Workbook::open_bytes(&again).unwrap().sheets[0]
            .cells
            .at(0, 0)
            .style_id,
        id
    );

    // The model names an xf of the file that has the style.
    let mut file = File::edit(saved.clone()).unwrap();
    let book = book_with_style(&plain_style(), 0);
    file.apply_workbook(&book).unwrap();
    let plain = file.save().unwrap();
    assert_eq!(
        *Workbook::open_bytes(&plain).unwrap().sheets[0]
            .cells
            .at(0, 0)
            .style,
        *plain_style()
    );
    let mut file = File::edit(plain.clone()).unwrap();
    file.apply_workbook(&book_with_style(&bold_style(), id))
        .unwrap();
    let styles_before = part_text(&plain, "xl/styles.xml");
    let styles_after = part_text(&file.save().unwrap(), "xl/styles.xml");
    assert_eq!(styles_before, styles_after, "the xf of the file is used");
}

/// A cell that the model changes to another kind of value.
#[test]
fn each_kind_of_value_is_written() {
    let when = DateTime::new(2024, 3, 4, 5, 6, 7, 0).unwrap();
    let mut sheet = sheet_of("Sheet1", &[]);
    let mut cells = vec![
        string_cell("text"),
        Cell {
            value: Value::Number(-12.25),
            ..plain_cell()
        },
        Cell {
            value: Value::Bool(true),
            ..plain_cell()
        },
        Cell {
            value: Value::Date {
                serial: 0.0,
                time: when,
            },
            ..plain_cell()
        },
        Cell {
            value: Value::Number(3.0),
            formula: "A2*2".into(),
            ..plain_cell()
        },
        Cell {
            value: Value::Error("#DIV/0!".into()),
            formula: "1/0".into(),
            ..plain_cell()
        },
        plain_cell(),
    ];
    sheet.cells = Cells::from_rows(vec![std::mem::take(&mut cells)]);
    let book = Workbook {
        sheets: vec![sheet],
        ..book_base()
    };
    let mut file = File::new();
    file.apply_workbook(&book).unwrap();
    let back = Workbook::open_bytes(&file.save().unwrap()).unwrap();
    let got: Vec<&Cell> = back.sheets[0].cells.row(0).collect();
    assert_eq!(got[0].value, Value::String("text".into()));
    assert_eq!(got[1].value, Value::Number(-12.25));
    assert_eq!(got[2].value, Value::Bool(true));
    assert!(matches!(got[3].value, Value::Date { time, .. } if time == when));
    assert_eq!(got[4].value, Value::Number(3.0));
    assert_eq!(got[4].formula, "A2*2");
    assert_eq!(got[5].value, Value::Error("#DIV/0!".into()));
    assert_eq!(got[5].formula, "1/0");

    // A value and a formula go: the cell is empty again.
    let mut cleared = book.clone();
    for col in 0..cleared.sheets[0].cells.cols() {
        let cell = cleared.sheets[0].cells.at_mut(0, col);
        cell.value = Value::Empty;
        cell.formula.clear();
    }
    file.apply_workbook(&cleared).unwrap();
    let back = Workbook::open_bytes(&file.save().unwrap()).unwrap();
    for cell in back.sheets[0].cells.iter_rows().flatten() {
        assert_eq!(cell.value, Value::Empty);
        assert_eq!(cell.formula, "");
    }
}

fn warnings(file: &mut File, book: &Workbook) -> Vec<String> {
    let (result, lines) = omnidoc_testlog::messages(|| file.apply_workbook(book));
    result.unwrap();
    lines
}

/// An error value with no formula is written, over a value that the cell held,
/// and it needs no log line.
#[test]
fn an_error_value_with_no_formula_round_trips() {
    let mut sheet = sheet_of("Sheet1", &["old"]);
    let col = sheet.cells.cols();
    sheet.cells.insert(
        0,
        col,
        Cell {
            value: Value::Error("#N/A".into()),
            ..plain_cell()
        },
    );
    let book = Workbook {
        sheets: vec![sheet],
        ..book_base()
    };
    let mut file = File::new();
    file.sheet("Sheet1")
        .unwrap()
        .set_string(1, 2, "old")
        .unwrap();
    let lines = warnings(&mut file, &book);
    assert!(lines.is_empty(), "{lines:?}");
    let saved = file.save().unwrap();
    let back = Workbook::open_bytes(&saved).unwrap();
    assert_eq!(
        back.sheets[0].cells.at(0, 1).value,
        Value::Error("#N/A".into())
    );
    assert_eq!(back.sheets[0].cells.at(0, 1).formula, "");

    // The twin: the file that holds it does not change.
    let mut again = File::edit(saved.clone()).unwrap();
    again.apply_workbook(&back).unwrap();
    assert!(differing(&saved, &again.save().unwrap()).is_empty());
}

/// `set_error` turns a number into an error with no formula.
#[test]
fn set_error_replaces_a_number() {
    let mut file = File::new();
    {
        let mut sheet = file.sheet("Sheet1").unwrap();
        sheet.set_number(1, 1, 5.0).unwrap();
        sheet.set_error(1, 1, "#DIV/0!").unwrap();
        let cell = sheet.cell(1, 1);
        assert_eq!(cell.value, Value::Error("#DIV/0!".into()));
        assert_eq!(cell.formula, "");
    }
    let back = Workbook::open_bytes(&file.save().unwrap()).unwrap();
    assert_eq!(
        back.sheets[0].cells.at(0, 0).value,
        Value::Error("#DIV/0!".into())
    );
}

/// A workbook with no sheet cannot be held by a file, and a default font
/// has no setter: each is logged and nothing else changes.
#[test]
fn a_model_that_the_file_cannot_hold_is_logged() {
    let mut file = File::new();
    let blank = file.save().unwrap();
    let lines = warnings(&mut file, &Workbook::default());
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].contains("no sheet"), "{lines:?}");
    assert!(differing(&blank, &file.save().unwrap()).is_empty());

    let book = Workbook {
        sheets: vec![sheet_of("Sheet1", &["a"])],
        default_font: Font {
            size: 20.0,
            name: "Serif".into(),
            ..Font::default()
        },
        ..book_base()
    };
    let lines = warnings(&mut file, &book);
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].contains("default font"), "{lines:?}");
}

/// The sizes, the views and the features each change only their own sheet.
#[test]
fn a_changed_row_height_dirties_its_sheet_only() {
    let (_, bytes) = fixtures()
        .into_iter()
        .find(|(name, _)| name == "SimpleWithComments.xlsx")
        .unwrap();
    let mut book = Workbook::open_bytes(&bytes).unwrap();
    book.sheets[0].row_heights.insert(0, 31.5);
    book.sheets[0].col_widths.insert(0, 21.0);
    book.sheets[0].hidden_cols.insert(2);
    book.sheets[0].merges.push(Merge {
        row: 5,
        col: 5,
        row_span: 2,
        col_span: 2,
    });
    let mut file = File::edit(bytes.clone()).unwrap();
    file.apply_workbook(&book).unwrap();
    let saved = file.save().unwrap();
    assert_eq!(differing(&bytes, &saved), [first_sheet_part(&bytes)]);
    let back = Workbook::open_bytes(&saved).unwrap();
    assert_eq!(back.sheets[0].row_heights, book.sheets[0].row_heights);
    assert_eq!(back.sheets[0].col_widths.get(&0), Some(&21.0));
    assert_eq!(back.sheets[0].hidden_cols, book.sheets[0].hidden_cols);
    assert_eq!(back.sheets[0].merges, book.sheets[0].merges);
}

fn pivot_sample() -> Vec<u8> {
    std::fs::read(testdata().join("external/xlsx/ExcelPivotTableSample.xlsx")).unwrap()
}

/// The relationships part of a sheet part, as text.
fn sheet_rels(bytes: &[u8], part: &str) -> String {
    let (dir, file) = part.rsplit_once('/').unwrap();
    part_text(bytes, &format!("{dir}/_rels/{file}.rels"))
}

/// Each sheet of the pivot sample keeps its part, and with it the table or
/// pivot table that the model does not hold.
fn assert_parts_stay(source: &[u8], saved: &[u8], names: &[&str]) {
    let wanted = [
        ("Tabelle1", "xl/worksheets/sheet1.xml", "tables/table1.xml"),
        (
            "Tabelle2",
            "xl/worksheets/sheet2.xml",
            "pivotTables/pivotTable1.xml",
        ),
        (
            "Tabelle3",
            "xl/worksheets/sheet3.xml",
            "pivotTables/pivotTable2.xml",
        ),
    ];
    let (before, after) = (contents(source), contents(saved));
    for (name, part, target) in wanted.iter().filter(|w| names.contains(&w.0)) {
        assert_eq!(sheet_part(saved, name), *part, "the part of {name}");
        assert!(sheet_rels(saved, part).contains(target), "{name}: {target}");
        assert_eq!(before[*part], after[*part], "the content of {part}");
    }
}

/// C1: a model with no first sheet deletes it, and the other sheets keep
/// their parts.
#[test]
fn deleting_the_first_sheet_keeps_the_other_parts() {
    let bytes = pivot_sample();
    let mut book = Workbook::open_bytes(&bytes).unwrap();
    book.sheets.remove(0);
    let mut file = File::edit(bytes.clone()).unwrap();
    let result = file.apply_workbook(&book);
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(file.sheet_names(), ["Tabelle2", "Tabelle3"]);
    let saved = file.save().unwrap();
    assert_parts_stay(&bytes, &saved, &["Tabelle2", "Tabelle3"]);
    assert!(!contents(&saved).contains_key("xl/worksheets/sheet1.xml"));
}

/// C2: a model with the sheets in another order moves them, and each sheet
/// keeps its part with its bytes, its table and its pivot table.
#[test]
fn a_reorder_keeps_each_part_with_its_sheet() {
    let bytes = pivot_sample();
    let mut book = Workbook::open_bytes(&bytes).unwrap();
    book.sheets.reverse();
    let mut file = File::edit(bytes.clone()).unwrap();
    file.apply_workbook(&book).unwrap();
    assert_eq!(file.sheet_names(), ["Tabelle3", "Tabelle2", "Tabelle1"]);
    let saved = file.save().unwrap();
    assert_parts_stay(&bytes, &saved, &["Tabelle1", "Tabelle2", "Tabelle3"]);
    assert_eq!(differing(&bytes, &saved), ["xl/workbook.xml"]);
    let raw = |b: &[u8]| -> BTreeMap<String, Vec<u8>> {
        entries(b).into_iter().map(|(n, e)| (n, e.raw)).collect()
    };
    for part in ["sheet1", "sheet2", "sheet3"] {
        let part = format!("xl/worksheets/{part}.xml");
        assert_eq!(raw(&bytes)[&part], raw(&saved)[&part], "{part}");
    }

    // The twin: a changed cell of a moved sheet changes its own part.
    let mut changed = book.clone();
    changed.sheets[2].cells.at_mut(0, 0).value = Value::String("changed".into());
    let mut file = File::edit(bytes.clone()).unwrap();
    file.apply_workbook(&changed).unwrap();
    let saved = file.save().unwrap();
    let parts = differing(&bytes, &saved);
    assert!(
        parts.contains(&"xl/worksheets/sheet1.xml".to_string()),
        "{parts:?}"
    );
    assert!(
        !parts.contains(&"xl/worksheets/sheet2.xml".to_string()),
        "{parts:?}"
    );
    let back = Workbook::open_bytes(&saved).unwrap();
    assert_eq!(back.sheets[2].name, "Tabelle1");
    assert_eq!(
        back.sheets[2].cells.at(0, 0).value,
        Value::String("changed".into())
    );
}

/// The twin of C2: a sheet that the model renames is matched by its
/// position among the sheets with no name match, and keeps its part.
#[test]
fn a_renamed_sheet_keeps_its_part() {
    let bytes = pivot_sample();
    let mut book = Workbook::open_bytes(&bytes).unwrap();
    book.sheets[1].name = "Pivot".into();
    book.sheets.swap(0, 2);
    let mut file = File::edit(bytes.clone()).unwrap();
    file.apply_workbook(&book).unwrap();
    assert_eq!(file.sheet_names(), ["Tabelle3", "Pivot", "Tabelle1"]);
    let saved = file.save().unwrap();
    assert_eq!(sheet_part(&saved, "Pivot"), "xl/worksheets/sheet2.xml");
    assert!(sheet_rels(&saved, "xl/worksheets/sheet2.xml").contains("pivotTable1.xml"));
    assert_parts_stay(&bytes, &saved, &["Tabelle1", "Tabelle3"]);
}

/// M5: a model whose sheet names a file cannot hold is refused before the
/// first change.
#[test]
fn an_invalid_sheet_list_changes_nothing() {
    let bytes = pivot_sample();
    let read = Workbook::open_bytes(&bytes).unwrap();
    let long = "x".repeat(32);
    let bad: Vec<Vec<&str>> = vec![
        vec!["Tabelle1", "Tabelle1"],
        vec!["Tabelle1", "TABELLE1"],
        vec!["Neu", "a/b"],
        vec!["Neu", "a[1]"],
        vec!["Neu", ""],
        vec!["Neu", &long],
        vec!["Neu", "'quoted"],
        vec!["Neu", "History"],
    ];
    for names in bad {
        let mut book = read.clone();
        // The first sheet is renamed and so would change first.
        book.sheets.truncate(names.len());
        for (sheet, name) in book.sheets.iter_mut().zip(&names) {
            sheet.name = (*name).into();
        }
        book.sheets[0].cells.at_mut(0, 0).value = Value::String("changed".into());
        let mut file = File::edit(bytes.clone()).unwrap();
        assert!(file.apply_workbook(&book).is_err(), "{names:?}");
        let saved = file.save().unwrap();
        assert!(differing(&bytes, &saved).is_empty(), "{names:?}");
    }

    // A model with no visible sheet.
    let mut book = read.clone();
    for sheet in &mut book.sheets {
        sheet.visibility = Visibility::Hidden;
    }
    let mut file = File::edit(bytes.clone()).unwrap();
    assert!(file.apply_workbook(&book).is_err());
    assert!(differing(&bytes, &file.save().unwrap()).is_empty());

    // The twin: a name of 31 characters is valid.
    let mut book = read;
    book.sheets[0].name = "y".repeat(31);
    let mut file = File::edit(bytes.clone()).unwrap();
    file.apply_workbook(&book).unwrap();
    assert_eq!(file.sheet_names()[0], "y".repeat(31));
}

/// I1: a changed cached value of an array formula keeps the array: only
/// the value of the cell changes.
#[test]
fn a_changed_cached_value_keeps_an_array_formula() {
    let mut file = File::new();
    {
        let mut sheet = file.sheet("Sheet1").unwrap();
        sheet.set_number(1, 1, 1.0).unwrap();
        sheet.set_number(2, 1, 2.0).unwrap();
        sheet
            .set_formula(5, 2, "A1:A2*2", &Value::Number(2.0))
            .unwrap();
        sheet.set_number(6, 2, 4.0).unwrap();
    }
    let array = "<f t=\"array\" ref=\"B5:B6\">A1:A2*2</f>";
    let source = with_sheet1(&file.save().unwrap(), |t| {
        t.replace("<f>A1:A2*2</f>", array)
    });
    let mut book = Workbook::open_bytes(&source).unwrap();
    assert_eq!(book.sheets[0].cells.at(4, 1).formula, "A1:A2*2");
    book.sheets[0].cells.at_mut(4, 1).value = Value::Number(3.0);

    let mut file = File::edit(source.clone()).unwrap();
    file.apply_workbook(&book).unwrap();
    let saved = file.save().unwrap();
    let text = part_text(&saved, "xl/worksheets/sheet1.xml");
    assert!(text.contains(&format!("{array}<v>3</v>")), "{text}");
    // The twin: the value changed.
    let back = Workbook::open_bytes(&saved).unwrap();
    assert_eq!(back.sheets[0].cells.at(4, 1).value, Value::Number(3.0));
    assert_eq!(back.sheets[0].cells.at(4, 1).formula, "A1:A2*2");
}

fn yellow() -> Style {
    Style {
        fill: Fill {
            pattern: "solid".into(),
            fg: omnidoc_xlsx::Color {
                rgb: "FFFF00".into(),
                ..Default::default()
            },
            ..Fill::default()
        },
        ..(*plain_style()).clone()
    }
}

/// I2: a cell that the model drops goes, with its style, so the file reads
/// back as the model.
#[test]
fn a_cell_that_the_model_drops_loses_its_style() {
    let mut file = File::new();
    {
        let mut sheet = file.sheet("Sheet1").unwrap();
        sheet.set_string(1, 1, "a").unwrap();
        sheet.set_string(2, 2, "b").unwrap();
        sheet.set_cell_style(2, 2, &yellow()).unwrap();
    }
    let source = file.save().unwrap();
    let read = Workbook::open_bytes(&source).unwrap();
    assert_eq!(*read.sheets[0].cells.at(1, 1).style, yellow());

    // The twin: a model that keeps the cell keeps its fill.
    let mut kept = read.clone();
    kept.sheets[0].cells.at_mut(1, 1).value = Value::Empty;
    let mut file = File::edit(source.clone()).unwrap();
    file.apply_workbook(&kept).unwrap();
    let back = Workbook::open_bytes(&file.save().unwrap()).unwrap();
    assert_eq!(back.sheets[0].cells.at(1, 1).value, Value::Empty);
    assert_eq!(*back.sheets[0].cells.at(1, 1).style, yellow());

    let mut book = read;
    book.sheets[0].cells.truncate(1, 1);
    let mut file = File::edit(source).unwrap();
    file.apply_workbook(&book).unwrap();
    let back = Workbook::open_bytes(&file.save().unwrap()).unwrap();
    assert_eq!(values(&back.sheets[0]), values(&book.sheets[0]));
    assert_eq!(back.sheets[0].cells.rows(), 1);
}

/// M1: an error value must be an error code of Excel.
#[test]
fn an_unknown_error_code_is_refused() {
    let mut file = File::new();
    let mut sheet = file.sheet("Sheet1").unwrap();
    sheet.set_number(1, 1, 5.0).unwrap();
    assert!(sheet.set_error(1, 1, "#BOGUS!").is_err());
    let bad = Value::Error("oops".into());
    assert!(sheet.set_formula(1, 1, "1/0", &bad).is_err());
    assert_eq!(sheet.cell(1, 1).value, Value::Number(5.0));
    assert_eq!(sheet.cell(1, 1).formula, "");

    // The twin: each code of Excel is written.
    let codes = [
        "#NULL!",
        "#DIV/0!",
        "#VALUE!",
        "#REF!",
        "#NAME?",
        "#NUM!",
        "#N/A",
        "#GETTING_DATA",
        "#SPILL!",
        "#CALC!",
        "#FIELD!",
        "#BLOCKED!",
        "#UNKNOWN!",
        "#CONNECT!",
        "#BUSY!",
        "#EXTERNAL!",
    ];
    for (i, code) in codes.iter().enumerate() {
        sheet.set_error(2, i as i64 + 1, code).unwrap();
        assert_eq!(
            sheet.cell(2, i as i64 + 1).value,
            Value::Error((*code).into())
        );
    }
    let na = Value::Error("#N/A".into());
    sheet.set_formula(1, 1, "NA()", &na).unwrap();
    assert_eq!(sheet.cell(1, 1).value, na);
}

/// M2: the cached date of a formula is written from its time, in the date
/// system of the file, and not from the serial of the model.
#[test]
fn a_cached_date_of_a_formula_follows_its_time() {
    let first = DateTime::new(2020, 5, 6, 0, 0, 0, 0).unwrap();
    let when = DateTime::new(2024, 1, 2, 0, 0, 0, 0).unwrap();
    let mut file = File::new();
    file.sheet("Sheet1").unwrap().set_date(1, 1, first).unwrap();
    let source = file.save().unwrap();
    let mut book = Workbook::open_bytes(&source).unwrap();
    let cell = book.sheets[0].cells.at_mut(0, 0);
    assert!(matches!(cell.value, Value::Date { time, .. } if time == first));
    cell.formula = "DATE(2024,1,2)".into();
    cell.value = Value::Date {
        serial: 0.0,
        time: when,
    };
    let mut file = File::edit(source).unwrap();
    file.apply_workbook(&book).unwrap();
    let back = Workbook::open_bytes(&file.save().unwrap()).unwrap();
    let got = &back.sheets[0].cells.at(0, 0);
    assert_eq!(got.formula, "DATE(2024,1,2)");
    assert!(
        matches!(got.value, Value::Date { time, .. } if time == when),
        "{:?}",
        got.value
    );
}

/// I3: a hidden column with no width is a `col` of the default width with
/// no `customWidth`, reads back with no width, and a second apply changes
/// nothing.
#[test]
fn a_hidden_column_with_no_width_round_trips() {
    let mut sheet = sheet_of("Sheet1", &["a"]);
    sheet.hidden_cols.insert(3);
    let book = Workbook {
        sheets: vec![sheet],
        ..book_base()
    };
    let saved = saved_from(&book);
    let cols = col_elements(&saved);
    assert_eq!(cols.len(), 1, "{cols:?}");
    assert!(cols[0].contains(" width=\""), "{cols:?}");
    assert!(!cols[0].contains("customWidth"), "{cols:?}");
    let back = Workbook::open_bytes(&saved).unwrap();
    assert_eq!(back.sheets[0].hidden_cols, book.sheets[0].hidden_cols);
    assert_eq!(back.sheets[0].col_widths, book.sheets[0].col_widths);

    let mut file = File::edit(saved.clone()).unwrap();
    file.apply_workbook(&book).unwrap();
    assert!(differing(&saved, &file.save().unwrap()).is_empty());

    // The twin: a width of the model is written with the hidden column.
    let mut wide = book.clone();
    wide.sheets[0].col_widths.insert(3, 20.0);
    let mut file = File::edit(saved.clone()).unwrap();
    file.apply_workbook(&wide).unwrap();
    let back = Workbook::open_bytes(&file.save().unwrap()).unwrap();
    assert_eq!(back.sheets[0].col_widths, wide.sheets[0].col_widths);
    assert_eq!(back.sheets[0].hidden_cols, wide.sheets[0].hidden_cols);
}

/// The `col` elements of the first sheet of a package.
fn col_elements(bytes: &[u8]) -> Vec<String> {
    let text = part_text(bytes, &first_sheet_part(bytes));
    text.match_indices("<col ")
        .map(|(at, _)| text[at..at + text[at..].find('>').unwrap()].to_string())
        .collect()
}

/// A new `col` for a column style has the default width, as a new `col`
/// of a hidden column has: some readers take a `col` with no width for a
/// column of width 0. The style reads back.
#[test]
fn a_new_column_style_has_the_default_width() {
    let mut file = File::new();
    {
        let mut sheet = file.sheet("Sheet1").unwrap();
        sheet.set_string(1, 1, "a").unwrap();
        sheet.set_string(1, 3, "c").unwrap();
        sheet.set_col_style(2, &yellow()).unwrap();
    }
    let saved = file.save().unwrap();
    let cols = col_elements(&saved);
    assert_eq!(cols.len(), 1, "{cols:?}");
    assert!(cols[0].contains(" width=\""), "{cols:?}");
    assert!(!cols[0].contains("customWidth"), "{cols:?}");

    let back = Workbook::open_bytes(&saved).unwrap();
    let blanks: Vec<_> = back.sheets[0].cells.col_blanks().collect();
    assert_eq!(blanks.len(), 1, "{blanks:?}");
    assert_eq!(blanks[0].0, 1);
    assert_eq!(*blanks[0].1.style, yellow());
    assert_eq!(*back.sheets[0].cells.at(0, 1).style, yellow());
    assert!(back.sheets[0].col_widths.is_empty());

    // The twin: with the style cleared, the `col` goes, width and all.
    let mut file = File::edit(saved).unwrap();
    file.sheet("Sheet1").unwrap().clear_col_style(2).unwrap();
    assert!(col_elements(&file.save().unwrap()).is_empty());
}

/// `apply_workbook` writes a column style of the model in a `col` with the
/// default width and no `customWidth`, which reads back as no width: the
/// file reads back as the model, and a second apply changes nothing.
#[test]
fn a_column_style_of_the_model_round_trips() {
    let mut sheet = sheet_of("Sheet1", &["a", "b", "c"]);
    sheet.cells.set_col_blank(
        1,
        Cell {
            style: Arc::new(yellow()),
            ..Cell::default()
        },
    );
    let book = Workbook {
        sheets: vec![sheet],
        ..book_base()
    };
    let saved = saved_from(&book);
    let cols = col_elements(&saved);
    assert_eq!(cols.len(), 1, "{cols:?}");
    assert!(cols[0].contains(" width=\""), "{cols:?}");
    assert!(!cols[0].contains("customWidth"), "{cols:?}");
    let back = Workbook::open_bytes(&saved).unwrap();
    let blanks: Vec<_> = back.sheets[0].cells.col_blanks().collect();
    assert_eq!(blanks.len(), 1, "{blanks:?}");
    assert_eq!(*blanks[0].1.style, yellow());
    assert_eq!(back.sheets[0].col_widths, book.sheets[0].col_widths);

    for model in [&book, &back] {
        let mut file = File::edit(saved.clone()).unwrap();
        file.apply_workbook(model).unwrap();
        assert!(differing(&saved, &file.save().unwrap()).is_empty());
    }
}

/// I5: a default size of 0 cannot be written, so each is logged and
/// skipped.
#[test]
fn a_default_size_of_zero_is_logged() {
    let mut file = File::new();
    {
        let mut sheet = file.sheet("Sheet1").unwrap();
        sheet.set_default_row_height(15.0).unwrap();
        sheet.set_default_col_width(8.43).unwrap();
    }
    let blank = file.save().unwrap();
    let mut book = Workbook {
        sheets: vec![sheet_of("Sheet1", &[])],
        ..book_base()
    };
    book.sheets[0].default_row_height = 0.0;
    let lines = warnings(&mut file, &book);
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].contains("default row height"), "{lines:?}");

    book.sheets[0].default_row_height = 15.0;
    book.sheets[0].default_col_width = 0.0;
    let lines = warnings(&mut file, &book);
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].contains("default column width"), "{lines:?}");
    assert!(differing(&blank, &file.save().unwrap()).is_empty());

    // The twin: sizes that the file can hold are written with no log line.
    book.sheets[0].default_row_height = 20.0;
    book.sheets[0].default_col_width = 12.0;
    assert!(warnings(&mut file, &book).is_empty());
    let back = Workbook::open_bytes(&file.save().unwrap()).unwrap();
    assert_eq!(back.sheets[0].default_row_height, 20.0);
    assert_eq!(back.sheets[0].default_col_width, 12.0);
}

/// M3: the frozen panes of a split written as a decimal (`2.0`) are read as
/// the reader reads them.
#[test]
fn a_frozen_split_with_a_decimal_point_is_read() {
    let mut file = File::new();
    file.sheet("Sheet1").unwrap().set_frozen(1, 2).unwrap();
    let source = with_sheet1(&file.save().unwrap(), |t| {
        t.replace("xSplit=\"2\"", "xSplit=\"2.0\"")
            .replace("ySplit=\"1\"", "ySplit=\"1.0\"")
    });
    let read = Workbook::open_bytes(&source).unwrap();
    assert_eq!(
        (read.sheets[0].frozen_rows, read.sheets[0].frozen_cols),
        (1, 2)
    );
    let mut file = File::edit(source).unwrap();
    assert_eq!(file.sheet("Sheet1").unwrap().frozen(), (1, 2));
}

/// M4: a row with a custom format and no style index has no row style, as
/// the reader reads it, so the model that the reader gives changes nothing.
#[test]
fn a_custom_format_row_with_no_style_does_not_change() {
    let mut file = File::new();
    {
        let mut sheet = file.sheet("Sheet1").unwrap();
        sheet.set_string(1, 1, "a").unwrap();
        sheet.set_row_height(3, 20.0).unwrap();
    }
    let source = with_sheet1(&file.save().unwrap(), |t| {
        t.replace("<row r=\"3\"", "<row r=\"3\" customFormat=\"1\"")
    });
    let book = Workbook::open_bytes(&source).unwrap();
    assert!(book.sheets[0].row_styles.is_empty());
    let mut file = File::edit(source.clone()).unwrap();
    file.apply_workbook(&book).unwrap();
    assert!(differing(&source, &file.save().unwrap()).is_empty());

    // The twin: a row style of the model is written.
    let mut styled = book.clone();
    styled.sheets[0].row_styles.insert(2, Arc::new(yellow()));
    let mut file = File::edit(source).unwrap();
    file.apply_workbook(&styled).unwrap();
    let back = Workbook::open_bytes(&file.save().unwrap()).unwrap();
    assert_eq!(back.sheets[0].row_styles, styled.sheets[0].row_styles);
}

/// A blank place of the model (a place that `Cells` does not store) is not
/// written as a cell where the file has none. The first part records that
/// rule in the output: a styled default blank cell writes no cell and is a
/// WARN line, as each thing that the editor cannot write. The second part is
/// the case that the rule bounds: a sheet with one cell at XFD1048576 has a
/// range of 2^34 places, the readers have no cap on the range, and the
/// apply of its read model changes nothing.
#[test]
fn a_blank_place_of_the_model_is_not_written() {
    let mut sheet = sheet_of("Sheet1", &[]);
    let bold = Cell {
        style: bold_style(),
        ..plain_cell()
    };
    sheet.cells = Cells::new(3, 3, bold);
    sheet.cells.insert(1, 1, string_cell("b"));
    let book = Workbook {
        sheets: vec![sheet],
        ..book_base()
    };
    let mut file = File::new();
    let lines = warnings(&mut file, &book);
    let places: Vec<(i64, i64)> = file
        .sheet("Sheet1")
        .unwrap()
        .cells()
        .into_iter()
        .map(|(r, c, _)| (r, c))
        .collect();
    assert_eq!(places, [(2, 2)]);
    assert!(
        lines.iter().any(|l| l.contains("default blank cell")),
        "{lines:?}"
    );

    // The model that the reader gives of a sheet with a far cell changes
    // nothing.
    let mut file = File::new();
    {
        let mut sheet = file.sheet("Sheet1").unwrap();
        sheet.set_string(1, 1, "a").unwrap();
        sheet.set_string(1_048_576, 16_384, "z").unwrap();
    }
    let source = file.save().unwrap();
    let book = Workbook::open_bytes(&source).unwrap();
    let cells = &book.sheets[0].cells;
    assert_eq!((cells.rows(), cells.cols()), (1_048_576, 16_384));
    let mut file = File::edit(source.clone()).unwrap();
    file.apply_workbook(&book).unwrap();
    assert!(differing(&source, &file.save().unwrap()).is_empty());
}

/// A sheet of 3 x 3 places with cells at A1 and C3 and the blank cell of
/// column B in yellow.
fn book_with_a_yellow_column() -> Workbook {
    let mut sheet = sheet_of("Sheet1", &[]);
    sheet.cells = Cells::new(3, 3, plain_cell());
    sheet.cells.insert(0, 0, string_cell("a"));
    sheet.cells.insert(2, 2, string_cell("c"));
    let yellow_cell = Cell {
        style: Arc::new(yellow()),
        ..plain_cell()
    };
    sheet.cells.set_col_blank(1, yellow_cell);
    Workbook {
        sheets: vec![sheet],
        ..book_base()
    }
}

/// The blank cell of a column is the style of the column: the file gets a
/// `col` style, and the blank places of the column read back with it.
#[test]
fn the_blank_cell_of_a_column_is_written_as_a_column_style() {
    let book = book_with_a_yellow_column();
    let mut file = File::new();
    let lines = warnings(&mut file, &book);
    assert!(lines.is_empty(), "{lines:?}");
    let saved = file.save().unwrap();
    let back = Workbook::open_bytes(&saved).unwrap();
    for row in 0..3 {
        assert_eq!(
            *back.sheets[0].cells.at(row, 1).style,
            yellow(),
            "row {row}"
        );
    }
    assert_eq!(back.sheets[0].cells.stored_len(), 2);
    assert_eq!(values(&back.sheets[0]), values(&book.sheets[0]));

    // The twin: the read model changes nothing, and a model with no column
    // style removes the style of a column in its range.
    let mut file = File::edit(saved.clone()).unwrap();
    file.apply_workbook(&back).unwrap();
    assert!(differing(&saved, &file.save().unwrap()).is_empty());
    let mut plain = back.clone();
    let blank = plain_cell();
    plain.sheets[0].cells.set_col_blank(1, blank);
    let mut file = File::edit(saved).unwrap();
    file.apply_workbook(&plain).unwrap();
    let again = Workbook::open_bytes(&file.save().unwrap()).unwrap();
    assert_eq!(*again.sheets[0].cells.at(1, 1).style, *plain_style());
}

/// The blank cell of a row that `row_styles` does not give is not written;
/// it is a WARN line.
#[test]
fn a_row_blank_cell_with_no_row_style_is_a_warning() {
    let mut book = book_with_a_yellow_column();
    let bold = Cell {
        style: bold_style(),
        ..plain_cell()
    };
    book.sheets[0].cells.set_row_blank(1, bold);
    let mut file = File::new();
    let lines = warnings(&mut file, &book);
    assert!(
        lines.iter().any(|l| l.contains("blank cell of row 2")),
        "{lines:?}"
    );
    let back = Workbook::open_bytes(&file.save().unwrap()).unwrap();
    assert!(back.sheets[0].row_styles.is_empty());
}
