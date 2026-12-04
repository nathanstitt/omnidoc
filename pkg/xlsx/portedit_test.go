package xlsx

// Differential cases for the Rust XLSX editor (rust/crates/xlsx,
// tests/edit.rs). Each case opens a workbook with Edit (or New), runs a
// script of edit operations, and records the result of each operation, the
// parts of the saved package, and the reader dump of the saved package.
//
//	OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/xlsx -run TestRecordXLSXEdit
//
// The script interpreter finds the sheet again for each operation, so a
// renamed sheet is followed by the "sheet" operation of the script.

import (
	"archive/zip"
	"bytes"
	"context"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"sort"
	"strconv"
	"strings"
	"testing"
	"time"

	genxlsx "github.com/nathanstitt/omnidoc/testdata/gen/xlsx"
)

type editCase struct {
	name string
	data []byte // nil: New()
	ops  [][]string
}

func editAtoi(s string) int {
	n, err := strconv.Atoi(s)
	if err != nil {
		panic(err)
	}
	return n
}

func editFloat(s string) float64 {
	f, err := strconv.ParseFloat(s, 64)
	if err != nil {
		panic(err)
	}
	return f
}

func editStrPtr(s string) *string { return &s }

// editPatch parses "key=value;…" into a StylePatch. A key that is absent is
// a nil leaf.
func editPatch(spec string) StylePatch {
	var p StylePatch
	font := func() *FontPatch {
		if p.Font == nil {
			p.Font = &FontPatch{}
		}
		return p.Font
	}
	fill := func() *FillPatch {
		if p.Fill == nil {
			p.Fill = &FillPatch{}
		}
		return p.Fill
	}
	align := func() *AlignmentPatch {
		if p.Alignment == nil {
			p.Alignment = &AlignmentPatch{}
		}
		return p.Alignment
	}
	border := func() *BorderPatch {
		if p.Border == nil {
			p.Border = &BorderPatch{}
		}
		return p.Border
	}
	edge := func(v string) *EdgePatch {
		if v == "clear" {
			return &EdgePatch{Clear: true}
		}
		e := &EdgePatch{}
		st, col, _ := strings.Cut(v, "/")
		if st != "-" {
			e.Style = editStrPtr(st)
		}
		if col != "" && col != "-" {
			e.Color = editStrPtr(col)
		}
		if col == "~" {
			e.Color = editStrPtr("")
		}
		return e
	}
	for _, kv := range strings.Split(spec, ";") {
		if kv == "" {
			continue
		}
		k, v, _ := strings.Cut(kv, "=")
		b := v == "1"
		switch k {
		case "font":
			font()
		case "bold":
			font().Bold = &b
		case "italic":
			font().Italic = &b
		case "strike":
			font().Strike = &b
		case "u":
			font().Underline = editStrPtr(v)
		case "size":
			f := editFloat(v)
			font().Size = &f
		case "name":
			font().Name = editStrPtr(v)
		case "color":
			font().Color = editStrPtr(v)
		case "fill":
			fill()
		case "pattern":
			fill().Pattern = editStrPtr(v)
		case "fg":
			fill().Fg = editStrPtr(v)
		case "bg":
			fill().Bg = editStrPtr(v)
		case "align":
			align()
		case "h":
			align().Horizontal = editStrPtr(v)
		case "v":
			align().Vertical = editStrPtr(v)
		case "wrap":
			align().WrapText = &b
		case "border":
			border()
		case "top":
			border().Top = edge(v)
		case "right":
			border().Right = edge(v)
		case "bottom":
			border().Bottom = edge(v)
		case "left":
			border().Left = edge(v)
		case "numfmt":
			p.NumFmt = editStrPtr(v)
		default:
			panic("patch key " + k)
		}
	}
	return p
}

// editStyle parses "key=value;…" into a whole Style.
func editStyle(spec string) Style {
	var st Style
	color := func(v string) Color {
		var c Color
		switch {
		case strings.HasPrefix(v, "i"):
			n := editAtoi(v[1:])
			c.Indexed = &n
		case strings.HasPrefix(v, "t"):
			th, tint, _ := strings.Cut(v[1:], ",")
			n := editAtoi(th)
			c.Theme = &n
			if tint != "" {
				c.Tint = editFloat(tint)
			}
		case v == "auto":
			c.Auto = true
		default:
			c.RGB = v
		}
		return c
	}
	edge := func(v string) Edge {
		s, c, _ := strings.Cut(v, "/")
		e := Edge{Style: s}
		if c != "" {
			e.Color = color(c)
		}
		return e
	}
	for _, kv := range strings.Split(spec, ";") {
		if kv == "" {
			continue
		}
		k, v, _ := strings.Cut(kv, "=")
		b := v == "1"
		switch k {
		case "bold":
			st.Font.Bold = b
		case "italic":
			st.Font.Italic = b
		case "strike":
			st.Font.Strike = b
		case "u":
			st.Font.Underline = v
		case "size":
			st.Font.Size = editFloat(v)
		case "name":
			st.Font.Name = v
		case "color":
			st.Font.Color = color(v)
		case "pattern":
			st.Fill.Pattern = v
		case "fg":
			st.Fill.Fg = color(v)
		case "bg":
			st.Fill.Bg = color(v)
		case "h":
			st.Alignment.Horizontal = v
		case "v":
			st.Alignment.Vertical = v
		case "wrap":
			st.Alignment.WrapText = b
		case "indent":
			st.Alignment.Indent = editAtoi(v)
		case "rot":
			st.Alignment.TextRotation = editAtoi(v)
		case "shrink":
			st.Alignment.ShrinkToFit = b
		case "top":
			st.Border.Top = edge(v)
		case "right":
			st.Border.Right = edge(v)
		case "bottom":
			st.Border.Bottom = edge(v)
		case "left":
			st.Border.Left = edge(v)
		case "diag":
			st.Border.Diagonal = edge(v)
		case "up":
			st.Border.DiagonalUp = b
		case "down":
			st.Border.DiagonalDown = b
		case "numfmtid":
			st.NumFmtID = editAtoi(v)
		case "numfmt":
			st.NumFmt = v
		case "prot":
			l, h, _ := strings.Cut(v, "/")
			st.Protection = &Protection{Locked: l == "1", Hidden: h == "1"}
		default:
			panic("style key " + k)
		}
	}
	return st
}

func editValue(kind, v string) Value {
	switch kind {
	case "n":
		return Value{Kind: KindNumber, F: editFloat(v)}
	case "s":
		return Value{Kind: KindString, S: v}
	case "b":
		return Value{Kind: KindBool, B: v == "1"}
	case "d":
		return Value{Kind: KindDate, F: editFloat(v)}
	case "e":
		return Value{Kind: KindError, S: v}
	}
	return Value{}
}

func editRanges(spec string) []Range {
	var out []Range
	for _, r := range strings.Split(spec, ",") {
		if r == "" {
			continue
		}
		rg, err := ParseRange(r)
		if err != nil {
			panic(err)
		}
		out = append(out, rg)
	}
	return out
}

func editRange(r Range) string {
	return fmt.Sprintf("%s(%d,%d,%d,%d)", r.String(), r.StartRow, r.StartCol, r.EndRow, r.EndCol)
}

func editCellData(c CellData) string {
	return fmt.Sprintf("%s f=%s s=%d", portValue(c.Value), portHex(c.Formula), c.StyleID)
}

func editErr(err error) string {
	if err == nil {
		return "ok"
	}
	return "err " + portHex(err.Error())
}

// editRun runs one operation; a Go panic is recorded as "panic".
// editState is the state of a script: the current sheet and the values
// that the "cf.", "af." and "hl." operations build.
type editState struct {
	cur   string
	cfs   []ConditionalFormatting
	af    *AutoFilter
	links []Hyperlink
	pt    *PivotTable
	dns   []DefinedName
}

func editRun(f *File, st *editState, op []string) (out string) {
	defer func() {
		if r := recover(); r != nil {
			out = "panic"
		}
	}()
	a := op[1:]
	i := func(k int) int { return editAtoi(a[k]) }
	fl := func(k int) float64 { return editFloat(a[k]) }
	bo := func(k int) bool { return a[k] == "1" }
	switch op[0] {
	case "names":
		return portHex(strings.Join(f.SheetNames(), "\x00"))
	case "date1904":
		return strconv.FormatBool(f.Date1904())
	case "font":
		return portFont(f.DefaultFont())
	case "sheet":
		st.cur = a[0]
		_, err := f.Sheet(a[0])
		return editErr(err)
	case "add":
		s, err := f.AddSheet(a[0])
		if err == nil {
			st.cur = s.Name()
		}
		return editErr(err)
	case "delete":
		return editErr(f.DeleteSheet(a[0]))
	case "move":
		return editErr(f.MoveSheet(a[0], i(1)))
	case "save":
		return editSaved(f)
	case "parts":
		return editParts(f, a[0])
	case "pivots":
		var b strings.Builder
		for _, pt := range f.PivotTables() {
			b.WriteString(" " + editPivot(pt))
		}
		return b.String()
	case "pv.new":
		st.pt = &PivotTable{Name: a[0], SourceSheet: a[1], SourceRange: a[2], TargetSheet: a[3], Location: a[4]}
		return "-"
	case "pv.copy":
		pts := f.PivotTables()
		if i(0) >= len(pts) {
			st.pt = nil
			return "none"
		}
		pt := pts[i(0)]
		st.pt = &pt
		return "-"
	case "pv.list":
		var l []string
		if a[1] != "" {
			l = strings.Split(a[1], "~")
		}
		switch a[0] {
		case "cache":
			st.pt.CacheFields = l
		case "rows":
			st.pt.Rows = l
		case "cols":
			st.pt.Cols = l
		case "filters":
			st.pt.Filters = l
		}
		return "-"
	case "pv.val":
		st.pt.Values = append(st.pt.Values, PivotValueField{Field: a[0], Aggregation: a[1], DisplayName: a[2], NumFmt: a[3]})
		return "-"
	case "pv.clrval":
		st.pt.Values = nil
		return "-"
	case "pv.opt":
		editPivotOpt(st.pt, a[0], a[1])
		return "-"
	case "pv.add":
		pt := *st.pt
		st.pt = nil
		return editErr(f.AddPivotTable(pt))
	case "pv.readd":
		pts := f.PivotTables()
		out := "rm " + editErr(f.RemovePivotTables())
		for _, pt := range pts {
			out += " " + editErr(f.AddPivotTable(pt))
		}
		return out
	case "pvrm":
		return editErr(f.RemovePivotTables())
	case "dnames":
		var b strings.Builder
		for _, d := range f.DefinedNames() {
			fmt.Fprintf(&b, " [%s %s %s %t]", portHex(d.Name), portHex(d.RefersTo), portIntPtr(d.LocalSheet), d.Hidden)
		}
		return b.String()
	case "dn.add":
		d := DefinedName{Name: a[0], RefersTo: a[1], Hidden: a[3] == "1"}
		if a[2] != "-" {
			n := editAtoi(a[2])
			d.LocalSheet = &n
		}
		st.dns = append(st.dns, d)
		return "-"
	case "dn.copy":
		st.dns = f.DefinedNames()
		return "-"
	case "dn.set":
		dns := st.dns
		st.dns = nil
		return editErr(f.SetDefinedNames(dns))
	}
	s, err := f.Sheet(st.cur)
	if err != nil {
		return "no sheet " + editErr(err)
	}
	switch op[0] {
	case "setname":
		err := s.SetName(a[0])
		if err == nil {
			st.cur = a[0]
		}
		return editErr(err)
	case "vis":
		return strconv.Itoa(int(s.Visibility()))
	case "setvis":
		return editErr(s.SetVisibility(Visibility(i(0))))
	case "tab":
		return portHex(s.TabColorRGB())
	case "settab":
		s.SetTabColor(a[0])
	case "frozen":
		r, c := s.Frozen()
		return fmt.Sprintf("%d %d", r, c)
	case "setfrozen":
		s.SetFrozen(i(0), i(1))
	case "grid":
		return strconv.FormatBool(s.ShowGridLines())
	case "setgrid":
		s.SetShowGridLines(bo(0))
	case "drh":
		return portF(s.DefaultRowHeight())
	case "dcw":
		return portF(s.DefaultColWidth())
	case "setdrh":
		return editErr(s.SetDefaultRowHeight(fl(0)))
	case "setdcw":
		return editErr(s.SetDefaultColWidth(fl(0)))
	case "merges":
		var parts []string
		for _, r := range s.Merges() {
			parts = append(parts, editRange(r))
		}
		return strings.Join(parts, " ")
	case "setmerges":
		s.SetMerges(editRanges(a[0]))
	case "dim":
		r, ok := s.Dimension()
		if !ok {
			return "none"
		}
		return editRange(r)
	case "setdim":
		s.SetDimension(editRanges(a[0])[0])
	case "rowh":
		h, ok := s.RowHeight(i(0))
		return fmt.Sprintf("%s %t", portF(h), ok)
	case "setrowh":
		s.SetRowHeight(i(0), fl(1))
	case "clrrowh":
		s.ClearRowHeight(i(0))
	case "rowhid":
		return strconv.FormatBool(s.RowHidden(i(0)))
	case "setrowhid":
		return editErr(s.SetRowHidden(i(0), bo(1)))
	case "colw":
		w, ok := s.ColWidth(i(0))
		return fmt.Sprintf("%s %t", portF(w), ok)
	case "setcolw":
		s.SetColWidth(i(0), fl(1))
	case "clrcolw":
		s.ClearColWidth(i(0))
	case "colhid":
		return strconv.FormatBool(s.ColHidden(i(0)))
	case "setcolhid":
		return editErr(s.SetColHidden(i(0), bo(1)))
	case "str":
		return editErr(s.SetString(i(0), i(1), a[2]))
	case "num":
		return editErr(s.SetNumber(i(0), i(1), fl(2)))
	case "bool":
		return editErr(s.SetBool(i(0), i(1), bo(2)))
	case "date":
		t := time.Date(i(2), time.Month(i(3)), i(4), i(5), i(6), i(7), i(8), time.UTC)
		return editErr(s.SetDate(i(0), i(1), t))
	case "formula":
		return editErr(s.SetFormula(i(0), i(1), a[2], editValue(a[3], a[4])))
	case "clear":
		s.ClearCell(i(0), i(1))
	case "cell":
		return editCellData(s.Cell(i(0), i(1)))
	case "cells":
		var b strings.Builder
		s.Cells(func(r, c int, d CellData) bool {
			fmt.Fprintf(&b, " [%d,%d %s]", r, c, editCellData(d))
			return true
		})
		return b.String()
	case "cellstyle":
		st := s.CellStyle(i(0), i(1))
		return portStyle(&st)
	case "patch":
		return editErr(s.PatchCellStyle(i(0), i(1), editPatch(a[2])))
	case "setstyle":
		return editErr(s.SetCellStyle(i(0), i(1), editStyle(a[2])))
	case "rowstyle":
		st, ok := s.RowStyle(i(0))
		if !ok {
			return "none"
		}
		return portStyle(&st)
	case "patchrow":
		return editErr(s.PatchRowStyle(i(0), editPatch(a[1])))
	case "setrowstyle":
		return editErr(s.SetRowStyle(i(0), editStyle(a[1])))
	case "clrrowstyle":
		s.ClearRowStyle(i(0))
	case "comments":
		return editNotes(s.Comments())
	case "setcomment":
		return editErr(s.SetComment(Comment{Row: i(0), Col: i(1), Author: a[2], Text: a[3]}))
	case "rmcomment":
		return editErr(s.RemoveComment(i(0), i(1)))
	case "links":
		return editLinks(s.Hyperlinks())
	case "hl.add":
		st.links = append(st.links, Hyperlink{Ref: a[0], URL: a[1], Location: a[2], Display: a[3], Tooltip: a[4]})
	case "hl.copy":
		o, err := f.Sheet(a[0])
		if err != nil {
			return editErr(err)
		}
		st.links = o.Hyperlinks()
	case "hl.set":
		links := st.links
		st.links = nil
		return editErr(s.SetHyperlinks(links))
	case "cfs":
		return editCFs(s.ConditionalFormats())
	case "cf.block":
		var ranges []string
		if a[0] != "" {
			ranges = strings.Split(a[0], " ")
		}
		st.cfs = append(st.cfs, ConditionalFormatting{Ranges: ranges})
	case "cf.rule":
		r := CFRule{Type: a[0], Operator: a[1], Text: a[2], StopIfTrue: bo(3), Raw: []byte(a[6])}
		if a[6] == "" {
			r.Raw = nil
		}
		if a[4] != "" {
			r.Formulas = strings.Split(a[4], "~")
		}
		if a[5] != "" {
			sty := editStyle(a[5])
			r.Style = &sty
		}
		last := &st.cfs[len(st.cfs)-1]
		last.Rules = append(last.Rules, r)
	case "cf.copy":
		o, err := f.Sheet(a[0])
		if err != nil {
			return editErr(err)
		}
		st.cfs = o.ConditionalFormats()
	case "cf.set":
		cfs := st.cfs
		st.cfs = nil
		return editErr(s.SetConditionalFormats(cfs))
	case "af":
		return editAF(s.AutoFilter())
	case "af.new":
		st.af = &AutoFilter{Ref: a[0]}
	case "af.col":
		st.af.Columns = append(st.af.Columns, editFilterColumn(a))
	case "af.extra":
		st.af.Extra = append(st.af.Extra, []byte(a[0]))
	case "af.copy":
		o, err := f.Sheet(a[0])
		if err != nil {
			return editErr(err)
		}
		st.af = o.AutoFilter()
	case "af.set":
		af := st.af
		st.af = nil
		return editErr(s.SetAutoFilter(af))
	default:
		panic("op " + op[0])
	}
	return "-"
}

// editFilterColumn parses colId|hidden|kind|a|b|c|d|raw.
func editFilterColumn(a []string) FilterColumn {
	fc := FilterColumn{ColID: editAtoi(a[0]), HiddenButton: a[1] == "1"}
	opt := func(v string) *float64 {
		if v == "" {
			return nil
		}
		f := editFloat(v)
		return &f
	}
	switch a[2] {
	case "filters", "multi":
		if a[3] != "" {
			fc.Values = strings.Split(a[3], "~")
		}
		fc.Blank = a[4] == "1"
		if a[5] != "" {
			for _, g := range strings.Split(a[5], ";") {
				p := strings.Split(g, ",")
				fc.DateGroups = append(fc.DateGroups, DateGroupItem{Year: editAtoi(p[0]), Month: editAtoi(p[1]), Day: editAtoi(p[2]),
					Hour: editAtoi(p[3]), Minute: editAtoi(p[4]), Second: editAtoi(p[5]), Grouping: p[6]})
			}
		}
		if a[2] == "multi" {
			fc.Top10 = &Top10Filter{Val: 10}
		}
	case "custom":
		c := &CustomFilters{And: a[3] == "1"}
		if a[4] != "" {
			for _, x := range strings.Split(a[4], "~") {
				op, v, _ := strings.Cut(x, ":")
				c.Filters = append(c.Filters, CustomFilter{Operator: op, Val: v})
			}
		}
		fc.Custom = c
	case "top10":
		fc.Top10 = &Top10Filter{Bottom: a[3] == "1", Percent: a[4] == "1", Val: editFloat(a[5]), FilterVal: opt(a[6])}
	case "dynamic":
		fc.Dynamic = &DynamicFilter{Type: a[3], Val: opt(a[4]), MaxVal: opt(a[5])}
	case "color":
		c := &ColorFilter{FontColor: a[3] == "1"}
		if a[4] != "" {
			sty := editStyle(a[4])
			c.Style = &sty
		}
		fc.Color = c
	case "icon":
		ic := &IconFilter{IconSet: a[3]}
		if a[4] != "" {
			n := editAtoi(a[4])
			ic.IconID = &n
		}
		fc.Icon = ic
	}
	if len(a) > 7 && a[7] != "" {
		fc.Raw = []byte(a[7])
	}
	return fc
}

func editStylePtr(s *Style) string {
	if s == nil {
		return "-"
	}
	return portStyle(s)
}

func editNotes(cs []Comment) string {
	var b strings.Builder
	for _, c := range cs {
		fmt.Fprintf(&b, " [%d,%d %s %s]", c.Row, c.Col, portHex(c.Author), portHex(c.Text))
	}
	return b.String()
}

func editLinks(hs []Hyperlink) string {
	var b strings.Builder
	for _, h := range hs {
		fmt.Fprintf(&b, " [%s %s %s %s %s]", portHex(h.Ref), portHex(h.URL), portHex(h.Location), portHex(h.Display), portHex(h.Tooltip))
	}
	return b.String()
}

func editCFs(cfs []ConditionalFormatting) string {
	var b strings.Builder
	for _, cf := range cfs {
		var ranges []string
		for _, r := range cf.Ranges {
			ranges = append(ranges, portHex(r))
		}
		fmt.Fprintf(&b, " {cf %s", strings.Join(ranges, ","))
		for _, r := range cf.Rules {
			var fs []string
			for _, f := range r.Formulas {
				fs = append(fs, portHex(f))
			}
			fmt.Fprintf(&b, " (rule %s %s %s %d %t %s [%s] %s)", portHex(r.Type), portHex(r.Operator), portHex(r.Text), r.Priority, r.StopIfTrue, editStylePtr(r.Style), strings.Join(fs, ","), portHex(string(r.Raw)))
		}
		b.WriteString("}")
	}
	return b.String()
}

func editAF(af *AutoFilter) string {
	if af == nil {
		return "none"
	}
	var b strings.Builder
	fmt.Fprintf(&b, "af %s", portHex(af.Ref))
	for _, e := range af.Extra {
		fmt.Fprintf(&b, " (x %s)", portHex(string(e)))
	}
	for _, fc := range af.Columns {
		var vals []string
		for _, v := range fc.Values {
			vals = append(vals, portHex(v))
		}
		fmt.Fprintf(&b, " (fc %d %t [%s] %t %s", fc.ColID, fc.HiddenButton, strings.Join(vals, ","), fc.Blank, portHex(string(fc.Raw)))
		for _, g := range fc.DateGroups {
			fmt.Fprintf(&b, " dg %d %d %d %d %d %d %s", g.Year, g.Month, g.Day, g.Hour, g.Minute, g.Second, portHex(g.Grouping))
		}
		if c := fc.Custom; c != nil {
			fmt.Fprintf(&b, " custom %t", c.And)
			for _, f := range c.Filters {
				fmt.Fprintf(&b, " %s=%s", portHex(f.Operator), portHex(f.Val))
			}
		}
		if t := fc.Top10; t != nil {
			fmt.Fprintf(&b, " top10 %t %t %s %s", t.Bottom, t.Percent, portF(t.Val), portFloatPtr(t.FilterVal))
		}
		if d := fc.Dynamic; d != nil {
			fmt.Fprintf(&b, " dyn %s %s %s", portHex(d.Type), portFloatPtr(d.Val), portFloatPtr(d.MaxVal))
		}
		if c := fc.Color; c != nil {
			fmt.Fprintf(&b, " color %t %s", c.FontColor, editStylePtr(c.Style))
		}
		if ic := fc.Icon; ic != nil {
			fmt.Fprintf(&b, " icon %s %s", portHex(ic.IconSet), portIntPtr(ic.IconID))
		}
		b.WriteString(")")
	}
	return b.String()
}

// editSaved is the saved package: each part in the order of the archive,
// then the reader dump.
func editSaved(f *File) string {
	data, err := f.Save(context.Background())
	if err != nil {
		return editErr(err)
	}
	zr, err := zip.NewReader(bytes.NewReader(data), int64(len(data)))
	if err != nil {
		return "zip " + editErr(err)
	}
	var b strings.Builder
	for _, zf := range zr.File {
		rc, err := zf.Open()
		if err != nil {
			panic(err)
		}
		body, err := io.ReadAll(rc)
		_ = rc.Close()
		if err != nil {
			panic(err)
		}
		fmt.Fprintf(&b, "\n part %s %s", portHex(zf.Name), portHex(string(body)))
	}
	wb, err := OpenBytes(context.Background(), data)
	fmt.Fprintf(&b, "\n dump %s", portDump(wb, err))
	return b.String()
}

// editParts saves and gives the parts whose names contain sub.
func editParts(f *File, sub string) string {
	data, err := f.Save(context.Background())
	if err != nil {
		return editErr(err)
	}
	zr, err := zip.NewReader(bytes.NewReader(data), int64(len(data)))
	if err != nil {
		return "zip " + editErr(err)
	}
	var b strings.Builder
	for _, zf := range zr.File {
		if !strings.Contains(zf.Name, sub) {
			continue
		}
		rc, err := zf.Open()
		if err != nil {
			panic(err)
		}
		body, err := io.ReadAll(rc)
		_ = rc.Close()
		if err != nil {
			panic(err)
		}
		fmt.Fprintf(&b, " [%s %s]", portHex(zf.Name), portHex(string(body)))
	}
	return b.String()
}

// editPkg is a package with the inner XML of the workbook (it names the
// sheets with r:id rId1, rId2, …), the inner XML of each sheet, and a
// styles part when styles is not empty.
func editPkg(wb string, sheets []string, styles string, extra ...[2]string) []byte {
	rels := `<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">`
	parts := [][2]string{
		{"[Content_Types].xml", portCT},
		{"_rels/.rels", portRootRels},
		{"xl/workbook.xml", portWbOpen + wb + `</workbook>`},
	}
	for i, sh := range sheets {
		rels += fmt.Sprintf(`<Relationship Id="rId%d" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet%d.xml"/>`, i+1, i+1)
		parts = append(parts, [2]string{fmt.Sprintf("xl/worksheets/sheet%d.xml", i+1), portWsOpen + sh + `</worksheet>`})
	}
	if styles != "" {
		rels += `<Relationship Id="rId100" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>`
		parts = append(parts, [2]string{"xl/styles.xml", `<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">` + styles + `</styleSheet>`})
	}
	parts = append(parts, [2]string{"xl/_rels/workbook.xml.rels", rels + `</Relationships>`})
	return portZip(append(parts, extra...)...)
}

// editSheets is the <sheets> element of n sheets named A, B, C, …; the
// states give the state attribute of each, "" for none.
func editSheets(states ...string) string {
	b := `<sheets>`
	for i, st := range states {
		attr := ""
		if st != "" {
			attr = ` state="` + st + `"`
		}
		b += fmt.Sprintf(`<sheet name="%c" sheetId="%d" r:id="rId%d"%s/>`, 'A'+i, i+1, i+1, attr)
	}
	return b + `</sheets>`
}

// editTargeted are small cases for single rules, with snapshots of the
// parts after the steps.
func editTargeted() []editCase {
	var cs []editCase
	add := func(name string, data []byte, script string) {
		cs = append(cs, editCase{"t/" + name, data, editOps(script)})
	}
	view := `<sheetViews><sheetView workbookViewId="0"/></sheetViews><sheetData/>`
	add("delete-active-last", editPkg(`<bookViews><workbookView activeTab="1"/></bookViews>`+editSheets("", ""), []string{view, view}, ""),
		"delete|B\nparts|xl/")
	add("delete-active-back", editPkg(`<bookViews><workbookView activeTab="1" firstSheet="2"/></bookViews>`+editSheets("", "", "hidden"), []string{view, view, view}, ""),
		"delete|B\nparts|xl/")
	add("delete-active-first", editPkg(`<bookViews><workbookView activeTab="0"/><workbookView activeTab="x"/></bookViews>`+editSheets("", "hidden", ""), []string{view, view, view}, ""),
		"delete|A\nparts|xl/")
	add("move-bounds", editPkg(editSheets("", ""), []string{view, view}, ""),
		"move|A|2\nmove|A|1\nnames\nmove|A|-1\nmove|B|1\nnames")
	add("defined-negative", editPkg(editSheets("", "", "")+`<definedNames><definedName name="N" localSheetId="-1">A!A1</definedName><definedName name="M" localSheetId="2">C!A1</definedName><definedName name="P" localSheetId="">A!A1</definedName></definedNames>`, []string{view, view, view}, ""),
		"move|A|1\nparts|workbook.xml\ndelete|B\nparts|workbook.xml")
	add("defined-empty", editPkg(editSheets("", "")+`<definedNames/>`, []string{view, view}, ""),
		"move|A|1\nparts|workbook.xml")
	add("defined-last-local", editPkg(editSheets("", "")+`<definedNames><definedName name="_xlnm.Print_Area" localSheetId="1">B!A1</definedName></definedNames>`, []string{view, view}, ""),
		"delete|B\nparts|workbook.xml")
	add("defined-rename-other", editPkg(editSheets("", "", "")+`<definedNames><definedName name="_xlnm.Print_Area" localSheetId="2">A!A1,C!A1,A!B1:A!C2</definedName><definedName name="_xlnm.Print_Area" localSheetId="0">A!A1:A!C2,(A!A1),-A!A1</definedName></definedNames>`, []string{view, view, view}, ""),
		"sheet|A\nsetname|Z Z\nparts|workbook.xml")
	// Feature writers.
	one := editSheets("")
	hlRel := `http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink`
	cmRel := `http://schemas.openxmlformats.org/officeDocument/2006/relationships/comments`
	relsOf := func(rels string) [2]string {
		return [2]string{"xl/worksheets/_rels/sheet1.xml.rels", `<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">` + rels + `</Relationships>`}
	}
	add("hl-same-after-rel", editPkg(one, []string{`<sheetData/>`}, ""),
		"sheet|A\nhl.add|A1|http://x.com/a b|||\nhl.set\nsetcomment|1|1|Ann|n\nhl.add|A1|http://x.com/a b|||\nhl.set\nparts|rels")
	for _, c := range [][2]string{
		{"hl-strict", `<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://purl.oclc.org/ooxml/officeDocument/relationships">`},
		{"hl-not-strict", `<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" x="http://purl.oclc.org/ooxml/officeDocument/relationships">`},
	} {
		add(c[0], editRawSheet(c[1]+`<sheetData/></worksheet>`, ""), "sheet|S\nhl.add|A1|http://a|||\nhl.set\nparts|rels\nparts|sheet1")
	}
	add("hl-url-limits", editPkg(one, []string{`<sheetData/>`}, ""),
		"sheet|A\nhl.add|A1|http://a\x7fb\x01c|||\nhl.set\nparts|rels\n"+
			"hl.add|A1|http://"+strings.Repeat("a", 2072)+"|||\nhl.set\n"+
			"hl.add|A1|http://"+strings.Repeat("a", 2073)+"|||\nhl.set\n"+
			"hl.add|A1|http://"+strings.Repeat("é", 2072)+"|||\nhl.set\n"+
			"hl.add|A1|http://"+strings.Repeat("é", 2073)+"|||\nhl.set\nlinks")
	add("hl-dup-rel-ids", editPkg(one, []string{`<hyperlinks><hyperlink ref="A1" r:id="rId1"/></hyperlinks><sheetData/>`}, "",
		relsOf(`<Relationship Id="rId1" Type="`+hlRel+`" Target="http://first" TargetMode="External"/><Relationship Id="rId1" Type="`+hlRel+`" Target="http://second" TargetMode="External"/>`)),
		"sheet|A\nlinks")
	add("hl-orphan-rels", editPkg(one, []string{`<sheetData/>`}, "",
		relsOf(`<Relationship Id="rId1" Type="`+hlRel+`" Target="http://first" TargetMode="External"/>`)),
		"sheet|A\nlinks\nhl.set\nparts|rels")
	add("cm-two-rels", editPkg(one, []string{`<sheetData/>`}, "",
		relsOf(`<Relationship Id="rId1" Type="`+cmRel+`" Target="../c1.xml"/><Relationship Id="rId2" Type="`+cmRel+`" Target="../c2.xml"/>`),
		[2]string{"xl/c1.xml", `<comments xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><authors><author>a</author></authors><commentList><comment ref="A1" authorId="0"><text><t>one</t></text></comment></commentList></comments>`},
		[2]string{"xl/c2.xml", `<comments xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><authors><author>b</author></authors><commentList><comment ref="B2" authorId="0"><text><t>two</t></text></comment></commentList></comments>`}),
		"sheet|A\ncomments")
	add("cm-vml-default", portZip(
		[2]string{"[Content_Types].xml", `<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="VML" ContentType="x/vml"/></Types>`},
		[2]string{"_rels/.rels", portRootRels},
		[2]string{"xl/workbook.xml", portWbOpen + `<sheets><sheet name="S" sheetId="1" r:id="rId1"/></sheets></workbook>`},
		[2]string{"xl/_rels/workbook.xml.rels", portWbRels},
		[2]string{"xl/worksheets/sheet1.xml", portWsOpen + `<sheetData/></worksheet>`},
	), "sheet|S\nsetcomment|1|1|a|b\nparts|Content")
	add("af-spaced-name", editPkg(one+`<definedNames><definedName name="_xlnm._FilterDatabase" localSheetId="0" hidden="1"> A!$A$1:$C$5 </definedName></definedNames>`, []string{`<sheetData/>`}, ""),
		"sheet|A\naf.new|A1:C5\naf.set\nparts|workbook.xml")
	add("dup-parts", portZip(
		[2]string{"[Content_Types].xml", portCT},
		[2]string{"_rels/.rels", portRootRels},
		[2]string{"xl/workbook.xml", portWbOpen + `<sheets><sheet name="S" sheetId="1" r:id="rId1"/></sheets></workbook>`},
		[2]string{"xl/_rels/workbook.xml.rels", portWbRels},
		[2]string{"xl/worksheets/sheet1.xml", portWsOpen + `<sheetData/></worksheet>`},
		[2]string{"docProps/app.xml", `<first/>`},
		[2]string{"docProps/app.xml", `<second/>`},
	), "save")
	add("frozen-steps", editPkg(editSheets(""), []string{`<sheetData/>`}, ""), `
sheet|A
setfrozen|3|0
parts|sheet1
setfrozen|0|2
parts|sheet1
setfrozen|1|1
parts|sheet1`)
	add("grid-no-views", editPkg(editSheets(""), []string{`<sheetData/>`}, ""), `
sheet|A
setgrid|1
parts|sheet1
setgrid|0
parts|sheet1
setgrid|1
parts|sheet1`)
	add("row-height-bounds", editPkg(editSheets("", ""), []string{`<sheetFormatPr defaultRowHeight="15" baseColWidth="0"/><sheetData/>`, `<sheetFormatPr baseColWidth="300"/><sheetData/>`}, ""), `
sheet|A
dcw
setdrh|15
parts|sheet1
setdrh|409
setdrh|409.01
setdcw|255
setdcw|255.5
parts|sheet1
sheet|B
dcw`)
	add("merges-count", editPkg(editSheets(""), []string{`<sheetData/>`}, ""), `
sheet|A
setmerges|A1:B2,C3:D4,E5
parts|sheet1`)
	add("rows-cols", editPkg(editSheets(""), []string{
		`<cols><col min="2" max="2" width="30" hidden="1"/><col min="4" max="6" hidden="1" style="2"/><col min="9" max="9" width="8.43" hidden="1"/></cols>` +
			`<sheetData><row r="2" hidden="1" spans="1:2"/><row r="3" hidden="1" ht="20"/><row r="4" s="1"/><row r="5"><c r="A05"><v>5</v></c><c r="C5"><v>6</v></c></row><row r="6"><c r="A6" t="b"><v> 1 </v></c></row></sheetData>`}, `<cellXfs><xf/><xf numFmtId="3"/></cellXfs>`), `
sheet|A
dcw
setcolhid|2|0
setcolhid|5|0
setcolhid|9|0
parts|sheet1
setrowhid|2|0
setrowhid|3|0
parts|sheet1
patchrow|4|bold=1
rowstyle|4
parts|sheet1
str|5|1|x
str|5|2|y
parts|sheet1
cell|6|1
str|7|1| lead
str|7|2|trail 
str|7|3|	tab
num|8|1|1234567890123456789012345
num|8|2|12345678901234567890123456
num|8|3|0.000001234
num|8|4|1e-7
parts|sheet1`)
	add("dates", editPkg(editSheets(""), []string{`<sheetData/>`}, `<cellXfs><xf/><xf numFmtId="0" applyAlignment="1"><alignment horizontal="left"/></xf><xf numFmtId="14" applyAlignment="1" applyNumberFormat="1"/></cellXfs>`), `
sheet|A
date|1|1|2024|1|1|0|0|5|0
date|1|2|2024|7|15|13|47|31|987654321
date|1|3|1900|1|1|0|0|0|1
date|1|4|2300|1|1|0|0|0|0
date|1|5|1600|6|1|12|0|0|0
date|1|6|1899|12|30|23|59|59|999999999
patch|2|1|h=left
cell|2|1
date|2|1|2020|5|5|0|0|0|0
parts|xl/
cells`)
	pretty := "<fonts><font/></fonts><fills><fill><patternFill patternType=\"none\"/></fill><fill><patternFill patternType=\"gray125\"/></fill><fill><patternFill patternType=\"solid\"><fgColor rgb=\"FF112233\"/><bgColor indexed=\"64\"/></patternFill></fill></fills>" +
		"<borders><border/><border>\n <left style=\"thin\">\n  <color rgb=\"FF000000\"/>\n </left>\n <right/>\n</border></borders>" +
		"<cellXfs><xf/><xf fillId=\"2\" borderId=\"1\"/><xf><alignment horizontal=\"left\"><extLst/></alignment></xf></cellXfs>"
	add("styles", editPkg(editSheets(""), []string{`<sheetData><row r="1"><c r="A1" s="1"/><c r="B1" s="1"/><c r="C1" s="2"/></row></sheetData>`}, pretty), `
sheet|A
patch|1|3|h=
parts|styles
patch|1|1|pattern=
parts|styles
patch|1|2|left=clear
parts|styles
patch|2|1|numfmt=general
patch|2|2|numfmt=@
patch|2|3|numfmt=mm:ss
patch|2|4|numfmt=[h]:mm:ss
patch|2|5|numfmt=GENERAL
setstyle|3|1|v=center
setstyle|3|2|pattern=a
setstyle|3|3|color=t1;fg=t3,0.5;bg=t2,0
setstyle|3|4|h=fill;indent=1
setstyle|3|5|top=thin
parts|styles
cellstyle|3|1
cellstyle|3|2`)
	return cs
}

// editOps splits a script: one operation per line, fields split by "|".
func editOps(script string) [][]string {
	var ops [][]string
	for _, line := range strings.Split(script, "\n") {
		if strings.TrimSpace(line) == "" {
			continue
		}
		ops = append(ops, strings.Split(line, "|"))
	}
	return ops
}

// editProbe reads every fact of each sheet.
func editProbe(names []string) string {
	var b strings.Builder
	b.WriteString("names\ndate1904\nfont\npivots\ndnames\n")
	for _, n := range names {
		fmt.Fprintf(&b, "sheet|%s\nvis\ntab\nfrozen\ngrid\ndrh\ndcw\nmerges\ndim\ncells\ncomments\nlinks\ncfs\naf\n", n)
		for _, k := range []string{"1", "2", "3", "4", "8"} {
			fmt.Fprintf(&b, "rowh|%s\nrowhid|%s\ncolw|%s\ncolhid|%s\nrowstyle|%s\ncellstyle|%s|1\ncellstyle|1|%s\n", k, k, k, k, k, k, k)
		}
	}
	return b.String()
}

// editChange is a broad script of changes on the first sheet.
const editChange = `
str|1|1| hi
str|1|3|plain
num|2|2|1e21
num|2|3|0.1
num|2|4|123456789012345678901234567
num|2|5|-0
bool|3|1|1
bool|3|2|0
date|4|1|2024|2|29|13|5|7|0
date|4|2|1999|12|31|0|0|0|0
date|4|3|1850|1|1|0|0|0|500000000
formula|5|1|=A1&B1|s|x
formula|5|2|SUM(A1:A4)|n|42.5
formula|5|3|A1>0|b|1
formula|5|4|1/0|e|#DIV/0!
formula|5|5|NOW()|d|45000.25
formula|5|6|B1||
cell|1|1
cell|2|2
cell|4|1
cell|4|3
cell|5|4
patch|1|1|bold=1;size=14;color=ff0000
patch|1|1|bold=0;italic=1;u=double;name=Arial
patch|1|2|pattern=solid;fg=00ff00;bg=0000FF
patch|1|3|h=center;v=top;wrap=1
patch|1|3|h=;wrap=0
patch|1|3|v=
patch|1|4|top=thin/ff0000;bottom=medium/-;left=clear
patch|1|4|top=clear;right=dashed/~
patch|2|1|numfmt=0.00
patch|2|2|numfmt=0.00
patch|2|3|numfmt=#,##0.000
patch|2|4|numfmt=
patch|2|5|numfmt=General
patch|2|6|numfmt=mm-dd-yy
patch|3|3|
patch|3|4|font
patch|0|1|bold=1
cellstyle|1|1
cellstyle|1|2
cellstyle|1|3
cellstyle|1|4
cellstyle|2|1
cellstyle|2|3
cellstyle|4|1
setstyle|6|1|bold=1;italic=1;strike=1;u=single;size=9;name=Courier;color=i12
setstyle|6|2|pattern=solid;fg=t4,-0.25;bg=auto;h=right;v=center;wrap=1;indent=2;rot=45;shrink=1
setstyle|6|3|top=thin/ff0000;right=medium/i8;bottom=double/t2;left=dotted;diag=thin/auto;up=1;down=1
setstyle|6|4|numfmtid=10
setstyle|6|5|numfmt=0.0%;prot=0/1
setstyle|6|6|prot=1/0
setstyle|6|7|
setstyle|6|1|bold=1;italic=1;strike=1;u=single;size=9;name=Courier;color=i12
cellstyle|6|1
cellstyle|6|2
cellstyle|6|3
cellstyle|6|5
rowstyle|7
patchrow|7|bold=1
rowstyle|7
patchrow|7|italic=1
setrowstyle|8|pattern=solid;fg=ffff00
rowstyle|8
clrrowstyle|8
rowstyle|8
clrrowstyle|99
patchrow|0|bold=1
setrowstyle|0|bold=1
setcolw|3|20.5
setcolw|10|7
colw|3
setcolhid|4|1
setcolhid|4|0
setcolhid|5|1
colhid|5
setcolhid|0|1
setcolhid|16385|1
setrowh|2|30
rowh|2
clrrowh|2
clrrowh|50
setrowh|9|12.75
setrowhid|6|1
setrowhid|6|0
setrowhid|10|1
setrowhid|10|0
setrowhid|11|1
rowhid|11
setrowhid|0|1
setrowhid|1048577|1
setfrozen|1|2
frozen
setfrozen|3|0
frozen
setfrozen|0|4
frozen
setfrozen|0|0
frozen
setfrozen|2|2
setgrid|0
grid
setgrid|1
setgrid|0
settab|00ff00
tab
settab|
settab|abcdef
setmerges|A1:B2,D4:C3
merges
setmerges|
setmerges|E5:F6
setdim|A1:Z99
dim
setdrh|18
setdrh|18
drh
setdrh|0
setdrh|409.5
setdcw|9.5
setdcw|9.5
dcw
setdcw|256
clear|1|1
clear|1|1
clear|40|40
cell|1|1
str|0|1|x
num|1|0|1
cells
`

// editBook is the script on the whole workbook.
const editBook = `
add|New Sheet
str|1|1|in new
names
add|New Sheet
add|new sheet
add|Third
move|New Sheet|0
names
move|Third|-1
move|Third|99
move|Nope|0
move|Third|1
names
sheet|Third
setname|Renamed
names
setname|Renamed
setvis|1
vis
setvis|2
vis
setvis|0
delete|Renamed
delete|Renamed
names
sheet|New Sheet
setvis|1
sheet|Nope
vis
`

// editFeat changes the notes, hyperlinks, conditional formats and auto
// filter of the current sheet.
const editFeat = `
comments
setcomment|1|1|Ann|hello & <x> "q"
setcomment|2|3|B"ob|two
setcomment|1|1|Ann|replaced
setcomment|4|1|Ann|
setcomment|0|1|Ann|bad
comments
parts|omments
parts|vml
rmcomment|9|9
rmcomment|2|3
comments
rmcomment|1|1
rmcomment|4|1
comments
parts|omments
setcomment|1|1|A"nn|back
links
hl.add|A1|http://x.com/a b"c|||
hl.add|$B$2:C3||Sheet1!A1|show|tip
hl.add|D4|https://y.org/%41|#frag|||
hl.set
links
parts|rels
parts|sheet
hl.set
links
hl.add|A1|http://x.com/a%20b%22c|||
hl.set
hl.add|A1|http://x.com/a b"c|||
hl.set
hl.add|ZZ|http://x.com|||
hl.set
hl.add|A1||||
hl.set
cfs
cf.block|A1:A10 C1:C3
cf.rule|cellIs|greaterThan||0|5||
cf.rule|containsText|containsText|abc|1|NOT(ISERROR(SEARCH("abc",A1)))|bold=1;color=ff0000;pattern=solid;bg=ffff00|
cf.rule|expression|||0|$A1>2|top=thin/00ff00;italic=1|
cf.rule|expression|||0|$B1>2|left=thin/00ff00|
cf.block|
cf.rule||||0|||<cfRule type="dataBar" priority="9"><dataBar><cfvo type="min"/><cfvo type="max"/><color rgb="FF638EC6"/></dataBar></cfRule>
cf.rule||||0||u=single|<cfRule type="top10" rank="3" dxfId="0" priority="1"/>
cf.set
cfs
parts|styles
cf.block|B1
cf.rule|cellIs|equal||0|1|bold=1;color=ff0000;pattern=solid;bg=ffff00|
cf.set
cfs
cf.set
cfs
cf.block|B1
cf.rule||||0|||<cfRule><unclosed></cfRule>
cf.set
cfs
cf.set
af
af.new|$A$1:$D$20
af.col|0|0|filters|a~b~|1|2024,3,0,0,0,0,;2023,0,0,0,0,0,year;2022,1,1,0,5,6,
af.col|1|1|custom|1|greaterThan:5~:x
af.col|2|0|top10|1|1|10.5|3
af.col|3|0|dynamic|aboveAverage|12.5|
af.extra|<sortState ref="A2:D20"><sortCondition ref="A2:A20"/></sortState>
af.set
af
parts|workbook.xml
af.new|A1:D20
af.col|0|0|filters|a~b~|1|2024,3,0,0,0,0,;2023,0,0,0,0,0,year;2022,1,1,0,5,6,
af.col|1|1|custom|1|equal:5~lessThan:x
af.col|2|0|top10|1|1|10.5|3
af.col|3|0|dynamic|aboveAverage|12.5|
af.extra|<sortState ref="A2:D20"><sortCondition ref="A2:A20"/></sortState>
af.set
af.new|A1:C5
af.col|0|0|color|1|pattern=solid;fg=ff0000
af.col|1|0|icon|3Arrows|2
af.col|2|0|icon|3Flags|
af.set
af
af.new|A1:C5
af.col|3|0|filters|x|||
af.set
af.new|A1:C5
af.col|1|0|filters|x|||
af.col|1|0|filters|y|||
af.set
af.new|A1:C5
af.col|0|0|multi|x|||
af.set
af.new|A1:C5
af.col|0|0|custom|0|
af.set
af.new|A1:C5
af.col|0|0|custom|0|a:1~b:2~c:3
af.set
af.new|bad
af.set
af.new|A1:C5
af.col|0|0|filters|||||<filterColumn colId="7" x="1"><filters><filter val="q"/></filters></filterColumn>
af.col|1|0|filters|q||||<filterColumn colId="7" x="1"><filters><filter val="q"/></filters></filterColumn>
af.set
af
af.set
af
parts|workbook.xml
af.set
`

// editRound reads the notes, links, formats and filter of each sheet and
// writes them back.
func editRound(names []string) string {
	var b strings.Builder
	for _, n := range names {
		fmt.Fprintf(&b, "sheet|%s\ncf.copy|%s\ncf.set\nhl.copy|%s\nhl.set\naf.copy|%s\naf.set\ncfs\nlinks\naf\n", n, n, n, n)
	}
	return b.String()
}

// editPivotOpt sets one scalar field of a pivot table.
func editPivotOpt(pt *PivotTable, key, v string) {
	switch key {
	case "rgt":
		pt.RowGrandTotals = v == "1"
	case "cgt":
		pt.ColGrandTotals = v == "1"
	case "style":
		pt.StyleName = v
	case "vaxis":
		pt.ValuesAxis = v
	case "vpos":
		pt.ValuesPosition = editAtoi(v)
	case "sort":
		pt.AxisSort = nil
		if v != "" {
			pt.AxisSort = map[string]string{}
			for _, kv := range strings.Split(v, ";") {
				k, o, _ := strings.Cut(kv, ":")
				pt.AxisSort[k] = o
			}
		}
	case "loc":
		pt.LocationInfo = nil
		if v != "-" {
			n := strings.Split(v, ",")
			pt.LocationInfo = &PivotLocation{editAtoi(n[0]), editAtoi(n[1]), editAtoi(n[2]), editAtoi(n[3]), editAtoi(n[4])}
		}
	case "dcap":
		pt.DataCaption = v
	case "rcap":
		pt.RowHeaderCaption = v
	case "ccap":
		pt.ColHeaderCaption = v
	case "gcap":
		pt.GrandTotalCaption = v
	case "mcap":
		pt.MissingCaption = v
	case "hmiss":
		pt.HideMissing = v == "1"
	case "ecap":
		pt.ErrorCaption = v
	case "serr":
		pt.ShowError = v == "1"
	}
}

func editHexList(l []string) string {
	h := make([]string, len(l))
	for i, s := range l {
		h[i] = portHex(s)
	}
	return strings.Join(h, ",")
}

// editPivot formats every field of a pivot table.
func editPivot(pt PivotTable) string {
	var b strings.Builder
	fmt.Fprintf(&b, "{pt %s %s %s %s %s cf[%s] r[%s] c[%s] f[%s]", portHex(pt.Name), portHex(pt.SourceSheet), portHex(pt.SourceRange),
		portHex(pt.TargetSheet), portHex(pt.Location), editHexList(pt.CacheFields), editHexList(pt.Rows), editHexList(pt.Cols), editHexList(pt.Filters))
	for _, v := range pt.Values {
		fmt.Fprintf(&b, " (v %s %s %s %s)", portHex(v.Field), portHex(v.Aggregation), portHex(v.DisplayName), portHex(v.NumFmt))
	}
	fmt.Fprintf(&b, " %t %t %s %s %d s[", pt.RowGrandTotals, pt.ColGrandTotals, portHex(pt.StyleName), portHex(pt.ValuesAxis), pt.ValuesPosition)
	keys := make([]string, 0, len(pt.AxisSort))
	for k := range pt.AxisSort {
		keys = append(keys, k)
	}
	sort.Strings(keys)
	for _, k := range keys {
		fmt.Fprintf(&b, "%s=%s,", portHex(k), portHex(pt.AxisSort[k]))
	}
	b.WriteString("] loc ")
	if l := pt.LocationInfo; l == nil {
		b.WriteString("-")
	} else {
		fmt.Fprintf(&b, "%d,%d,%d,%d,%d", l.FirstHeaderRow, l.FirstDataRow, l.FirstDataCol, l.RowPageCount, l.ColPageCount)
	}
	fmt.Fprintf(&b, " %s %s %s %s %s %t %s %t}", portHex(pt.DataCaption), portHex(pt.RowHeaderCaption), portHex(pt.ColHeaderCaption),
		portHex(pt.GrandTotalCaption), portHex(pt.MissingCaption), pt.HideMissing, portHex(pt.ErrorCaption), pt.ShowError)
	return b.String()
}

// editPivotBuild makes a source table on a new workbook and adds pivot
// tables of every shape, with the error paths.
const editPivotBuild = `sheet|Sheet1
str|1|1|Region
str|1|2|Product
str|1|3|Sales
str|1|5| 
num|1|6|45632
setstyle|1|6|numfmt=m/d/yy
num|1|7|1234.5
bool|1|8|1
str|1|9|Sales
str|1|10| 
str|1|11| 2
str|2|1|East
str|2|2|W
num|2|3|10
str|3|1|West
str|3|2|G
num|3|3|20
add|Pivot
pv.new|P1|Sheet1|A1:K3|Pivot|A3
pv.list|rows|Region
pv.list|cols|Product
pv.val|Sales|sum||
pv.add
pivots
parts|xl/
pv.new|P2 <&"x">|Sheet1|$A$1:$K$3|Pivot|H3:J9
pv.list|rows|Region~Product
pv.list|filters|Field4
pv.val|Sales|average|Avg|0.00
pv.val|Sales2|count||#,##0.000;[Red]-#,##0.000
pv.val|Region|countNums|C|General
pv.opt|vaxis|row
pv.opt|vpos|1
pv.opt|rgt|1
pv.opt|style|PivotStyleDark2
pv.opt|sort|Region:descending;Product:ascending
pv.opt|loc|2,3,1,1,0
pv.opt|dcap|V&s
pv.opt|rcap|R
pv.opt|ccap|C
pv.opt|gcap|G
pv.opt|mcap|-
pv.opt|hmiss|1
pv.opt|ecap|e
pv.opt|serr|1
pv.add
pivots
parts|pivotTable2
parts|styles
pv.new|P3|Sheet1|A1:K3|Pivot|M1
pv.list|cache|Region~ ~12/6/24~1,234.5~TRUE~x~Sales2
pv.list|cols| 
pv.val|12/6/24|max||
pv.val|1,234.5|min||
pv.val| 2|product||
pv.opt|vpos|9
pv.add
pv.new|P3|Sheet1|A1:K3|Pivot|M1
pv.list|cache|Region~ ~2024-12-06~1234.50~TRUE~x~Sales2
pv.val|Sales|stdDev||
pv.val|Sales|var||
pv.opt|vaxis|row
pv.opt|vpos|-3
pv.add
pv.new|P4|Sheet1|A1:K3|Pivot|M1
pv.list|cache|Region~Product~Sales~Field4~ 2~December 6, 2024~1234.5~T~Sales 2~ 3~ 22
pv.val|Sales|sum||
pv.opt|vaxis|row
pv.add
pv.new|P5|Sheet1|A1:K3|Pivot|M1
pv.list|cache|R~P~S~F~ ~2024/12/06~1.2345e3~TRUE
pv.add
pv.new|P6|Sheet1|A1:K3|Pivot|M1
pv.list|cache|~~~~~6-Dec-24~0x1.34a8p+10
pv.add
pv.new|P7|Sheet1|A1:K3|Pivot|M1
pv.list|cache|~~~~~06.12.2024~1,2,3,4.5
pv.add
pv.new|P8|Sheet1|A1:K3|Pivot|M1
pv.list|cache|~~~~~Dec 6, 2024
pv.add
pv.new|P9|Sheet1|A1:K3|Pivot|M1
pv.list|cache|~~~~~12/06/2024
pv.add
pv.new|P10|Sheet1|A1:K3|Pivot|M1
pv.list|cache|~~~~~2/30/24
pv.add
pv.new|P11|Sheet1|A1:K3|Pivot|M1
pv.list|cache|~~~~~13/6/24
pv.add
pv.new|P12|Sheet1|A1:K3|Pivot|M1
pv.list|cache|~~~~~6.12.2024 
pv.add
pv.new|P13|Sheet1|A1:K3|Pivot|M1
pv.list|cache|~~~~~DECEMBER  6, 2024
pv.add
pv.new|P14|Sheet1|A1:K3|Pivot|M1
pv.list|cache|~~~~~+2/6/24
pv.add
pv.new|P15|Sheet1|A1:K3|Pivot|M1
pv.list|cache|~~~~~Dec 06,2024
pv.add
pv.new|P16|Sheet1|A1:K3|Pivot|M1
pv.list|cache|~~~~ 02
pv.list|cols|Product
pv.list|filters|Region
pv.val|Sales|sum||0
pv.val|Sales|max||
pv.opt|sort|Region:ascending
pv.add
sheet|Sheet1
num|1|12|25543
setstyle|1|12|numfmt=d mmm yyyy
pv.new|P18|Sheet1|A1:L3|Pivot|M1
pv.list|cache|~~~~~2024-12-6~~~~~~12/6/69
pv.add
pv.new|P19|Sheet1|A1:L3|Pivot|M1
pv.list|cache|~~~~~2024-12-06~~~~~~12/6/1969
pv.add
pv.new|P17|Sheet1|A1:K3|Pivot|M1
pv.list|rows|Region
pv.val|Sales|sum||
pv.val|Sales|min||
pv.opt|vaxis|row
pv.opt|vpos|9
pv.add
pivots
pv.new|E|Nope|A1:C3|Pivot|A1
pv.add
pv.new|E|Sheet1|bad|Pivot|A1
pv.add
pv.new|E|Sheet1|A1:C3|Nope|A1
pv.add
pv.new|E|Sheet1|A1:C3|Pivot|
pv.add
pv.new|E|Sheet1|A1:C3|Pivot|A1
pv.list|rows|Nope
pv.add
pv.new|E|Sheet1|A1:C3|Pivot|A1
pv.list|cols|Nope
pv.add
pv.new|E|Sheet1|A1:C3|Pivot|A1
pv.list|filters|Nope
pv.add
pv.new|E|Sheet1|A1:C3|Pivot|A1
pv.opt|vaxis|x
pv.add
pv.new|E|Sheet1|A1:C3|Pivot|A1
pv.list|rows|Region
pv.opt|sort|Region:up
pv.add
pv.new|E|Sheet1|A1:C3|Pivot|A1
pv.opt|sort|Region:ascending
pv.add
pv.new|E|Sheet1|A1:C3|Pivot|A1
pv.val|Nope|sum||
pv.add
pv.new|E|Sheet1|A1:C3|Pivot|A1
pv.val|Sales|évg||
pv.add
pv.new|E|Sheet1|A1:C3|Pivot|A1
pv.val|Sales|évg|named|
pv.add
pv.new|E|Sheet1|A1:C3|Pivot|A1
pv.val|Sales|x||
pv.add
pivots
parts|xl/
pvrm
pivots
parts|xl/
pv.new|P1|Sheet1|A1:C3|Pivot|A3
pv.val|Sales|sum||
pv.add
pv.readd
pivots
`

// editPivotBook is a package with a data sheet (A), a target sheet (B)
// with one pivot table part, and the parts and workbook entries given.
func editPivotBook(table, tableRels, cache, wbTail, wbRels string) []byte {
	ws := "http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet"
	rels := `<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">`
	parts := [][2]string{
		{"[Content_Types].xml", portCT},
		{"_rels/.rels", portRootRels},
		{"xl/workbook.xml", portWbOpen + editSheets("", "") + wbTail + `</workbook>`},
		{"xl/_rels/workbook.xml.rels", rels + `<Relationship Id="rId1" Type="` + ws + `" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Type="` + ws + `" Target="worksheets/sheet2.xml"/>` + wbRels + `</Relationships>`},
		{"xl/worksheets/sheet1.xml", portWsOpen + `<sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>K</t></is></c><c r="B1" t="inlineStr"><is><t>V</t></is></c></row><row r="2"><c r="A2" t="inlineStr"><is><t>a</t></is></c><c r="B2"><v>1</v></c></row></sheetData></worksheet>`},
		{"xl/worksheets/sheet2.xml", portWsOpen + `<sheetData/></worksheet>`},
		{"xl/worksheets/_rels/sheet2.xml.rels", rels + `<Relationship Id="rId1" Type="` + relPivotTable + `" Target="../pivotTables/pivotTable1.xml"/></Relationships>`},
		{"xl/pivotTables/pivotTable1.xml", table},
	}
	if tableRels != "" {
		parts = append(parts, [2]string{"xl/pivotTables/_rels/pivotTable1.xml.rels", rels + tableRels + `</Relationships>`})
	}
	if cache != "" {
		parts = append(parts, [2]string{"xl/pivotCache/pivotCacheDefinition1.xml", cache})
	}
	return portZip(parts...)
}

// editPivotCases are crafted pivot parts for the reader: name, table,
// table rels, cache, workbook tail, workbook rels.
func editPivotCases() [][6]string {
	main := `xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"`
	tbl := func(attrs, body string) string {
		return `<pivotTableDefinition ` + main + ` ` + attrs + `>` + body + `</pivotTableDefinition>`
	}
	toCache := `<Relationship Id="rId1" Type="` + relPivotCacheDef + `" Target="../pivotCache/pivotCacheDefinition1.xml"/>`
	cache := `<pivotCacheDefinition ` + main + `><cacheSource type="worksheet"><worksheetSource ref="A1:B2" sheet="A"/></cacheSource><cacheFields count="2"><cacheField name="K"/><cacheField name="V"/></cacheFields></pivotCacheDefinition>`
	loc := `<location ref="A1:C5" firstHeaderRow="1" firstDataRow="2" firstDataCol="1"/>`
	two := `<dataFields><dataField fld="1" name="Sum of V"/><dataField fld="0" name="Count of K" subtotal="count"/></dataFields>`
	cacheRel := func(id, target string) string {
		return `<Relationship Id="` + id + `" Type="` + relPivotCacheDef + `" Target="` + target + `"/>`
	}
	return [][6]string{
		{"basic", tbl(`name="T" cacheId="1"`, loc+`<pivotFields><pivotField axis="axisRow" sortType="descending"/><pivotField dataField="1" numFmtId="4"/></pivotFields><rowFields><field x="0"/></rowFields><dataFields><dataField fld="1" name="Sum of V"/></dataFields><pivotTableStyleInfo name="S1"/><pivotTableStyleInfo/><pivotTableStyleInfo name="S2"/>`), toCache, cache, "", ""},
		{"bad-int", tbl(`name="T" cacheId="x"`, loc), toCache, cache, "", ""},
		{"bad-numfmt", tbl(`name="T" cacheId="1"`, loc+`<pivotFields><pivotField numFmtId="1.5"/></pivotFields>`), toCache, cache, "", ""},
		{"bad-xml", `<pivotTableDefinition ` + main + ` name="T"><location`, toCache, cache, "", ""},
		{"data-on-rows", tbl(`name="T" cacheId="1" dataOnRows="1" dataPosition="0" rowGrandTotals="0" colGrandTotals="off"`, loc+`<rowFields><field x="0"/></rowFields>`+two), toCache, cache, "", ""},
		{"data-position-far", tbl(`name="T" cacheId="1" dataOnRows="true" dataPosition="5"`, loc+`<rowFields><field x="0"/></rowFields>`+two), toCache, cache, "", ""},
		{"data-position-neg", tbl(`name="T" cacheId="1" dataOnRows="1" dataPosition="-1"`, loc+two), toCache, cache, "", ""},
		{"data-on-rows-one", tbl(`name="T" cacheId="1" dataOnRows="1"`, loc+`<dataFields><dataField fld="1"/></dataFields>`), toCache, cache, "", ""},
		{"rows-placeholder", tbl(`name="T" cacheId="1"`, loc+`<rowFields><field x="-2"/><field x="0"/></rowFields><colFields><field/></colFields>`+two), toCache, cache, "", ""},
		{"out-of-range", tbl(`name="T" cacheId="1"`, loc+`<pivotFields><pivotField axis="axisRow" sortType="ascending"/><pivotField/><pivotField axis="axisCol" sortType="descending"/></pivotFields><rowFields><field x="9"/></rowFields><pageFields><pageField fld="-1"/><pageField fld="1"/></pageFields><dataFields><dataField fld="7"/><dataField fld="0" numFmtId="164"/></dataFields>`), toCache, cache, "", ""},
		{"repeat-location", tbl(`name="T" cacheId="1"`, `<location ref="A1" firstDataRow="3" rowPageCount="2"/><location firstHeaderRow="2" colPageCount="1"/><location ref="B2:C3"/><rowFields><field x="0"/></rowFields><rowFields><field x="1"/></rowFields>`), toCache, cache, "", ""},
		{"wb-fallback", tbl(`name="T" cacheId="1"`, loc), "", cache,
			`<pivotCaches><pivotCache cacheId="x" r:id="rId7"/><pivotCache cacheId="1" r:id="rId6"/><pivotCache cacheId="1" r:id="rId8"/><pivotCache cacheId="99999999999999999999" r:id="rId5"/></pivotCaches>`,
			cacheRel("rId8", "pivotCache/pivotCacheDefinition1.xml") + `<Relationship Id="rId9" Type="x" Target="y"/><Relationship Id="rIdx" Type="x" Target="z"/><Relationship Id="rId99999999999999999999" Type="x" Target="w"/>`},
		{"wb-fallback-no-id", tbl(`name="T"`, loc), "", cache,
			`<pivotCaches><pivotCache r:id="rId8"/></pivotCaches>`, cacheRel("rId8", "pivotCache/pivotCacheDefinition1.xml")},
		{"wb-fallback-zero", tbl(`name="T"`, loc), "", cache,
			`<pivotCaches><pivotCache cacheId="abc" r:id="rId8"/></pivotCaches>`, cacheRel("rId8", "pivotCache/pivotCacheDefinition1.xml")},
		{"wb-fallback-missing", tbl(`name="T" cacheId="2"`, loc), "", cache,
			`<pivotCaches><pivotCache cacheId="1" r:id="rId8"/></pivotCaches>`, cacheRel("rId8", "pivotCache/pivotCacheDefinition1.xml")},
		{"big-ids", tbl(`name="T" cacheId="9223372036854775807"`, loc+`<dataFields><dataField fld="1"/></dataFields>`), toCache, cache,
			`<pivotCaches><pivotCache cacheId="9223372036854775807" r:id="rId9223372036854775807"/></pivotCaches>`,
			cacheRel("rId9223372036854775807", "pivotCache/pivotCacheDefinition1.xml")},
		{"cache-fields", tbl(`name="T" cacheId="1"`, loc+`<rowFields><field x="2"/></rowFields>`), toCache,
			`<pivotCacheDefinition ` + main + `><cacheSource><worksheetSource ref="A1:B2"/></cacheSource><cacheSource><worksheetSource sheet="A"/></cacheSource><cacheFields><cacheField name="K"/><cacheField name="D" databaseField="0"/><cacheField name="V" databaseField="false"/><cacheField name="W" databaseField="1"/></cacheFields><cacheFields><cacheField name="X"/></cacheFields></pivotCacheDefinition>`, "", ""},
		{"no-cache", tbl(`name="T" cacheId="1"`, loc), toCache, "", "", ""},
		{"bad-cache", tbl(`name="T" cacheId="1"`, loc), toCache, `<pivotCacheDefinition><x></pivotCacheDefinition>`, "", ""},
		{"abs-target", tbl(`name="T" cacheId="1"`, loc), `<Relationship Id="rId1" Type="` + relPivotCacheDef + `" Target="/xl/pivotCache/pivotCacheDefinition1.xml"/>`, cache, "", ""},
		{"no-root-wb-rels", tbl(`name="T" cacheId="1"`, loc), "", cache, `<pivotCaches><pivotCache cacheId="1" r:id="rId8"/></pivotCaches>`, ``},
	}
}

// editHideAll hides each sheet in turn (the last one is refused).
func editHideAll(names []string) string {
	var b strings.Builder
	for _, n := range names {
		fmt.Fprintf(&b, "sheet|%s\nsetvis|1\nvis\n", n)
	}
	for _, n := range names {
		fmt.Fprintf(&b, "delete|%s\nnames\n", n)
	}
	return b.String()
}

// editRawSheet is a one-sheet package with the bytes of the sheet part
// and, when not empty, of the styles part as given.
func editRawSheet(sheet, styles string) []byte {
	parts := [][2]string{
		{"[Content_Types].xml", portCT},
		{"_rels/.rels", portRootRels},
		{"xl/workbook.xml", portWbOpen + `<sheets><sheet name="S" sheetId="1" r:id="rId1"/></sheets></workbook>`},
		{"xl/_rels/workbook.xml.rels", portWbRels},
		{"xl/worksheets/sheet1.xml", sheet},
	}
	if styles != "" {
		parts = append(parts, [2]string{"xl/styles.xml", styles})
	}
	return portZip(parts...)
}

func editCases(t *testing.T) []editCase {
	var cases []editCase
	add := func(name string, data []byte, script string) {
		cases = append(cases, editCase{name, data, editOps(script)})
	}
	type book struct {
		name string
		data []byte
	}
	var books []book
	for _, pattern := range []string{"../../testdata/xlsx/*.xlsx", "../../testdata/external/xlsx/*.xlsx"} {
		files, _ := filepath.Glob(pattern)
		for _, f := range files {
			data, err := os.ReadFile(f)
			if err != nil {
				t.Fatal(err)
			}
			books = append(books, book{filepath.Base(f), data})
		}
	}
	for _, f := range genxlsx.Core {
		books = append(books, book{"core/" + f.Name, f.Bytes()})
	}
	books = append(books,
		book{"fixture/cf", cfFixture()}, book{"fixture/autofilter", autoFilterFixture()},
		book{"fixture/hyperlink", hyperlinkFixture()}, book{"fixture/hidden", hiddenFixture()},
		book{"fixture/grid", gridFixture()}, book{"fixture/font", fontFixture()},
		book{"fixture/calc-pivot", calcPivotFixture()}, book{"fixture/edit", editFixture()},
		book{"crafted/no-styles", portOneSheet(`<sheetData><row r="1"><c r="A1"><v>1</v></c></row></sheetData>`, "", "")},
		book{"crafted/shared", portOneSheet(`<sheetData><row r="1"><c r="A1" t="s"><v>1</v></c><c r="B1" t="s"><v>9</v></c><c r="C1" t="s"><v>x</v></c></row></sheetData>`,
			`<cellXfs><xf/><xf numFmtId="14"/></cellXfs>`, `<si><t>zero</t></si><si><r><t>o</t></r><r><t>ne</t></r></si>`)},
		book{"crafted/cols", portOneSheet(`<sheetFormatPr baseColWidth="10" defaultColWidth="11.5"/><cols><col min="1" max="6" width="9" style="1" customWidth="1"/><col min="8" max="9" hidden="1"/></cols><sheetData><row r="2" hidden="1" spans="1:2"/><row r="3" ht="20" customHeight="1" s="1" customFormat="1"/></sheetData>`,
			`<fonts><font><sz val="10"/><name val="Arial"/></font></fonts><cellXfs><xf/><xf numFmtId="22"/></cellXfs>`, "")},
		book{"crafted/views", portOneSheet(`<sheetPr filterMode="0"><tabColor theme="4"/><outlinePr/></sheetPr><sheetViews><sheetView showGridLines="false" workbookViewId="0"><pane xSplit="2" ySplit="3" state="frozenSplit"/></sheetView><sheetView workbookViewId="1"/></sheetViews><sheetData/>`, "", "")},
		book{"crafted/date1904", genxlsx.New().SetDate1904().AddSheet("D", `<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData/></worksheet>`).Bytes()},
		book{"crafted/no-sheetdata", portOneSheet(`<dimension ref="A1"/>`, "", "")},
		book{"crafted/no-root", portOneSheet(``, "", "")},
		book{"crafted/rootless-sheet", editRawSheet(`<?xml version="1.0"?><!-- none -->`, "")},
		book{"crafted/rootless-styles", editRawSheet(portWsOpen+`<sheetData/></worksheet>`, `<!-- none -->`)},
		book{"crafted/bad-sheet", editRawSheet(portWsOpen+`<sheetData><row></worksheet>`, "")},
		book{"crafted/bad-styles", editRawSheet(portWsOpen+`<sheetData/></worksheet>`, `<styleSheet><fonts></styleSheet>`)},
		book{"crafted/doctype-sheet", editRawSheet(`<!DOCTYPE x>`+portWsOpen+`<sheetData/></worksheet>`, "")},
	)
	for _, bk := range books {
		f, err := Edit(context.Background(), bk.data)
		if err != nil {
			add("open/"+bk.name, bk.data, "names")
			continue
		}
		names := f.SheetNames()
		add("probe/"+bk.name, bk.data, editProbe(names)+"save")
		first := ""
		if len(names) > 0 {
			first = names[0]
		}
		add("change/"+bk.name, bk.data, "sheet|"+first+"\n"+editChange+"save\n"+editProbe(f.SheetNames()))
		add("book/"+bk.name, bk.data, editBook+"save")
		add("hide/"+bk.name, bk.data, editHideAll(names)+"save")
		add("pivot/"+bk.name, bk.data, "pv.readd\npivots\ndn.copy\ndn.set\ndnames\nparts|xl/workbook.xml\nsave")
		add("feat/"+bk.name, bk.data, "sheet|"+first+"\n"+editFeat+"save")
		add("round/"+bk.name, bk.data, editRound(names)+"save")
	}
	cases = append(cases, editTargeted()...)
	add("new/probe", nil, editProbe([]string{"Sheet1"})+"save")
	add("new/change", nil, "sheet|Sheet1\n"+editChange+"save")
	add("new/book", nil, editBook+"save")
	add("new/feat", nil, "sheet|Sheet1\n"+editFeat+"save")
	add("new/pivot", nil, editPivotBuild+"save")
	for _, c := range editPivotCases() {
		add("pivot/"+c[0], editPivotBook(c[1], c[2], c[3], c[4], c[5]), "pivots\ndnames\npv.readd\npivots\nparts|xl/\nsave")
	}
	// A cache with records that the workbook does not list.
	recs := [2]string{"xl/pivotCache/_rels/pivotCacheDefinition1.xml.rels", `<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="` + relPivotCacheRecs + `" Target="pivotCacheRecords1.xml"/></Relationships>`}
	pc := editPivotCases()[0]
	data := editPivotBook(pc[1], pc[2], pc[3], pc[4], pc[5])
	zr, _ := zip.NewReader(bytes.NewReader(data), int64(len(data)))
	var withRecs [][2]string
	for _, zf := range zr.File {
		rc, _ := zf.Open()
		b, _ := io.ReadAll(rc)
		withRecs = append(withRecs, [2]string{zf.Name, string(b)})
	}
	withRecs = append(withRecs, recs, [2]string{"xl/pivotCache/pivotCacheRecords1.xml", `<pivotCacheRecords xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" count="0"/>`})
	add("pivot/cache-recs", portZip(withRecs...), "pvrm\nparts|xl/")
	add("pivot/existing-caches", editPkg(editSheets("", "")+`<pivotCaches><pivotCache cacheId="99999999999999999999" r:id="rId9"/><pivotCache cacheId="4"/><pivotCache cacheId="-7"/></pivotCaches>`,
		[]string{`<sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>K</t></is></c></row></sheetData>`, `<sheetData/>`}, ""),
		"pv.new|P|A|A1:A2|B|A1\npv.add\npivots\nparts|xl/workbook.xml\nparts|xl/_rels")
	add("pivot/calc", calcPivotFixture(), "pivots\npv.copy|0\npv.opt|loc|-\npvrm\npv.add\npivots\npv.copy|0\npv.list|cache|Region~Product~Sales\npv.add\npivots\nparts|xl/\nsave")
	add("dn/odd", editPkg(editSheets("", "")+`<definedNames><definedName name="a" localSheetId="+1" hidden="true"> x </definedName><definedName name="b" localSheetId="99999999999999999999">y</definedName><definedName name="c" localSheetId="">z<b/>w</definedName><definedName name="e" localSheetId=" 1">v</definedName></definedNames><calcPr/><definedNames><definedName name="d">q</definedName></definedNames>`, []string{`<sheetData/>`, `<sheetData/>`}, ""),
		"dnames\ndn.copy\ndn.set\ndnames\nparts|workbook.xml\ndn.set\ndnames\nparts|workbook.xml\ndn.add|n<&\"|Sheet1!$A$1 |-|0\ndn.add|m|  |0|1\ndn.add||x|-3|0\ndn.set\ndnames\nparts|workbook.xml\ndn.set\ndn.set\ndnames\nparts|workbook.xml")
	add("dn/order", editPkg(`<bookViews/>`+editSheets("")+`<calcPr/><pivotCaches/>`, []string{`<sheetData/>`}, ""),
		"dn.add|a|b|-|0\ndn.set\nparts|workbook.xml")

	defined := genxlsx.New().
		AddSheet("Data", `<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData/></worksheet>`).
		AddSheet("Two Words", `<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData/></worksheet>`).
		AddSheet("Last", `<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData/></worksheet>`).
		SetDefinedNames(`<definedName name="_xlnm.Print_Area" localSheetId="0">Data!$A$1:$B$2,'Data'!C1,"Data!x",SUM(data!A1)</definedName>` +
			`<definedName name="_xlnm.Print_Titles" localSheetId="1">'Two Words'!$1:$1</definedName>` +
			`<definedName name="_xlnm._FilterDatabase" localSheetId="2" hidden="1">Last!$A$1:$C$9</definedName>` +
			`<definedName name="Local" localSheetId="1">'Two Words'!A1</definedName>` +
			`<definedName name="Global">Data!A1+Last!B2</definedName>` +
			`<definedName name="Bad" localSheetId="x">Data!A1</definedName>`).
		Bytes()
	add("defined/rename", defined, `
sheet|Data
setname|Data 2
sheet|Two Words
setname|R1C1
sheet|Last
setname|A1
setname|_ok.1
save`)
	add("defined/move", defined, "move|Last|0\nsave\nmove|Data|2\nsave")
	add("defined/delete", defined, "delete|Two Words\nsave\ndelete|Data\nsave")
	add("defined/add", defined, "add|Extra\nmove|Extra|1\nsave")
	add("defined/hide-selected", defined, "sheet|Data\nsetvis|1\nsave\nsheet|Last\nsetvis|2\nsave")

	for _, name := range []string{"0", "1x", "x y", "A1", "R1C1", "r2", "C", "XFD1048576", "XFE1", "it's", "_a.b", "a.b", "1"} {
		add("defined/name-"+name, defined, "sheet|Data\nsetname|"+name+"\nsave")
	}
	return cases
}

func TestRecordXLSXEdit(t *testing.T) {
	dir := os.Getenv("OMNIDOC_RECORD_DIR")
	if dir == "" {
		t.Skip("OMNIDOC_RECORD_DIR not set")
	}
	cases := editCases(t)
	var buf bytes.Buffer
	buf.WriteString("XLSXE1\x00\x00")
	ops := 0
	for _, c := range cases {
		var tr strings.Builder
		var f *File
		if c.data == nil {
			f = New()
		} else {
			var err error
			f, err = Edit(context.Background(), c.data)
			if err != nil {
				fmt.Fprintf(&tr, "edit %s\n", editErr(err))
			}
		}
		portWriteRecord(&buf, []byte(c.name))
		flag := []byte{1}
		if c.data == nil {
			flag = []byte{0}
		}
		portWriteRecord(&buf, flag)
		portWriteRecord(&buf, c.data)
		var script strings.Builder
		for _, op := range c.ops {
			script.WriteString(strings.Join(op, "|"))
			script.WriteByte('\n')
		}
		portWriteRecord(&buf, []byte(script.String()))
		if f != nil {
			st := &editState{}
			for _, op := range c.ops {
				fmt.Fprintf(&tr, "%s => %s\n", strings.Join(op, "|"), editRun(f, st, op))
				ops++
			}
		}
		portWriteRecord(&buf, []byte(tr.String()))
	}
	if err := os.WriteFile(filepath.Join(dir, "xlsx-edit.bin"), buf.Bytes(), 0o644); err != nil {
		t.Fatal(err)
	}
	t.Logf("xlsx-edit.bin: %d cases, %d operations", len(cases), ops)
}
