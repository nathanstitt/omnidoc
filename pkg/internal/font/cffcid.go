package font

import (
	"encoding/binary"
	"errors"
)

// CFFGIDToCID returns the GID→CID table of a CID-keyed CFF program, read from
// its charset (CFF spec, Technical Note #5176, §13 and §18). data is a bare CFF
// program or an sfnt carrying a "CFF " table. ok is false for a name-keyed
// program (no ROS operator in its Top DICT), which is the common case for Latin
// OpenType, and for anything that does not parse.
//
// It exists because a CIDFontType0 in PDF selects glyphs by CID: for a CID-keyed
// program the CID goes through the charset to reach a glyph, while for a
// name-keyed one the CID is the GID (ISO 32000-2 §9.7.4.2). A writer that emits
// GIDs, and a reader that looks glyphs up by them, both need the table to cross
// between the two. The input may be untrusted, so every read is bounds-checked.
func CFFGIDToCID(data []byte) (gidToCID []uint16, ok bool) {
	if tables, _, err := ParseSFNTTables(data); err == nil {
		if cff, found := tables["CFF "]; found {
			data = cff
		}
	}
	t, err := cffCharset(data)
	if err != nil {
		return nil, false
	}
	return t, true
}

var errCFF = errors.New("font: cff: malformed")

// cffIndex reads the CFF INDEX at off and returns its entries and the offset
// just past it.
func cffIndex(b []byte, off int) (entries [][]byte, end int, err error) {
	if off < 0 || off+2 > len(b) {
		return nil, 0, errCFF
	}
	count := int(binary.BigEndian.Uint16(b[off:]))
	if count == 0 {
		return nil, off + 2, nil
	}
	if off+3 > len(b) {
		return nil, 0, errCFF
	}
	offSize := int(b[off+2])
	if offSize < 1 || offSize > 4 {
		return nil, 0, errCFF
	}
	offs := off + 3
	dataStart := offs + (count+1)*offSize - 1 // offsets are 1-based
	if dataStart >= len(b) {
		return nil, 0, errCFF
	}
	read := func(i int) int {
		v := 0
		for _, c := range b[offs+i*offSize : offs+(i+1)*offSize] {
			v = v<<8 | int(c)
		}
		return dataStart + v
	}
	entries = make([][]byte, count)
	prev := read(0)
	for i := 1; i <= count; i++ {
		next := read(i)
		if next < prev || next > len(b) {
			return nil, 0, errCFF
		}
		entries[i-1] = b[prev:next]
		prev = next
	}
	return entries, prev, nil
}

// cffTopDict reads the operators of a Top DICT that matter here: whether ROS is
// present, and the charset and CharStrings offsets. Real operands are skipped.
func cffTopDict(d []byte) (isCID bool, charset, charStrings int, err error) {
	var operands []int
	for i := 0; i < len(d); {
		b0 := d[i]
		switch {
		case b0 == 12: // two-byte operator
			if i+1 >= len(d) {
				return false, 0, 0, errCFF
			}
			if d[i+1] == 30 { // ROS
				isCID = true
			}
			operands = operands[:0]
			i += 2
		case b0 <= 21:
			switch b0 {
			case 15:
				if len(operands) > 0 {
					charset = operands[len(operands)-1]
				}
			case 17:
				if len(operands) > 0 {
					charStrings = operands[len(operands)-1]
				}
			}
			operands = operands[:0]
			i++
		case b0 == 28:
			if i+3 > len(d) {
				return false, 0, 0, errCFF
			}
			operands = append(operands, int(int16(binary.BigEndian.Uint16(d[i+1:]))))
			i += 3
		case b0 == 29:
			if i+5 > len(d) {
				return false, 0, 0, errCFF
			}
			operands = append(operands, int(int32(binary.BigEndian.Uint32(d[i+1:]))))
			i += 5
		case b0 == 30: // real: nibbles up to an 0xf terminator
			i++
			for i < len(d) && d[i]&0x0f != 0x0f && d[i]>>4 != 0x0f {
				i++
			}
			i++
			operands = append(operands, 0)
		case b0 >= 32 && b0 <= 246:
			operands = append(operands, int(b0)-139)
			i++
		case b0 >= 247 && b0 <= 254:
			if i+2 > len(d) {
				return false, 0, 0, errCFF
			}
			v := (int(b0)-247)*256 + int(d[i+1]) + 108
			if b0 >= 251 {
				v = -(int(b0)-251)*256 - int(d[i+1]) - 108
			}
			operands = append(operands, v)
			i += 2
		default: // reserved
			return false, 0, 0, errCFF
		}
	}
	return isCID, charset, charStrings, nil
}

// cffCharset returns the GID→CID table of a CID-keyed bare CFF program, or an
// error for a name-keyed or malformed one.
func cffCharset(b []byte) ([]uint16, error) {
	if len(b) < 4 {
		return nil, errCFF
	}
	_, off, err := cffIndex(b, int(b[2])) // Name INDEX, after the header
	if err != nil {
		return nil, err
	}
	tops, _, err := cffIndex(b, off)
	if err != nil || len(tops) == 0 {
		return nil, errCFF
	}
	isCID, charset, charStrings, err := cffTopDict(tops[0])
	if err != nil || !isCID {
		return nil, errCFF
	}
	glyphs, _, err := cffIndex(b, charStrings)
	if err != nil || len(glyphs) == 0 {
		return nil, errCFF
	}
	n := len(glyphs)
	out := make([]uint16, n) // GID 0 is .notdef, CID 0
	if charset <= 2 {
		// The predefined charsets are SID lists for name-keyed fonts; a CID-keyed
		// font that names one has no charset to speak of, so CIDs are GIDs.
		for g := range out {
			out[g] = uint16(g)
		}
		return out, nil
	}
	if charset >= len(b) {
		return nil, errCFF
	}
	p := charset + 1
	g := 1
	switch b[charset] {
	case 0:
		for ; g < n; g++ {
			if p+2 > len(b) {
				return nil, errCFF
			}
			out[g] = binary.BigEndian.Uint16(b[p:])
			p += 2
		}
	case 1, 2:
		wide := b[charset] == 2
		for g < n {
			size := 3
			if wide {
				size = 4
			}
			if p+size > len(b) {
				return nil, errCFF
			}
			first := int(binary.BigEndian.Uint16(b[p:]))
			left := int(b[p+2])
			if wide {
				left = int(binary.BigEndian.Uint16(b[p+2:]))
			}
			p += size
			for j := 0; j <= left && g < n; j++ {
				out[g] = uint16(first + j)
				g++
			}
		}
	default:
		return nil, errCFF
	}
	return out, nil
}
