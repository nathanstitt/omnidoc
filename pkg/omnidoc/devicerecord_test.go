package omnidoc

// Device-op recorder for the Rust port (rust/crates/raster-bench).
//
// TestRecordDeviceOps paints corpus pages through a render.Device wrapper that
// forwards each call to the real raster Device and also serializes it. The
// Rust side replays the files against candidate raster backends, so the two
// sides get byte-identical input without a Rust PDF/HTML frontend.
//
// It is port scaffolding: it goes away with the Go implementation. It runs
// only when OMNIDOC_RECORD_DIR is set:
//
//	OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/omnidoc -run TestRecordDeviceOps
//
// OMNIDOC_RECORD_ONLY, if set, is a comma-separated list of name prefixes
// (core-, pdf-, docx-, htmldoc, svg-); only those inputs are recorded. The
// full corpus is 984 pages and 4.4 GB.
//
// Each page gives <name>.odr (ops), <name>.png (the Go render) and one line in
// manifest.tsv (name, width, height, op count, median Go device time in ms).
// The Go device time is the time in top-level Device calls only; it does not
// include parsing, interpretation or layout.

import (
	"bufio"
	"context"
	"encoding/binary"
	"fmt"
	"image"
	"image/color"
	"image/draw"
	"image/png"
	"math"
	"os"
	"path/filepath"
	"slices"
	"sort"
	"strings"
	"testing"
	"time"

	"github.com/nathanstitt/omnidoc/pkg/internal/raster"
	"github.com/nathanstitt/omnidoc/pkg/internal/render"
	"github.com/nathanstitt/omnidoc/testdata/gen"
)

// Op codes of the .odr format (little-endian). Keep in step with
// rust/crates/raster-bench/src/odr.rs.
const (
	opFill          = 0x01
	opStroke        = 0x02
	opDrawImage     = 0x03
	opFillGlyph     = 0x04
	opDrawGlyph     = 0x05
	opFillShading   = 0x06
	opPushClip      = 0x07
	opBeginGroup    = 0x08
	opEndGroup      = 0x09
	opSave          = 0x0A
	opRestore       = 0x0B
	opBuildClipMask = 0x0C
	opBeginLumMask  = 0x0D
	opEndLumMask    = 0x0E
	opBeginOffscr   = 0x0F
	opEndOffscr     = 0x10
	opDefineMask    = 0x11
	opEnd           = 0xFF
)

// recState is shared by a top-level recDevice and the devices it hands to
// mask/offscreen callbacks.
type recState struct {
	out   *bufio.Writer // nil = timing only
	ops   int
	depth int           // >0 while inside a Device call
	dev   time.Duration // time in top-level Device calls, minus serialization
	ser   time.Duration // time in serialization
	masks map[*image.Alpha]int32
	next  int32
}

// rec runs a serialization step and keeps its time out of the device time.
func (s *recState) rec(f func(w *recState)) {
	s.ops++
	if s.out == nil {
		return
	}
	t := time.Now()
	f(s)
	s.ser += time.Since(t)
}

// call runs one forwarded Device call and adds its time if it is top-level.
func (s *recState) call(f func()) {
	if s.depth > 0 {
		f()
		return
	}
	s.depth++
	ser0 := s.ser
	t := time.Now()
	f()
	s.dev += time.Since(t) - (s.ser - ser0)
	s.depth--
}

func (s *recState) u8(v uint8) { _ = s.out.WriteByte(v) }
func (s *recState) u16(v uint16) {
	var b [2]byte
	binary.LittleEndian.PutUint16(b[:], v)
	_, _ = s.out.Write(b[:])
}
func (s *recState) u32(v uint32) {
	var b [4]byte
	binary.LittleEndian.PutUint32(b[:], v)
	_, _ = s.out.Write(b[:])
}
func (s *recState) i32(v int32) { s.u32(uint32(v)) }
func (s *recState) f64(v float64) {
	var b [8]byte
	binary.LittleEndian.PutUint64(b[:], math.Float64bits(v))
	_, _ = s.out.Write(b[:])
}
func (s *recState) str(v string) {
	s.u32(uint32(len(v)))
	_, _ = s.out.WriteString(v)
}
func (s *recState) rgba(c color.RGBA) { _, _ = s.out.Write([]byte{c.R, c.G, c.B, c.A}) }
func (s *recState) matrix(m render.Matrix) {
	for _, v := range [6]float64{m.A, m.B, m.C, m.D, m.E, m.F} {
		s.f64(v)
	}
}
func (s *recState) path(p *render.Path) {
	if p == nil {
		s.u32(0)
		return
	}
	s.u32(uint32(len(p.Segments)))
	for _, seg := range p.Segments {
		k := uint8(seg.Kind)
		if seg.Continuation {
			k |= 0x80
		}
		s.u8(k)
		switch seg.Kind {
		case render.MoveTo, render.LineTo:
			s.f64(seg.P0.X)
			s.f64(seg.P0.Y)
		case render.CubeTo:
			for _, pt := range [3]render.Point{seg.P0, seg.P1, seg.P2} {
				s.f64(pt.X)
				s.f64(pt.Y)
			}
		case render.Close:
		}
	}
}

// maskID returns the id of a mask the replay already has, or defines the mask
// literally (a mask that a caller built by other means).
func (s *recState) maskID(m render.GroupMask) int32 {
	if m == nil {
		return -1
	}
	if id, ok := s.masks[m]; ok {
		return id
	}
	id := s.newMask(m)
	s.rec(func(w *recState) {
		w.u8(opDefineMask)
		w.i32(id)
		b := m.Bounds()
		w.i32(int32(b.Min.X))
		w.i32(int32(b.Min.Y))
		w.i32(int32(b.Max.X))
		w.i32(int32(b.Max.Y))
		for y := b.Min.Y; y < b.Max.Y; y++ {
			o := m.PixOffset(b.Min.X, y)
			_, _ = w.out.Write(m.Pix[o : o+b.Dx()])
		}
	})
	return id
}

func (s *recState) newMask(m *image.Alpha) int32 {
	id := s.next
	s.next++
	if m != nil {
		s.masks[m] = id
	}
	return id
}

type recDevice struct {
	inner render.Device
	s     *recState
}

var _ render.Device = (*recDevice)(nil)

func (d *recDevice) Size() (int, int) { return d.inner.Size() }

func (d *recDevice) Fill(p *render.Path, paint render.FillPaint) {
	d.s.rec(func(w *recState) {
		w.u8(opFill)
		w.path(p)
		w.rgba(paint.Color)
		w.u8(uint8(paint.Rule))
		w.str(paint.BlendMode)
	})
	d.s.call(func() { d.inner.Fill(p, paint) })
}

func (d *recDevice) Stroke(p *render.Path, paint render.StrokePaint) {
	d.s.rec(func(w *recState) {
		w.u8(opStroke)
		w.path(p)
		w.rgba(paint.Color)
		w.f64(paint.Width)
		w.u8(uint8(paint.Cap))
		w.u8(uint8(paint.Join))
		w.f64(paint.MiterLimit)
		w.u32(uint32(len(paint.DashArray)))
		for _, v := range paint.DashArray {
			w.f64(v)
		}
		w.f64(paint.DashPhase)
		w.str(paint.BlendMode)
	})
	d.s.call(func() { d.inner.Stroke(p, paint) })
}

// recStraight is raster.straightRGBA: the conversion the Go backend applies to
// each sampled image pixel.
func recStraight(c color.Color) color.RGBA {
	r, g, b, a := c.RGBA()
	if a == 0 {
		return color.RGBA{}
	}
	return color.RGBA{R: uint8(r * 0xffff / a >> 8), G: uint8(g * 0xffff / a >> 8), B: uint8(b * 0xffff / a >> 8), A: uint8(a >> 8)}
}

func (d *recDevice) DrawImage(img image.Image, ctm render.Matrix, alpha float64, blendMode string) {
	if img != nil {
		d.s.rec(func(w *recState) {
			w.u8(opDrawImage)
			b := img.Bounds()
			w.u32(uint32(b.Dx()))
			w.u32(uint32(b.Dy()))
			for y := b.Min.Y; y < b.Max.Y; y++ {
				for x := b.Min.X; x < b.Max.X; x++ {
					w.rgba(recStraight(img.At(x, y)))
				}
			}
			w.matrix(ctm)
			w.f64(alpha)
			w.str(blendMode)
		})
	}
	d.s.call(func() { d.inner.DrawImage(img, ctm, alpha, blendMode) })
}

func (d *recDevice) FillGlyph(outline *render.Path, c render.FillColor, blendMode string) {
	d.s.rec(func(w *recState) {
		w.u8(opFillGlyph)
		w.path(outline)
		w.rgba(color.RGBA(c))
		w.str(blendMode)
	})
	d.s.call(func() { d.inner.FillGlyph(outline, c, blendMode) })
}

func (d *recDevice) DrawGlyph(g render.GlyphRef) {
	d.s.rec(func(w *recState) {
		w.u8(opDrawGlyph)
		var outline *render.Path
		if g.Face != nil {
			outline = g.Face.Outline(g.GID)
		}
		w.path(outline) // em space
		w.u16(g.GID)
		w.matrix(g.Transform)
		w.f64(g.Advance)
		w.rgba(color.RGBA(g.Color))
		w.str(g.Blend)
	})
	d.s.call(func() { d.inner.DrawGlyph(g) })
}

// FillShading records the shader as a device-size grid sampled at the pixel
// centers. The replay uses an identity ctm and a shader that reads the grid,
// so the device does the same per-pixel work but not the Go shader math.
func (d *recDevice) FillShading(shader render.Shader, ctm render.Matrix, blendMode string) {
	if shader != nil {
		d.s.rec(func(w *recState) {
			wpx, hpx := d.inner.Size()
			inv, ok := ctm.Invert()
			w.u8(opFillShading)
			if !ok {
				wpx, hpx = 0, 0
			}
			w.u32(uint32(wpx))
			w.u32(uint32(hpx))
			for y := 0; y < hpx; y++ {
				for x := 0; x < wpx; x++ {
					ux, uy := inv.Apply(float64(x)+0.5, float64(y)+0.5)
					c, paint := shader.ColorAt(ux, uy)
					w.rgba(c)
					if paint {
						w.u8(1)
					} else {
						w.u8(0)
					}
				}
			}
			w.str(blendMode)
		})
	}
	d.s.call(func() { d.inner.FillShading(shader, ctm, blendMode) })
}

func (d *recDevice) PushClip(p *render.Path, rule render.FillRule) {
	d.s.rec(func(w *recState) {
		w.u8(opPushClip)
		w.path(p)
		w.u8(uint8(rule))
	})
	d.s.call(func() { d.inner.PushClip(p, rule) })
}

func (d *recDevice) BeginGroup() {
	d.s.rec(func(w *recState) { w.u8(opBeginGroup) })
	d.s.call(d.inner.BeginGroup)
}

func (d *recDevice) EndGroup(alpha float64, blendMode string, clipMask, softMask render.GroupMask) {
	var cid, sid int32 = -1, -1
	if d.s.out != nil {
		cid, sid = d.s.maskID(clipMask), d.s.maskID(softMask)
	}
	d.s.rec(func(w *recState) {
		w.u8(opEndGroup)
		w.f64(alpha)
		w.str(blendMode)
		w.i32(cid)
		w.i32(sid)
	})
	d.s.call(func() { d.inner.EndGroup(alpha, blendMode, clipMask, softMask) })
}

func (d *recDevice) Save() {
	d.s.rec(func(w *recState) { w.u8(opSave) })
	d.s.call(d.inner.Save)
}

func (d *recDevice) Restore() {
	d.s.rec(func(w *recState) { w.u8(opRestore) })
	d.s.call(d.inner.Restore)
}

func (d *recDevice) BuildClipMask(paths []render.MaskPath) render.GroupMask {
	var m render.GroupMask
	d.s.call(func() { m = d.inner.BuildClipMask(paths) })
	id := d.s.newMask(m)
	d.s.rec(func(w *recState) {
		w.u8(opBuildClipMask)
		w.i32(id)
		w.u32(uint32(len(paths)))
		for _, mp := range paths {
			w.path(mp.Path)
			w.u8(uint8(mp.Rule))
		}
	})
	return m
}

func (d *recDevice) BuildLuminanceMask(size image.Point, alphaOnly bool, paint func(dev render.Device)) render.GroupMask {
	d.s.rec(func(w *recState) {
		w.u8(opBeginLumMask)
		w.i32(int32(size.X))
		w.i32(int32(size.Y))
		if alphaOnly {
			w.u8(1)
		} else {
			w.u8(0)
		}
	})
	var m render.GroupMask
	d.s.call(func() {
		var wrapped func(render.Device)
		if paint != nil {
			wrapped = func(dev render.Device) { paint(&recDevice{inner: dev, s: d.s}) }
		}
		m = d.inner.BuildLuminanceMask(size, alphaOnly, wrapped)
	})
	id := int32(-1)
	if m != nil {
		id = d.s.newMask(m)
	}
	d.s.rec(func(w *recState) {
		w.u8(opEndLumMask)
		w.i32(id)
	})
	return m
}

func (d *recDevice) RenderOffscreen(size image.Point, paint func(dev render.Device)) *image.RGBA {
	d.s.rec(func(w *recState) {
		w.u8(opBeginOffscr)
		w.i32(int32(size.X))
		w.i32(int32(size.Y))
	})
	var out *image.RGBA
	d.s.call(func() {
		var wrapped func(render.Device)
		if paint != nil {
			wrapped = func(dev render.Device) { paint(&recDevice{inner: dev, s: d.s}) }
		}
		out = d.inner.RenderOffscreen(size, wrapped)
	})
	d.s.rec(func(w *recState) { w.u8(opEndOffscr) })
	return out
}

// recordInput is one corpus document.
type recordInput struct {
	name string
	open func(t *testing.T) *Document
}

const (
	recordDPI      = 150 // the CLI default
	recordMaxPages = 3   // pages recorded for each document
	recordTimings  = 5   // timing-only passes; the median is reported
)

func TestRecordDeviceOps(t *testing.T) {
	outDir := os.Getenv("OMNIDOC_RECORD_DIR")
	if outDir == "" {
		t.Skip("set OMNIDOC_RECORD_DIR to record device ops for the Rust raster benchmark")
	}
	if err := os.MkdirAll(outDir, 0o755); err != nil {
		t.Fatal(err)
	}

	var inputs []recordInput
	for _, f := range gen.Core {
		inputs = append(inputs, recordInput{"core-" + f.Name, func(t *testing.T) *Document {
			doc, err := OpenBytes(f.Bytes())
			if err != nil {
				t.Skipf("open: %v", err)
			}
			return doc
		}})
	}
	ext := filepath.Join("..", "..", "testdata", "external")
	for _, pat := range []string{"pdf/*.pdf", "docx/*.docx"} {
		files, _ := filepath.Glob(filepath.Join(ext, pat))
		for _, p := range files {
			base := strings.TrimSuffix(filepath.Base(p), filepath.Ext(p))
			inputs = append(inputs, recordInput{filepath.Ext(p)[1:] + "-" + base, func(t *testing.T) *Document {
				doc, err := Open(p)
				if err != nil {
					t.Skipf("open: %v", err)
				}
				return doc
			}})
		}
	}
	// The SVG corpus is the only one that uses groups, masks and filters.
	svgRoot := filepath.Join("..", "..", "testdata", "svg", "resvg")
	svgs, _ := filepath.Glob(filepath.Join(svgRoot, "*", "*", "*.svg"))
	for _, p := range svgs {
		rel, _ := filepath.Rel(svgRoot, strings.TrimSuffix(p, ".svg"))
		inputs = append(inputs, recordInput{"svg-" + strings.ReplaceAll(rel, string(filepath.Separator), "-"), func(t *testing.T) *Document {
			doc, err := OpenSVGFile(p)
			if err != nil {
				t.Skipf("open: %v", err)
			}
			return doc
		}})
	}
	// Generated SVG documents, for the Rust port of the SVG draw. The source
	// of each is written next to its recording.
	for name, src := range svgDrawDocs() {
		name, src := "svgx-"+name, []byte(src)
		inputs = append(inputs, recordInput{name, func(t *testing.T) *Document {
			if err := os.WriteFile(filepath.Join(outDir, name+".svg"), src, 0o644); err != nil {
				t.Fatal(err)
			}
			doc, err := OpenSVGBytes(src)
			if err != nil {
				t.Fatalf("open: %v", err)
			}
			return doc
		}})
	}
	// From the file, not through a loopback server as the golden test does:
	// the recorder must also run where local sockets are not permitted.
	inputs = append(inputs, recordInput{"htmldoc", func(t *testing.T) *Document {
		doc, err := OpenHTMLFile(filepath.Join(htmlDocDir, "index.html"), WithDefaultPaged(), WithBundledFonts())
		if err != nil {
			t.Fatalf("OpenHTMLFile: %v", err)
		}
		return doc
	}})

	if only := os.Getenv("OMNIDOC_RECORD_ONLY"); only != "" {
		prefixes := strings.Split(only, ",")
		inputs = slices.DeleteFunc(inputs, func(in recordInput) bool {
			return !slices.ContainsFunc(prefixes, func(p string) bool { return strings.HasPrefix(in.name, p) })
		})
	}

	var manifest []string
	for _, in := range inputs {
		t.Run(in.name, func(t *testing.T) {
			doc := in.open(t)
			maxPages := recordMaxPages
			if in.name == "htmldoc" {
				maxPages = doc.PageCount() // the showcase exercises a different feature set on each page
			}
			for i := 0; i < doc.PageCount() && i < maxPages; i++ {
				name := fmt.Sprintf("%s-p%d", in.name, i+1)
				line, err := recordPage(doc, i, filepath.Join(outDir, name))
				if err != nil {
					t.Errorf("%s: %v", name, err)
					continue
				}
				manifest = append(manifest, name+"\t"+line)
			}
		})
	}
	sort.Strings(manifest)
	if err := os.WriteFile(filepath.Join(outDir, "manifest.tsv"), []byte(strings.Join(manifest, "\n")+"\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	t.Logf("recorded %d pages to %s", len(manifest), outDir)
}

// recordPage records page index of doc to base.odr / base.png and returns the
// manifest fields after the name.
func recordPage(doc *Document, index int, base string) (string, error) {
	vp, ok := doc.r.(vectorPages)
	if !ok {
		return "", fmt.Errorf("%s documents cannot paint onto a Device", doc.format)
	}
	wPt, hPt, err := doc.r.pageSize(index)
	if err != nil {
		return "", err
	}
	scale := recordDPI / 72.0
	w, h := int(math.Ceil(wPt*scale)), int(math.Ceil(hPt*scale))
	if w <= 0 || h <= 0 || w > 0xFFFF || h > 0xFFFF {
		return "", fmt.Errorf("page size %dx%d out of range", w, h)
	}
	opts := RasterOptions{DPI: recordDPI, BundledFonts: true}
	bg := color.RGBA{0xFF, 0xFF, 0xFF, 0xFF}

	paint := func(s *recState) (*image.RGBA, error) {
		img := image.NewRGBA(image.Rect(0, 0, w, h))
		draw.Draw(img, img.Bounds(), image.NewUniform(bg), image.Point{}, draw.Src)
		dev := &recDevice{inner: raster.New(img), s: s}
		if err := vp.paintVector(context.Background(), index, dev, scale, opts); err != nil {
			return nil, err
		}
		return img, nil
	}

	f, err := os.Create(base + ".odr")
	if err != nil {
		return "", err
	}
	defer f.Close()
	s := &recState{out: bufio.NewWriterSize(f, 1<<20), masks: map[*image.Alpha]int32{}}
	_, _ = s.out.WriteString("ODRV1\x00")
	s.u32(uint32(w))
	s.u32(uint32(h))
	s.rgba(bg)
	img, err := paint(s)
	if err != nil {
		return "", err
	}
	s.u8(opEnd)
	if err := s.out.Flush(); err != nil {
		return "", err
	}

	pf, err := os.Create(base + ".png")
	if err != nil {
		return "", err
	}
	defer pf.Close()
	if err := png.Encode(pf, img); err != nil {
		return "", err
	}

	times := make([]time.Duration, 0, recordTimings)
	for range recordTimings {
		ts := &recState{masks: map[*image.Alpha]int32{}}
		if _, err := paint(ts); err != nil {
			return "", err
		}
		times = append(times, ts.dev)
	}
	sort.Slice(times, func(a, b int) bool { return times[a] < times[b] })
	med := times[len(times)/2]
	return fmt.Sprintf("%d\t%d\t%d\t%.3f", w, h, s.ops, float64(med.Microseconds())/1000), nil
}
