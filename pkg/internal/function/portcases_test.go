package function

// Differential cases for the Rust port (rust/crates/function).
//
// TestRecordFunctionCases parses function objects that are written as PDF
// syntax, evaluates each at a list of inputs, and writes the results. The
// Rust test `differential` must give the same results. It is port scaffolding
// and runs only when OMNIDOC_RECORD_DIR is set:
//
//	OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/internal/function -run TestRecordFunctionCases
//
// The output, function-cases.bin, is committed as
// rust/crates/function/tests/data/function-cases.bin. Copy it there after a
// change to the cases.
//
// The cases have no value that is out of the int64 range and no NaN: Go
// converts such a float to an integer with a result that depends on the CPU.

import (
	"bufio"
	"encoding/binary"
	"fmt"
	"math"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/nathanstitt/omnidoc/pkg/pdf"
)

type fnPortCase struct {
	dict   string // PDF syntax of the function dictionary (or array)
	stream bool   // the function is a stream with this dictionary
	raw    []byte
	inputs [][]float64
}

func TestRecordFunctionCases(t *testing.T) {
	dir := os.Getenv("OMNIDOC_RECORD_DIR")
	if dir == "" {
		t.Skip("set OMNIDOC_RECORD_DIR to record function cases for the Rust port")
	}
	cases := buildFnPortCases()
	f, err := os.Create(filepath.Join(dir, "function-cases.bin"))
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
	putFloats := func(v []float64) {
		put(uint32(len(v)))
		for _, x := range v {
			put(math.Float64bits(x))
		}
	}
	_, _ = w.WriteString("OFNV1\x00")
	put(uint32(len(cases)))
	var parsed, evals, panics int
	for _, c := range cases {
		putBytes([]byte(c.dict))
		if c.stream {
			put(uint8(1))
		} else {
			put(uint8(0))
		}
		putBytes(c.raw)
		put(uint32(len(c.inputs)))
		for _, in := range c.inputs {
			putFloats(in)
		}

		obj, _, ok, err := pdf.NewContentScanner([]byte(c.dict)).Next()
		if err != nil || !ok || obj == nil {
			t.Fatalf("case %q is not one object: %v", c.dict, err)
		}
		if c.stream {
			obj = &pdf.Stream{Dict: obj.(pdf.Dict), Raw: c.raw}
		}
		fn, err := Parse(nil, obj)
		if err != nil {
			put(uint8(0))
			continue
		}
		parsed++
		put(uint8(1))
		put(int32(fn.NumOutputs()))
		for _, in := range c.inputs {
			out, panicked := evalRecovered(fn, in)
			evals++
			if panicked {
				panics++
				put(uint8(1))
				putFloats(nil)
			} else {
				put(uint8(0))
				putFloats(out)
			}
		}
	}
	if err := w.Flush(); err != nil {
		t.Fatal(err)
	}
	t.Logf("recorded %d functions (%d parse), %d evaluations (%d panic)", len(cases), parsed, evals, panics)
}

func evalRecovered(fn Func, in []float64) (out []float64, panicked bool) {
	defer func() {
		if recover() != nil {
			out, panicked = nil, true
		}
	}()
	return fn.Eval(in), false
}

func buildFnPortCases() []fnPortCase {
	one := [][]float64{{-1}, {0}, {0.1}, {0.25}, {1.0 / 3}, {0.5}, {0.75}, {0.999}, {1}, {2}, {}, {0.3, 0.9, 0.2}}
	var two [][]float64
	for _, x := range []float64{-0.5, 0, 0.2, 0.5, 0.77, 1, 1.5} {
		for _, y := range []float64{-0.5, 0, 0.35, 0.5, 1, 1.5} {
			two = append(two, []float64{x, y})
		}
	}
	two = append(two, []float64{}, []float64{0.4})
	var three [][]float64
	for _, x := range []float64{0, 0.3, 1} {
		for _, y := range []float64{0, 0.6, 1} {
			for _, z := range []float64{0, 0.45, 1} {
				three = append(three, []float64{x, y, z})
			}
		}
	}

	var cases []fnPortCase
	dict := func(text string, inputs [][]float64) { cases = append(cases, fnPortCase{dict: text, inputs: inputs}) }
	stream := func(text string, raw []byte, inputs [][]float64) {
		cases = append(cases, fnPortCase{dict: text, stream: true, raw: raw, inputs: inputs})
	}

	// Type 2.
	for _, text := range []string{
		"<< /FunctionType 2 /Domain [0 1] /N 1 /C0 [0 0 0] /C1 [1 0.5 0.25] >>",
		"<< /FunctionType 2 /Domain [0 1] /N 2 /C0 [0.2] /C1 [0.9] >>",
		"<< /FunctionType 2 /Domain [0 1] /N 0.5 >>",
		"<< /FunctionType 2 /Domain [0 1] /N 0 /C0 [1 2] /C1 [3 4] >>",
		"<< /FunctionType 2 /Domain [0 1] /N -1 /C0 [0] /C1 [1] >>",
		"<< /FunctionType 2 /Domain [0 1] /N 2.2 /C0 [0 0 0 0] /C1 [1 1 1 1] /Range [0 0.5 0.25 0.75] >>",
		"<< /FunctionType 2 /Domain [-1 1] /N 0.5 /C0 [0] /C1 [1] >>",
		"<< /FunctionType 2 /Domain [-1 1] /N 3 /C0 [0] /C1 [1] >>",
		"<< /FunctionType 2 /Domain [1 0] /N 1 /C0 [0] /C1 [1] >>",
		"<< /FunctionType 2 /Domain [0 1 5 6] /N 1 >>",
		"<< /FunctionType 2 /Domain [0 1] /N 1 /C0 [] /C1 [] >>",
		"<< /FunctionType 2 /Domain [0 1] /N 1 /Range [0.2 0.4 9] >>",
		"<< /FunctionType 2.9 /Domain [0 1] /N 1 >>",
		// Malformed.
		"<< /FunctionType 2 /Domain [0 1] >>",
		"<< /FunctionType 2 /Domain [0] /N 1 >>",
		"<< /FunctionType 2 /Domain [] /N 1 >>",
		"<< /FunctionType 2 /N 1 >>",
		"<< /FunctionType 2 /Domain [0 1] /N 1 /C0 [0 0] /C1 [1] >>",
		"<< /FunctionType 2 /Domain [0 (x)] /N 1 >>",
		"<< /FunctionType 2 /Domain [0 1] /N /Two >>",
		"<< /FunctionType 1 /Domain [0 1] >>",
		"<< /FunctionType 5 /Domain [0 1] >>",
		"<< /Domain [0 1] /N 1 >>",
		"<< /FunctionType /Two /Domain [0 1] /N 1 >>",
		"(not a function)",
		"42",
		"/Identity",
		"null",
		"[]",
	} {
		dict(text, one)
	}

	// Type 3.
	lin := func(c0, c1 string) string {
		return fmt.Sprintf("<< /FunctionType 2 /Domain [0 1] /N 1 /C0 [%s] /C1 [%s] >>", c0, c1)
	}
	for _, text := range []string{
		"<< /FunctionType 3 /Domain [0 1] /Functions [" + lin("0", "1") + " " + lin("1", "0") + "] /Bounds [0.5] /Encode [0 1 0 1] >>",
		"<< /FunctionType 3 /Domain [0 1] /Functions [" + lin("0 0", "1 0.5") + " " + lin("1 0.5", "0 1") + " " + lin("0 1", "0.3 0.3") + "] /Bounds [0.25 0.75] /Encode [0 1 1 0 0 1] >>",
		"<< /FunctionType 3 /Domain [0 1] /Functions [" + lin("0", "1") + " " + lin("1", "0") + "] /Bounds [0.5] /Encode [0 1 0 1] /Range [0.25 0.75] >>",
		"<< /FunctionType 3 /Domain [0 1] /Functions [" + lin("0", "1") + " " + lin("1", "0") + "] /Bounds [0] /Encode [0 1 0 1] >>",
		"<< /FunctionType 3 /Domain [0 1] /Functions [" + lin("0", "1") + " " + lin("1", "0") + "] /Bounds [1] /Encode [0 1 0 1] >>",
		"<< /FunctionType 3 /Domain [0 1] /Functions [" + lin("0", "1") + " " + lin("1", "0") + " " + lin("0", "1") + "] /Bounds [0.5 0.5] /Encode [0 1 0 1 0 1] >>",
		"<< /FunctionType 3 /Domain [0 1] /Functions [" + lin("0", "1") + " " + lin("1", "0") + " " + lin("0", "1") + "] /Bounds [0.7 0.3] /Encode [0 1 0 1 0 1] >>",
		// One sub-function: /Bounds is an empty array.
		"<< /FunctionType 3 /Domain [0 1] /Functions [" + lin("0", "1") + "] /Bounds [] /Encode [0 1] >>",
		"<< /FunctionType 3 /Domain [0 1] /Functions [" + lin("0", "1") + "] /Encode [0 1] >>",
		// Nested stitching.
		"<< /FunctionType 3 /Domain [0 1] /Functions [<< /FunctionType 3 /Domain [0 1] /Functions [" + lin("0", "1") + " " + lin("1", "0") + "] /Bounds [0.5] /Encode [0 1 0 1] >> " + lin("0.2", "0.8") + "] /Bounds [0.6] /Encode [0 1 0 1] >>",
		// Malformed.
		"<< /FunctionType 3 /Domain [0 1] /Functions [] /Bounds [] /Encode [] >>",
		"<< /FunctionType 3 /Domain [0 1] /Functions [" + lin("0", "1") + " " + lin("1", "0") + "] /Bounds [0.5 0.6] /Encode [0 1 0 1] >>",
		"<< /FunctionType 3 /Domain [0 1] /Functions [" + lin("0", "1") + " " + lin("1", "0") + "] /Bounds [0.5] /Encode [0 1] >>",
		"<< /FunctionType 3 /Domain [0 1] /Functions [" + lin("0", "1") + " 7] /Bounds [0.5] /Encode [0 1 0 1] >>",
		"<< /FunctionType 3 /Domain [0 1] /Bounds [0.5] /Encode [0 1 0 1] >>",
	} {
		dict(text, one)
	}
	// The nesting limit: 30 levels parse, 40 do not.
	for _, depth := range []int{5, 30, 31, 32, 33, 40} {
		text := lin("0", "1")
		for range depth {
			text = "<< /FunctionType 3 /Domain [0 1] /Functions [" + text + " " + lin("1", "0") + "] /Bounds [0.5] /Encode [0 1 0 1] >>"
		}
		dict(text, one)
	}

	// Arrays of functions.
	dict("["+lin("0", "1")+" "+lin("1", "0")+" "+lin("0.5 9", "0.25 9")+"]", one)
	dict("["+lin("0", "1")+" 12]", one)
	dict("[["+lin("0", "1")+"] "+lin("1", "0")+"]", one)

	// Type 0.
	stream("<< /FunctionType 0 /Domain [0 1] /Range [0 1] /Size [3] /BitsPerSample 8 >>", []byte{0, 255, 128}, one)
	stream("<< /FunctionType 0 /Domain [0 1] /Range [0 1 0 1 0 1] /Size [4] /BitsPerSample 8 >>",
		[]byte{0, 10, 20, 80, 90, 100, 160, 170, 180, 255, 254, 253}, one)
	stream("<< /FunctionType 0 /Domain [0 1] /Range [0 1] /Size [4] /BitsPerSample 4 >>", []byte{0x05, 0xAF}, one)
	stream("<< /FunctionType 0 /Domain [0 1] /Range [0 1] /Size [5] /BitsPerSample 1 >>", []byte{0b10110000}, one)
	stream("<< /FunctionType 0 /Domain [0 1] /Range [0 1] /Size [3] /BitsPerSample 2 >>", []byte{0b00111000}, one)
	stream("<< /FunctionType 0 /Domain [0 1] /Range [0 1] /Size [3] /BitsPerSample 12 >>", []byte{0x00, 0x0F, 0xFF, 0x80, 0x00}, one)
	stream("<< /FunctionType 0 /Domain [0 1] /Range [0 1] /Size [3] /BitsPerSample 16 >>", []byte{0, 0, 0xFF, 0xFF, 0x12, 0x34}, one)
	stream("<< /FunctionType 0 /Domain [0 1] /Range [0 1] /Size [2] /BitsPerSample 24 >>", []byte{0, 0, 1, 0xFF, 0xFF, 0xFE}, one)
	stream("<< /FunctionType 0 /Domain [0 1] /Range [0 1] /Size [2] /BitsPerSample 32 >>", []byte{0, 0, 0, 1, 0xFF, 0xFF, 0xFF, 0xFE}, one)
	stream("<< /FunctionType 0 /Domain [0 1] /Range [-1 1] /Size [3] /BitsPerSample 8 /Encode [2 0] /Decode [1 -1] >>", []byte{0, 255, 128}, one)
	stream("<< /FunctionType 0 /Domain [0 1] /Range [0 1] /Size [3] /BitsPerSample 8 /Encode [-5 9] /Decode [0.25 2] >>", []byte{0, 255, 128}, one)
	stream("<< /FunctionType 0 /Domain [0 1] /Range [0 1] /Size [1] /BitsPerSample 8 >>", []byte{200}, one)
	stream("<< /FunctionType 0 /Domain [0.2 0.2] /Range [0 1] /Size [3] /BitsPerSample 8 >>", []byte{0, 255, 128}, one)
	stream("<< /FunctionType 0 /Domain [0 1 0 1] /Range [0 1] /Size [2 3] /BitsPerSample 8 >>", []byte{0, 50, 100, 150, 200, 250}, two)
	stream("<< /FunctionType 0 /Domain [0 1 0 1] /Range [0 1 0 1] /Size [2 2] /BitsPerSample 8 >>", []byte{0, 255, 64, 192, 128, 128, 255, 0}, two)
	stream("<< /FunctionType 0 /Domain [0 1 0 1] /Range [0 1] /Size [1 3] /BitsPerSample 8 >>", []byte{10, 100, 250}, two)
	stream("<< /FunctionType 0 /Domain [0 1 0 1 0 1] /Range [0 1] /Size [2 2 2] /BitsPerSample 8 >>", []byte{0, 30, 60, 90, 120, 150, 180, 255}, three)
	// Extra sample data is ignored.
	stream("<< /FunctionType 0 /Domain [0 1] /Range [0 1] /Size [2] /BitsPerSample 8 >>", []byte{9, 99, 1, 2, 3}, one)
	// Malformed.
	stream("<< /FunctionType 0 /Domain [0 1] /Range [0 1] /Size [3] /BitsPerSample 8 >>", []byte{0, 255}, one)
	stream("<< /FunctionType 0 /Domain [0 1] /Range [0 1] /Size [3] /BitsPerSample 8 >>", nil, one)
	stream("<< /FunctionType 0 /Domain [0 1] /Range [0 1] /Size [3] /BitsPerSample 7 >>", []byte{0, 255, 128}, one)
	stream("<< /FunctionType 0 /Domain [0 1] /Range [0 1] /Size [3] >>", []byte{0, 255, 128}, one)
	stream("<< /FunctionType 0 /Domain [0 1] /Range [0 1] /Size [0] /BitsPerSample 8 >>", []byte{0, 255, 128}, one)
	stream("<< /FunctionType 0 /Domain [0 1] /Range [0 1] /Size [2 2] /BitsPerSample 8 >>", []byte{0, 255, 128, 3}, one)
	stream("<< /FunctionType 0 /Domain [0 1] /Range [0 1] /BitsPerSample 8 >>", []byte{0, 255, 128}, one)
	stream("<< /FunctionType 0 /Domain [0 1 2] /Range [0 1] /Size [3] /BitsPerSample 8 >>", []byte{0, 255, 128}, one)
	stream("<< /FunctionType 0 /Domain [0 1] /Range [0 1 2] /Size [3] /BitsPerSample 8 >>", []byte{0, 255, 128}, one)
	stream("<< /FunctionType 0 /Domain [0 1] /Size [3] /BitsPerSample 8 >>", []byte{0, 255, 128}, one)
	stream("<< /FunctionType 0 /Domain [0 1] /Range [0 1] /Size [3] /BitsPerSample 8 /Encode [0 2 0 2] >>", []byte{0, 255, 128}, one)
	stream("<< /FunctionType 0 /Domain [0 1] /Range [0 1] /Size [3] /BitsPerSample 8 /Decode [0] >>", []byte{0, 255, 128}, one)
	stream("<< /FunctionType 0 /Domain [0 1] /Range [0 1] /Size [3] /BitsPerSample 8 /Filter /Bogus >>", []byte{0, 255, 128}, one)
	cases = append(cases, fnPortCase{dict: "<< /FunctionType 0 /Domain [0 1] /Range [0 1] /Size [3] /BitsPerSample 8 >>", inputs: one}) // not a stream
	// A sample count that wraps to 0: Go parses it and panics at each Eval.
	stream("<< /FunctionType 0 /Domain [0 1 0 1] /Range [0 1] /Size [4294967296 4294967296] /BitsPerSample 8 >>", []byte{1, 2, 3, 4}, two)

	// Type 4.
	ps1 := func(prog string) {
		stream("<< /FunctionType 4 /Domain [0 1] /Range [-1000 1000] >>", []byte(prog), one)
	}
	for _, prog := range []string{
		"{ 2 mul }", "{ dup mul }", "{ 0.5 gt { 1 } { 0 } ifelse }", "{ dup 0.5 gt { 2 mul } if }",
		"{ 3 exch sub }", "{ 0 index add }", "{ 90 sin }", "{ 5 mul }", "{ }", "{ pop }", "{ pop pop }",
		"{ 360 mul sin }", "{ 360 mul cos }", "{ 180 mul sin 2 mul }", "{ 1 atan }", "{ -1 exch atan }",
		"{ 0 0 atan }", "{ 0.5 sub 0.25 atan }", "{ 2 exp }", "{ 0.5 exp }", "{ -1 exp }", "{ 0.5 sub 0.5 exp }",
		"{ 2 exch exp }", "{ 10 mul ln }", "{ 10 mul log }", "{ 0.5 sub ln }", "{ sqrt }", "{ 0.5 sub sqrt }",
		"{ 10 mul 3 idiv }", "{ 10 mul 3 mod }", "{ 10 mul 0 idiv }", "{ 10 mul 0 mod }", "{ 0 div }",
		"{ 0.5 sub 10 mul -3 idiv }", "{ 0.5 sub 10 mul -3 mod }", "{ 3 div }", "{ neg }", "{ 0.5 sub abs }",
		"{ 10 mul cvi }", "{ 10 mul truncate }", "{ 0.5 sub 10 mul truncate }", "{ cvr }",
		"{ 10 mul floor }", "{ 0.5 sub 10 mul floor }", "{ 10 mul ceiling }", "{ 0.5 sub 10 mul ceiling }",
		"{ 10 mul round }", "{ 0.5 sub 10 mul round }", "{ 2 mul round }", "{ 0.5 sub 3 mul round }",
		"{ dup }", "{ dup dup add add }", "{ 1 2 3 4 3 1 roll add add add add }",
		"{ 1 2 3 3 -1 roll pop pop }", "{ 1 2 3 3 4 roll pop pop }", "{ 1 2 3 0 5 roll pop pop pop }",
		"{ 1 2 3 3 0 roll pop pop pop }", "{ 5 1 roll }", "{ -1 1 roll }", "{ 7 2 copy add add add }",
		"{ 0 copy }", "{ 9 copy }", "{ -1 copy }", "{ 7 8 1 index add add add }", "{ 3 index }", "{ -1 index }",
		"{ 0.5 eq }", "{ 0.5 ne }", "{ 0.5 gt }", "{ 0.5 ge }", "{ 0.5 lt }", "{ 0.5 le }",
		"{ 0.3 gt 1 and }", "{ 0.3 gt 0 or }", "{ 0.3 gt 1 xor }", "{ 0.3 gt not }", "{ 10 mul cvi not }",
		"{ 10 mul cvi 6 and }", "{ 10 mul cvi 6 or }", "{ 10 mul cvi 6 xor }", "{ 0.5 not }",
		"{ 10 mul cvi 2 bitshift }", "{ 100 mul cvi -2 bitshift }", "{ 0.5 sub 100 mul cvi -3 bitshift }",
		"{ 1 64 bitshift add }", "{ 1 63 bitshift 1 bitshift add }", "{ -8 -64 bitshift add }", "{ 1 -70 bitshift add }",
		"{ true }", "{ false }", "{ pop true false }", "{ true { 7 } if }", "{ false { 7 } if }",
		"{ 0.5 gt { 0.25 gt { 1 } { 2 } ifelse } { 3 } ifelse }",
		"{ dup 0.5 gt { dup 0.75 gt { pop 9 } { pop 8 } ifelse } { pop 7 } ifelse }",
		"{ { 1 } { 2 } }", "{ { 1 } if }", "{ 1 { 1 } ifelse }", "{ if }", "{ ifelse }",
		"{ 1e2 mul }", "{ .5 add }", "{ 5. add }", "{ +2 add }", "{ -2 add }", "{ 1E1 mul }", "{ 1e999 }", "{ -1e999 add }",
		"{ 1e-999 add }", "{ 1_000 2 div }", "{ _1 }", "{ 1_ }", "{ 1__0 }", "{ 1_.5 }", "{ 1._5 }", "{ 1e1_0 pop 3 }", "{ 1_000.2_5 }",
		"{ 0x1p3 add }", "{ 0X1.8p1 add }", "{ -0x.8p0 add }", "{ 0x_1p-1 add }", "{ 0x10 }", "{ 0x }", "{ 0xp1 }", "{ 0x1p }",
		"{ 0x10P0 }", "{ 0b1 }", "{ 0o7 }", "{ 0x1p1_ }", "{ 0x1.fffffffffffffp1 }", "{ 0x1p2000 }", "{ 0x1p-2000 3 add }",
		"{ Inf }", "{ -infinity }", "{ +INF }", "{ infinit }", "{ pop NaN }", "{ +nan }", "{ 1e }", "{ e1 }", "{ . }", "{ + }", "{ 1e+ }", "{ 12345678901234567890 pop }", "{ --1 }", "{ 1..2 }", "{ 1_0 }", "{ bogus }", "{ Add }",
		"{ 2 mul % a comment\n 1 add }", "{2 mul}", "{\t2\rmul\f\n}", "{ 2 mul } % after", "% before\n{ 2 mul }",
		"{ 2 mul", "2 mul }", "{ 2 mul } }", "{ 2 mul } 3", "", "{", "}", "{ { 2 mul }", "{ } { }",
		"{ 1 2 3 4 5 6 7 8 9 10 }", "{ add }", "{ exch }", "{ 9223372036854775807 1 idiv add }",
		"{ -9223372036854775808 -1 idiv add }", "{ -9223372036854775808 -1 mod add }",
		"{ 1000000 dup mul dup mul 3 idiv }", "{ 0.1 0.2 add 0.3 eq }", "{ 1 3 div 3 mul 1 eq }",
		"{ 255 mul round 255 div }", "{ dup 0 lt { pop 0 } if dup 1 gt { pop 1 } if }",
		"{ 1 exch sub dup dup }", "{ 2 3 exp exch pop }", "{ 0 0 exp add }", "{ 0 -1 exp add }", "{ -8 1 3 div exp add }",
	} {
		ps1(prog)
	}
	// More than one input and output, and the output rules.
	stream("<< /FunctionType 4 /Domain [0 1 0 1] /Range [0 1 0 1 0 1] >>", []byte("{ 2 copy add 2 div }"), two)
	stream("<< /FunctionType 4 /Domain [0 1 0 1] /Range [0 1 0 1 0 1] >>", []byte("{ add }"), two)
	stream("<< /FunctionType 4 /Domain [0 1 0 1] /Range [0 2 0 2] >>", []byte("{ 5 6 7 }"), two)
	stream("<< /FunctionType 4 /Domain [0 1 0 1] /Range [0 1] >>", []byte("{ exch pop }"), two)
	stream("<< /FunctionType 4 /Domain [0 1 0 1 0 1] /Range [0 1 0 1 0 1 0 1] >>",
		[]byte("{ 1 exch sub 3 1 roll 1 exch sub 3 1 roll 1 exch sub 3 1 roll 3 copy 2 copy lt { exch } if pop 2 copy lt { exch } if pop }"), three)
	stream("<< /FunctionType 4 /Domain [0.25 0.75] /Range [0 1] >>", []byte("{ }"), one)
	stream("<< /FunctionType 4 /Domain [1 0] /Range [1 0] >>", []byte("{ 2 mul }"), one)
	stream("<< /FunctionType 4 /Domain [0 1 5] /Range [0 1] >>", []byte("{ }"), one)
	// Malformed.
	stream("<< /FunctionType 4 /Domain [0 1] >>", []byte("{ }"), one)
	stream("<< /FunctionType 4 /Range [0 1] >>", []byte("{ }"), one)
	stream("<< /FunctionType 4 /Domain [0 1] /Range [0 1 2] >>", []byte("{ }"), one)
	stream("<< /FunctionType 4 /Domain [0 1] /Range [] >>", []byte("{ }"), one)
	cases = append(cases, fnPortCase{dict: "<< /FunctionType 4 /Domain [0 1] /Range [0 1] >>", inputs: one}) // not a stream

	for i := range cases {
		if strings.Contains(cases[i].dict, "\x00") {
			panic("a case has a NUL byte")
		}
	}
	return cases
}
