package css

// Differential cases for the Rust port (rust/crates/layout-css, images.rs):
// decodeImageBytes on GIF and WebP files (the fixtures, generated images and
// damaged variants), and on PNG and JPEG files with an empty content type.
//
//	OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/internal/layout/css -run TestRecordImages

import (
	"bufio"
	"bytes"
	"encoding/binary"
	"fmt"
	"image"
	"image/color"
	"image/gif"
	"image/png"
	"os"
	"path/filepath"
	"sort"
	"testing"

	"github.com/nathanstitt/omnidoc/pkg/internal/webp"
	genheif "github.com/nathanstitt/omnidoc/testdata/gen/heif"
)

// portStraight is the straight (not premultiplied) 8-bit colour of a pixel,
// for each image type the decoders return. A colour that is stored
// premultiplied (Paletted, RGBA) is divided, as the recorder of the Device
// calls does.
func portStraight(img image.Image, x, y int) [4]uint8 {
	switch m := img.(type) {
	case *image.NRGBA:
		c := m.NRGBAAt(x, y)
		return [4]uint8{c.R, c.G, c.B, c.A}
	case *image.NYCbCrA:
		c := m.YCbCrAt(x, y)
		r, g, b, _ := c.RGBA()
		a := m.A[m.AOffset(x, y)]
		return [4]uint8{uint8(r >> 8), uint8(g >> 8), uint8(b >> 8), a}
	case *image.YCbCr:
		r, g, b, _ := m.YCbCrAt(x, y).RGBA()
		return [4]uint8{uint8(r >> 8), uint8(g >> 8), uint8(b >> 8), 255}
	}
	r, g, b, a := img.At(x, y).RGBA()
	if a == 0 {
		return [4]uint8{}
	}
	return [4]uint8{uint8(r * 0xffff / a >> 8), uint8(g * 0xffff / a >> 8), uint8(b * 0xffff / a >> 8), uint8(a >> 8)}
}

func TestRecordImages(t *testing.T) {
	dir := os.Getenv("OMNIDOC_RECORD_DIR")
	if dir == "" {
		t.Skip("set OMNIDOC_RECORD_DIR to record the image decodes")
	}
	type input struct {
		name, contentType string
		data              []byte
		damaged           bool
	}
	var inputs []input
	add := func(name, ct string, data []byte) {
		inputs = append(inputs, input{name: name, contentType: ct, data: data})
	}
	read := func(p string) []byte {
		data, err := os.ReadFile(p)
		if err != nil {
			t.Fatal(err)
		}
		return data
	}
	root := filepath.Join("..", "..", "..", "..")
	for _, p := range []string{
		"testdata/htmldoc/img/icon.gif", "testdata/htmldoc/img/quad.webp",
		"pkg/internal/webp/testdata/still-lossy.webp", "pkg/internal/webp/testdata/still-lossy-alpha.webp",
		"pkg/internal/webp/testdata/still-lossless.webp", "pkg/internal/webp/testdata/animated.webp",
	} {
		data := read(filepath.Join(root, p))
		ct := "image/gif"
		if filepath.Ext(p) == ".webp" {
			ct = "image/webp"
		}
		add(p, ct, data)
		add(p+"#sniff", "", data)
	}
	for _, p := range []string{"testdata/htmldoc/img/quad.heic", "pkg/heif/testdata/sips-quad-64x48.heic"} {
		data := read(filepath.Join(root, p))
		add(p, "image/heic", data)
		add(p+"#sniff", "", data)
	}
	// A 10-bit image with a 10-bit alpha plane: the decoder gives 16 bits a
	// channel.
	{
		data := read(filepath.Join(root, "testdata/gen/heif/payloads/x265-96x80-qp27-10bit.hevc"))
		hvcc, payload := genheif.HvcCFromAnnexB(data)
		props := []genheif.Prop{genheif.Ispe(96, 80), genheif.HvcC(hvcc)}
		f := &genheif.File{Primary: 1, Items: []genheif.Item{
			{ID: 1, Type: "hvc1", Data: payload, Props: props},
			{ID: 2, Type: "hvc1", Data: payload, Hidden: true,
				Props: append(props, genheif.AuxC("urn:mpeg:hevc:2015:auxid:1")),
				Refs:  []genheif.Ref{{Type: "auxl", To: []uint32{1}}}},
		}}
		add("generated/heic-10bit-alpha", "image/heif", f.Build())
	}
	for _, p := range []string{"testdata/htmldoc/img/quad.png", "testdata/htmldoc/img/photo.jpg"} {
		add(p+"#sniff", "application/octet-stream", read(filepath.Join(root, p)))
	}

	// Generated images: a palette with a transparent index, frames that do
	// not start at the origin, an interlaced frame, several frames.
	pal := color.Palette{color.RGBA{0, 0, 0, 0}, color.RGBA{255, 0, 0, 255}, color.RGBA{0, 128, 255, 255}, color.RGBA{30, 200, 60, 255}}
	frame := func(x0, y0, w, h, seed int) *image.Paletted {
		m := image.NewPaletted(image.Rect(x0, y0, x0+w, y0+h), pal)
		for y := y0; y < y0+h; y++ {
			for x := x0; x < x0+w; x++ {
				m.SetColorIndex(x, y, uint8((x*3+y*5+seed)%len(pal)))
			}
		}
		return m
	}
	for i, g := range []*gif.GIF{
		{Image: []*image.Paletted{frame(0, 0, 17, 9, 0)}, Delay: []int{0}},
		{Image: []*image.Paletted{frame(3, 2, 10, 7, 1), frame(0, 0, 4, 4, 2)}, Delay: []int{5, 5},
			Config: image.Config{Width: 20, Height: 12, ColorModel: pal}},
		{Image: []*image.Paletted{frame(0, 0, 33, 21, 3)}, Delay: []int{0}, BackgroundIndex: 2},
	} {
		var buf bytes.Buffer
		if err := gif.EncodeAll(&buf, g); err != nil {
			t.Fatal(err)
		}
		add(fmt.Sprintf("generated/gif-%d", i), "image/gif", buf.Bytes())
	}
	for i, size := range [][2]int{{1, 1}, {16, 16}, {37, 23}} {
		m := image.NewNRGBA(image.Rect(0, 0, size[0], size[1]))
		for y := 0; y < size[1]; y++ {
			for x := 0; x < size[0]; x++ {
				m.SetNRGBA(x, y, color.NRGBA{uint8(x * 37), uint8(y * 23), uint8(x*y + 7), uint8(255 - (x+y)*9%256)})
			}
		}
		var buf bytes.Buffer
		if err := webp.Encode(&buf, m); err != nil {
			t.Fatal(err)
		}
		add(fmt.Sprintf("generated/webp-lossless-%d", i), "image/webp", buf.Bytes())
		var p bytes.Buffer
		if err := png.Encode(&p, m); err != nil {
			t.Fatal(err)
		}
		add(fmt.Sprintf("generated/png-%d#sniff", i), "", p.Bytes())
	}
	// A transparent palette entry with a colour: Go gives (0, 0, 0, 0).
	{
		var buf bytes.Buffer
		if err := gif.Encode(&buf, frame(0, 0, 6, 5, 0), nil); err != nil {
			t.Fatal(err)
		}
		d := buf.Bytes()
		copy(d[13:16], []byte{255, 0, 0})
		add("generated/gif-transparent-red", "image/gif", d)
		v := append([]byte(nil), d...)
		v[5] = 'b'
		add("generated/gif-bad-version#sniff", "", v)
	}
	add("generated/unknown", "", []byte("not an image at all"))
	add("generated/empty", "image/gif", nil)
	add("generated/riff-not-webp", "image/webp", []byte("RIFF\x04\x00\x00\x00WAVE"))

	// Damaged variants of each GIF and WebP: cuts and byte changes.
	seed := uint32(7)
	next := func(n int) int {
		seed = seed*1664525 + 1013904223
		return int(seed>>8) % n
	}
	base := len(inputs)
	for _, in := range inputs[:base] {
		if in.contentType != "image/gif" && in.contentType != "image/webp" && in.contentType != "image/heic" || len(in.data) < 16 {
			continue
		}
		for v := 0; v < 6; v++ {
			d := append([]byte(nil), in.data...)
			if v%2 == 0 {
				d = d[:1+next(len(d)-1)]
			} else {
				for k := 0; k < 1+v/2; k++ {
					d[12+next(len(d)-12)] ^= uint8(1 + next(255))
				}
			}
			inputs = append(inputs, input{name: fmt.Sprintf("%s#damaged%d", in.name, v), contentType: in.contentType, data: d, damaged: true})
		}
	}
	sort.SliceStable(inputs[:base], func(i, j int) bool { return inputs[i].name < inputs[j].name })

	// The YCbCr conversion of Go on a grid of values (a lossy WebP image is
	// YCbCr in Go).
	var ycc [][3]uint8
	for _, y := range []int{0, 1, 15, 16, 17, 64, 127, 128, 200, 234, 235, 254, 255} {
		for cb := 0; cb < 256; cb += 15 {
			for cr := 0; cr < 256; cr += 15 {
				ycc = append(ycc, [3]uint8{uint8(y), uint8(cb), uint8(cr)}, [3]uint8{uint8(y), uint8(255 - cb), uint8(cr | 1)})
			}
		}
	}
	yf, err := os.Create(filepath.Join(dir, "ycbcr-cases.bin"))
	if err != nil {
		t.Fatal(err)
	}
	yw := bufio.NewWriter(yf)
	_ = binary.Write(yw, binary.LittleEndian, uint32(len(ycc)))
	for _, v := range ycc {
		r, g, b, _ := color.YCbCr{Y: v[0], Cb: v[1], Cr: v[2]}.RGBA()
		_, _ = yw.Write([]byte{v[0], v[1], v[2], uint8(r >> 8), uint8(g >> 8), uint8(b >> 8)})
	}
	if err := yw.Flush(); err != nil {
		t.Fatal(err)
	}
	if err := yf.Close(); err != nil {
		t.Fatal(err)
	}

	f, err := os.Create(filepath.Join(dir, "image-cases.bin"))
	if err != nil {
		t.Fatal(err)
	}
	w := bufio.NewWriter(f)
	put := func(v any) { _ = binary.Write(w, binary.LittleEndian, v) }
	str := func(s []byte) { put(uint32(len(s))); _, _ = w.Write(s) }
	put(uint32(len(inputs)))
	ok := 0
	for _, in := range inputs {
		str([]byte(in.name))
		str([]byte(in.contentType))
		str(in.data)
		put(in.damaged)
		img, err := decodeImageBytes(in.data, in.contentType)
		if err != nil {
			put(uint8(0))
			continue
		}
		ok++
		put(uint8(1))
		b := img.Bounds()
		put([2]uint32{uint32(b.Dx()), uint32(b.Dy())})
		for y := b.Min.Y; y < b.Max.Y; y++ {
			for x := b.Min.X; x < b.Max.X; x++ {
				put(portStraight(img, x, y))
			}
		}
	}
	if err := w.Flush(); err != nil {
		t.Fatal(err)
	}
	if err := f.Close(); err != nil {
		t.Fatal(err)
	}
	t.Logf("image-cases.bin: %d inputs, %d decoded", len(inputs), ok)
}
