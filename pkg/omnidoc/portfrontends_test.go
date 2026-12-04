package omnidoc

// Differential cases for the Rust text, CSV, TSV, image and SVG frontends
// (rust/crates/omnidoc). Each case opens bytes as one format through
// OpenBytesAs and records the generated HTML (text, CSV, TSV), the open
// error or the page count and sizes, and the rasters of the first page.
//
//	OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/omnidoc -run TestRecordFrontends

import (
	"bufio"
	"bytes"
	"compress/gzip"
	"encoding/binary"
	"fmt"
	"image"
	"image/color"
	"image/gif"
	"image/jpeg"
	"image/png"
	"os"
	"path/filepath"
	"sort"
	"strings"
	"testing"

	genheif "github.com/nathanstitt/omnidoc/testdata/gen/heif"
)

type frontendCase struct {
	name   string
	format Format
	data   []byte
}

func frontendImages(t *testing.T, root string) []frontendCase {
	read := func(p string) []byte {
		b, err := os.ReadFile(filepath.Join(root, p))
		if err != nil {
			t.Fatal(err)
		}
		return b
	}
	var cases []frontendCase
	add := func(name string, f Format, data []byte) {
		cases = append(cases, frontendCase{name, f, data})
	}
	files := map[string]Format{
		"testdata/htmldoc/img/quad.png":          FormatPNG,
		"testdata/htmldoc/img/tile.png":          FormatPNG,
		"testdata/htmldoc/img/photo.jpg":         FormatJPEG,
		"testdata/htmldoc/img/crop-west.jpg":     FormatJPEG,
		"testdata/htmldoc/img/quad.webp":         FormatWebP,
		"testdata/htmldoc/img/quad.heic":         FormatHEIC,
		"pkg/heif/testdata/sips-quad-64x48.heic": FormatHEIC,
		"testdata/htmldoc/img/icon.gif":          FormatPNG,
	}
	var names []string
	for p := range files {
		names = append(names, p)
	}
	sort.Strings(names)
	for _, p := range names {
		data := read(p)
		f := files[p]
		add(p, f, data)
		// Damaged headers: each prefix of the first 64 bytes, and a few
		// changed bytes.
		for _, n := range []int{0, 1, 2, 4, 8, 12, 16, 20, 24, 26, 29, 30, 33, 40, 50, 64, 100, 300} {
			if n < len(data) {
				add(fmt.Sprintf("%s[:%d]", p, n), f, data[:n])
			}
		}
		for _, i := range []int{12, 16, 20, 23, 25, 28, 29, 32} {
			if i < len(data) {
				b := bytes.Clone(data)
				b[i] ^= 0xff
				add(fmt.Sprintf("%s^%d", p, i), f, b)
			}
		}
	}
	// PNGs of each colour type and depth.
	r := image.Rect(0, 0, 13, 7)
	pngOf := func(m image.Image) []byte {
		var b bytes.Buffer
		if err := png.Encode(&b, m); err != nil {
			t.Fatal(err)
		}
		return b.Bytes()
	}
	fill := func(set func(x, y int)) {
		for y := 0; y < 7; y++ {
			for x := 0; x < 13; x++ {
				set(x, y)
			}
		}
	}
	gray, gray16, rgba, nrgba, rgba64 := image.NewGray(r), image.NewGray16(r), image.NewRGBA(r), image.NewNRGBA(r), image.NewNRGBA64(r)
	pal := image.NewPaletted(r, color.Palette{color.RGBA{0, 0, 0, 0}, color.RGBA{255, 0, 0, 255}, color.RGBA{0, 0, 255, 255}})
	fill(func(x, y int) {
		gray.SetGray(x, y, color.Gray{uint8(x * 19)})
		gray16.SetGray16(x, y, color.Gray16{uint16(y * 9000)})
		rgba.SetRGBA(x, y, color.RGBA{uint8(x * 19), uint8(y * 30), 90, 255})
		nrgba.SetNRGBA(x, y, color.NRGBA{200, uint8(x * 19), 0, uint8(y * 36)})
		rgba64.SetNRGBA64(x, y, color.NRGBA64{9000, uint16(x * 5000), 100, uint16(y * 9000)})
		pal.SetColorIndex(x, y, uint8((x+y)%3))
	})
	for name, m := range map[string]image.Image{"gray": gray, "gray16": gray16, "rgba": rgba, "nrgba": nrgba, "nrgba64": rgba64, "paletted": pal} {
		add("generated/png-"+name, FormatPNG, pngOf(m))
	}
	var jb bytes.Buffer
	_ = jpeg.Encode(&jb, gray, nil)
	add("generated/jpeg-gray", FormatJPEG, jb.Bytes())
	var gb bytes.Buffer
	_ = gif.Encode(&gb, pal, nil)
	add("generated/gif-as-png", FormatPNG, gb.Bytes())
	// An animated WebP: the VP8X animation flag.
	add("generated/webp-animated", FormatWebP, []byte("RIFF\x16\x00\x00\x00WEBPVP8X\x0a\x00\x00\x00\x02\x00\x00\x00\x09\x00\x00\x09\x00\x00"))
	add("generated/webp-vp8x-still", FormatWebP, []byte("RIFF\x16\x00\x00\x00WEBPVP8X\x0a\x00\x00\x00\x00\x00\x00\x00\x09\x00\x00\x09\x00\x00"))
	add("generated/webp-not-key-frame", FormatWebP, []byte("RIFF\x16\x00\x00\x00WEBPVP8 \x0a\x00\x00\x00\x01\x00\x00\x9d\x01\x2a\x09\x00\x09\x00"))
	add("generated/jpeg-zero-width", FormatJPEG, []byte("\xff\xd8\xff\xc0\x00\x0b\x08\x00\x05\x00\x00\x01\x01\x11\x00\xff\xda\x00\x02"))
	// A HEIF file whose primary image has no size.
	{
		data := read("testdata/gen/heif/payloads/x265-96x80-qp49-cbcr.hevc")
		hvcc, payload := genheif.HvcCFromAnnexB(data)
		ok := &genheif.File{Primary: 1, Items: []genheif.Item{{ID: 1, Type: "hvc1", Data: payload, Props: []genheif.Prop{genheif.Ispe(96, 80), genheif.HvcC(hvcc)}}}}
		add("generated/heic", FormatHEIC, ok.Build())
		nosize := &genheif.File{Primary: 1, Items: []genheif.Item{{ID: 1, Type: "hvc1", Data: payload, Props: []genheif.Prop{genheif.HvcC(hvcc)}}}}
		add("generated/heic-no-ispe", FormatHEIC, nosize.Build())
		zero := &genheif.File{Primary: 1, Items: []genheif.Item{{ID: 1, Type: "hvc1", Data: payload, Props: []genheif.Prop{genheif.Ispe(0, 80), genheif.HvcC(hvcc)}}}}
		add("generated/heic-zero-width", FormatHEIC, zero.Build())
	}
	// A PNG with a zero width (invalid) and with a chunk before IHDR.
	p := pngOf(gray)
	b := bytes.Clone(p)
	copy(b[16:20], []byte{0, 0, 0, 0})
	add("generated/png-zero-width", FormatPNG, b)
	add("generated/png-text-first", FormatPNG, append(append(bytes.Clone(p[:8]), []byte("\x00\x00\x00\x00IEND\xaeB`\x82")...), p[8:]...))
	add("generated/not-an-image", FormatPNG, []byte("hello"))
	return cases
}

func frontendTexts() []frontendCase {
	var cases []frontendCase
	texts := []string{
		"", "plain", "\xef\xbb\xbfbom", "a\r\nb\rc\nd", "<b>&amp;</b> > <", "bad \xff\xfe utf8 \xc3", "\xe2\x82", "tabs\tand  spaces\n\n\nend\n",
		strings.Repeat("long line ", 200), "über ✓ 漢字 🎉", "\r", "\r\n\r\n", "a\x00b",
	}
	for i, s := range texts {
		cases = append(cases, frontendCase{fmt.Sprintf("text/%d", i), FormatText, []byte(s)})
	}
	csvs := []string{
		"", "a,b,c\n1,2,3\n", "a,b\n1\n1,2,3\n", "\xef\xbb\xbfh1,h2\nx,y", "\"q,1\",\"q\"\"2\"\n",
		"\"multi\nline\",x\n", "a\"b,c\n", "\"a\"b\",c\n", "\"unterminated,x\ny\n", "a,b\r\nc,d\r\n", "a,b\r",
		"\n\n\na\n\n", "<tag>,&\n", " lead , trail \n", "x,\"\"\n", "\"\",\"\"\n", ",,\n,\n", "a\rb,c\n", "\"a\r\nb\",c\r\n",
		"a\tb\tc\n1\t2\n", "\"quoted\"\"\",end", "\xff,\xfe\n", "\"x\"\n\"y\"", "\"",
	}
	for i, s := range csvs {
		cases = append(cases, frontendCase{fmt.Sprintf("csv/%d", i), FormatCSV, []byte(s)})
		cases = append(cases, frontendCase{fmt.Sprintf("tsv/%d", i), FormatTSV, []byte(strings.ReplaceAll(s, ",", "\t"))})
	}
	return cases
}

func frontendSVGs(t *testing.T, root string) []frontendCase {
	var cases []frontendCase
	files, _ := filepath.Glob(filepath.Join(root, "testdata", "svg", "resvg", "*", "*", "*.svg"))
	sort.Strings(files)
	for i, p := range files {
		if i%9 != 0 {
			continue
		}
		data, err := os.ReadFile(p)
		if err != nil {
			t.Fatal(err)
		}
		rel, _ := filepath.Rel(root, p)
		cases = append(cases, frontendCase{rel, FormatSVG, data})
		if i%27 == 0 {
			var b bytes.Buffer
			w := gzip.NewWriter(&b)
			_, _ = w.Write(data)
			_ = w.Close()
			cases = append(cases, frontendCase{rel + ".svgz", FormatSVG, b.Bytes()})
			cases = append(cases, frontendCase{rel + ".svgz-truncated", FormatSVG, b.Bytes()[:b.Len()/2]})
		}
	}
	{
		var b bytes.Buffer
		w := gzip.NewWriter(&b)
		_, _ = w.Write(make([]byte, svgzMaxSize+10))
		_ = w.Close()
		cases = append(cases, frontendCase{"svg/svgz-too-large", FormatSVG, b.Bytes()})
	}
	cases = append(cases,
		frontendCase{"svg/not-xml", FormatSVG, []byte("not xml <")},
		frontendCase{"svg/empty", FormatSVG, nil},
		frontendCase{"svg/gzip-header-only", FormatSVG, []byte{0x1f, 0x8b}},
		frontendCase{"svg/no-size", FormatSVG, []byte(`<svg xmlns="http://www.w3.org/2000/svg"><rect width="10" height="10"/></svg>`)},
		frontendCase{"svg/viewbox", FormatSVG, []byte(`<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 50 20"><circle cx="10" cy="10" r="8" fill="red"/></svg>`)},
		frontendCase{"svg/not-svg-root", FormatSVG, []byte(`<html><body/></html>`)},
	)
	return cases
}

func TestRecordFrontends(t *testing.T) {
	dir := os.Getenv("OMNIDOC_RECORD_DIR")
	if dir == "" {
		t.Skip("set OMNIDOC_RECORD_DIR to record the frontends")
	}
	root := filepath.Join("..", "..")
	cases := append(frontendTexts(), frontendImages(t, root)...)
	cases = append(cases, frontendSVGs(t, root)...)

	f, err := os.Create(filepath.Join(dir, "frontend-cases.bin"))
	if err != nil {
		t.Fatal(err)
	}
	w := bufio.NewWriter(f)
	put := func(v any) { _ = binary.Write(w, binary.LittleEndian, v) }
	bytesOut := func(b []byte) { put(uint32(len(b))); _, _ = w.Write(b) }
	put(uint32(len(cases)))
	rasters := 0
	for _, c := range cases {
		bytesOut([]byte(c.name))
		bytesOut([]byte(c.format))
		bytesOut(c.data)
		var tr strings.Builder
		switch c.format {
		case FormatText:
			fmt.Fprintf(&tr, "html %q\n", textToHTML(c.data))
		case FormatCSV, FormatTSV:
			comma := ','
			if c.format == FormatTSV {
				comma = '\t'
			}
			rows, err := parseSeparatedValues(c.data, comma)
			if err != nil {
				fmt.Fprintf(&tr, "rows: %v\n", err)
			} else {
				fmt.Fprintf(&tr, "html %q\n", rowsToHTML(rows))
			}
		}
		doc, err := OpenBytesAs(c.format, c.data, WithLogf(func(string, ...any) {}))
		var images []*image.RGBA
		if err != nil {
			fmt.Fprintf(&tr, "open: %v\n", err)
		} else {
			n := doc.PageCount()
			fmt.Fprintf(&tr, "format %q, %d pages\n", doc.Format(), n)
			for i := 0; i < min(n, 2); i++ {
				wpt, hpt, _ := doc.PageSize(i)
				fmt.Fprintf(&tr, "page %d size %g x %g\n", i, wpt, hpt)
			}
			for _, ro := range []RasterOptions{{MaxWidthPx: 160, MaxHeightPx: 160}, {DPI: 20}} {
				img, err := doc.RasterizePage(t.Context(), 0, ro)
				if err != nil {
					fmt.Fprintf(&tr, "raster: %v\n", err)
					continue
				}
				m := toRGBA(img)
				fmt.Fprintf(&tr, "raster %dx%d\n", m.Rect.Dx(), m.Rect.Dy())
				images = append(images, m)
			}
		}
		bytesOut([]byte(tr.String()))
		put(uint32(len(images)))
		for _, m := range images {
			put([2]uint32{uint32(m.Rect.Dx()), uint32(m.Rect.Dy())})
			bytesOut(m.Pix)
			rasters++
		}
	}
	if err := w.Flush(); err != nil {
		t.Fatal(err)
	}
	if err := f.Close(); err != nil {
		t.Fatal(err)
	}
	t.Logf("frontend-cases.bin: %d cases, %d rasters", len(cases), rasters)
}
