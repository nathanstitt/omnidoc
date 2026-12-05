package omnidoc

// The recorder of the crop and image output for the Rust port
// (rust/crates/omnidoc/tests/image.rs). It runs only with
// OMNIDOC_RECORD_DIR set.

import (
	"bufio"
	"bytes"
	"context"
	"encoding/binary"
	"image"
	"os"
	"path/filepath"
	"sort"
	"testing"

	"github.com/nathanstitt/omnidoc/pkg/crop"
)

// portImageSource is a source image of the recording: premultiplied
// (*image.RGBA) or straight (*image.NRGBA).
type portImageSource struct {
	name     string
	img      image.Image
	straight bool
}

// portImageSynthetic gives images whose pixels are a function of x and y.
func portImageSynthetic() []portImageSource {
	pattern := func(w, h int, f func(x, y int) [4]uint8) *image.RGBA {
		m := image.NewRGBA(image.Rect(0, 0, w, h))
		for y := 0; y < h; y++ {
			for x := 0; x < w; x++ {
				c := f(x, y)
				copy(m.Pix[y*m.Stride+x*4:], c[:])
			}
		}
		return m
	}
	grad := pattern(97, 61, func(x, y int) [4]uint8 {
		return [4]uint8{uint8(x * 255 / 96), uint8(y * 255 / 60), uint8((x + y) * 2), 255}
	})
	// Flat grey with a checkered patch at the bottom left and a skin-tone
	// patch at the top right.
	detail := pattern(160, 120, func(x, y int) [4]uint8 {
		switch {
		case x < 40 && y > 80 && (x/3+y/3)%2 == 0:
			return [4]uint8{20, 20, 20, 255}
		case x > 120 && y < 30:
			return [4]uint8{224, 172, 140, 255}
		}
		return [4]uint8{128, 128, 128, 255}
	})
	alpha := pattern(40, 30, func(x, y int) [4]uint8 {
		a := uint8(x * 6)
		v := uint8(int(a) * y / 30)
		return [4]uint8{v, a / 2, 0, a}
	})
	nrgba := image.NewNRGBA(image.Rect(0, 0, 33, 47))
	for i := 0; i < len(nrgba.Pix); i += 4 {
		p := i / 4
		nrgba.Pix[i], nrgba.Pix[i+1], nrgba.Pix[i+2], nrgba.Pix[i+3] = uint8(p*7), uint8(p*3), uint8(p), uint8(255-p%200)
	}
	return []portImageSource{
		{name: "synthetic/grad", img: grad},
		{name: "synthetic/detail", img: detail},
		{name: "synthetic/alpha", img: alpha},
		{name: "synthetic/one", img: pattern(1, 1, func(int, int) [4]uint8 { return [4]uint8{9, 99, 199, 255} })},
		{name: "synthetic/strip", img: pattern(3, 1, func(x, _ int) [4]uint8 { return [4]uint8{uint8(x * 100), 0, 50, 255} })},
		{name: "synthetic/nrgba", img: nrgba, straight: true},
	}
}

// portImageCrops are the crop options of the recording.
func portImageCrops() []struct {
	name string
	opts crop.Options
} {
	zero, one := 0.0, 1.0
	return []struct {
		name string
		opts crop.Options
	}{
		{"center-50x50", crop.Options{Width: 50, Height: 50}},
		{"north-64x32", crop.Options{Strategy: crop.StrategyNorth, Width: 64, Height: 32}},
		{"south-32x64", crop.Options{Strategy: crop.StrategySouth, Width: 32, Height: 64}},
		{"east-20x20", crop.Options{Strategy: crop.StrategyEast, Width: 20, Height: 20}},
		{"west-1x1", crop.Options{Strategy: crop.StrategyWest, Width: 1, Height: 1}},
		{"center-1x1000", crop.Options{Width: 1, Height: 1000}},
		{"center-up-300x200", crop.Options{Width: 300, Height: 200}},
		{"saliency-40x40", crop.Options{Strategy: crop.StrategySaliency, Width: 40, Height: 40}},
		{"saliency-90x30", crop.Options{Strategy: crop.StrategySaliency, Width: 90, Height: 30}},
		{"saliency-edge-off", crop.Options{Strategy: crop.StrategySaliency, Width: 30, Height: 30, Weights: crop.Weights{Edge: &zero}}},
		{"saliency-skin-only", crop.Options{Strategy: crop.StrategySaliency, Width: 30, Height: 30, Weights: crop.Weights{Edge: &zero, Saturation: &zero, Skin: &one, Center: &zero}}},
		{"rect-inside", crop.Options{Strategy: crop.StrategyRect, Width: 25, Height: 25, Rect: image.Rect(2, 3, 30, 20)}},
		{"rect-clamped", crop.Options{Strategy: crop.StrategyRect, Width: 16, Height: 9, Rect: image.Rect(-10, -5, 15, 400)}},
		{"rect-outside", crop.Options{Strategy: crop.StrategyRect, Width: 10, Height: 10, Rect: image.Rect(500, 500, 600, 600)}},
		{"zero-size", crop.Options{Width: 0, Height: 10}},
	}
}

// portImageRaw is the source pixels with their kind and size.
func portImageRaw(s portImageSource) (w, h int, pix []byte) {
	b := s.img.Bounds()
	switch m := s.img.(type) {
	case *image.RGBA:
		return b.Dx(), b.Dy(), m.Pix
	case *image.NRGBA:
		return b.Dx(), b.Dy(), m.Pix
	}
	panic("portImageRaw: unexpected image type")
}

func TestRecordImage(t *testing.T) {
	dir := os.Getenv("OMNIDOC_RECORD_DIR")
	if dir == "" {
		t.Skip("OMNIDOC_RECORD_DIR is not set")
	}
	sources := portImageSynthetic()
	// Pages that Go rasterizes, at a low resolution.
	paths, err := filepath.Glob("../../testdata/external/pdf/*.pdf")
	if err != nil {
		t.Fatal(err)
	}
	sort.Strings(paths)
	if len(paths) > 4 {
		paths = paths[:4]
	}
	var docs []string
	for _, p := range paths {
		data, err := os.ReadFile(p)
		if err != nil {
			t.Fatal(err)
		}
		doc, err := OpenBytesAs(FormatPDF, data, WithBundledFonts(), WithLogf(func(string, ...any) {}))
		if err != nil {
			continue
		}
		img, err := doc.RasterizePage(context.Background(), 0, RasterOptions{DPI: 24})
		if err != nil {
			continue
		}
		sources = append(sources, portImageSource{name: "page/" + filepath.Base(p), img: img})
		docs = append(docs, p)
	}

	f, err := os.Create(filepath.Join(dir, "image.bin"))
	if err != nil {
		t.Fatal(err)
	}
	w := bufio.NewWriter(f)
	put := func(v any) { _ = binary.Write(w, binary.LittleEndian, v) }
	bytesOut := func(b []byte) { put(uint32(len(b))); _, _ = w.Write(b) }
	rectOut := func(r image.Rectangle) {
		put([4]int32{int32(r.Min.X), int32(r.Min.Y), int32(r.Max.X), int32(r.Max.Y)})
	}
	errOut := func(err error) {
		if err != nil {
			bytesOut([]byte(err.Error()))
		} else {
			bytesOut(nil)
		}
	}

	// Section 1: crop.ScaleRect of each source with each option set.
	crops := portImageCrops()
	put(uint32(len(sources)))
	for _, s := range sources {
		sw, sh, pix := portImageRaw(s)
		bytesOut([]byte(s.name))
		put(uint32(sw))
		put(uint32(sh))
		put(s.straight)
		bytesOut(pix)
	}
	put(uint32(len(crops)))
	for _, c := range crops {
		bytesOut([]byte(c.name))
		o := c.opts
		put(uint8(o.Strategy))
		put([2]int32{int32(o.Width), int32(o.Height)})
		rectOut(o.Rect)
		for _, p := range []*float64{o.Weights.Edge, o.Weights.Saturation, o.Weights.Skin, o.Weights.Center} {
			if p == nil {
				put(false)
				put(0.0)
			} else {
				put(true)
				put(*p)
			}
		}
	}
	for _, s := range sources {
		for _, c := range crops {
			out, r, err := crop.ScaleRect(s.img, c.opts)
			errOut(err)
			rectOut(r)
			if err == nil {
				bytesOut(out.(*image.RGBA).Pix)
			}
		}
	}

	// Section 2: EncodeImageRect of each source.
	encodes := []struct {
		name string
		opts ImageOptions
	}{
		{"png", ImageOptions{}},
		{"jpeg", ImageOptions{Format: FormatJPEG}},
		{"jpeg-q30", ImageOptions{Format: FormatJPEG, Quality: 30}},
		{"webp", ImageOptions{Format: FormatWebP}},
		{"pdf", ImageOptions{Format: FormatPDF}},
		{"webp-saliency", ImageOptions{Format: FormatWebP, Crop: &crop.Options{Strategy: crop.StrategySaliency, Width: 24, Height: 16}}},
		{"png-bad-crop", ImageOptions{Crop: &crop.Options{Width: -1, Height: 5}}},
	}
	put(uint32(len(encodes)))
	for _, e := range encodes {
		bytesOut([]byte(e.name))
	}
	for _, s := range sources {
		for _, e := range encodes {
			var out bytes.Buffer
			r, err := EncodeImageRect(&out, s.img, e.opts)
			errOut(err)
			rectOut(r)
			bytesOut(out.Bytes())
		}
	}

	// Section 3: WriteImageRect on documents (the size and the rectangle).
	put(uint32(len(docs)))
	for _, p := range docs {
		data, _ := os.ReadFile(p)
		bytesOut([]byte(filepath.Base(p)))
		bytesOut(data)
		doc, err := OpenBytesAs(FormatPDF, data, WithBundledFonts(), WithLogf(func(string, ...any) {}))
		if err != nil {
			t.Fatal(err)
		}
		var out bytes.Buffer
		r, err := doc.WriteImageRect(context.Background(), &out, 0, ImageOptions{
			Raster: RasterOptions{DPI: 24},
			Crop:   &crop.Options{Strategy: crop.StrategyNorth, Width: 40, Height: 30},
		})
		errOut(err)
		rectOut(r)
		bytesOut(out.Bytes())
	}
	if err := w.Flush(); err != nil {
		t.Fatal(err)
	}
	if err := f.Close(); err != nil {
		t.Fatal(err)
	}
	t.Logf("image.bin: %d sources, %d crops, %d encodes, %d documents", len(sources), len(crops), len(encodes), len(docs))
}
