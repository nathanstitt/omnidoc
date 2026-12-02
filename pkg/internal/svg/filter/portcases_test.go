package filter

// Differential cases for the Rust port (rust/crates/svg-filter): each
// primitive on generated buffers, with its result.
//
//	OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/internal/svg/filter -run TestRecordFilterCases

import (
	"bufio"
	"encoding/binary"
	"image"
	"math/rand"
	"os"
	"path/filepath"
	"testing"
)

type portWriter struct {
	w     *bufio.Writer
	cases int
}

func (p *portWriter) put(v any) { _ = binary.Write(p.w, binary.LittleEndian, v) }

func (p *portWriter) rect(r image.Rectangle) {
	p.put([4]int32{int32(r.Min.X), int32(r.Min.Y), int32(r.Max.X), int32(r.Max.Y)})
}

func (p *portWriter) buf(b *Buffer) {
	p.rect(b.Rect)
	p.put(uint8(b.Space))
	p.put(uint32(len(b.Pix)))
	p.put(b.Pix)
}

func (p *portWriter) op(code uint8) {
	p.cases++
	p.put(code)
}

// portBuffer gives a buffer with some transparent, some opaque and some
// partly transparent pixels.
func portBuffer(rng *rand.Rand, r image.Rectangle, space ColorSpace) *Buffer {
	b := NewBuffer(r, space)
	for i := 0; i+3 < len(b.Pix); i += 4 {
		switch rng.Intn(5) {
		case 0: // transparent
		case 1:
			b.Pix[i], b.Pix[i+1], b.Pix[i+2], b.Pix[i+3] = rng.Float32(), rng.Float32(), rng.Float32(), 1
		default:
			b.Pix[i], b.Pix[i+1], b.Pix[i+2], b.Pix[i+3] = rng.Float32(), rng.Float32(), rng.Float32(), rng.Float32()
		}
	}
	return b
}

func TestRecordFilterCases(t *testing.T) {
	dir := os.Getenv("OMNIDOC_RECORD_DIR")
	if dir == "" {
		t.Skip("set OMNIDOC_RECORD_DIR to record filter cases for the Rust port")
	}
	out, err := os.Create(filepath.Join(dir, "svgfilter-cases.bin"))
	if err != nil {
		t.Fatal(err)
	}
	defer out.Close()
	p := &portWriter{w: bufio.NewWriterSize(out, 1<<20)}
	_, _ = p.w.WriteString("OSFV1\x00")
	rng := rand.New(rand.NewSource(7))
	spaces := []ColorSpace{LinearRGB, SRGB}
	rects := []image.Rectangle{image.Rect(0, 0, 9, 7), image.Rect(-3, 2, 8, 9), image.Rect(4, 4, 5, 5), image.Rect(2, 1, 2, 6)}
	regions := []image.Rectangle{image.Rect(0, 0, 9, 7), image.Rect(-5, -2, 12, 11), image.Rect(3, 3, 6, 5), image.Rect(20, 20, 23, 22)}

	for i := 0; i < 24; i++ {
		// 1: FromRGBA, from a premultiplied image.
		w, h := 1+rng.Intn(9), 1+rng.Intn(7)
		img := image.NewRGBA(image.Rect(0, 0, w, h))
		for j := 0; j < len(img.Pix); j += 4 {
			a := []int{0, 255, rng.Intn(256), rng.Intn(256)}[rng.Intn(4)]
			img.Pix[j], img.Pix[j+1], img.Pix[j+2], img.Pix[j+3] = uint8(rng.Intn(a+1)), uint8(rng.Intn(a+1)), uint8(rng.Intn(a+1)), uint8(a)
		}
		region, space := regions[i%len(regions)], spaces[i%2]
		p.op(1)
		p.put([2]uint32{uint32(w), uint32(h)})
		p.put(img.Pix)
		p.rect(region)
		p.put(uint8(space))
		p.buf(FromRGBA(img, region, space))
	}
	for i := 0; i < 40; i++ {
		a := portBuffer(rng, rects[i%len(rects)], spaces[i%2])
		b := portBuffer(rng, rects[(i/2)%len(rects)], spaces[(i/3)%2])
		region := regions[(i/2)%len(regions)]
		if i%7 == 0 {
			// Values out of the usual range.
			for j := range a.Pix {
				a.Pix[j] = a.Pix[j]*3 - 1
			}
		}

		// 2: ToRGBA.
		p.op(2)
		p.buf(a)
		rgba := a.ToRGBA()
		p.rect(rgba.Rect)
		p.put(rgba.Pix)

		// 3: ConvertTo.
		c := *a
		c.Pix = append([]float32(nil), a.Pix...)
		p.op(3)
		p.buf(a)
		c.ConvertTo(spaces[(i+1)%2])
		p.buf(&c)

		// 4: ApplyColorMatrix.
		matrices := []ColorMatrix{IdentityColorMatrix, LuminanceToAlphaMatrix, SaturateMatrix(rng.Float32() * 2), HueRotateMatrix(rng.Float64()*720 - 360)}
		var custom ColorMatrix
		for j := range custom {
			custom[j] = rng.Float32()*2 - 0.5
		}
		for _, m := range append(matrices, custom) {
			p.op(4)
			p.buf(a)
			p.put(m)
			p.rect(region)
			p.buf(ApplyColorMatrix(a, m, region))
		}

		// 5: Flood.
		col := [4]float32{rng.Float32(), rng.Float32(), rng.Float32(), []float32{0, 1, rng.Float32()}[i%3]}
		p.op(5)
		p.rect(region)
		p.put(col)
		p.put(uint8(spaces[i%2]))
		p.buf(Flood(region, col[0], col[1], col[2], col[3], spaces[i%2]))

		// 6: Offset, by whole pixels and by fractions.
		for _, d := range [][2]float64{{2, -1}, {0, 0}, {rng.Float64()*6 - 3, rng.Float64()*6 - 3}, {0.5, 0}} {
			p.op(6)
			p.buf(a)
			p.put(d)
			p.rect(region)
			p.buf(Offset(a, d[0], d[1], region))
		}

		// 7: Crop. 8: AlphaOnly.
		p.op(7)
		p.buf(a)
		p.rect(region)
		p.buf(Crop(a, region))
		p.op(8)
		p.buf(a)
		p.buf(AlphaOnly(a))

		// 9: Composite, each operator.
		for op := CompositeOver; op <= CompositeArithmetic; op++ {
			k := [4]float32{rng.Float32()*2 - 0.5, rng.Float32(), rng.Float32(), rng.Float32()*0.4 - 0.2}
			p.op(9)
			p.buf(a)
			p.buf(b)
			p.put(uint8(op))
			p.put(k)
			p.rect(region)
			p.buf(Composite(a, b, op, k[0], k[1], k[2], k[3], region))
		}

		// 10: Merge.
		third := portBuffer(rng, rects[(i+1)%len(rects)], spaces[i%2])
		p.op(10)
		p.put(uint32(3))
		p.buf(a)
		p.buf(b)
		p.buf(third)
		p.rect(region)
		p.put(uint8(spaces[i%2]))
		p.buf(Merge([]*Buffer{a, b, third}, region, spaces[i%2]))

		// 11: Blend, each mode (by its PDF name) and normal.
		modes := []string{"Normal", "Multiply", "Screen", "Overlay", "Darken", "Lighten", "ColorDodge", "ColorBurn", "HardLight",
			"SoftLight", "Difference", "Exclusion", "Hue", "Saturation", "Color", "Luminosity"}
		for mi, mode := range modes {
			// No blend of the values out of range: with a gray colour below
			// 0, the result is 0/0 or a number, by whether the platform
			// fuses a multiply and an add (arm64 does). No primitive gives
			// such values to a blend.
			if (mi+i)%4 != 0 || i%7 == 0 {
				continue
			}
			p.op(11)
			p.buf(a)
			p.buf(b)
			p.put(uint8(mi))
			p.rect(region)
			p.buf(Blend(a, b, mode, region))
		}

		// 12: GaussianBlur.
		for _, sd := range [][2]float64{{0, 0}, {1, 1}, {1.6, 0}, {0, 2.3}, {rng.Float64() * 4, rng.Float64() * 4}, {600, 0.3}} {
			p.op(12)
			p.buf(a)
			p.put(sd)
			p.rect(region)
			p.buf(GaussianBlur(a, sd[0], sd[1], region))
		}

		// 13: BlurAlpha.
		w, h := 1+rng.Intn(30), 1+rng.Intn(20)
		src := make([]float32, w*h)
		for j := range src {
			if rng.Intn(3) > 0 {
				src[j] = rng.Float32()
			}
		}
		sd := [2]float64{rng.Float64() * 5, rng.Float64() * 5}
		if i%5 == 0 {
			sd[0] = 0
		}
		p.op(13)
		p.put([2]uint32{uint32(w), uint32(h)})
		p.put(src)
		p.put(sd)
		p.put(BlurAlpha(src, w, h, sd[0], sd[1]))
	}
	p.put(uint8(0))
	if err := p.w.Flush(); err != nil {
		t.Fatal(err)
	}
	t.Logf("recorded %d cases", p.cases)
}
