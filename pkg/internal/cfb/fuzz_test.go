package cfb

import (
	"os"
	"path/filepath"
	"testing"
)

// FuzzOpen exercises the header, the DIFAT/FAT/mini FAT chains, the
// directory tree walk, and stream reads. The property under test is that
// Open, List and ReadStream return: malformed input may fail with any error,
// but it may not panic, loop, or size an allocation from an unchecked number.
func FuzzOpen(f *testing.F) {
	f.Add(buildCFB(false, sampleStreams()))
	f.Add(buildCFB(true, sampleStreams()[:3]))
	for _, name := range []string{"testdrive-customers.xls", "testdrive-vendors.xls"} {
		if data, err := os.ReadFile(filepath.Join("..", "..", "..", "testdata", "xls", name)); err == nil {
			f.Add(data)
		}
	}
	f.Fuzz(func(t *testing.T, data []byte) {
		cf, err := Open(data)
		if err != nil {
			return
		}
		var walk func(path []string, depth int)
		walk = func(path []string, depth int) {
			if depth > 4 {
				return
			}
			entries, err := cf.List(path...)
			if err != nil {
				return
			}
			for _, e := range entries {
				p := append(append([]string{}, path...), e.Name)
				if e.IsStorage {
					walk(p, depth+1)
				} else {
					_, _ = cf.ReadStream(p...)
				}
			}
		}
		walk(nil, 0)
	})
}
