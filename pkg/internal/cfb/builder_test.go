package cfb

import (
	"encoding/binary"

	"github.com/nathanstitt/omnidoc/pkg/internal/cfb/cfbtest"
)

type testStream = cfbtest.Stream

func buildCFB(v4 bool, streams []testStream) []byte { return cfbtest.Build(v4, streams) }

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
