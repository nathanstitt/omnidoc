package xls

import (
	"encoding/binary"
	"fmt"
	"unicode/utf16"
)

// Record ids ([MS-XLS] §2.3).
const (
	recFormula      = 0x0006
	recEOF          = 0x000A
	recFont         = 0x0031
	recFilePass     = 0x002F
	recContinue     = 0x003C
	recPane         = 0x0041
	recCodePage     = 0x0042
	recDefColWidth  = 0x0055
	recColInfo      = 0x007D
	recBoundSheet   = 0x0085
	recPalette      = 0x0092
	recStdWidth     = 0x0099
	recMulRK        = 0x00BD
	recMulBlank     = 0x00BE
	recRString      = 0x00D6
	recXF           = 0x00E0
	recMergedCells  = 0x00E5
	recSST          = 0x00FC
	recLabelSST     = 0x00FD
	recBlank        = 0x0201
	recNumber       = 0x0203
	recLabel        = 0x0204
	recBoolErr      = 0x0205
	recString       = 0x0207
	recRow          = 0x0208
	recDefRowHeight = 0x0225
	recWindow2      = 0x023E
	recRK           = 0x027E
	recFormat       = 0x041E
	recFormat4      = 0x001E // FORMAT in BIFF4 and earlier; also BIFF5 writers
	recSheetExt     = 0x0862
	recDateMode     = 0x0022
	recBOF          = 0x0809
	recBOF2         = 0x0009
	recBOF3         = 0x0209
	recBOF4         = 0x0409
)

// BOF substream types.
const (
	bofGlobals   = 0x0005
	bofWorksheet = 0x0010
	bofChart     = 0x0020
)

// record is one BIFF record with any CONTINUE records that follow it joined
// into data. breaks holds the offset in data where each CONTINUE began, for
// the string decoder, which must read a new flags byte at each break.
type record struct {
	id     uint16
	data   []byte
	breaks []int
}

// recordReader iterates the records of a BIFF stream from an offset.
type recordReader struct {
	b   []byte
	pos int
}

// next returns the next record. ok is false at the end of the stream; err
// reports a record whose length runs past the end of the stream.
func (r *recordReader) next() (rec record, ok bool, err error) {
	if r.pos+4 > len(r.b) {
		return record{}, false, nil
	}
	le := binary.LittleEndian
	id := le.Uint16(r.b[r.pos:])
	n := int(le.Uint16(r.b[r.pos+2:]))
	start := r.pos + 4
	if start+n > len(r.b) {
		return record{}, false, fmt.Errorf("%w: record %#04x at offset %d runs past the end of the stream", ErrCorrupt, id, r.pos)
	}
	rec = record{id: id, data: r.b[start : start+n]}
	r.pos = start + n
	joined := false
	for r.pos+4 <= len(r.b) && le.Uint16(r.b[r.pos:]) == recContinue {
		m := int(le.Uint16(r.b[r.pos+2:]))
		cs := r.pos + 4
		if cs+m > len(r.b) {
			return record{}, false, fmt.Errorf("%w: CONTINUE at offset %d runs past the end of the stream", ErrCorrupt, r.pos)
		}
		if !joined {
			rec.data = append([]byte(nil), rec.data...)
			joined = true
		}
		rec.breaks = append(rec.breaks, len(rec.data))
		rec.data = append(rec.data, r.b[cs:cs+m]...)
		r.pos = cs + m
	}
	return rec, true, nil
}

// cursor reads little-endian fields and strings from a record. A read past
// the end sets bad and returns zero values; callers check bad once at the
// end of a record.
type cursor struct {
	d      []byte
	p      int
	breaks []int
	bad    bool
}

func newCursor(r record) *cursor { return &cursor{d: r.data, breaks: r.breaks} }

func (c *cursor) left() int { return len(c.d) - c.p }

func (c *cursor) skip(n int) {
	if n < 0 || n > c.left() {
		c.bad = true
		c.p = len(c.d)
		return
	}
	c.p += n
}

func (c *cursor) u8() byte {
	if c.left() < 1 {
		c.bad = true
		return 0
	}
	v := c.d[c.p]
	c.p++
	return v
}

func (c *cursor) u16() uint16 {
	if c.left() < 2 {
		c.bad = true
		c.p = len(c.d)
		return 0
	}
	v := binary.LittleEndian.Uint16(c.d[c.p:])
	c.p += 2
	return v
}

func (c *cursor) u32() uint32 {
	if c.left() < 4 {
		c.bad = true
		c.p = len(c.d)
		return 0
	}
	v := binary.LittleEndian.Uint32(c.d[c.p:])
	c.p += 4
	return v
}

func (c *cursor) bytes(n int) []byte {
	if n < 0 || n > c.left() {
		c.bad = true
		c.p = len(c.d)
		return nil
	}
	v := c.d[c.p : c.p+n]
	c.p += n
	return v
}

// nextBreak returns the first CONTINUE boundary at or after the cursor, or
// the end of the data.
func (c *cursor) nextBreak() int {
	for _, b := range c.breaks {
		if b >= c.p {
			return b
		}
	}
	return len(c.d)
}

// chars reads n characters of a BIFF8 string whose first run is UTF-16 when
// high is set and "compressed" (one byte per character, the low byte of a
// UTF-16 unit) otherwise. Where the character data crosses a CONTINUE
// boundary, the new record starts with a flags byte that sets the width of
// the rest ([MS-XLS] §2.5.293).
func (c *cursor) chars(n int, high bool) string {
	units := make([]uint16, 0, min(n, c.left()))
	for n > 0 {
		brk := c.nextBreak()
		if brk == c.p {
			if c.p >= len(c.d) {
				c.bad = true
				break
			}
			high = c.d[c.p]&0x01 != 0
			c.p++
			continue
		}
		per := 1
		if high {
			per = 2
		}
		take := min(n, (brk-c.p)/per)
		if take == 0 {
			// Half a UTF-16 unit before the boundary: a broken record.
			c.bad = true
			c.p = brk
			break
		}
		for i := 0; i < take; i++ {
			if high {
				units = append(units, binary.LittleEndian.Uint16(c.d[c.p:]))
				c.p += 2
			} else {
				units = append(units, uint16(c.d[c.p]))
				c.p++
			}
		}
		n -= take
	}
	return string(utf16.Decode(units))
}

// unicodeString reads a BIFF8 XLUnicodeString (16-bit count) or, with
// short, a ShortXLUnicodeString (8-bit count). Rich-text runs and phonetic
// data, when the flags announce them, are skipped.
func (c *cursor) unicodeString(short bool) string {
	var n int
	if short {
		n = int(c.u8())
	} else {
		n = int(c.u16())
	}
	return c.stringBody(n)
}

// stringBody reads the flags byte and the body of an XLUnicodeString or an
// XLUnicodeRichExtendedString whose count n has been read.
func (c *cursor) stringBody(n int) string {
	flags := c.u8()
	runs, ext := 0, 0
	if flags&0x08 != 0 {
		runs = int(c.u16())
	}
	if flags&0x04 != 0 {
		ext = int(c.u32())
	}
	if c.bad {
		return ""
	}
	s := c.chars(n, flags&0x01 != 0)
	c.skip(4 * runs)
	if ext > 0 {
		c.skip(ext)
	}
	return s
}
