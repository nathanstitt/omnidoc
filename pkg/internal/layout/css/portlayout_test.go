package css

// Differential cases for the Rust port of the CSS layout engine
// (rust/crates/layout-css): the items of the one-page layout of the
// documents of TestRecordBoxTrees, at a viewport of 800 points. It runs
// only when OMNIDOC_RECORD_DIR is set:
//
//	OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/internal/layout/css -run TestRecordLayouts

import (
	"bufio"
	"context"
	"encoding/binary"
	"image/color"
	"os"
	"path/filepath"
	"testing"

	gcss "github.com/nathanstitt/omnidoc/pkg/internal/css"
	"github.com/nathanstitt/omnidoc/pkg/internal/html"
	"github.com/nathanstitt/omnidoc/pkg/internal/layout"
	layoutfont "github.com/nathanstitt/omnidoc/pkg/internal/layout/font"
	"github.com/nathanstitt/omnidoc/pkg/resource"
)

// portItemNumbers gives an item as numbers, which the Rust port compares
// with a tolerance.
func portItemNumbers(it *layout.Item) []float64 {
	var n []float64
	b := func(v bool) float64 {
		if v {
			return 1
		}
		return 0
	}
	col := func(c color.RGBA) { n = append(n, float64(c.R), float64(c.G), float64(c.B), float64(c.A)) }
	radii := func(r layout.CornerRadii) {
		n = append(n, r.TL[0], r.TL[1], r.TR[0], r.TR[1], r.BR[0], r.BR[1], r.BL[0], r.BL[1])
	}
	rule := func(r *layout.RuleItem) {
		n = append(n, r.XPt, r.YPt, r.WPt, r.HPt)
		col(r.Color)
		radii(r.Radii)
	}
	switch it.Kind {
	case layout.GlyphKind:
		g := &it.Glyph
		n = append(n, g.XPt, g.YPt, g.SizePt, g.Rotate)
		col(g.Color)
		n = append(n, float64(g.GID), b(g.Outline != nil), b(g.Face != nil), float64(len(g.Runes)))
		for _, r := range g.Runes {
			n = append(n, float64(r))
		}
	case layout.RuleKind, layout.BackgroundKind, layout.ClipPushKind:
		rule(&it.Rule)
	case layout.BorderKind:
		bd := &it.Border
		n = append(n, bd.XPt, bd.YPt, bd.WPt, bd.HPt)
		col(bd.Color)
		n = append(n, float64(bd.Style), float64(bd.Side), b(bd.Ring != nil))
		if r := bd.Ring; r != nil {
			radii(r.Outer)
			radii(r.Inner)
			n = append(n, r.Top, r.Right, r.Bottom, r.Left)
		}
	case layout.ImageKind:
		im := &it.Image
		bounds := im.Img.Bounds()
		n = append(n, im.XPt, im.YPt, im.WPt, im.HPt, float64(im.Fit), im.PosX, im.PosY, float64(bounds.Dx()), float64(bounds.Dy()))
	case layout.BackgroundImageKind:
		bg := &it.BgImage
		n = append(n, b(bg.Img != nil), b(bg.Scene != nil), bg.SceneW, bg.SceneH, bg.IntrinsicW, bg.IntrinsicH,
			bg.OriginX, bg.OriginY, bg.OriginW, bg.OriginH, bg.ClipX, bg.ClipY, bg.ClipW, bg.ClipH,
			float64(bg.SizeKind), bg.SizeW, bg.SizeH, bg.PosXFrac, bg.PosYFrac, bg.PosXPx, bg.PosYPx,
			b(bg.PosXIsPct), b(bg.PosYIsPct), b(bg.RepeatX), b(bg.RepeatY), b(bg.Gradient != nil))
		if g := bg.Gradient; g != nil {
			n = append(n, float64(g.Kind), g.X0, g.Y0, g.X1, g.Y1, g.CX, g.CY, g.RX, g.RY, b(g.Repeating), float64(len(g.Stops)))
			for _, s := range g.Stops {
				n = append(n, s.Pos)
				col(s.Color)
			}
		}
	case layout.VectorKind:
		v := &it.Vector
		n = append(n, v.XPt, v.YPt, v.WPt, v.HPt, b(v.Scene != nil))
	case layout.TransformPushKind:
		m := it.Transform
		n = append(n, m.A, m.B, m.C, m.D, m.E, m.F)
	case layout.FilterPushKind:
		f := &it.Filter
		n = append(n, f.XPt, f.YPt, f.WPt, f.HPt, float64(len(f.Funcs)))
		for _, c := range f.ShadowColors {
			col(c)
		}
	case layout.ShadowKind:
		s := &it.Shadow
		n = append(n, s.XPt, s.YPt, s.WPt, s.HPt, s.OffsetX, s.OffsetY, s.Blur, s.Spread, b(s.Inset))
		col(s.Color)
	}
	return n
}

func TestRecordLayouts(t *testing.T) {
	dir := os.Getenv("OMNIDOC_RECORD_DIR")
	if dir == "" {
		t.Skip("set OMNIDOC_RECORD_DIR to record layouts for the Rust port")
	}
	out, err := os.Create(filepath.Join(dir, "layout-cases.bin"))
	if err != nil {
		t.Fatal(err)
	}
	defer out.Close()
	w := bufio.NewWriterSize(out, 1<<20)
	put := func(v any) { _ = binary.Write(w, binary.LittleEndian, v) }
	str := func(s string) {
		put(uint32(len(s)))
		_, _ = w.WriteString(s)
	}
	_, _ = w.WriteString("OLYV1\x00")

	showcaseDir := filepath.Join("..", "..", "..", "..", "testdata", "htmldoc")
	showcase, err := os.ReadFile(filepath.Join(showcaseDir, "index.html"))
	if err != nil {
		t.Fatal(err)
	}
	docs := append([]string{string(showcase)}, portHTMLLiterals(t)...)
	faces := layoutfont.NewFaceCache()
	put(uint32(len(docs)))
	items := 0
	for i, src := range docs {
		str(src)
		var loader resource.ResourceLoader
		if i == 0 {
			loader = resource.DirLoader{Base: showcaseDir}
		}
		put(i == 0)
		doc, err := html.Parse([]byte(src))
		put(err == nil)
		if err != nil {
			continue
		}
		root, _, _, _, err := BuildWithFontsPagesRunningMedia(context.Background(), doc, loader, gcss.MediaScreen, nil)
		if err != nil {
			t.Fatalf("document %d: %v", i, err)
		}
		logs := 0
		e := New(faces, loader, func(string, ...any) { logs++ })
		e.SetAuthorSheets(doc.AuthorSheets)
		pages, err := e.Layout(context.Background(), root, 800)
		if err != nil {
			t.Fatalf("document %d: %v", i, err)
		}
		page := &pages.Pages[0]
		put([2]float64{page.WidthPt, page.HeightPt})
		c := pages.CanvasBackground
		put([4]uint8{c.R, c.G, c.B, c.A})
		put(uint32(logs))
		put(uint32(len(page.Items)))
		for k := range page.Items {
			it := &page.Items[k]
			n := portItemNumbers(it)
			put(uint8(it.Kind))
			put(uint32(len(n)))
			put(n)
			items++
		}
	}
	if err := w.Flush(); err != nil {
		t.Fatal(err)
	}
	t.Logf("recorded %d documents, %d items", len(docs), items)
}
