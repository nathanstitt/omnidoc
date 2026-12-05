package omnidoc

// The recording of the PDF writer for the differential test of the Rust
// port (rust/crates/omnidoc/tests/pdfwrite.rs). Run with
// OMNIDOC_RECORD_DIR set.

import (
	"bufio"
	"bytes"
	"context"
	"encoding/binary"
	"fmt"
	"os"
	"path/filepath"
	"sort"
	"strings"
	"testing"

	"github.com/nathanstitt/omnidoc/pkg/resource"
)

// portPDFInline are crafted documents for the parts of the writer that the
// files do not reach.
var portPDFInline = map[string]string{
	"text-alpha": `<p style="color: rgba(0,0,255,0.5)">half</p><p style="color: red">full</p>`,
	"tall-items": `<div style="height:150px;background:#ccc"></div><p>after</p><div style="height:40px;border:3px solid red"></div>` +
		`<div style="box-shadow: 0 10px 0 5px blue; height: 30px; margin: 20px">s</div>`,
	"group-gradient": `<svg xmlns="http://www.w3.org/2000/svg" width="120" height="60">` +
		`<defs><linearGradient id="g"><stop offset="0" stop-color="red"/><stop offset="1" stop-color="blue" stop-opacity=".3"/></linearGradient>` +
		`<mask id="m" mask-type="alpha"><rect width="60" height="60" fill="red"/></mask></defs>` +
		`<g opacity=".5"><rect width="60" height="60" fill="url(#g)"/></g>` +
		`<rect x="60" width="60" height="60" fill="green" mask="url(#m)"/></svg>`,
	"many-glyphs": portPDFManyGlyphs(),
	"blank":       ``,
}

// portPDFManyGlyphs is a text with more than 256 distinct glyphs of one
// face, past the code space of a simple font.
func portPDFManyGlyphs() string {
	var b strings.Builder
	b.WriteString("<p>")
	for r := rune(0x21); r < 0x21+300; r++ {
		if r == '<' || r == '&' || (r >= 0x7f && r < 0xa1) {
			continue
		}
		b.WriteRune(r)
	}
	b.WriteString("</p>")
	return b.String()
}

// portPDFVariants are the option sets; the files of the SVG test suite use
// the first only.
var portPDFVariants = []PDFOptions{
	{},
	{PageWidthPt: 300, PageHeightPt: 200, MarginPt: 20, Title: `T & "x" (y) \ é`},
	{PageHeightPt: 100, MarginPt: -1},
}

// portPDFMaxBands is the most bands that a recorded run has.
const portPDFMaxBands = 40

// portPDFBands is about the number of bands of a run: the pages that a
// pinned height cuts, each in its height over the content height.
func portPDFBands(doc *Document, o PDFOptions) int {
	if o.PageHeightPt <= 0 {
		return 0
	}
	margin := o.MarginPt
	if margin == 0 {
		margin = defaultMarginPt
	} else if margin < 0 {
		margin = 0
	}
	content := o.PageHeightPt - 2*margin
	n := 0
	for i := 0; i < doc.PageCount(); i++ {
		_, h, err := doc.PageSize(i)
		if err != nil || content <= 0 {
			continue
		}
		n += int(h/content) + 1
	}
	return n
}

func TestRecordPDFWrite(t *testing.T) {
	dir := os.Getenv("OMNIDOC_RECORD_DIR")
	if dir == "" {
		t.Skip("OMNIDOC_RECORD_DIR is not set")
	}
	type pcase struct {
		name, path string
		format     Format
		sheets     []string
		data       []byte
		variants   int
	}
	var cases []pcase
	names := make([]string, 0, len(portPDFInline))
	for n := range portPDFInline {
		names = append(names, n)
	}
	sort.Strings(names)
	for _, n := range names {
		cases = append(cases, pcase{name: "pdf/" + n, format: FormatHTML, data: []byte(portPDFInline[n]), variants: len(portPDFVariants)})
	}
	for _, c := range portWriteCases(t) {
		if strings.HasPrefix(c.name, "fixed/") {
			continue
		}
		data := c.data
		if c.goData != nil {
			data = c.goData
		}
		// FEATURES.md is one page of some 9000 points: Go takes 11.7 GB
		// and writes 418 MB for the pinned variants (see below).
		v := len(portPDFVariants)
		if strings.Contains(c.name, "htmldoc") || c.name == "FEATURES.md" {
			v = 1
		}
		cases = append(cases, pcase{name: c.name, format: c.format, sheets: c.sheets, data: data, variants: v})
	}
	for _, c := range portSVGCases(t, dir) {
		if strings.HasPrefix(c.path, "content/") {
			continue
		}
		// The pinned page height cuts the long htmldoc page into some 200
		// bands, and each band holds every item of the page (Go and Rust;
		// PORTING.md): more than 200 MB for each run.
		v := 1
		if !strings.Contains(c.path, "/resvg/") && !strings.Contains(c.path, "htmldoc") {
			v = len(portPDFVariants)
		}
		cases = append(cases, pcase{name: c.name, path: c.path, format: c.format, data: c.data, variants: v})
	}

	// PDF_ONLY selects the cases whose name has the text, to measure one.
	if only := os.Getenv("PDF_ONLY"); only != "" {
		var keep []pcase
		for _, c := range cases {
			if strings.Contains(c.name, only) {
				keep = append(keep, c)
			}
		}
		cases = keep
	}
	f, err := os.Create(filepath.Join(dir, "pdfwrite.bin"))
	if err != nil {
		t.Fatal(err)
	}
	w := bufio.NewWriter(f)
	put := func(v any) { _ = binary.Write(w, binary.LittleEndian, v) }
	bytesOut := func(b []byte) { put(uint32(len(b))); _, _ = w.Write(b) }
	runs := 0
	for _, c := range cases {
		runs += c.variants
	}
	put(uint32(runs))
	for _, c := range cases {
		data := c.data
		var loader resource.ResourceLoader
		if c.path != "" {
			p := filepath.Join("../..", c.path)
			if data, err = os.ReadFile(p); err != nil {
				t.Fatal(err)
			}
			loader = resource.DirLoader{Base: filepath.Dir(p)}
		}
		if d, ok := strings.CutPrefix(c.name, "dir/"); ok {
			loader = resource.DirLoader{Base: filepath.Join("../../testdata", filepath.Dir(d))}
		}
		opts := []OpenOption{WithBundledFonts(), WithLogf(func(string, ...any) {})}
		if loader != nil {
			opts = append(opts, WithResourceLoader(loader))
		}
		if len(c.sheets) > 0 {
			opts = append(opts, WithSheets(c.sheets...))
		}
		doc, openErr := OpenBytesAs(c.format, data, opts...)
		for v := 0; v < c.variants; v++ {
			var tr strings.Builder
			var out bytes.Buffer
			if openErr != nil {
				fmt.Fprintf(&tr, "open: %v\n", openErr)
			} else if n := portPDFBands(doc, portPDFVariants[v]); n > portPDFMaxBands {
				// Go paints each item of a page on each band: a page cut
				// into many bands takes gigabytes (FEATURES.md: 11.7 GB).
				fmt.Fprintf(&tr, "skipped %d bands\n", n)
			} else {
				o := portPDFVariants[v]
				o.Workers = 1
				o.Logf = func(f string, a ...any) { fmt.Fprintf(&tr, "log %q\n", fmt.Sprintf(f, a...)) }
				if err := doc.WritePDF(context.Background(), &out, o); err != nil {
					fmt.Fprintf(&tr, "error %q\n", err.Error())
				}
			}
			bytesOut([]byte(c.name))
			bytesOut([]byte(c.format))
			bytesOut([]byte(c.path))
			bytesOut([]byte(strings.Join(c.sheets, "\x00")))
			put(uint32(len(c.sheets)))
			bytesOut(c.data)
			put(uint32(v))
			bytesOut(out.Bytes())
			bytesOut([]byte(tr.String()))
		}
	}
	if err := w.Flush(); err != nil {
		t.Fatal(err)
	}
	if err := f.Close(); err != nil {
		t.Fatal(err)
	}
	t.Logf("pdfwrite.bin: %d runs of %d documents", runs, len(cases))
}
