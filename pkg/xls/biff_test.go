package xls

import (
	"encoding/binary"
	"math"
	"unicode/utf16"

	"github.com/nathanstitt/omnidoc/pkg/internal/cfb/cfbtest"
)

// This file writes BIFF records by hand for the unit tests.

func rec(id uint16, data ...[]byte) []byte {
	var body []byte
	for _, d := range data {
		body = append(body, d...)
	}
	out := binary.LittleEndian.AppendUint16(nil, id)
	out = binary.LittleEndian.AppendUint16(out, uint16(len(body)))
	return append(out, body...)
}

func u16(v ...int) []byte {
	var b []byte
	for _, x := range v {
		b = binary.LittleEndian.AppendUint16(b, uint16(x))
	}
	return b
}

func u32(v uint32) []byte { return binary.LittleEndian.AppendUint32(nil, v) }

func f64(f float64) []byte { return binary.LittleEndian.AppendUint64(nil, math.Float64bits(f)) }

// ustr is a BIFF8 XLUnicodeString body: flags byte and characters (UTF-16
// when the text needs it, else compressed). The count is not included.
func ustrBody(s string) []byte {
	units := utf16.Encode([]rune(s))
	high := false
	for _, u := range units {
		if u > 0xFF {
			high = true
		}
	}
	if !high {
		b := []byte{0}
		for _, u := range units {
			b = append(b, byte(u))
		}
		return b
	}
	b := []byte{1}
	for _, u := range units {
		b = binary.LittleEndian.AppendUint16(b, u)
	}
	return b
}

func ustr(s string) []byte { // XLUnicodeString: 16-bit count
	return append(u16(len(utf16.Encode([]rune(s)))), ustrBody(s)...)
}

func sustr(s string) []byte { // ShortXLUnicodeString: 8-bit count
	return append([]byte{byte(len(utf16.Encode([]rune(s))))}, ustrBody(s)...)
}

func bof(version, kind int) []byte { return rec(recBOF, u16(version, kind), make([]byte, 12)) }

func eof() []byte { return rec(recEOF) }

// fontRec is a BIFF8 FONT record.
func fontRec(name string, twips int, bold, italic bool, color int, underline byte) []byte {
	grbit := 0
	if italic {
		grbit |= 0x02
	}
	weight := 400
	if bold {
		weight = 700
	}
	return rec(recFont, u16(twips, grbit, color, weight, 0), []byte{underline, 0, 0, 0}, sustr(name))
}

// xfSpec is the part of a BIFF8 XF record the tests set.
type xfSpec struct {
	font, numFmt   int
	halign, valign byte
	wrap           bool
	pattern        byte
	fore           int
	borderLeft     byte
	borderColor    int
	unlocked       bool
}

func xfRec8(x xfSpec) []byte {
	prot := 0x01
	if x.unlocked {
		prot = 0
	}
	al := x.halign | x.valign<<4
	if x.wrap {
		al |= 0x08
	}
	b1 := uint32(x.borderLeft) | uint32(x.borderColor)<<16
	b2 := uint32(x.pattern) << 26
	fill := x.fore | 65<<7
	return rec(recXF, u16(x.font, x.numFmt, prot), []byte{al, 0, 0, 0}, u32(b1), u32(b2), u16(fill))
}

// defaultStyles is the globals a minimal BIFF8 workbook carries: one font
// (Arial 10) and 16 XFs (15 style XFs and the default cell XF 15).
func defaultStyles() [][]byte {
	out := [][]byte{fontRec("Arial", 200, false, false, 0x7FFF, 0)}
	for i := 0; i < 16; i++ {
		out = append(out, xfRec8(xfSpec{valign: 2}))
	}
	return out
}

type tsheet struct {
	name    string
	state   byte
	kind    byte
	records [][]byte
}

// biff8Stream writes a BIFF8 workbook stream: the globals, a BOUNDSHEET per
// sheet with the right offset, and each sheet substream.
func biff8Stream(globals [][]byte, sheets []tsheet) []byte {
	return biffStream(0x0600, globals, sheets, func(name string) []byte { return sustr(name) })
}

func biffStream(version int, globals [][]byte, sheets []tsheet, name func(string) []byte) []byte {
	build := func(offsets []uint32) []byte {
		out := bof(version, bofGlobals)
		for _, g := range globals {
			out = append(out, g...)
		}
		for i, s := range sheets {
			out = append(out, rec(recBoundSheet, u32(offsets[i]), []byte{s.state, s.kind}, name(s.name))...)
		}
		return append(out, eof()...)
	}
	offsets := make([]uint32, len(sheets))
	globalsLen := len(build(offsets))
	var subs []byte
	for i, s := range sheets {
		offsets[i] = uint32(globalsLen + len(subs))
		kind := bofWorksheet
		if s.kind == sheetKindChart {
			kind = bofChart
		}
		subs = append(subs, bof(version, kind)...)
		for _, r := range s.records {
			subs = append(subs, r...)
		}
		subs = append(subs, eof()...)
	}
	return append(build(offsets), subs...)
}

// xlsFile wraps a workbook stream in a compound file.
func xlsFile(stream []byte) []byte {
	return cfbtest.Build(false, []cfbtest.Stream{{Path: []string{"Workbook"}, Data: stream}})
}

// oneSheet is a BIFF8 file with the default styles plus extra globals, and
// one visible worksheet holding records.
func oneSheet(extraGlobals [][]byte, records ...[]byte) []byte {
	g := append(defaultStyles(), extraGlobals...)
	return xlsFile(biff8Stream(g, []tsheet{{name: "Sheet1", records: records}}))
}

func cellHdr(row, col, xf int) []byte { return u16(row, col, xf) }
