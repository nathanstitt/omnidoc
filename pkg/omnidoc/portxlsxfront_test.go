package omnidoc

// Differential cases for the Rust XLSX frontend (rust/crates/omnidoc,
// tests/xlsx.rs). Each case opens a workbook with OpenBytesAs(FormatXLSX),
// with or without WithSheets, and records the HTML of the frontend, the
// open error or the pages, and two rasters of the first page.
//
//	OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/omnidoc -run TestRecordXLSXFrontend

import (
	"archive/zip"
	"bufio"
	"bytes"
	"encoding/binary"
	"errors"
	"fmt"
	"image"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/nathanstitt/omnidoc/pkg/xlsx"
	genxlsx "github.com/nathanstitt/omnidoc/testdata/gen/xlsx"
)

type xlsxFrontCase struct {
	name   string
	sheets []string
	data   []byte
	// goData, if set, is what Go opens in place of data: the same document
	// written so that Go does not meet one of its defects.
	goData []byte
}

func xlsxFrontZip(parts ...[2]string) []byte {
	var buf bytes.Buffer
	zw := zip.NewWriter(&buf)
	stamp := time.Date(2000, 1, 1, 0, 0, 0, 0, time.UTC)
	for _, p := range parts {
		w, err := zw.CreateHeader(&zip.FileHeader{Name: p[0], Method: zip.Deflate, Modified: stamp})
		if err != nil {
			panic(err)
		}
		if _, err := w.Write([]byte(p[1])); err != nil {
			panic(err)
		}
	}
	if err := zw.Close(); err != nil {
		panic(err)
	}
	return buf.Bytes()
}

const xlsxFrontWs = `<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">`

func xlsxFrontCases(t *testing.T) []xlsxFrontCase {
	var cases []xlsxFrontCase
	add := func(name string, data []byte, sheets ...string) {
		cases = append(cases, xlsxFrontCase{name: name, sheets: sheets, data: data})
	}
	for _, pattern := range []string{"../../testdata/xlsx/*.xlsx", "../../testdata/external/xlsx/*.xlsx"} {
		files, _ := filepath.Glob(pattern)
		for _, f := range files {
			data, err := os.ReadFile(f)
			if err != nil {
				t.Fatal(err)
			}
			add(filepath.Base(f), data)
		}
	}
	for _, f := range genxlsx.Core {
		add("core/"+f.Name, f.Bytes())
	}
	multi := genxlsx.Core[4].Bytes()
	wb, err := xlsx.OpenBytes(t.Context(), multi)
	if err != nil {
		t.Fatal(err)
	}
	var names []string
	for _, s := range wb.Sheets {
		names = append(names, s.Name)
	}
	if len(names) < 3 {
		t.Fatalf("multisheet has %d sheets", len(names))
	}
	add("select/one", multi, names[0])
	add("select/reversed", multi, names[2], names[1], names[0])
	add("select/hidden", multi, names[2])
	add("select/twice", multi, names[1], names[1])
	add("select/missing", multi, names[0], "No Such Sheet")
	add("select/quoted-missing", multi, "a\"b\n")
	add("select/empty-name", multi, "")
	add("select/spaced", multi, " "+names[0]+" ")

	styles := `<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">` +
		`<fonts><font/><font><b/><i/></font><font><i/></font></fonts>` +
		`<fills><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"><fgColor rgb="FF00FF00"/></patternFill></fill>` +
		`<fill><patternFill patternType="solid"><fgColor rgb="FFFFCC00"/></patternFill></fill>` +
		`<fill><patternFill patternType="solid"><fgColor indexed="5"/></patternFill></fill>` +
		`<fill><patternFill patternType="solid"><fgColor rgb="12&quot;3"/></patternFill></fill></fills>` +
		`<cellXfs><xf/><xf fontId="1" fillId="2"><alignment horizontal="center"/></xf><xf fontId="2" fillId="3"><alignment horizontal="justify"/></xf>` +
		`<xf fillId="4"><alignment horizontal="right"/></xf><xf fillId="1"><alignment horizontal="left"/></xf></cellXfs></styleSheet>`
	rels := `<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">` +
		`<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/>` +
		`<Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet2.xml"/>` +
		`<Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/></Relationships>`
	book := func(name1, name2, sheet1, sheet2 string) []byte {
		return xlsxFrontZip(
			[2]string{"[Content_Types].xml", `<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"/>`},
			[2]string{"_rels/.rels", `<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>`},
			[2]string{"xl/workbook.xml", `<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets>` +
				`<sheet name="` + name1 + `" r:id="rId1"/><sheet name="` + name2 + `" r:id="rId2"/></sheets></workbook>`},
			[2]string{"xl/_rels/workbook.xml.rels", rels},
			[2]string{"xl/worksheets/sheet1.xml", xlsxFrontWs + sheet1 + `</worksheet>`},
			[2]string{"xl/worksheets/sheet2.xml", xlsxFrontWs + sheet2 + `</worksheet>`},
			[2]string{"xl/styles.xml", styles},
		)
	}
	styled := `<sheetData><row r="1"><c r="A1" s="1" t="inlineStr"><is><t>bold &amp; &lt;i&gt;</t></is></c><c r="B1" s="2"><v>2</v></c><c r="C1" s="3"><v>3</v></c><c r="D1" s="4"><v>4</v></c></row>` +
		`<row r="3"><c r="C3" t="inlineStr"><is><t>"q" 'a'</t></is></c></row></sheetData>`
	merged := `<sheetData><row r="1"><c r="A1"><v>1</v></c><c r="B1"><v>2</v></c><c r="C1"><v>3</v></c></row><row r="2"><c r="A2"><v>4</v></c><c r="D4"><v>5</v></c></row></sheetData>` +
		`<mergeCells><mergeCell ref="A1:B2"/><mergeCell ref="A1:A3"/><mergeCell ref="C1:C1"/><mergeCell ref="D3:E9"/><mergeCell ref="B3:C3"/></mergeCells>`
	add("crafted/styled-merged", book("S &amp; &lt;1&gt;", "M", styled, merged))
	add("crafted/one-sheet-selected", book("S", "M", styled, merged), "M")
	add("crafted/empty-sheets", book("A", "B", `<sheetData/>`, ``))
	add("crafted/same-names", book("X", "X", styled, merged), "X")
	add("crafted/no-sheets", xlsxFrontZip(
		[2]string{"[Content_Types].xml", `<Types/>`},
		[2]string{"xl/workbook.xml", `<workbook><sheets/></workbook>`}))
	add("crafted/not-zip", []byte("PK\x03\x04 not really"))
	add("crafted/empty", nil)
	return cases
}

func TestRecordXLSXFrontend(t *testing.T) {
	dir := os.Getenv("OMNIDOC_RECORD_DIR")
	if dir == "" {
		t.Skip("set OMNIDOC_RECORD_DIR to record the XLSX frontend")
	}
	recordFrontend(t, filepath.Join(dir, "xlsx-frontend.bin"), FormatXLSX, xlsxFrontCases(t), workbookHTML(func(data []byte) (*xlsx.Workbook, error) {
		return xlsx.OpenBytes(t.Context(), data)
	}))
}

// workbookHTML is the HTML of a workbook frontend before the HTML pipeline,
// or false on an error.
func workbookHTML(read func([]byte) (*xlsx.Workbook, error)) func([]byte, []string) (string, bool) {
	return func(data []byte, names []string) (string, bool) {
		wb, err := read(data)
		if err != nil {
			return "", false
		}
		sheets, err := selectSheets(wb, names)
		if err != nil {
			return "", false
		}
		return workbookToHTML(sheets), true
	}
}

// recordFrontend records each case of a frontend: the HTML that htmlOf
// gives (when it gives one), the open error or the pages, and two rasters
// of the first page.
func recordFrontend(t *testing.T, path string, format Format, cases []xlsxFrontCase, htmlOf func(data []byte, sheets []string) (string, bool)) {
	f, err := os.Create(path)
	if err != nil {
		t.Fatal(err)
	}
	w := bufio.NewWriter(f)
	put := func(v any) { _ = binary.Write(w, binary.LittleEndian, v) }
	bytesOut := func(b []byte) { put(uint32(len(b))); _, _ = w.Write(b) }
	put(uint32(len(cases)))
	rasters := 0
	for _, c := range cases {
		bytesOut([]byte(c.name))
		bytesOut([]byte(strings.Join(c.sheets, "\x00")))
		put(uint32(len(c.sheets)))
		bytesOut(c.data)
		var tr strings.Builder
		var opts []OpenOption
		if len(c.sheets) > 0 {
			opts = append(opts, WithSheets(c.sheets...))
		}
		if html, ok := htmlOf(c.data, c.sheets); ok {
			fmt.Fprintf(&tr, "html %q\n", html)
		}
		in := c.data
		if c.goData != nil {
			in = c.goData
		}
		doc, err := OpenBytesAs(format, in, append(opts, WithLogf(func(string, ...any) {}))...)
		var images []*image.RGBA
		if err != nil {
			fmt.Fprintf(&tr, "open: %v (sheet-not-found %t)\n", err, isSheetNotFound(err))
		} else {
			n := doc.PageCount()
			fmt.Fprintf(&tr, "format %q, %d pages\n", doc.Format(), n)
			for i := 0; i < min(n, 2); i++ {
				wpt, hpt, _ := doc.PageSize(i)
				fmt.Fprintf(&tr, "page %d size %g x %g\n", i, wpt, hpt)
			}
			for _, ro := range []RasterOptions{{MaxWidthPx: 160, MaxHeightPx: 160}, {DPI: 20}} {
				img, err := doc.RasterizePage(t.Context(), 0, ro)
				if err != nil {
					fmt.Fprintf(&tr, "raster: %v\n", err)
					continue
				}
				m := toRGBA(img)
				fmt.Fprintf(&tr, "raster %dx%d\n", m.Rect.Dx(), m.Rect.Dy())
				images = append(images, m)
			}
		}
		bytesOut([]byte(tr.String()))
		put(uint32(len(images)))
		for _, m := range images {
			put([2]uint32{uint32(m.Rect.Dx()), uint32(m.Rect.Dy())})
			bytesOut(m.Pix)
			rasters++
		}
	}
	if err := w.Flush(); err != nil {
		t.Fatal(err)
	}
	if err := f.Close(); err != nil {
		t.Fatal(err)
	}
	t.Logf("%s: %d cases, %d rasters", filepath.Base(path), len(cases), rasters)
}

func isSheetNotFound(err error) bool { return errors.Is(err, ErrSheetNotFound) }
