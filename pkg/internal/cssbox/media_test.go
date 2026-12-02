package cssbox

import (
	"context"
	"testing"

	"github.com/nathanstitt/omnidoc/pkg/docx"
	gcss "github.com/nathanstitt/omnidoc/pkg/internal/css"
	lcssbox "github.com/nathanstitt/omnidoc/pkg/internal/layout/cssbox"
	"github.com/nathanstitt/omnidoc/pkg/internal/style"
)

func TestMediaLoaderResolvesRelIDToBytes(t *testing.T) {
	d := &docx.Document{
		Rels:  map[string]docx.Relationship{"rId7": {ID: "rId7", Target: "word/media/image1.png"}},
		Media: map[string][]byte{"word/media/image1.png": []byte("PNGDATA")},
	}
	loader := MediaLoader(d)
	got, _, err := loader.Load(context.Background(), "rId7")
	if err != nil {
		t.Fatalf("Load(rId7): %v", err)
	}
	if string(got) != "PNGDATA" {
		t.Fatalf("Load(rId7) = %q, want PNGDATA", got)
	}
}

func TestLowerDrawingToReplacedImage(t *testing.T) {
	d := &docx.Document{
		Section: docx.SectionProps{PageW: 12240, PageH: 15840, MarginLeft: 1440, MarginRight: 1440, MarginTop: 1440, MarginBottom: 1440},
		Rels:    map[string]docx.Relationship{"rId7": {ID: "rId7", Target: "word/media/image1.png"}},
		Media:   map[string][]byte{"word/media/image1.png": []byte("PNGDATA")},
		Body: []docx.Block{{Paragraph: &docx.Paragraph{Content: []docx.ParaChild{
			{Drawing: &docx.Drawing{RelID: "rId7", WidthEMU: 914400, HeightEMU: 457200}},
		}}}},
	}
	root := lowerDoc(t, d)
	body := root.Children[len(root.Children)-1]
	para := body.Children[0]
	if len(para.Children) != 1 {
		t.Fatalf("paragraph children = %d, want 1 image", len(para.Children))
	}
	img := para.Children[0]
	if img.Kind != lcssbox.BoxReplaced || img.Replaced == nil {
		t.Fatalf("image box = %+v, want BoxReplaced", img)
	}
	if img.Replaced.Attrs["src"] != "rId7" {
		t.Fatalf("image src = %q, want rId7", img.Replaced.Attrs["src"])
	}
	// 914400 EMU = 72pt width, 457200 = 36pt height.
	if img.Replaced.Attrs["width"] != "72" || img.Replaced.Attrs["height"] != "36" {
		t.Fatalf("image size attrs = %q x %q, want 72 x 36", img.Replaced.Attrs["width"], img.Replaced.Attrs["height"])
	}
}

// TestDrawingBoxIgnoresParagraphIndent guards against the double-indent bug: an
// image in an indented paragraph must NOT inherit the paragraph's block indent as
// its own inline-block margins (the paragraph margin already positions the line box;
// re-applying it to the atom would indent the image twice).
func TestDrawingBoxIgnoresParagraphIndent(t *testing.T) {
	d := &docx.Document{
		Section: docx.SectionProps{PageW: 12240, PageH: 15840, MarginLeft: 1440, MarginRight: 1440, MarginTop: 1440, MarginBottom: 1440},
		Rels:    map[string]docx.Relationship{"rId7": {ID: "rId7", Target: "word/media/image1.png"}},
		Media:   map[string][]byte{"word/media/image1.png": []byte("PNGDATA")},
		Body: []docx.Block{{Paragraph: &docx.Paragraph{
			Props: docx.ParagraphProps{IndentLeft: 720, HasIndentLeft: true},
			Content: []docx.ParaChild{
				{Drawing: &docx.Drawing{RelID: "rId7", WidthEMU: 914400, HeightEMU: 457200}},
			},
		}}},
	}
	root := lowerDoc(t, d)
	body := root.Children[len(root.Children)-1]
	para := body.Children[0]
	if len(para.Children) != 1 {
		t.Fatalf("paragraph children = %d, want 1 image", len(para.Children))
	}
	img := para.Children[0]
	if img.Kind != lcssbox.BoxReplaced || img.Replaced == nil {
		t.Fatalf("image box = %+v, want BoxReplaced", img)
	}
	// The image's own margin must be the CSS initial (zero) value, NOT the 720-twip
	// (0.5in = 36pt) paragraph indent.
	if img.Style.MarginLeft != (gcss.Length{}) {
		t.Fatalf("image MarginLeft = %+v, want zero (initial); paragraph indent leaked", img.Style.MarginLeft)
	}
}

// TestHeaderImageResolvesThroughPartRels pins that a header's drawing resolves
// through the header part's own rels, not the document's: both define rId7, and
// the header's must load the header's image. The header's src is re-keyed to the
// media part name, which MediaLoader serves; an id the part does not define
// becomes an empty src (a sized blank) instead of borrowing the body's image.
func TestHeaderImageResolvesThroughPartRels(t *testing.T) {
	drawing := func(id string) docx.Block {
		return docx.Block{Paragraph: &docx.Paragraph{Content: []docx.ParaChild{
			{Drawing: &docx.Drawing{RelID: id, WidthEMU: 914400, HeightEMU: 457200}},
		}}}
	}
	hdr := &docx.HeaderFooter{
		Blocks: []docx.Block{drawing("rId7"), drawing("rId9"),
			{Paragraph: &docx.Paragraph{Content: []docx.ParaChild{{Hyperlink: linkWith("site")}}}}},
		Rels: map[string]docx.Relationship{
			"rId7": {ID: "rId7", Target: "word/media/logo.png"},
			"rId5": {ID: "rId5", Target: "https://header.example/", External: true},
		},
	}
	d := &docx.Document{
		Section: docx.SectionProps{PageW: 12240, PageH: 15840, HeaderRefDefault: "rIdH"},
		Rels: map[string]docx.Relationship{
			"rId7": {ID: "rId7", Target: "word/media/image1.png"},
			"rId9": {ID: "rId9", Target: "word/media/image1.png"},
			"rId5": {ID: "rId5", Target: "https://body.example/", External: true},
		},
		Media: map[string][]byte{
			"word/media/image1.png": []byte("BODY"),
			"word/media/logo.png":   []byte("LOGO"),
		},
		Headers: map[string]*docx.HeaderFooter{"rIdH": hdr},
	}
	box := LowerRunning(d, style.NewResolver(d, nil))[RunningHeaderName]
	if box == nil || len(box.Children) != 3 {
		t.Fatalf("header box = %+v, want three paragraphs", box)
	}
	img := box.Children[0].Children[0]
	if src := img.Replaced.Attrs["src"]; src != "word/media/logo.png" {
		t.Fatalf("header image src = %q, want word/media/logo.png", src)
	}
	got, _, err := MediaLoader(d).Load(context.Background(), img.Replaced.Attrs["src"])
	if err != nil || string(got) != "LOGO" {
		t.Fatalf("Load(header src) = %q, %v; want LOGO", got, err)
	}
	if src := box.Children[1].Children[0].Replaced.Attrs["src"]; src != "" {
		t.Errorf("dangling header image src = %q, want empty (not the body's rId9)", src)
	}
	// A hand-built link (RelID only, no pre-resolved Target) resolves through
	// the header's rels too.
	if href := box.Children[2].Children[0].Href; href != "https://header.example/" {
		t.Errorf("header link href = %q, want https://header.example/", href)
	}
	// The body keeps its rel-id src (byte-identical for existing callers).
	if _, _, err := MediaLoader(d).Load(context.Background(), "rId7"); err != nil {
		t.Errorf("Load(rId7) for the body: %v", err)
	}
}
