//! The JSON form of the workbook model (feature `serde`): a round trip for
//! each real workbook, the pinned form, the bytes as base64, and the refusal
//! of a stray key.
#![cfg(feature = "serde")]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use omnidoc_xlsx::{
    AutoFilter, Cell, Cells, CfRule, Color, Comment, ConditionalFormatting, DateTime, DefinedName,
    Fill, FilterColumn, Font, Hyperlink, Merge, Sheet, Style, Top10Filter, Value, Visibility,
    Workbook,
};

fn fixtures() -> Vec<PathBuf> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata");
    let mut files: Vec<PathBuf> = std::fs::read_dir(root.join("external/xlsx"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "xlsx"))
        .collect();
    files.push(root.join("xlsx/google-export.xlsx"));
    files.sort();
    files
}

/// A small workbook made of fixed values: one of each kind of value, a
/// style that two cells share, and each field that holds bytes.
fn fixed_workbook(bold: bool) -> Workbook {
    let style = Arc::new(Style {
        font: Font {
            bold,
            size: 11.5,
            name: "Calibri".into(),
            ..Font::default()
        },
        fill: Fill {
            pattern: "solid".into(),
            fg: Color {
                rgb: "FFCC00".into(),
                ..Color::default()
            },
            ..Fill::default()
        },
        num_fmt_id: 14,
        num_fmt: "m/d/yy".into(),
        ..Style::default()
    });
    let cell = |text: &str, value: Value| Cell {
        text: text.into(),
        value,
        style_id: 1,
        style: Arc::clone(&style),
        ..Cell::default()
    };
    let mut sheet = Sheet {
        name: "Data".into(),
        visibility: Visibility::Hidden,
        cells: Cells::from_rows(vec![vec![
            cell("a", Value::String("a".into())),
            cell("2.5", Value::Number(2.5)),
            cell("TRUE", Value::Bool(true)),
            cell(
                "1/2/24",
                Value::Date {
                    serial: 45293.0,
                    time: DateTime::new(2024, 1, 2, 0, 0, 0, 0).unwrap(),
                },
            ),
            cell("#N/A", Value::Error("#N/A".into())),
            Cell::default(),
        ]]),
        merges: vec![Merge {
            row: 0,
            col: 0,
            row_span: 1,
            col_span: 2,
        }],
        tab_color_rgb: "00FF00".into(),
        frozen_rows: 1,
        default_col_width: 8.43,
        ..Sheet::default()
    };
    // An integer map key is a JSON string.
    sheet.row_heights.insert(2, 30.0);
    sheet.row_styles.insert(2, Arc::clone(&style));
    sheet.col_widths.insert(1, 12.5);
    sheet.hidden_rows.insert(4);
    sheet.hidden_cols.insert(3);
    sheet.cond_fmts.push(ConditionalFormatting {
        ranges: vec!["A1:B2".into()],
        rules: vec![CfRule {
            rule_type: "cellIs".into(),
            priority: 1,
            style: Some(Arc::clone(&style)),
            raw: vec![60, 99, 47, 62, 255],
            ..CfRule::default()
        }],
    });
    sheet.comments.push(Comment {
        row: 1,
        col: 1,
        author: "Ada".into(),
        text: "note".into(),
    });
    sheet.auto_filter = Some(AutoFilter {
        r#ref: "A1:B2".into(),
        extra: vec![vec![0, 1], vec![254]],
        ..AutoFilter::default()
    });
    sheet.hyperlinks.push(Hyperlink {
        r#ref: "A1".into(),
        url: "https://example.com/".into(),
        ..Hyperlink::default()
    });
    Workbook {
        sheets: vec![sheet],
        date1904: true,
        defined_names: vec![DefinedName {
            name: "Total".into(),
            refers_to: "Data!$A$1".into(),
            local_sheet: Some(0),
            ..DefinedName::default()
        }],
        default_font: Font {
            size: 11.0,
            name: "Calibri".into(),
            ..Font::default()
        },
    }
}

fn pretty(book: &Workbook) -> String {
    serde_json::to_string_pretty(book).unwrap()
}

#[test]
fn an_xlsx_model_round_trips_through_json() {
    let files = fixtures();
    assert!(files.len() >= 10, "{} fixtures", files.len());
    for path in files {
        let book = Workbook::open(&path).unwrap();
        let text = serde_json::to_string(&book).unwrap();
        let back: Workbook = serde_json::from_str(&text).unwrap();
        assert!(back == book, "{}", path.display());
    }
}

#[test]
fn the_fixed_workbook_round_trips_and_shares_no_arc() {
    let book = fixed_workbook(true);
    let back: Workbook = serde_json::from_str(&pretty(&book)).unwrap();
    assert_eq!(back, book);
    // Two cells that shared one `Arc` get two `Arc`s, equal in value.
    let row: Vec<&Cell> = back.sheets[0].cells.row(0).collect();
    assert!(!Arc::ptr_eq(&row[0].style, &row[1].style));
    assert_eq!(row[0].style, row[1].style);
}

// The reader of serde_json is not correctly rounded unless its feature
// `float_roundtrip` is on (the dev-dependency turns it on).
#[test]
fn a_hard_float_round_trips_exactly() {
    let values = [
        1959.8078575590062,
        0.1 + 0.2,
        1e23,
        5e-324,
        f64::MAX,
        123456789.12345678,
        f64::MIN_POSITIVE,
    ];
    let cells = values
        .iter()
        .map(|n| Cell {
            value: Value::Number(*n),
            ..Cell::default()
        })
        .collect();
    let book = Workbook {
        sheets: vec![Sheet {
            cells: Cells::from_rows(vec![cells]),
            ..Sheet::default()
        }],
        ..Workbook::default()
    };
    let back: Workbook = serde_json::from_str(&serde_json::to_string(&book).unwrap()).unwrap();
    for (cell, want) in back.sheets[0].cells.row(0).zip(values) {
        match cell.value {
            Value::Number(got) => assert_eq!(got.to_bits(), want.to_bits(), "{want}"),
            _ => panic!("not a number"),
        }
    }
}

#[test]
fn the_form_is_pinned() {
    // After a model change, `OMNIDOC_UPDATE_GOLDEN=1 cargo test -p
    // omnidoc-xlsx --features serde` rewrites the file; the diff of the
    // file is the review of the change of the form.
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/serde_golden.json");
    if std::env::var_os("OMNIDOC_UPDATE_GOLDEN").is_some() {
        std::fs::write(&path, pretty(&fixed_workbook(true)) + "\n").unwrap();
    }
    let golden = std::fs::read_to_string(path).unwrap();
    assert_eq!(pretty(&fixed_workbook(true)), golden.trim_end());
    // The twin: one changed field changes the text.
    assert_ne!(pretty(&fixed_workbook(false)), golden.trim_end());
}

#[test]
fn bytes_are_base64() {
    let value = serde_json::to_value(fixed_workbook(true)).unwrap();
    let sheet = &value["sheets"][0];
    let raw = sheet["condFmts"][0]["rules"][0]["raw"].as_str().unwrap();
    assert_eq!(STANDARD.decode(raw).unwrap(), vec![60, 99, 47, 62, 255]);
    let extra = sheet["autoFilter"]["extra"][1].as_str().unwrap();
    assert_eq!(STANDARD.decode(extra).unwrap(), vec![254]);
    // Text that is not base64 is an error, not a silent empty value.
    let mut bad = value.clone();
    bad["sheets"][0]["condFmts"][0]["rules"][0]["raw"] = "not base64!".into();
    assert!(serde_json::from_value::<Workbook>(bad).is_err());
}

#[test]
fn an_unknown_field_is_refused() {
    let mut value = serde_json::to_value(fixed_workbook(true)).unwrap();
    value["stray"] = true.into();
    assert!(serde_json::from_value::<Workbook>(value).is_err());
    let mut nested = serde_json::to_value(fixed_workbook(true)).unwrap();
    nested["sheets"][0]["cells"][0][0]["style"]["stray"] = 1.into();
    assert!(serde_json::from_value::<Workbook>(nested).is_err());
}

#[test]
fn a_time_out_of_range_is_refused() {
    let mut value = serde_json::to_value(fixed_workbook(true)).unwrap();
    value["sheets"][0]["cells"][0][3]["value"]["value"]["time"]["nsec"] = 2_000_000_000.into();
    assert!(serde_json::from_value::<Workbook>(value).is_err());
}

#[test]
fn seconds_out_of_range_are_refused() {
    let mut value = serde_json::to_value(fixed_workbook(true)).unwrap();
    value["sheets"][0]["cells"][0][3]["value"]["value"]["time"]["ext"] = i64::MIN.into();
    assert!(serde_json::from_value::<Workbook>(value).is_err());
}

#[test]
fn a_stray_key_in_an_enum_object_is_refused() {
    let with_value = serde_json::json!({"type": "number", "value": 1.5});
    assert!(serde_json::from_value::<Value>(with_value.clone()).is_ok());
    let mut stray = with_value;
    stray["stray"] = 1.into();
    assert!(serde_json::from_value::<Value>(stray).is_err());
    let unit = serde_json::json!({"type": "hidden"});
    assert!(serde_json::from_value::<Visibility>(unit.clone()).is_ok());
    let mut stray = unit;
    stray["stray"] = 1.into();
    assert!(serde_json::from_value::<Visibility>(stray).is_err());
}

#[test]
fn a_missing_option_reads_as_none_and_a_missing_required_field_is_refused() {
    // A plain `Option` field and a field with a form of its own.
    let top10 = serde_json::json!({"bottom": false, "percent": false, "val": 3.0});
    let filter: Top10Filter = serde_json::from_value(top10).unwrap();
    assert_eq!(filter.filter_val, None);
    let named = serde_json::json!({
        "name": "N", "refersTo": "A1", "hidden": false, "extraAttributes": {}
    });
    let name: DefinedName = serde_json::from_value(named).unwrap();
    assert_eq!(name.local_sheet, None);
    // A required field.
    let no_val = serde_json::json!({"bottom": false, "percent": false});
    assert!(serde_json::from_value::<Top10Filter>(no_val).is_err());
}

fn non_finite_workbook() -> Workbook {
    let number = |n: f64| Cell {
        value: Value::Number(n),
        ..Cell::default()
    };
    let mut sheet = Sheet {
        cells: Cells::from_rows(vec![vec![
            number(f64::NAN),
            number(f64::INFINITY),
            number(f64::NEG_INFINITY),
            number(1.5),
        ]]),
        default_row_height: f64::INFINITY,
        ..Sheet::default()
    };
    sheet.row_heights.insert(0, f64::NAN);
    sheet.col_widths.insert(1, f64::NEG_INFINITY);
    sheet.auto_filter = Some(AutoFilter {
        columns: vec![FilterColumn {
            top10: Some(Top10Filter {
                val: f64::INFINITY,
                filter_val: Some(f64::NAN),
                ..Top10Filter::default()
            }),
            ..FilterColumn::default()
        }],
        ..AutoFilter::default()
    });
    Workbook {
        sheets: vec![sheet],
        ..Workbook::default()
    }
}

#[test]
fn a_non_finite_float_round_trips_as_text() {
    let text = serde_json::to_string(&non_finite_workbook()).unwrap();
    let back: Workbook = serde_json::from_str(&text).unwrap();
    let sheet = &back.sheets[0];
    let number = |i: usize| match sheet.cells.get(0, i).map(|c| &c.value) {
        Some(Value::Number(n)) => *n,
        _ => panic!("not a number"),
    };
    assert!(number(0).is_nan());
    assert_eq!(number(1), f64::INFINITY);
    assert_eq!(number(2), f64::NEG_INFINITY);
    assert_eq!(number(3), 1.5);
    assert_eq!(sheet.default_row_height, f64::INFINITY);
    assert!(sheet.row_heights[&0].is_nan());
    assert_eq!(sheet.col_widths[&1], f64::NEG_INFINITY);
    let top10 = sheet.auto_filter.as_ref().unwrap().columns[0]
        .top10
        .as_ref()
        .unwrap();
    assert_eq!(top10.val, f64::INFINITY);
    assert!(top10.filter_val.unwrap().is_nan());
}

#[test]
fn a_float_is_a_number_unless_it_is_not_finite() {
    let value = serde_json::to_value(non_finite_workbook()).unwrap();
    let cells = &value["sheets"][0]["cells"][0];
    assert_eq!(cells[0]["value"]["value"], "NaN");
    assert_eq!(cells[1]["value"]["value"], "Infinity");
    assert_eq!(cells[2]["value"]["value"], "-Infinity");
    assert!(cells[3]["value"]["value"].is_number());
}

#[test]
fn a_stray_string_in_a_float_field_is_refused() {
    let mut value = serde_json::to_value(non_finite_workbook()).unwrap();
    value["sheets"][0]["cells"][0][3]["value"]["value"] = "abc".into();
    assert!(serde_json::from_value::<Workbook>(value).is_err());
    let mut value = serde_json::to_value(non_finite_workbook()).unwrap();
    value["sheets"][0]["defaultRowHeight"] = "nan".into();
    assert!(serde_json::from_value::<Workbook>(value).is_err());
}
