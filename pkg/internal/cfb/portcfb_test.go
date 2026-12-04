package cfb

// Differential cases for the Rust port (rust/crates/cfb): Open, List,
// ReadStream, Has and HasStream on built files, the XLS samples, the
// corruptions of TestCorrupt and damaged variants. Each input gets a text
// transcript of the results.
//
//	OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/internal/cfb -run TestRecordCFB

import (
	"bufio"
	"encoding/binary"
	"fmt"
	"hash/fnv"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

func cfbTranscript(data []byte) string {
	var b strings.Builder
	f, err := Open(data)
	if err != nil {
		fmt.Fprintf(&b, "open: %v\n", err)
		return b.String()
	}
	var walk func(path []string, depth int)
	walk = func(path []string, depth int) {
		entries, err := f.List(path...)
		if err != nil {
			fmt.Fprintf(&b, "list %q: %v\n", path, err)
			return
		}
		for _, e := range entries {
			p := append(append([]string{}, path...), e.Name)
			fmt.Fprintf(&b, "entry %q storage=%v size=%d\n", p, e.IsStorage, e.Size)
			if e.IsStorage {
				if depth < 4 {
					walk(p, depth+1)
				}
				continue
			}
			got, err := f.ReadStream(p...)
			if err != nil {
				fmt.Fprintf(&b, "read %q: %v\n", p, err)
				continue
			}
			h := fnv.New64a()
			_, _ = h.Write(got)
			fmt.Fprintf(&b, "read %q: %d bytes %016x\n", p, len(got), h.Sum64())
		}
	}
	walk(nil, 0)
	for _, p := range [][]string{{"Workbook"}, {"workbook"}, {"Book"}, {"Store"}, {"store", "inner"}, {"Workbook", "X"}, {"C"}} {
		_, err := f.ReadStream(p...)
		fmt.Fprintf(&b, "probe %q: has=%v stream=%v read=%v\n", p, f.Has(p...), f.HasStream(p...), err)
	}
	return b.String()
}

func TestRecordCFB(t *testing.T) {
	dir := os.Getenv("OMNIDOC_RECORD_DIR")
	if dir == "" {
		t.Skip("set OMNIDOC_RECORD_DIR to record the CFB reads")
	}
	type input struct {
		name string
		data []byte
	}
	var inputs []input
	add := func(name string, data []byte) { inputs = append(inputs, input{name, data}) }
	for _, name := range []string{"testdrive-customers.xls", "testdrive-vendors.xls"} {
		data, err := os.ReadFile(filepath.Join("..", "..", "..", "testdata", "xls", name))
		if err != nil {
			t.Fatal(err)
		}
		add("xls/"+name, data)
	}
	add("built/v3", buildCFB(false, sampleStreams()))
	add("built/v4", buildCFB(true, sampleStreams()))
	add("built/difat", buildCFB(false, []testStream{{Path: []string{"Big"}, Data: pattern(110*128*512+1000, 9)}}))
	add("built/case", buildCFB(false, []testStream{{Path: []string{"WORKBOOK"}, Data: pattern(100, 1)}, {Path: []string{"Ünïcode"}, Data: pattern(5000, 2)}}))
	add("built/mini-cutoff", buildCFB(false, []testStream{{Path: []string{"Edge"}, Data: pattern(4096, 3)}, {Path: []string{"Below"}, Data: pattern(4095, 4)}}))
	tree := buildCFB(false, []testStream{{Path: []string{"A"}, Data: pattern(10, 1)}, {Path: []string{"B"}, Data: pattern(20, 2)}, {Path: []string{"C"}, Data: pattern(30, 3)}})
	tl := layoutOf(tree)
	tl.put32(tl.dirEntry(0)+76, 2) // root child B; B.left A, B.right C
	tl.put32(tl.dirEntry(2)+68, 1)
	tl.put32(tl.dirEntry(2)+72, 3)
	tl.put32(tl.dirEntry(1)+68, noStream)
	tl.put32(tl.dirEntry(1)+72, noStream)
	tl.put32(tl.dirEntry(3)+68, noStream)
	tl.put32(tl.dirEntry(3)+72, noStream)
	add("built/balanced-tree", tree)
	add("built/empty-file", nil)
	add("built/zip", []byte("PK\x03\x04"))
	add("built/signature", Signature)
	add("built/signature-short", append(append([]byte{}, Signature...), make([]byte, 100)...))
	short := buildCFB(false, []testStream{{Path: []string{"Workbook"}, Data: pattern(5000, 1)}})
	add("built/short-last-sector", short[:len(short)-100])
	cyc := buildCFB(false, []testStream{{Path: []string{"A"}, Data: pattern(10, 1)}, {Path: []string{"B"}, Data: pattern(10, 2)}})
	l := layoutOf(cyc)
	l.put32(l.dirEntry(2)+72, 1)
	l.put32(l.dirEntry(1)+68, 1)
	add("built/directory-cycle", cyc)

	streams := []testStream{
		{Path: []string{"Workbook"}, Data: pattern(9000, 1)},
		{Path: []string{"Mini"}, Data: pattern(200, 2)},
	}
	corrupt := []struct {
		name   string
		mutate func(l testLayout)
	}{
		{"bad-byte-order", func(l testLayout) { l.data[28] = 0 }},
		{"bad-sector-shift", func(l testLayout) { l.data[30] = 7 }},
		{"v3-shift-12", func(l testLayout) { l.data[30] = 12 }},
		{"bad-mini-shift", func(l testLayout) { l.data[32] = 7 }},
		{"bad-mini-cutoff", func(l testLayout) { l.put32(56, 512) }},
		{"too-many-fat", func(l testLayout) { l.put32(44, 1<<20) }},
		{"fat-out-of-range", func(l testLayout) { l.put32(76, 5000) }},
		{"difat-out-of-range", func(l testLayout) { l.put32(44, 2); l.put32(68, 4000) }},
		{"difat-cycle", func(l testLayout) { l.put32(44, 3); l.put32(68, 0) }},
		{"directory-out-of-range", func(l testLayout) { l.put32(48, 5000) }},
		{"stream-start-out-of-range", func(l testLayout) { l.put32(l.dirEntry(1)+116, 4000) }},
		{"stream-chain-cycles", func(l testLayout) {
			start := l.get32(l.dirEntry(1) + 116)
			l.put32(l.fatEntry(int(start)+1), start)
		}},
		{"stream-larger-than-chain", func(l testLayout) { l.put32(l.dirEntry(1)+120, 9500) }},
		{"stream-larger-than-cap", func(l testLayout) {
			binary.LittleEndian.PutUint64(l.data[l.dirEntry(1)+120:], MaxStreamSize+1)
			l.data[26] = 4
		}},
		{"stream-larger-than-file", func(l testLayout) {
			binary.LittleEndian.PutUint64(l.data[l.dirEntry(1)+120:], 1<<24)
			l.data[26] = 4
		}},
		{"v3-high-size-bits", func(l testLayout) { l.put32(l.dirEntry(1)+124, 7) }},
		{"mini-chain-cycles", func(l testLayout) { l.put32(l.sectorOff(l.get32(60)), 0) }},
		{"mini-larger", func(l testLayout) { l.put32(l.dirEntry(2)+120, 1000) }},
		{"mini-fat-out-of-range", func(l testLayout) { l.put32(60, 6000) }},
		{"mini-fat-free", func(l testLayout) { l.put32(60, 0xFFFFFFFF) }},
		{"root-size-huge", func(l testLayout) { l.put32(l.dirEntry(0)+120, 1<<30) }},
		{"root-not-root", func(l testLayout) { l.data[l.dirEntry(0)+66] = typeStorage }},
		{"unknown-type", func(l testLayout) { l.data[l.dirEntry(2)+66] = 9 }},
		{"name-len-odd", func(l testLayout) { l.data[l.dirEntry(1)+64] = 7 }},
		{"name-len-huge", func(l testLayout) { l.data[l.dirEntry(1)+64] = 200 }},
		{"name-full-no-terminator", func(l testLayout) {
			e := l.dirEntry(1)
			for i := 0; i < 64; i += 2 {
				l.data[e+i], l.data[e+i+1] = 'A', 0
			}
			l.data[e+64] = 200
		}},
		{"root-size-past-file", func(l testLayout) { l.put32(l.dirEntry(0)+120, uint32(len(l.data)+1)) }},
		{"child-loop", func(l testLayout) { l.put32(l.dirEntry(1)+76, 0) }},
	}
	for _, c := range corrupt {
		data := buildCFB(false, streams)
		c.mutate(layoutOf(data))
		add("corrupt/"+c.name, data)
	}
	whole := buildCFB(false, streams)
	add("corrupt/truncated", whole[:len(whole)/3])

	seed := uint32(5)
	next := func(n int) int {
		seed = seed*1664525 + 1013904223
		return int(seed>>8) % n
	}
	base := len(inputs)
	for _, in := range inputs[:base] {
		if len(in.data) < 512 || len(in.data) > 1<<20 {
			continue
		}
		for v := 0; v < 24; v++ {
			d := append([]byte(nil), in.data...)
			switch v % 3 {
			case 0:
				d = d[:1+next(len(d)-1)]
			case 1: // the header and the first sectors
				for k := 0; k < 1+v/6; k++ {
					d[8+next(min(len(d), 2048)-8)] ^= uint8(1 + next(255))
				}
			default:
				for k := 0; k < 1+v/6; k++ {
					d[next(len(d))] ^= uint8(1 + next(255))
				}
			}
			add(fmt.Sprintf("%s#damaged%d", in.name, v), d)
		}
	}

	f, err := os.Create(filepath.Join(dir, "cfb-cases.bin"))
	if err != nil {
		t.Fatal(err)
	}
	w := bufio.NewWriter(f)
	put := func(v any) { _ = binary.Write(w, binary.LittleEndian, v) }
	bytesOut := func(b []byte) { put(uint32(len(b))); _, _ = w.Write(b) }
	put(uint32(len(inputs)))
	opened := 0
	for _, in := range inputs {
		bytesOut([]byte(in.name))
		bytesOut(in.data)
		tr := cfbTranscript(in.data)
		if !strings.HasPrefix(tr, "open:") {
			opened++
		}
		bytesOut([]byte(tr))
	}
	if err := w.Flush(); err != nil {
		t.Fatal(err)
	}
	if err := f.Close(); err != nil {
		t.Fatal(err)
	}
	t.Logf("cfb-cases.bin: %d inputs, %d opened", len(inputs), opened)
}
