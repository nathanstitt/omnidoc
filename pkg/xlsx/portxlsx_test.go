package xlsx

// TestRecordXLSX records the reader for the Rust port (rust/crates/xlsx,
// tests/reader.rs): for each input workbook, a transcript of every field
// of the parsed Workbook (or the error), and the results of the helper
// functions on a list of arguments. It does nothing unless
// OMNIDOC_RECORD_DIR is set.

import (
	"archive/zip"
	"bytes"
	"context"
	"encoding/binary"
	"encoding/hex"
	"fmt"
	"math"
	"os"
	"path/filepath"
	"sort"
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/nathanstitt/omnidoc/pkg/internal/numfmt"
	genxlsx "github.com/nathanstitt/omnidoc/testdata/gen/xlsx"
)

func portHex(s string) string { return "x" + hex.EncodeToString([]byte(s)) }

func portF(f float64) string { return fmt.Sprintf("%016x", math.Float64bits(f)) }

func portIntPtr(p *int) string {
	if p == nil {
		return "-"
	}
	return strconv.Itoa(*p)
}

func portFloatPtr(p *float64) string {
	if p == nil {
		return "-"
	}
	return portF(*p)
}

func portColor(c Color) string {
	return fmt.Sprintf("%s,%s,%s,%s,%t", portHex(c.RGB), portIntPtr(c.Indexed), portIntPtr(c.Theme), portF(c.Tint), c.Auto)
}

func portFont(f Font) string {
	return fmt.Sprintf("b%t i%t s%t u%s z%s n%s c%s", f.Bold, f.Italic, f.Strike, portHex(f.Underline), portF(f.Size), portHex(f.Name), portColor(f.Color))
}

func portEdge(e Edge) string { return portHex(e.Style) + "/" + portColor(e.Color) }

func portStyle(s *Style) string {
	a := s.Alignment
	bd := s.Border
	prot := "-"
	if s.Protection != nil {
		prot = fmt.Sprintf("%t,%t", s.Protection.Locked, s.Protection.Hidden)
	}
	return fmt.Sprintf("font[%s] fill[%s %s %s] align[%s %s %t %d %d %t] border[%s %s %s %s %s %t %t] nf[%d %s] prot[%s]",
		portFont(s.Font), portHex(s.Fill.Pattern), portColor(s.Fill.Fg), portColor(s.Fill.Bg),
		portHex(a.Horizontal), portHex(a.Vertical), a.WrapText, a.Indent, a.TextRotation, a.ShrinkToFit,
		portEdge(bd.Top), portEdge(bd.Right), portEdge(bd.Bottom), portEdge(bd.Left), portEdge(bd.Diagonal), bd.DiagonalUp, bd.DiagonalDown,
		s.NumFmtID, portHex(s.NumFmt), prot)
}

func portValue(v Value) string {
	switch v.Kind {
	case KindEmpty:
		return "E"
	case KindString:
		return "S:" + portHex(v.S)
	case KindNumber:
		return "N:" + portF(v.F)
	case KindBool:
		return fmt.Sprintf("B:%t", v.B)
	case KindDate:
		return fmt.Sprintf("D:%s:%d:%s", portF(v.F), v.T.Unix(), portHex(v.T.Format("2006-01-02 15:04:05")))
	case KindError:
		return "X:" + portHex(v.S)
	}
	return "?"
}

func portSortedInts[V any](m map[int]V) []int {
	var keys []int
	for k := range m {
		keys = append(keys, k)
	}
	sort.Ints(keys)
	return keys
}

// portDump is the transcript; tests/reader.rs writes the same one.
func portDump(wb *Workbook, err error) string {
	if err != nil {
		return "error " + portHex(err.Error()) + "\n"
	}
	var b strings.Builder
	index := map[string]int{}
	var table []string
	sid := func(s *Style) string {
		if s == nil {
			return "-"
		}
		k := portStyle(s)
		i, ok := index[k]
		if !ok {
			i = len(table)
			index[k] = i
			table = append(table, k)
		}
		return "S" + strconv.Itoa(i)
	}
	fmt.Fprintf(&b, "wb d1904=%t font=%s\n", wb.Date1904, portFont(wb.DefaultFont))
	for _, dn := range wb.DefinedNames {
		fmt.Fprintf(&b, "name %s %s %s %t\n", portHex(dn.Name), portHex(dn.RefersTo), portIntPtr(dn.LocalSheet), dn.Hidden)
	}
	for _, s := range wb.Sheets {
		fmt.Fprintf(&b, "sheet %s vis=%d rows=%d tab=%s frozen=%d,%d grid=%t drh=%s dcw=%s\n",
			portHex(s.Name), s.Visibility, len(s.Cells), portHex(s.TabColorRGB), s.FrozenRows, s.FrozenCols,
			s.HideGridLines, portF(s.DefaultRowHeight), portF(s.DefaultColWidth))
		for r, row := range s.Cells {
			if len(row) == 0 {
				continue
			}
			fmt.Fprintf(&b, "row %d cols=%d\n", r, len(row))
			for c, cell := range row {
				fmt.Fprintf(&b, "c %d,%d %s %s %s %d %s\n", r, c, portHex(cell.Text), portValue(cell.Value), portHex(cell.Formula), cell.StyleID, sid(cell.Style))
			}
		}
		for _, m := range s.Merges {
			fmt.Fprintf(&b, "merge %d %d %d %d\n", m.Row, m.Col, m.RowSpan, m.ColSpan)
		}
		for _, k := range portSortedInts(s.RowHeights) {
			fmt.Fprintf(&b, "rowh %d %s\n", k, portF(s.RowHeights[k]))
		}
		for _, k := range portSortedInts(s.RowStyles) {
			fmt.Fprintf(&b, "rows %d %s\n", k, sid(s.RowStyles[k]))
		}
		for _, k := range portSortedInts(s.ColWidths) {
			fmt.Fprintf(&b, "colw %d %s\n", k, portF(s.ColWidths[k]))
		}
		for _, k := range portSortedInts(s.HiddenRows) {
			fmt.Fprintf(&b, "hrow %d\n", k)
		}
		for _, k := range portSortedInts(s.HiddenCols) {
			fmt.Fprintf(&b, "hcol %d\n", k)
		}
		for _, cf := range s.CondFmts {
			var ranges []string
			for _, r := range cf.Ranges {
				ranges = append(ranges, portHex(r))
			}
			fmt.Fprintf(&b, "cf %s\n", strings.Join(ranges, ","))
			for _, r := range cf.Rules {
				var fs []string
				for _, f := range r.Formulas {
					fs = append(fs, portHex(f))
				}
				fmt.Fprintf(&b, "rule %s %s %s %d %t %s [%s] %s\n", portHex(r.Type), portHex(r.Operator), portHex(r.Text), r.Priority, r.StopIfTrue, sid(r.Style), strings.Join(fs, ","), portHex(string(r.Raw)))
			}
		}
		if af := s.AutoFilter; af != nil {
			fmt.Fprintf(&b, "af %s\n", portHex(af.Ref))
			for _, e := range af.Extra {
				fmt.Fprintf(&b, "afx %s\n", portHex(string(e)))
			}
			for _, fc := range af.Columns {
				var vals []string
				for _, v := range fc.Values {
					vals = append(vals, portHex(v))
				}
				fmt.Fprintf(&b, "fc %d %t [%s] %t %s\n", fc.ColID, fc.HiddenButton, strings.Join(vals, ","), fc.Blank, portHex(string(fc.Raw)))
				for _, g := range fc.DateGroups {
					fmt.Fprintf(&b, "dg %d %d %d %d %d %d %s\n", g.Year, g.Month, g.Day, g.Hour, g.Minute, g.Second, portHex(g.Grouping))
				}
				if c := fc.Custom; c != nil {
					fmt.Fprintf(&b, "custom %t", c.And)
					for _, f := range c.Filters {
						fmt.Fprintf(&b, " %s=%s", portHex(f.Operator), portHex(f.Val))
					}
					b.WriteString("\n")
				}
				if t := fc.Top10; t != nil {
					fmt.Fprintf(&b, "top10 %t %t %s %s\n", t.Bottom, t.Percent, portF(t.Val), portFloatPtr(t.FilterVal))
				}
				if d := fc.Dynamic; d != nil {
					fmt.Fprintf(&b, "dyn %s %s %s\n", portHex(d.Type), portFloatPtr(d.Val), portFloatPtr(d.MaxVal))
				}
				if c := fc.Color; c != nil {
					fmt.Fprintf(&b, "color %t %s\n", c.FontColor, sid(c.Style))
				}
				if ic := fc.Icon; ic != nil {
					fmt.Fprintf(&b, "icon %s %s\n", portHex(ic.IconSet), portIntPtr(ic.IconID))
				}
			}
		}
		for _, h := range s.Hyperlinks {
			fmt.Fprintf(&b, "hl %s %s %s %s %s\n", portHex(h.Ref), portHex(h.URL), portHex(h.Location), portHex(h.Display), portHex(h.Tooltip))
		}
		for _, c := range s.Comments {
			fmt.Fprintf(&b, "note %d %d %s %s\n", c.Row, c.Col, portHex(c.Author), portHex(c.Text))
		}
	}
	for i, s := range table {
		fmt.Fprintf(&b, "S%d %s\n", i, s)
	}
	return b.String()
}

// portZip builds a package from (name, body) pairs in order.
func portZip(parts ...[2]string) []byte {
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

const (
	portCT       = `<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"/>`
	portRootRels = `<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>`
	portWbOpen   = `<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">`
	portWbRels   = `<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>`
	portWsOpen   = `<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">`
)

// portOneSheet is a package with one sheet and optional styles and shared
// strings parts.
func portOneSheet(sheet, styles, shared string) []byte {
	rels := `<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/>` +
		`<Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>` +
		`<Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/sharedStrings" Target="sharedStrings.xml"/></Relationships>`
	parts := [][2]string{
		{"[Content_Types].xml", portCT},
		{"_rels/.rels", portRootRels},
		{"xl/workbook.xml", portWbOpen + `<sheets><sheet name="S" sheetId="1" r:id="rId1"/></sheets></workbook>`},
		{"xl/_rels/workbook.xml.rels", rels},
		{"xl/worksheets/sheet1.xml", portWsOpen + sheet + `</worksheet>`},
	}
	if styles != "" {
		parts = append(parts, [2]string{"xl/styles.xml", `<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">` + styles + `</styleSheet>`})
	}
	if shared != "" {
		parts = append(parts, [2]string{"xl/sharedStrings.xml", `<sst xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">` + shared + `</sst>`})
	}
	return portZip(parts...)
}

type portCase struct {
	name string
	data []byte
}

func portCrafted() []portCase {
	var cs []portCase
	add := func(name string, data []byte) { cs = append(cs, portCase{name, data}) }
	sheet := func(name, sd string) { add("sheet/"+name, portOneSheet(sd, "", "")) }

	// Cells: types, values, references.
	sheet("types", `<sheetData><row r="1"><c r="A1" t="b"><v> 1 </v></c><c r="B1" t="b"><v>0</v></c><c r="C1" t="e"><v>#DIV/0!</v></c>`+
		`<c r="D1" t="str"><f>A1</f><v> text </v></c><c r="E1" t="inlineStr"><is><t>in</t><r><t>line</t></r></is></c><c r="F1"><v> 12.5 </v></c>`+
		`<c r="G1"><v>abc</v></c><c r="H1"><v>1e400</v></c><c r="I1"><v></v></c><c r="J1" s="3"/><c r="K1"><v>0x1p3</v></c><c r="L1"><v>1_000</v></c>`+
		`<c r="M1"><v>-0</v></c><c r="N1"><v>1e15</v></c><c r="O1"><v>1e16</v></c><c r="P1"><v>123456789012345678</v></c><c r="Q1"><v>NaN</v></c><c r="R1"><v>-Inf</v></c><c r="S1" t="str"><v>12</v></c></row></sheetData>`)
	sheet("refs", `<sheetData><row><c r="a1"><v>1</v></c><c r="A0"><v>2</v></c><c r="A1048577"><v>3</v></c><c r="XFE1"><v>4</v></c>`+
		`<c r="ZZZZZZZZZZZZZZ1"><v>5</v></c><c r="B+2"><v>6</v></c><c r="C 3"><v>7</v></c><c><v>8</v></c><c r="D4"><v>9</v></c><c r="D4"><v>10</v></c><c r="A"><v>11</v></c><c r="1"><v>12</v></c></row></sheetData>`)
	sheet("shared-formula", `<sheetData><row r="1"><c r="A1"><f t="shared" ref="A1:A4" si="0">B1+$C$1+C$1+$D1+"B1"+'S B'!B1+SUM(B1:B2)+LOG10(B1)+A1B</f><v>1</v></c>`+
		`<c r="B1"><f t="shared" si="0"/><v>2</v></c></row><row r="2"><c r="A2"><f t="shared" si="0"/><v>3</v></c><c r="B2"><f t="shared" si="1"/></c>`+
		`<c r="C2"><f t="shared" si="-1">X1</f></c><c r="D2"><f t="shared" si="x">Y1</f></c></row><row r="3"><c r="A3"><f>Z9</f><f>+1</f></c></row>`+
		`<row r="5"><c r="E5"><f t="shared" si="2">A1</f></c><c r="A1"><f t="shared" si="2"/></c><c r="C1"><f t="shared" si="2"/></c></row></sheetData>`)
	sheet("rows-cols", `<sheetFormatPr defaultRowHeight="x" baseColWidth="12" defaultColWidth="-3"/><cols><col min="2" max="4" width="20.5" hidden="1"/>`+
		`<col min="5" max="5" style="2"/><col min="0" max="2" width="3"/><col min="9" max="8" width="3"/><col min="16384" max="20000" width="4"/>`+
		`<col min="16385" max="16390" width="4"/><col min="7" max="7"/><col min="8" max="8" style="0"/><col min="x" max="9" width="1"/></cols>`+
		`<sheetData><row r="2" ht="30" hidden="true" s="1" customFormat="1"><c r="A2"><v>1</v></c></row><row r="-9223372036854775808" hidden="1"/>`+
		`<row r="4" ht="bad" s="-1" customFormat="1"/><row r="5" s="99999999999999999999" customFormat="1"/><row r="6" s="4" customFormat="0"/><row ht="5"/>`+
		`<row r="7"><c r="F7"><v>2</v></c></row></sheetData>`)
	sheet("views", `<sheetPr><tabColor rgb="ff00aa11"/><tabColor rgb=" 00bb22 "/></sheetPr><sheetViews><sheetView showGridLines="false"><pane xSplit="2.9" ySplit="1e30" state="frozenSplit"/></sheetView>`+
		`<sheetView showGridLines="1"/></sheetViews><sheetFormatPr defaultRowHeight="1e999" defaultColWidth="10.5"/><sheetData/>`+
		`<mergeCells><mergeCell ref="A1:B2"/><mergeCell ref="B2:A1"/><mergeCell ref="C3"/><mergeCell ref="D1:D1"/></mergeCells>`)
	sheet("pane-unfrozen", `<sheetViews><sheetView><pane xSplit="3" ySplit="2"/></sheetView></sheetViews><sheetData/>`)
	sheet("tab-bad", `<sheetPr><tabColor rgb="12345"/></sheetPr><sheetData/>`)
	sheet("empty", ``)
	sheet("malformed-tail", `<sheetData><row r="1"><c r="A1"><v>1</v></c></row><row r="2"><c r="A2"><v>2</v></c></row><row r="3"><c r="A3"><v>3</c></row></sheetData>`)
	sheet("namespaced", `<x:sheetData xmlns:x="urn:x"><x:row r="1"><x:c r="B1" x:t="s"><x:v>0</x:v></x:c></x:row></x:sheetData>`)
	sheet("crlf", "<sheetData><row r=\"1\"><c r=\"A1\" t=\"inlineStr\"><is><t>a\r\nb\rc</t></is></c><c r=\"B1\" t=\"str\"><v><![CDATA[x<y]]>&amp;z</v></c></row></sheetData>")

	// Dates and number formats.
	dateStyles := `<numFmts count="3"><numFmt numFmtId="164" formatCode="yyyy-mm-dd"/><numFmt numFmtId="165" formatCode="[h]:mm"/><numFmt numFmtId="166" formatCode="&quot;d&quot;0"/>` +
		`<numFmt numFmtId="167" formatCode="0.0%"/><numFmt numFmtId="14" formatCode="0.00"/></numFmts>` +
		`<cellXfs><xf numFmtId="0"/><xf numFmtId="14"/><xf numFmtId="22"/><xf numFmtId="20"/><xf numFmtId="164"/><xf numFmtId="165"/><xf numFmtId="166"/><xf numFmtId="167"/><xf numFmtId="9"/><xf numFmtId="49"/><xf numFmtId="15"/></cellXfs>`
	var dates strings.Builder
	dates.WriteString(`<sheetData>`)
	serials := []string{"0", "0.5", "1", "59", "60", "61", "45000.25", "45000.999999", "-1", "-0.5", "2958465.9999", "1e10", "1e17", "1e300", "-1e300", "1e19", "9.3e18", "abc", "", "0.0000057870"}
	for r, v := range serials {
		fmt.Fprintf(&dates, `<row r="%d">`, r+1)
		for x := 0; x <= 10; x++ {
			fmt.Fprintf(&dates, `<c r="%s%d" s="%d"><v>%s</v></c>`, ColumnName(x+1), r+1, x, v)
		}
		dates.WriteString(`</row>`)
	}
	dates.WriteString(`</sheetData>`)
	add("dates/1900", portOneSheet(dates.String(), dateStyles, ""))
	add("dates/1904", portZip(
		[2]string{"[Content_Types].xml", portCT},
		[2]string{"_rels/.rels", portRootRels},
		[2]string{"xl/workbook.xml", portWbOpen + `<workbookPr date1904="true"/><workbookPr/><sheets><sheet name="S" r:id="rId1"/></sheets></workbook>`},
		[2]string{"xl/_rels/workbook.xml.rels", portWbRels},
		[2]string{"xl/worksheets/sheet1.xml", portWsOpen + dates.String() + `</worksheet>`},
		[2]string{"xl/styles.xml", `<styleSheet>` + dateStyles + `</styleSheet>`},
	))

	// Styles: the Unmarshal shapes.
	fullStyles := `<numFmts><numFmt numFmtId="200" formatCode="0.000"/><numFmt numFmtId="200" formatCode="0.0000"/></numFmts>` +
		`<fonts><font><b/><i val="0"/><strike/><u/><sz val="14"/><name val="Arial"/><color rgb="FF112233"/></font>` +
		`<font><u val="double"/><u/><sz val="9"/><sz/><color theme="1" tint="-0.25"/><color indexed="8"/></font><font/>` +
		`<font><name val="Comic Sans MS"/><color auto="1"/></font></fonts>` +
		`<fonts><font><sz val="20"/><name val="Verdana"/></font></fonts>` +
		`<fills><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="solid"><fgColor rgb="00FF00"/><bgColor indexed="64"/></patternFill><patternFill><fgColor theme="4"/></patternFill></fill></fills>` +
		`<borders><border diagonalUp="1"><left style="thin"><color rgb="FF000000"/></left><right/><top style="thick"/><top><color theme="2"/></top><bottom style="double"/><diagonal style="dashed"/></border></borders>` +
		`<cellStyleXfs><xf fontId="1"/><xf fontId="3"/></cellStyleXfs>` +
		`<cellXfs><xf numFmtId="200" fontId="0" fillId="1" borderId="0"><alignment horizontal="center" vertical="top" wrapText="1" indent="2" textRotation="90" shrinkToFit="true"/><alignment horizontal="right"/><protection locked="0"/><protection hidden="1"/></xf>` +
		`<xf fontId="2"/><xf fontId="9" fillId="-1" borderId="7"><protection/></xf><xf fontId="4"/></cellXfs>` +
		`<cellStyles><cellStyle name="x" xfId="0" builtinId="3"/><cellStyle name="Normal" xfId="1" builtinId="0"/></cellStyles>` +
		`<dxfs><dxf><font><b/></font><font><i/></font><fill><patternFill><bgColor rgb="FFFFEB9C"/></patternFill></fill></dxf><dxf><border><left style="thin"/></border></dxf><dxf/></dxfs>`
	styledSheet := `<sheetData><row r="1"><c r="A1" s="0"><v>1.5</v></c><c r="B1" s="1"><v>2</v></c><c r="C1" s="2"/><c r="D1" s="3"><v>4</v></c><c r="E1" s="4"><v>5</v></c><c r="F1" s="-2"><v>6</v></c></row></sheetData>`
	add("styles/full", portOneSheet(styledSheet, fullStyles, ""))
	for i, bad := range []string{
		`<fonts><font><sz val="x"/></font></fonts>`,
		`<cellXfs><xf numFmtId="1.5"/></cellXfs>`,
		`<cellXfs><xf fontId=" 1 "/><xf fontId="+2"/></cellXfs><fonts><font/><font><b/></font><font><i/></font></fonts>`,
		`<fonts><font><color indexed="99999999999999999999"/></font></fonts>`,
		`<fonts><font><color tint="1e999"/></font></fonts>`,
		`<fonts><font><color tint=""/><sz val=""/></font></fonts><cellXfs><xf numFmtId=""/></cellXfs>`,
		`<cellStyles><cellStyle builtinId="z"/></cellStyles>`,
		`<cellStyles><cellStyle xfId="-1" builtinId="0"/></cellStyles><fonts><font><b/></font><font><i/></font></fonts>`,
		`<cellStyles><cellStyle xfId="5" builtinId="0"/></cellStyles><cellStyleXfs><xf fontId="1"/></cellStyleXfs><fonts><font><b/></font></fonts>`,
		`<fonts><font><b></fonts>`,
		`<cellXfs><xf><alignment indent="x"/></xf></cellXfs>`,
		`<dxfs><dxf><font><sz val="q"/></font></dxf></dxfs>`,
	} {
		add(fmt.Sprintf("styles/bad%d", i), portOneSheet(styledSheet, bad, ""))
	}
	add("styles/no-styles-part", portOneSheet(styledSheet, "", ""))

	// Shared strings.
	sst := `<si><t>plain</t></si><si><r><t>ri</t></r><r><t>ch</t><t>!</t></r></si><si><t>first</t><t>second</t></si><si/><si><t xml:space="preserve"> sp </t><r><t>x</t></r></si>` +
		`<si><t>a<b>no</b>b</t></si><si><rPh><t>ph</t></rPh><r><rPr/></r></si>`
	var ss strings.Builder
	ss.WriteString(`<sheetData><row r="1">`)
	for i, v := range []string{"0", "1", "2", "3", "4", "5", "6", "7", "-1", " 1 ", "x", "99999999999999999999"} {
		fmt.Fprintf(&ss, `<c r="%s1" t="s"><v>%s</v></c>`, ColumnName(i+1), v)
	}
	ss.WriteString(`</row></sheetData>`)
	add("sst/mixed", portOneSheet(ss.String(), "", sst))
	add("sst/malformed", portOneSheet(ss.String(), "", `<si><t>x</si>`))

	// Workbook-level cases.
	wb := func(name, workbook string, extra ...[2]string) {
		parts := [][2]string{
			{"[Content_Types].xml", portCT},
			{"_rels/.rels", portRootRels},
			{"xl/workbook.xml", workbook},
			{"xl/_rels/workbook.xml.rels", portWbRels},
			{"xl/worksheets/sheet1.xml", portWsOpen + `<sheetData><row r="1"><c r="A1"><v>1</v></c></row></sheetData></worksheet>`},
		}
		add("wb/"+name, portZip(append(parts, extra...)...))
	}
	wb("names", portWbOpen+`<sheets><sheet name="A" r:id="rId1"/><sheet name="B" state="hidden" r:id="rId1"/><sheet name="C" state="veryHidden" r:id="rId1"/><sheet name="D" r:id="rId9"/><sheet name="E"/></sheets>`+
		`<definedNames><definedName name="n1" localSheetId="0" hidden="1"> Sheet1!$A$1 </definedName><definedName name="n2">x<y/>z</definedName><definedName name="n3" localSheetId=""/></definedNames>`+
		`<definedNames><definedName name="n4" localSheetId=" -2 ">q</definedName></definedNames></workbook>`)
	wb("bad-local", portWbOpen+`<sheets><sheet name="A" r:id="rId1"/></sheets><definedNames><definedName name="n" localSheetId="x"/></definedNames></workbook>`)
	wb("malformed", portWbOpen+`<sheets><sheet name="A" r:id="rId1"></sheets></workbook>`)
	wb("empty", ``)
	wb("ids", portWbOpen+`<sheets><sheet name="A" id="rId1" r:id="rId0"/><sheet name="B" r:id="rId1" id="rId0"/></sheets></workbook>`)
	add("pkg/not-zip", []byte("not a zip file at all"))
	add("pkg/empty", nil)
	add("pkg/no-content-types", portZip([2]string{"xl/workbook.xml", portWbOpen + `</workbook>`}))
	add("pkg/no-workbook", portZip([2]string{"[Content_Types].xml", portCT}))
	add("pkg/default-workbook", portZip([2]string{"[Content_Types].xml", portCT}, [2]string{"xl/workbook.xml", portWbOpen + `<sheets><sheet name="A" r:id="rId1"/></sheets></workbook>`},
		[2]string{"xl/_rels/workbook.xml.rels", portWbRels}, [2]string{"xl/worksheets/sheet1.xml", portWsOpen + `<sheetData><row><c r="A1"><v>1</v></c></row></sheetData></worksheet>`}))
	add("pkg/moved-workbook", portZip([2]string{"[Content_Types].xml", portCT},
		[2]string{"_rels/.rels", `<Relationships><Relationship Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="/book/wb.xml"/></Relationships>`},
		[2]string{"book/wb.xml", portWbOpen + `<sheets><sheet name="A" r:id="r1"/><sheet name="B" r:id="r2"/></sheets></workbook>`},
		[2]string{"book/_rels/wb.xml.rels", `<Relationships><Relationship Id="r1" Target="s/one.xml"/><Relationship Id="r2" Target="../top.xml"/>` +
			`<Relationship Id="r3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/sharedStrings" Target="missing.xml"/></Relationships>`},
		[2]string{"book/s/one.xml", portWsOpen + `<sheetData><row><c r="A1" t="s"><v>0</v></c></row></sheetData></worksheet>`},
		[2]string{"top.xml", portWsOpen + `<sheetData><row><c r="B2"><v>7</v></c></row></sheetData></worksheet>`},
		[2]string{"xl/sharedStrings.xml", `<sst><si><t>fallback</t></si></sst>`}))
	add("pkg/backslash-names", portZip([2]string{"[Content_Types].xml", portCT}, [2]string{"_rels\\.rels", portRootRels},
		[2]string{"xl\\workbook.xml", portWbOpen + `<sheets><sheet name="A" r:id="rId1"/></sheets></workbook>`},
		[2]string{"xl/_rels/workbook.xml.rels", portWbRels}, [2]string{"/xl/worksheets/./sheet1.xml", portWsOpen + `<sheetData><row><c r="A1"><v>1</v></c></row></sheetData></worksheet>`}))
	// A part over the 256 MiB limit; deflate keeps the input small.
	add("pkg/oversize-part", portZip([2]string{"[Content_Types].xml", portCT}, [2]string{"_rels/.rels", portRootRels},
		[2]string{"xl/workbook.xml", portWbOpen + `<sheets><sheet name="A" r:id="rId1"/></sheets></workbook>`}, [2]string{"xl/_rels/workbook.xml.rels", portWbRels},
		[2]string{"xl/worksheets/sheet1.xml", portWsOpen + `<sheetData/>` + strings.Repeat(" ", 256<<20) + `</worksheet>`}))
	add("pkg/rels-malformed", portZip([2]string{"[Content_Types].xml", portCT}, [2]string{"_rels/.rels", `<Relationships><Relationship`},
		[2]string{"xl/workbook.xml", portWbOpen + `<sheets><sheet name="A" r:id="rId1"/></sheets></workbook>`}, [2]string{"xl/_rels/workbook.xml.rels", portWbRels},
		[2]string{"xl/worksheets/sheet1.xml", portWsOpen + `<sheetData/></worksheet>`}))

	// Sheet satellites: comments, hyperlinks, conditional formats, auto filter.
	sheetRels := `<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">` +
		`<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" Target="https://example.com/a b" TargetMode="External"/>` +
		`<Relationship Id="rId2" Type="http://purl.oclc.org/ooxml/officeDocument/relationships/hyperlink" Target="../other.xlsx#S!A1"/>` +
		`<Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="../media/i.png"/>` +
		`<Relationship Id="rId4" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/comments" Target="../comments1.xml"/>` +
		`<Relationship Id="rId5" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/comments" Target="../comments2.xml"/></Relationships>`
	comments := `<comments><authors><author>Ann</author><author>Bob<x>!</x></author></authors><authors><author>Cy</author></authors><commentList>` +
		`<comment ref="B2" authorId="1"><text><t>one</t><t>two</t><r><t>three</t></r></text><text><t>four</t></text></comment>` +
		`<comment ref="$c$3" authorId="2"><text><r><rPr/><t>a</t><t>b</t></r></text></comment><comment ref="bad" authorId="0"><text><t>x</t></text></comment>` +
		`<comment ref="D4" authorId="-1"/><comment ref="E5" authorId="9"><text>direct</text></comment><comment ref="F6"/></commentList></comments>`
	satellites := `<sheetData><row r="1"><c r="A1"><v>1</v></c></row></sheetData>` +
		`<autoFilter ref="$A$1:$D$9"><filterColumn colId="0" showButton="0"><filters blank="1"><filter val="a"/><filter val="b"/><dateGroupItem year="2024" month="3" dateTimeGrouping="month"/><dateGroupItem year="x"/></filters></filterColumn>` +
		`<filterColumn colId="1" hiddenButton="1"><customFilters and="1"><customFilter operator="greaterThan" val="5"/><customFilter val="*x?"/></customFilters></filterColumn>` +
		`<filterColumn colId="2"><top10 top="0" percent="1" val="10" filterVal="3.5"/></filterColumn><filterColumn colId="x"><top10 val="abc" filterVal="q"/></filterColumn>` +
		`<filterColumn colId="3"><dynamicFilter type="aboveAverage" val="1e999" maxVal=""/></filterColumn><filterColumn colId="4"><colorFilter cellColor="0" dxfId="0"/></filterColumn>` +
		`<filterColumn colId="5"><colorFilter dxfId="9"/></filterColumn><filterColumn colId="6"><iconFilter iconSet="3Arrows" iconId="2"/></filterColumn><filterColumn colId="7"><iconFilter iconId="z"/></filterColumn>` +
		`<sortState ref="A2:D9"><sortCondition ref="A2:A9"/></sortState><x:extLst xmlns:x="urn:x"><x:ext a="&lt;&amp;&quot;&apos;"/></x:extLst></autoFilter>` +
		`<conditionalFormatting sqref="A1:A9  C1"><cfRule type="cellIs" dxfId="0" priority="2" stopIfTrue="1" operator="between"><formula>1</formula><formula>$B$1&lt;3</formula></cfRule>` +
		`<cfRule type="containsText" priority="x" text="err" dxfId=""><formula>NOT(ISERROR(SEARCH("err",A1)))</formula></cfRule><cfRule type="dataBar" priority="3" dxfId="7"><dataBar><cfvo type="min"/><color rgb="FF638EC6"/></dataBar></cfRule></conditionalFormatting>` +
		`<conditionalFormatting><cfRule type="expression" dxfId="-1"><!-- c --><formula>A1<![CDATA[>]]>2</formula></cfRule></conditionalFormatting>` +
		`<hyperlinks><hyperlink ref="$A$1" r:id="rId1" display="d" tooltip="t"/><hyperlink ref="B1" r:id="rId2" location="Sheet2!A1"/><hyperlink ref="C1" r:id="rId3"/><hyperlink ref="D1" id="rId1"/>` +
		`<hyperlink ref="E1" s:id="rId1" xmlns:s="http://purl.oclc.org/ooxml/officeDocument/relationships"/><hyperlink ref="F1" q:id="rId1" xmlns:q="urn:other"/><hyperlink ref="G1" r:id="rId404"/><hyperlink location="L"/></hyperlinks>`
	satStyles := `<dxfs><dxf><font><b/></font><fill><patternFill><bgColor rgb="FFFF0000"/></patternFill></fill></dxf></dxfs>`
	add("sat/all", portZip(
		[2]string{"[Content_Types].xml", portCT}, [2]string{"_rels/.rels", portRootRels},
		[2]string{"xl/workbook.xml", portWbOpen + `<sheets><sheet name="S" r:id="rId1"/></sheets></workbook>`},
		[2]string{"xl/_rels/workbook.xml.rels", portWbRels},
		[2]string{"xl/worksheets/sheet1.xml", portWsOpen + satellites + `</worksheet>`},
		[2]string{"xl/worksheets/_rels/sheet1.xml.rels", sheetRels},
		[2]string{"xl/comments1.xml", comments},
		[2]string{"xl/styles.xml", `<styleSheet>` + satStyles + `</styleSheet>`},
	))
	add("sat/bad-comments", portZip(
		[2]string{"[Content_Types].xml", portCT}, [2]string{"_rels/.rels", portRootRels},
		[2]string{"xl/workbook.xml", portWbOpen + `<sheets><sheet name="S" r:id="rId1"/></sheets></workbook>`},
		[2]string{"xl/_rels/workbook.xml.rels", portWbRels},
		[2]string{"xl/worksheets/sheet1.xml", portWsOpen + `<sheetData/><hyperlinks><hyperlink ref="A1"></hyperlinks></worksheet>`},
		[2]string{"xl/worksheets/_rels/sheet1.xml.rels", sheetRels},
		[2]string{"xl/comments1.xml", `<comments><commentList><comment ref="A1" authorId="q"/></commentList></comments>`},
	))
	sheet("cf-text-only", `<sheetData/><!-- conditionalFormatting autoFilter hyperlinks -->`)
	sheet("doctype", `<sheetData/><conditionalFormatting sqref="A1"><cfRule type="expression"><formula>1</formula></cfRule></conditionalFormatting>`)
	return cs
}

// portMutations are each input with each XML part cut in half.
func portMutations(name string, data []byte) []portCase {
	zr, err := zip.NewReader(bytes.NewReader(data), int64(len(data)))
	if err != nil {
		return nil
	}
	type part struct {
		name string
		body []byte
	}
	var parts []part
	for _, f := range zr.File {
		rc, err := f.Open()
		if err != nil {
			return nil
		}
		var b bytes.Buffer
		if _, err := b.ReadFrom(rc); err != nil {
			return nil
		}
		rc.Close()
		parts = append(parts, part{f.Name, b.Bytes()})
	}
	var out []portCase
	for i := range parts {
		if !strings.HasSuffix(parts[i].name, ".xml") && !strings.HasSuffix(parts[i].name, ".rels") {
			continue
		}
		var zparts [][2]string
		for j, p := range parts {
			body := string(p.body)
			if j == i {
				body = body[:len(body)/2]
			}
			zparts = append(zparts, [2]string{p.name, body})
		}
		out = append(out, portCase{name + "/cut:" + parts[i].name, portZip(zparts...)})
	}
	return out
}

func portWriteRecord(buf *bytes.Buffer, b []byte) {
	var n [4]byte
	binary.LittleEndian.PutUint32(n[:], uint32(len(b)))
	buf.Write(n[:])
	buf.Write(b)
}

func TestRecordXLSX(t *testing.T) {
	dir := os.Getenv("OMNIDOC_RECORD_DIR")
	if dir == "" {
		t.Skip("OMNIDOC_RECORD_DIR not set")
	}
	var cases []portCase
	for _, pattern := range []string{"../../testdata/xlsx/*.xlsx", "../../testdata/external/xlsx/*.xlsx"} {
		files, _ := filepath.Glob(pattern)
		for _, f := range files {
			data, err := os.ReadFile(f)
			if err != nil {
				t.Fatal(err)
			}
			cases = append(cases, portCase{filepath.Base(f), data})
		}
	}
	for _, f := range genxlsx.Core {
		cases = append(cases, portCase{"core/" + f.Name, f.Bytes()})
	}
	for _, f := range []struct {
		name string
		data []byte
	}{
		{"fixture/cf", cfFixture()}, {"fixture/autofilter", autoFilterFixture()}, {"fixture/hyperlink", hyperlinkFixture()},
		{"fixture/hidden", hiddenFixture()}, {"fixture/grid", gridFixture()}, {"fixture/font", fontFixture()},
		{"fixture/calc-pivot", calcPivotFixture()}, {"fixture/edit", editFixture()},
	} {
		cases = append(cases, portCase{f.name, f.data})
	}
	cases = append(cases, portCrafted()...)
	var mutated []portCase
	for _, c := range cases {
		if !strings.HasPrefix(c.name, "pkg/") {
			mutated = append(mutated, portMutations(c.name, c.data)...)
		}
	}
	cases = append(cases, mutated...)

	var buf bytes.Buffer
	buf.WriteString("XLSXR1\x00\x00")
	for _, c := range cases {
		wb, err := OpenBytes(context.Background(), c.data)
		portWriteRecord(&buf, []byte(c.name))
		portWriteRecord(&buf, c.data)
		portWriteRecord(&buf, []byte(portDump(wb, err)))
	}
	if err := os.WriteFile(filepath.Join(dir, "xlsx-reader.bin"), buf.Bytes(), 0o644); err != nil {
		t.Fatal(err)
	}

	// The helper functions.
	var fn strings.Builder
	values := []float64{0, -0.0, 0.5, 1, 1.5, 12, 59, 60, 61, 100, 1e15, 1e15 + 1, -1e15, 1e16, 1.0 / 3, 0.1 + 0.2, 45000.25, 45000.75, -1, -45000.5,
		1e21, 1e-7, 123456.789, 2958465, 2958466, 1e17, 9.3e18, 1e19, 1e300, -1e300, math.Inf(1), math.Inf(-1), math.NaN(), math.MaxInt64, -math.MaxInt64}
	codes := []string{"", "General", "0", "0%", "0.00%", "mm-dd-yy", "h:mm", "h:mm:ss", "[h]:mm:ss", "[mm]:ss", "[Red]0", "[Magenta]0;[>=100]0", "\"day\"0", "\\d0",
		"yyyy", "d", "m", "M", "[s]", "[hm]", "[", "\"unterminated", "0.0 \"%\"", "dd/mm/yyyy hh:mm", "AM/PM", "mmss.0", "@", "[$-409]h:mm", "日yyyy"}
	for _, v := range values {
		for _, c := range codes {
			for _, d := range []bool{false, true} {
				fmt.Fprintf(&fn, "format %s %s %t %s\n", portF(v), portHex(c), d, portHex(numfmt.Format(v, c, d)))
			}
		}
		fmt.Fprintf(&fn, "general %s %s\n", portF(v), portHex(numfmt.General(v)))
		for _, d := range []bool{false, true} {
			tm := numfmt.SerialToTime(v, d)
			fmt.Fprintf(&fn, "serial %s %t %d %s\n", portF(v), d, tm.Unix(), portHex(tm.Format("2006-01-02 15:04:05")))
		}
	}
	for _, c := range codes {
		fmt.Fprintf(&fn, "isdate %s %t\n", portHex(c), numfmt.IsDate(c))
	}
	for _, raw := range []string{"1", " 1", "1e999", "0x10", "abc", "", "-0", "+5", "1_0"} {
		fmt.Fprintf(&fn, "formatraw %s %s\n", portHex(raw), portHex(numfmt.FormatRaw(raw, "0%", false)))
	}
	for id := -1; id <= 60; id++ {
		code, ok := numfmt.Builtin(id)
		dcode, dok := numfmt.BuiltinDisplay(id)
		fmt.Fprintf(&fn, "builtin %d %t %s %t %s\n", id, ok, portHex(code), dok, portHex(dcode))
	}
	for _, col := range []int{-1, 0, 1, 26, 27, 52, 53, 702, 703, 16384, 18278, 18279, 475254, 1 << 30} {
		fmt.Fprintf(&fn, "colname %d %s\n", col, ColumnName(col))
		fmt.Fprintf(&fn, "cellref %d %s\n", col, CellRef(col, col))
	}
	for _, ref := range []string{"A1", "a1", "$B$2", " C3 ", "AA10", "XFD1048576", "A0", "A", "1", "", "A-1", "A+1", "A1B", "ZZZZZZZZZZZZZZZ1", "A99999999999999999999", "Ä1", "A 1"} {
		r, c, err := ParseCellRef(ref)
		es := ""
		if err != nil {
			es = err.Error()
		}
		fmt.Fprintf(&fn, "cellparse %s %d %d %s\n", portHex(ref), r, c, portHex(es))
		rg, err := ParseRange(ref)
		es = ""
		if err != nil {
			es = err.Error()
		}
		fmt.Fprintf(&fn, "range %s %d %d %d %d %s %s\n", portHex(ref), rg.StartRow, rg.StartCol, rg.EndRow, rg.EndCol, portHex(rg.String()), portHex(es))
	}
	for _, ref := range []string{"B2:A1", "A1:A1", "C3:", ":C3", "A1:B2:C3", "$A$1:$c$9"} {
		rg, err := ParseRange(ref)
		es := ""
		if err != nil {
			es = err.Error()
		}
		fmt.Fprintf(&fn, "range %s %d %d %d %d %s %s\n", portHex(ref), rg.StartRow, rg.StartCol, rg.EndRow, rg.EndCol, portHex(rg.String()), portHex(es))
	}
	for _, ref := range []string{"A1", "XFD1", "XFE1", "A1048576", "A1048577", "A0", "a1", "A", "1", "", "AB12", "A+1", "A 1", "A-1", "ZZZZZZZZZZZZZZ1", "A1B"} {
		r, c := parseRef(ref)
		fmt.Fprintf(&fn, "parseref %s %d %d\n", portHex(ref), r, c)
	}
	formulas := []string{"A1", "$A$1", "A$1+$A1", "SUM(A1:B2)", "LOG10(A1)", "A1B", "_A1", "x.A1", "'Sheet 1'!A1", "\"A1\"&A1", "\"a\"\"A1\"\"\"&B2", "'it''s'!C3",
		"ABCD1", "AB12C", "A1(", "a1+b2", "XFD1", "A1048576", "A99999999999999999999", "\"unterminated A1", "'unterminated A1", "ä+A1", ""}
	for _, f := range formulas {
		for _, d := range [][2]int{{0, 0}, {1, 0}, {0, 1}, {-1, -1}, {5, 30}, {-2000000, 0}} {
			fmt.Fprintf(&fn, "shift %s %d %d %s\n", portHex(f), d[0], d[1], portHex(shiftFormula(f, d[0], d[1])))
		}
	}
	for _, base := range []int{0, 1, 8, 10, 255} {
		for _, f := range []Font{{}, {Name: "Arial", Size: 10}, {Name: " CALIBRI ", Size: 11}, {Name: "Cambria", Size: 12}, {Name: "Unknown", Size: 0.1}, {Name: "verdana", Size: 72}, {Size: math.NaN()}, {Size: -5}} {
			fmt.Fprintf(&fn, "colwidth %d %s %s %s\n", base, portHex(f.Name), portF(f.Size), portF(DefaultColWidthFor(base, f)))
		}
	}
	for _, v := range []float64{0, 1, 45000.5, -3} {
		for _, d := range []bool{false, true} {
			fmt.Fprintf(&fn, "serial1900 %s %t %s %s\n", portF(v), d, portF(Serial1900(v, d)), portF(SerialFrom1900(v, d)))
		}
	}
	if err := os.WriteFile(filepath.Join(dir, "xlsx-functions.txt"), []byte(fn.String()), 0o644); err != nil {
		t.Fatal(err)
	}
	t.Logf("%d workbook cases", len(cases))
}
