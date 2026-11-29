package xls

import (
	"fmt"

	"github.com/nathanstitt/omnidoc/pkg/internal/numfmt"
	"github.com/nathanstitt/omnidoc/pkg/xlsx"
)

// defaultPalette is Excel's default colour palette for indices 8–63
// ([MS-XLS] §2.5.161). A PALETTE record replaces it.
var defaultPalette = [56]string{
	"000000", "FFFFFF", "FF0000", "00FF00", "0000FF", "FFFF00", "FF00FF", "00FFFF",
	"800000", "008000", "000080", "808000", "800080", "008080", "C0C0C0", "808080",
	"9999FF", "993366", "FFFFCC", "CCFFFF", "660066", "FF8080", "0066CC", "CCCCFF",
	"000080", "FF00FF", "FFFF00", "00FFFF", "800080", "800000", "008080", "0000FF",
	"00CCFF", "CCFFFF", "CCFFCC", "FFFF99", "99CCFF", "FF99CC", "CC99FF", "FFCC99",
	"3366FF", "33CCCC", "99CC00", "FFCC00", "FF9900", "FF6600", "666699", "969696",
	"003366", "339966", "003300", "333300", "993300", "993366", "333399", "333333",
}

// fixedColors are indices 0–7, which no PALETTE record changes.
var fixedColors = [8]string{"000000", "FFFFFF", "FF0000", "00FF00", "0000FF", "FFFF00", "FF00FF", "00FFFF"}

// font is a FONT record.
type font struct {
	heightTwips uint16
	italic      bool
	strike      bool
	color       uint16
	weight      uint16
	underline   byte
	name        string
}

// xfRec is an XF record, decoded from the BIFF8 or BIFF5 layout.
type xfRec struct {
	font, numFmt      int
	locked, hidden    bool
	halign, valign    byte
	wrap, shrink      bool
	indent            int
	rotation          int
	dgLeft, dgRight   byte
	dgTop, dgBottom   byte
	dgDiag            byte
	icvLeft, icvRight uint16
	icvTop, icvBottom uint16
	icvDiag           uint16
	diagDown, diagUp  bool
	pattern           byte
	icvFore, icvBack  uint16
}

// styleTable holds the workbook's formatting records and the resolved Style
// of each XF.
type styleTable struct {
	palette   [56]string
	fonts     []font
	xfs       []xfRec
	customFmt map[int]string
	resolved  []*xlsx.Style
}

func newStyleTable() *styleTable {
	return &styleTable{palette: defaultPalette, customFmt: map[int]string{}}
}

// color converts a colour index to the model Color. Indices 0–63 carry the
// palette RGB as well as the index; 64, 65, and 0x7FFF (the system window
// colours and "automatic") are Auto.
func (st *styleTable) color(icv uint16) xlsx.Color {
	idx := int(icv)
	switch {
	case icv < 8:
		return xlsx.Color{RGB: fixedColors[icv], Indexed: &idx}
	case icv < 64:
		return xlsx.Color{RGB: st.palette[icv-8], Indexed: &idx}
	default:
		return xlsx.Color{Auto: true}
	}
}

// fontAt returns FONT record ifnt. BIFF numbers fonts 0, 1, 2, 3, 5, 6, …:
// index 4 does not exist, so ifnt ≥ 5 is record ifnt−1.
func (st *styleTable) fontAt(ifnt int) (font, bool) {
	if ifnt >= 4 {
		ifnt--
	}
	if ifnt < 0 || ifnt >= len(st.fonts) {
		return font{}, false
	}
	return st.fonts[ifnt], true
}

func (st *styleTable) modelFont(f font) xlsx.Font {
	out := xlsx.Font{
		Bold:   f.weight >= 700,
		Italic: f.italic,
		Strike: f.strike,
		Size:   float64(f.heightTwips) / 20,
		Name:   f.name,
		Color:  st.color(f.color),
	}
	switch f.underline {
	case 0x01:
		out.Underline = "single"
	case 0x02:
		out.Underline = "double"
	case 0x21:
		out.Underline = "singleAccounting"
	case 0x22:
		out.Underline = "doubleAccounting"
	}
	return out
}

// defaultFont is the font of the Normal style: FONT record 0.
func (st *styleTable) defaultFont() xlsx.Font {
	if f, ok := st.fontAt(0); ok {
		return st.modelFont(f)
	}
	return xlsx.Font{}
}

var hAlign = [8]string{"", "left", "center", "right", "fill", "justify", "centerContinuous", "distributed"}

var vAlign = [8]string{"top", "center", "", "justify", "distributed", "", "", ""}

// borderStyles maps a BIFF line style to the OOXML border style name.
var borderStyles = [14]string{
	"", "thin", "medium", "dashed", "dotted", "thick", "double", "hair",
	"mediumDashed", "dashDot", "mediumDashDot", "dashDotDot", "mediumDashDotDot", "slantDashDot",
}

// fillPatterns maps a BIFF fill pattern to the OOXML pattern name.
var fillPatterns = [19]string{
	"", "solid", "mediumGray", "darkGray", "lightGray", "darkHorizontal", "darkVertical",
	"darkDown", "darkUp", "darkGrid", "darkTrellis", "lightHorizontal", "lightVertical",
	"lightDown", "lightUp", "lightGrid", "lightTrellis", "gray125", "gray0625",
}

func (st *styleTable) edge(dg byte, icv uint16) xlsx.Edge {
	if dg == 0 || int(dg) >= len(borderStyles) {
		return xlsx.Edge{}
	}
	return xlsx.Edge{Style: borderStyles[dg], Color: st.color(icv)}
}

// resolve builds the Style of every XF. It runs once, after the globals.
func (st *styleTable) resolve() {
	def := st.defaultFont()
	st.resolved = make([]*xlsx.Style, len(st.xfs))
	for i, x := range st.xfs {
		s := &xlsx.Style{NumFmtID: x.numFmt, NumFmt: st.structuredCode(x.numFmt)}
		if f, ok := st.fontAt(x.font); ok {
			s.Font = st.modelFont(f)
		}
		if s.Font.Size == 0 {
			s.Font.Size = def.Size
		}
		if s.Font.Name == "" {
			s.Font.Name = def.Name
		}
		if int(x.pattern) < len(fillPatterns) && x.pattern != 0 {
			s.Fill = xlsx.Fill{Pattern: fillPatterns[x.pattern], Fg: st.color(x.icvFore), Bg: st.color(x.icvBack)}
		}
		s.Border = xlsx.Border{
			Left:         st.edge(x.dgLeft, x.icvLeft),
			Right:        st.edge(x.dgRight, x.icvRight),
			Top:          st.edge(x.dgTop, x.icvTop),
			Bottom:       st.edge(x.dgBottom, x.icvBottom),
			Diagonal:     st.edge(x.dgDiag, x.icvDiag),
			DiagonalDown: x.diagDown && x.dgDiag != 0,
			DiagonalUp:   x.diagUp && x.dgDiag != 0,
		}
		s.Alignment = xlsx.Alignment{
			Horizontal:   hAlign[x.halign&7],
			Vertical:     vAlign[x.valign&7],
			WrapText:     x.wrap,
			Indent:       x.indent,
			TextRotation: x.rotation,
			ShrinkToFit:  x.shrink,
		}
		if !x.locked || x.hidden {
			s.Protection = &xlsx.Protection{Locked: x.locked, Hidden: x.hidden}
		}
		st.resolved[i] = s
	}
}

var zeroStyle = &xlsx.Style{}

// styleFor returns the resolved Style of XF ixfe, or the zero Style when the
// index is out of range. It is never nil.
func (st *styleTable) styleFor(ixfe int) *xlsx.Style {
	if ixfe < 0 || ixfe >= len(st.resolved) {
		return zeroStyle
	}
	return st.resolved[ixfe]
}

func (st *styleTable) numFmtOf(ixfe int) int {
	if ixfe < 0 || ixfe >= len(st.xfs) {
		return 0
	}
	return st.xfs[ixfe].numFmt
}

// displayCode is the format code the display formatter uses: a FORMAT record
// first, else the builtin subset pkg/xlsx consults (dates, times, percents).
func (st *styleTable) displayCode(ixfe int) string {
	id := st.numFmtOf(ixfe)
	if code, ok := st.customFmt[id]; ok {
		return code
	}
	code, _ := numfmt.BuiltinDisplay(id)
	return code
}

// structuredCode is the format code for Style.NumFmt and date typing: a
// FORMAT record first, else the complete builtin table.
func (st *styleTable) structuredCode(id int) string {
	if code, ok := st.customFmt[id]; ok {
		return code
	}
	code, _ := numfmt.Builtin(id)
	return code
}

// parseFont reads a FONT record. BIFF8 stores the name as a
// ShortXLUnicodeString, BIFF5 as a byte string in the code page.
func (w *wbParser) parseFont(r record) error {
	c := newCursor(r)
	f := font{heightTwips: c.u16()}
	grbit := c.u16()
	f.italic = grbit&0x02 != 0
	f.strike = grbit&0x08 != 0
	f.color = c.u16()
	f.weight = c.u16()
	c.u16() // escapement
	f.underline = c.u8()
	c.skip(3) // family, charset, reserved
	if w.biff == 8 {
		f.name = c.unicodeString(true)
	} else {
		f.name = w.byteString(c, 1)
	}
	if c.bad {
		return fmt.Errorf("%w: FONT record too short", ErrCorrupt)
	}
	w.styles.fonts = append(w.styles.fonts, f)
	return nil
}

// parseXF reads an XF record in the BIFF8 (20-byte) or BIFF5 (16-byte)
// layout.
func (w *wbParser) parseXF(r record) error {
	c := newCursor(r)
	var x xfRec
	x.font = int(c.u16())
	x.numFmt = int(c.u16())
	prot := c.u16()
	x.locked = prot&0x01 != 0
	x.hidden = prot&0x02 != 0
	if w.biff == 8 {
		al := c.u8()
		x.halign = al & 0x07
		x.wrap = al&0x08 != 0
		x.valign = (al >> 4) & 0x07
		x.rotation = int(c.u8())
		ind := c.u8()
		x.indent = int(ind & 0x0F)
		x.shrink = ind&0x10 != 0
		c.u8() // used-attribute flags
		b1 := c.u32()
		b2 := c.u32()
		fill := c.u16()
		x.dgLeft = byte(b1 & 0x0F)
		x.dgRight = byte(b1 >> 4 & 0x0F)
		x.dgTop = byte(b1 >> 8 & 0x0F)
		x.dgBottom = byte(b1 >> 12 & 0x0F)
		x.icvLeft = uint16(b1 >> 16 & 0x7F)
		x.icvRight = uint16(b1 >> 23 & 0x7F)
		x.diagDown = b1>>30&1 != 0
		x.diagUp = b1>>31&1 != 0
		x.icvTop = uint16(b2 & 0x7F)
		x.icvBottom = uint16(b2 >> 7 & 0x7F)
		x.icvDiag = uint16(b2 >> 14 & 0x7F)
		x.dgDiag = byte(b2 >> 21 & 0x0F)
		x.pattern = byte(b2 >> 26 & 0x3F)
		x.icvFore = fill & 0x7F
		x.icvBack = fill >> 7 & 0x7F
	} else {
		al := c.u16()
		x.halign = byte(al & 0x07)
		x.wrap = al&0x08 != 0
		x.valign = byte(al >> 4 & 0x07)
		switch al >> 8 & 0x03 { // orientation
		case 1:
			x.rotation = 255 // stacked letters
		case 2:
			x.rotation = 90
		case 3:
			x.rotation = 180 // 90° clockwise, as OOXML numbers it
		}
		b1 := c.u32()
		b2 := c.u32()
		x.icvFore = uint16(b1 & 0x7F)
		x.icvBack = uint16(b1 >> 7 & 0x7F)
		x.pattern = byte(b1 >> 16 & 0x3F)
		x.dgBottom = byte(b1 >> 22 & 0x07)
		x.icvBottom = uint16(b1 >> 25 & 0x7F)
		x.dgTop = byte(b2 & 0x07)
		x.dgLeft = byte(b2 >> 3 & 0x07)
		x.dgRight = byte(b2 >> 6 & 0x07)
		x.icvTop = uint16(b2 >> 9 & 0x7F)
		x.icvLeft = uint16(b2 >> 16 & 0x7F)
		x.icvRight = uint16(b2 >> 23 & 0x7F)
	}
	if c.bad {
		return fmt.Errorf("%w: XF record too short", ErrCorrupt)
	}
	w.styles.xfs = append(w.styles.xfs, x)
	return nil
}

// parsePalette reads a PALETTE record, which replaces colours 8 onward.
func (w *wbParser) parsePalette(r record) {
	c := newCursor(r)
	n := int(c.u16())
	for i := 0; i < n && i < len(w.styles.palette) && c.left() >= 4; i++ {
		b := c.bytes(4)
		w.styles.palette[i] = fmt.Sprintf("%02X%02X%02X", b[0], b[1], b[2])
	}
}

// parseFormat reads a FORMAT record: a number-format id and its code.
func (w *wbParser) parseFormat(r record) {
	c := newCursor(r)
	id := int(c.u16())
	var code string
	if w.biff == 8 {
		code = c.unicodeString(false)
	} else {
		code = w.byteString(c, 1)
	}
	if !c.bad {
		w.styles.customFmt[id] = code
	}
}
