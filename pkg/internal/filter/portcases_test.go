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
// The CCITT cases are also written to ccitt-cases.bin, which is committed as
// rust/crates/filter/tests/data/ccitt-cases.bin so that the Rust CCITT tests
// run with no Go toolchain. Copy it there after a change to the cases.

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
	caseCCITT       = 5
)

type portCase struct {
	stages []Stage
	input  []byte
	limit  int64 // 0 = MaxDecodedSize
	ccitt  bool  // also goes to ccitt-cases.bin
}

func TestRecordFilterCases(t *testing.T) {
	dir := os.Getenv("OMNIDOC_RECORD_DIR")
	if dir == "" {
		t.Skip("set OMNIDOC_RECORD_DIR to record filter cases for the Rust port")
	}
	cases := buildPortCases()
	var ccittCases []portCase
	for _, c := range cases {
		if c.ccitt {
			ccittCases = append(ccittCases, c)
		}
	}
	writePortCases(t, filepath.Join(dir, "filter-cases.bin"), cases)
	writePortCases(t, filepath.Join(dir, "ccitt-cases.bin"), ccittCases)
}

func writePortCases(t *testing.T, path string, cases []portCase) {
	f, err := os.Create(path)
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
	putBool := func(b bool) {
		if b {
			put(uint8(1))
		} else {
			put(uint8(0))
		}
	}
	_, _ = w.WriteString("OFCV2\x00")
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
			putBool(st.Params.EarlyChange != nil)
			if st.Params.EarlyChange == nil {
				put(int64(0))
			} else {
				put(int64(*st.Params.EarlyChange))
			}
			cp := st.Params.CCITT
			putBool(cp != nil)
			if cp == nil {
				cp = &CCITTParams{}
			}
			put(int64(cp.K))
			put(int64(cp.Columns))
			put(int64(cp.Rows))
			putBool(cp.BlackIs1)
			putBool(cp.EncodedByteAlign)
			putBool(cp.EndOfBlock)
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
	t.Logf("%s: %d cases: ok=%d unsupported=%d too-large=%d error=%d panic=%d ccitt-error=%d", filepath.Base(path),
		len(cases), counts[caseOK], counts[caseUnsupported], counts[caseTooLarge], counts[caseError], counts[casePanic], counts[caseCCITT])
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
	case errors.Is(err, ErrCCITT):
		return caseCCITT, nil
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
	return append(cases, buildCCITTCases(rng)...)
}

// buildCCITTCases gives CCITTFaxDecode cases: each test encoder (Group 4,
// Group 3 1D, Group 3 2D) on several images, decoded with the right and with
// wrong parameters, then truncated and corrupted.
func buildCCITTCases(rng *rand.Rand) []portCase {
	var cases []portCase
	add := func(input []byte, cp *CCITTParams) {
		cases = append(cases, portCase{
			stages: []Stage{{Name: "CCITTFaxDecode", Params: Params{CCITT: cp}}},
			input:  input,
			ccitt:  true,
		})
	}
	random := func(n int) []byte {
		b := make([]byte, n)
		_, _ = rng.Read(b)
		return b
	}
	mutate := func(input []byte, cp *CCITTParams) {
		add(input, cp)
		for i := 0; i < 6 && len(input) > 0; i++ {
			add(input[:rng.Intn(len(input))], cp)
		}
		for i := 0; i < 10 && len(input) > 0; i++ {
			b := bytes.Clone(input)
			b[rng.Intn(len(b))] ^= byte(1 << rng.Intn(8))
			add(b, cp)
		}
	}
	// image makes rows of random runs; a row repeats the row above with
	// probability 1/3, so that the 2D coders use vertical and pass modes.
	image := func(cols, rows, maxRun int) [][]bool {
		out := make([][]bool, rows)
		for r := range out {
			if r > 0 && rng.Intn(3) == 0 {
				out[r] = out[r-1]
				continue
			}
			row := make([]bool, cols)
			black := rng.Intn(2) == 0
			for x := 0; x < cols; {
				run := 1 + rng.Intn(maxRun)
				for i := 0; i < run && x < cols; i++ {
					row[x] = black
					x++
				}
				black = !black
			}
			out[r] = row
		}
		return out
	}
	type img struct {
		rows [][]bool
		cols int
	}
	sample, sampleCols := sampleImage()
	images := []img{
		{sample, sampleCols},
		{image(1, 3, 1), 1},
		{image(7, 4, 3), 7},
		{image(9, 5, 4), 9},
		{image(64, 4, 20), 64},
		{image(65, 4, 70), 65},
		{image(200, 3, 180), 200},
		{image(1728, 3, 900), 1728},
		{image(2600, 2, 2600), 2600},
		{[][]bool{make([]bool, 40), make([]bool, 40)}, 40}, // all white
	}
	encoders := []struct {
		k      int
		encode func([][]bool, int) []byte
	}{{-1, encodeG4}, {0, encodeG3_1D}, {3, encodeG3_2D}}

	for _, im := range images {
		n := len(im.rows)
		for _, e := range encoders {
			enc := e.encode(im.rows, im.cols)
			mutate(enc, &CCITTParams{K: e.k, Columns: im.cols, Rows: n})
			mutate(enc, &CCITTParams{K: e.k, Columns: im.cols})
			add(enc, &CCITTParams{K: e.k, Columns: im.cols, Rows: n + 3})
			add(enc, &CCITTParams{K: e.k, Columns: im.cols, Rows: 1})
			add(enc, &CCITTParams{K: e.k, Columns: im.cols, Rows: -2})
			add(enc, &CCITTParams{K: e.k, Columns: im.cols, Rows: n, BlackIs1: true})
			add(enc, &CCITTParams{K: e.k, Columns: im.cols, Rows: n, EndOfBlock: true})
			add(enc, &CCITTParams{K: e.k, Columns: im.cols, EncodedByteAlign: true})
			add(enc, &CCITTParams{K: e.k, Columns: im.cols + 1, Rows: n})
			add(enc, &CCITTParams{K: e.k, Columns: im.cols + 9})
			if im.cols > 1 {
				add(enc, &CCITTParams{K: e.k, Columns: im.cols - 1, Rows: n})
			}
			for _, wrongK := range []int{-1, 0, 1} {
				if wrongK != e.k {
					add(enc, &CCITTParams{K: wrongK, Columns: im.cols, Rows: n})
					add(enc, &CCITTParams{K: wrongK, Columns: im.cols})
				}
			}
			add(enc, nil)
		}
		// Rows that start on a byte boundary, then EOFB.
		w := &ccittBitWriter{}
		ref := []int{im.cols, im.cols}
		for _, row := range im.rows {
			cur := changingElements(row, im.cols)
			encodeRow2D(w, ref, cur, im.cols)
			ref = cur
			w.align()
		}
		w.writeBits(1, 12)
		w.writeBits(1, 12)
		mutate(w.bytes(), &CCITTParams{K: -1, Columns: im.cols, Rows: n, EncodedByteAlign: true})
		add(w.bytes(), &CCITTParams{K: -1, Columns: im.cols, EncodedByteAlign: true})
	}

	// Random bytes and parameters at the limits.
	for range 150 {
		b := random(1 + rng.Intn(40))
		for _, k := range []int{-1, 0, 2} {
			add(b, &CCITTParams{K: k, Columns: 1 + rng.Intn(100), Rows: rng.Intn(4)})
			add(b, &CCITTParams{K: k, Columns: 16, EncodedByteAlign: rng.Intn(2) == 0, BlackIs1: rng.Intn(2) == 0})
		}
		add(b, nil)
	}
	for _, cols := range []int{0, -5, 1, 1 << 20, 1<<20 + 1, 1 << 40} {
		for _, k := range []int{-1, 0, 1} {
			add(random(6), &CCITTParams{K: k, Columns: cols, Rows: 2})
			add([]byte{0x00, 0x10, 0x01}, &CCITTParams{K: k, Columns: cols}) // EOFB
		}
	}
	for _, k := range []int{-1, 0, 1} {
		add(nil, &CCITTParams{K: k, Columns: 8})
		add(nil, &CCITTParams{K: k, Columns: 8, Rows: 3})
		add(bytes.Repeat([]byte{0x00}, 40), &CCITTParams{K: k, Columns: 8})
		add(bytes.Repeat([]byte{0xFF}, 40), &CCITTParams{K: k, Columns: 8})
		add(bytes.Repeat([]byte{0xFF}, 40), &CCITTParams{K: k, Columns: 8, Rows: 1000})
	}
	return cases
}
