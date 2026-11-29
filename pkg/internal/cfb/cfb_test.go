package cfb

import (
	"bytes"
	"encoding/binary"
	"errors"
	"os"
	"path/filepath"
	"testing"
)

func pattern(n int, seed byte) []byte {
	b := make([]byte, n)
	for i := range b {
		b[i] = seed + byte(i*7)
	}
	return b
}

func sampleStreams() []testStream {
	return []testStream{
		{path: []string{"Workbook"}, data: pattern(9000, 1)},
		{path: []string{"\x05SummaryInformation"}, data: pattern(300, 2)},
		{path: []string{"Small"}, data: pattern(64, 3)},
		{path: []string{"Empty"}, data: nil},
		{path: []string{"Store", "Inner"}, data: pattern(5000, 4)},
		{path: []string{"Store", "InnerMini"}, data: pattern(130, 5)},
	}
}

func TestReadStreams(t *testing.T) {
	for _, v4 := range []bool{false, true} {
		f, err := Open(buildCFB(v4, sampleStreams()))
		if err != nil {
			t.Fatalf("v4=%v: Open: %v", v4, err)
		}
		for _, s := range sampleStreams() {
			got, err := f.ReadStream(s.path...)
			if err != nil {
				t.Fatalf("v4=%v: ReadStream(%q): %v", v4, s.path, err)
			}
			if !bytes.Equal(got, s.data) && (len(got) != 0 || len(s.data) != 0) {
				t.Errorf("v4=%v: ReadStream(%q): %d bytes differ from the %d written", v4, s.path, len(got), len(s.data))
			}
		}
	}
}

func TestLookupIsCaseInsensitive(t *testing.T) {
	f, err := Open(buildCFB(false, sampleStreams()))
	if err != nil {
		t.Fatal(err)
	}
	if !f.HasStream("WORKBOOK") || !f.HasStream("store", "INNER") {
		t.Error("case-insensitive lookup failed")
	}
	if f.HasStream("Store") {
		t.Error("HasStream is true for a storage")
	}
	if !f.Has("Store") {
		t.Error("Has is false for a storage")
	}
	if _, err := f.ReadStream("Missing"); !errors.Is(err, ErrNotFound) {
		t.Errorf("missing stream: err = %v, want ErrNotFound", err)
	}
	if _, err := f.ReadStream("Store"); !errors.Is(err, ErrNotFound) {
		t.Errorf("storage as stream: err = %v, want ErrNotFound", err)
	}
	if _, err := f.ReadStream("Workbook", "x"); !errors.Is(err, ErrNotFound) {
		t.Errorf("path through a stream: err = %v, want ErrNotFound", err)
	}
}

func TestList(t *testing.T) {
	f, err := Open(buildCFB(false, sampleStreams()))
	if err != nil {
		t.Fatal(err)
	}
	root, err := f.List()
	if err != nil {
		t.Fatal(err)
	}
	var names []string
	for _, e := range root {
		names = append(names, e.Name)
		if e.Name == "Store" && !e.IsStorage {
			t.Error("Store is not a storage")
		}
		if e.Name == "Workbook" && e.Size != 9000 {
			t.Errorf("Workbook size = %d", e.Size)
		}
	}
	if len(names) != 5 {
		t.Errorf("root entries = %q, want 5", names)
	}
	inner, err := f.List("Store")
	if err != nil || len(inner) != 2 {
		t.Errorf("List(Store) = %v, %v", inner, err)
	}
	if _, err := f.List("Workbook"); !errors.Is(err, ErrNotFound) {
		t.Errorf("List of a stream: err = %v", err)
	}
}

// TestDIFATChain writes a file with more than 109 FAT sectors, so the FAT
// sector list continues past the header into DIFAT sectors.
func TestDIFATChain(t *testing.T) {
	if testing.Short() {
		t.Skip("builds an 8 MB file")
	}
	big := pattern(110*128*512+1000, 9)
	data := buildCFB(false, []testStream{{path: []string{"Big"}, data: big}})
	if n := binary.LittleEndian.Uint32(data[72:]); n == 0 {
		t.Fatal("fixture has no DIFAT sector")
	}
	f, err := Open(data)
	if err != nil {
		t.Fatal(err)
	}
	got, err := f.ReadStream("Big")
	if err != nil || !bytes.Equal(got, big) {
		t.Fatalf("ReadStream(Big): %d bytes, %v", len(got), err)
	}
}

func TestRealSamples(t *testing.T) {
	for _, name := range []string{"testdrive-customers.xls", "testdrive-vendors.xls"} {
		data, err := os.ReadFile(filepath.Join("..", "..", "..", "testdata", "xls", name))
		if err != nil {
			t.Fatal(err)
		}
		f, err := Open(data)
		if err != nil {
			t.Fatalf("%s: %v", name, err)
		}
		wb, err := f.ReadStream("Workbook")
		if err != nil {
			t.Fatalf("%s: %v", name, err)
		}
		// A BIFF8 workbook stream starts with a BOF record (0x0809) of
		// version 0x0600.
		if len(wb) < 8 || binary.LittleEndian.Uint16(wb) != 0x0809 || binary.LittleEndian.Uint16(wb[4:]) != 0x0600 {
			t.Errorf("%s: Workbook does not start with a BIFF8 BOF: % x", name, wb[:min(8, len(wb))])
		}
	}
}

func TestNotCFB(t *testing.T) {
	for _, data := range [][]byte{nil, []byte("PK\x03\x04"), Signature, append(append([]byte{}, Signature...), make([]byte, 100)...)} {
		if _, err := Open(data); !errors.Is(err, ErrNotCFB) {
			t.Errorf("Open(%d bytes): err = %v, want ErrNotCFB", len(data), err)
		}
	}
}

// TestCorrupt changes one structure of a valid file and checks that Open or
// ReadStream fails with ErrCorrupt (and does not hang or panic).
func TestCorrupt(t *testing.T) {
	streams := []testStream{
		{path: []string{"Workbook"}, data: pattern(9000, 1)},
		{path: []string{"Mini"}, data: pattern(200, 2)},
	}
	// Directory ids: 0 root, 1 Workbook, 2 Mini.
	cases := []struct {
		name   string
		mutate func(l testLayout)
		read   string // stream to read when Open succeeds
	}{
		{"bad byte order", func(l testLayout) { l.data[28] = 0 }, ""},
		{"bad sector shift", func(l testLayout) { l.data[30] = 7 }, ""},
		{"bad mini shift", func(l testLayout) { l.data[32] = 7 }, ""},
		{"too many FAT sectors", func(l testLayout) { l.put32(44, 1<<20) }, ""},
		{"FAT sector out of range", func(l testLayout) { l.put32(76, 5000) }, ""},
		{"directory start out of range", func(l testLayout) { l.put32(48, 5000) }, ""},
		{"stream start out of range", func(l testLayout) { l.put32(l.dirEntry(1)+116, 4000) }, "Workbook"},
		{"stream chain cycles", func(l testLayout) {
			start := l.get32(l.dirEntry(1) + 116)
			l.put32(l.fatEntry(int(start)+1), start)
		}, "Workbook"},
		{"stream larger than its chain", func(l testLayout) { l.put32(l.dirEntry(1)+120, 9500) }, "Workbook"},
		{"stream larger than cap", func(l testLayout) {
			binary.LittleEndian.PutUint64(l.data[l.dirEntry(1)+120:], MaxStreamSize+1)
			l.data[26] = 4 // v4 keeps the high bits of the size
		}, "Workbook"},
		{"mini stream chain cycles", func(l testLayout) {
			mf := l.sectorOff(l.get32(60))
			l.put32(mf, 0) // mini sector 0 points at itself
		}, "Mini"},
		{"mini FAT start out of range", func(l testLayout) { l.put32(60, 6000) }, ""},
		{"root is not root", func(l testLayout) { l.data[l.dirEntry(0)+66] = typeStorage }, ""},
		{"truncated", nil, "Workbook"},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			data := buildCFB(false, streams)
			if tc.mutate != nil {
				tc.mutate(layoutOf(data))
			} else {
				data = data[:len(data)/3]
			}
			f, err := Open(data)
			if err == nil && tc.read != "" {
				_, err = f.ReadStream(tc.read)
			}
			if !errors.Is(err, ErrCorrupt) {
				t.Fatalf("err = %v, want ErrCorrupt", err)
			}
			t.Log(err)
		})
	}
}

// TestDirectoryCycle points a sibling link back at an earlier entry. The
// tree walk must end, and each entry must be listed once.
func TestDirectoryCycle(t *testing.T) {
	data := buildCFB(false, []testStream{
		{path: []string{"A"}, data: pattern(10, 1)},
		{path: []string{"B"}, data: pattern(10, 2)},
	})
	l := layoutOf(data)
	l.put32(l.dirEntry(2)+72, 1) // B.right = A
	l.put32(l.dirEntry(1)+68, 1) // A.left = A
	f, err := Open(data)
	if err != nil {
		t.Fatal(err)
	}
	got, err := f.List()
	if err != nil || len(got) != 2 {
		t.Fatalf("List = %v, %v; want 2 entries", got, err)
	}
	if f.HasStream("C") {
		t.Error("found a stream that does not exist")
	}
}

// TestShortLastSector reads a file whose last sector is not padded to the
// full sector size, which some writers produce.
func TestShortLastSector(t *testing.T) {
	data := buildCFB(false, []testStream{{path: []string{"Workbook"}, data: pattern(5000, 1)}})
	// The last sector of a built file is the FAT. Its last 100 bytes are
	// FREESECT entries, so a file cut there is still complete.
	f, err := Open(data[:len(data)-100])
	if err != nil {
		t.Fatalf("Open: %v", err)
	}
	if got, err := f.ReadStream("Workbook"); err != nil || len(got) != 5000 {
		t.Fatalf("ReadStream = %d bytes, %v", len(got), err)
	}
}
