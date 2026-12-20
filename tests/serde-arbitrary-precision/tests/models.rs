//! The JSON forms of the xlsx and docx models with serde_json's
//! `arbitrary_precision` on. With it, `deserialize_any` gives a number as
//! the map `{"$serde_json::private::Number": "<text>"}`, and serde's
//! buffer of an adjacently tagged enum whose `value` comes before its
//! `type` holds the number as that map too. A host that turns the feature
//! on must still read each model that omnidoc writes, in any key order.

use std::path::{Path, PathBuf};

use omnidoc_docx::Document;
use omnidoc_xlsx::Workbook;
use serde_json::Value;

fn testdata() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata")
}

fn files(dir: &Path, ext: &str) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|e| e == ext))
        .collect();
    files.sort();
    files
}

fn xlsx_fixtures() -> Vec<PathBuf> {
    let mut files = files(&testdata().join("external/xlsx"), "xlsx");
    files.push(testdata().join("xlsx/google-export.xlsx"));
    files
}

fn docx_fixtures() -> Vec<PathBuf> {
    files(&testdata().join("external/docx"), "docx")
}

/// The JSON text of `value` with the keys of each object in reverse order,
/// so that the `value` of an adjacently tagged enum comes before its
/// `type`. A JavaScript host can give the keys in any order.
fn reversed(value: &Value) -> String {
    let mut out = String::new();
    write_reversed(value, &mut out);
    out
}

fn write_reversed(value: &Value, out: &mut String) {
    match value {
        Value::Object(map) => {
            out.push('{');
            for (i, (key, item)) in map.iter().rev().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&serde_json::to_string(key).unwrap());
                out.push(':');
                write_reversed(item, out);
            }
            out.push('}');
        }
        Value::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_reversed(item, out);
            }
            out.push(']');
        }
        other => out.push_str(&other.to_string()),
    }
}

#[test]
fn the_feature_is_on() {
    // `Number::as_str` exists only with `arbitrary_precision`, and it keeps
    // the text of the number; without the feature this test does not build.
    let n: serde_json::Number = serde_json::from_str("1.50").unwrap();
    assert_eq!(n.as_str(), "1.50");
}

#[test]
fn an_xlsx_model_round_trips() {
    let files = xlsx_fixtures();
    assert!(files.len() >= 10, "{} fixtures", files.len());
    for path in files {
        let book = Workbook::open(&path).unwrap();
        let text = serde_json::to_string(&book).unwrap();
        let back = serde_json::from_str::<Workbook>(&text);
        let error = back.as_ref().err().map(ToString::to_string);
        assert!(
            back.is_ok_and(|b| b == book),
            "{}: {error:?}",
            path.display()
        );
    }
}

#[test]
fn an_xlsx_model_round_trips_with_value_before_type() {
    for path in xlsx_fixtures() {
        let book = Workbook::open(&path).unwrap();
        let text = reversed(&serde_json::to_value(&book).unwrap());
        assert!(text.contains("{\"value\":"), "{}", path.display());
        let back = serde_json::from_str::<Workbook>(&text);
        let error = back.as_ref().err().map(ToString::to_string);
        assert!(
            back.is_ok_and(|b| b == book),
            "{}: {error:?}",
            path.display()
        );
    }
}

#[test]
fn a_docx_model_round_trips() {
    let files = docx_fixtures();
    assert!(files.len() >= 10, "{} fixtures", files.len());
    for path in files {
        let data = std::fs::read(&path).unwrap();
        for keep_unknown in [false, true] {
            let options = omnidoc_docx::ReadOptions { keep_unknown };
            let doc = Document::open_bytes_with(&data, options).unwrap();
            let text = serde_json::to_string(&doc).unwrap();
            let back = serde_json::from_str::<Document>(&text);
            let error = back.as_ref().err().map(ToString::to_string);
            assert!(
                back.is_ok_and(|b| b == doc),
                "{} {keep_unknown}: {error:?}",
                path.display()
            );
        }
    }
}

#[test]
fn a_docx_model_round_trips_with_value_before_type() {
    for path in docx_fixtures() {
        let data = std::fs::read(&path).unwrap();
        for keep_unknown in [false, true] {
            let options = omnidoc_docx::ReadOptions { keep_unknown };
            let doc = Document::open_bytes_with(&data, options).unwrap();
            let text = reversed(&serde_json::to_value(&doc).unwrap());
            assert!(text.contains("{\"value\":"), "{}", path.display());
            let back = serde_json::from_str::<Document>(&text);
            let error = back.as_ref().err().map(ToString::to_string);
            assert!(
                back.is_ok_and(|b| b == doc),
                "{} {keep_unknown}: {error:?}",
                path.display()
            );
        }
    }
}

/// Each value reads back from its form with the keys in reverse order.
fn round_trips_reversed<T>(values: &[T])
where
    T: serde::Serialize + serde::de::DeserializeOwned + PartialEq + std::fmt::Debug,
{
    for value in values {
        let text = reversed(&serde_json::to_value(value).unwrap());
        let back = serde_json::from_str::<T>(&text);
        let error = back.as_ref().err().map(ToString::to_string);
        assert!(back.is_ok_and(|b| b == *value), "{text}: {error:?}");
    }
}

// The fixtures do not have each variant that holds a number.
#[test]
fn numbers_in_an_enum_read_with_value_before_type() {
    round_trips_reversed(&[
        omnidoc_xlsx::Value::Number(2.5),
        omnidoc_xlsx::Value::Number(-3.0),
        omnidoc_xlsx::Value::Date {
            serial: 45293.25,
            time: omnidoc_xlsx::DateTime::new(2024, 1, 2, 6, 0, 0, 0).unwrap(),
        },
    ]);
    round_trips_reversed(&[
        omnidoc_docx::TableWidth::Dxa(omnidoc_docx::Twips(1440)),
        omnidoc_docx::TableWidth::Pct(-2500),
    ]);
}

fn number_cell(value: omnidoc_xlsx::Value, size: f64) -> omnidoc_xlsx::Cell {
    let mut style = omnidoc_xlsx::Style::default();
    style.font.size = size;
    omnidoc_xlsx::Cell {
        value,
        style: std::sync::Arc::new(style),
        ..omnidoc_xlsx::Cell::default()
    }
}

// `Cells` has its own serde form (the dense rows of a sparse range); its
// floats are in the cells and in the styles of the blank cells of a row or a
// column.
#[test]
fn the_cells_form_reads_numbers() {
    let mut sparse = omnidoc_xlsx::Cells::new(3, 4, omnidoc_xlsx::Cell::default());
    sparse.insert(0, 1, number_cell(omnidoc_xlsx::Value::Number(2.5), 11.0));
    sparse.insert(
        2,
        3,
        number_cell(
            omnidoc_xlsx::Value::Date {
                serial: 45293.25,
                time: omnidoc_xlsx::DateTime::new(2024, 1, 2, 6, 0, 0, 0).unwrap(),
            },
            0.0,
        ),
    );
    sparse.set_row_blank(1, number_cell(omnidoc_xlsx::Value::Empty, 9.5));
    sparse.set_col_blank(2, number_cell(omnidoc_xlsx::Value::Empty, 14.25));
    let dense = omnidoc_xlsx::Cells::from_rows(vec![
        vec![number_cell(omnidoc_xlsx::Value::Number(-3.0), 12.0)],
        vec![
            number_cell(omnidoc_xlsx::Value::Number(1e-7), 8.5),
            number_cell(omnidoc_xlsx::Value::Number(1.0e300), 10.0),
        ],
    ]);
    for cells in [&sparse, &dense] {
        let text = serde_json::to_string(cells).unwrap();
        let back = serde_json::from_str::<omnidoc_xlsx::Cells>(&text);
        let error = back.as_ref().err().map(ToString::to_string);
        assert!(back.is_ok_and(|b| b == *cells), "{text}: {error:?}");
    }
    round_trips_reversed(&[sparse, dense]);
}

#[test]
fn the_map_form_holds_only_the_text_of_a_number_in_a_cell() {
    let cells = omnidoc_xlsx::Cells::from_rows(vec![vec![number_cell(
        omnidoc_xlsx::Value::Number(2.5),
        0.0,
    )]]);
    let text = serde_json::to_string(&cells).unwrap();
    assert!(text.contains("2.5"), "{text}");
    for bad in ["inf", "NaN", "0x10", "1.5x", ""] {
        let hostile = text.replacen(
            "2.5",
            &format!("{{\"$serde_json::private::Number\":\"{bad}\"}}"),
            1,
        );
        assert!(
            serde_json::from_str::<omnidoc_xlsx::Cells>(&hostile).is_err(),
            "{bad:?}"
        );
    }
}

#[test]
fn the_map_form_holds_only_the_text_of_a_number() {
    let book = Workbook::open(&xlsx_fixtures()[0]).unwrap();
    let text = serde_json::to_string(&book).unwrap();
    let size = format!("{}", book.default_font.size);
    let at = format!("\"size\":{size}");
    assert!(text.contains(&at), "{at}");
    for bad in ["inf", "NaN", "0x10", "1.5x", ""] {
        let hostile = text.replacen(
            &at,
            &format!("\"size\":{{\"$serde_json::private::Number\":\"{bad}\"}}"),
            1,
        );
        assert!(
            serde_json::from_str::<Workbook>(&hostile).is_err(),
            "{bad:?}"
        );
    }
}

#[test]
fn a_float_that_is_not_finite_reads_as_its_text() {
    let book = Workbook::open(&xlsx_fixtures()[0]).unwrap();
    let mut value = serde_json::to_value(&book).unwrap();
    value["defaultFont"]["size"] = Value::String("Infinity".into());
    let back: Workbook = serde_json::from_value(value).unwrap();
    assert_eq!(back.default_font.size, f64::INFINITY);
}
