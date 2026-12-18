//! The JSON form of the workbook model (feature `serde`): a round trip for
//! each real workbook, the pinned form, the bytes as base64, and the refusal
//! of a stray key.
#![cfg(feature = "serde")]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use omnidoc_xlsx::{
    AutoFilter, Cell, CfRule, Color, Comment, ConditionalFormatting, DateTime, DefinedName, Fill,
    Font, Hyperlink, Merge, Sheet, Style, Value, Visibility, Workbook,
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
        cells: vec![vec![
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
        ]],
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
    let row = &back.sheets[0].cells[0];
    assert!(!Arc::ptr_eq(&row[0].style, &row[1].style));
    assert_eq!(row[0].style, row[1].style);
}

#[test]
fn the_form_is_pinned() {
    // After a model change, `OMNIDOC_UPDATE_GOLDEN=1 cargo test -p
    // omnidoc-xlsx --features serde` rewrites the file; the diff of the
    // file is the review of the change of the form.
    if std::env::var_os("OMNIDOC_UPDATE_GOLDEN").is_some() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/serde_golden.json");
        std::fs::write(path, pretty(&fixed_workbook(true)) + "\n").unwrap();
    }
    let golden = include_str!("serde_golden.json");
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
