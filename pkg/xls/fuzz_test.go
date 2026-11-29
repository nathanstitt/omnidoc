package xls

import (
	"context"
	"os"
	"path/filepath"
	"testing"
)

// FuzzOpenBytes exercises the container, the record reader, the string
// decoder across CONTINUE boundaries, and the sheet parser. The property
// under test is that OpenBytes returns: malformed input may fail with any
// error, but it may not panic, loop, or size an allocation from an
// unchecked number.
func FuzzOpenBytes(f *testing.F) {
	for _, name := range samples {
		if data, err := os.ReadFile(filepath.Join("..", "..", "testdata", "xls", name+".xls")); err == nil {
			f.Add(data)
		}
	}
	f.Add(oneSheet([][]byte{rec(recSST, u32(1), u32(1), ustr("x"))},
		rec(recLabelSST, cellHdr(0, 0, 15), u32(0)),
		rec(recMulRK, u16(1, 0), u16(15), u32(6), u16(0)),
		rec(recFormula, cellHdr(1, 1, 15), []byte{0, 0, 0, 0, 0, 0, 0xFF, 0xFF}, u16(0), u32(0), u16(0)),
		rec(recString, ustr("s")),
		rec(recMergedCells, u16(1), u16(0, 1, 0, 1)),
	))
	f.Fuzz(func(t *testing.T, data []byte) {
		wb, err := OpenBytes(context.Background(), data)
		if err != nil {
			return
		}
		for _, s := range wb.Sheets {
			for _, row := range s.Cells {
				for _, c := range row {
					if c.Style == nil {
						t.Fatal("nil Style")
					}
				}
			}
		}
	})
}

// FuzzBIFFStream fuzzes the record stream directly, inside a valid
// container, so the fuzzer does not spend its time on the CFB header.
func FuzzBIFFStream(f *testing.F) {
	f.Add(biff8Stream(defaultStyles(), []tsheet{{name: "S", records: [][]byte{
		rec(recNumber, cellHdr(0, 0, 15), f64(1)),
		rec(recLabel, cellHdr(0, 1, 15), ustr("a")),
	}}}))
	f.Fuzz(func(t *testing.T, stream []byte) {
		if len(stream) > 1<<16 {
			return
		}
		_, _ = parseWorkbook(context.Background(), stream)
	})
}
