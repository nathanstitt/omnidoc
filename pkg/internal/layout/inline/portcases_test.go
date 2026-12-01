package inline

// Differential cases for the Rust port (rust/crates/inline): shaping, line
// breaking, visual order and truncation on a list of texts. It runs only
// when OMNIDOC_RECORD_DIR is set:
//
//	OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/internal/layout/inline -run TestRecordInline

import (
	"bufio"
	"encoding/binary"
	"hash/fnv"
	"image/color"
	"math"
	"os"
	"path/filepath"
	"testing"

	pkgfont "github.com/nathanstitt/omnidoc/pkg/internal/font"
	layoutfont "github.com/nathanstitt/omnidoc/pkg/internal/layout/font"
	"github.com/nathanstitt/omnidoc/pkg/internal/render"
)

var portTexts = []string{
	"Hello, world!",
	"The quick brown fox jumps over the lazy dog. Pack my box with five dozen liquor jugs.",
	"one  two   three\tfour\nfive",
	"a\tbb\tccc\tdddd\n\tindented",
	"averyveryverylongtokenwithoutanyspacesatall and more",
	"café naïve œuvre façade Ångström Łódź",
	"é ǟ combining marks",
	"non breaking space and soft­hyphen",
	"שלום עולם",
	"abc אבג def",
	"abc (אב) def",
	"12 אבג 34",
	"אב english גד",
	"مرحبا بالعالم",
	"Arabic العربية 123 text",
	"لا لأ لإ ligatures",
	"بِسْمِ اللَّهِ",
	"‮override‬ and ‏marks‎ ⁧isolate⁩",
	"emoji \U0001F600\U0001F1FA\U0001F1F8 ❤️ \U0001F468‍\U0001F469‍\U0001F467",
	"中文 CJK あい 가나",
	"Αβγ Жзи Greek and Cyrillic",
	"bullets • ◦ ▪ and … ellipsis — dash",
	"   leading and trailing   ",
	"",
	" ",
	"x",
	"line one\r\nline two",
	"tab\tat\tstops\tacross\ta\tlong\tline\tof\ttext",
	"word-break:break-all needs clusters éééééééé",
	"\u0000\u0007 control \u007f\u0085 characters \xef\xbb\xbf",
	"Mixed א a ב b ג c ד d runs",
	"(مرحبا) [abc] {א}",
}

type portGlyphWriter struct {
	w *bufio.Writer
}

func (p portGlyphWriter) put(v any) { _ = binary.Write(p.w, binary.LittleEndian, v) }

func (p portGlyphWriter) flag(b bool) {
	if b {
		p.put(uint8(1))
	} else {
		p.put(uint8(0))
	}
}

func portFaceID(f *pkgfont.Face) uint64 {
	if f == nil {
		return 0
	}
	data, _ := f.ProgramBytes()
	h := fnv.New64a()
	_, _ = h.Write(data)
	return h.Sum64()
}

func portPathSum(p *render.Path) (uint32, float64) {
	if p == nil {
		return 0, 0
	}
	sum := 0.0
	for _, s := range p.Segments {
		switch s.Kind {
		case render.MoveTo, render.LineTo:
			sum += s.P0.X + s.P0.Y
		case render.CubeTo:
			sum += s.P0.X + s.P0.Y + s.P1.X + s.P1.Y + s.P2.X + s.P2.Y
		}
	}
	return uint32(len(p.Segments)), sum
}

func (p portGlyphWriter) glyphs(gs []Glyph) {
	p.put(uint32(len(gs)))
	for i := range gs {
		g := &gs[i]
		p.flag(g.Space)
		p.flag(g.Break)
		p.flag(g.Atomic != nil)
		p.flag(g.NoWrap)
		p.flag(g.Underline)
		p.flag(g.Strike)
		p.flag(g.InlineBox != nil)
		p.put(uint8(g.Edge))
		p.put(uint8(g.WordBreak))
		p.put([4]uint8{g.Color.R, g.Color.G, g.Color.B, g.Color.A})
		p.put([7]float64{g.Advance, g.SizePt, g.AscentPt, g.DescentPt, g.LineGapPt, g.BaselineShiftPt, g.XShiftPt})
		p.put(uint32(g.BidiRune))
		p.put(portFaceID(g.Face))
		p.put(g.GID)
		p.put(uint32(len(g.Runes)))
		for _, r := range g.Runes {
			p.put(uint32(r))
		}
		n, sum := portPathSum(g.Outline)
		p.put(n)
		p.put(sum)
	}
}

func (p portGlyphWriter) line(l Line) {
	p.glyphs(l.Glyphs)
	p.put([6]float64{l.WidthPt, l.AscentPt, l.DescentPt, l.AtomAscentPt, l.AtomDescentPt, l.LineGapPt})
}

func TestRecordInline(t *testing.T) {
	dir := os.Getenv("OMNIDOC_RECORD_DIR")
	if dir == "" {
		t.Skip("set OMNIDOC_RECORD_DIR to record inline cases for the Rust port")
	}
	out, err := os.Create(filepath.Join(dir, "inline-cases.bin"))
	if err != nil {
		t.Fatal(err)
	}
	defer out.Close()
	p := portGlyphWriter{bufio.NewWriterSize(out, 1<<20)}
	_, _ = p.w.WriteString("OINV1\x00")
	str := func(s string) {
		p.put(uint32(len(s)))
		_, _ = p.w.WriteString(s)
	}

	families := []string{"Arial", "Times New Roman, serif", "Courier New", "Nonesuch Family"}
	spaces := []string{"normal", "pre", "pre-wrap", "nowrap", "pre-line"}
	faces := layoutfont.NewFaceCache()
	box := &InlineBoxStyle{Background: color.RGBA{1, 2, 3, 255}, BorderColor: color.RGBA{0, 0, 0, 255}, BorderWidthPt: 1, PaddingLeftPt: 2, PaddingRightPt: 3}
	atom := &AtomicItem{WidthPt: 30, HeightPt: 20, MarginLeftPt: 2, BaselinePt: 15}

	var cases, glyphCount int
	put := p.put
	put(uint32(len(portTexts) * len(families) * 2))
	for ti, text := range portTexts {
		for fi, family := range families {
			for variant := 0; variant < 2; variant++ {
				k := ti*7 + fi*3 + variant
				ws := spaces[k%len(spaces)]
				wb := WordBreakMode(k % 5)
				size := []float64{12, 17.5, 9}[k%3]
				bold, italic := k%4 == 1, k%4 == 2
				letter, word := []float64{0, 1.5, -0.5}[k%3], []float64{0, 2}[k%2]
				col := color.RGBA{uint8(k), 0, 0, uint8(255 * (k % 2))}
				// The case as the Rust test builds it.
				str(text)
				str(family)
				str(ws)
				put(uint8(wb))
				put([3]float64{size, letter, word})
				p.flag(bold)
				p.flag(italic)
				put([4]uint8{col.R, col.G, col.B, col.A})
				put(uint8(variant))

				half := len([]rune(text)) / 2
				runes := []rune(text)
				main := Run{Text: text, Family: family, Bold: bold, Italic: italic, SizePt: size, Color: col,
					WhiteSpace: ws, WordBreak: wb, LetterSpacingPt: letter, WordSpacingPt: word, Underline: k%2 == 0, Strike: k%3 == 0}
				runs := []Run{main}
				if variant == 1 {
					// Two text runs in an inline box, a hard break and an atomic box.
					a, b := main, main
					a.Text, b.Text = string(runes[:half]), string(runes[half:])
					a.InlineBox, b.InlineBox = box, box
					b.Family, b.BaselineShiftPt = "Times New Roman", 3
					lead := Run{Family: family, SizePt: size, InlineBox: box, InlineBoxEdge: EdgeLead}
					trail := Run{Family: family, SizePt: size, InlineBox: box, InlineBoxEdge: EdgeTrail}
					runs = []Run{lead, a, {Atomic: atom}, b, trail, {Break: true}, main}
				}
				logs := 0
				glyphs := Shape(faces, runs, func(string, ...any) { logs++ })
				cases++
				glyphCount += len(glyphs)
				p.glyphs(glyphs)
				put(uint32(logs))

				// Lines.
				lines := Break(append([]Glyph(nil), glyphs...), 90, 60)
				put(uint32(len(lines)))
				for _, l := range lines {
					p.line(l)
					put(uint32(CountSpaces(l.Glyphs)))
				}
				rest := glyphs
				var counts []uint32
				for len(rest) > 0 && len(counts) < 1000 {
					var line []Glyph
					line, rest = BreakNextWrap(rest, 70, k%2 == 0)
					counts = append(counts, uint32(len(line)))
				}
				put(uint32(len(counts)))
				put(counts)

				// The whole text as one line: visual order for each direction.
				for _, dir := range []ParagraphDirection{DirLTR, DirRTL} {
					p.line(MakeVisualLine(append([]Glyph(nil), glyphs...), dir))
				}
				// Cluster starts, and the rotation in vertical text.
				for i := range glyphs {
					p.flag(clusterStart(glyphs, i))
					rad, sideways := GlyphRotation([]string{"mixed", "upright", "sideways"}[i%3], glyphs[i].Runes)
					put(rad)
					p.flag(sideways)
					put(VerticalAdvancePt(&glyphs[i]))
				}
				// Truncation with an ellipsis.
				ell, ok := ShapeEllipsis(faces, family, pkgfont.Style{Bold: bold, Italic: italic}, size, Color{9, 9, 9, 255})
				p.flag(ok)
				if ok {
					p.glyphs([]Glyph{ell})
					for _, width := range []float64{0, 40, 1e6} {
						cut, changed := TruncateWithEllipsis(glyphs, width, ell)
						p.flag(changed)
						p.glyphs(cut)
					}
					cut, _ := AppendEllipsis(glyphs, 55, ell)
					p.glyphs(cut)
				}
				pl := Place(Align(k%4), 10, 200, VisibleWidth(glyphs), CountSpaces(glyphs), k%3 == 0)
				put([2]float64{pl.StartX, pl.ExtraPerSpace})
			}
		}
	}
	if math.IsNaN(0) {
		t.Fatal("unreachable")
	}
	if err := p.w.Flush(); err != nil {
		t.Fatal(err)
	}
	t.Logf("recorded %d cases, %d glyphs", cases, glyphCount)
}
