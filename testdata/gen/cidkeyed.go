package gen

import (
	"bytes"
	"encoding/binary"
	"sort"
)

// CIDKeyedCIDOffset is the amount SourceSansCIDKeyedOTF adds to every glyph's
// GID to get its CID, so a reader or writer that confuses the two picks the
// wrong glyph instead of passing by accident.
const CIDKeyedCIDOffset = 1000

// SourceSansCIDKeyedOTF returns Source Sans 3 with its CFF table rewritten from
// name-keyed to CID-keyed (ROS Adobe-Identity-0, one FDArray entry, FDSelect
// format 3) and a charset mapping GID g>0 to CID g+CIDKeyedCIDOffset. The glyph
// programs, subroutines and Private DICT are the original bytes, so it draws
// exactly like the source font; only the GID→CID mapping differs.
//
// CID-keyed CFF is what CJK OpenType fonts use, and the committed CJK fonts that
// are small enough to carry have an identity charset, which cannot tell a CID
// from a GID. Rewriting a committed font keeps the fixture hermetic and free of
// a new file.
func SourceSansCIDKeyedOTF() []byte {
	return replaceSFNTTable(sourceSansOTF, "CFF ", cidKeyedCFF(extractCFFTable(sourceSansOTF), CIDKeyedCIDOffset))
}

// cffIndexSpan returns the entries of the INDEX at off and the offset past it.
func cffIndexSpan(b []byte, off int) ([][]byte, int) {
	count := int(binary.BigEndian.Uint16(b[off:]))
	if count == 0 {
		return nil, off + 2
	}
	offSize := int(b[off+2])
	read := func(i int) int {
		v := 0
		for _, c := range b[off+3+i*offSize : off+3+(i+1)*offSize] {
			v = v<<8 | int(c)
		}
		return v
	}
	base := off + 3 + (count+1)*offSize - 1
	out := make([][]byte, count)
	for i := range out {
		out[i] = b[base+read(i) : base+read(i+1)]
	}
	return out, base + read(count)
}

// cffWriteIndex encodes entries as an INDEX with 4-byte offsets.
func cffWriteIndex(entries [][]byte) []byte {
	var b bytes.Buffer
	binary.Write(&b, binary.BigEndian, uint16(len(entries)))
	if len(entries) == 0 {
		return b.Bytes()
	}
	b.WriteByte(4)
	off := uint32(1)
	binary.Write(&b, binary.BigEndian, off)
	for _, e := range entries {
		off += uint32(len(e))
		binary.Write(&b, binary.BigEndian, off)
	}
	for _, e := range entries {
		b.Write(e)
	}
	return b.Bytes()
}

// cffDictOp is one DICT entry: its raw operand bytes and its operator (12xx
// for the two-byte escape).
type cffDictOp struct {
	operands []byte
	op       int
	ints     []int
}

// cffParseDict splits a DICT into entries, decoding integer operands.
func cffParseDict(d []byte) []cffDictOp {
	var out []cffDictOp
	start := 0
	var ints []int
	for i := 0; i < len(d); {
		b0 := d[i]
		switch {
		case b0 <= 21:
			op := int(b0)
			n := 1
			if b0 == 12 {
				op, n = 1200+int(d[i+1]), 2
			}
			out = append(out, cffDictOp{operands: d[start:i], op: op, ints: ints})
			i += n
			start, ints = i, nil
		case b0 == 28:
			ints = append(ints, int(int16(binary.BigEndian.Uint16(d[i+1:]))))
			i += 3
		case b0 == 29:
			ints = append(ints, int(int32(binary.BigEndian.Uint32(d[i+1:]))))
			i += 5
		case b0 == 30:
			i++
			for d[i]&0x0f != 0x0f && d[i]>>4 != 0x0f {
				i++
			}
			i++
			ints = append(ints, 0)
		case b0 <= 246:
			ints = append(ints, int(b0)-139)
			i++
		case b0 <= 250:
			ints = append(ints, (int(b0)-247)*256+int(d[i+1])+108)
			i += 2
		default:
			ints = append(ints, -(int(b0)-251)*256-int(d[i+1])-108)
			i += 2
		}
	}
	return out
}

// cffInt is a fixed-width (5-byte) integer operand, so offsets can be patched
// without changing a DICT's size.
func cffInt(v int) []byte {
	b := []byte{29, 0, 0, 0, 0}
	binary.BigEndian.PutUint32(b[1:], uint32(int32(v)))
	return b
}

func cffOp(op int) []byte {
	if op >= 1200 {
		return []byte{12, byte(op - 1200)}
	}
	return []byte{byte(op)}
}

// cidKeyedCFF rewrites a name-keyed CFF program as a CID-keyed one whose charset
// maps GID g>0 to CID g+offset.
func cidKeyedCFF(src []byte, offset int) []byte {
	hdrSize := int(src[2])
	_, nameEnd := cffIndexSpan(src, hdrSize)
	names := src[hdrSize:nameEnd]
	tops, topEnd := cffIndexSpan(src, nameEnd)
	strs, strEnd := cffIndexSpan(src, topEnd)
	_, gsubrEnd := cffIndexSpan(src, strEnd)
	gsubrs := src[strEnd:gsubrEnd]

	var keep []cffDictOp
	var charStringsOff, privSize, privOff int
	for _, e := range cffParseDict(tops[0]) {
		switch e.op {
		case 15, 16: // charset, Encoding: replaced / meaningless for a CID font
		case 17:
			charStringsOff = e.ints[0]
		case 18:
			privSize, privOff = e.ints[0], e.ints[1]
		default:
			keep = append(keep, e)
		}
	}
	glyphs, csEnd := cffIndexSpan(src, charStringsOff)
	charStrings := src[charStringsOff:csEnd]
	nGlyphs := len(glyphs)

	// The Private DICT and the local Subrs it points at (relative offset) are
	// copied as one block, so that relative offset stays valid.
	privEnd := privOff + privSize
	for _, e := range cffParseDict(src[privOff:privEnd]) {
		if e.op == 19 { // Subrs
			if _, end := cffIndexSpan(src, privOff+e.ints[0]); end > privEnd {
				privEnd = end
			}
		}
	}
	private := src[privOff:privEnd]

	// ROS names its strings by SID: append "Adobe" and "Identity".
	allStrs := append(append([][]byte(nil), strs...), []byte("Adobe"), []byte("Identity"))
	sidAdobe := 391 + len(strs)
	stringIndex := cffWriteIndex(allStrs)

	charset := []byte{2} // format 2: one range covering GIDs 1..n-1
	charset = binary.BigEndian.AppendUint16(charset, uint16(1+offset))
	charset = binary.BigEndian.AppendUint16(charset, uint16(nGlyphs-2))
	fdSelect := []byte{3, 0, 1, 0, 0, 0} // format 3: one range from GID 0, FD 0
	fdSelect = binary.BigEndian.AppendUint16(fdSelect, uint16(nGlyphs))

	topDict := func(charsetOff, csOff, fdArrayOff, fdSelectOff int) []byte {
		var b bytes.Buffer
		b.Write(cffInt(sidAdobe))
		b.Write(cffInt(sidAdobe + 1))
		b.Write(cffInt(0))
		b.Write(cffOp(1230)) // ROS comes first
		for _, e := range keep {
			b.Write(e.operands)
			b.Write(cffOp(e.op))
		}
		b.Write(cffInt(nGlyphs + offset))
		b.Write(cffOp(1234)) // CIDCount
		b.Write(cffInt(charsetOff))
		b.Write(cffOp(15))
		b.Write(cffInt(csOff))
		b.Write(cffOp(17))
		b.Write(cffInt(fdArrayOff))
		b.Write(cffOp(1236))
		b.Write(cffInt(fdSelectOff))
		b.Write(cffOp(1237))
		return b.Bytes()
	}
	fdArray := func(privOff int) []byte {
		fd := append(append(cffInt(privSize), cffInt(privOff)...), cffOp(18)...)
		return cffWriteIndex([][]byte{fd})
	}

	// Every offset is fixed-width, so the layout is computed once with zeros.
	topIndexLen := len(cffWriteIndex([][]byte{topDict(0, 0, 0, 0)}))
	charsetOff := 4 + len(names) + topIndexLen + len(stringIndex) + len(gsubrs)
	fdSelectOff := charsetOff + len(charset)
	csOff := fdSelectOff + len(fdSelect)
	fdArrayOff := csOff + len(charStrings)
	privateOff := fdArrayOff + len(fdArray(0))

	var out bytes.Buffer
	out.Write([]byte{1, 0, 4, src[3]})
	out.Write(names)
	out.Write(cffWriteIndex([][]byte{topDict(charsetOff, csOff, fdArrayOff, fdSelectOff)}))
	out.Write(stringIndex)
	out.Write(gsubrs)
	out.Write(charset)
	out.Write(fdSelect)
	out.Write(charStrings)
	out.Write(fdArray(privateOff))
	out.Write(private)
	return out.Bytes()
}

// replaceSFNTTable returns sfnt with table tag's bytes replaced, every table
// re-laid out 4-aligned and checksummed.
func replaceSFNTTable(src []byte, tag string, data []byte) []byte {
	n := int(binary.BigEndian.Uint16(src[4:]))
	tables := map[string][]byte{}
	var tags []string
	for i := 0; i < n; i++ {
		rec := src[12+16*i:]
		t := string(rec[0:4])
		o, l := binary.BigEndian.Uint32(rec[8:]), binary.BigEndian.Uint32(rec[12:])
		tables[t] = src[o : o+l]
		tags = append(tags, t)
	}
	tables[tag] = data
	sort.Strings(tags)

	var out bytes.Buffer
	out.Write(src[:12]) // flavor and the search fields depend only on n
	dir := 12 + 16*n
	body := []byte{}
	for _, t := range tags {
		d := tables[t]
		var sum uint32
		padded := append(append([]byte(nil), d...), make([]byte, (4-len(d)%4)%4)...)
		for i := 0; i < len(padded); i += 4 {
			sum += binary.BigEndian.Uint32(padded[i:])
		}
		out.WriteString(t)
		binary.Write(&out, binary.BigEndian, sum)
		binary.Write(&out, binary.BigEndian, uint32(dir+len(body)))
		binary.Write(&out, binary.BigEndian, uint32(len(d)))
		body = append(body, padded...)
	}
	out.Write(body)
	return out.Bytes()
}
