package font

// Differential cases for the PDF font types of the Rust port.
//
// TestRecordPDFFonts makes the glyph source of each font in the page
// resources of each fixture PDF, decodes two byte strings with it, and
// writes a summary of each glyph. The Rust test `pdf_fonts` must give the
// same values. It runs only when OMNIDOC_RECORD_DIR is set:
//
//	OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/internal/font -run TestRecordPDFFonts

import (
	"bufio"
	"encoding/binary"
	"errors"
	"hash/fnv"
	"math"
	"os"
	"path/filepath"
	"sort"
	"strings"
	"testing"

	"github.com/nathanstitt/omnidoc/pkg/internal/content"
	"github.com/nathanstitt/omnidoc/pkg/internal/render"
	"github.com/nathanstitt/omnidoc/pkg/pdf"
	"github.com/nathanstitt/omnidoc/testdata/gen"
)

// portStrings are the strings that each font decodes: each one-byte code,
// and a list of two-byte codes.
func portStrings() [][]byte {
	one := make([]byte, 256)
	for i := range one {
		one[i] = byte(i)
	}
	var two []byte
	add := func(lo, hi int) {
		for c := lo; c < hi; c++ {
			two = append(two, byte(c>>8), byte(c))
		}
	}
	add(0, 400)
	add(0x2000, 0x2020)
	add(0xFFF0, 0x10000)
	return [][]byte{one, two, {0x41}, {}}
}

func portFontErr(err error) uint8 {
	switch {
	case errors.Is(err, ErrUnsupportedFontType):
		return 1
	case errors.Is(err, ErrUnsupportedFontProgram):
		return 2
	case errors.Is(err, ErrUnsupportedCMap):
		return 3
	case errors.Is(err, ErrNoEmbeddedProgram):
		return 4
	default:
		return 5
	}
}

func TestRecordPDFFonts(t *testing.T) {
	dir := os.Getenv("OMNIDOC_RECORD_DIR")
	if dir == "" {
		t.Skip("set OMNIDOC_RECORD_DIR to record PDF fonts for the Rust port")
	}
	type input struct {
		name string
		data []byte
	}
	var inputs []input
	for _, f := range gen.Core {
		inputs = append(inputs, input{"core-" + f.Name, f.Bytes()})
	}
	for name, build := range map[string]func() []byte{
		"type0-no-cmap":    gen.EmbeddedType0NoCmapPDF,
		"weighted-fonts":   gen.WeightedFontsPDF,
		"separation-color": gen.SeparationColorPDF,
		"form-bbox-clip":   gen.FormBBoxClipPDF,
		"encrypted-aesv2":  gen.EncryptedAESV2PDF,
	} {
		inputs = append(inputs, input{"gen-" + name, build()})
	}
	ext, _ := filepath.Glob(filepath.Join("..", "..", "..", "testdata", "external", "pdf", "*.pdf"))
	for _, p := range ext {
		data, err := os.ReadFile(p)
		if err != nil {
			t.Fatal(err)
		}
		inputs = append(inputs, input{"ext-" + strings.TrimSuffix(filepath.Base(p), ".pdf"), data})
	}
	sort.Slice(inputs, func(a, b int) bool { return inputs[a].name < inputs[b].name })

	f, err := os.Create(filepath.Join(dir, "pdf-fonts.bin"))
	if err != nil {
		t.Fatal(err)
	}
	defer f.Close()
	w := bufio.NewWriterSize(f, 1<<20)
	put := func(v any) { _ = binary.Write(w, binary.LittleEndian, v) }
	putBytes := func(b []byte) {
		put(uint32(len(b)))
		_, _ = w.Write(b)
	}
	_, _ = w.WriteString("OPFV1\x00")
	put(uint32(len(inputs)))
	strs := portStrings()
	fonts, failed, glyphs := 0, 0, 0
	for _, in := range inputs {
		putBytes([]byte(in.name))
		putBytes(in.data)
		doc, err := pdf.Parse(in.data)
		if err != nil {
			t.Fatalf("%s: %v", in.name, err)
		}
		type entry struct {
			page int
			key  string
			dict pdf.Dict
		}
		var entries []entry
		for i := 0; i < doc.PageCount(); i++ {
			pg, _ := doc.Page(i)
			fd := doc.GetDict(pg.Resources["Font"])
			keys := make([]string, 0, len(fd))
			for k := range fd {
				keys = append(keys, string(k))
			}
			sort.Strings(keys)
			for _, k := range keys {
				if d := doc.GetDict(fd[pdf.Name(k)]); d != nil {
					entries = append(entries, entry{i, k, d})
				}
			}
		}
		put(uint32(len(entries)))
		for _, e := range entries {
			put(uint32(e.page))
			putBytes([]byte(e.key))
			src, err := New(doc, e.dict, nil, nil)
			fonts++
			if err != nil {
				failed++
				put(portFontErr(err))
				continue
			}
			put(uint8(0))
			for _, s := range strs {
				gs := src.DecodeString(s)
				put(uint32(len(gs)))
				for _, g := range gs {
					glyphs++
					putGlyphSummary(put, g)
				}
			}
		}
	}
	if err := w.Flush(); err != nil {
		t.Fatal(err)
	}
	t.Logf("recorded %d PDFs, %d fonts (%d with an error), %d glyphs", len(inputs), fonts, failed, glyphs)
}

// putGlyphSummary writes the fields of a glyph and a summary of its outline:
// the segment count, a hash of the segment kinds, and the sum of the
// coordinates.
func putGlyphSummary(put func(any), g content.Glyph) {
	put(uint32(g.Code))
	put(math.Float64bits(g.Width))
	put(uint32(g.Rune))
	if g.IsSpace {
		put(uint8(1))
	} else {
		put(uint8(0))
	}
	if g.Outline == nil {
		put(int32(-1))
		return
	}
	put(int32(len(g.Outline.Segments)))
	h := fnv.New32a()
	sum := 0.0
	for _, s := range g.Outline.Segments {
		_, _ = h.Write([]byte{byte(s.Kind)})
		switch s.Kind {
		case render.MoveTo, render.LineTo:
			sum += math.Abs(s.P0.X) + 2*math.Abs(s.P0.Y)
		case render.CubeTo:
			sum += math.Abs(s.P0.X) + 2*math.Abs(s.P0.Y) + 3*math.Abs(s.P1.X) + 4*math.Abs(s.P1.Y) + 5*math.Abs(s.P2.X) + 6*math.Abs(s.P2.Y)
		case render.Close:
		}
	}
	put(h.Sum32())
	put(math.Float64bits(sum))
}
