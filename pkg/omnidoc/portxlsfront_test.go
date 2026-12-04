package omnidoc

// TestRecordXLSFrontend records the XLS frontend for the Rust port
// (rust/crates/omnidoc, tests/xlsx.rs) in the format of
// TestRecordXLSXFrontend. It does nothing unless OMNIDOC_RECORD_DIR is set.

import (
	"os"
	"path/filepath"
	"testing"

	"github.com/nathanstitt/omnidoc/pkg/internal/cfb/cfbtest"
	"github.com/nathanstitt/omnidoc/pkg/xls"
	"github.com/nathanstitt/omnidoc/pkg/xlsx"
)

func xlsFrontCases(t *testing.T) []xlsxFrontCase {
	var cases []xlsxFrontCase
	add := func(name string, data []byte, sheets ...string) {
		cases = append(cases, xlsxFrontCase{name: name, sheets: sheets, data: data})
	}
	files, _ := filepath.Glob("../../testdata/xls/*.xls")
	for _, f := range files {
		data, err := os.ReadFile(f)
		if err != nil {
			t.Fatal(err)
		}
		name := filepath.Base(f)
		add(name, data)
		wb, err := xls.OpenBytes(t.Context(), data)
		if err != nil {
			t.Fatal(err)
		}
		add(name+"/select", data, wb.Sheets[0].Name)
		add(name+"/missing", data, wb.Sheets[0].Name, "No Such Sheet")
	}
	cfbFile := func(name string, data []byte) []byte {
		return cfbtest.Build(false, []cfbtest.Stream{{Path: []string{name}, Data: data}})
	}
	add("crafted/not-cfb", []byte("plain text, not a workbook"))
	add("crafted/empty", nil)
	add("crafted/no-workbook", cfbFile("WordDocument", []byte{1, 2, 3}))
	add("crafted/encrypted-package", cfbFile("EncryptedPackage", []byte{1, 2, 3}))
	add("crafted/biff4", cfbFile("Workbook", []byte{0x09, 0x04, 4, 0, 0, 0, 0x10, 0, 0x0A, 0, 0, 0}))
	add("crafted/cut", cfbFile("Workbook", []byte{0x09, 0x08, 16, 0, 0, 6, 5, 0}))
	return cases
}

func TestRecordXLSFrontend(t *testing.T) {
	dir := os.Getenv("OMNIDOC_RECORD_DIR")
	if dir == "" {
		t.Skip("set OMNIDOC_RECORD_DIR to record the XLS frontend")
	}
	recordFrontend(t, filepath.Join(dir, "xls-frontend.bin"), FormatXLS, xlsFrontCases(t), workbookHTML(func(data []byte) (*xlsx.Workbook, error) {
		return xls.OpenBytes(t.Context(), data)
	}))
}
