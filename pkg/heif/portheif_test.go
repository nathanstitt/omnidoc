package heif

// Differential cases for the Rust port (rust/crates/heif, rust/crates/hevc):
// Decode on each committed HEVC payload (wrapped as a HEIF file), the HEIF
// fixtures, files built with the test builder (grids, alpha, orientation,
// clean aperture, colour descriptions, unsupported and invalid files), and
// damaged variants.
//
//	OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/heif -run TestRecordHEIF

import (
	"bufio"
	"bytes"
	"encoding/binary"
	"errors"
	"fmt"
	"image"
	"os"
	"path/filepath"
	"regexp"
	"sort"
	"strconv"
	"strings"
	"testing"

	"github.com/nathanstitt/omnidoc/pkg/internal/hevc"
	genheif "github.com/nathanstitt/omnidoc/testdata/gen/heif"
)

// portClass is the result class of a decode: 0 decoded, 1 heif invalid,
// 2 heif unsupported, 3 hevc invalid, 4 hevc unsupported, 5 another error.
func portClass(err error) uint8 {
	switch {
	case err == nil:
		return 0
	case errors.Is(err, ErrInvalid):
		return 1
	case errors.Is(err, ErrUnsupported):
		return 2
	case errors.Is(err, hevc.ErrInvalid):
		return 3
	case errors.Is(err, hevc.ErrUnsupported):
		return 4
	}
	return 5
}

func TestRecordHEIF(t *testing.T) {
	dir := os.Getenv("OMNIDOC_RECORD_DIR")
	if dir == "" {
		t.Skip("set OMNIDOC_RECORD_DIR to record the HEIF decodes")
	}
	type input struct {
		name    string
		data    []byte
		damaged bool
	}
	var inputs []input
	add := func(name string, data []byte) { inputs = append(inputs, input{name: name, data: data}) }

	// Each payload as one coded image.
	payloadDir := filepath.Join("..", "..", "testdata", "gen", "heif", "payloads")
	files, _ := filepath.Glob(filepath.Join(payloadDir, "*.hevc"))
	sort.Strings(files)
	size := regexp.MustCompile(`-(\d+)x(\d+)-`)
	payloads := map[string][2][]byte{}
	for _, p := range files {
		data, err := os.ReadFile(p)
		if err != nil {
			t.Fatal(err)
		}
		m := size.FindStringSubmatch(filepath.Base(p))
		w, _ := strconv.Atoi(m[1])
		h, _ := strconv.Atoi(m[2])
		hvcc, payload := genheif.HvcCFromAnnexB(data)
		base := strings.TrimSuffix(filepath.Base(p), ".hevc")
		payloads[base] = [2][]byte{hvcc, payload}
		f := &genheif.File{Primary: 1, Items: []genheif.Item{{ID: 1, Type: "hvc1", Data: payload,
			Props: []genheif.Prop{genheif.Ispe(uint32(w), uint32(h)), genheif.HvcC(hvcc)}}}}
		add("payload/"+base, f.Build())
	}
	for _, p := range []string{"testdata/sips-quad-64x48.heic", "testdata/heifenc-noise-96x80.heic", "../../testdata/htmldoc/img/quad.heic"} {
		data, err := os.ReadFile(p)
		if err != nil {
			t.Fatal(err)
		}
		add("fixture/"+filepath.Base(p), data)
	}

	// Built files.
	pl := payloads["x265-96x80-qp27"]
	single := func(extra ...genheif.Prop) []byte {
		props := append([]genheif.Prop{genheif.Ispe(96, 80), genheif.HvcC(pl[0])}, extra...)
		return (&genheif.File{Primary: 1, Items: []genheif.Item{{ID: 1, Type: "hvc1", Data: pl[1], Props: props}}}).Build()
	}
	for i := uint8(0); i < 4; i++ {
		add(fmt.Sprintf("built/irot%d", i), single(genheif.Irot(i)))
		add(fmt.Sprintf("built/irot%d-imir0", i), single(genheif.Irot(i), genheif.Imir(0)))
		add(fmt.Sprintf("built/irot%d-imir1", i), single(genheif.Irot(i), genheif.Imir(1)))
	}
	add("built/clap-centre", single(genheif.Clap(60, 40, 0, 0)))
	add("built/clap-offset", single(genheif.Clap(60, 40, 5, -3)))
	add("built/clap-outside", single(genheif.Clap(60, 40, 40, 0)))
	add("built/clap-too-big", single(genheif.Clap(200, 40, 0, 0)))
	add("built/clap-irot1", single(genheif.Clap(51, 33, 1, 1), genheif.Irot(1)))
	for _, c := range []struct {
		name         string
		prim, matrix uint16
		full         bool
	}{{"601", 6, 6, false}, {"709", 1, 1, false}, {"709-full", 1, 1, true}, {"2020", 9, 9, false}, {"2020c", 9, 10, true},
		{"m2-p1", 1, 2, false}, {"m2-p6", 6, 2, true}, {"m0", 1, 0, false}} {
		add("built/colr-"+c.name, single(genheif.ColrNCLX(c.prim, 13, c.matrix, c.full)))
	}
	add("built/colr-icc", single(genheif.Prop{Type: "colr", Payload: append([]byte("prof"), 1, 2, 3)}))
	add("built/pixi", single(genheif.Pixi(8, 8, 8)))
	add("built/unknown-property", single(genheif.Prop{Type: "zzzz", Payload: []byte{1}}))
	add("built/unknown-essential", single(genheif.Prop{Type: "zzzz", Payload: []byte{1}, Essential: true}))
	tiles := func(n int) []genheif.Item {
		var out []genheif.Item
		for i := 1; i <= n; i++ {
			out = append(out, genheif.Item{ID: uint32(i), Type: "hvc1", Data: pl[1], Hidden: true,
				Props: []genheif.Prop{genheif.Ispe(96, 80), genheif.HvcC(pl[0])}})
		}
		return out
	}
	grid := func(rows, cols int, w, h uint32, refs []uint32, extra ...genheif.Prop) []byte {
		items := append([]genheif.Item{{ID: 10, Type: "grid", Data: genheif.GridPayload(rows, cols, w, h), InIdat: true,
			Props: append([]genheif.Prop{genheif.Ispe(w, h)}, extra...),
			Refs:  []genheif.Ref{{Type: "dimg", To: refs}}}}, tiles(4)...)
		return (&genheif.File{Primary: 10, Items: items}).Build()
	}
	add("built/grid-2x2", grid(2, 2, 180, 150, []uint32{1, 2, 3, 4}))
	add("built/grid-1x3", grid(1, 3, 250, 80, []uint32{1, 2, 3}))
	add("built/grid-exact", grid(2, 2, 192, 160, []uint32{1, 2, 3, 4}))
	add("built/grid-too-big", grid(2, 2, 200, 160, []uint32{1, 2, 3, 4}))
	add("built/grid-irot1", grid(2, 2, 180, 150, []uint32{1, 2, 3, 4}, genheif.Irot(1)))
	add("built/grid-few-refs", grid(2, 2, 180, 150, []uint32{1, 2, 3}))
	add("built/grid-missing-tile", grid(2, 2, 180, 150, []uint32{1, 2, 3, 99}))
	add("built/grid-self", grid(1, 1, 90, 80, []uint32{10}))
	pl64 := payloads["x265-64x64-qp27"]
	mixed := (&genheif.File{Primary: 10, Items: []genheif.Item{
		{ID: 10, Type: "grid", Data: genheif.GridPayload(1, 2, 150, 64), InIdat: true,
			Refs: []genheif.Ref{{Type: "dimg", To: []uint32{1, 2}}}},
		{ID: 1, Type: "hvc1", Data: pl[1], Props: []genheif.Prop{genheif.Ispe(96, 80), genheif.HvcC(pl[0])}},
		{ID: 2, Type: "hvc1", Data: pl64[1], Props: []genheif.Prop{genheif.Ispe(64, 64), genheif.HvcC(pl64[0])}},
	}}).Build()
	add("built/grid-mixed-tiles", mixed)
	alpha := func(alphaPayload [2][]byte, w, h uint32, urn string) []byte {
		return (&genheif.File{Primary: 1, Items: []genheif.Item{
			{ID: 1, Type: "hvc1", Data: pl[1], Props: []genheif.Prop{genheif.Ispe(96, 80), genheif.HvcC(pl[0])}},
			{ID: 2, Type: "hvc1", Data: alphaPayload[1], Hidden: true,
				Props: []genheif.Prop{genheif.Ispe(w, h), genheif.HvcC(alphaPayload[0]), genheif.AuxC(urn)},
				Refs:  []genheif.Ref{{Type: "auxl", To: []uint32{1}}}},
		}}).Build()
	}
	add("built/alpha", alpha(pl, 96, 80, "urn:mpeg:hevc:2015:auxid:1"))
	add("built/alpha-mpegb", alpha(pl, 96, 80, "urn:mpeg:mpegB:cicp:systems:auxiliary:alpha"))
	add("built/alpha-other-urn", alpha(pl, 96, 80, "urn:example:depth"))
	add("built/alpha-small", alpha(pl64, 64, 64, "urn:mpeg:hevc:2015:auxid:1"))
	if p10, ok := payloads["x265-96x80-qp27-10bit"]; ok {
		add("built/alpha-10bit", alpha(p10, 96, 80, "urn:mpeg:hevc:2015:auxid:1"))
	}
	add("built/multi-extent", (&genheif.File{Primary: 1, Items: []genheif.Item{{ID: 1, Type: "hvc1",
		Parts: [][]byte{pl[1][:7], pl[1][7:]}, Props: []genheif.Prop{genheif.Ispe(96, 80), genheif.HvcC(pl[0])}}}}).Build())
	add("built/in-idat", (&genheif.File{Primary: 1, Items: []genheif.Item{{ID: 1, Type: "hvc1", InIdat: true,
		Data: pl[1], Props: []genheif.Prop{genheif.Ispe(96, 80), genheif.HvcC(pl[0])}}}}).Build())
	add("built/no-location", (&genheif.File{Primary: 1, Items: []genheif.Item{{ID: 1, Type: "hvc1", NoLoc: true,
		Data: pl[1], Props: []genheif.Prop{genheif.Ispe(96, 80), genheif.HvcC(pl[0])}}}}).Build())
	add("built/no-hvcc", (&genheif.File{Primary: 1, Items: []genheif.Item{{ID: 1, Type: "hvc1",
		Data: pl[1], Props: []genheif.Prop{genheif.Ispe(96, 80)}}}}).Build())
	add("built/no-ispe", (&genheif.File{Primary: 1, Items: []genheif.Item{{ID: 1, Type: "hvc1",
		Data: pl[1], Props: []genheif.Prop{genheif.HvcC(pl[0])}}}}).Build())
	add("built/wrong-primary", (&genheif.File{Primary: 7, Items: []genheif.Item{{ID: 1, Type: "hvc1",
		Data: pl[1], Props: []genheif.Prop{genheif.Ispe(96, 80), genheif.HvcC(pl[0])}}}}).Build())
	add("built/msf1", (&genheif.File{Major: "msf1", Compat: []string{"msf1"}, Primary: 1,
		Items: []genheif.Item{{ID: 1, Type: "hvc1", Data: []byte("x")}}}).Build())
	add("built/avif", (&genheif.File{Major: "avif", Compat: []string{"avif"}, Primary: 1,
		Items: []genheif.Item{{ID: 1, Type: "av01", Data: []byte("x")}}}).Build())
	add("built/av01-in-mif1", (&genheif.File{Major: "mif1", Compat: []string{"mif1", "avif"}, Primary: 1,
		Items: []genheif.Item{{ID: 1, Type: "av01", Data: []byte("x"), Props: []genheif.Prop{genheif.Ispe(10, 10)}}}}).Build())
	add("built/protected", (&genheif.File{Primary: 1, Items: []genheif.Item{{ID: 1, Type: "hvc1",
		Data: []byte("x"), Protected: true, Props: []genheif.Prop{genheif.Ispe(10, 10)}}}}).Build())
	add("built/too-big", (&genheif.File{Primary: 1, Items: []genheif.Item{{ID: 1, Type: "hvc1",
		Data: []byte("x"), Props: []genheif.Prop{genheif.Ispe(40000, 40000)}}}}).Build())
	add("built/zero-size", (&genheif.File{Primary: 1, Items: []genheif.Item{{ID: 1, Type: "hvc1",
		Data: []byte("x"), Props: []genheif.Prop{genheif.Ispe(0, 80)}}}}).Build())
	add("built/placeholder", (&genheif.File{Primary: 1, Items: []genheif.Item{{ID: 1, Type: "hvc1",
		Data: []byte("not hevc"), Props: []genheif.Prop{genheif.Ispe(100, 80), genheif.HvcC(pl[0])}}}}).Build())
	add("built/empty", nil)
	add("built/garbage", []byte("this is not a heif file at all........."))

	// Damaged variants: cuts and byte changes, many inside the coded data.
	seed := uint32(11)
	next := func(n int) int {
		seed = seed*1664525 + 1013904223
		return int(seed>>8) % n
	}
	base := len(inputs)
	for i, in := range inputs[:base] {
		if len(in.data) < 64 || (i%3 != 0 && !strings.HasPrefix(in.name, "fixture/")) {
			continue
		}
		for v := 0; v < 8; v++ {
			d := append([]byte(nil), in.data...)
			if v%4 == 0 {
				d = d[:1+next(len(d)-1)]
			} else {
				// The coded data is at the end of the file.
				from := len(d) * 2 / 3
				if v%4 == 1 {
					from = 8
				}
				for k := 0; k < 1+v/4; k++ {
					d[from+next(len(d)-from)] ^= uint8(1 + next(255))
				}
			}
			inputs = append(inputs, input{name: fmt.Sprintf("%s#damaged%d", in.name, v), data: d, damaged: true})
		}
	}

	f, err := os.Create(filepath.Join(dir, "heif-cases.bin"))
	if err != nil {
		t.Fatal(err)
	}
	w := bufio.NewWriter(f)
	put := func(v any) { _ = binary.Write(w, binary.LittleEndian, v) }
	bytesOut := func(b []byte) { put(uint32(len(b))); _, _ = w.Write(b) }
	put(uint32(len(inputs)))
	decoded := 0
	for _, in := range inputs {
		bytesOut([]byte(in.name))
		bytesOut(in.data)
		put(in.damaged)
		img, err := Decode(bytes.NewReader(in.data))
		put(portClass(err))
		if err != nil {
			continue
		}
		decoded++
		switch m := img.(type) {
		case *image.NRGBA:
			put(uint8(8))
			put([2]uint32{uint32(m.Rect.Dx()), uint32(m.Rect.Dy())})
			for y := m.Rect.Min.Y; y < m.Rect.Max.Y; y++ {
				o := m.PixOffset(m.Rect.Min.X, y)
				_, _ = w.Write(m.Pix[o : o+4*m.Rect.Dx()])
			}
		case *image.NRGBA64:
			put(uint8(16))
			put([2]uint32{uint32(m.Rect.Dx()), uint32(m.Rect.Dy())})
			for y := m.Rect.Min.Y; y < m.Rect.Max.Y; y++ {
				o := m.PixOffset(m.Rect.Min.X, y)
				_, _ = w.Write(m.Pix[o : o+8*m.Rect.Dx()])
			}
		default:
			t.Fatalf("%s: image type %T", in.name, img)
		}
	}
	if err := w.Flush(); err != nil {
		t.Fatal(err)
	}
	if err := f.Close(); err != nil {
		t.Fatal(err)
	}
	t.Logf("heif-cases.bin: %d inputs, %d decoded", len(inputs), decoded)
}
