package omnidoc

// Content-interpreter recorder for the Rust port (rust/crates/content).
//
// TestRecordContentOps runs the content interpreter on fixture pages, and on
// synthetic content streams, with resources that give fonts, forms and
// ExtGState values only (no images, shadings or soft masks: those need the
// PDF half of the raster package, which is a later leaf). The Device calls
// go to .odr files; the Rust test `interp` runs the Rust interpreter with
// the same resources and compares the op streams.
//
//	OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/omnidoc -run TestRecordContentOps
//
// It writes <dir>/content/<name>.pdf, .content, .odr and manifest.tsv.

import (
	"bufio"
	"fmt"
	"image"
	"image/color"
	"math"
	"os"
	"path/filepath"
	"sort"
	"strings"
	"testing"

	"github.com/nathanstitt/omnidoc/pkg/internal/content"
	"github.com/nathanstitt/omnidoc/pkg/internal/font"
	"github.com/nathanstitt/omnidoc/pkg/internal/raster"
	"github.com/nathanstitt/omnidoc/pkg/internal/render"
	"github.com/nathanstitt/omnidoc/pkg/pdf"
	"github.com/nathanstitt/omnidoc/testdata/gen"
)

// portRes is the Resources of the recorder. Keep it in step with
// rust/crates/content/tests/interp.rs.
type portRes struct {
	doc   *pdf.Document
	dict  pdf.Dict
	fonts map[string]content.GlyphSource
}

func (r *portRes) Font(name string) content.GlyphSource {
	if src, ok := r.fonts[name]; ok {
		return src
	}
	var src content.GlyphSource
	if d := r.doc.GetDict(r.doc.GetDict(r.dict["Font"])[pdf.Name(name)]); d != nil {
		if s, err := font.New(r.doc, d, nil, nil); err == nil {
			src = s
		}
	}
	if r.fonts == nil {
		r.fonts = map[string]content.GlyphSource{}
	}
	r.fonts[name] = src
	return src
}

func (r *portRes) Image(string, render.FillColor) (image.Image, bool) { return nil, false }

func (r *portRes) InlineImage(pdf.Dict, []byte, render.FillColor) (image.Image, bool) {
	return nil, false
}

func (r *portRes) numbers(o pdf.Object, n int) ([]float64, bool) {
	arr := r.doc.GetArray(o)
	if len(arr) != n {
		return nil, false
	}
	out := make([]float64, n)
	for i, e := range arr {
		v, ok := pdf.Number(r.doc.Resolve(e))
		if !ok {
			return nil, false
		}
		out[i] = v
	}
	return out, true
}

func (r *portRes) Form(name string) ([]byte, content.Resources, render.Matrix, *[4]float64, bool, bool) {
	s := r.doc.GetStream(r.doc.GetDict(r.dict["XObject"])[pdf.Name(name)])
	if s == nil {
		return nil, nil, render.Matrix{}, nil, false, false
	}
	if sub, _ := r.doc.GetName(s.Dict["Subtype"]); sub != "Form" {
		return nil, nil, render.Matrix{}, nil, false, false
	}
	data, _, err := r.doc.DecodedStream(s)
	if err != nil {
		return nil, nil, render.Matrix{}, nil, false, false
	}
	m := render.Identity
	if v, ok := r.numbers(s.Dict["Matrix"], 6); ok {
		m = render.Matrix{A: v[0], B: v[1], C: v[2], D: v[3], E: v[4], F: v[5]}
	}
	var bbox *[4]float64
	if v, ok := r.numbers(s.Dict["BBox"], 4); ok {
		bbox = &[4]float64{v[0], v[1], v[2], v[3]}
	}
	var res content.Resources = r
	if d := r.doc.GetDict(s.Dict["Resources"]); d != nil {
		res = &portRes{doc: r.doc, dict: d}
	}
	_, isGroup := s.Dict["Group"]
	return data, res, m, bbox, isGroup, true
}

func (r *portRes) Shading(string) (render.Shader, bool) { return nil, false }

func (r *portRes) Pattern(string) (render.Shader, render.Matrix, bool) {
	return nil, render.Matrix{}, false
}

func (r *portRes) ColorSpace(string) (*content.TintTransform, bool) { return nil, false }

func (r *portRes) ExtGState(name string) (content.ExtGStateParams, bool) {
	d := r.doc.GetDict(r.doc.GetDict(r.dict["ExtGState"])[pdf.Name(name)])
	if d == nil {
		return content.ExtGStateParams{}, false
	}
	var p content.ExtGStateParams
	if v, ok := pdf.Number(r.doc.Resolve(d["ca"])); ok {
		p.FillAlpha, p.HasFillAlpha = v, true
	}
	if v, ok := pdf.Number(r.doc.Resolve(d["CA"])); ok {
		p.StrokeAlpha, p.HasStrokeAlpha = v, true
	}
	if n, ok := r.doc.GetName(d["BM"]); ok {
		p.BlendMode, p.HasBlendMode = string(n), true
	}
	return p, true
}

// portContentStreams are synthetic content streams. Each runs with the
// resources of the first page of the core "text" fixture (one font, /F1).
var portContentStreams = map[string]string{
	"paths":      "10 10 m 100 10 l 100 100 l h S 0.5 w 20 20 80 40 re f 1 0 0 rg 30 30 m 40 80 60 80 70 30 c 90 30 100 60 v 110 20 120 20 y B* 5 5 m 6 6 l b 200 200 50 50 re B 300 300 20 20 re b* 400 400 m 410 410 l s 9 9 9 9 re F 1 1 1 1 re f* 2 2 2 2 re n",
	"clip":       "q 50 50 200 200 re W n 0 0 1 rg 0 0 400 400 re f Q q 60 60 m 300 60 l 180 300 l h W* n 0 1 0 rg 0 0 400 400 re f Q W n 5 5 5 5 re W f",
	"state":      "q 2 0 0 2 10 10 cm 3 w 1 J 2 j 4 M [3 2] 1 d 0 0 m 50 50 l S q 0 J 0 j [] 0 d 0.25 G 10 0 m 60 50 l S Q 20 0 m 70 50 l S Q Q Q 7 J 9 j -1 w 0 0 m 5 5 l S 0 w 0 0 m 9 9 l S [1 (x) 2] 3 d 0 0 m 9 0 l S d 0 0 m 1 1 l S 1 2 3 cm 0 0 m 1 1 l S",
	"color":      "0.5 g 0 0 10 10 re f 0.2 0.4 0.6 rg 10 0 10 10 re f 0.1 0.2 0.3 0.4 k 20 0 10 10 re f 0.9 G 1 0 0 RG 0 1 0 0 K 0 0 m 30 30 l S /DeviceRGB cs 1 0.5 0 sc 30 0 10 10 re f /DeviceCMYK CS 0 0 0 1 SCN 0 0 m 5 9 l S /DeviceGray cs 0.3 scn 40 0 9 9 re f /Foo cs 0.7 sc 0 0 1 1 re f 0.1 0.2 0.3 scn 0 0 1 1 re f 1 0 0 0 scn 0 0 1 1 re f /Pattern cs /P1 scn 0 0 2 2 re f 2 g 0 0 1 1 re f -1 g 0 0 1 1 re f rg 0 0 1 1 re f 1 rg 0 0 1 1 re f",
	"text":       "BT /F1 12 Tf 72 700 Td (Hello, World) Tj 0 -14 Td [(A) -250 (B) 120.5 (C)] TJ T* (next) Tj 14 TL T* (line) ' 2 1 (quote) \" ET BT /F1 24 Tf 1 0 0 1 100 500 Tm 50 Tz (narrow) Tj 100 Tz 5 Ts (rise) Tj 0 Ts 2 Tc 3 Tw (a b c) Tj ET",
	"textmodes":  "BT /F1 20 Tf 0.5 w 1 0 0 RG 0 0 1 rg 50 600 Td 0 Tr (m0) Tj 1 Tr (m1) Tj 2 Tr (m2) Tj 3 Tr (m3) Tj 4 Tr (m4) Tj 5 Tr (m5) Tj 6 Tr (m6) Tj 7 Tr (m7) Tj 8 Tr (m8) Tj -1 Tr (neg) Tj [2 1] 0 d 1 Tr (dash) Tj ET",
	"textmatrix": "BT /F1 10 Tf 0.866 0.5 -0.5 0.866 200 300 Tm (rotated) Tj 10 20 TD (td) Tj T* (after) Tj ET q 2 0 0 0.5 0 0 cm BT /F1 10 Tf 10 100 Td (scaled ctm) Tj ET Q BT /F1 0 Tf (zero size) Tj /F1 -8 Tf 100 100 Td (negative) Tj ET",
	"nofont":     "BT /Nope 12 Tf 10 10 Td (abc) Tj (def) Tj ET BT 10 20 Td (no Tf at all) Tj /F1 Tf (no size) Tj 12 Tf (no name) Tj ET BT /F1 12 Tf 10 400 Td (ok) Tj ET",
	"xobject":    "/Nope Do /F1 Do Do 1 0 0 1 5 5 cm /X Do /GS1 gs /Nope gs gs /Nope sh sh",
	"malformed":  "m l c 1 l 1 2 3 4 5 c re 1 2 re f (str) m 5 5 l S 1 2 3 4 5 6 7 8 9 m 5 5 l S /Name 3 w 0 0 m 9 9 l S [1 2 m 3 4 l S",
	"unknown":    "BX /a /b foo EX MP BDC EMC ri i 0 0 m 10 10 l S 1 i 0.5 0 0 m 20 0 l S",
	"inline":     "q 10 0 0 10 5 5 cm BI /W 1 /H 1 /BPC 8 /CS /G ID \x80 EI Q 0 0 m 9 9 l S BI /W 1 ID abc",
	"unbalanced": "Q Q 0 0 m 9 9 l S q q q 1 0 0 rg 0 0 5 5 re f",
	"operands":   "1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 22 23 24 25 26 27 28 29 30 31 32 33 34 35 36 37 38 39 40 41 42 43 44 45 46 47 48 49 50 51 52 53 54 55 56 57 58 59 60 61 62 63 64 65 66 67 68 69 70 m 5 5 l S << /A 1 >> [1 [2 3]] true null 3 w 0 0 m 1 1 l S",
	"numbers":    "+1 -.5 m 1. 2.50 l S 1e3 0 m 0 0 l S 99999999999 0 m 0 -99999999999 l S .5.5 w 0 0 m 1 1 l S",
	"empty":      "",
	"comment":    "% just a comment\n0 0 m % mid\n 5 5 l S",
}

func TestRecordContentOps(t *testing.T) {
	outDir := os.Getenv("OMNIDOC_RECORD_DIR")
	if outDir == "" {
		t.Skip("set OMNIDOC_RECORD_DIR to record content ops for the Rust port")
	}
	outDir = filepath.Join(outDir, "content")
	if err := os.MkdirAll(outDir, 0o755); err != nil {
		t.Fatal(err)
	}
	type input struct {
		name string
		data []byte
	}
	var inputs []input
	for _, f := range gen.Core {
		inputs = append(inputs, input{"core-" + f.Name, f.Bytes()})
	}
	inputs = append(inputs,
		input{"gen-form-bbox-clip", gen.FormBBoxClipPDF()},
		input{"gen-weighted-fonts", gen.WeightedFontsPDF()},
		input{"gen-type0-no-cmap", gen.EmbeddedType0NoCmapPDF()},
	)
	ext, _ := filepath.Glob(filepath.Join("..", "..", "testdata", "external", "pdf", "*.pdf"))
	for _, p := range ext {
		data, err := os.ReadFile(p)
		if err != nil {
			t.Fatal(err)
		}
		inputs = append(inputs, input{"ext-" + strings.TrimSuffix(filepath.Base(p), ".pdf"), data})
	}

	var manifest []string
	record := func(name string, data []byte, page int, stream []byte) {
		doc, err := pdf.Parse(data)
		if err != nil {
			t.Fatalf("%s: %v", name, err)
		}
		pg, err := doc.Page(page)
		if err != nil {
			t.Fatalf("%s: %v", name, err)
		}
		if stream == nil {
			if stream, err = pg.ContentBytes(); err != nil {
				t.Logf("%s: content: %v", name, err)
				return
			}
		}
		const scale = 150.0 / 72
		wPt, hPt := pg.MediaBox.Width(), pg.MediaBox.Height()
		w, h := int(math.Ceil(wPt*scale)), int(math.Ceil(hPt*scale))
		if w <= 0 || h <= 0 || w > 8000 || h > 8000 {
			t.Logf("%s: page size %dx%d skipped", name, w, h)
			return
		}
		base := filepath.Join(outDir, name)
		f, err := os.Create(base + ".odr")
		if err != nil {
			t.Fatal(err)
		}
		defer f.Close()
		s := &recState{out: bufio.NewWriterSize(f, 1<<20), masks: map[*image.Alpha]int32{}}
		_, _ = s.out.WriteString("ODRV1\x00")
		s.u32(uint32(w))
		s.u32(uint32(h))
		s.rgba(color.RGBA{0xFF, 0xFF, 0xFF, 0xFF})
		dev := &recDevice{inner: raster.New(image.NewRGBA(image.Rect(0, 0, w, h))), s: s}
		baseM := render.Matrix{A: scale, D: -scale, F: hPt * scale}
		logs := 0
		it := content.New(doc, dev, &portRes{doc: doc, dict: pg.Resources}, baseM, content.Options{
			MaxOps: 5_000_000,
			Logf:   func(string, ...any) { logs++ },
		})
		if err := it.Run(stream); err != nil {
			t.Fatalf("%s: %v", name, err)
		}
		s.u8(opEnd)
		if err := s.out.Flush(); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(base+".pdf", data, 0o644); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(base+".content", stream, 0o644); err != nil {
			t.Fatal(err)
		}
		manifest = append(manifest, fmt.Sprintf("%s\t%d\t%d\t%d\t%d\t%d", name, page, w, h, s.ops, logs))
	}

	for _, in := range inputs {
		doc, err := pdf.Parse(in.data)
		if err != nil {
			t.Fatalf("%s: %v", in.name, err)
		}
		for i := 0; i < doc.PageCount() && i < 3; i++ {
			record(fmt.Sprintf("%s-p%d", in.name, i+1), in.data, i, nil)
		}
	}
	var textPDF []byte
	for _, f := range gen.Core {
		if f.Name == "text" {
			textPDF = f.Bytes()
		}
	}
	form := gen.FormBBoxClipPDF()
	for name, stream := range portContentStreams {
		record("syn-"+name, textPDF, 0, []byte(stream))
		// The same stream with the resources of a page that has a form.
		record("synform-"+name, form, 0, []byte(stream))
	}
	sort.Strings(manifest)
	if err := os.WriteFile(filepath.Join(outDir, "manifest.tsv"), []byte(strings.Join(manifest, "\n")+"\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	total := 0
	for _, line := range manifest {
		var n int
		_, _ = fmt.Sscanf(strings.Split(line, "\t")[4], "%d", &n)
		total += n
	}
	t.Logf("recorded %d content streams, %d ops", len(manifest), total)
}
