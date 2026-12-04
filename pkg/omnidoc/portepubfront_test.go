package omnidoc

// TestRecordEPUBFrontend records the EPUB frontend for the Rust port
// (rust/crates/omnidoc, tests/epub_frontend.rs) in the format of
// TestRecordXLSXFrontend. It does nothing unless OMNIDOC_RECORD_DIR is set.

import (
	"os"
	"path/filepath"
	"testing"

	"github.com/nathanstitt/omnidoc/pkg/internal/epub"
	genepub "github.com/nathanstitt/omnidoc/testdata/gen/epub"
)

func epubFrontCases(t *testing.T) []xlsxFrontCase {
	var cases []xlsxFrontCase
	add := func(name string, data []byte) {
		cases = append(cases, xlsxFrontCase{name: name, data: data})
	}
	add("specimen", epubSpecimen())
	add("specimen/encrypted", withEncryptionXML(t, epubSpecimen()))
	png := coverPNG(t)
	svg := []byte(`<svg xmlns="http://www.w3.org/2000/svg" width="60" height="90"><rect width="60" height="90" fill="#2050A0"/><circle cx="30" cy="45" r="20" fill="#F0C020"/></svg>`)
	add("cover/epub3-png", buildCoverBook(t, "images/cover.png", png, "image/png", genepub.CoverEPUB3))
	add("cover/epub2-png", buildCoverBook(t, "images/cover.png", png, "image/png", genepub.CoverEPUB2))
	add("cover/both-svg", buildCoverBook(t, "images/cover.svg", svg, "image/svg+xml", genepub.CoverBoth))
	add("cover/none", buildCoverBook(t, "", nil, "", genepub.CoverNone))
	add("cover/in-chapter", buildCoverBook(t, "images/cover.png", png, "image/png", genepub.CoverEPUB3,
		`<html xmlns="http://www.w3.org/1999/xhtml"><body><img src="images/cover.png"/><p>Shown.</p></body></html>`))
	add("cover/two-chapters", buildCoverBook(t, "images/cover.png", png, "image/png", genepub.CoverEPUB2, coverChapter,
		`<html xmlns="http://www.w3.org/1999/xhtml"><body><h2>Two &amp; "quoted"</h2></body></html>`))
	add("title/none-cover", genepub.New().SetTitle("").AddChapter("c.xhtml", `<html><body><p>x</p></body></html>`).
		AddMediaTyped("c.png", png, "image/png").SetCover("c.png", genepub.CoverEPUB3).Bytes())
	add("title/escaped", genepub.New().SetTitle(`A <b>&amp;</b> "T"`).AddChapter("c.xhtml", `<html><body><p>x</p></body></html>`).Bytes())
	add("bad/not-zip", []byte("PK\x03\x04 nope"))
	add("bad/empty", nil)
	return cases
}

func TestRecordEPUBFrontend(t *testing.T) {
	dir := os.Getenv("OMNIDOC_RECORD_DIR")
	if dir == "" {
		t.Skip("set OMNIDOC_RECORD_DIR to record the EPUB frontend")
	}
	recordFrontend(t, filepath.Join(dir, "epub-frontend.bin"), FormatEPUB, epubFrontCases(t), func(data []byte, _ []string) (string, bool) {
		book, err := epub.OpenBytes(data)
		if err != nil {
			return "", false
		}
		return bookToHTML(book), true
	})
}
