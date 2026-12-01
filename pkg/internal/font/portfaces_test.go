package font

// Differential cases for the Rust port of Face (rust/crates/font).
//
// TestRecordFaces loads faces three ways (LoadSFNT on the fixture fonts and on
// damaged WOFF files, LoadStandard, LoadScriptFallback) and writes what each
// face gives: the decoded program, metrics, the family name, the .notdef
// glyph, the glyph of a list of characters, the colour layers and the colour
// bitmaps. It is port scaffolding and runs only when OMNIDOC_RECORD_DIR is
// set:
//
//	OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/internal/font -run TestRecordFaces

import (
	"bufio"
	"bytes"
	"encoding/binary"
	"errors"
	"hash/fnv"
	"image/color"
	"math"
	"os"
	"path/filepath"
	"sort"
	"testing"

	"github.com/nathanstitt/omnidoc/pkg/internal/render"
)

type portWriter struct{ w *bufio.Writer }

func (p portWriter) put(v any) { _ = binary.Write(p.w, binary.LittleEndian, v) }
func (p portWriter) bytes(b []byte) {
	p.put(uint32(len(b)))
	_, _ = p.w.Write(b)
}
func (p portWriter) f(v float64) { p.put(math.Float64bits(v)) }
func (p portWriter) bool(b bool) {
	if b {
		p.put(uint8(1))
	} else {
		p.put(uint8(0))
	}
}
func (p portWriter) rgba(c color.RGBA) { _, _ = p.w.Write([]byte{c.R, c.G, c.B, c.A}) }
func (p portWriter) path(path *render.Path) {
	if path == nil {
		p.put(uint32(0))
		return
	}
	p.put(uint32(len(path.Segments)))
	for _, s := range path.Segments {
		p.put(uint8(s.Kind))
		switch s.Kind {
		case render.MoveTo, render.LineTo:
			p.f(s.P0.X)
			p.f(s.P0.Y)
		case render.CubeTo:
			for _, pt := range [3]render.Point{s.P0, s.P1, s.P2} {
				p.f(pt.X)
				p.f(pt.Y)
			}
		case render.Close:
		}
	}
}

func portHash(b []byte) uint64 {
	h := fnv.New64a()
	_, _ = h.Write(b)
	return h.Sum64()
}

// portBitmapSizes are the em sizes at which a colour bitmap is asked for.
var portBitmapSizes = [...]float64{16, 109, 300}

func (p portWriter) face(f *Face) {
	data, kind := f.ProgramBytes()
	p.put(uint8(kind))
	p.put(uint32(len(data)))
	p.put(portHash(data))
	p.f(f.UnitsPerEm())
	n := f.prog.numGlyphs()
	p.put(uint32(n))
	asc, desc, gap := f.Metrics()
	p.f(asc)
	p.f(desc)
	p.f(gap)
	vasc, vdesc, vgap, vok := f.VMetrics()
	p.bool(vok)
	p.f(vasc)
	p.f(vdesc)
	p.f(vgap)
	family, fok := f.FamilyName()
	p.bool(fok)
	p.bytes([]byte(family))
	_, isOT := f.OpenTypeFont()
	p.bool(isOT)
	p.bool(f.HasColorGlyphs())
	p.bool(f.HasColorBitmaps())
	o, adv := f.NotdefGlyph()
	p.path(o)
	p.f(adv)

	runes := append(portRunes(), '•', '●', '◦', '○', '▪', '◾', '■')
	p.put(uint32(len(runes)))
	for _, r := range runes {
		p.put(uint32(r))
		gid, ok := f.GID(r)
		p.bool(ok)
		p.put(gid)
		outline, gadv, gok := f.Glyph(r)
		p.bool(gok)
		p.f(gadv)
		p.path(outline)
		if ok {
			p.bytes([]byte(f.GlyphName(gid)))
			p.f(f.GlyphAdvance(gid))
			v, _ := f.GlyphVAdvance(gid)
			p.f(v)
		}
	}

	if f.HasColorGlyphs() {
		for gid := 0; gid < n; gid++ {
			layers, ok := f.ColorLayers(uint16(gid))
			p.bool(ok)
			p.put(uint32(len(layers)))
			for _, l := range layers {
				p.put(l.GID)
				p.rgba(l.Color)
				p.bool(l.Foreground)
				for _, v := range [...]float64{l.XX, l.YX, l.XY, l.YY, l.DX, l.DY} {
					p.f(v)
				}
				p.bool(l.Gradient != nil)
				if g := l.Gradient; g != nil {
					p.bool(g.Radial)
					for _, v := range [...]float64{g.X0, g.Y0, g.X1, g.Y1, g.X2, g.Y2, g.R0, g.R1} {
						p.f(v)
					}
					p.bytes([]byte(g.Extend))
					p.put(uint32(len(g.Stops)))
					for _, s := range g.Stops {
						p.f(s.Offset)
						p.rgba(s.Color)
					}
				}
			}
		}
	}
	if f.HasColorBitmaps() {
		for gid := 0; gid < n; gid++ {
			for _, size := range portBitmapSizes {
				bm, ok := f.ColorBitmapFor(uint16(gid), size)
				p.bool(ok)
				if !ok {
					continue
				}
				b := bm.Img.Bounds()
				p.put(uint32(b.Dx()))
				p.put(uint32(b.Dy()))
				p.f(bm.OriginX)
				p.f(bm.BearingY)
				p.f(bm.PPEM)
				p.bool(bm.HasBearing)
				pix := make([]byte, 0, b.Dx()*b.Dy()*4)
				for y := b.Min.Y; y < b.Max.Y; y++ {
					for x := b.Min.X; x < b.Max.X; x++ {
						c := color.NRGBAModel.Convert(bm.Img.At(x, y)).(color.NRGBA)
						pix = append(pix, c.R, c.G, c.B, c.A)
					}
				}
				p.put(portHash(pix))
			}
		}
	}
}

func TestRecordFaces(t *testing.T) {
	dir := os.Getenv("OMNIDOC_RECORD_DIR")
	if dir == "" {
		t.Skip("set OMNIDOC_RECORD_DIR to record faces for the Rust port")
	}
	type sfntCase struct {
		name string
		data []byte
	}
	var cases []sfntCase
	var paths []string
	for _, pattern := range []string{
		filepath.Join("..", "..", "..", "testdata", "fonts", "*.*"),
		filepath.Join("..", "..", "..", "testdata", "gen", "fonts", "*.*"),
		filepath.Join("standard", "fonts", "*.*"),
	} {
		m, _ := filepath.Glob(pattern)
		paths = append(paths, m...)
	}
	sort.Strings(paths)
	for _, path := range paths {
		switch filepath.Ext(path) {
		case ".ttf", ".otf", ".woff", ".woff2", ".pfb":
		default:
			continue
		}
		data, err := os.ReadFile(path)
		if err != nil {
			t.Fatal(err)
		}
		cases = append(cases, sfntCase{filepath.Base(path), data})
		// Damaged WOFF files: truncations, and single bytes changed at
		// positions spread over the file.
		if ext := filepath.Ext(path); ext == ".woff" || ext == ".woff2" {
			for i := 1; i <= 24; i++ {
				cases = append(cases, sfntCase{filepath.Base(path) + "#cut", data[:len(data)*i/25]})
			}
			for i := 0; i < 300; i++ {
				mut := append([]byte(nil), data...)
				pos := (i*7919 + 13) % len(mut)
				if i < 80 {
					pos = i // the header and the directory
				}
				mut[pos] ^= byte(1 << (i % 8))
				cases = append(cases, sfntCase{filepath.Base(path) + "#flip", mut})
			}
		}
	}
	cases = append(cases, sfntCase{"garbage", []byte("not a font at all")}, sfntCase{"short", []byte{0, 1}})

	out, err := os.Create(filepath.Join(dir, "font-faces.bin"))
	if err != nil {
		t.Fatal(err)
	}
	defer out.Close()
	p := portWriter{bufio.NewWriterSize(out, 1<<20)}
	_, _ = p.w.WriteString("OFFV1\x00")

	p.put(uint32(len(cases)))
	loaded := 0
	for _, c := range cases {
		p.bytes([]byte(c.name))
		p.bytes(c.data)
		// A damaged file can make the font library panic; that is "does not
		// load" for the recording.
		face, class := func() (f *Face, class uint8) {
			defer func() {
				if recover() != nil {
					f, class = nil, 4
				}
			}()
			f, err := LoadSFNT(c.data)
			switch {
			case err == nil:
				return f, 0
			case errors.Is(err, ErrInvalidWOFF):
				return nil, 1
			case errors.Is(err, ErrUnsupportedFontProgram):
				return nil, 2
			}
			return nil, 3
		}()
		// The dump goes to a buffer first: the Go font library can also panic
		// when a glyph of a damaged font is read (class 5).
		var dump bytes.Buffer
		if face != nil {
			func() {
				defer func() {
					if recover() != nil {
						class = 5
					}
				}()
				q := portWriter{bufio.NewWriter(&dump)}
				q.face(face)
				_ = q.w.Flush()
			}()
		}
		p.put(class)
		if class == 0 {
			loaded++
			_, _ = p.w.Write(dump.Bytes())
		}
	}

	families := []string{
		"Helvetica", "Arial", "Times New Roman", "Times-Roman", "Courier", "Courier New",
		"Calibri", "Cambria", "Symbol", "Wingdings", "ZapfDingbats", "NoSuchFont",
		"ABCDEF+Arial", "arial", "Georgia", "Verdana", "sans-serif", "serif", "monospace",
	}
	styles := [...]Style{{}, {Bold: true}, {Italic: true}, {Bold: true, Italic: true}}
	p.put(uint32(len(families) * len(styles)))
	for _, family := range families {
		for _, st := range styles {
			p.bytes([]byte(family))
			p.bool(st.Bold)
			p.bool(st.Italic)
			face, ok := LoadStandard(family, st)
			p.bool(ok)
			if ok {
				p.face(face)
			}
		}
	}
	fallbackRunes := []rune{'A', 0x5D0, 0x627, 0x4E2D, 0x3A9, 0x1F600}
	p.put(uint32(len(fallbackRunes) * len(styles)))
	for _, r := range fallbackRunes {
		for _, st := range styles {
			p.put(uint32(r))
			p.bool(st.Bold)
			p.bool(st.Italic)
			face, ok := LoadScriptFallback(r, st)
			p.bool(ok)
			if ok {
				p.face(face)
			}
		}
	}
	if err := p.w.Flush(); err != nil {
		t.Fatal(err)
	}
	t.Logf("recorded %d LoadSFNT cases (%d load), %d LoadStandard, %d LoadScriptFallback",
		len(cases), loaded, len(families)*len(styles), len(fallbackRunes)*len(styles))
}
