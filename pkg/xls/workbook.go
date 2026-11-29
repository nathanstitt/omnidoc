package xls

import (
	"context"
	"encoding/binary"
	"fmt"

	"golang.org/x/text/encoding"

	"github.com/nathanstitt/omnidoc/pkg/xlsx"
)

// boundSheet is a BOUNDSHEET record: where a sheet's substream starts, its
// name, its visibility, and its kind.
type boundSheet struct {
	offset uint32
	state  byte
	kind   byte
	name   string
}

// BOUNDSHEET sheet kinds.
const (
	sheetKindChart = 0x02
	sheetKindVBA   = 0x06
)

// wbParser holds the state of one workbook parse.
type wbParser struct {
	stream   []byte
	biff     int // 8 for BIFF8, 5 for BIFF5/BIFF7
	codePage uint16
	dec      *encoding.Decoder
	date1904 bool
	sst      []string
	styles   *styleTable
	sheets   []boundSheet
}

// biffVersion reads the BOF record at the start of the stream and returns 8
// or 5, or an error for an older or unknown version.
func biffVersion(stream []byte) (int, error) {
	if len(stream) < 8 {
		return 0, fmt.Errorf("%w: workbook stream is %d bytes", ErrCorrupt, len(stream))
	}
	le := binary.LittleEndian
	switch id := le.Uint16(stream); id {
	case recBOF:
		switch v := le.Uint16(stream[4:]); v {
		case 0x0600:
			return 8, nil
		case 0x0500:
			return 5, nil
		default:
			return 0, fmt.Errorf("%w: BOF version %#04x", ErrUnsupportedVersion, v)
		}
	case recBOF2, recBOF3, recBOF4:
		return 0, fmt.Errorf("%w: BIFF%d", ErrUnsupportedVersion, map[uint16]int{recBOF2: 2, recBOF3: 3, recBOF4: 4}[id])
	default:
		return 0, fmt.Errorf("%w: workbook stream starts with record %#04x, not BOF", ErrCorrupt, id)
	}
}

func parseWorkbook(ctx context.Context, stream []byte) (*xlsx.Workbook, error) {
	biff, err := biffVersion(stream)
	if err != nil {
		return nil, err
	}
	w := &wbParser{stream: stream, biff: biff, codePage: 1252, styles: newStyleTable()}
	w.dec = codePageDecoder(w.codePage)
	if err := w.parseGlobals(); err != nil {
		return nil, err
	}
	w.styles.resolve()

	wb := &xlsx.Workbook{Date1904: w.date1904, DefaultFont: w.styles.defaultFont()}
	for _, bs := range w.sheets {
		if err := ctx.Err(); err != nil {
			return nil, err
		}
		if bs.kind == sheetKindVBA {
			continue // a VBA module is not a sheet
		}
		sheet := xlsx.Sheet{Name: bs.name}
		switch bs.state & 0x03 {
		case 1:
			sheet.Visibility = xlsx.SheetHidden
		case 2:
			sheet.Visibility = xlsx.SheetVeryHidden
		}
		if bs.kind != sheetKindChart {
			if err := w.parseSheet(ctx, bs, &sheet); err != nil {
				return nil, fmt.Errorf("sheet %q: %w", bs.name, err)
			}
		}
		if sheet.DefaultColWidth == 0 {
			sheet.DefaultColWidth = xlsx.DefaultColWidthFor(8, wb.DefaultFont)
		}
		wb.Sheets = append(wb.Sheets, sheet)
	}
	return wb, nil
}

// parseGlobals reads the workbook-globals substream, up to its EOF.
func (w *wbParser) parseGlobals() error {
	rr := &recordReader{b: w.stream}
	first := true
	for {
		rec, ok, err := rr.next()
		if err != nil {
			return err
		}
		if !ok {
			return fmt.Errorf("%w: workbook globals have no EOF record", ErrCorrupt)
		}
		if first {
			first = false
			continue // the BOF that biffVersion read
		}
		switch rec.id {
		case recEOF:
			return nil
		case recFilePass:
			return ErrEncrypted
		case recCodePage:
			if len(rec.data) >= 2 {
				w.codePage = binary.LittleEndian.Uint16(rec.data)
				w.dec = codePageDecoder(w.codePage)
			}
		case recDateMode:
			w.date1904 = len(rec.data) >= 2 && binary.LittleEndian.Uint16(rec.data) == 1
		case recBoundSheet:
			if err := w.parseBoundSheet(rec); err != nil {
				return err
			}
		case recSST:
			w.parseSST(rec)
		case recFormat, recFormat4:
			w.parseFormat(rec)
		case recFont:
			if err := w.parseFont(rec); err != nil {
				return err
			}
		case recXF:
			if err := w.parseXF(rec); err != nil {
				return err
			}
		case recPalette:
			w.parsePalette(rec)
		}
	}
}

func (w *wbParser) parseBoundSheet(r record) error {
	c := newCursor(r)
	bs := boundSheet{offset: c.u32(), state: c.u8(), kind: c.u8()}
	if w.biff == 8 {
		bs.name = c.unicodeString(true)
	} else {
		bs.name = w.byteString(c, 1)
	}
	if c.bad {
		return fmt.Errorf("%w: BOUNDSHEET record too short", ErrCorrupt)
	}
	w.sheets = append(w.sheets, bs)
	return nil
}

// parseSST reads the shared string table. The strings may cross CONTINUE
// boundaries anywhere, including inside their character data. A table cut
// short keeps the strings read so far; a LABELSST that points past them
// shows an empty string, as pkg/xlsx does for a bad shared-string index.
func (w *wbParser) parseSST(r record) {
	c := newCursor(r)
	c.u32() // total references
	unique := int(c.u32())
	// Each string takes at least 3 bytes, which bounds the allocation.
	w.sst = make([]string, 0, min(unique, c.left()/3))
	for i := 0; i < unique && c.left() > 0 && !c.bad; i++ {
		n := int(c.u16())
		s := c.stringBody(n)
		if c.bad {
			break
		}
		w.sst = append(w.sst, s)
	}
}

// byteString reads a BIFF5 byte string whose length is a countBytes-byte
// count (1 or 2) and decodes it through the code page.
func (w *wbParser) byteString(c *cursor, countBytes int) string {
	var n int
	if countBytes == 1 {
		n = int(c.u8())
	} else {
		n = int(c.u16())
	}
	return decodeBytes(w.dec, c.bytes(n))
}

// cellString reads the string of a LABEL, RSTRING, or STRING record: a
// BIFF8 XLUnicodeString, or a BIFF5 byte string with a 16-bit count.
func (w *wbParser) cellString(c *cursor) string {
	if w.biff == 8 {
		return c.unicodeString(false)
	}
	return w.byteString(c, 2)
}
