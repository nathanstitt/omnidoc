package filter

// Differential cases for the Rust port (rust/crates/filter).
//
// TestRecordFilterCases runs Decode on a deterministic set of valid,
// truncated and corrupted inputs and writes each input with the Go result.
// The Rust test `differential` replays the file and compares. It is port
// scaffolding and runs only when OMNIDOC_RECORD_DIR is set:
//
//	OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/internal/filter -run TestRecordFilterCases
//
// CCITTFaxDecode cases are not recorded until that filter is ported.

import (
	"bufio"
	"bytes"
	"compress/flate"
	"compress/lzw"
	"compress/zlib"
	"encoding/ascii85"
	"encoding/binary"
	"encoding/hex"
	"errors"
	"math/rand"
	"os"
	"path/filepath"
	"testing"
)

// Result kinds of the case file. Keep in step with
// rust/crates/filter/tests/differential.rs.
const (
	caseOK          = 0
	caseUnsupported = 1
	caseTooLarge    = 2
	caseError       = 3
	casePanic       = 4 // Go indexed out of range; the page-level recover catches it
)

type portCase struct {
	stages []Stage
	input  []byte
	limit  int64 // 0 = MaxDecodedSize
}

func TestRecordFilterCases(t *testing.T) {
	dir := os.Getenv("OMNIDOC_RECORD_DIR")
	if dir == "" {
		t.Skip("set OMNIDOC_RECORD_DIR to record filter cases for the Rust port")
	}
	cases := buildPortCases()
	f, err := os.Create(filepath.Join(dir, "filter-cases.bin"))
	if err != nil {
		t.Fatal(err)
	}
	defer f.Close()
	w := bufio.NewWriter(f)
	put := func(v any) { _ = binary.Write(w, binary.LittleEndian, v) }
	putBytes := func(b []byte) {
		put(uint32(len(b)))
		_, _ = w.Write(b)
	}
	_, _ = w.WriteString("OFCV1\x00")
	put(uint32(len(cases)))

	counts := map[uint8]int{}
	for _, c := range cases {
		put(uint32(len(c.stages)))
		for _, st := range c.stages {
			putBytes([]byte(st.Name))
			put(int64(st.Params.Predictor))
			put(int64(st.Params.Colors))
			put(int64(st.Params.BitsPerComponent))
			put(int64(st.Params.Columns))
			if st.Params.EarlyChange == nil {
				put(uint8(0))
				put(int64(0))
			} else {
				put(uint8(1))
				put(int64(*st.Params.EarlyChange))
			}
		}
		put(c.limit)
		putBytes(c.input)

		kind, out := runPortCase(c)
		counts[kind]++
		put(kind)
		putBytes(out)
	}
	if err := w.Flush(); err != nil {
		t.Fatal(err)
	}
	t.Logf("recorded %d cases: ok=%d unsupported=%d too-large=%d error=%d panic=%d",
		len(cases), counts[caseOK], counts[caseUnsupported], counts[caseTooLarge], counts[caseError], counts[casePanic])
}

func runPortCase(c portCase) (kind uint8, out []byte) {
	if c.limit > 0 {
		prev := maxDecodedSize
		maxDecodedSize = c.limit
		defer func() { maxDecodedSize = prev }()
	}
	defer func() {
		if r := recover(); r != nil {
			kind, out = casePanic, nil
		}
	}()
	got, err := Decode(c.input, c.stages)
	switch {
	case err == nil:
		return caseOK, got
	case errors.Is(err, ErrUnsupported):
		return caseUnsupported, nil
	case errors.Is(err, ErrTooLarge):
		return caseTooLarge, nil
	default:
		return caseError, nil
	}
}

func buildPortCases() []portCase {
	rng := rand.New(rand.NewSource(20261201))
	random := func(n int) []byte {
		b := make([]byte, n)
		_, _ = rng.Read(b)
		return b
	}
	text := bytes.Repeat([]byte("the quick brown fox jumps over the lazy dog. "), 40)
	payloads := [][]byte{
		{},
		[]byte("A"),
		[]byte("hello, filter"),
		text,
		random(1500),
		make([]byte, 10000),
		bytes.Repeat([]byte{0, 1, 2, 3, 250, 251, 252, 253}, 3000),
	}

	var cases []portCase
	add := func(input []byte, stages ...Stage) {
		cases = append(cases, portCase{stages: stages, input: input})
	}
	// mutate adds the input, truncations of it and corruptions of it.
	mutate := func(input []byte, stages ...Stage) {
		add(input, stages...)
		for i := 0; i < 12 && len(input) > 0; i++ {
			add(input[:rng.Intn(len(input))], stages...)
		}
		for i := 0; i < 24 && len(input) > 0; i++ {
			b := bytes.Clone(input)
			b[rng.Intn(len(b))] ^= byte(1 << rng.Intn(8))
			add(b, stages...)
		}
		for i := 0; i < 6 && len(input) > 4; i++ {
			b := bytes.Clone(input)
			at := rng.Intn(len(b) - 4)
			copy(b[at:], random(4))
			add(b, stages...)
		}
	}
	zlibOf := func(p []byte, level int) []byte {
		var buf bytes.Buffer
		zw, _ := zlib.NewWriterLevel(&buf, level)
		_, _ = zw.Write(p)
		_ = zw.Close()
		return buf.Bytes()
	}
	rawOf := func(p []byte) []byte {
		var buf bytes.Buffer
		fw, _ := flate.NewWriter(&buf, flate.DefaultCompression)
		_, _ = fw.Write(p)
		_ = fw.Close()
		return buf.Bytes()
	}
	lzwOf := func(p []byte) []byte { // Go's writer has no early change
		var buf bytes.Buffer
		lw := lzw.NewWriter(&buf, lzw.MSB, 8)
		_, _ = lw.Write(p)
		_ = lw.Close()
		return buf.Bytes()
	}
	a85Of := func(p []byte) []byte {
		buf := make([]byte, ascii85.MaxEncodedLen(len(p)))
		n := ascii85.Encode(buf, p)
		return append(buf[:n], '~', '>')
	}
	hexOf := func(p []byte) []byte { return append([]byte(hex.EncodeToString(p)), '>') }
	ec := func(v int) *int { return &v }

	for _, p := range payloads {
		for _, level := range []int{zlib.NoCompression, zlib.BestSpeed, zlib.DefaultCompression, zlib.BestCompression} {
			mutate(zlibOf(p, level), Stage{Name: "FlateDecode"})
		}
		mutate(rawOf(p), Stage{Name: "Fl"})
		mutate(zlibOf(p, zlib.DefaultCompression)[2:], Stage{Name: "FlateDecode"}) // header removed
		mutate(lzwOf(p), Stage{Name: "LZWDecode", Params: Params{EarlyChange: ec(0)}})
		mutate(lzwOf(p), Stage{Name: "LZWDecode"})
		mutate(lzwOf(p), Stage{Name: "LZW", Params: Params{EarlyChange: ec(1)}})
		mutate(a85Of(p), Stage{Name: "ASCII85Decode"})
		mutate(hexOf(p), Stage{Name: "ASCIIHexDecode"})
		mutate(p, Stage{Name: "RunLengthDecode"})
		add(p, Stage{Name: "A85"})
		add(p, Stage{Name: "AHx"})
		add(p, Stage{Name: "RL"})
		add(p, Stage{Name: "LZWDecode"})
		add(p, Stage{Name: "FlateDecode"})
		add(p) // no stages

		// Chains.
		mutate(a85Of(zlibOf(p, zlib.DefaultCompression)), Stage{Name: "ASCII85Decode"}, Stage{Name: "FlateDecode"})
		mutate(hexOf(lzwOf(p)), Stage{Name: "AHx"}, Stage{Name: "LZW", Params: Params{EarlyChange: ec(0)}})

		// Predictors on arbitrary data (a predictor decodes each input).
		for _, pr := range []Params{
			{Predictor: 2, Colors: 3, BitsPerComponent: 8, Columns: 5},
			{Predictor: 2, Colors: 1, BitsPerComponent: 8, Columns: 16},
			{Predictor: 2, Colors: 3, BitsPerComponent: 4, Columns: 5},
			{Predictor: 2},
			{Predictor: 10, Columns: 7},
			{Predictor: 12, Colors: 3, BitsPerComponent: 8, Columns: 4},
			{Predictor: 15, Colors: 4, BitsPerComponent: 16, Columns: 3},
			{Predictor: 15, Colors: 1, BitsPerComponent: 1, Columns: 20},
			{Predictor: 15},
			{Predictor: 3, Columns: 4},
			{Predictor: -1, Columns: 4},
			{Predictor: 1, Columns: 4},
			// Go traps: wraparound and negative values.
			{Predictor: 12, Colors: 1 << 32, BitsPerComponent: 1 << 32, Columns: 9},
			{Predictor: 12, Colors: (1 << 62) + 1, BitsPerComponent: 4, Columns: 1},
			{Predictor: 15, Colors: -1, BitsPerComponent: 8, Columns: -3},
			{Predictor: 15, Colors: -2, BitsPerComponent: 8, Columns: -3},
			{Predictor: 2, Colors: -1, BitsPerComponent: 8, Columns: -3},
			{Predictor: 2, Colors: 2, BitsPerComponent: 8, Columns: 1 << 20},
			{Predictor: 15, Columns: -5},
		} {
			// PNG rows need filter-type bytes 0..4 to decode; make some.
			rows := bytes.Clone(p)
			for i := range rows {
				if rng.Intn(3) == 0 {
					rows[i] = byte(rng.Intn(5))
				}
			}
			for _, body := range [][]byte{p, rows} {
				add(zlibOf(body, zlib.DefaultCompression), Stage{Name: "FlateDecode", Params: pr})
				lp := pr
				lp.EarlyChange = ec(0)
				add(lzwOf(body), Stage{Name: "LZWDecode", Params: lp})
			}
		}
	}

	// Random bytes through each decoder.
	for range 400 {
		b := random(1 + rng.Intn(300))
		add(b, Stage{Name: "FlateDecode"})
		add(b, Stage{Name: "LZWDecode"})
		add(b, Stage{Name: "LZWDecode", Params: Params{EarlyChange: ec(0)}})
		add(b, Stage{Name: "LZWDecode", Params: Params{EarlyChange: ec(rng.Intn(9) - 4)}})
		add(b, Stage{Name: "RunLengthDecode"})
		add(b, Stage{Name: "ASCII85Decode"})
		add(b, Stage{Name: "ASCIIHexDecode"})
		printable := bytes.Clone(b)
		for j := range printable {
			printable[j] = '!' + printable[j]%87 // includes 'v' and 'w' (out of range) and 'z'
		}
		add(printable, Stage{Name: "ASCII85Decode"})
		// A valid zlib header before random bytes.
		add(append([]byte{0x78, 0x9C}, b...), Stage{Name: "FlateDecode"})
	}

	// An LZW stream that fills the table and continues (12-bit codes).
	big := random(40000)
	mutate(lzwOf(big), Stage{Name: "LZWDecode", Params: Params{EarlyChange: ec(0)}})
	add(lzwOf(big), Stage{Name: "LZWDecode"})

	// Unsupported names.
	for _, name := range []string{"DCTDecode", "DCT", "JPXDecode", "JBIG2Decode", "Crypt", "", "flatedecode"} {
		add([]byte("data"), Stage{Name: name})
		add(zlibOf(text, zlib.DefaultCompression), Stage{Name: "FlateDecode"}, Stage{Name: name})
	}

	// The size limit.
	zeros := make([]byte, 100000)
	for _, limit := range []int64{1, 999, 99999, 100000, 100001} {
		for _, c := range []portCase{
			{stages: []Stage{{Name: "FlateDecode"}}, input: zlibOf(zeros, zlib.BestCompression)},
			{stages: []Stage{{Name: "Fl"}}, input: rawOf(zeros)},
			{stages: []Stage{{Name: "LZWDecode", Params: Params{EarlyChange: ec(0)}}}, input: lzwOf(zeros)},
			{stages: []Stage{{Name: "RunLengthDecode"}}, input: bytes.Repeat([]byte{129, 0}, 788)}, // 100076 bytes
			{stages: []Stage{{Name: "ASCIIHexDecode"}}, input: hexOf(zeros)},
			{stages: []Stage{{Name: "ASCII85Decode"}}, input: bytes.Repeat([]byte{'z'}, 25000)},
			{stages: []Stage{{Name: "A85"}, {Name: "FlateDecode"}}, input: a85Of(zlibOf(zeros, zlib.BestCompression))},
			{stages: nil, input: zeros},
		} {
			c.limit = limit
			cases = append(cases, c)
		}
	}
	return cases
}
