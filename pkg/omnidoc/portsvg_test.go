package omnidoc

// The recording of the SVG writer for the differential test of the Rust
// port (rust/crates/omnidoc/tests/svgwrite.rs). Run with
// OMNIDOC_RECORD_DIR set; the PDF inputs are the recorded content fixtures
// in $OMNIDOC_RECORD_DIR/content.

import (
	"bufio"
	"bytes"
	"context"
	"encoding/binary"
	"fmt"
	"image/color"
	"os"
	"path/filepath"
	"sort"
	"strings"
	"testing"

	"github.com/nathanstitt/omnidoc/pkg/resource"
)

type portSVGCase struct {
	name   string
	format Format
	path   string // relative to the repository root; empty for inline data
	data   []byte
}

// portSVGInline are crafted documents for the parts of the writer that the
// files do not reach.
var portSVGInline = map[string]string{
	"canvas-translucent": `<body style="background: rgba(255,0,0,0.5)"><p>x</p></body>`,
	"canvas-opaque":      `<body style="background: #3366cc"><p>y</p></body>`,
	"text-escapes":       `<p>a\b &lt;c&gt; &amp; "q" 'r' &#1; s&shy;t</p>`,
	"css-paint": `<div style="width:80px;height:40px;background:linear-gradient(90deg,red,rgba(0,0,255,0.5))"></div>` +
		`<div style="width:80px;height:40px;background:radial-gradient(circle at 30% 40%,yellow,green)"></div>` +
		`<div style="width:80px;height:40px;background:repeating-linear-gradient(45deg,#000 0 5px,#fff 5px 10px)"></div>` +
		`<div style="width:60px;height:30px;border-radius:10px;overflow:hidden;box-shadow:3px 3px 4px rgba(0,0,0,.5)"><p>clip</p></div>` +
		`<div style="opacity:.5;mix-blend-mode:multiply;border:2px dashed blue;transform:rotate(10deg)">blend</div>`,
	"svg-paint": `<svg xmlns="http://www.w3.org/2000/svg" width="200" height="120">` +
		`<defs><clipPath id="two"><rect width="40" height="40"/><circle cx="60" cy="20" r="15"/></clipPath>` +
		`<clipPath id="none"></clipPath>` +
		`<mask id="m"><rect width="200" height="120" fill="white" opacity=".5"/></mask>` +
		`<filter id="f"><feGaussianBlur stdDeviation="2"/></filter>` +
		`<radialGradient id="rg" fx=".2" fy=".2" fr=".1"><stop offset="0" stop-color="red"/><stop offset="1" stop-color="blue" stop-opacity=".5"/></radialGradient>` +
		`<linearGradient id="lg" spreadMethod="reflect" x2=".3"><stop offset="0" stop-color="#0f0"/><stop offset="1" stop-color="#00f"/></linearGradient></defs>` +
		`<rect width="100" height="50" fill="orange" clip-path="url(#two)"/>` +
		`<rect x="100" width="50" height="50" fill="purple" clip-path="url(#none)"/>` +
		`<rect y="60" width="60" height="50" fill="url(#rg)" mask="url(#m)"/>` +
		`<rect x="70" y="60" width="60" height="50" fill="url(#lg)" stroke="black" stroke-width="3" stroke-dasharray="4 2" stroke-linejoin="bevel"/>` +
		`<circle cx="160" cy="85" r="20" fill="teal" filter="url(#f)" style="mix-blend-mode:screen"/>` +
		`<text x="5" y="115" font-size="10">svg &amp; text</text></svg>`,
}

func portSVGCases(t *testing.T, recordDir string) []portSVGCase {
	var cases []portSVGCase
	names := make([]string, 0, len(portSVGInline))
	for n := range portSVGInline {
		names = append(names, n)
	}
	sort.Strings(names)
	for _, n := range names {
		cases = append(cases, portSVGCase{name: "inline/" + n, format: FormatHTML, data: []byte(portSVGInline[n])})
	}
	glob := func(pattern string, format Format) {
		files, err := filepath.Glob(pattern)
		if err != nil {
			t.Fatal(err)
		}
		sort.Strings(files)
		for _, f := range files {
			rel, err := filepath.Rel("../..", f)
			if err != nil {
				t.Fatal(err)
			}
			cases = append(cases, portSVGCase{name: rel, format: format, path: rel})
		}
	}
	glob("../../testdata/htmldoc/*.html", FormatHTML)
	glob("../../testdata/svg/resvg/*/*.svg", FormatSVG)
	glob("../../testdata/svg/resvg/*/*/*.svg", FormatSVG)
	glob("../../testdata/external/pdf/*.pdf", FormatPDF)
	files, err := filepath.Glob(filepath.Join(recordDir, "content", "*.pdf"))
	if err != nil {
		t.Fatal(err)
	}
	sort.Strings(files)
	for _, f := range files {
		cases = append(cases, portSVGCase{name: "content/" + filepath.Base(f), format: FormatPDF, path: "content/" + filepath.Base(f)})
	}
	return cases
}

// portSVGVariants are the option sets of each page.
var portSVGVariants = []SVGOptions{
	{BundledFonts: true},
	{BundledFonts: true, Scale: 1.5, Background: color.NRGBA{R: 10, G: 20, B: 30, A: 255}, Title: `T & "x" <y> \ 'q'`},
}

func TestRecordSVGWrite(t *testing.T) {
	dir := os.Getenv("OMNIDOC_RECORD_DIR")
	if dir == "" {
		t.Skip("OMNIDOC_RECORD_DIR is not set")
	}
	cases := portSVGCases(t, dir)
	f, err := os.Create(filepath.Join(dir, "svgwrite.bin"))
	if err != nil {
		t.Fatal(err)
	}
	w := bufio.NewWriter(f)
	put := func(v any) { _ = binary.Write(w, binary.LittleEndian, v) }
	bytesOut := func(b []byte) { put(uint32(len(b))); _, _ = w.Write(b) }
	type run struct {
		c       portSVGCase
		page    int
		variant int
		tr      string
	}
	var runs []run
	for i, c := range cases {
		data := c.data
		var loader resource.ResourceLoader
		if c.path != "" {
			p := filepath.Join("../..", c.path)
			if strings.HasPrefix(c.path, "content/") {
				p = filepath.Join(dir, c.path)
			}
			if data, err = os.ReadFile(p); err != nil {
				t.Fatal(err)
			}
			loader = resource.DirLoader{Base: filepath.Dir(p)}
		}
		opts := []OpenOption{WithBundledFonts(), WithLogf(func(string, ...any) {})}
		if loader != nil {
			opts = append(opts, WithResourceLoader(loader))
		}
		doc, err := OpenBytesAs(c.format, data, opts...)
		if err != nil {
			runs = append(runs, run{c, 0, 0, fmt.Sprintf("open: %v\n", err)})
			continue
		}
		pages := []int{0}
		if doc.PageCount() > 1 {
			pages = append(pages, 1)
		}
		if i == 0 {
			pages = append(pages, 99)
		}
		for _, page := range pages {
			for v, o := range portSVGVariants {
				if page != 0 && v != 0 {
					continue
				}
				var tr strings.Builder
				var out bytes.Buffer
				o.Logf = func(f string, a ...any) { fmt.Fprintf(&tr, "log %q\n", fmt.Sprintf(f, a...)) }
				err := doc.WriteSVG(context.Background(), &out, page, o)
				if err != nil {
					fmt.Fprintf(&tr, "error %q\n", err.Error())
				}
				runs = append(runs, run{c, page, v, out.String() + "\x00" + tr.String()})
			}
		}
	}
	put(uint32(len(runs)))
	for _, r := range runs {
		bytesOut([]byte(r.c.name))
		bytesOut([]byte(r.c.format))
		bytesOut([]byte(r.c.path))
		bytesOut(r.c.data)
		put(uint32(r.page))
		put(uint32(r.variant))
		bytesOut([]byte(r.tr))
	}
	if err := w.Flush(); err != nil {
		t.Fatal(err)
	}
	if err := f.Close(); err != nil {
		t.Fatal(err)
	}
	t.Logf("svgwrite.bin: %d runs of %d documents", len(runs), len(cases))
}
