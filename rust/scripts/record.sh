#!/bin/sh
# Records the Go results that the differential tests of the Rust port
# replay. CI runs it; run it locally before `cargo test` with the same
# directory:
#
#   rust/scripts/record.sh /abs/dir
#   OMNIDOC_RECORD_DIR=/abs/dir cargo test --all -- --nocapture
#
# The Device calls go to <dir>/odr (raster-bench reads that directory). The
# HTML showcase is left out of them: its gradient pages are 4 GB of sampled
# shader grids. Set OMNIDOC_RECORD_ONLY to change the prefixes.
set -eu
dir=${1:?usage: record.sh /abs/dir}
case $dir in /*) ;; *) echo "record.sh: the directory must be absolute" >&2; exit 2 ;; esac
cd "$(dirname "$0")/../.."
mkdir -p "$dir/odr"
export OMNIDOC_RECORD_DIR="$dir"
run() { go test "$1" -run "$2" -count=1; }
run ./pkg/internal/filter 'TestRecordFilterCases'
run ./pkg/internal/function 'TestRecordFunctionCases'
run ./pkg/internal/font 'TestRecord(FontPrograms|PDFFonts|DamagedFontPrograms|Faces)'
run ./pkg/pdf 'TestRecordPDFCases'
run ./pkg/internal/html 'TestRecordCSS'
run ./pkg/internal/layout/inline 'TestRecordInline'
run ./pkg/internal/layout/css 'TestRecord(BoxTrees|Layouts|PagedLayouts|Images)'
run ./pkg/internal/svg 'TestRecord(Styles|Scenes)'
run ./pkg/heif 'TestRecordHEIF'
run ./pkg/internal/cfb 'TestRecordCFB'
run ./pkg/omnidoc 'TestRecordZip'
run ./pkg/omnidoc 'TestRecordDetect'
run ./pkg/omnidoc 'TestRecordDocument'
run ./pkg/omnidoc 'TestRecordFrontends'
run ./pkg/omnidoc 'TestRecordImageConfig'
run ./pkg/omnidoc 'TestRecordMarkdown'
run ./pkg/xlsx 'TestRecordXLSX(Edit)?$'
run ./pkg/omnidoc 'TestRecordXLSXFrontend'
# After TestRecordPagedLayouts: it reads html-docs.bin.
run ./pkg/omnidoc 'TestRecordPaintOps'
run ./pkg/omnidoc 'TestRecordContentOps'
OMNIDOC_RECORD_DIR="$dir/odr" OMNIDOC_RECORD_ONLY="${OMNIDOC_RECORD_ONLY:-core-,pdf-,docx-,svg-,svgx-}" \
  run ./pkg/omnidoc 'TestRecordDeviceOps'
