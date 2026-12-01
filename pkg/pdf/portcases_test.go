package pdf

// Differential cases for the Rust port (rust/crates/pdf).
//
// TestRecordPDFCases parses each fixture PDF, and damaged variants of it, and
// writes a canonical dump of the result: the error class, or the trailer, the
// pages and each object of the cross-reference. The Rust test `differential`
// must give the same dump. It is port scaffolding and runs only when
// OMNIDOC_RECORD_DIR is set:
//
//	OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/pdf -run TestRecordPDFCases
//
// The fixtures with no damage are also written to pdf-core-cases.bin, which is
// committed as rust/crates/pdf/src/testdata/pdf-core-cases.bin so that the
// Rust tests run with no Go toolchain. Copy it there after a change.

import (
	"bufio"
	"bytes"
	"crypto/sha256"
	"encoding/binary"
	"encoding/hex"
	"errors"
	"fmt"
	"math"
	"math/rand"
	"os"
	"path/filepath"
	"sort"
	"strings"
	"testing"

	"github.com/nathanstitt/omnidoc/pkg/internal/filter"
	"github.com/nathanstitt/omnidoc/testdata/gen"
)

type pdfPortCase struct {
	name string
	data []byte
	core bool
}

func TestRecordPDFCases(t *testing.T) {
	dir := os.Getenv("OMNIDOC_RECORD_DIR")
	if dir == "" {
		t.Skip("set OMNIDOC_RECORD_DIR to record PDF cases for the Rust port")
	}
	cases := buildPDFPortCases(t)
	var core []pdfPortCase
	for _, c := range cases {
		// The committed file leaves out the fixtures with a large embedded font.
		if c.core && len(c.data) <= 32<<10 {
			core = append(core, c)
		}
	}
	writePDFPortCases(t, filepath.Join(dir, "pdf-cases.bin"), cases)
	writePDFPortCases(t, filepath.Join(dir, "pdf-core-cases.bin"), core)
}

func writePDFPortCases(t *testing.T, path string, cases []pdfPortCase) {
	f, err := os.Create(path)
	if err != nil {
		t.Fatal(err)
	}
	defer f.Close()
	w := bufio.NewWriter(f)
	putBytes := func(b []byte) {
		_ = binary.Write(w, binary.LittleEndian, uint32(len(b)))
		_, _ = w.Write(b)
	}
	_, _ = w.WriteString("OPCV1\x00")
	_ = binary.Write(w, binary.LittleEndian, uint32(len(cases)))
	counts := map[string]int{}
	for _, c := range cases {
		dump := portDump(c.data)
		counts[strings.SplitN(dump, "\n", 2)[0]]++
		putBytes([]byte(c.name))
		putBytes(c.data)
		putBytes([]byte(dump))
	}
	if err := w.Flush(); err != nil {
		t.Fatal(err)
	}
	keys := make([]string, 0, len(counts))
	for k := range counts {
		keys = append(keys, fmt.Sprintf("%s=%d", k, counts[k]))
	}
	sort.Strings(keys)
	t.Logf("%s: %d cases: %s", filepath.Base(path), len(cases), strings.Join(keys, ", "))
}

func buildPDFPortCases(t *testing.T) []pdfPortCase {
	var bases []pdfPortCase
	for _, f := range gen.Core {
		bases = append(bases, pdfPortCase{name: "core-" + f.Name, data: f.Bytes(), core: true})
	}
	for name, build := range map[string]func() []byte{
		"encrypted-aesv2":            gen.EncryptedAESV2PDF,
		"encrypted-aesv3":            gen.EncryptedAESV3PDF,
		"encrypted-needs-password":   gen.EncryptedNeedsPasswordPDF,
		"truncated":                  gen.TruncatedPDF,
		"bad-xref-offset":            gen.BadXrefOffsetPDF,
		"missing-endobj":             gen.MissingEndobjPDF,
		"no-header":                  gen.NoHeaderPDF,
		"bad-stream-length":          gen.BadStreamLengthPDF,
		"malformed-image-colorspace": gen.MalformedImageColorSpacePDF,
		"jbig2-garbage":              gen.JBIG2GarbagePDF,
		"jbig2-image-mask":           gen.JBIG2ImageMaskPDF,
		"type0-no-cmap":              gen.EmbeddedType0NoCmapPDF,
		"form-bbox-clip":             gen.FormBBoxClipPDF,
		"weighted-fonts":             gen.WeightedFontsPDF,
		"separation-color":           gen.SeparationColorPDF,
	} {
		bases = append(bases, pdfPortCase{name: "gen-" + name, data: build(), core: true})
	}
	ext, _ := filepath.Glob(filepath.Join("..", "..", "testdata", "external", "pdf", "*.pdf"))
	for _, p := range ext {
		data, err := os.ReadFile(p)
		if err != nil {
			t.Fatal(err)
		}
		bases = append(bases, pdfPortCase{name: "ext-" + strings.TrimSuffix(filepath.Base(p), ".pdf"), data: data})
	}
	sort.Slice(bases, func(a, b int) bool { return bases[a].name < bases[b].name })

	rng := rand.New(rand.NewSource(20261201))
	cases := append([]pdfPortCase(nil), bases...)
	add := func(base pdfPortCase, kind string, i int, data []byte) {
		cases = append(cases, pdfPortCase{name: fmt.Sprintf("%s~%s%d", base.name, kind, i), data: data})
	}
	for _, base := range bases {
		d := base.data
		scale := 1
		if len(d) > 100<<10 {
			scale = 5 // fewer variants of the large files
		}
		for i := 0; i < 6/scale; i++ {
			add(base, "trunc", i, d[:rng.Intn(len(d))])
		}
		for i := 0; i < 10/scale; i++ {
			b := bytes.Clone(d)
			b[rng.Intn(len(b))] ^= byte(1 << rng.Intn(8))
			add(base, "flip", i, b)
		}
		for i := 0; i < 5/scale; i++ {
			b := bytes.Clone(d)
			at := rng.Intn(len(b) - 8)
			_, _ = rng.Read(b[at : at+8])
			add(base, "noise", i, b)
		}
		for i := 0; i < 5/scale; i++ {
			at := rng.Intn(len(d) - 64)
			n := 1 + rng.Intn(64)
			add(base, "cut", i, append(bytes.Clone(d[:at]), d[at+n:]...))
		}
		// Damage to the structure that sends the parser to its repair paths.
		add(base, "noxref", 0, bytes.ReplaceAll(d, []byte("xref"), []byte("xreF")))
		add(base, "notrailer", 0, bytes.ReplaceAll(d, []byte("trailer"), []byte("trailex")))
		if at := bytes.LastIndex(d, []byte("startxref")); at >= 0 {
			b := bytes.Clone(d)
			for j := at + len("startxref"); j < len(b); j++ {
				if b[j] >= '0' && b[j] <= '9' {
					b[j] = '9'
				}
			}
			add(base, "badstart", 0, b)
			add(base, "zerostart", 0, append(bytes.Clone(d[:at]), []byte("startxref\n0\n%%EOF\n")...))
		}
		add(base, "noeof", 0, bytes.ReplaceAll(d, []byte("startxref"), []byte("startxrex")))
		add(base, "nocatalog", 0, bytes.ReplaceAll(d, []byte("/Catalog"), []byte("/Katalog")))
		add(base, "nopages", 0, bytes.ReplaceAll(d, []byte("/Kids"), []byte("/Kidz")))
		add(base, "nolength", 0, bytes.ReplaceAll(d, []byte("/Length"), []byte("/Lengtx")))
	}
	return cases
}

// portDump is the canonical dump of one document. Keep it in step with
// rust/crates/pdf/src/differential.rs.
func portDump(data []byte) (out string) {
	defer func() {
		if r := recover(); r != nil {
			out = "parse: panic\n"
		}
	}()
	d, err := Parse(bytes.Clone(data))
	if err != nil {
		return "parse: " + portErrClass(err) + "\n"
	}
	var b strings.Builder
	fmt.Fprintf(&b, "parse: ok\npages: %d\ntrailer: %s\n", len(d.pages), portCanon(d.trailer))
	for i, pg := range d.pages {
		fmt.Fprintf(&b, "page %d: mb=%s cb=%s rot=%d res=%s dict=%s", i,
			portRect(pg.MediaBox), portRect(pg.CropBox), pg.Rotate, portCanon(pg.Resources), portCanon(pg.dict))
		content, err := pg.ContentBytes()
		if err != nil {
			fmt.Fprintf(&b, " content=%s\n", portErrClass(err))
		} else {
			fmt.Fprintf(&b, " content=ok:%d:%s\n", len(content), portHash(content))
		}
	}
	nums := make([]int, 0, len(d.xref))
	for num := range d.xref {
		nums = append(nums, num)
	}
	sort.Ints(nums)
	for _, num := range nums {
		obj := d.loadObject(num)
		fmt.Fprintf(&b, "obj %d: %s", num, portCanon(obj))
		if s, ok := obj.(*Stream); ok {
			decoded, imgF, err := d.DecodedStream(s)
			if err != nil {
				fmt.Fprintf(&b, " decoded=%s", portErrClass(err))
			} else {
				fmt.Fprintf(&b, " decoded=ok:%d:%s img=%s", len(decoded), portHash(decoded), hex.EncodeToString([]byte(imgF)))
			}
		}
		b.WriteByte('\n')
	}
	return b.String()
}

func portErrClass(err error) string {
	switch {
	case errors.Is(err, ErrEncryptedNeedsPassword):
		return "needs-password"
	case errors.Is(err, ErrEncrypted):
		return "encrypted"
	case errors.Is(err, filter.ErrTooLarge):
		return "filter-too-large"
	case errors.Is(err, filter.ErrUnsupported):
		return "filter-unsupported"
	case errors.Is(err, filter.ErrCCITT):
		return "filter-ccitt"
	default:
		return "error"
	}
}

func portHash(b []byte) string {
	sum := sha256.Sum256(b)
	return hex.EncodeToString(sum[:8])
}

func portRect(r Rectangle) string {
	return fmt.Sprintf("%016x,%016x,%016x,%016x",
		math.Float64bits(r.LLX), math.Float64bits(r.LLY), math.Float64bits(r.URX), math.Float64bits(r.URY))
}

func portCanon(o Object) string {
	switch v := o.(type) {
	case nil:
		return "nil"
	case Null:
		return "null"
	case Boolean:
		if v {
			return "true"
		}
		return "false"
	case Integer:
		return fmt.Sprintf("i:%d", int64(v))
	case Real:
		return fmt.Sprintf("r:%016x", math.Float64bits(float64(v)))
	case String:
		return "s:" + hex.EncodeToString([]byte(v))
	case Name:
		return "n:" + hex.EncodeToString([]byte(v))
	case Reference:
		return fmt.Sprintf("R:%d:%d", v.Number, v.Generation)
	case Array:
		parts := make([]string, len(v))
		for i, e := range v {
			parts[i] = portCanon(e)
		}
		return "[" + strings.Join(parts, " ") + "]"
	case Dict:
		if v == nil {
			return "nil"
		}
		keys := make([]string, 0, len(v))
		for k := range v {
			keys = append(keys, string(k))
		}
		sort.Strings(keys)
		parts := make([]string, len(keys))
		for i, k := range keys {
			parts[i] = hex.EncodeToString([]byte(k)) + "=" + portCanon(v[Name(k)])
		}
		return "<<" + strings.Join(parts, " ") + ">>"
	case *Stream:
		return fmt.Sprintf("stream(%s,%d,%s)", portCanon(v.Dict), len(v.Raw), portHash(v.Raw))
	default:
		return fmt.Sprintf("?%T", o)
	}
}
