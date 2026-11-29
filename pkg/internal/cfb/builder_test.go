package cfb

import (
	"encoding/binary"
	"unicode/utf16"
)

// testStream is one stream for buildCFB: path is the entry path from the
// root (one storage level is enough for the tests).
type testStream struct {
	path []string
	data []byte
}

// buildCFB writes a compound file with the given streams. Streams under 4096
// bytes go in the mini stream, the way real writers place them. Storages are
// created for every path prefix. v4 selects 4096-byte sectors.
func buildCFB(v4 bool, streams []testStream) []byte {
	ss := 512
	if v4 {
		ss = 4096
	}
	le := binary.LittleEndian
	type node struct {
		name     string
		typ      byte
		data     []byte
		start    uint32
		size     uint64
		kids     []int
		child    uint32
		right    uint32
		parentID int
	}
	nodes := []*node{{name: "Root Entry", typ: typeRoot, start: endOfChain, child: noStream, right: noStream}}
	find := func(parent int, name string) int {
		for _, k := range nodes[parent].kids {
			if nodes[k].name == name {
				return k
			}
		}
		return -1
	}
	for _, s := range streams {
		parent := 0
		for i, name := range s.path {
			last := i == len(s.path)-1
			id := find(parent, name)
			if id < 0 {
				n := &node{name: name, typ: typeStorage, start: 0, child: noStream, right: noStream, parentID: parent}
				if last {
					n.typ = typeStream
					n.data = s.data
					n.size = uint64(len(s.data))
				}
				nodes = append(nodes, n)
				id = len(nodes) - 1
				nodes[parent].kids = append(nodes[parent].kids, id)
			}
			parent = id
		}
	}
	for _, n := range nodes {
		if len(n.kids) > 0 {
			n.child = uint32(n.kids[0])
			for i := 0; i+1 < len(n.kids); i++ {
				nodes[n.kids[i]].right = uint32(n.kids[i+1])
			}
		}
	}

	var secs [][]byte
	var fat []uint32
	alloc := func(data []byte, size int) uint32 {
		if len(data) == 0 {
			return endOfChain
		}
		start := uint32(len(secs))
		for off := 0; off < len(data); off += size {
			sec := make([]byte, size)
			copy(sec, data[off:])
			secs = append(secs, sec)
			fat = append(fat, uint32(len(secs)))
		}
		fat[len(fat)-1] = endOfChain
		return start
	}

	// Mini stream and mini FAT.
	var mini []byte
	var miniFAT []uint32
	for _, n := range nodes {
		if n.typ != typeStream || len(n.data) == 0 || len(n.data) >= 4096 {
			continue
		}
		n.start = uint32(len(mini) / 64)
		for off := 0; off < len(n.data); off += 64 {
			chunk := make([]byte, 64)
			copy(chunk, n.data[off:])
			mini = append(mini, chunk...)
			miniFAT = append(miniFAT, uint32(len(mini)/64))
		}
		miniFAT[len(miniFAT)-1] = endOfChain
	}
	for _, n := range nodes {
		if n.typ == typeStream && len(n.data) >= 4096 {
			n.start = alloc(n.data, ss)
		} else if n.typ == typeStream && len(n.data) == 0 {
			n.start = endOfChain
		}
	}
	if len(mini) > 0 {
		nodes[0].start = alloc(mini, ss)
		nodes[0].size = uint64(len(mini))
	}
	miniFATStart := uint32(endOfChain)
	if len(miniFAT) > 0 {
		raw := make([]byte, 4*len(miniFAT))
		for i, v := range miniFAT {
			le.PutUint32(raw[4*i:], v)
		}
		for len(raw)%ss != 0 {
			raw = le.AppendUint32(raw, freeSect)
		}
		miniFATStart = alloc(raw, ss)
	}
	dirRaw := make([]byte, 0, len(nodes)*dirEntrySize)
	for _, n := range nodes {
		e := make([]byte, dirEntrySize)
		u := utf16.Encode([]rune(n.name))
		for i, c := range u {
			le.PutUint16(e[2*i:], c)
		}
		le.PutUint16(e[64:], uint16(2*len(u)+2))
		e[66] = n.typ
		e[67] = 1 // black
		le.PutUint32(e[68:], noStream)
		le.PutUint32(e[72:], n.right)
		le.PutUint32(e[76:], n.child)
		le.PutUint32(e[116:], n.start)
		le.PutUint64(e[120:], n.size)
		dirRaw = append(dirRaw, e...)
	}
	for len(dirRaw)%ss != 0 {
		e := make([]byte, dirEntrySize)
		le.PutUint32(e[68:], noStream)
		le.PutUint32(e[72:], noStream)
		le.PutUint32(e[76:], noStream)
		dirRaw = append(dirRaw, e...)
	}
	dirStart := alloc(dirRaw, ss)

	// FAT and DIFAT sizes depend on each other.
	per := ss / 4
	nData := len(secs)
	nFAT, nDIFAT := 1, 0
	for {
		total := nData + nFAT + nDIFAT
		needFAT := (total + per - 1) / per
		needDIFAT := 0
		if needFAT > headerDIFATLen {
			needDIFAT = (needFAT - headerDIFATLen + per - 2) / (per - 1)
		}
		if needFAT == nFAT && needDIFAT == nDIFAT {
			break
		}
		nFAT, nDIFAT = needFAT, needDIFAT
	}
	fatIDs := make([]uint32, nFAT)
	for i := range fatIDs {
		fatIDs[i] = uint32(len(secs))
		secs = append(secs, nil)
		fat = append(fat, 0xFFFFFFFD)
	}
	difatIDs := make([]uint32, nDIFAT)
	for i := range difatIDs {
		difatIDs[i] = uint32(len(secs))
		secs = append(secs, nil)
		fat = append(fat, 0xFFFFFFFC)
	}
	for len(fat) < nFAT*per {
		fat = append(fat, freeSect)
	}
	for i, id := range fatIDs {
		sec := make([]byte, ss)
		for j := 0; j < per; j++ {
			le.PutUint32(sec[4*j:], fat[i*per+j])
		}
		secs[id] = sec
	}
	rest := fatIDs[min(len(fatIDs), headerDIFATLen):]
	for i, id := range difatIDs {
		sec := make([]byte, ss)
		for j := 0; j < per-1; j++ {
			v := uint32(freeSect)
			if k := i*(per-1) + j; k < len(rest) {
				v = rest[k]
			}
			le.PutUint32(sec[4*j:], v)
		}
		next := uint32(endOfChain)
		if i+1 < len(difatIDs) {
			next = difatIDs[i+1]
		}
		le.PutUint32(sec[4*(per-1):], next)
		secs[id] = sec
	}

	hdr := make([]byte, ss)
	copy(hdr, Signature)
	le.PutUint16(hdr[24:], 0x3E)
	if v4 {
		le.PutUint16(hdr[26:], 4)
		le.PutUint16(hdr[30:], 12)
		le.PutUint32(hdr[40:], uint32(len(dirRaw)/ss))
	} else {
		le.PutUint16(hdr[26:], 3)
		le.PutUint16(hdr[30:], 9)
	}
	le.PutUint16(hdr[28:], 0xFFFE)
	le.PutUint16(hdr[32:], 6)
	le.PutUint32(hdr[44:], uint32(nFAT))
	le.PutUint32(hdr[48:], dirStart)
	le.PutUint32(hdr[56:], 4096)
	le.PutUint32(hdr[60:], miniFATStart)
	le.PutUint32(hdr[64:], uint32((len(miniFAT)*4+ss-1)/ss))
	difatStart := uint32(endOfChain)
	if nDIFAT > 0 {
		difatStart = difatIDs[0]
	}
	le.PutUint32(hdr[68:], difatStart)
	le.PutUint32(hdr[72:], uint32(nDIFAT))
	for i := 0; i < headerDIFATLen; i++ {
		v := uint32(freeSect)
		if i < len(fatIDs) {
			v = fatIDs[i]
		}
		le.PutUint32(hdr[76+4*i:], v)
	}
	out := hdr
	for _, s := range secs {
		out = append(out, s...)
	}
	return out
}

// testLayout locates structures in a file that buildCFB wrote, so a test can
// corrupt them.
type testLayout struct {
	data []byte
	ss   int
}

func layoutOf(data []byte) testLayout {
	return testLayout{data: data, ss: 1 << binary.LittleEndian.Uint16(data[30:])}
}

func (l testLayout) sectorOff(n uint32) int { return (int(n) + 1) * l.ss }

// dirEntry returns the offset of directory entry i (the directory is one
// contiguous run in a built file).
func (l testLayout) dirEntry(i int) int {
	return l.sectorOff(binary.LittleEndian.Uint32(l.data[48:])) + i*dirEntrySize
}

// fatEntry returns the offset of FAT entry i (within the first FAT sector).
func (l testLayout) fatEntry(i int) int {
	return l.sectorOff(binary.LittleEndian.Uint32(l.data[76:])) + 4*i
}

func (l testLayout) put32(off int, v uint32) { binary.LittleEndian.PutUint32(l.data[off:], v) }

func (l testLayout) get32(off int) uint32 { return binary.LittleEndian.Uint32(l.data[off:]) }
