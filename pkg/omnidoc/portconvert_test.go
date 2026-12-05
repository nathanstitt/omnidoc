package omnidoc

// The recorder of the conversion entry points for the Rust port
// (rust/crates/omnidoc/tests/convert.rs). It runs only with
// OMNIDOC_RECORD_DIR set.

import (
	"archive/zip"
	"bufio"
	"bytes"
	"context"
	"encoding/binary"
	"fmt"
	"image"
	"os"
	"path/filepath"
	"regexp"
	"sort"
	"strings"
	"testing"

	gendocx "github.com/nathanstitt/omnidoc/testdata/gen/docx"
)

var portConvertDataURI = regexp.MustCompile(`data:[^"')\s]+`)

// portConvertSummary is what the recording keeps of an output: the text of
// a text output, the HTML with each data: URI replaced, and otherwise the
// detected format with the part names of a ZIP or the size of an image.
func portConvertSummary(to Format, out []byte) string {
	switch to {
	case FormatMarkdown, FormatText, FormatCSV, FormatTSV:
		return "text:\n" + string(out)
	case FormatHTML:
		return "html:\n" + portConvertDataURI.ReplaceAllString(string(out), "data:…")
	}
	s := fmt.Sprintf("format=%s bytes>0=%v", DetectFormat(out, ""), len(out) > 0)
	switch to {
	case FormatDOCX, FormatXLSX, FormatPPTX, FormatEPUB:
		if zr, err := zip.NewReader(bytes.NewReader(out), int64(len(out))); err == nil {
			var names []string
			for _, f := range zr.File {
				names = append(names, f.Name)
			}
			sort.Strings(names)
			s += "\n" + strings.Join(names, "\n")
		}
	case FormatPNG, FormatJPEG, FormatWebP:
		if cfg, _, err := image.DecodeConfig(bytes.NewReader(out)); err == nil {
			s += fmt.Sprintf(" %dx%d", cfg.Width, cfg.Height)
		}
	}
	return s
}

func TestRecordConvert(t *testing.T) {
	dir := os.Getenv("OMNIDOC_RECORD_DIR")
	if dir == "" {
		t.Skip("OMNIDOC_RECORD_DIR is not set")
	}
	type input struct {
		name string
		from Format
		data []byte
	}
	svg := []byte(`<svg xmlns="http://www.w3.org/2000/svg" width="40" height="30"><rect width="40" height="30" fill="#c33"/></svg>`)
	inputs := []input{
		{"pdf", FormatPDF, matrixPDF(t)},
		{"docx", FormatDOCX, gendocx.Core[0].Bytes()},
		{"html", FormatHTML, []byte(matrixHTML)},
		{"md", FormatMarkdown, []byte("# Matrix Title\n\nAn introductory paragraph of body text.\n")},
		{"txt", FormatText, []byte("Matrix Title\n\nplain body lines\n")},
		{"csv", FormatCSV, []byte("Name,Qty\nMatrix Title,5\n")},
		{"tsv", FormatTSV, []byte("Name\tQty\nMatrix Title\t5\n")},
		{"xlsx", FormatXLSX, matrixXLSX()},
		{"xls", FormatXLS, matrixXLS(t)},
		{"rtf", FormatRTF, []byte(`{\rtf1\ansi {\b Matrix Title}\par An introductory paragraph.\par}`)},
		{"pptx", FormatPPTX, matrixPPTX()},
		{"epub", FormatEPUB, matrixEPUB()},
		{"png", FormatPNG, encodeTinyImage(t, FormatPNG)},
		{"jpeg", FormatJPEG, encodeTinyImage(t, FormatJPEG)},
		{"svg", FormatSVG, svg},
	}
	// The same inputs with the format found from the content, and one
	// that has no format.
	n := len(inputs)
	for _, in := range inputs[:n] {
		inputs = append(inputs, input{"auto-" + in.name, FormatUnknown, in.data})
	}
	inputs = append(inputs, input{"auto-garbage", FormatUnknown, []byte{0, 1, 2, 3, 4}})
	targets := []Format{FormatUnknown, FormatPDF, FormatDOCX, FormatHTML, FormatMarkdown, FormatText,
		FormatCSV, FormatTSV, FormatXLSX, FormatXLS, FormatRTF, FormatPPTX, FormatEPUB, FormatPNG,
		FormatJPEG, FormatHEIC, FormatWebP, FormatSVG}

	f, err := os.Create(filepath.Join(dir, "convert.bin"))
	if err != nil {
		t.Fatal(err)
	}
	w := bufio.NewWriter(f)
	put := func(v any) { _ = binary.Write(w, binary.LittleEndian, v) }
	bytesOut := func(b []byte) { put(uint32(len(b))); _, _ = w.Write(b) }
	str := func(s string) { bytesOut([]byte(s)) }

	// Section 1: Convert of each input to each target.
	put(uint32(len(inputs)))
	for _, in := range inputs {
		str(in.name)
		str(string(in.from))
		bytesOut(in.data)
	}
	put(uint32(len(targets)))
	for _, to := range targets {
		str(string(to))
	}
	for _, in := range inputs {
		for _, to := range targets {
			var log strings.Builder
			var out bytes.Buffer
			err := Convert(context.Background(), bytes.NewReader(in.data), &out, ConvertOptions{
				From:         in.from,
				To:           to,
				BundledFonts: true,
				Image:        ImageOptions{Raster: RasterOptions{DPI: 20}},
				Logf:         func(f string, a ...any) { fmt.Fprintf(&log, "%s\n", fmt.Sprintf(f, a...)) },
			})
			if err != nil {
				str("error: " + err.Error())
			} else {
				str(portConvertSummary(to, out.Bytes()))
			}
			str(log.String())
		}
	}

	// Section 2: ConvertFile. The paths are under a directory that the
	// recording names $DIR.
	tmp := t.TempDir()
	inFiles := []struct {
		name string
		data []byte
	}{
		{"in.html", []byte(matrixHTML)},
		{"in.md", []byte("# Matrix Title\n\nbody\n")},
		{"in.pdf", matrixPDF(t)},
		{"noext", []byte(matrixHTML)},
		{"garbage.bin", []byte{0, 1, 2, 3}},
		{"page.html", []byte(`<html><body><p>text</p><img src="pic.png" alt="a picture"></body></html>`)},
		{"pic.png", encodeTinyImage(t, FormatPNG)},
	}
	put(uint32(len(inFiles)))
	for _, fl := range inFiles {
		if err := os.WriteFile(filepath.Join(tmp, fl.name), fl.data, 0o644); err != nil {
			t.Fatal(err)
		}
		str(fl.name)
		bytesOut(fl.data)
	}
	files := []struct {
		in, out string
		from    Format
		to      Format
	}{
		{"in.html", "out.md", FormatUnknown, FormatUnknown},
		{"in.html", "out.txt", FormatUnknown, FormatUnknown},
		{"in.md", "out.csv", FormatUnknown, FormatUnknown},
		{"in.md", "out.html", FormatUnknown, FormatUnknown},
		{"in.html", "out.unknownext", FormatUnknown, FormatUnknown},
		{"in.html", "out.unknownext", FormatUnknown, FormatText},
		{"missing.html", "out.md", FormatUnknown, FormatUnknown},
		{"in.pdf", "out.pdf", FormatUnknown, FormatUnknown},
		{"in.pdf", "out.md", FormatUnknown, FormatUnknown},
		{"noext", "out.md", FormatUnknown, FormatUnknown},
		{"noext", "out.md", FormatHTML, FormatUnknown},
		{"garbage.bin", "out.md", FormatUnknown, FormatUnknown},
		{"https://example.invalid/page", "out.md", FormatPDF, FormatUnknown},
		{"https://example.invalid/page", "out.md", FormatUnknown, FormatXLS},
		{"in.html", "nodir/out.md", FormatUnknown, FormatUnknown},
		{"page.html", "out.docx", FormatUnknown, FormatUnknown},
		{"https://example.invalid/page", "out.md", FormatHTML, FormatUnknown},
	}
	put(uint32(len(files)))
	for _, c := range files {
		in := c.in
		if !strings.HasPrefix(in, "https://") {
			in = filepath.Join(tmp, in)
		}
		out := filepath.Join(tmp, c.out)
		_ = os.Remove(out)
		err := ConvertFile(context.Background(), in, out, ConvertOptions{From: c.from, To: c.to, BundledFonts: true})
		str(c.in)
		str(c.out)
		str(string(c.from))
		str(string(c.to))
		if err != nil {
			str("error: " + strings.ReplaceAll(err.Error(), tmp, "$DIR"))
		} else {
			data, _ := os.ReadFile(out)
			to := c.to
			if to == FormatUnknown {
				to = FormatFromPath(c.out)
			}
			str(portConvertSummary(to, data))
		}
	}
	// Section 3: other entry points and options.
	others := map[string]func() (Format, []byte, error){
		"image-page-out-of-range": func() (Format, []byte, error) {
			var out bytes.Buffer
			err := Convert(context.Background(), strings.NewReader(matrixHTML), &out, ConvertOptions{
				From: FormatHTML, To: FormatPNG, BundledFonts: true, Image: ImageOptions{Page: 3, Raster: RasterOptions{DPI: 20}},
			})
			return FormatPNG, out.Bytes(), err
		},
		"svg-page-out-of-range": func() (Format, []byte, error) {
			var out bytes.Buffer
			err := Convert(context.Background(), strings.NewReader(matrixHTML), &out, ConvertOptions{
				From: FormatHTML, To: FormatSVG, BundledFonts: true, SVG: SVGOptions{Page: 2},
			})
			return FormatSVG, out.Bytes(), err
		},
		"write-same-format": func() (Format, []byte, error) {
			doc, err := OpenHTMLBytes([]byte(matrixHTML), WithBundledFonts())
			if err != nil {
				return FormatHTML, nil, err
			}
			var out bytes.Buffer
			err = doc.Write(context.Background(), &out, FormatHTML, ConvertOptions{})
			return FormatHTML, out.Bytes(), err
		},
		"write-markdown": func() (Format, []byte, error) {
			doc, err := OpenHTMLBytes([]byte(matrixHTML), WithBundledFonts())
			if err != nil {
				return FormatMarkdown, nil, err
			}
			var out bytes.Buffer
			err = doc.Write(context.Background(), &out, FormatMarkdown, ConvertOptions{})
			return FormatMarkdown, out.Bytes(), err
		},
	}
	otherNames := make([]string, 0, len(others))
	for n := range others {
		otherNames = append(otherNames, n)
	}
	sort.Strings(otherNames)
	put(uint32(len(otherNames)))
	for _, n := range otherNames {
		to, out, err := others[n]()
		str(n)
		if err != nil {
			str("error: " + err.Error())
		} else {
			str(portConvertSummary(to, out))
		}
	}
	if err := w.Flush(); err != nil {
		t.Fatal(err)
	}
	if err := f.Close(); err != nil {
		t.Fatal(err)
	}
	t.Logf("convert.bin: %d inputs × %d targets, %d files", len(inputs), len(targets), len(files))
}
