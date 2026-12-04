//! Differential test of the XLSX frontend against Go. Go
//! `pkg/omnidoc/portxlsxfront_test.go` opens each workbook with
//! `OpenBytesAs(FormatXLSX)`, with or without `WithSheets`, and records the
//! HTML of the frontend, the open error or the pages, and two rasters of
//! the first page:
//!
//!     OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/omnidoc -run TestRecordXLSXFrontend
//!     OMNIDOC_RECORD_DIR=/abs/dir cargo test --release -p omnidoc --test xlsx -- --nocapture
//!
//! The transcripts must be equal. The rasters are compared by the mean
//! difference of the channels: 3 or less, and 6 or less under 4096 pixels
//! (the bounds of `tests/frontends.rs`).

mod common;

use common::frontend;
use omnidoc::differential::{workbook_html, xls_workbook_html};
use omnidoc::Format;

#[test]
fn xlsx_frontend() {
    frontend("xlsx-frontend.bin", Format::Xlsx, Some(workbook_html));
}

/// The XLS frontend: Go `pkg/omnidoc/portxlsfront_test.go`
/// (`TestRecordXLSFrontend`) records the same transcript.
#[test]
fn xls_frontend() {
    frontend("xls-frontend.bin", Format::Xls, Some(xls_workbook_html));
}
