package omnidoc

import (
	"bytes"
	"context"
	"testing"

	gendocx "github.com/nathanstitt/omnidoc/testdata/gen/docx"
)

// assertSamePDFEveryRun opens and converts a document several times and fails if
// any conversion's PDF bytes differ from the first. Each run lays the document out
// afresh and draws a new Go map iteration order, so a map-ordered step anywhere in
// open, layout or writing shows up as differing bytes within a few runs.
func assertSamePDFEveryRun(t *testing.T, open func() (*Document, error)) {
	t.Helper()
	const runs = 8
	var first []byte
	for i := 0; i < runs; i++ {
		doc, err := open()
		if err != nil {
			t.Fatalf("open: %v", err)
		}
		var buf bytes.Buffer
		if err := doc.WritePDF(context.Background(), &buf, PDFOptions{}); err != nil {
			t.Fatalf("WritePDF: %v", err)
		}
		if i == 0 {
			first = buf.Bytes()
		} else if !bytes.Equal(first, buf.Bytes()) {
			t.Fatalf("conversion %d wrote different PDF bytes than conversion 0", i)
		}
	}
}

// TestWritePDFDeterministicDOCXHeaderFooter: a DOCX header and footer paint as two
// @page margin boxes, which were ordered by map iteration, so the PDF writer met
// their glyphs in a different order on different runs and numbered them
// differently.
func TestWritePDFDeterministicDOCXHeaderFooter(t *testing.T) {
	t.Parallel()
	var fx gendocx.CoreFixture
	for _, f := range gendocx.Core {
		if f.Name == "header-footer" {
			fx = f
		}
	}
	assertSamePDFEveryRun(t, func() (*Document, error) { return OpenDOCXBytes(fx.Bytes()) })
}

// TestWritePDFDeterministicMarginBoxes is the same check for HTML with five margin
// boxes: with more boxes there are more possible orders, so a regression cannot
// pass on a lucky draw (two boxes come out in source order about half the time).
func TestWritePDFDeterministicMarginBoxes(t *testing.T) {
	t.Parallel()
	src := []byte(`<html><head><style>@page { size: 400px 300px; margin: 40px;
  @top-left { content: "Alpha" } @top-right { content: "Bravo" } @bottom-left { content: "Charlie" }
  @bottom-right { content: "Delta " counter(page) } @left-middle { content: "Echo" } }</style></head>
<body><p>Body text.</p></body></html>`)
	assertSamePDFEveryRun(t, func() (*Document, error) { return OpenHTMLBytes(src, WithDefaultPaged(), WithBundledFonts()) })
}
