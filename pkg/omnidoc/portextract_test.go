package omnidoc

// The recording of the PDF structure extraction for the differential test of
// the Rust port (rust/crates/omnidoc/tests/extract.rs). Run with
// OMNIDOC_RECORD_DIR set.

import (
	"archive/zip"
	"bufio"
	"bytes"
	"context"
	"encoding/base64"
	"encoding/binary"
	"fmt"
	"image"
	"image/color"
	"image/png"
	"math"
	"os"
	"path/filepath"
	"sort"
	"strings"
	"testing"

	"github.com/nathanstitt/omnidoc/pkg/internal/extract"
	"github.com/nathanstitt/omnidoc/pkg/internal/layout/cssbox"
	"github.com/nathanstitt/omnidoc/pkg/pdf"
	"github.com/nathanstitt/omnidoc/pkg/resource"
)

// portExtractPNG is a data URI of a w×h PNG: a smooth gradient (a photo for
// the encoder choice), with a transparent corner when alpha is set.
func portExtractPNG(w, h int, alpha bool) string {
	img := image.NewNRGBA(image.Rect(0, 0, w, h))
	for y := 0; y < h; y++ {
		for x := 0; x < w; x++ {
			a := uint8(255)
			if alpha && x < w/2 && y < h/2 {
				a = 64
			}
			img.SetNRGBA(x, y, color.NRGBA{uint8(x * 255 / w), uint8(y * 255 / h), uint8((x + y) * 127 / (w + h)), a})
		}
	}
	var b bytes.Buffer
	_ = png.Encode(&b, img)
	return "data:image/png;base64," + base64.StdEncoding.EncodeToString(b.Bytes())
}

// portExtractHTML are crafted documents for the parts of the extraction that
// the files do not reach. Go writes each as a PDF, and the PDF is the input.
func portExtractHTML() map[string]string {
	photo := portExtractPNG(96, 64, false)
	clear := portExtractPNG(40, 40, true)
	flat := portExtractPNG(8, 8, false)
	return map[string]string{
		"lattice": `<style>td{border:1px solid black;padding:4px}</style><h1>Grid</h1><p>Before the table.</p>` +
			`<table style="border-collapse:collapse"><tr><td>a</td><td>b</td><td>c</td></tr>` +
			`<tr><td colspan="2">wide cell</td><td>x</td></tr><tr><td rowspan="2">tall</td><td>2</td><td>3</td></tr>` +
			`<tr><td>5</td><td>6</td></tr></table><p>After the table.</p>`,
		"stream": `<p>Prices</p><table style="border-spacing:48px 2px"><tr><td>Name</td><td>Qty</td><td>Price</td></tr>` +
			`<tr><td>Apple</td><td>3</td><td>1.20</td></tr><tr><td>Pear</td><td>10</td><td>0.80</td></tr>` +
			`<tr><td>Plum</td><td>7</td><td>2.10</td></tr></table><p>The end of the list of prices.</p>`,
		"columns": `<h2>Two columns</h2><div style="display:flex;gap:60px"><div style="width:240px"><p>` +
			strings.Repeat("Left column text runs on. ", 12) + `</p></div><div style="width:240px"><p>` +
			strings.Repeat("Right column words go here. ", 12) + `</p></div></div><p>Below both.</p>`,
		"lists": `<h1>Title</h1><h2>Section</h2><h3>Sub</h3><h4>Minor</h4><p>Intro paragraph with <b>bold</b> words.</p>` +
			`<ul><li>first</li><li>second item that is long enough to wrap onto the next line of the page when it is set</li></ul>` +
			`<ol><li>one</li><li>two</li></ol><ol type="a"><li>alpha</li><li>beta</li></ol><ol type="i"><li>roman</li></ol>` +
			`<p><b>All bold paragraph.</b></p><p><i>All italic paragraph.</i></p><p>etc. Fig. are not markers.</p>`,
		"rtl": `<p>שלום עולם and English</p><p dir="rtl">مرحبا بالعالم</p><p>mixed עברית text</p>`,
		"images": `<p>Photo:</p><img src="` + photo + `" width="192" height="128"><p>Clear:</p><img src="` + clear + `">` +
			`<p>Small:</p><img src="` + flat + `" width="1" height="1"><img src="` + flat + `" width="16" height="16">` +
			`<p>Rotated:</p><img src="` + photo + `" style="transform:rotate(90deg)" width="96" height="64">` +
			`<p>Flipped:</p><img src="` + photo + `" style="transform:scaleX(-1)" width="96" height="64">` +
			`<p>Tilted:</p><img src="` + photo + `" style="transform:rotate(20deg)" width="96" height="64">` +
			`<p>Clipped:</p><div style="width:60px;height:40px;overflow:hidden"><img src="` + photo + `" width="192" height="128"></div>` +
			`<p>Hidden:</p><div style="width:0;height:0;overflow:hidden"><img src="` + photo + `"></div>` +
			`<p>Faint:</p><img src="` + photo + `" style="opacity:0">`,
		"pictures-only": `<img src="` + photo + `" width="192" height="128"><img src="` + clear + `">`,
		"empty":         ``,
	}
}

// portExtractRawPDF is a PDF of one page: the content stream, the resource
// dictionary, the extra objects (numbered from 5) and extra page entries
// (which can start with a /MediaBox in place of the letter size).
// A content stream that starts with "/Filter" is written as given, with its
// dictionary.
func portExtractRawPDF(content, resources string, extra []string, pageExtra string) []byte {
	mediaBox := "/MediaBox [0 0 612 792]"
	if strings.HasPrefix(pageExtra, "/MediaBox") {
		mediaBox = ""
	}
	contentObj := fmt.Sprintf("<< /Length %d >>\nstream\n%s\nendstream", len(content), content)
	if strings.HasPrefix(content, "/Filter") {
		data := strings.TrimPrefix(content, "/Filter")
		contentObj = fmt.Sprintf("<< /Filter /FlateDecode /Length %d >>\nstream\n%s\nendstream", len(data), data)
	}
	objs := append([]string{
		"<< /Type /Catalog /Pages 2 0 R >>",
		"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
		"<< /Type /Page /Parent 2 0 R " + mediaBox + " /Contents 4 0 R /Resources " + resources + " " + pageExtra + " >>",
		contentObj,
	}, extra...)
	var b bytes.Buffer
	b.WriteString("%PDF-1.4\n")
	offs := make([]int, len(objs))
	for i, o := range objs {
		offs[i] = b.Len()
		fmt.Fprintf(&b, "%d 0 obj\n%s\nendobj\n", i+1, o)
	}
	xref := b.Len()
	fmt.Fprintf(&b, "xref\n0 %d\n0000000000 65535 f \n", len(objs)+1)
	for _, o := range offs {
		fmt.Fprintf(&b, "%010d 00000 n \n", o)
	}
	fmt.Fprintf(&b, "trailer\n<< /Size %d /Root 1 0 R >>\nstartxref\n%d\n%%%%EOF\n", len(objs)+1, xref)
	return b.Bytes()
}

// portExtractRaw are crafted PDFs for paths that no written document
// reaches.
func portExtractRaw() map[string][]byte {
	const font = "<< /Font << /F1 << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> >> /XObject << /Im1 5 0 R >> >>"
	img := "<< /Type /XObject /Subtype /Image /Width 2 /Height 2 /ColorSpace /DeviceRGB /BitsPerComponent 8 /Length 12 >>\nstream\n" +
		"\xff\x00\x00\x00\xff\x00\x00\x00\xff\xff\xff\x00\nendstream"
	text := "BT /F1 12 Tf 72 700 Td (Some text on the page.) Tj ET"
	var grid strings.Builder
	grid.WriteString("0.5 w ")
	for i := 0; i < 330; i++ {
		v := 10 + 3.2*float64(i)
		fmt.Fprintf(&grid, "10 %.1f m 1066 %.1f l S %.1f 10 m %.1f 1066 l S ", v, v, v, v)
	}
	return map[string][]byte{
		"clip-hides":   portExtractRawPDF("q 0 0 10 10 re W n q 100 0 0 100 200 200 cm /Im1 Do Q Q "+text, font, []string{img}, ""),
		"clip-crops":   portExtractRawPDF("q 200 200 50 100 re W n q 100 0 0 100 200 200 cm /Im1 Do Q Q "+text, font, []string{img}, ""),
		"bad-content":  portExtractRawPDF("/Filter"+"not flate data", font, []string{img}, ""),
		"rotate-90":    portExtractRawPDF(text+" BT /F1 12 Tf 72 680 Td (A second line.) Tj ET", font, []string{img}, "/Rotate 90"),
		"rotate-180":   portExtractRawPDF(text+" BT /F1 12 Tf 72 680 Td (A second line.) Tj ET", font, []string{img}, "/Rotate 180"),
		"rotate-270":   portExtractRawPDF(text+" BT /F1 12 Tf 72 680 Td (A second line.) Tj ET", font, []string{img}, "/Rotate 270"),
		"big-grid":     portExtractRawPDF(grid.String()+text, font, []string{img}, "/MediaBox [0 0 1100 1100]"),
		"inline-image": portExtractRawPDF("q 100 0 0 50 100 300 cm BI /W 2 /H 1 /CS /RGB /BPC 8 ID \xff\x00\x00\x00\x00\xff EI Q "+text, font, nil, ""),
	}
}

// portExtractWriters writes the document with the structure writers: the
// Markdown, the plain text, an HTML fragment, the CSV, and the names of the
// parts of the DOCX, each after a "== name" line with the log lines of the
// writer.
func portExtractWriters(data []byte) string {
	var b strings.Builder
	doc, err := OpenBytesAs(FormatPDF, data, WithLogf(func(string, ...any) {}))
	if err != nil {
		return "open: " + err.Error() + "\n"
	}
	for _, w := range []struct {
		name  string
		write func(out *bytes.Buffer, logf func(string, ...any)) error
	}{
		{"md", func(out *bytes.Buffer, logf func(string, ...any)) error {
			return doc.WriteMarkdown(context.Background(), out, MarkdownOptions{Logf: logf})
		}},
		{"text", func(out *bytes.Buffer, logf func(string, ...any)) error {
			return doc.WriteText(context.Background(), out, MarkdownOptions{Logf: logf})
		}},
		{"html-frag", func(out *bytes.Buffer, logf func(string, ...any)) error {
			return doc.WriteHTML(context.Background(), out, HTMLWriteOptions{Logf: logf, Fragment: true})
		}},
		{"csv", func(out *bytes.Buffer, logf func(string, ...any)) error {
			return doc.WriteCSV(context.Background(), out, CSVOptions{Logf: logf})
		}},
		{"docx-parts", func(out *bytes.Buffer, logf func(string, ...any)) error {
			var d bytes.Buffer
			if err := doc.WriteDOCX(context.Background(), &d, DOCXOptions{Logf: logf}); err != nil {
				return err
			}
			zr, err := zip.NewReader(bytes.NewReader(d.Bytes()), int64(d.Len()))
			if err != nil {
				return err
			}
			names := make([]string, 0, len(zr.File))
			for _, f := range zr.File {
				names = append(names, f.Name)
			}
			sort.Strings(names)
			out.WriteString(strings.Join(names, "\n"))
			return nil
		}},
	} {
		var out bytes.Buffer
		var log strings.Builder
		err := w.write(&out, func(f string, a ...any) { fmt.Fprintf(&log, "log: %s\n", fmt.Sprintf(f, a...)) })
		fmt.Fprintf(&b, "== %s\n%s", w.name, log.String())
		if err != nil {
			fmt.Fprintf(&b, "error: %v\n", err)
		}
		b.Write(out.Bytes())
		b.WriteString("\n")
	}
	return b.String()
}

// portExtractKinds name the enums of a box for the dump.
func portExtractDump(b *cssbox.Box, depth int, sb *strings.Builder) {
	fmt.Fprintf(sb, "%sk%d d%d f%d sem=%q h%d span%d,%d", strings.Repeat("  ", depth),
		b.Kind, b.Display, b.Formatting, b.SemTag, b.HeadingLvl, b.ColSpan, b.RowSpan)
	if b.Marker != nil {
		fmt.Fprintf(sb, " marker=%q,%v", b.Marker.Text, b.Marker.Outside)
	}
	fmt.Fprintf(sb, " st=%q,%016x,%v,%v", b.Style.Display, math.Float64bits(b.Style.FontSizePt), b.Style.Bold, b.Style.Italic)
	if b.Kind == cssbox.BoxText {
		fmt.Fprintf(sb, " text=%q", b.Text)
	}
	if r := b.Replaced; r != nil {
		keys := make([]string, 0, len(r.Attrs))
		for k := range r.Attrs {
			keys = append(keys, k)
		}
		sort.Strings(keys)
		fmt.Fprintf(sb, " %s", r.Tag)
		for _, k := range keys {
			fmt.Fprintf(sb, " %s=%q", k, r.Attrs[k])
		}
	}
	sb.WriteByte('\n')
	for _, c := range b.Children {
		portExtractDump(c, depth+1, sb)
	}
}

func TestRecordExtract(t *testing.T) {
	dir := os.Getenv("OMNIDOC_RECORD_DIR")
	if dir == "" {
		t.Skip("OMNIDOC_RECORD_DIR is not set")
	}
	type ecase struct {
		name string
		pdf  []byte
	}
	var cases []ecase
	files := func(pattern, prefix string) {
		paths, err := filepath.Glob(pattern)
		if err != nil {
			t.Fatal(err)
		}
		sort.Strings(paths)
		for _, p := range paths {
			data, err := os.ReadFile(p)
			if err != nil {
				t.Fatal(err)
			}
			cases = append(cases, ecase{name: prefix + filepath.Base(p), pdf: data})
		}
	}
	raw := portExtractRaw()
	rawNames := make([]string, 0, len(raw))
	for n := range raw {
		rawNames = append(rawNames, n)
	}
	sort.Strings(rawNames)
	for _, n := range rawNames {
		cases = append(cases, ecase{name: "raw/" + n, pdf: raw[n]})
	}
	files("../../testdata/external/pdf/*.pdf", "external/")
	files(filepath.Join(dir, "content", "*.pdf"), "content/")

	// Documents that Go writes as PDFs: the crafted ones, then the documents
	// of the structure writers.
	written := func(name string, format Format, data []byte, sheets []string) {
		var loader resource.ResourceLoader
		if d, ok := strings.CutPrefix(name, "dir/"); ok {
			loader = resource.DirLoader{Base: filepath.Join("../../testdata", filepath.Dir(d))}
		}
		opts := []OpenOption{WithBundledFonts(), WithLogf(func(string, ...any) {})}
		if loader != nil {
			opts = append(opts, WithResourceLoader(loader))
		}
		if len(sheets) > 0 {
			opts = append(opts, WithSheets(sheets...))
		}
		doc, err := OpenBytesAs(format, data, opts...)
		if err != nil {
			return
		}
		var out bytes.Buffer
		if err := doc.WritePDF(context.Background(), &out, PDFOptions{Workers: 1}); err != nil {
			return
		}
		cases = append(cases, ecase{name: "written/" + name, pdf: out.Bytes()})
	}
	crafted := portExtractHTML()
	names := make([]string, 0, len(crafted))
	for n := range crafted {
		names = append(names, n)
	}
	sort.Strings(names)
	for _, n := range names {
		written("extract/"+n, FormatHTML, []byte(crafted[n]), nil)
	}
	for _, c := range portWriteCases(t) {
		if strings.HasPrefix(c.name, "fixed/") {
			continue
		}
		data := c.data
		if c.goData != nil {
			data = c.goData
		}
		written(c.name, c.format, data, c.sheets)
	}

	f, err := os.Create(filepath.Join(dir, "extract.bin"))
	if err != nil {
		t.Fatal(err)
	}
	w := bufio.NewWriter(f)
	put := func(v any) { _ = binary.Write(w, binary.LittleEndian, v) }
	bytesOut := func(b []byte) { put(uint32(len(b))); _, _ = w.Write(b) }
	put(uint32(len(cases)))
	for _, c := range cases {
		var tr, dump strings.Builder
		var writers string
		logf := func(f string, a ...any) { fmt.Fprintf(&tr, "%s\n", fmt.Sprintf(f, a...)) }
		if doc, err := pdf.Parse(c.pdf); err != nil {
			fmt.Fprintf(&tr, "parse: %v\n", err)
		} else if root, err := extract.Lower(doc, logf); err != nil {
			fmt.Fprintf(&tr, "lower: %v\n", err)
		} else {
			portExtractDump(root, 0, &dump)
			writers = portExtractWriters(c.pdf)
		}
		bytesOut([]byte(c.name))
		bytesOut(c.pdf)
		bytesOut([]byte(dump.String()))
		bytesOut([]byte(tr.String()))
		bytesOut([]byte(writers))
	}
	if err := w.Flush(); err != nil {
		t.Fatal(err)
	}
	if err := f.Close(); err != nil {
		t.Fatal(err)
	}
	t.Logf("extract.bin: %d documents", len(cases))
}
