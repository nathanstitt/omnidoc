package xls

import (
	"context"
	"errors"
	"testing"
	"time"

	"github.com/nathanstitt/omnidoc/pkg/internal/cfb/cfbtest"
	"github.com/nathanstitt/omnidoc/pkg/xlsx"
)

func open(t *testing.T, data []byte) *xlsx.Workbook {
	t.Helper()
	wb, err := OpenBytes(context.Background(), data)
	if err != nil {
		t.Fatalf("OpenBytes: %v", err)
	}
	return wb
}

func cellAt(t *testing.T, wb *xlsx.Workbook, row, col int) xlsx.Cell {
	t.Helper()
	cells := wb.Sheets[0].Cells
	if row >= len(cells) || col >= len(cells[row]) {
		t.Fatalf("cell (%d,%d) outside the %d-row grid", row, col, len(cells))
	}
	return cells[row][col]
}

func TestNumericCells(t *testing.T) {
	rk := func(v uint32) []byte { return u32(v) }
	minus7 := int32(-7)
	wb := open(t, oneSheet(nil,
		rec(recNumber, cellHdr(0, 0, 15), f64(3.25)),
		rec(recRK, cellHdr(0, 1, 15), rk(uint32(minus7)<<2|0x02)),  // integer -7
		rec(recRK, cellHdr(0, 2, 15), rk(uint32(1234)<<2|0x03)),    // 12.34
		rec(recRK, cellHdr(0, 3, 15), rk(uint32(0x3FF80000))),      // 1.5 (high bits of the double)
		rec(recRK, cellHdr(0, 4, 15), rk(uint32(0x405EC000)|0x01)), // 123/100
		rec(recMulRK, u16(1, 0), u16(15), rk(1<<2|2), u16(15), rk(2<<2|2), u16(15), rk(3<<2|2), u16(2)),
	))
	want := map[[2]int]struct {
		f    float64
		text string
	}{
		{0, 0}: {3.25, "3.25"}, {0, 1}: {-7, "-7"}, {0, 2}: {12.34, "12.34"},
		{0, 3}: {1.5, "1.5"}, {0, 4}: {1.23, "1.23"},
		{1, 0}: {1, "1"}, {1, 1}: {2, "2"}, {1, 2}: {3, "3"},
	}
	for at, w := range want {
		c := cellAt(t, wb, at[0], at[1])
		if c.Value.Kind != xlsx.KindNumber || c.Value.F != w.f || c.Text != w.text {
			t.Errorf("cell %v = %+v %q, want number %v %q", at, c.Value, c.Text, w.f, w.text)
		}
	}
	if got := cellAt(t, wb, 1, 3); got.Value.Kind != xlsx.KindEmpty || got.Style == nil {
		t.Errorf("padding cell = %+v", got)
	}
}

func TestStringCells(t *testing.T) {
	sst := rec(recSST, u32(3), u32(3), ustr("alpha"), ustr("βeta"), ustr(""))
	wb := open(t, oneSheet([][]byte{sst},
		rec(recLabelSST, cellHdr(0, 0, 15), u32(0)),
		rec(recLabelSST, cellHdr(0, 1, 15), u32(1)),
		rec(recLabelSST, cellHdr(0, 2, 15), u32(99)), // out of range: empty text
		rec(recLabel, cellHdr(1, 0, 15), ustr("label ☃")),
		rec(recRString, cellHdr(1, 1, 15), ustr("rich"), u16(1), u16(0, 0)),
	))
	for _, tc := range []struct {
		row, col int
		want     string
	}{{0, 0, "alpha"}, {0, 1, "βeta"}, {0, 2, ""}, {1, 0, "label ☃"}, {1, 1, "rich"}} {
		c := cellAt(t, wb, tc.row, tc.col)
		if c.Value.Kind != xlsx.KindString || c.Value.S != tc.want || c.Text != tc.want {
			t.Errorf("cell (%d,%d) = %+v %q, want %q", tc.row, tc.col, c.Value, c.Text, tc.want)
		}
	}
}

// TestSSTContinue splits the shared string table across CONTINUE records:
// inside a compressed run that goes on as UTF-16, inside a rich-text run
// list, and inside a phonetic block, and between two strings.
func TestSSTContinue(t *testing.T) {
	// String 0: "Hello Wörld€" — 6 compressed chars, then a CONTINUE whose
	// flags byte switches to UTF-16 for the rest.
	// String 1: rich text with 2 runs (8 bytes), split inside the runs.
	// String 2: phonetic block of 6 bytes, split inside it.
	// String 3: starts in a new CONTINUE.
	part1 := append(u32(4), u32(4)...)
	part1 = append(part1, u16(12)...)
	part1 = append(part1, 0x00)
	part1 = append(part1, "Hello "...)
	part2 := []byte{0x01}
	for _, r := range "Wörld€" {
		part2 = append(part2, u16(int(r))...)
	}
	part2 = append(part2, u16(4)...)  // string 1 count
	part2 = append(part2, 0x08)       // rich
	part2 = append(part2, u16(2)...)  // 2 runs
	part2 = append(part2, "rich"...)  // compressed
	part2 = append(part2, 1, 0, 0, 0) // first run
	part3 := []byte{2, 0, 1, 0}       // second run (no flags byte: not character data)
	part3 = append(part3, u16(3)...)  // string 2 count
	part3 = append(part3, 0x04)       // phonetic
	part3 = append(part3, u32(6)...)
	part3 = append(part3, "pho"...)
	part3 = append(part3, 1, 2, 3)
	part4 := []byte{4, 5, 6}
	part5 := append(u16(4), 0x00)
	part5 = append(part5, "last"...)
	sst := append(rec(recSST, part1), rec(recContinue, part2)...)
	sst = append(sst, rec(recContinue, part3)...)
	sst = append(sst, rec(recContinue, part4)...)
	sst = append(sst, rec(recContinue, part5)...)
	wb := open(t, oneSheet([][]byte{sst},
		rec(recLabelSST, cellHdr(0, 0, 15), u32(0)),
		rec(recLabelSST, cellHdr(0, 1, 15), u32(1)),
		rec(recLabelSST, cellHdr(0, 2, 15), u32(2)),
		rec(recLabelSST, cellHdr(0, 3, 15), u32(3)),
	))
	for i, want := range []string{"Hello Wörld€", "rich", "pho", "last"} {
		if got := cellAt(t, wb, 0, i).Text; got != want {
			t.Errorf("SST[%d] = %q, want %q", i, got, want)
		}
	}
}

func TestBoolErrAndFormulaCells(t *testing.T) {
	special := func(kind, val byte) []byte { return []byte{kind, 0, val, 0, 0, 0, 0xFF, 0xFF} }
	tail := append(u16(0), append(u32(0), u16(0)...)...) // grbit, chn, cce = 0
	wb := open(t, oneSheet(nil,
		rec(recBoolErr, cellHdr(0, 0, 15), []byte{1, 0}),
		rec(recBoolErr, cellHdr(0, 1, 15), []byte{0x07, 1}),
		rec(recFormula, cellHdr(1, 0, 15), f64(42.5), tail),
		rec(recFormula, cellHdr(1, 1, 15), special(0, 0), tail),
		rec(recString, ustr("from STRING")),
		rec(recFormula, cellHdr(1, 2, 15), special(1, 1), tail),
		rec(recFormula, cellHdr(1, 3, 15), special(2, 0x2A), tail),
		rec(recFormula, cellHdr(1, 4, 15), special(3, 0), tail),
		// A STRING with no FORMULA before it is ignored.
		rec(recNumber, cellHdr(2, 0, 15), f64(1)),
		rec(recString, ustr("stray")),
	))
	check := func(row, col int, kind xlsx.Kind, text string) {
		t.Helper()
		c := cellAt(t, wb, row, col)
		if c.Value.Kind != kind || c.Text != text {
			t.Errorf("cell (%d,%d) = kind %d %q, want kind %d %q", row, col, c.Value.Kind, c.Text, kind, text)
		}
		if c.Formula != "" {
			t.Errorf("cell (%d,%d) Formula = %q; formula text is not decoded", row, col, c.Formula)
		}
	}
	check(0, 0, xlsx.KindBool, "TRUE")
	check(0, 1, xlsx.KindError, "#DIV/0!")
	check(1, 0, xlsx.KindNumber, "42.5")
	check(1, 1, xlsx.KindString, "from STRING")
	check(1, 2, xlsx.KindBool, "TRUE")
	check(1, 3, xlsx.KindError, "#N/A")
	check(1, 4, xlsx.KindString, "")
	check(2, 0, xlsx.KindNumber, "1")
}

func TestBlankCells(t *testing.T) {
	wb := open(t, oneSheet(nil,
		rec(recBlank, cellHdr(0, 2, 15)),
		rec(recMulBlank, u16(3, 0), u16(15, 15, 15), u16(2)),
	))
	s := wb.Sheets[0]
	if len(s.Cells) != 4 || len(s.Cells[0]) != 3 {
		t.Fatalf("grid = %d×%d, want 4×3 (blank cells extend the used range)", len(s.Cells), len(s.Cells[0]))
	}
	for _, row := range s.Cells {
		for _, c := range row {
			if c.Value.Kind != xlsx.KindEmpty || c.Text != "" || c.Style == nil {
				t.Errorf("blank cell = %+v", c)
			}
		}
	}
}

func TestNumberFormats(t *testing.T) {
	g := [][]byte{
		rec(recFormat, u16(164), ustr("yyyy-mm-dd")),
		rec(recFormat, u16(165), ustr("#,##0.00")),
		xfRec8(xfSpec{numFmt: 14}),  // XF 16: builtin date
		xfRec8(xfSpec{numFmt: 164}), // XF 17: custom date
		xfRec8(xfSpec{numFmt: 10}),  // XF 18: 0.00%
		xfRec8(xfSpec{numFmt: 165}), // XF 19: custom number
		xfRec8(xfSpec{numFmt: 22}),  // XF 20: date-time
		xfRec8(xfSpec{numFmt: 21}),  // XF 21: time
	}
	wb := open(t, oneSheet(g,
		rec(recNumber, cellHdr(0, 0, 16), f64(45000)),
		rec(recNumber, cellHdr(0, 1, 17), f64(45000)),
		rec(recNumber, cellHdr(0, 2, 18), f64(0.125)),
		rec(recNumber, cellHdr(0, 3, 19), f64(1234.5)),
		rec(recNumber, cellHdr(0, 4, 20), f64(45000.5)),
		rec(recNumber, cellHdr(0, 5, 21), f64(0.75)),
	))
	date := time.Date(2023, 3, 15, 0, 0, 0, 0, time.UTC)
	for col, w := range []struct {
		kind xlsx.Kind
		text string
		code string
	}{
		{xlsx.KindDate, "2023-03-15", "mm-dd-yy"},
		{xlsx.KindDate, "2023-03-15", "yyyy-mm-dd"},
		{xlsx.KindNumber, "12.5%", "0.00%"},
		// The shared formatter renders codes it does not model as General,
		// the same as pkg/xlsx.
		{xlsx.KindNumber, "1234.5", "#,##0.00"},
		{xlsx.KindDate, "2023-03-15 12:00", "m/d/yy h:mm"},
		{xlsx.KindDate, "18:00:00", "h:mm:ss"},
	} {
		c := cellAt(t, wb, 0, col)
		if c.Value.Kind != w.kind || c.Text != w.text || c.Style.NumFmt != w.code {
			t.Errorf("col %d = kind %d %q fmt %q, want kind %d %q fmt %q", col, c.Value.Kind, c.Text, c.Style.NumFmt, w.kind, w.text, w.code)
		}
	}
	if got := cellAt(t, wb, 0, 0).Value.T; !got.Equal(date) {
		t.Errorf("date T = %v, want %v", got, date)
	}
}

func TestDate1904(t *testing.T) {
	g := [][]byte{rec(recDateMode, u16(1)), xfRec8(xfSpec{numFmt: 14})}
	wb := open(t, oneSheet(g, rec(recNumber, cellHdr(0, 0, 16), f64(1))))
	if !wb.Date1904 {
		t.Fatal("Date1904 not set")
	}
	c := cellAt(t, wb, 0, 0)
	if c.Text != "1904-01-02" || !c.Value.T.Equal(time.Date(1904, 1, 2, 0, 0, 0, 0, time.UTC)) {
		t.Errorf("1904 serial 1 = %q %v", c.Text, c.Value.T)
	}
}

func TestSheetFacts(t *testing.T) {
	rowRec := func(r, twips, flags, xf int) []byte {
		return rec(recRow, u16(r, 0, 4, twips, 0, 0, flags|0x0100, xf))
	}
	g := [][]byte{xfRec8(xfSpec{pattern: 1, fore: 10})} // XF 16: red fill
	wb := open(t, oneSheet(g,
		rec(recDefColWidth, u16(10)),
		rec(recDefRowHeight, u16(0, 300)),
		rec(recColInfo, u16(1, 2, 20*256, 15, 0x01, 0)),
		rec(recColInfo, u16(4, 4, 5*256, 16, 0, 0)),
		rowRec(0, 400, 0x40, 0),
		rowRec(2, 255, 0x20, 0),
		rowRec(3, 255, 0x80, 16),
		rec(recNumber, cellHdr(3, 5, 15), f64(1)),
		rec(recWindow2, u16(0x0008|0x0004)), // frozen, gridlines off
		rec(recPane, u16(1, 2, 2, 1, 0)),
		rec(recMergedCells, u16(2), u16(0, 1, 0, 2), u16(5, 5, 0, 0)),
		rec(recSheetExt, u16(recSheetExt, 0), make([]byte, 8), u32(20), u32(10)), // tab colour: red
	))
	s := wb.Sheets[0]
	if s.ColWidths[1] != 20 || s.ColWidths[2] != 20 || s.ColWidths[4] != 5 || !s.HiddenCols[1] || !s.HiddenCols[2] || s.HiddenCols[4] {
		t.Errorf("ColWidths = %v, HiddenCols = %v", s.ColWidths, s.HiddenCols)
	}
	if s.RowHeights[0] != 20 || !s.HiddenRows[2] || s.HiddenRows[0] {
		t.Errorf("RowHeights = %v, HiddenRows = %v", s.RowHeights, s.HiddenRows)
	}
	if s.DefaultRowHeight != 15 {
		t.Errorf("DefaultRowHeight = %v", s.DefaultRowHeight)
	}
	if want := xlsx.DefaultColWidthFor(10, wb.DefaultFont); s.DefaultColWidth != want {
		t.Errorf("DefaultColWidth = %v, want %v", s.DefaultColWidth, want)
	}
	if s.TabColorRGB != "FF0000" {
		t.Errorf("TabColorRGB = %q", s.TabColorRGB)
	}
	if s.FrozenCols != 1 || s.FrozenRows != 2 || !s.HideGridLines {
		t.Errorf("frozen = %d,%d hide grid = %v", s.FrozenRows, s.FrozenCols, s.HideGridLines)
	}
	if len(s.Merges) != 1 || s.Merges[0] != (xlsx.Merge{Row: 0, Col: 0, RowSpan: 2, ColSpan: 3}) {
		t.Errorf("Merges = %v (a one-cell range is dropped)", s.Merges)
	}
	// Row 3 has a row format (red fill): its padding cells show it. Column
	// 4 has a column format: its padding cells in other rows show that.
	if st := s.Cells[3][0].Style; st.Fill.Fg.RGB != "FF0000" || s.RowStyles[3] != st {
		t.Errorf("row-styled padding cell fill = %+v", st.Fill)
	}
	if st := s.Cells[0][4].Style; st.Fill.Fg.RGB != "FF0000" {
		t.Errorf("column-styled padding cell fill = %+v", st.Fill)
	}
	if st := s.Cells[0][0].Style; st.Fill.Pattern != "" {
		t.Errorf("default padding cell fill = %+v", st.Fill)
	}
}

func TestStandardWidthWins(t *testing.T) {
	wb := open(t, oneSheet(nil, rec(recDefColWidth, u16(10)), rec(recStdWidth, u16(3000))))
	if got := wb.Sheets[0].DefaultColWidth; got != 3000.0/256 {
		t.Errorf("DefaultColWidth = %v, want STANDARDWIDTH 3000/256", got)
	}
}

func TestStyles(t *testing.T) {
	g := [][]byte{
		fontRec("Arial", 200, false, false, 0x7FFF, 0), // font 1
		fontRec("Arial", 200, false, false, 0x7FFF, 0), // font 2
		fontRec("Arial", 200, false, false, 0x7FFF, 0), // font 3
		fontRec("Courier New", 280, true, true, 12, 1), // font 5 (index 4 does not exist)
		rec(recPalette, u16(2), []byte{0x12, 0x34, 0x56, 0}, []byte{0xAB, 0xCD, 0xEF, 0}),
		xfRec8(xfSpec{font: 5, halign: 2, valign: 1, wrap: true, pattern: 1, fore: 9, borderLeft: 2, borderColor: 8, unlocked: true}),
	}
	wb := open(t, oneSheet(g, rec(recNumber, cellHdr(0, 0, 16), f64(1))))
	st := cellAt(t, wb, 0, 0).Style
	f := st.Font
	if f.Name != "Courier New" || f.Size != 14 || !f.Bold || !f.Italic || f.Underline != "single" || f.Color.RGB != "0000FF" {
		t.Errorf("Font = %+v", f)
	}
	if st.Alignment.Horizontal != "center" || st.Alignment.Vertical != "center" || !st.Alignment.WrapText {
		t.Errorf("Alignment = %+v", st.Alignment)
	}
	if st.Fill.Pattern != "solid" || st.Fill.Fg.RGB != "ABCDEF" {
		t.Errorf("Fill = %+v (palette entry 9 replaced)", st.Fill)
	}
	if st.Border.Left.Style != "medium" || st.Border.Left.Color.RGB != "123456" {
		t.Errorf("Border.Left = %+v", st.Border.Left)
	}
	if st.Protection == nil || st.Protection.Locked {
		t.Errorf("Protection = %+v", st.Protection)
	}
	if wb.DefaultFont.Name != "Arial" || wb.DefaultFont.Size != 10 || !wb.DefaultFont.Color.Auto {
		t.Errorf("DefaultFont = %+v", wb.DefaultFont)
	}
}

func TestSheetList(t *testing.T) {
	g := defaultStyles()
	stream := biff8Stream(g, []tsheet{
		{name: "Visible", records: [][]byte{rec(recNumber, cellHdr(0, 0, 15), f64(1))}},
		{name: "Hidden", state: 1},
		{name: "Very", state: 2},
		{name: "Chart", kind: sheetKindChart, records: [][]byte{rec(recNumber, cellHdr(0, 0, 15), f64(1))}},
		{name: "Module1", kind: sheetKindVBA},
		{name: "Ünïcode ☃"},
	})
	wb := open(t, xlsFile(stream))
	var names []string
	for _, s := range wb.Sheets {
		names = append(names, s.Name)
	}
	if len(wb.Sheets) != 5 {
		t.Fatalf("sheets = %q, want 5 (the VBA module is not a sheet)", names)
	}
	if wb.Sheets[0].Visibility != xlsx.SheetVisible || wb.Sheets[1].Visibility != xlsx.SheetHidden || wb.Sheets[2].Visibility != xlsx.SheetVeryHidden {
		t.Errorf("visibility = %d %d %d", wb.Sheets[0].Visibility, wb.Sheets[1].Visibility, wb.Sheets[2].Visibility)
	}
	if wb.Sheets[3].Cells != nil {
		t.Error("a chart sheet has cells")
	}
	if wb.Sheets[4].Name != "Ünïcode ☃" {
		t.Errorf("name = %q", wb.Sheets[4].Name)
	}
	if len(wb.Sheets[0].Cells) != 1 || wb.Sheets[1].DefaultColWidth == 0 {
		t.Errorf("sheet 0 cells = %v, sheet 1 default width = %v", wb.Sheets[0].Cells, wb.Sheets[1].DefaultColWidth)
	}
}

// TestEmbeddedSubstream skips a chart substream (BOF … EOF) inside a
// worksheet: its records are not cells of the sheet.
func TestEmbeddedSubstream(t *testing.T) {
	wb := open(t, oneSheet(nil,
		rec(recNumber, cellHdr(0, 0, 15), f64(1)),
		bof(0x0600, bofChart),
		rec(recNumber, cellHdr(9, 9, 15), f64(2)),
		eof(),
		rec(recNumber, cellHdr(0, 1, 15), f64(3)),
	))
	s := wb.Sheets[0]
	if len(s.Cells) != 1 || len(s.Cells[0]) != 2 || s.Cells[0][1].Text != "3" {
		t.Errorf("grid = %v", s.Cells)
	}
}

func TestBIFF5(t *testing.T) {
	// Windows-1251: 0xCF 0xF0 0xE8 = "При".
	cp := rec(recCodePage, u16(1251))
	font := rec(recFont, u16(200, 0, 0x7FFF, 400, 0), []byte{0, 0, 0, 0}, []byte{5}, []byte("Arial"))
	xf5 := func(numFmt int) []byte { return rec(recXF, u16(0, numFmt, 1, 0x20), u32(0), u32(0)) }
	g := [][]byte{cp, font, rec(recFormat4, u16(164), []byte{10}, []byte("yyyy-mm-dd"))}
	for i := 0; i < 16; i++ {
		g = append(g, xf5(0))
	}
	g = append(g, xf5(164))
	name := func(s string) []byte { return append([]byte{byte(len(s))}, s...) }
	stream := biffStream(0x0500, g, []tsheet{{name: "\xcf\xf0\xe8", records: [][]byte{
		rec(recLabel, cellHdr(0, 0, 15), u16(3), []byte{0xCF, 0xF0, 0xE8}),
		rec(recNumber, cellHdr(0, 1, 16), f64(45000)),
		rec(recFormula, cellHdr(0, 2, 15), []byte{0, 0, 0, 0, 0, 0, 0xFF, 0xFF}, u16(0), u32(0), u16(0)),
		rec(recString, u16(2), []byte("ok")),
	}}}, name)
	data := cfbtest.Build(false, []cfbtest.Stream{{Path: []string{"Book"}, Data: stream}})
	wb := open(t, data)
	if wb.Sheets[0].Name != "При" {
		t.Errorf("sheet name = %q", wb.Sheets[0].Name)
	}
	if c := cellAt(t, wb, 0, 0); c.Text != "При" {
		t.Errorf("LABEL = %q", c.Text)
	}
	if c := cellAt(t, wb, 0, 1); c.Value.Kind != xlsx.KindDate || c.Text != "2023-03-15" {
		t.Errorf("date = %+v %q", c.Value, c.Text)
	}
	if c := cellAt(t, wb, 0, 2); c.Text != "ok" {
		t.Errorf("formula string = %q", c.Text)
	}
	if !IsXLS(data) {
		t.Error("IsXLS is false for a Book stream")
	}
}

func TestErrors(t *testing.T) {
	cases := []struct {
		name string
		data []byte
		want error
	}{
		{"not CFB", []byte("PK\x03\x04 not a compound file"), ErrNotXLS},
		{"empty", nil, ErrNotXLS},
		{"Word document", cfbtest.Build(false, []cfbtest.Stream{{Path: []string{"WordDocument"}, Data: make([]byte, 100)}}), ErrNotXLS},
		{"encrypted OOXML", cfbtest.Build(false, []cfbtest.Stream{{Path: []string{"EncryptedPackage"}, Data: make([]byte, 100)}}), ErrNotXLS},
		{"FILEPASS", xlsFile(biff8Stream([][]byte{rec(recFilePass, u16(1), make([]byte, 52))}, nil)), ErrEncrypted},
		{"BIFF4", xlsFile(rec(recBOF4, u16(0, 0x0100), u16(0))), ErrUnsupportedVersion},
		{"BIFF2", xlsFile(rec(recBOF2, u16(2, 0x10))), ErrUnsupportedVersion},
		{"unknown BOF version", xlsFile(rec(recBOF, u16(0x0400, bofGlobals), make([]byte, 12))), ErrUnsupportedVersion},
		{"no BOF", xlsFile(rec(recNumber, make([]byte, 14))), ErrCorrupt},
		{"truncated record", xlsFile(append(bof(0x0600, bofGlobals), 0x31, 0x00, 0xFF, 0x00, 1, 2)), ErrCorrupt},
		{"no globals EOF", xlsFile(bof(0x0600, bofGlobals)), ErrCorrupt},
		{"sheet offset outside the stream", xlsFile(append(append(bof(0x0600, bofGlobals), rec(recBoundSheet, u32(99999), []byte{0, 0}, sustr("S"))...), eof()...)), ErrCorrupt},
		{"sheet offset not at BOF", xlsFile(append(append(bof(0x0600, bofGlobals), rec(recBoundSheet, u32(4), []byte{0, 0}, sustr("S"))...), eof()...)), ErrCorrupt},
		{"grid too large", oneSheet(nil, rec(recNumber, cellHdr(65535, 255, 15), f64(1))), ErrTooLarge},
		{"broken container", func() []byte {
			d := xlsFile(biff8Stream(nil, nil))
			return d[:600]
		}(), ErrCorrupt},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			_, err := OpenBytes(context.Background(), tc.data)
			if !errors.Is(err, tc.want) {
				t.Fatalf("err = %v, want %v", err, tc.want)
			}
		})
	}
}

func TestCancelledContext(t *testing.T) {
	ctx, cancel := context.WithCancel(context.Background())
	cancel()
	if _, err := OpenBytes(ctx, oneSheet(nil)); !errors.Is(err, context.Canceled) {
		t.Errorf("err = %v, want context.Canceled", err)
	}
}

func TestIsXLS(t *testing.T) {
	if !IsXLS(oneSheet(nil)) {
		t.Error("IsXLS is false for a workbook")
	}
	if IsXLS(cfbtest.Build(false, []cfbtest.Stream{{Path: []string{"WordDocument"}, Data: []byte("x")}})) {
		t.Error("IsXLS is true for a Word document")
	}
	if IsXLS([]byte("plain")) {
		t.Error("IsXLS is true for text")
	}
}
