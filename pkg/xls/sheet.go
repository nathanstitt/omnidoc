package xls

import (
	"context"
	"encoding/binary"
	"fmt"
	"math"

	"github.com/nathanstitt/omnidoc/pkg/internal/numfmt"
	"github.com/nathanstitt/omnidoc/pkg/xlsx"
)

// BIFF8 and BIFF5 sheet limits.
const (
	maxRows = 65536
	maxCols = 256
)

// rawCell is one cell record before the grid is built.
type rawCell struct {
	row, col int
	xf       int
	kind     xlsx.Kind
	num      float64
	str      string
	boolean  bool
	hasValue bool
}

// errorCodes maps a BOOLERR or FORMULA error byte to its text.
var errorCodes = map[byte]string{
	0x00: "#NULL!", 0x07: "#DIV/0!", 0x0F: "#VALUE!", 0x17: "#REF!",
	0x1D: "#NAME?", 0x24: "#NUM!", 0x2A: "#N/A", 0x2B: "#GETTING_DATA",
}

func errorText(b byte) string {
	if s, ok := errorCodes[b]; ok {
		return s
	}
	return "#N/A"
}

// decodeRK converts an RK number ([MS-XLS] §2.5.217): a 30-bit integer or
// the high 30 bits of an IEEE double, optionally divided by 100.
func decodeRK(rk uint32) float64 {
	var f float64
	if rk&0x02 != 0 {
		f = float64(int32(rk) >> 2)
	} else {
		f = math.Float64frombits(uint64(rk&0xFFFFFFFC) << 32)
	}
	if rk&0x01 != 0 {
		f /= 100
	}
	return f
}

// sheetParser collects the cells and sheet facts of one sheet substream.
type sheetParser struct {
	w        *wbParser
	sheet    *xlsx.Sheet
	cells    []rawCell
	rowXfs   map[int]int
	colXfs   map[int]int
	frozen   bool
	paneX    int
	paneY    int
	pendStr  int // index in cells of a FORMULA waiting for its STRING, or -1
	defWidth int // DEFCOLWIDTH base width in characters, or 0
}

func (w *wbParser) parseSheet(ctx context.Context, bs boundSheet, sheet *xlsx.Sheet) error {
	if int64(bs.offset) >= int64(len(w.stream)) {
		return fmt.Errorf("%w: sheet offset %d outside the %d-byte stream", ErrCorrupt, bs.offset, len(w.stream))
	}
	rr := &recordReader{b: w.stream, pos: int(bs.offset)}
	bof, ok, err := rr.next()
	if err != nil {
		return err
	}
	if !ok || bof.id != recBOF {
		return fmt.Errorf("%w: sheet offset %d does not point at a BOF record", ErrCorrupt, bs.offset)
	}
	p := &sheetParser{w: w, sheet: sheet, rowXfs: map[int]int{}, colXfs: map[int]int{}, pendStr: -1}
	depth := 0 // embedded substreams (charts in a worksheet) to skip
	for n := 0; ; n++ {
		if n%4096 == 0 {
			if err := ctx.Err(); err != nil {
				return err
			}
		}
		rec, ok, err := rr.next()
		if err != nil {
			return err
		}
		if !ok {
			break // a sheet with no EOF: keep what was read
		}
		if rec.id == recBOF {
			depth++
			continue
		}
		if rec.id == recEOF {
			if depth == 0 {
				break
			}
			depth--
			continue
		}
		if depth > 0 {
			continue
		}
		if err := p.record(rec); err != nil {
			return err
		}
	}
	return p.finish()
}

func (p *sheetParser) add(c rawCell) {
	if c.row < 0 || c.row >= maxRows || c.col < 0 || c.col >= maxCols {
		return
	}
	p.cells = append(p.cells, c)
}

// number makes the typed cell of a numeric value: KindDate when the XF's
// number format is a date or time code.
func (p *sheetParser) number(row, col, xf int, f float64) rawCell {
	c := rawCell{row: row, col: col, xf: xf, kind: xlsx.KindNumber, num: f, hasValue: true}
	if numfmt.IsDate(p.w.styles.structuredCode(p.w.styles.numFmtOf(xf))) {
		c.kind = xlsx.KindDate
	}
	return c
}

func (p *sheetParser) record(r record) error {
	le := binary.LittleEndian
	d := r.data
	if r.id != recString && r.id != 0x04BC && r.id != 0x0221 && r.id != 0x0236 {
		// Any record other than STRING (or the SHRFMLA, ARRAY, and TABLE
		// records that may sit between) ends the wait for a STRING.
		p.pendStr = -1
	}
	switch r.id {
	case recNumber:
		if len(d) < 14 {
			return nil
		}
		f := math.Float64frombits(le.Uint64(d[6:]))
		p.add(p.number(int(le.Uint16(d)), int(le.Uint16(d[2:])), int(le.Uint16(d[4:])), f))
	case recRK:
		if len(d) < 10 {
			return nil
		}
		p.add(p.number(int(le.Uint16(d)), int(le.Uint16(d[2:])), int(le.Uint16(d[4:])), decodeRK(le.Uint32(d[6:]))))
	case recMulRK:
		if len(d) < 6 {
			return nil
		}
		row, col := int(le.Uint16(d)), int(le.Uint16(d[2:]))
		for i, off := 0, 4; off+6 <= len(d)-2; i, off = i+1, off+6 {
			p.add(p.number(row, col+i, int(le.Uint16(d[off:])), decodeRK(le.Uint32(d[off+2:]))))
		}
	case recBlank:
		if len(d) < 6 {
			return nil
		}
		p.add(rawCell{row: int(le.Uint16(d)), col: int(le.Uint16(d[2:])), xf: int(le.Uint16(d[4:]))})
	case recMulBlank:
		if len(d) < 6 {
			return nil
		}
		row, col := int(le.Uint16(d)), int(le.Uint16(d[2:]))
		for i, off := 0, 4; off+2 <= len(d)-2; i, off = i+1, off+2 {
			p.add(rawCell{row: row, col: col + i, xf: int(le.Uint16(d[off:]))})
		}
	case recLabelSST:
		if len(d) < 10 {
			return nil
		}
		idx := int(le.Uint32(d[6:]))
		s := ""
		if idx >= 0 && idx < len(p.w.sst) {
			s = p.w.sst[idx]
		}
		p.add(rawCell{row: int(le.Uint16(d)), col: int(le.Uint16(d[2:])), xf: int(le.Uint16(d[4:])), kind: xlsx.KindString, str: s, hasValue: true})
	case recLabel, recRString:
		if len(d) < 6 {
			return nil
		}
		c := newCursor(r)
		row, col, xf := int(c.u16()), int(c.u16()), int(c.u16())
		s := p.w.cellString(c)
		p.add(rawCell{row: row, col: col, xf: xf, kind: xlsx.KindString, str: s, hasValue: true})
	case recBoolErr:
		if len(d) < 8 {
			return nil
		}
		c := rawCell{row: int(le.Uint16(d)), col: int(le.Uint16(d[2:])), xf: int(le.Uint16(d[4:])), hasValue: true}
		if d[7] != 0 {
			c.kind, c.str = xlsx.KindError, errorText(d[6])
		} else {
			c.kind, c.boolean = xlsx.KindBool, d[6] != 0
		}
		p.add(c)
	case recFormula:
		p.formula(d)
	case recString:
		if p.pendStr >= 0 {
			c := newCursor(r)
			p.cells[p.pendStr].str = p.w.cellString(c)
			p.pendStr = -1
		}
	case recRow:
		p.row(d)
	case recColInfo:
		p.colInfo(d)
	case recMergedCells:
		p.merges(d)
	case recDefRowHeight:
		if len(d) >= 4 {
			p.sheet.DefaultRowHeight = float64(le.Uint16(d[2:])) / 20
		}
	case recDefColWidth:
		if len(d) >= 2 {
			p.defWidth = int(le.Uint16(d))
		}
	case recStdWidth:
		if len(d) >= 2 {
			p.sheet.DefaultColWidth = float64(le.Uint16(d)) / 256
		}
	case recWindow2:
		if len(d) >= 2 {
			g := le.Uint16(d)
			p.sheet.HideGridLines = g&0x0002 == 0
			p.frozen = g&0x0008 != 0
		}
	case recPane:
		if len(d) >= 4 {
			p.paneX, p.paneY = int(le.Uint16(d)), int(le.Uint16(d[2:]))
		}
	case recSheetExt:
		// FrtHeader (12 bytes), cb, then the tab colour index in the low 7
		// bits.
		if len(d) >= 20 {
			icv := le.Uint32(d[16:]) & 0x7F
			if c := p.w.styles.color(uint16(icv)); c.RGB != "" && icv != 0x7F {
				p.sheet.TabColorRGB = c.RGB
			}
		}
	}
	return nil
}

// formula reads a FORMULA record's cached value. A string result comes in
// the STRING record that follows.
func (p *sheetParser) formula(d []byte) {
	if len(d) < 14 {
		return
	}
	le := binary.LittleEndian
	row, col, xf := int(le.Uint16(d)), int(le.Uint16(d[2:])), int(le.Uint16(d[4:]))
	v := d[6:14]
	if le.Uint16(v[6:]) != 0xFFFF {
		p.add(p.number(row, col, xf, math.Float64frombits(le.Uint64(v))))
		return
	}
	c := rawCell{row: row, col: col, xf: xf, hasValue: true}
	switch v[0] {
	case 0x00: // string, in the following STRING record
		c.kind = xlsx.KindString
		p.add(c)
		if n := len(p.cells); n > 0 && p.cells[n-1].row == row && p.cells[n-1].col == col {
			p.pendStr = n - 1
		}
		return
	case 0x01:
		c.kind, c.boolean = xlsx.KindBool, v[2] != 0
	case 0x02:
		c.kind, c.str = xlsx.KindError, errorText(v[2])
	case 0x03: // empty string
		c.kind = xlsx.KindString
	default:
		return
	}
	p.add(c)
}

// row reads a ROW record: height, hidden flag, and row-level format.
func (p *sheetParser) row(d []byte) {
	if len(d) < 16 {
		return
	}
	le := binary.LittleEndian
	r := int(le.Uint16(d))
	if r >= maxRows {
		return
	}
	ht := le.Uint16(d[6:]) & 0x7FFF
	flags := le.Uint16(d[12:])
	if p.sheet.RowHeights == nil {
		p.sheet.RowHeights = map[int]float64{}
	}
	p.sheet.RowHeights[r] = float64(ht) / 20
	if flags&0x20 != 0 {
		if p.sheet.HiddenRows == nil {
			p.sheet.HiddenRows = map[int]bool{}
		}
		p.sheet.HiddenRows[r] = true
	}
	if flags&0x80 != 0 {
		xf := int(le.Uint16(d[14:]) & 0x0FFF)
		p.rowXfs[r] = xf
		if p.sheet.RowStyles == nil {
			p.sheet.RowStyles = map[int]*xlsx.Style{}
		}
		p.sheet.RowStyles[r] = p.w.styles.styleFor(xf)
	}
}

// colInfo reads a COLINFO record: the width, format, and hidden flag of a
// column range.
func (p *sheetParser) colInfo(d []byte) {
	if len(d) < 10 {
		return
	}
	le := binary.LittleEndian
	first, last := int(le.Uint16(d)), int(le.Uint16(d[2:]))
	width := float64(le.Uint16(d[4:])) / 256
	xf := int(le.Uint16(d[6:]))
	hidden := le.Uint16(d[8:])&0x01 != 0
	last = min(last, maxCols-1)
	for c := first; c <= last; c++ {
		if p.sheet.ColWidths == nil {
			p.sheet.ColWidths = map[int]float64{}
		}
		p.sheet.ColWidths[c] = width
		if hidden {
			if p.sheet.HiddenCols == nil {
				p.sheet.HiddenCols = map[int]bool{}
			}
			p.sheet.HiddenCols[c] = true
		}
		if xf != 15 && xf != 0 {
			// XF 15 is the default cell format; only a column with another
			// format styles its empty cells.
			p.colXfs[c] = xf
		}
	}
}

// merges reads a MERGEDCELLS record.
func (p *sheetParser) merges(d []byte) {
	if len(d) < 2 {
		return
	}
	le := binary.LittleEndian
	n := int(le.Uint16(d))
	for i, off := 0, 2; i < n && off+8 <= len(d); i, off = i+1, off+8 {
		r1, r2 := int(le.Uint16(d[off:])), int(le.Uint16(d[off+2:]))
		c1, c2 := int(le.Uint16(d[off+4:])), int(le.Uint16(d[off+6:]))
		if r2 < r1 || c2 < c1 || c2 >= maxCols {
			continue
		}
		if r1 == r2 && c1 == c2 {
			continue
		}
		p.sheet.Merges = append(p.sheet.Merges, xlsx.Merge{Row: r1, Col: c1, RowSpan: r2 - r1 + 1, ColSpan: c2 - c1 + 1})
	}
}

// finish builds the dense grid from the collected cells.
func (p *sheetParser) finish() error {
	s := p.sheet
	if p.frozen {
		s.FrozenCols, s.FrozenRows = p.paneX, p.paneY
	}
	if s.DefaultColWidth == 0 {
		base := p.defWidth
		if base == 0 {
			base = 8
		}
		s.DefaultColWidth = xlsx.DefaultColWidthFor(base, p.w.styles.defaultFont())
	}
	maxRow, maxCol := -1, -1
	for _, c := range p.cells {
		maxRow = max(maxRow, c.row)
		maxCol = max(maxCol, c.col)
	}
	if maxRow < 0 {
		return nil
	}
	if (maxRow+1)*(maxCol+1) > MaxGridCells {
		return fmt.Errorf("%w: used range is %d×%d cells (cap %d)", ErrTooLarge, maxRow+1, maxCol+1, MaxGridCells)
	}
	st := p.w.styles
	grid := make([][]xlsx.Cell, maxRow+1)
	for i := range grid {
		grid[i] = make([]xlsx.Cell, maxCol+1)
		rowXf, rowStyled := p.rowXfs[i]
		for j := range grid[i] {
			xf := 15 // the default cell format
			if rowStyled {
				xf = rowXf
			} else if colXf, ok := p.colXfs[j]; ok {
				xf = colXf
			}
			if xf >= len(st.resolved) {
				xf = 0
			}
			grid[i][j] = xlsx.Cell{StyleID: xf, Style: st.styleFor(xf)}
		}
	}
	for _, c := range p.cells {
		cell := xlsx.Cell{StyleID: c.xf, Style: st.styleFor(c.xf)}
		if c.hasValue {
			cell.Value, cell.Text = p.value(c)
		}
		grid[c.row][c.col] = cell
	}
	s.Cells = grid
	return nil
}

// value returns a cell's typed value and its display text, the way pkg/xlsx
// derives them from the same facts.
func (p *sheetParser) value(c rawCell) (xlsx.Value, string) {
	switch c.kind {
	case xlsx.KindString:
		return xlsx.Value{Kind: xlsx.KindString, S: c.str}, c.str
	case xlsx.KindBool:
		if c.boolean {
			return xlsx.Value{Kind: xlsx.KindBool, B: true}, "TRUE"
		}
		return xlsx.Value{Kind: xlsx.KindBool}, "FALSE"
	case xlsx.KindError:
		return xlsx.Value{Kind: xlsx.KindError, S: c.str}, c.str
	}
	text := numfmt.Format(c.num, p.w.styles.displayCode(c.xf), p.w.date1904)
	if c.kind == xlsx.KindDate {
		return xlsx.Value{Kind: xlsx.KindDate, F: c.num, T: numfmt.SerialToTime(c.num, p.w.date1904)}, text
	}
	return xlsx.Value{Kind: xlsx.KindNumber, F: c.num}, text
}
