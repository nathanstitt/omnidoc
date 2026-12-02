package svg

// Differential cases for the Rust port (rust/crates/svg): numbers, lengths,
// angles, transforms, viewBox matrices, path data and shape outlines. The
// inputs are the attribute values of the resvg test files, and edge cases.
//
//	OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/internal/svg -run TestRecordGeometry

import (
	"bufio"
	"bytes"
	"encoding/binary"
	"encoding/xml"
	"io/fs"
	"math"
	"os"
	"path/filepath"
	"sort"
	"strings"
	"testing"

	"github.com/nathanstitt/omnidoc/pkg/internal/render"
)

type portGeomWriter struct {
	w     *bufio.Writer
	cases int
}

func (p *portGeomWriter) put(v any) { _ = binary.Write(p.w, binary.LittleEndian, v) }

func (p *portGeomWriter) str(s string) {
	p.put(uint32(len(s)))
	_, _ = p.w.WriteString(s)
}

func (p *portGeomWriter) op(code uint8) {
	p.cases++
	p.put(code)
}

func (p *portGeomWriter) path(path *render.Path) {
	if path == nil {
		p.put(int32(-1))
		return
	}
	p.put(int32(len(path.Segments)))
	for _, seg := range path.Segments {
		k := uint8(seg.Kind)
		if seg.Continuation {
			k |= 0x80
		}
		p.put(k)
		switch seg.Kind {
		case render.MoveTo, render.LineTo:
			p.put([2]float64{seg.P0.X, seg.P0.Y})
		case render.CubeTo:
			p.put([6]float64{seg.P0.X, seg.P0.Y, seg.P1.X, seg.P1.Y, seg.P2.X, seg.P2.Y})
		case render.Close:
		}
	}
}

func (p *portGeomWriter) matrix(m render.Matrix) {
	p.put([6]float64{m.A, m.B, m.C, m.D, m.E, m.F})
}

// portSet is a set of strings in the order of the first use.
type portSet struct {
	seen map[string]bool
	list []string
}

func (s *portSet) add(v string) {
	if s.seen == nil {
		s.seen = map[string]bool{}
	}
	if !s.seen[v] && len(v) <= 20000 {
		s.seen[v] = true
		s.list = append(s.list, v)
	}
}

func TestRecordGeometry(t *testing.T) {
	dir := os.Getenv("OMNIDOC_RECORD_DIR")
	if dir == "" {
		t.Skip("set OMNIDOC_RECORD_DIR to record geometry cases for the Rust port")
	}
	out, err := os.Create(filepath.Join(dir, "svg-geometry-cases.bin"))
	if err != nil {
		t.Fatal(err)
	}
	defer out.Close()
	p := &portGeomWriter{w: bufio.NewWriterSize(out, 1<<20)}
	_, _ = p.w.WriteString("OSGV1\x00")

	// The attribute values of the corpus, by what they are.
	var numbers, lengths, angles, transforms, viewBoxes, paths portSet
	type shape struct {
		name  string
		attrs map[string]string
	}
	var shapes []shape
	shapeNames := map[string]bool{"rect": true, "circle": true, "ellipse": true, "line": true, "polyline": true, "polygon": true, "path": true}
	root := filepath.Join("..", "..", "..", "testdata", "svg", "resvg")
	var files []string
	_ = filepath.WalkDir(root, func(path string, d fs.DirEntry, err error) error {
		if err == nil && !d.IsDir() && strings.HasSuffix(path, ".svg") {
			files = append(files, path)
		}
		return nil
	})
	sort.Strings(files)
	for _, file := range files {
		data, err := os.ReadFile(file)
		if err != nil {
			t.Fatal(err)
		}
		dec := xml.NewDecoder(bytes.NewReader(data))
		dec.Strict = false
		for {
			tok, err := dec.Token()
			if err != nil {
				break
			}
			start, ok := tok.(xml.StartElement)
			if !ok {
				continue
			}
			attrs := map[string]string{}
			for _, a := range start.Attr {
				attrs[a.Name.Local] = a.Value
				switch a.Name.Local {
				case "d":
					paths.add(a.Value)
				case "transform", "gradientTransform", "patternTransform":
					transforms.add(a.Value)
				case "viewBox":
					viewBoxes.add(a.Value)
				case "points", "stroke-dasharray", "values", "tableValues":
					numbers.add(a.Value)
				case "x", "y", "width", "height", "rx", "ry", "r", "cx", "cy", "x1", "y1", "x2", "y2", "stroke-width", "font-size", "dx", "dy":
					lengths.add(a.Value)
				case "rotate", "orient":
					angles.add(a.Value)
				}
			}
			if shapeNames[start.Name.Local] && len(shapes) < 4000 {
				shapes = append(shapes, shape{start.Name.Local, attrs})
			}
		}
	}
	for _, v := range []string{"", " ", "1", "-1.5e3", "+.5", "1e", "0x10", "Inf", "NaN", "1 2,3\t4", "1,,2", "1;2", "5px", "1e400", "1_0"} {
		numbers.add(v)
	}
	for _, v := range []string{"", "0", "12", "12px", "12pt", "1pc", "2.5mm", "1cm", "1in", "2em", "3ex", "50%", "-4%", "1e2px", " 7 ", "7 px", "px", "1.5.2", "NaNpx", "Infin", "5q", "1E1mm"} {
		lengths.add(v)
	}
	for _, v := range []string{"", "0", "90", "90deg", "100grad", "1.5rad", "0.25turn", "-45", "auto", "1 deg", "degdeg", "1e1deg"} {
		angles.add(v)
	}
	for _, v := range []string{"", "translate(10)", "translate(10 20)", "translate(1,2,3)", "scale(2)", "scale(2,3)", "rotate(30)", "rotate(30 5 6)",
		"rotate(30 5)", "skewX(10)", "skewY(-20)", "matrix(1 0 0 1 5 6)", "matrix(1 2 3)", "translate(10) scale(2), rotate(5)", "foo(1)",
		"translate 10", "translate(10", "translate(1e)", "  scale(1.5)  translate(-3 4)", "rotate(1) ) ", "translate()", "scale(0)"} {
		transforms.add(v)
	}
	for _, v := range []string{"0 0 100 50", "0,0,100,50", "10 20 0 50", "0 0 100", "0 0 -5 5", "a b c d", "", "1e2 0 1e2 3e1", "0 0 100 50 1"} {
		viewBoxes.add(v)
	}
	for _, v := range []string{"", "M0 0", "M10 10 20 20 30 10", "m5 5 l10 0 0 10z", "M0 0H10V10h-10z", "M0,0 C1,2 3,4 5,6 S9,8 11,12 s1 1 2 2",
		"M0 0 Q5 10 10 0 T20 0 t10 0", "M0 0 T10 10", "M10 10 S 20 20 30 10", "M0 0 A10 5 30 1 0 40 20", "M0 0 a10 5 0 0 1 0 0", "M0 0 A0 5 0 0 1 10 10",
		"M0 0 A10 5 0 2 1 10 10", "M0 0 A1 1 0 0 1 30 0", "M0 0 a25 25 -30 0 1 50 -25 l 50 -25", "L10 10", "M0 0 L10", "M0 0 X5 5", "M1e2-.5.5 2",
		"M0 0L1 1Z L5 5 m1 1 z z", "M 0 0 A 10 10 0 1 1 0.001 0", "M0 0 A10 10 0 11 20 0", "M0 0z M5 5", "M0 0 5", "M 0 0 L 1e 5", "  M 1 2  ", "M0 0 A-10 -5 400 0 0 30 30",
		"M0,0 c0,0 0,0 0,0", "M0 0 q1 1 2 2 q", "M 10 10 A 5 5 0 0 0 10 10 L 3 3", "M0 0 A 10 10 0 0 1 20 0 A 10 10 0 1 0 0 0"} {
		paths.add(v)
	}

	for _, v := range numbers.list {
		p.op(1)
		p.str(v)
		list := parseNumberList(v)
		n, ok := parseNumber(v)
		p.put(ok)
		p.put(n)
		p.put(list != nil)
		p.put(uint32(len(list)))
		p.put(list)
	}
	for i, v := range lengths.list {
		ref := []float64{0, 100, 37.5}[i%3]
		p.op(2)
		p.str(v)
		p.put(ref)
		n, ok := parseLength(v, ref)
		p.put(ok)
		p.put(n)
	}
	for _, v := range angles.list {
		p.op(3)
		p.str(v)
		n, ok := parseAngle(v)
		p.put(ok)
		p.put(n)
	}
	for _, v := range transforms.list {
		p.op(4)
		p.str(v)
		m, ok := parseTransform(v)
		p.put(ok)
		p.matrix(m)
	}
	pars := []string{"", "none", "xMinYMin", "xMidYMid slice", "xMaxYMax meet", "xMinYMax slice", "xMaxYMid", "bogus", "xMidYMin  slice extra", "defer xMidYMid"}
	for i, v := range viewBoxes.list {
		vb, ok := parseViewBox(v)
		for k := 0; k < 3; k++ {
			par := pars[(i+k*3)%len(pars)]
			vp := [][2]float64{{200, 100}, {100, 300}, {0, 50}}[(i+k)%3]
			p.op(5)
			p.str(v)
			p.str(par)
			p.put(vp)
			p.put(ok)
			p.put([4]float64{vb.MinX, vb.MinY, vb.W, vb.H})
			p.matrix(viewBoxMatrix(vb, vp[0], vp[1], par))
		}
	}
	// A degenerate viewBox goes to the matrix as it is.
	for _, vb := range []viewBox{{0, 0, 0, 10}, {0, 0, math.NaN(), 10}, {1, 2, math.Inf(1), 4}} {
		p.op(6)
		p.put([4]float64{vb.MinX, vb.MinY, vb.W, vb.H})
		p.matrix(viewBoxMatrix(vb, 100, 100, "xMinYMin"))
	}
	for _, v := range paths.list {
		p.op(7)
		p.str(v)
		p.path(parsePathData(v))
	}
	extra := []shape{
		{"rect", map[string]string{"x": "1", "y": "2", "width": "30", "height": "20"}},
		{"rect", map[string]string{"width": "30", "height": "20", "rx": "5"}},
		{"rect", map[string]string{"width": "30", "height": "20", "ry": "50"}},
		{"rect", map[string]string{"width": "30", "height": "20", "rx": "-3", "ry": "4"}},
		{"rect", map[string]string{"width": "30", "height": "20", "rx": "bad"}},
		{"rect", map[string]string{"width": "0", "height": "20"}},
		{"rect", map[string]string{"width": "50%", "height": "20"}},
		{"rect", map[string]string{"x": "bad", "width": "30", "height": "20"}},
		{"circle", map[string]string{"cx": "10", "cy": "10", "r": "5"}},
		{"circle", map[string]string{"r": "-5"}},
		{"circle", map[string]string{"cx": "x", "r": "5"}},
		{"ellipse", map[string]string{"cx": "10", "cy": "10", "rx": "5", "ry": "3"}},
		{"ellipse", map[string]string{"rx": "5"}},
		{"ellipse", map[string]string{"ry": "3"}},
		{"ellipse", map[string]string{}},
		{"line", map[string]string{"x1": "1", "y1": "2", "x2": "3", "y2": "4"}},
		{"line", map[string]string{"x1": "1", "y2": "nope"}},
		{"polyline", map[string]string{"points": "1,2 3,4 5,6"}},
		{"polyline", map[string]string{"points": "1,2 3"}},
		{"polygon", map[string]string{"points": "1,2 3,4 x,6 7,8"}},
		{"polygon", map[string]string{"points": "1"}},
		{"path", map[string]string{"d": "M0 0L5 5"}},
		{"path", map[string]string{}},
		{"g", map[string]string{"d": "M0 0L5 5"}},
	}
	for _, s := range append(shapes, extra...) {
		keys := make([]string, 0, len(s.attrs))
		for k := range s.attrs {
			keys = append(keys, k)
		}
		sort.Strings(keys)
		p.op(8)
		p.str(s.name)
		p.put(uint32(len(keys)))
		for _, k := range keys {
			p.str(k)
			p.str(s.attrs[k])
		}
		logs := 0
		path := shapePath(&element{space: svgNS, local: s.name, attrs: s.attrs}, func(string, ...any) { logs++ })
		p.path(path)
		p.put(uint32(logs))
	}
	p.put(uint8(0))
	if err := p.w.Flush(); err != nil {
		t.Fatal(err)
	}
	t.Logf("recorded %d cases from %d files", p.cases, len(files))
}
