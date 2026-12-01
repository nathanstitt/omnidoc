package font

// Differential cases for the Rust port (rust/crates/font).
//
// TestRecordFontPrograms loads each fixture font program and writes what the
// glyph program layer gives for it: units per em, metrics, and for each glyph
// its name, advances and outline, and the glyph of a list of characters. The
// Rust port reads the same fonts with another library, and its test must give
// the same values. It is port scaffolding and runs only when
// OMNIDOC_RECORD_DIR is set:
//
//	OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/internal/font -run TestRecordFontPrograms

import (
	"bufio"
	"encoding/binary"
	"math"
	"os"
	"path/filepath"
	"sort"
	"testing"

	"github.com/benoitkugler/textlayout/fonts"
	"github.com/nathanstitt/omnidoc/pkg/internal/render"
	"github.com/nathanstitt/omnidoc/testdata/gen"
)

// portRunes are the characters whose glyph is recorded for each font.
func portRunes() []rune {
	var out []rune
	add := func(lo, hi rune) {
		for r := lo; r <= hi; r++ {
			out = append(out, r)
		}
	}
	add(0x20, 0x7E)
	add(0xA0, 0x17F)
	add(0x391, 0x3A9)
	add(0x410, 0x44F)
	add(0x5D0, 0x5EA)
	add(0x621, 0x64A)
	add(0x2010, 0x2030)
	out = append(out, 0x20AC, 0x2122, 0xFB01, 0xFB02, 0xFFFD, 0x1F600, 0x10FFFF, 0)
	return out
}

func TestRecordFontPrograms(t *testing.T) {
	dir := os.Getenv("OMNIDOC_RECORD_DIR")
	if dir == "" {
		t.Skip("set OMNIDOC_RECORD_DIR to record font programs for the Rust port")
	}
	type fixture struct {
		name string
		kind progKind
		data []byte
	}
	var fixtures []fixture
	std, _ := filepath.Glob(filepath.Join("standard", "fonts", "*.*"))
	web, _ := filepath.Glob(filepath.Join("..", "..", "..", "testdata", "gen", "fonts", "*.ttf"))
	for _, p := range append(std, web...) {
		var kind progKind
		switch filepath.Ext(p) {
		case ".pfb":
			kind = progType1
		case ".ttf", ".otf":
			kind = progTrueType
		default:
			continue
		}
		data, err := os.ReadFile(p)
		if err != nil {
			t.Fatal(err)
		}
		fixtures = append(fixtures, fixture{filepath.Base(p), kind, data})
	}
	fixtures = append(fixtures,
		fixture{"gen-Roboto.ttf", progTrueType, gen.RobotoTTF()},
		fixture{"gen-SourceSans.otf", progTrueType, gen.SourceSansOTF()},
		fixture{"gen-SourceSans.cff", progCFF, gen.SourceSansCFF()},
	)
	sort.Slice(fixtures, func(a, b int) bool { return fixtures[a].name < fixtures[b].name })

	f, err := os.Create(filepath.Join(dir, "font-programs.bin"))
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
	putF := func(v float64) { put(math.Float64bits(v)) }
	putBool := func(b bool) {
		if b {
			put(uint8(1))
		} else {
			put(uint8(0))
		}
	}
	putPath := func(p *render.Path) {
		if p == nil {
			put(uint32(0))
			return
		}
		put(uint32(len(p.Segments)))
		for _, s := range p.Segments {
			put(uint8(s.Kind))
			switch s.Kind {
			case render.MoveTo, render.LineTo:
				putF(s.P0.X)
				putF(s.P0.Y)
			case render.CubeTo:
				for _, pt := range [3]render.Point{s.P0, s.P1, s.P2} {
					putF(pt.X)
					putF(pt.Y)
				}
			case render.Close:
			}
		}
	}

	_, _ = w.WriteString("OFPV1\x00")
	put(uint32(len(fixtures)))
	runes := portRunes()
	for _, fx := range fixtures {
		putBytes([]byte(fx.name))
		put(uint8(fx.kind))
		putBytes(fx.data)
		prog, err := parseProgram(fx.data, fx.kind)
		putBool(err == nil)
		if err != nil {
			t.Logf("%s: does not parse: %v", fx.name, err)
			continue
		}
		n := prog.numGlyphs()
		putF(prog.upm)
		put(uint32(n))
		asc, desc, gap := prog.metrics()
		putF(asc)
		putF(desc)
		putF(gap)
		vasc, vdesc, vgap, vok := prog.vMetrics()
		putBool(vok)
		putF(vasc)
		putF(vdesc)
		putF(vgap)
		outlines := 0
		for gid := 0; gid < n; gid++ {
			g := fonts.GID(gid)
			putBytes([]byte(prog.gp.glyphName(g)))
			adv, _ := prog.advanceEm(g)
			putF(adv)
			vadv, _ := prog.vAdvanceEm(g)
			putF(vadv)
			o := prog.outline(g)
			if o != nil {
				outlines++
			}
			putPath(o)
		}
		put(uint32(len(runes)))
		mapped := 0
		for _, r := range runes {
			gid, ok := prog.gidForRune(r)
			if ok {
				mapped++
			}
			put(uint32(r))
			putBool(ok)
			put(uint32(gid))
		}
		t.Logf("%s: kind %d, upm %v, %d glyphs (%d with an outline), %d of %d characters map",
			fx.name, fx.kind, prog.upm, n, outlines, mapped, len(runes))
	}
	if err := w.Flush(); err != nil {
		t.Fatal(err)
	}
}

// TestRecordDamagedFontPrograms records if the Go font library parses damaged
// variants of the fixture fonts (font-damaged.bin). The Rust port reads fonts
// with another library, so the two do not accept the same damaged fonts; the
// Rust test `damaged_programs` reports how often they agree.
func TestRecordDamagedFontPrograms(t *testing.T) {
	dir := os.Getenv("OMNIDOC_RECORD_DIR")
	if dir == "" {
		t.Skip("set OMNIDOC_RECORD_DIR to record damaged font programs for the Rust port")
	}
	type fixture struct {
		name string
		kind progKind
		data []byte
	}
	fixtures := []fixture{
		{"gen-Roboto.ttf", progTrueType, gen.RobotoTTF()},
		{"gen-SourceSans.otf", progTrueType, gen.SourceSansOTF()},
		{"gen-SourceSans.cff", progCFF, gen.SourceSansCFF()},
		{"gen-TeXGyreTermes.pfb", progType1, gen.TeXGyreTermesPFB()},
	}
	for _, name := range []string{"Inconsolata-Regular.ttf", "NotoSansHebrew-Regular.ttf"} {
		data, err := os.ReadFile(filepath.Join("standard", "fonts", name))
		if err != nil {
			t.Fatal(err)
		}
		fixtures = append(fixtures, fixture{name, progTrueType, data})
	}
	f, err := os.Create(filepath.Join(dir, "font-damaged.bin"))
	if err != nil {
		t.Fatal(err)
	}
	defer f.Close()
	w := bufio.NewWriterSize(f, 1<<20)
	put := func(v any) { _ = binary.Write(w, binary.LittleEndian, v) }
	_, _ = w.WriteString("OFDV1\x00")
	put(uint32(len(fixtures)))
	// A small deterministic generator, the same in the Rust test.
	state := uint64(20261201)
	next := func(n int) int {
		state = state*6364136223846793005 + 1442695040888963407
		return int((state >> 33) % uint64(n))
	}
	const variants = 150
	parsed := 0
	for _, fx := range fixtures {
		put(uint32(len(fx.name)))
		_, _ = w.WriteString(fx.name)
		put(uint8(fx.kind))
		put(uint32(len(fx.data)))
		_, _ = w.Write(fx.data)
		put(uint32(variants))
		for i := 0; i < variants; i++ {
			data := append([]byte(nil), fx.data...)
			// A third of the variants damage the first 512 bytes, where the
			// headers and the table directory are.
			at := next(len(data))
			if i%3 == 0 {
				at = next(min(512, len(data)))
			}
			switch i % 5 {
			case 0:
				data = data[:at]
			case 1, 2:
				data[at] ^= byte(1 << next(8))
			default:
				for k := 0; k < 4 && at+k < len(data); k++ {
					data[at+k] = byte(next(256))
				}
			}
			ok := func() (ok bool) {
				defer func() {
					if recover() != nil {
						ok = false
					}
				}()
				_, err := parseProgram(data, fx.kind)
				return err == nil
			}()
			if ok {
				parsed++
				put(uint8(1))
			} else {
				put(uint8(0))
			}
		}
	}
	if err := w.Flush(); err != nil {
		t.Fatal(err)
	}
	t.Logf("recorded %d fonts x %d damaged variants; Go parses %d", len(fixtures), variants, parsed)
}
