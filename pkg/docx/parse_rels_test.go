package docx

import (
	"archive/zip"
	"bytes"
	"context"
	"testing"
)

// TestAllRelsResolvesInternalAndExternal covers the rel-resolution rule: an
// internal (package) target is joined to the source part's directory, while an
// external (TargetMode="External") target is kept verbatim with External set. It
// drives allRels directly on a pkgReader built from an in-memory .rels part.
func TestAllRelsResolvesInternalAndExternal(t *testing.T) {
	rels := `<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId7" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/image1.png"/>
  <Relationship Id="rId5" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" Target="https://example.com/" TargetMode="External"/>
</Relationships>`

	pkg := pkgWithParts(t, map[string]string{
		"word/_rels/document.xml.rels": rels,
	})

	got := pkg.allRels("word/document.xml")
	if got == nil {
		t.Fatal("allRels returned nil, want two relationships")
	}

	internal, ok := got["rId7"]
	if !ok {
		t.Fatalf("allRels missing rId7; got %+v", got)
	}
	if internal.External {
		t.Errorf("rId7 External = true, want false")
	}
	// The internal target is joined to the word/ directory of the source part.
	if internal.Target != "word/media/image1.png" {
		t.Errorf("rId7 Target = %q, want word/media/image1.png", internal.Target)
	}

	external, ok := got["rId5"]
	if !ok {
		t.Fatalf("allRels missing rId5; got %+v", got)
	}
	if !external.External {
		t.Errorf("rId5 External = false, want true")
	}
	// The external target is kept verbatim (not joined to the part directory).
	if external.Target != "https://example.com/" {
		t.Errorf("rId5 Target = %q, want https://example.com/ verbatim", external.Target)
	}
}

// pkgWithParts builds a minimal valid OPC package (a [Content_Types].xml plus the
// given extra parts) in memory and opens it into a pkgReader, so unexported
// package-relative methods can be exercised directly.
func pkgWithParts(t *testing.T, parts map[string]string) *pkgReader {
	t.Helper()
	var buf bytes.Buffer
	zw := zip.NewWriter(&buf)
	write := func(name, content string) {
		w, err := zw.Create(name)
		if err != nil {
			t.Fatalf("zip create %s: %v", name, err)
		}
		if _, err := w.Write([]byte(content)); err != nil {
			t.Fatalf("zip write %s: %v", name, err)
		}
	}
	write("[Content_Types].xml", `<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
</Types>`)
	for name, content := range parts {
		write(name, content)
	}
	if err := zw.Close(); err != nil {
		t.Fatalf("zip close: %v", err)
	}
	pkg, err := openPackage(bytes.NewReader(buf.Bytes()), int64(buf.Len()))
	if err != nil {
		t.Fatalf("openPackage: %v", err)
	}
	return pkg
}

// TestHeaderFooterPartRels covers the OPC rule that relationship ids are scoped
// to their source part: a header's r:embed / r:id resolve through its own
// word/_rels/header1.xml.rels, even where the same id names something else in
// the document rels. The header reuses the body's rId5 for a different link.
func TestHeaderFooterPartRels(t *testing.T) {
	const rel = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/"
	pkg := pkgWithParts(t, map[string]string{
		"word/document.xml": `<?xml version="1.0"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"
            xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><w:body>
<w:p><w:hyperlink r:id="rId5"><w:r><w:t>body link</w:t></w:r></w:hyperlink></w:p>
<w:sectPr><w:headerReference w:type="default" r:id="rId10"/><w:footerReference w:type="default" r:id="rId11"/></w:sectPr>
</w:body></w:document>`,
		"word/_rels/document.xml.rels": `<?xml version="1.0"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId5" Type="` + rel + `hyperlink" Target="https://body.example/" TargetMode="External"/>
  <Relationship Id="rId10" Type="` + rel + `header" Target="header1.xml"/>
  <Relationship Id="rId11" Type="` + rel + `footer" Target="footer1.xml"/>
</Relationships>`,
		"word/header1.xml": `<?xml version="1.0"?>
<w:hdr xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"
       xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
<w:p><w:hyperlink r:id="rId5"><w:r><w:t>header link</w:t></w:r></w:hyperlink></w:p></w:hdr>`,
		"word/_rels/header1.xml.rels": `<?xml version="1.0"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="` + rel + `image" Target="media/logo.png"/>
  <Relationship Id="rId5" Type="` + rel + `hyperlink" Target="https://header.example/" TargetMode="External"/>
</Relationships>`,
		"word/footer1.xml": `<?xml version="1.0"?>
<w:ftr xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:p/></w:ftr>`,
	})
	doc, err := parsePackage(context.Background(), pkg)
	if err != nil {
		t.Fatalf("parsePackage: %v", err)
	}
	hdr := doc.Headers["rId10"]
	if hdr == nil {
		t.Fatal("header rId10 not parsed")
	}
	if got := hdr.Rels["rId1"]; got.Target != "word/media/logo.png" || got.External {
		t.Errorf("header Rels[rId1] = %+v, want internal word/media/logo.png", got)
	}
	if h := hdr.Blocks[0].Paragraph.Content[0].Hyperlink; h == nil || h.Target != "https://header.example/" {
		t.Errorf("header hyperlink = %+v, want Target from the header's own rels", h)
	}
	if h := doc.Body[0].Paragraph.Content[0].Hyperlink; h == nil || h.Target != "https://body.example/" {
		t.Errorf("body hyperlink = %+v, want Target from the document rels", h)
	}
	// A part without a rels part has no relationships, not the document's:
	// empty, since nil would mean a hand-built part borrowing Document.Rels.
	if ftr := doc.Footers["rId11"]; ftr == nil || ftr.Rels == nil || len(ftr.Rels) != 0 {
		t.Errorf("footer = %+v, want parsed with empty non-nil Rels", ftr)
	}
}
