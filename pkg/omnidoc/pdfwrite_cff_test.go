package omnidoc

import (
	"bytes"
	"context"
	"image"
	"strings"
	"testing"

	"github.com/nathanstitt/omnidoc/pkg/resource"
	"github.com/nathanstitt/omnidoc/testdata/gen"
)

// Text in a CFF-flavoured OpenType web font survives the PDF round trip: the
// written PDF reopens, its raster matches the direct raster, and its text layer
// gives the words back. The CID-keyed variant draws the same glyphs only if the
// writer emits CIDs and the reader maps them back through the charset; emitting
// GIDs, or reading CIDs as GIDs, picks glyphs 1000 places off.
func TestCFFWebFontPDFRoundTrip(t *testing.T) {
	for name, otf := range map[string][]byte{
		"name-keyed": gen.SourceSansOTF(),
		"cid-keyed":  gen.SourceSansCIDKeyedOTF(),
	} {
		t.Run(name, func(t *testing.T) {
			src := `<!doctype html><html><head><style>@page { size: 400px 120px; margin: 20px }` +
				`@font-face { font-family: Web; src: url(web.otf) }</style></head>` +
				`<body style="font: 32px Web"><p>Quick Fox 2026</p></body></html>`
			loader := resource.MapLoader{"web.otf": {Data: otf}}
			var logs []string
			doc, err := OpenHTMLBytes([]byte(src), WithDefaultPaged(), WithBundledFonts(), WithResourceLoader(loader),
				WithLogf(func(f string, a ...any) { logs = append(logs, f) }))
			if err != nil {
				t.Fatalf("open: %v", err)
			}
			direct, err := doc.RasterizePage(context.Background(), 0, RasterOptions{DPI: goldenDPI, BundledFonts: true})
			if err != nil {
				t.Fatalf("direct raster: %v", err)
			}
			var pdf bytes.Buffer
			if err := doc.WritePDF(context.Background(), &pdf, PDFOptions{}); err != nil {
				t.Fatalf("write: %v", err)
			}
			if !bytes.Contains(pdf.Bytes(), []byte("/SourceSans3-Regular")) {
				t.Error("the PDF does not name the font SourceSans3-Regular")
			}
			back, err := OpenBytes(pdf.Bytes())
			if err != nil {
				t.Fatalf("reopen: %v", err)
			}
			viaPDF, err := back.RasterizePage(context.Background(), 0, RasterOptions{DPI: goldenDPI, BundledFonts: true})
			if err != nil {
				t.Fatalf("PDF raster: %v", err)
			}
			if diff, n := compareImages(direct.(*image.RGBA), viaPDF.(*image.RGBA)); diff {
				t.Errorf("the PDF raster differs from the direct raster in %d pixels", n)
			}
			var text bytes.Buffer
			if err := back.WriteText(context.Background(), &text, MarkdownOptions{}); err != nil {
				t.Fatalf("extract text: %v", err)
			}
			if !strings.Contains(text.String(), "Quick Fox 2026") {
				t.Errorf("the PDF text is %q, want it to hold %q", text.String(), "Quick Fox 2026")
			}
		})
	}
}
