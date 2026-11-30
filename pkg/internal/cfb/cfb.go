// Package cfb reads Compound File Binary containers ([MS-CFB]), the OLE2
// "structured storage" files that hold legacy binary Office documents (.xls,
// .doc, .ppt) and other formats.
//
// The reader works on an in-memory byte slice. It parses the header, the
// DIFAT and FAT sector tables, the mini FAT and mini stream, and the
// directory tree, and it reads streams by path. Every sector number read from
// the file is checked against the file's size, and every chain walk records
// the sectors it visited, so a cyclic chain or a sector past the end of the
// file is an error, never a hang or a panic.
package cfb

import (
	"bytes"
	"encoding/binary"
	"errors"
	"fmt"
	"strings"
	"unicode/utf16"
)

// Signature is the eight-byte magic that starts every compound file.
var Signature = []byte{0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1}

var (
	// ErrNotCFB reports data that does not start with the compound-file
	// signature, or whose header is too short to read.
	ErrNotCFB = errors.New("cfb: not a compound file")
	// ErrCorrupt reports a compound file whose structure is broken: a sector
	// number out of range, a cyclic chain, a stream larger than its chain, or
	// a bad header field. The wrapping error names the defect.
	ErrCorrupt = errors.New("cfb: corrupt compound file")
	// ErrNotFound reports a stream or storage path that the directory does
	// not hold.
	ErrNotFound = errors.New("cfb: entry not found")
)

// MaxStreamSize caps the size of one stream that ReadStream returns. A
// directory entry that declares a larger stream is refused with ErrCorrupt.
const MaxStreamSize = 256 << 20

// Special sector numbers ([MS-CFB] §2.1).
const (
	maxRegSect = 0xFFFFFFFA
	endOfChain = 0xFFFFFFFE
	freeSect   = 0xFFFFFFFF
	noStream   = 0xFFFFFFFF
)

const (
	headerSize     = 512
	dirEntrySize   = 128
	headerDIFATLen = 109
)

// Directory entry object types ([MS-CFB] §2.6.1).
const (
	typeStorage = 1
	typeStream  = 2
	typeRoot    = 5
)

// File is a parsed compound file. Its methods are safe for concurrent use:
// a File does not change after Open returns.
type File struct {
	data         []byte
	sectorSize   int
	miniSize     int
	miniCutoff   uint64
	numSectors   uint32
	fat          []uint32
	miniFAT      []uint32
	dir          []dirEntry
	miniStream   []byte
	majorVersion uint16
}

type dirEntry struct {
	name    string
	typ     byte
	left    uint32
	right   uint32
	child   uint32
	start   uint32
	size    uint64
	present bool
}

// Entry describes one stream or storage in the directory.
type Entry struct {
	// Name is the entry's name as stored (case preserved).
	Name string
	// IsStorage is true for a storage (a directory), false for a stream.
	IsStorage bool
	// Size is the stream's size in bytes (0 for a storage).
	Size int64
}

// IsCFB reports whether data starts with the compound-file signature.
func IsCFB(data []byte) bool {
	return len(data) >= len(Signature) && bytes.Equal(data[:len(Signature)], Signature)
}

// Open parses a compound file held in data. It does not copy data; the
// caller must not change it while the File is in use.
func Open(data []byte) (*File, error) {
	if !IsCFB(data) || len(data) < headerSize {
		return nil, ErrNotCFB
	}
	le := binary.LittleEndian
	f := &File{data: data}
	f.majorVersion = le.Uint16(data[26:])
	if le.Uint16(data[28:]) != 0xFFFE {
		return nil, fmt.Errorf("%w: byte order mark %#x", ErrCorrupt, le.Uint16(data[28:]))
	}
	shift := le.Uint16(data[30:])
	switch {
	case f.majorVersion == 3 && shift == 9, f.majorVersion == 4 && shift == 12:
	case shift == 9 || shift == 12:
		// A version/shift mismatch occurs in the wild; the shift is what the
		// sector layout depends on, so trust it.
	default:
		return nil, fmt.Errorf("%w: sector shift %d", ErrCorrupt, shift)
	}
	f.sectorSize = 1 << shift
	miniShift := le.Uint16(data[32:])
	if miniShift != 6 {
		return nil, fmt.Errorf("%w: mini sector shift %d", ErrCorrupt, miniShift)
	}
	f.miniSize = 1 << miniShift
	f.miniCutoff = uint64(le.Uint32(data[56:]))
	if f.miniCutoff != 4096 {
		return nil, fmt.Errorf("%w: mini stream cutoff %d", ErrCorrupt, f.miniCutoff)
	}
	// The header takes the first sector (512 bytes, padded to 4096 in v4).
	// A short last sector is allowed: some writers do not pad it.
	if len(data) <= f.sectorSize {
		return nil, fmt.Errorf("%w: no sectors after the header", ErrCorrupt)
	}
	body := len(data) - f.sectorSize
	// uint64, not int: maxRegSect does not fit a 32-bit int, and the package
	// must build for GOARCH=arm.
	n := min(uint64((body+f.sectorSize-1)/f.sectorSize), uint64(maxRegSect))
	f.numSectors = uint32(n)

	if err := f.readFAT(); err != nil {
		return nil, err
	}
	if err := f.readDirectory(le.Uint32(data[48:])); err != nil {
		return nil, err
	}
	if err := f.readMini(le.Uint32(data[60:])); err != nil {
		return nil, err
	}
	return f, nil
}

// sector returns the bytes of sector n. The last sector of the file may be
// shorter than the sector size.
func (f *File) sector(n uint32) ([]byte, error) {
	if n >= f.numSectors {
		return nil, fmt.Errorf("%w: sector %d out of range (%d sectors)", ErrCorrupt, n, f.numSectors)
	}
	off := (int(n) + 1) * f.sectorSize
	end := min(off+f.sectorSize, len(f.data))
	return f.data[off:end], nil
}

// readFAT collects the FAT sector numbers from the header DIFAT and the DIFAT
// chain, then reads the FAT itself.
func (f *File) readFAT() error {
	le := binary.LittleEndian
	numFAT := le.Uint32(f.data[44:])
	if numFAT > f.numSectors {
		return fmt.Errorf("%w: %d FAT sectors in a %d-sector file", ErrCorrupt, numFAT, f.numSectors)
	}
	fatSectors := make([]uint32, 0, numFAT)
	add := func(s uint32) {
		if s <= maxRegSect && uint32(len(fatSectors)) < numFAT {
			fatSectors = append(fatSectors, s)
		}
	}
	for i := range headerDIFATLen {
		add(le.Uint32(f.data[76+4*i:]))
	}
	next := le.Uint32(f.data[68:])
	seen := map[uint32]bool{}
	perDIFAT := f.sectorSize/4 - 1
	for walked := uint32(0); next <= maxRegSect && uint32(len(fatSectors)) < numFAT; walked++ {
		if walked > f.numSectors {
			break
		}
		if seen[next] {
			return fmt.Errorf("%w: DIFAT chain cycles at sector %d", ErrCorrupt, next)
		}
		seen[next] = true
		sec, err := f.sector(next)
		if err != nil {
			return fmt.Errorf("DIFAT: %w", err)
		}
		if len(sec) < f.sectorSize {
			return fmt.Errorf("%w: DIFAT sector %d truncated", ErrCorrupt, next)
		}
		for i := range perDIFAT {
			add(le.Uint32(sec[4*i:]))
		}
		next = le.Uint32(sec[4*perDIFAT:])
	}
	if uint32(len(fatSectors)) < numFAT {
		return fmt.Errorf("%w: found %d of %d FAT sectors", ErrCorrupt, len(fatSectors), numFAT)
	}
	per := f.sectorSize / 4
	f.fat = make([]uint32, 0, len(fatSectors)*per)
	for _, s := range fatSectors {
		sec, err := f.sector(s)
		if err != nil {
			return fmt.Errorf("FAT: %w", err)
		}
		for i := 0; i+4 <= len(sec); i += 4 {
			f.fat = append(f.fat, le.Uint32(sec[i:]))
		}
	}
	return nil
}

// chain follows a FAT (or mini FAT) chain from start and returns the sector
// numbers in order. limit is the number of addressable sectors.
func chain(table []uint32, start, limit uint32, what string) ([]uint32, error) {
	var out []uint32
	seen := make(map[uint32]struct{})
	for s := start; s != endOfChain; {
		if s > maxRegSect || s >= limit || int(s) >= len(table) {
			return nil, fmt.Errorf("%w: %s chain names sector %#x (limit %d)", ErrCorrupt, what, s, limit)
		}
		if _, dup := seen[s]; dup {
			return nil, fmt.Errorf("%w: %s chain cycles at sector %d", ErrCorrupt, what, s)
		}
		seen[s] = struct{}{}
		out = append(out, s)
		s = table[s]
	}
	return out, nil
}

// readChain concatenates the regular sectors of the chain that starts at
// start.
func (f *File) readChain(start uint32, what string) ([]byte, error) {
	secs, err := chain(f.fat, start, f.numSectors, what)
	if err != nil {
		return nil, err
	}
	buf := make([]byte, 0, len(secs)*f.sectorSize)
	for _, s := range secs {
		sec, err := f.sector(s)
		if err != nil {
			return nil, err
		}
		buf = append(buf, sec...)
	}
	return buf, nil
}

func (f *File) readDirectory(start uint32) error {
	raw, err := f.readChain(start, "directory")
	if err != nil {
		return err
	}
	le := binary.LittleEndian
	count := len(raw) / dirEntrySize
	if count == 0 {
		return fmt.Errorf("%w: empty directory", ErrCorrupt)
	}
	f.dir = make([]dirEntry, count)
	for i := range f.dir {
		e := raw[i*dirEntrySize : (i+1)*dirEntrySize]
		d := dirEntry{typ: e[66]}
		if d.typ != typeStorage && d.typ != typeStream && d.typ != typeRoot {
			continue // unallocated or unknown: never reachable by a lookup
		}
		nameLen := min(int(le.Uint16(e[64:])), 64)
		units := make([]uint16, 0, nameLen/2)
		for j := 0; j+1 < nameLen; j += 2 {
			u := le.Uint16(e[j:])
			if u == 0 {
				break
			}
			units = append(units, u)
		}
		d.name = string(utf16.Decode(units))
		d.left = le.Uint32(e[68:])
		d.right = le.Uint32(e[72:])
		d.child = le.Uint32(e[76:])
		d.start = le.Uint32(e[116:])
		d.size = le.Uint64(e[120:])
		if f.majorVersion == 3 {
			// v3 writers may leave garbage in the high 32 bits.
			d.size &= 0xFFFFFFFF
		}
		d.present = true
		f.dir[i] = d
	}
	if !f.dir[0].present || f.dir[0].typ != typeRoot {
		return fmt.Errorf("%w: first directory entry is not the root", ErrCorrupt)
	}
	return nil
}

// readMini reads the mini FAT and the mini stream (held in the root entry's
// regular-sector chain).
func (f *File) readMini(miniFATStart uint32) error {
	root := f.dir[0]
	if root.start == endOfChain || root.size == 0 {
		return nil
	}
	if root.size > uint64(len(f.data)) {
		return fmt.Errorf("%w: mini stream size %d exceeds the file", ErrCorrupt, root.size)
	}
	ms, err := f.readChain(root.start, "mini stream")
	if err != nil {
		return err
	}
	if uint64(len(ms)) < root.size {
		return fmt.Errorf("%w: mini stream is %d bytes, entry says %d", ErrCorrupt, len(ms), root.size)
	}
	f.miniStream = ms[:root.size]
	if miniFATStart == endOfChain || miniFATStart == freeSect {
		return nil
	}
	raw, err := f.readChain(miniFATStart, "mini FAT")
	if err != nil {
		return err
	}
	le := binary.LittleEndian
	f.miniFAT = make([]uint32, len(raw)/4)
	for i := range f.miniFAT {
		f.miniFAT[i] = le.Uint32(raw[4*i:])
	}
	return nil
}

// children returns the directory ids of the entries directly inside the
// storage with id parent, by walking its red-black sibling tree.
func (f *File) children(parent uint32) []uint32 {
	var out []uint32
	seen := make(map[uint32]bool)
	stack := []uint32{f.dir[parent].child}
	for len(stack) > 0 {
		id := stack[len(stack)-1]
		stack = stack[:len(stack)-1]
		if id == noStream || int(id) >= len(f.dir) || seen[id] || id == 0 {
			continue
		}
		seen[id] = true
		d := f.dir[id]
		if !d.present {
			continue
		}
		out = append(out, id)
		stack = append(stack, d.right, d.left)
	}
	return out
}

// lookup resolves a path of entry names from the root. Names compare
// case-insensitively, as [MS-CFB] §2.6.4 specifies.
func (f *File) lookup(path []string) (uint32, error) {
	cur := uint32(0)
	for i, name := range path {
		if f.dir[cur].typ == typeStream {
			return 0, fmt.Errorf("%w: %q is a stream", ErrNotFound, strings.Join(path[:i], "/"))
		}
		found := false
		for _, id := range f.children(cur) {
			if strings.EqualFold(f.dir[id].name, name) {
				cur, found = id, true
				break
			}
		}
		if !found {
			return 0, fmt.Errorf("%w: %q", ErrNotFound, strings.Join(path[:i+1], "/"))
		}
	}
	return cur, nil
}

// Has reports whether the entry at path (stream or storage) exists.
func (f *File) Has(path ...string) bool {
	_, err := f.lookup(path)
	return err == nil
}

// HasStream reports whether a stream exists at path.
func (f *File) HasStream(path ...string) bool {
	id, err := f.lookup(path)
	return err == nil && f.dir[id].typ == typeStream
}

// List returns the entries directly inside the storage at path (the root when
// path is empty), in directory order.
func (f *File) List(path ...string) ([]Entry, error) {
	id, err := f.lookup(path)
	if err != nil {
		return nil, err
	}
	if f.dir[id].typ == typeStream {
		return nil, fmt.Errorf("%w: %q is a stream", ErrNotFound, strings.Join(path, "/"))
	}
	ids := f.children(id)
	out := make([]Entry, 0, len(ids))
	for _, c := range ids {
		d := f.dir[c]
		e := Entry{Name: d.name, IsStorage: d.typ != typeStream}
		if d.typ == typeStream {
			e.Size = int64(d.size)
		}
		out = append(out, e)
	}
	return out, nil
}

// ReadStream returns the content of the stream at path. The returned slice
// is a new copy for a mini stream and may share memory with the input for a
// regular stream; the caller must not change it.
func (f *File) ReadStream(path ...string) ([]byte, error) {
	id, err := f.lookup(path)
	if err != nil {
		return nil, err
	}
	d := f.dir[id]
	if d.typ != typeStream {
		return nil, fmt.Errorf("%w: %q is a storage", ErrNotFound, strings.Join(path, "/"))
	}
	if d.size > MaxStreamSize {
		return nil, fmt.Errorf("%w: stream %q declares %d bytes (cap %d)", ErrCorrupt, d.name, d.size, MaxStreamSize)
	}
	if d.size == 0 {
		return []byte{}, nil
	}
	if d.size < f.miniCutoff {
		return f.readMiniStream(d)
	}
	if d.size > uint64(len(f.data)) {
		return nil, fmt.Errorf("%w: stream %q declares %d bytes in a %d-byte file", ErrCorrupt, d.name, d.size, len(f.data))
	}
	buf, err := f.readChain(d.start, "stream "+d.name)
	if err != nil {
		return nil, err
	}
	if uint64(len(buf)) < d.size {
		return nil, fmt.Errorf("%w: stream %q is %d bytes, entry says %d", ErrCorrupt, d.name, len(buf), d.size)
	}
	return buf[:d.size], nil
}

func (f *File) readMiniStream(d dirEntry) ([]byte, error) {
	limit := uint32(len(f.miniStream) / f.miniSize)
	if len(f.miniStream)%f.miniSize != 0 {
		limit++
	}
	secs, err := chain(f.miniFAT, d.start, limit, "mini stream "+d.name)
	if err != nil {
		return nil, err
	}
	buf := make([]byte, 0, len(secs)*f.miniSize)
	for _, s := range secs {
		off := int(s) * f.miniSize
		end := min(off+f.miniSize, len(f.miniStream))
		buf = append(buf, f.miniStream[off:end]...)
	}
	if uint64(len(buf)) < d.size {
		return nil, fmt.Errorf("%w: stream %q is %d bytes, entry says %d", ErrCorrupt, d.name, len(buf), d.size)
	}
	return buf[:d.size], nil
}
