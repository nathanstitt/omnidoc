package omnidoc

// Differential cases for the Rust Document API (rust/crates/omnidoc): open
// (HTML and PDF), PageCount, PageSize, RasterizePage with the fit options,
// RasterizePages, and the errors of each. The transcript of each case is
// text; the rasters are compared by pixel.
//
//	OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/omnidoc -run TestRecordDocument

import (
	"bufio"
	"encoding/binary"
	"fmt"
	"image"
	"image/color"
	"image/draw"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/nathanstitt/omnidoc/testdata/gen"
)

// docCase is one open; Kind is how the Rust test opens it.
type docCase struct {
	name string
	kind string // "bytes", "html-bytes", "html-file", "open"
	data []byte
	path string // for html-file and open, from the repository root
	opts string // the open options, as the Rust test reads them
}

func docOpenOptions(spec string) []OpenOption {
	var o []OpenOption
	for _, f := range strings.Fields(spec) {
		switch {
		case f == "paged":
			o = append(o, WithDefaultPaged())
		case f == "print":
			o = append(o, WithPrintMedia())
		case strings.HasPrefix(f, "page="):
			var w, h float64
			_, _ = fmt.Sscanf(f, "page=%gx%g", &w, &h)
			o = append(o, WithPageSize(w, h))
		case strings.HasPrefix(f, "viewport="):
			var w float64
			_, _ = fmt.Sscanf(f, "viewport=%g", &w)
			o = append(o, WithViewportWidth(w))
		}
	}
	return o
}

var docRasterOptions = []struct {
	spec string
	opts RasterOptions
}{
	{"dpi=30", RasterOptions{DPI: 30}},
	{"maxw=120", RasterOptions{MaxWidthPx: 120}},
	{"maxw=90 maxh=50 dpi=300", RasterOptions{MaxWidthPx: 90, MaxHeightPx: 50, DPI: 300}},
	{"maxh=37 dpi=20", RasterOptions{MaxHeightPx: 37, DPI: 20}},
	{"dpi=12 bg", RasterOptions{DPI: 12, Background: color.RGBA{200, 30, 30, 255}}},
	{"dpi=9000", RasterOptions{DPI: 9000}},
}

func toRGBA(img image.Image) *image.RGBA {
	if m, ok := img.(*image.RGBA); ok && m.Rect.Min == (image.Point{}) {
		return m
	}
	b := img.Bounds()
	m := image.NewRGBA(image.Rect(0, 0, b.Dx(), b.Dy()))
	draw.Draw(m, m.Rect, img, b.Min, draw.Src)
	return m
}

func TestRecordDocument(t *testing.T) {
	dir := os.Getenv("OMNIDOC_RECORD_DIR")
	if dir == "" {
		t.Skip("set OMNIDOC_RECORD_DIR to record the Document API")
	}
	root := filepath.Join("..", "..")
	var cases []docCase
	for _, f := range gen.Core {
		cases = append(cases, docCase{name: "core/" + f.Name, kind: "bytes", data: f.Bytes()})
		if f.Name == "rotated" {
			b := f.Bytes()
			for _, r := range []string{"180", "270"} {
				cases = append(cases, docCase{name: "core/rotated-" + r, kind: "bytes", data: []byte(strings.Replace(string(b), "/Rotate 90", "/Rotate "+r, 1))})
			}
		}
	}
	pdfs, _ := filepath.Glob(filepath.Join(root, "testdata", "external", "pdf", "*.pdf"))
	for _, p := range pdfs {
		rel, _ := filepath.Rel(root, p)
		cases = append(cases, docCase{name: rel, kind: "open", path: rel})
	}
	showcase := "testdata/htmldoc/index.html"
	for _, o := range []string{"", "paged", "page=400x300", "viewport=600", "print paged"} {
		cases = append(cases, docCase{name: "showcase " + o, kind: "html-file", path: showcase, opts: o})
	}
	cases = append(cases, docCase{name: "showcase open", kind: "open", path: showcase})
	htmls := map[string]string{
		"canvas":      `<html style="background:#204060"><body style="margin:0"><div style="width:100px;height:50px;background:yellow"></div></body></html>`,
		"body-bg":     `<body style="background:rgb(10,200,10);margin:10px"><p>Hello</p></body>`,
		"translucent": `<body style="background:rgba(0,0,255,0.5)"><p>x</p></body>`,
		"page-size":   `<style>@page { size: 300px 200px; margin: 10px }</style><p>one</p><p style="break-before:page">two</p><p style="break-before:page">three</p>`,
		"empty":       ``,
		"text":        `<p style="font: 20px sans-serif">The quick brown fox jumps over the lazy dog.</p>`,
		"tall":        `<div style="height:5000px;background:linear-gradient(red,blue)"></div>`,
		"wide":        `<div style="width:30000px;height:10px;background:green"></div>`,
		"deep":        strings.Repeat("<div>", 600) + "x",
		"zero":        `<style>html,body{margin:0;height:0;overflow:hidden}</style>`,
	}
	for _, name := range []string{"canvas", "body-bg", "translucent", "page-size", "empty", "text", "tall", "wide", "deep", "zero"} {
		for _, o := range []string{"", "paged", "page=200x100", "page=150x90"} {
			cases = append(cases, docCase{name: "html/" + name + " " + o, kind: "html-bytes", data: []byte(htmls[name]), opts: o})
		}
	}
	cases = append(cases,
		docCase{name: "bytes/garbage", kind: "bytes", data: []byte("not a document")},
		docCase{name: "bytes/empty", kind: "bytes", data: nil},
		docCase{name: "bytes/html", kind: "bytes", data: []byte("<html><body><p>hi</p></body></html>")},
		docCase{name: "bytes/bad-pdf", kind: "bytes", data: []byte("%PDF-1.4\nthis is not a pdf")},
	)

	f, err := os.Create(filepath.Join(dir, "document-cases.bin"))
	if err != nil {
		t.Fatal(err)
	}
	w := bufio.NewWriter(f)
	put := func(v any) { _ = binary.Write(w, binary.LittleEndian, v) }
	bytesOut := func(b []byte) { put(uint32(len(b))); _, _ = w.Write(b) }
	put(uint32(len(cases)))
	images := 0
	for _, c := range cases {
		bytesOut([]byte(c.name))
		bytesOut([]byte(c.kind))
		bytesOut(c.data)
		bytesOut([]byte(c.path))
		bytesOut([]byte(c.opts))
		var tr strings.Builder
		var rasters []*image.RGBA
		opts := append([]OpenOption{WithLogf(func(string, ...any) {})}, docOpenOptions(c.opts)...)
		var doc *Document
		switch c.kind {
		case "bytes":
			doc, err = OpenBytes(c.data, opts...)
		case "html-bytes":
			doc, err = OpenHTMLBytes(c.data, opts...)
		case "html-file":
			doc, err = OpenHTMLFile(filepath.Join(root, c.path), opts...)
		case "open":
			doc, err = Open(filepath.Join(root, c.path), opts...)
		}
		if err != nil {
			fmt.Fprintf(&tr, "open: %v\n", err)
		} else {
			n := doc.PageCount()
			fmt.Fprintf(&tr, "format %q, %d pages\n", doc.Format(), n)
			for i := 0; i <= min(n, 2); i++ {
				wpt, hpt, err := doc.PageSize(i)
				fmt.Fprintf(&tr, "page %d size %g x %g: %v\n", i, wpt, hpt, err)
				for _, ro := range docRasterOptions {
					img, err := doc.RasterizePage(t.Context(), i, ro.opts)
					if err != nil {
						fmt.Fprintf(&tr, "  raster %s: %v\n", ro.spec, err)
						continue
					}
					m := toRGBA(img)
					fmt.Fprintf(&tr, "  raster %s: %dx%d\n", ro.spec, m.Rect.Dx(), m.Rect.Dy())
					rasters = append(rasters, m)
				}
			}
			if wpt, hpt, err := doc.PageSize(0); err == nil && wpt*hpt <= 40000 {
				img, err := doc.RasterizePage(t.Context(), 0, RasterOptions{})
				if err != nil {
					fmt.Fprintf(&tr, "default raster: %v\n", err)
				} else {
					fmt.Fprintf(&tr, "default raster: %dx%d\n", img.Bounds().Dx(), img.Bounds().Dy())
				}
			}
			res := doc.RasterizePages(t.Context(), []int{0, n, 0}, RasterOptions{DPI: 10, Workers: 2})
			for _, r := range res {
				if r.Err != nil {
					fmt.Fprintf(&tr, "pages %d: %v\n", r.Index, r.Err)
				} else {
					fmt.Fprintf(&tr, "pages %d: %dx%d\n", r.Index, r.Image.Bounds().Dx(), r.Image.Bounds().Dy())
				}
			}
		}
		bytesOut([]byte(tr.String()))
		put(uint32(len(rasters)))
		for _, m := range rasters {
			put([2]uint32{uint32(m.Rect.Dx()), uint32(m.Rect.Dy())})
			bytesOut(m.Pix)
			images++
		}
	}
	if err := w.Flush(); err != nil {
		t.Fatal(err)
	}
	if err := f.Close(); err != nil {
		t.Fatal(err)
	}
	t.Logf("document-cases.bin: %d cases, %d rasters", len(cases), images)
}
