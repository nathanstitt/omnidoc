package omnidoc

import (
	"bytes"
	"context"
	"errors"
	"image"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/nathanstitt/omnidoc/pkg/internal/cfb/cfbtest"
	"github.com/nathanstitt/omnidoc/pkg/xls"
)

func readXLSSample(t *testing.T, name string) []byte {
	t.Helper()
	data, err := os.ReadFile(filepath.Join("..", "..", "testdata", "xls", name))
	if err != nil {
		t.Fatal(err)
	}
	return data
}

func TestDetectFormatXLS(t *testing.T) {
	t.Parallel()
	sample := readXLSSample(t, "testdrive-customers.xls")
	doc := cfbtest.Build(false, []cfbtest.Stream{{Path: []string{"WordDocument"}, Data: make([]byte, 64)}})
	cases := []struct {
		name string
		data []byte
		hint string
		want Format
	}{
		{"xls", sample, "", FormatXLS},
		// Content beats the extension.
		{"xls named txt", sample, "list.txt", FormatXLS},
		// A compound file with no workbook stream is not .xls, whatever its
		// name says.
		{"doc", doc, "", FormatUnknown},
		{"doc named xls", doc, "report.xls", FormatUnknown},
		// A damaged compound file falls back on the extension, so the reader
		// reports the damage.
		{"damaged xls", sample[:520], "list.xls", FormatXLS},
		{"damaged no hint", sample[:520], "", FormatUnknown},
	}
	for _, c := range cases {
		if got := DetectFormat(c.data, c.hint); got != c.want {
			t.Errorf("%s: DetectFormat = %q, want %q", c.name, got, c.want)
		}
	}
}

func TestOpenXLS(t *testing.T) {
	t.Parallel()
	data := readXLSSample(t, "testdrive-vendors.xls")
	for name, open := range map[string]func() (*Document, error){
		"OpenXLSBytes": func() (*Document, error) { return OpenXLSBytes(data, WithBundledFonts()) },
		"OpenBytes":    func() (*Document, error) { return OpenBytes(data, WithBundledFonts()) },
		"OpenXLSFile": func() (*Document, error) {
			return OpenXLSFile(filepath.Join("..", "..", "testdata", "xls", "testdrive-vendors.xls"), WithBundledFonts())
		},
	} {
		doc, err := open()
		if err != nil {
			t.Fatalf("%s: %v", name, err)
		}
		if doc.Format() != FormatXLS {
			t.Errorf("%s: Format = %q", name, doc.Format())
		}
		var md bytes.Buffer
		if err := doc.WriteMarkdown(context.Background(), &md, MarkdownOptions{}); err != nil {
			t.Fatalf("%s: WriteMarkdown: %v", name, err)
		}
		if !strings.Contains(md.String(), "Books by Bessie") || !strings.Contains(md.String(), "Open Balance") {
			t.Errorf("%s: markdown lacks the vendor rows:\n%s", name, md.String())
		}
	}
}

func TestOpenXLSErrors(t *testing.T) {
	t.Parallel()
	if _, err := OpenXLSBytes([]byte("not a workbook")); !errors.Is(err, xls.ErrNotXLS) {
		t.Errorf("err = %v, want xls.ErrNotXLS", err)
	}
	if _, err := OpenXLSBytes(readXLSSample(t, "testdrive-vendors.xls"), WithSheets("Nope")); !errors.Is(err, ErrSheetNotFound) {
		t.Errorf("err = %v, want ErrSheetNotFound", err)
	}
	if _, err := OpenXLSFile(filepath.Join(t.TempDir(), "missing.xls")); err == nil {
		t.Error("missing file: no error")
	}
}

// TestXLSGolden renders the QuickBooks customer list end to end: the visual
// entry for .xls input. Run with -update, then eyeball the PNG: a bold
// header row and 29 customer rows.
func TestXLSGolden(t *testing.T) {
	t.Parallel()
	doc, err := OpenXLSBytes(readXLSSample(t, "testdrive-customers.xls"), WithViewportWidth(1700), WithBundledFonts())
	if err != nil {
		t.Fatal(err)
	}
	if doc.PageCount() != 1 {
		t.Errorf("PageCount = %d, want 1", doc.PageCount())
	}
	img, err := doc.RasterizePage(context.Background(), 0, RasterOptions{DPI: goldenDPI, BundledFonts: true})
	if err != nil {
		t.Fatal(err)
	}
	got, ok := img.(*image.RGBA)
	if !ok {
		t.Fatalf("image is %T", img)
	}
	path := filepath.Join("testdata", "golden", "xls-quickbooks-customers.png")
	if *update {
		writePNG(t, path, got)
		return
	}
	want := readPNG(t, path)
	if want == nil {
		t.Fatalf("missing golden %s; run: go test ./pkg/omnidoc -run TestXLSGolden -update", path)
	}
	if diff, n := compareImages(want, got); diff {
		t.Errorf("render differs from golden %s: %d pixels beyond tolerance", path, n)
	}
}
