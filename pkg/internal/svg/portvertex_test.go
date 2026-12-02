package svg

// Differential cases for the Rust port (rust/crates/render, vertex.rs): the
// vertices of the path data of the resvg test files and of edge cases, and
// bisectors.
//
//	OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/internal/svg -run TestRecordVertices

import (
	"bufio"
	"bytes"
	"encoding/binary"
	"encoding/xml"
	"io/fs"
	"os"
	"path/filepath"
	"sort"
	"strings"
	"testing"

	"github.com/nathanstitt/omnidoc/pkg/internal/render"
)

func TestRecordVertices(t *testing.T) {
	dir := os.Getenv("OMNIDOC_RECORD_DIR")
	if dir == "" {
		t.Skip("set OMNIDOC_RECORD_DIR to record the vertices")
	}
	var paths portSet
	for _, d := range []string{
		"", "M0 0", "M0 0 Z", "M0 0 L10 0", "M0 0 L10 0 Z", "M0 0 L10 0 L10 10 Z", "M0 0 L10 0 L10 10 L0 0 Z",
		"M0 0 L10 0 M20 20 L30 20 Z L5 5", "M0 0 Z Z L5 5 Z", "L5 5 L6 6", "C1 1 2 2 3 3", "M0 0 C0 0 5 5 10 0",
		"M0 0 C0 0 0 0 10 0", "M0 0 C0 0 0 0 0 0", "M0 0 C5 5 10 0 10 0", "M0 0 C5 5 5 5 5 5", "M0 0 L0 0 L5 0",
		"M10 10 A5 5 0 0 1 20 10", "M10 10 A5 5 0 1 1 20 10 Z", "M10 10 A5 5 0 1 0 10 10.001 L0 0", "M10 10 A50 20 30 1 1 60 40 A5 5 0 0 0 70 40 Z",
		"M0 0 A5 5 0 0 1 0 0 L1 1", "M0 0 Q5 5 10 0 T20 0", "M0 0 H10 V10 H0 Z M2 2 h3 v3 h-3 z", "M0 0 L10 0 L0 0", "M0 0 L10 0 L10 0 L20 0",
		"M5 5 Z M6 6 L7 7", "M0 0 A5 5 0 0 1 10 0 A5 5 0 0 1 20 0 M0 0",
	} {
		paths.add(d)
	}
	root := filepath.Join("..", "..", "..", "testdata", "svg", "resvg")
	_ = filepath.WalkDir(root, func(path string, d fs.DirEntry, err error) error {
		if err != nil || d.IsDir() || !strings.HasSuffix(path, ".svg") {
			return nil
		}
		src, err := os.ReadFile(path)
		if err != nil {
			return nil
		}
		dec := xml.NewDecoder(bytes.NewReader(src))
		dec.Strict = false
		for {
			tok, err := dec.Token()
			if err != nil {
				break
			}
			if se, ok := tok.(xml.StartElement); ok && se.Name.Local == "path" {
				for _, a := range se.Attr {
					if a.Name.Local == "d" {
						paths.add(a.Value)
					}
				}
			}
		}
		return nil
	})
	sort.Strings(paths.list[28:])

	f, err := os.Create(filepath.Join(dir, "svg-vertex-cases.bin"))
	if err != nil {
		t.Fatal(err)
	}
	w := bufio.NewWriter(f)
	put := func(v any) { _ = binary.Write(w, binary.LittleEndian, v) }
	put(uint32(len(paths.list)))
	for _, d := range paths.list {
		put(uint32(len(d)))
		_, _ = w.WriteString(d)
		verts := render.Vertices(parsePathData(d))
		put(uint32(len(verts)))
		for _, v := range verts {
			start := uint8(0)
			if v.IsSubpathStart {
				start = 1
			}
			put([6]float64{v.Pos.X, v.Pos.Y, v.InTangent.X, v.InTangent.Y, v.OutTangent.X, v.OutTangent.Y})
			put(start)
		}
	}
	// Paths that path data cannot give: a segment with no MoveTo before
	// it, and a run of continuation cubics with no last cubic.
	pt := func(x, y float64) render.Point { return render.Point{X: x, Y: y} }
	cube := func(cont bool, x float64) render.Segment {
		return render.Segment{Kind: render.CubeTo, P0: pt(x+1, 1), P1: pt(x+2, 1), P2: pt(x+3, 0), Continuation: cont}
	}
	move := render.Segment{Kind: render.MoveTo, P0: pt(0, 0)}
	line := func(x, y float64) render.Segment { return render.Segment{Kind: render.LineTo, P0: pt(x, y)} }
	closed := render.Segment{Kind: render.Close}
	built := [][]render.Segment{
		{line(5, 5), line(6, 6)},
		{cube(false, 0)},
		{cube(true, 0), cube(false, 3)},
		{closed},
		{closed, line(1, 1)},
		{move, cube(true, 0), line(9, 9)},
		{move, cube(true, 0), closed},
		{move, cube(true, 0), cube(true, 3)},
		{move, cube(true, 0), cube(true, 3), cube(false, 6), line(0, 5), closed},
		{move, cube(true, 0), move, line(1, 1)},
		{move, line(3, 0), closed, cube(false, 0), closed},
	}
	put(uint32(len(built)))
	for _, segs := range built {
		put(uint32(len(segs)))
		for _, sg := range segs {
			k := uint8(sg.Kind)
			if sg.Continuation {
				k |= 0x80
			}
			put(k)
			put([6]float64{sg.P0.X, sg.P0.Y, sg.P1.X, sg.P1.Y, sg.P2.X, sg.P2.Y})
		}
		verts := render.Vertices(&render.Path{Segments: segs})
		put(uint32(len(verts)))
		for _, v := range verts {
			start := uint8(0)
			if v.IsSubpathStart {
				start = 1
			}
			put([6]float64{v.Pos.X, v.Pos.Y, v.InTangent.X, v.InTangent.Y, v.OutTangent.X, v.OutTangent.Y})
			put(start)
		}
	}
	// Bisectors of each pair of these directions.
	dirs := []render.Vector{{}, {X: 1}, {X: -1}, {Y: 1}, {Y: -1}, {X: 1, Y: 1}, {X: -3, Y: 4}, {X: 1e-12}, {X: 2, Y: -1e-10}, {X: -5, Y: 5}, {X: 0.3, Y: -0.7}}
	put(uint32(len(dirs) * len(dirs)))
	for _, a := range dirs {
		for _, b := range dirs {
			r := render.Bisector(a, b)
			put([7]float64{a.X, a.Y, b.X, b.Y, r.X, r.Y, r.Angle()})
		}
	}
	if err := w.Flush(); err != nil {
		t.Fatal(err)
	}
	if err := f.Close(); err != nil {
		t.Fatal(err)
	}
	t.Logf("svg-vertex-cases.bin: %d paths, %d bisectors", len(paths.list), len(dirs)*len(dirs))
}
