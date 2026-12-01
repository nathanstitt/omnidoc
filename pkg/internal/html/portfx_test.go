package html

// Differential cases for the Rust port of pkg/internal/filtereffects. The
// recorder is in this package because it uses the literal corpus of the CSS
// recorder. It runs only when OMNIDOC_RECORD_DIR is set:
//
//	OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/internal/html -run TestRecordFilterEffects

import (
	"bufio"
	"encoding/binary"
	"math"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"testing"

	"github.com/nathanstitt/omnidoc/pkg/internal/filtereffects"
)

// portFilterLength is the length resolver of the recording: `px`, `pt` and
// `em` (16 for each em), and a zero with no unit.
func portFilterLength(tok string) (float64, bool) {
	scale := 0.0
	num := tok
	switch {
	case strings.HasSuffix(tok, "px"), strings.HasSuffix(tok, "pt"):
		scale, num = 1, tok[:len(tok)-2]
	case strings.HasSuffix(tok, "em"):
		scale, num = 16, tok[:len(tok)-2]
	case tok == "0":
		return 0, true
	default:
		return 0, false
	}
	v, err := strconv.ParseFloat(num, 64)
	if err != nil || math.IsNaN(v) || math.IsInf(v, 0) {
		return 0, false
	}
	return v * scale, true
}

func TestRecordFilterEffects(t *testing.T) {
	dir := os.Getenv("OMNIDOC_RECORD_DIR")
	if dir == "" {
		t.Skip("set OMNIDOC_RECORD_DIR to record filter cases for the Rust port")
	}
	root := filepath.Join("..", "..", "..")
	values := portLiterals(t,
		filepath.Join(root, "pkg", "internal", "filtereffects"),
		filepath.Join(root, "pkg", "internal", "css"),
		filepath.Join(root, "pkg", "internal", "layout", "css"))
	// Each value of a `filter:` declaration in the literals, too.
	for _, l := range append([]string(nil), values...) {
		for _, part := range strings.Split(l, "filter:")[1:] {
			if end := strings.IndexAny(part, ";\"'}<"); end >= 0 {
				part = part[:end]
			}
			values = append(values, part)
		}
	}
	out, err := os.Create(filepath.Join(dir, "filtereffects-cases.bin"))
	if err != nil {
		t.Fatal(err)
	}
	defer out.Close()
	w := bufio.NewWriter(out)
	put := func(v any) { _ = binary.Write(w, binary.LittleEndian, v) }
	str := func(s string) {
		put(uint32(len(s)))
		_, _ = w.WriteString(s)
	}
	_, _ = w.WriteString("OFXV1\x00")
	var kept []string
	for _, v := range values {
		if len(v) <= 300 && (strings.Contains(v, "(") || len(v) < 12) {
			kept = append(kept, v)
		}
	}
	put(uint32(len(kept)))
	valid := 0
	for _, v := range kept {
		str(v)
		funcs, ok := filtereffects.Parse(v, portFilterLength)
		put(ok)
		put(uint32(len(funcs)))
		if ok && len(funcs) > 0 {
			valid++
		}
		for _, f := range funcs {
			put(uint8(f.Kind))
			str(f.Ref)
			put([5]float64{f.Amount, f.Angle, f.StdDeviation, f.Dx, f.Dy})
			str(f.Color)
		}
	}
	if err := w.Flush(); err != nil {
		t.Fatal(err)
	}
	t.Logf("recorded %d values (%d give functions)", len(kept), valid)
}
