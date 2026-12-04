package xls

// TestRecordXLS records the reader for the Rust port (rust/crates/xls,
// tests/reader.rs): for each input, IsXLS and a transcript of every field
// of the parsed Workbook (or the error). TestRecordXLSCodePages records the
// code-page decoder. Both do nothing unless OMNIDOC_RECORD_DIR is set.
// TestGenXLSCodePageTables writes the single-byte tables of the Rust port
// when OMNIDOC_GEN_XLS_TABLES names the output file.

import (
	"bytes"
	"context"
	"encoding/binary"
	"encoding/hex"
	"fmt"
	"math"
	"math/rand"
	"os"
	"path/filepath"
	"sort"
	"strconv"
	"strings"
	"testing"

	"golang.org/x/text/encoding/japanese"
	"golang.org/x/text/encoding/korean"
	"golang.org/x/text/encoding/simplifiedchinese"
	"golang.org/x/text/encoding/traditionalchinese"

	"github.com/nathanstitt/omnidoc/pkg/internal/cfb"
	"github.com/nathanstitt/omnidoc/pkg/internal/cfb/cfbtest"
	"github.com/nathanstitt/omnidoc/pkg/xlsx"
)

// The transcript helpers are those of pkg/xlsx/portxlsx_test.go, so that
// the Rust test reads both with one dump.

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

func portColor(c xlsx.Color) string {
	return fmt.Sprintf("%s,%s,%s,%s,%t", portHex(c.RGB), portIntPtr(c.Indexed), portIntPtr(c.Theme), portF(c.Tint), c.Auto)
}

func portFont(f xlsx.Font) string {
	return fmt.Sprintf("b%t i%t s%t u%s z%s n%s c%s", f.Bold, f.Italic, f.Strike, portHex(f.Underline), portF(f.Size), portHex(f.Name), portColor(f.Color))
}

func portEdge(e xlsx.Edge) string { return portHex(e.Style) + "/" + portColor(e.Color) }

func portStyle(s *xlsx.Style) string {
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

func portValue(v xlsx.Value) string {
	switch v.Kind {
	case xlsx.KindEmpty:
		return "E"
	case xlsx.KindString:
		return "S:" + portHex(v.S)
	case xlsx.KindNumber:
		return "N:" + portF(v.F)
	case xlsx.KindBool:
		return fmt.Sprintf("B:%t", v.B)
	case xlsx.KindDate:
		return fmt.Sprintf("D:%s:%d:%s", portF(v.F), v.T.Unix(), portHex(v.T.Format("2006-01-02 15:04:05")))
	case xlsx.KindError:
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
func portDump(wb *xlsx.Workbook, err error) string {
	if err != nil {
		return "error " + portHex(err.Error()) + "\n"
	}
	var b strings.Builder
	index := map[string]int{}
	var table []string
	sid := func(s *xlsx.Style) string {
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

func portWriteRecord(buf *bytes.Buffer, b []byte) {
	var n [4]byte
	binary.LittleEndian.PutUint32(n[:], uint32(len(b)))
	buf.Write(n[:])
	buf.Write(b)
}

// xlsRaw is a BIFF8 XF record with every field given.
func xlsRaw(font, numFmt, prot int, al, rot, ind byte, b1, b2 uint32, fill int) []byte {
	return rec(recXF, u16(font, numFmt, prot), []byte{al, rot, ind, 0}, u32(b1), u32(b2), u16(fill))
}

// xf5 is a BIFF5 XF record.
func xf5(font, numFmt, prot, al int, b1, b2 uint32) []byte {
	return rec(recXF, u16(font, numFmt, prot, al), u32(b1), u32(b2))
}

// bstr is a BIFF5 byte string with a count of countBytes bytes.
func bstr(countBytes int, b []byte) []byte {
	if countBytes == 1 {
		return append([]byte{byte(len(b))}, b...)
	}
	return append(u16(len(b)), b...)
}

func rk(v uint32) []byte { return u32(v) }

func rkFloat(f float64, div100 bool) uint32 {
	v := uint32(math.Float64bits(f)>>32) &^ 3
	if div100 {
		v |= 1
	}
	return v
}

func rkInt(n int32, div100 bool) uint32 {
	v := uint32(n)<<2 | 2
	if div100 {
		v |= 1
	}
	return v
}

// formulaRec is a FORMULA record with an 8-byte cached result.
func formulaRec(row, col, xf int, result []byte) []byte {
	return rec(recFormula, cellHdr(row, col, xf), result, u16(0), u32(0), u16(0))
}

func fresult(kind, b byte) []byte { return []byte{kind, 0, b, 0, 0, 0, 0xFF, 0xFF} }

// continued splits one record body into a record and CONTINUE records at
// the given body offsets.
func continued(id uint16, body []byte, cuts []int, flags []byte) []byte {
	out := rec(id, body[:cuts[0]])
	for i, c := range cuts {
		end := len(body)
		if i+1 < len(cuts) {
			end = cuts[i+1]
		}
		part := body[c:end]
		if flags != nil && flags[i] != 0xFF {
			part = append([]byte{flags[i]}, part...)
		}
		out = append(out, rec(recContinue, part)...)
	}
	return out
}

type xlsStream struct {
	name   string
	stream []byte
}

// xlsStreams are crafted workbook streams for every record the reader
// knows and every error path.
func xlsStreams() []xlsStream {
	var out []xlsStream
	add := func(name string, s []byte) { out = append(out, xlsStream{name, s}) }
	g8 := func(extra ...[]byte) [][]byte { return append(defaultStyles(), extra...) }
	one := func(globals [][]byte, records ...[]byte) []byte {
		return biff8Stream(globals, []tsheet{{name: "Sheet1", records: records}})
	}

	sst := rec(recSST, u32(5), u32(4), ustr("alpha"), ustr("βeta"),
		u16(4), []byte{0x08}, u16(2), []byte("rich"), u32(0), u32(0), u32(1), u32(0),
		u16(3), []byte{0x05}, u32(3), u16('ö', 'x', 'y'), []byte{1, 2, 3})
	add("cells", one(g8(sst),
		rec(recNumber, cellHdr(0, 0, 15), f64(3.5)),
		rec(recRK, cellHdr(0, 1, 15), rk(rkInt(42, false))),
		rec(recRK, cellHdr(0, 2, 15), rk(rkInt(-12345, true))),
		rec(recRK, cellHdr(0, 3, 15), rk(rkFloat(2.5, false))),
		rec(recRK, cellHdr(0, 4, 15), rk(rkFloat(1234.5, true))),
		rec(recMulRK, u16(1, 0), u16(15), rk(rkInt(1, false)), u16(15), rk(rkInt(2, true)), u16(16), rk(rkFloat(-0.5, false)), u16(2)),
		rec(recBlank, cellHdr(2, 0, 15)),
		rec(recMulBlank, u16(2, 1), u16(15, 16, 17), u16(3)),
		rec(recLabel, cellHdr(3, 0, 15), ustr("héllo")),
		rec(recLabel, cellHdr(3, 1, 15), ustr("日本")),
		rec(recRString, cellHdr(3, 2, 15), ustr("rich"), u16(1), u32(0)),
		rec(recLabelSST, cellHdr(4, 0, 15), u32(0)),
		rec(recLabelSST, cellHdr(4, 1, 15), u32(1)),
		rec(recLabelSST, cellHdr(4, 2, 15), u32(2)),
		rec(recLabelSST, cellHdr(4, 3, 15), u32(3)),
		rec(recLabelSST, cellHdr(4, 4, 15), u32(99)),
		rec(recLabelSST, cellHdr(4, 5, 15), u32(0xFFFFFFFF)),
		rec(recBoolErr, cellHdr(5, 0, 15), []byte{1, 0}),
		rec(recBoolErr, cellHdr(5, 1, 15), []byte{0, 0}),
		rec(recBoolErr, cellHdr(5, 2, 15), []byte{0x07, 1}),
		rec(recBoolErr, cellHdr(5, 3, 15), []byte{0x99, 1}),
		rec(recBoolErr, cellHdr(5, 4, 15), []byte{0x2B, 1}),
		rec(recBoolErr, cellHdr(5, 5, 15), []byte{0x24, 2}),
		formulaRec(6, 0, 15, f64(1.25)),
		formulaRec(6, 1, 15, fresult(0, 0)), rec(recString, ustr("from string")),
		formulaRec(6, 2, 15, fresult(0, 0)), rec(0x04BC, u16(1, 2, 3)), rec(0x0221), rec(0x0236), rec(recString, ustr("after shrfmla")),
		formulaRec(6, 3, 15, fresult(0, 0)), rec(recLabel, cellHdr(6, 9, 15), ustr("x")), rec(recString, ustr("lost")),
		formulaRec(6, 4, 15, fresult(1, 1)),
		formulaRec(6, 5, 15, fresult(2, 0x17)),
		formulaRec(6, 6, 15, fresult(3, 0)),
		formulaRec(6, 7, 15, fresult(5, 0)),
		formulaRec(300, 300, 15, fresult(0, 0)), rec(recString, ustr("off grid")),
		rec(recString, ustr("stray")),
		rec(recNumber, cellHdr(7, 0, 15), f64(1)[:7]),
		rec(recRK, cellHdr(7, 1, 15), []byte{1, 2, 3}),
		rec(recMulRK, u16(7)),
		rec(recLabelSST, cellHdr(7, 2, 15)),
		rec(recBoolErr, cellHdr(7, 3, 15)),
		rec(recLabel, u16(7)),
		rec(recLabel, cellHdr(7, 4, 15), u16(9), []byte{0}, []byte("abc")),
		rec(recNumber, cellHdr(7, 300, 15), f64(9)),
		rec(recFormula, cellHdr(7, 5, 15)),
		rec(recNumber, cellHdr(8, 0, 999), f64(4)),
	))

	// SST strings across CONTINUE records, the width changing at a break.
	body := append(append(u32(3), u32(3)...), u16(6)...)
	body = append(body, 0)
	body = append(body, []byte("abc")...)
	cut1 := len(body)
	body = append(body, binary.LittleEndian.AppendUint16(binary.LittleEndian.AppendUint16(binary.LittleEndian.AppendUint16(nil, 'Ω'), 'd'), 'e')...)
	cut2 := len(body)
	body = append(body, u16(2)...)
	body = append(body, 0, 'o', 'k')
	body = append(body, u16(2)...)
	body = append(body, 1, 'z')
	cut3 := len(body)
	body = append(body, 0, 'q')
	add("sst-continue", one(g8(continued(recSST, body, []int{cut1, cut2, cut3}, []byte{1, 0xFF, 0xFF})),
		rec(recLabelSST, cellHdr(0, 0, 15), u32(0)), rec(recLabelSST, cellHdr(0, 1, 15), u32(1)), rec(recLabelSST, cellHdr(0, 2, 15), u32(2))))
	add("sst-short", one(g8(rec(recSST, u32(9), u32(9), ustr("one"), u16(5), []byte{0}, []byte("tw"))),
		rec(recLabelSST, cellHdr(0, 0, 15), u32(0)), rec(recLabelSST, cellHdr(0, 1, 15), u32(1))))
	// Phonetic data after the first string; more strings than the count.
	add("sst-ext", one(g8(rec(recSST, u32(2), u32(2), u16(2), []byte{0x04}, u32(3), []byte("ab"), []byte{9, 9, 9}, ustr("cd"))),
		rec(recLabelSST, cellHdr(0, 0, 15), u32(0)), rec(recLabelSST, cellHdr(0, 1, 15), u32(1))))
	add("sst-ext-1", one(g8(rec(recSST, u32(2), u32(2), u16(2), []byte{0x04}, u32(1), []byte("ab"), []byte{9}, ustr("cd"))),
		rec(recLabelSST, cellHdr(0, 0, 15), u32(0)), rec(recLabelSST, cellHdr(0, 1, 15), u32(1))))
	add("sst-count-short", one(g8(rec(recSST, u32(2), u32(1), ustr("one"), ustr("two"))),
		rec(recLabelSST, cellHdr(0, 0, 15), u32(0)), rec(recLabelSST, cellHdr(0, 1, 15), u32(1))))
	add("datemode-2", one(g8(rec(recDateMode, u16(2))), rec(recNumber, cellHdr(0, 0, 15), f64(1))))
	add("palette-3", one(g8(rec(recPalette, u16(2), []byte{1, 2, 3, 0}, []byte{4, 5, 6})), rec(recSheetExt, make([]byte, 16), u32(9))))
	add("mulrk-no-last", one(g8(), rec(recMulRK, u16(0, 0), u16(15), rk(rkInt(5, false))), rec(recMulRK, u16(1, 0), u16(15), rk(rkInt(6, false)), u16(15), rk(rkInt(7, false)))))
	add("sst-huge-count", one(g8(rec(recSST, u32(1), u32(0x7FFFFFFF), ustr("a"))), rec(recLabelSST, cellHdr(0, 0, 15), u32(0))))

	// Styles: fonts, formats, every XF bit, a palette.
	fonts := [][]byte{
		fontRec("Arial", 200, false, false, 0x7FFF, 0),
		fontRec("Times", 240, true, true, 10, 1),
		rec(recFont, u16(180, 0x08, 12, 400, 0), []byte{2, 0, 0, 0}, sustr("Courier")),
		fontRec("Verdana", 0, false, false, 64, 0x21),
		fontRec("", 220, false, false, 3, 0x22),
		fontRec("Wide", 200, false, false, 63, 0x05),
	}
	formats := [][]byte{
		rec(recFormat, u16(164), ustr("0.000")),
		rec(recFormat, u16(165), ustr("yyyy-mm-dd")),
		rec(recFormat, u16(14), ustr("d/m/yy")),
		rec(recFormat, u16(166), ustr("[h]:mm")),
		rec(recFormat4, u16(167), ustr("0%")),
	}
	palette := rec(recPalette, u16(3), []byte{0x11, 0x22, 0x33, 0}, []byte{0x44, 0x55, 0x66, 0}, []byte{0x77, 0x88, 0x99, 0})
	var xfs [][]byte
	for i := 0; i < 15; i++ {
		xfs = append(xfs, xfRec8(xfSpec{valign: 2}))
	}
	xfs = append(xfs, xfRec8(xfSpec{valign: 2})) // 15
	for i := 0; i < 8; i++ {
		b1 := uint32(i+1) | uint32(i+2)<<4 | uint32(i+3)<<8 | uint32(i+4)<<12 | uint32(8+i)<<16 | uint32(9+i)<<23 | uint32(i%2)<<30 | uint32(i/2%2)<<31
		b2 := uint32(10+i) | uint32(11+i)<<7 | uint32(12+i)<<14 | uint32(i+5)<<21 | uint32(i*3)<<26
		ifnt := []int{0, 1, 2, 4, 5, 6, 3, 7}[i]
		nf := []int{0, 14, 164, 165, 166, 10, 49, 167}[i]
		prot := []int{1, 0, 3, 2, 1, 1, 0, 1}[i]
		al := byte(i) | byte(i%5)<<4
		if i%3 == 0 {
			al |= 0x08
		}
		xfs = append(xfs, xlsRaw(ifnt, nf, prot, al, byte(i*30), byte(i)|byte(i%2)<<4, b1, b2, (8+i)|(64+i%2)<<7))
	}
	xfs = append(xfs, xlsRaw(0, 0, 1, 0x77, 255, 0x1F, 0xFFFFFFFF, 0xFFFFFFFF, 0xFFFF))
	var styled [][]byte
	for i := 0; i < 25; i++ {
		styled = append(styled, rec(recNumber, cellHdr(i/5, i%5, i), f64(45000.5+float64(i))))
	}
	styled = append(styled, rec(recDateMode, u16(0)))
	globals := append(append(append(fonts, formats...), palette), xfs...)
	add("styles", one(globals, styled...))
	add("styles-1904", one(append(globals, rec(recDateMode, u16(1))), styled...))
	add("no-styles", one(nil, rec(recNumber, cellHdr(0, 0, 15), f64(1)), rec(recLabel, cellHdr(1, 1, 0), ustr("x"))))
	add("fonts-only", one([][]byte{fontRec("Calibri", 220, false, false, 8, 0)}, rec(recNumber, cellHdr(0, 0, 0), f64(1))))
	add("palette-long", one(g8(rec(recPalette, append(u16(60), bytes.Repeat([]byte{1, 2, 3, 0}, 60)...))), rec(recSheetExt, make([]byte, 16), u32(20))))

	// Sheet facts.
	add("facts", one(g8(xlsRaw(1, 0, 1, 0, 0, 0, 0, 0, 0)),
		rec(recRow, u16(0, 0, 5, 600, 0, 0), u16(0x20), u16(0)),
		rec(recRow, u16(3, 0, 5, 0x8000|300, 0, 0), u16(0x80), u16(16)),
		rec(recRow, u16(4, 0, 5, 255, 0, 0), u16(0xA0), u16(0xF010)),
		rec(recRow, u16(5, 0, 5, 255, 0, 0), u16(0x80)),
		rec(recRow, u16(65535, 0, 1, 255, 0, 0), u16(0), u16(0)),
		rec(recColInfo, u16(0, 2, 3000, 16, 1, 0)),
		rec(recColInfo, u16(4, 4, 0, 15, 0, 0)),
		rec(recColInfo, u16(5, 5, 512, 0, 0, 0)),
		rec(recColInfo, u16(250, 400, 256, 16, 1, 0)),
		rec(recColInfo, u16(300, 400, 256, 16, 1, 0)),
		rec(recColInfo, u16(1, 1)),
		rec(recMergedCells, u16(5), u16(0, 1, 0, 1), u16(2, 2, 2, 2), u16(3, 2, 0, 0), u16(0, 0, 3, 1), u16(0, 0, 250, 256)),
		rec(recMergedCells, u16(9), u16(6, 7, 0, 3)),
		rec(recMergedCells, []byte{1}),
		rec(recDefRowHeight, u16(0, 315)),
		rec(recDefColWidth, u16(10)),
		rec(recWindow2, u16(0x0008|0x0002)),
		rec(recPane, u16(2, 3)),
		rec(recSheetExt, make([]byte, 16), u32(10)),
		rec(recNumber, cellHdr(1, 1, 15), f64(1)),
		rec(recBlank, cellHdr(6, 6, 15)),
	))
	add("facts-2", one(g8(),
		rec(recStdWidth, u16(2560)),
		rec(recDefColWidth, u16(12)),
		rec(recWindow2, u16(0)),
		rec(recPane, u16(1, 1)),
		rec(recSheetExt, make([]byte, 16), u32(0x7F)),
		rec(recSheetExt, make([]byte, 16), u32(64)),
		rec(recDefRowHeight, u16(1)),
		rec(recNumber, cellHdr(0, 0, 15), f64(1)),
	))
	add("facts-3", one(g8(), rec(recSheetExt, make([]byte, 16), u32(0x85)), rec(recSheetExt, make([]byte, 19)), rec(recWindow2, []byte{1}), rec(recPane, u16(1)), rec(recStdWidth, []byte{1}), rec(recDefColWidth, []byte{1}), rec(recDefRowHeight, u16(1))))

	// The sheet list: visibility, chart and VBA sheets, embedded substreams.
	add("sheets", biff8Stream(g8(), []tsheet{
		{name: "Visible", records: [][]byte{rec(recNumber, cellHdr(0, 0, 15), f64(1)), bof(0x0600, bofChart), rec(recNumber, cellHdr(5, 5, 15), f64(9)), bof(0x0600, bofChart), eof(), eof(), rec(recNumber, cellHdr(1, 0, 15), f64(2))}},
		{name: "Hidden", state: 1},
		{name: "VeryHidden", state: 2},
		{name: "State3", state: 3},
		{name: "Chart", kind: sheetKindChart, records: [][]byte{rec(recNumber, cellHdr(0, 0, 15), f64(1))}},
		{name: "Module", kind: sheetKindVBA},
		{name: "Grün ☃", state: 0x81},
	}))
	noEOF := biff8Stream(g8(), []tsheet{{name: "Cut", records: [][]byte{rec(recNumber, cellHdr(0, 0, 15), f64(1))}}})
	add("sheet-no-eof", noEOF[:len(noEOF)-4])
	add("too-large", one(g8(), rec(recNumber, cellHdr(65535, 0, 15), f64(1)), rec(recNumber, cellHdr(0, 200, 15), f64(1))))
	add("large-ok", one(g8(), rec(recNumber, cellHdr(32767, 0, 15), f64(1)), rec(recNumber, cellHdr(0, 255, 15), f64(1))))
	add("encrypted", one(g8(rec(recFilePass, u16(1)))))
	add("codepage-short", one(g8(rec(recCodePage, []byte{1}), rec(recDateMode, []byte{1})), rec(recNumber, cellHdr(0, 0, 15), f64(1))))

	// BIFF5: byte strings through the code page, the 16-byte XF.
	b5 := func(cp int, enc func(string) []byte, extra ...[]byte) []byte {
		globals := [][]byte{
			rec(recCodePage, u16(cp)),
			rec(recFont, u16(200, 0, 0x7FFF, 400, 0), []byte{0, 0, 0, 0}, bstr(1, enc("Arial"))),
			rec(recFont, u16(240, 2, 10, 700, 0), []byte{1, 0, 0, 0}, bstr(1, enc("Тимес"))),
			rec(recFormat4, u16(164), bstr(1, enc("0.0"))),
			rec(recFormat, u16(165), bstr(1, enc("dd/mm/yyyy"))),
		}
		for i := 0; i < 16; i++ {
			globals = append(globals, xf5(0, 0, 1, 0x20, 0, 0))
		}
		for i := 0; i < 4; i++ {
			globals = append(globals, xf5(1, []int{164, 165, 14, 0}[i], i, i|i<<4|i<<8|0x08, uint32(8+i)|uint32(9+i)<<7|uint32(i+1)<<16|uint32(i+1)<<22|uint32(10+i)<<25, uint32(i+1)|uint32(i+2)<<3|uint32(i+3)<<6|uint32(11+i)<<9|uint32(12+i)<<16|uint32(13+i)<<23))
		}
		globals = append(globals, extra...)
		records := [][]byte{
			rec(recLabel, cellHdr(0, 0, 16), bstr(2, enc("Привет"))),
			rec(recRString, cellHdr(0, 1, 17), bstr(2, enc("рич")), []byte{0}),
			formulaRec(0, 2, 18, fresult(0, 0)), rec(recString, bstr(2, enc("строка"))),
			rec(recNumber, cellHdr(1, 0, 16), f64(1.5)),
			rec(recNumber, cellHdr(1, 1, 17), f64(40000)),
			rec(recNumber, cellHdr(1, 2, 18), f64(40000)),
			rec(recNumber, cellHdr(1, 3, 19), f64(7)),
			rec(recLabel, cellHdr(2, 0, 16), u16(50), enc("short")),
			rec(recNumber, cellHdr(3, 0, 20), f64(1)),
			rec(recNumber, cellHdr(3, 1, 21), f64(1)),
		}
		return biffStream(0x0500, globals, []tsheet{{name: "Лист", records: records}}, func(n string) []byte { return bstr(1, enc(n)) })
	}
	cp1251 := func(s string) []byte {
		var b []byte
		for _, r := range s {
			switch {
			case r < 0x80:
				b = append(b, byte(r))
			case r >= 'А' && r <= 'я':
				b = append(b, byte(r-'А'+0xC0))
			default:
				b = append(b, '?')
			}
		}
		return b
	}
	add("biff5-1251", b5(1251, cp1251, xf5(0, 0, 1, 0, 0x21<<16|3|4<<7, 0), xf5(0, 0, 1, 0, 0x02<<16|3|4<<7, 0)))
	sjis := func(s string) []byte { b, _ := japanese.ShiftJIS.NewEncoder().Bytes([]byte(s)); return b }
	add("biff5-932", b5(932, sjis, rec(recBoundSheet, u32(0), []byte{0, 6}, bstr(1, sjis("モジュール")))))
	gbk := func(s string) []byte { b, _ := simplifiedchinese.GBK.NewEncoder().Bytes([]byte(s)); return b }
	add("biff5-936", b5(936, gbk))
	add("biff5-unknown-cp", b5(4242, cp1251))
	add("biff5-1252", b5(1252, func(s string) []byte { return []byte{0x80, 0x81, 0x8D, 0xE9, 'a'} }))

	// Errors of the stream.
	add("biff2", append(rec(recBOF2, u16(2, 0x10)), eof()...))
	add("biff3", append(rec(recBOF3, u16(3, 0x10)), eof()...))
	add("biff4", append(rec(recBOF4, u16(4, 0x10)), eof()...))
	add("bof-v7", append(rec(recBOF, u16(0x0700, 5)), eof()...))
	add("bof-v0", append(rec(recBOF, u16(0, 5)), eof()...))
	add("not-bof", append(rec(0x1234, u16(1, 2)), eof()...))
	add("short", []byte{0x09, 0x08, 0, 0, 0})
	add("empty", nil)
	add("no-eof", bof(0x0600, bofGlobals))
	add("rec-past-end", append(bof(0x0600, bofGlobals), 0x31, 0, 0xFF, 0))
	add("continue-past-end", append(append(bof(0x0600, bofGlobals), rec(recSST, u32(0), u32(0))...), 0x3C, 0, 0x40, 0))
	add("sheet-offset-out", append(append(bof(0x0600, bofGlobals), rec(recBoundSheet, u32(99999), []byte{0, 0}, sustr("S"))...), eof()...))
	add("sheet-not-bof", append(append(bof(0x0600, bofGlobals), rec(recBoundSheet, u32(0x1C), []byte{0, 0}, sustr("S"))...), eof()...))
	add("sheet-offset-mid", append(append(bof(0x0600, bofGlobals), rec(recBoundSheet, u32(3), []byte{0, 0}, sustr("S"))...), eof()...))
	add("boundsheet-short", one(g8(rec(recBoundSheet, u32(1), []byte{0}))))
	add("font-short", one([][]byte{rec(recFont, u16(1, 2))}))
	add("xf-short", one([][]byte{rec(recXF, u16(1, 2, 3))}))
	add("xf5-short", biffStream(0x0500, [][]byte{rec(recXF, u16(1, 2, 3, 4), u32(1))}, nil, nil))
	return out
}

// xlsMutants are seeded changes of a stream: cuts, changed bytes, and
// changed record lengths.
func xlsMutants(stream []byte, seed int64, n int) [][]byte {
	if len(stream) == 0 {
		return nil
	}
	r := rand.New(rand.NewSource(seed))
	var starts []int
	for p := 0; p+4 <= len(stream); {
		starts = append(starts, p)
		p += 4 + int(binary.LittleEndian.Uint16(stream[p+2:]))
	}
	var out [][]byte
	for i := 0; i < n; i++ {
		m := append([]byte(nil), stream...)
		switch i % 4 {
		case 0:
			m = m[:r.Intn(len(m))]
		case 1, 2:
			for k := 0; k <= r.Intn(3); k++ {
				m[r.Intn(len(m))] = byte(r.Intn(256))
			}
		case 3:
			if len(starts) > 0 {
				p := starts[r.Intn(len(starts))]
				if p+4 <= len(m) {
					binary.LittleEndian.PutUint16(m[p+2:], uint16(r.Intn(64)))
				}
			}
		}
		out = append(out, m)
	}
	return out
}

// xlsTranscript is IsXLS and the dump. A dump past 1 MiB (the grid at the
// cell cap) is kept as its length and FNV-1a hash.
func xlsTranscript(data []byte) string {
	wb, err := OpenBytes(context.Background(), data)
	d := portDump(wb, err)
	if len(d) > 1<<20 {
		h := uint64(14695981039346656037)
		for i := 0; i < len(d); i++ {
			h = (h ^ uint64(d[i])) * 1099511628211
		}
		d = fmt.Sprintf("big %d %016x\n", len(d), h)
	}
	return fmt.Sprintf("isxls=%t\n", IsXLS(data)) + d
}

func TestRecordXLS(t *testing.T) {
	dir := os.Getenv("OMNIDOC_RECORD_DIR")
	if dir == "" {
		t.Skip("OMNIDOC_RECORD_DIR not set")
	}
	type xcase struct {
		name string
		data []byte
	}
	var cases []xcase
	samples, _ := filepath.Glob("../../testdata/xls/*.xls")
	for _, f := range samples {
		data, err := os.ReadFile(f)
		if err != nil {
			t.Fatal(err)
		}
		name := filepath.Base(f)
		cases = append(cases, xcase{"sample/" + name, data})
		c, err := cfb.Open(data)
		if err != nil {
			t.Fatal(err)
		}
		stream, err := c.ReadStream("Workbook")
		if err != nil {
			t.Fatal(err)
		}
		for i, m := range xlsMutants(stream, int64(len(name)*7919), 64) {
			cases = append(cases, xcase{fmt.Sprintf("sample/%s/m%d", name, i), xlsFile(m)})
		}
		r := rand.New(rand.NewSource(int64(len(name))))
		for i := 0; i < 16; i++ {
			m := append([]byte(nil), data...)
			m[r.Intn(min(len(m), 2048))] = byte(r.Intn(256))
			cases = append(cases, xcase{fmt.Sprintf("sample/%s/file%d", name, i), m})
		}
	}
	for k, s := range xlsStreams() {
		cases = append(cases, xcase{"crafted/" + s.name, xlsFile(s.stream)})
		if s.name == "large-ok" {
			continue // each mutant is a second 2^23-cell grid
		}
		for i, m := range xlsMutants(s.stream, int64(k+1), 24) {
			cases = append(cases, xcase{fmt.Sprintf("crafted/%s/m%d", s.name, i), xlsFile(m)})
		}
	}
	one := xlsStreams()[0].stream
	cases = append(cases,
		xcase{"container/not-cfb", []byte("not a compound file at all, just text")},
		xcase{"container/empty", nil},
		xcase{"container/other-stream", cfbtest.Build(false, []cfbtest.Stream{{Path: []string{"Other"}, Data: one}})},
		xcase{"container/encrypted-package", cfbtest.Build(false, []cfbtest.Stream{{Path: []string{"EncryptedPackage"}, Data: []byte{1, 2, 3}}})},
		xcase{"container/book", cfbtest.Build(false, []cfbtest.Stream{{Path: []string{"Book"}, Data: one}})},
		xcase{"container/both", cfbtest.Build(false, []cfbtest.Stream{{Path: []string{"Book"}, Data: []byte{1}}, {Path: []string{"Workbook"}, Data: one}})},
		xcase{"container/v4", cfbtest.Build(true, []cfbtest.Stream{{Path: []string{"Workbook"}, Data: one}})},
		xcase{"container/signature-only", cfbtest.Signature},
	)
	var buf bytes.Buffer
	buf.WriteString("XLSR1\x00\x00\x00")
	for _, c := range cases {
		portWriteRecord(&buf, []byte(c.name))
		portWriteRecord(&buf, c.data)
		portWriteRecord(&buf, []byte(xlsTranscript(c.data)))
	}
	if err := os.WriteFile(filepath.Join(dir, "xls.bin"), buf.Bytes(), 0o644); err != nil {
		t.Fatal(err)
	}
	t.Logf("xls.bin: %d cases", len(cases))
}

// xlsCodePages are the CODEPAGE values the decoder knows, and others.
var xlsCodePages = []uint16{437, 850, 852, 855, 858, 860, 862, 863, 865, 866, 874, 932, 936, 949, 950,
	1250, 1251, 1252, 1253, 1254, 1255, 1256, 1257, 1258, 10000, 32768, 10007, 367, 32769, 0, 1200, 65001, 65535}

func TestRecordXLSCodePages(t *testing.T) {
	dir := os.Getenv("OMNIDOC_RECORD_DIR")
	if dir == "" {
		t.Skip("OMNIDOC_RECORD_DIR not set")
	}
	all := make([]byte, 256)
	for i := range all {
		all[i] = byte(i)
	}
	text := []string{"日本語のテキスト、ｶﾀｶﾅ", "中文文本，简体", "한국어 텍스트", "繁體中文字", "abc 123"}
	encoders := [][]byte{}
	for _, s := range text {
		for _, e := range []interface{ Bytes([]byte) ([]byte, error) }{
			japanese.ShiftJIS.NewEncoder(), simplifiedchinese.GBK.NewEncoder(), simplifiedchinese.GB18030.NewEncoder(),
			korean.EUCKR.NewEncoder(), traditionalchinese.Big5.NewEncoder(),
		} {
			if b, err := e.Bytes([]byte(s)); err == nil {
				encoders = append(encoders, b)
			}
		}
	}
	r := rand.New(rand.NewSource(1))
	var buf bytes.Buffer
	buf.WriteString("XLSCP1\x00\x00")
	n := 0
	for _, cp := range xlsCodePages {
		inputs := [][]byte{all, nil}
		inputs = append(inputs, encoders...)
		for i := 0; i < 300; i++ {
			b := make([]byte, 1+r.Intn(8))
			for k := range b {
				b[k] = byte(r.Intn(256))
				if r.Intn(3) == 0 {
					b[k] = byte(0x80 + r.Intn(128))
				}
			}
			inputs = append(inputs, b)
		}
		if cp == 932 || cp == 936 || cp == 949 || cp == 950 {
			for lead := 0x80; lead < 0x100; lead++ {
				for trail := 0; trail < 0x100; trail++ {
					inputs = append(inputs, []byte{byte(lead), byte(trail)})
				}
			}
		}
		for _, in := range inputs {
			portWriteRecord(&buf, u16(int(cp)))
			portWriteRecord(&buf, in)
			portWriteRecord(&buf, []byte(decodeBytes(codePageDecoder(cp), in)))
			n++
		}
	}
	if err := os.WriteFile(filepath.Join(dir, "xls-cp.bin"), buf.Bytes(), 0o644); err != nil {
		t.Fatal(err)
	}
	t.Logf("xls-cp.bin: %d inputs", n)
}

// xlsSingleByte are the single-byte code pages of codePageDecoder, by the
// Rust table name.
var xlsSingleByte = []struct {
	name string
	cp   uint16
}{
	{"CP437", 437}, {"CP850", 850}, {"CP852", 852}, {"CP855", 855}, {"CP858", 858}, {"CP860", 860},
	{"CP862", 862}, {"CP863", 863}, {"CP865", 865}, {"CP866", 866}, {"WINDOWS_874", 874},
	{"WINDOWS_1250", 1250}, {"WINDOWS_1251", 1251}, {"WINDOWS_1252", 1252}, {"WINDOWS_1253", 1253},
	{"WINDOWS_1254", 1254}, {"WINDOWS_1255", 1255}, {"WINDOWS_1256", 1256}, {"WINDOWS_1257", 1257},
	{"WINDOWS_1258", 1258}, {"MACINTOSH", 10000}, {"MACINTOSH_CYRILLIC", 10007},
}

func TestGenXLSCodePageTables(t *testing.T) {
	out := os.Getenv("OMNIDOC_GEN_XLS_TABLES")
	if out == "" {
		t.Skip("OMNIDOC_GEN_XLS_TABLES not set")
	}
	var b strings.Builder
	b.WriteString("//! The single-byte code pages of Go `golang.org/x/text/encoding/charmap`\n")
	b.WriteString("//! that `codePageDecoder` uses: the character of each byte (U+FFFD where\n")
	b.WriteString("//! the code page has none). Generated by `TestGenXLSCodePageTables` in\n")
	b.WriteString("//! `pkg/xls/portxls_test.go`; do not edit.\n\n")
	for _, cp := range xlsSingleByte {
		fmt.Fprintf(&b, "pub(crate) const %s: [u16; 256] = [\n", cp.name)
		dec := codePageDecoder(cp.cp)
		for i := 0; i < 256; i++ {
			s, err := dec.Bytes([]byte{byte(i)})
			rs := []rune(string(s))
			if err != nil || len(rs) != 1 || rs[0] > 0xFFFF {
				t.Fatalf("%s byte %#x: %q %v", cp.name, i, s, err)
			}
			// Twelve to a line, the layout of rustfmt.
			if i%12 == 0 {
				b.WriteString("   ")
			}
			fmt.Fprintf(&b, " 0x%04X,", rs[0])
			if i%12 == 11 || i == 255 {
				b.WriteString("\n")
			}
		}
		b.WriteString("];\n\n")
	}
	if err := os.WriteFile(out, []byte(strings.TrimRight(b.String(), "\n")+"\n"), 0o644); err != nil {
		t.Fatal(err)
	}
}

var _ = sort.Ints
var _ = hex.EncodeToString
var _ = strconv.Itoa
