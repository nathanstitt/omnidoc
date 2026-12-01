package layout

// Differential cases for the Rust port (rust/crates/layout): the geometry
// functions of this package on generated inputs. It runs only when
// OMNIDOC_RECORD_DIR is set:
//
//	OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/internal/layout -run TestRecordLayoutCases

import (
	"bufio"
	"encoding/binary"
	"os"
	"path/filepath"
	"testing"

	"github.com/nathanstitt/omnidoc/pkg/internal/render"
)

func TestRecordLayoutCases(t *testing.T) {
	dir := os.Getenv("OMNIDOC_RECORD_DIR")
	if dir == "" {
		t.Skip("set OMNIDOC_RECORD_DIR to record layout cases for the Rust port")
	}
	out, err := os.Create(filepath.Join(dir, "layout-cases.bin"))
	if err != nil {
		t.Fatal(err)
	}
	defer out.Close()
	w := bufio.NewWriter(out)
	put := func(v any) { _ = binary.Write(w, binary.LittleEndian, v) }
	_, _ = w.WriteString("OLYV1\x00")

	// A small generator, so that the inputs are the same on each run. One
	// value in four is 0, and one in eight is negative.
	state := uint64(0x9E3779B97F4A7C15)
	next := func() float64 {
		state = state*6364136223846793005 + 1442695040888963407
		v := float64(state>>40) / float64(1<<24) * 120
		switch (state >> 33) & 7 {
		case 0, 1:
			return 0
		case 2:
			return -v
		}
		return v
	}
	radii := func() CornerRadii {
		return CornerRadii{
			TL: [2]float64{next(), next()}, TR: [2]float64{next(), next()},
			BR: [2]float64{next(), next()}, BL: [2]float64{next(), next()},
		}
	}
	putRadii := func(r CornerRadii) {
		put([8]float64{r.TL[0], r.TL[1], r.TR[0], r.TR[1], r.BR[0], r.BR[1], r.BL[0], r.BL[1]})
	}

	const n = 400
	put(uint32(n))
	for i := 0; i < n; i++ {
		r := radii()
		box := [4]float64{next(), next(), next(), next()}
		inset := [4]float64{next(), next(), next(), next()}
		putRadii(r)
		put(box)
		put(inset)
		put(r.Zero())
		putRadii(r.Correct(box[2], box[3]))
		putRadii(r.Inset(inset[0], inset[1], inset[2], inset[3]))
		// The rounded rectangle, through a transform of the points.
		var p render.Path
		AppendRoundedRect(&p, box[0], box[1], box[2], box[3], r.Correct(box[2], box[3]), func(x, y float64) (float64, float64) {
			return x*2 + 1, 500 - y
		})
		put(uint32(len(p.Segments)))
		for _, s := range p.Segments {
			put(uint8(s.Kind))
			put([6]float64{s.P0.X, s.P0.Y, s.P1.X, s.P1.Y, s.P2.X, s.P2.Y})
		}
		// The tile of a background image.
		bg := BackgroundImageItem{
			IntrinsicW: next(), IntrinsicH: next(), OriginW: next(), OriginH: next(),
			SizeKind: BgSizeKind(i % 4), SizeW: next(), SizeH: next(),
		}
		put([6]float64{bg.IntrinsicW, bg.IntrinsicH, bg.OriginW, bg.OriginH, bg.SizeW, bg.SizeH})
		tw, th := bg.TileSize()
		put([2]float64{tw, th})
		// A gradient with new end points.
		g := BackgroundGradient{Kind: GradientKind(i % 2), X0: next(), Y0: next(), X1: next(), Y1: next(), RX: next(), RY: next()}
		lo, hi := next()/100, next()/100
		put([8]float64{g.X0, g.Y0, g.X1, g.Y1, g.RX, g.RY, lo, hi})
		g.Reparameterize(lo, hi)
		put([6]float64{g.X0, g.Y0, g.X1, g.Y1, g.RX, g.RY})
	}
	if err := w.Flush(); err != nil {
		t.Fatal(err)
	}
}
