package omnidoc

// TestRecordDOCX records the DOCX reader for the Rust port
// (rust/crates/docx, tests/docx.rs): for each package, a canonical dump of
// the model or the error of docx.OpenBytes. It does nothing unless
// OMNIDOC_RECORD_DIR is set.

import (
	"archive/zip"
	"bytes"
	"encoding/binary"
	"fmt"
	"image/color"
	"math/rand"
	"os"
	"path/filepath"
	"regexp"
	"sort"
	"strings"
	"testing"

	"github.com/nathanstitt/omnidoc/pkg/docx"
	gendocx "github.com/nathanstitt/omnidoc/testdata/gen/docx"
)

type portDocxCase struct {
	name string
	data []byte
}

// portZip builds a package with the parts in the given order.
func portZip(parts ...[2]string) []byte {
	var buf bytes.Buffer
	z := zip.NewWriter(&buf)
	for _, p := range parts {
		w, err := z.Create(p[0])
		if err != nil {
			panic(err)
		}
		_, _ = w.Write([]byte(p[1]))
	}
	if err := z.Close(); err != nil {
		panic(err)
	}
	return buf.Bytes()
}

// portZipEntries reads a package back into its parts, in order.
func portZipEntries(data []byte) ([][2]string, bool) {
	zr, err := zip.NewReader(bytes.NewReader(data), int64(len(data)))
	if err != nil {
		return nil, false
	}
	var out [][2]string
	for _, f := range zr.File {
		rc, err := f.Open()
		if err != nil {
			return nil, false
		}
		var b bytes.Buffer
		_, err = b.ReadFrom(rc)
		_ = rc.Close()
		if err != nil {
			return nil, false
		}
		out = append(out, [2]string{f.Name, b.String()})
	}
	return out, true
}

const (
	pdW      = `xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"`
	pdCT     = `<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"/>`
	pdRelNS  = `http://schemas.openxmlformats.org/officeDocument/2006/relationships/`
	pdPkgRel = `<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="` + pdRelNS + `officeDocument" Target="word/document.xml"/></Relationships>`
)

func pdDoc(body string) string {
	return `<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document ` + pdW + `><w:body>` + body + `</w:body></w:document>`
}

func pdRels(rels ...[3]string) string {
	var b strings.Builder
	b.WriteString(`<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">`)
	for _, r := range rels {
		mode := ""
		if strings.HasPrefix(r[2], "http") {
			mode = ` TargetMode="External"`
		}
		fmt.Fprintf(&b, `<Relationship Id="%s" Type="%s%s" Target="%s"%s/>`, r[0], pdRelNS, r[1], r[2], mode)
	}
	b.WriteString(`</Relationships>`)
	return b.String()
}

// pdPkg is a package with a document body and more parts.
func pdPkg(body string, more ...[2]string) []byte {
	parts := [][2]string{{"[Content_Types].xml", pdCT}, {"_rels/.rels", pdPkgRel}, {"word/document.xml", pdDoc(body)}}
	return portZip(append(parts, more...)...)
}

func pdStyles(inner string) [2]string {
	return [2]string{"word/styles.xml", `<?xml version="1.0"?><w:styles ` + pdW + `>` + inner + `</w:styles>`}
}

func pdNumbering(inner string) [2]string {
	return [2]string{"word/numbering.xml", `<?xml version="1.0"?><w:numbering ` + pdW + `>` + inner + `</w:numbering>`}
}

func pdP(inner string) string { return `<w:p>` + inner + `</w:p>` }
func pdR(inner string) string { return `<w:r>` + inner + `</w:r>` }

// portDocxCrafted are packages for each part of the reader. The names that
// start with "fixed/" are Go defects that the port does not copy.
func portDocxCrafted() []portDocxCase {
	var out []portDocxCase
	add := func(name string, data []byte) { out = append(out, portDocxCase{name, data}) }
	drawing := func(inner string) string {
		return `<w:drawing>` + inner + `</w:drawing>`
	}
	add("namespaces", portZip([2]string{"[Content_Types].xml", pdCT}, [2]string{"word/document.xml",
		`<?xml version="1.0"?><x:document xmlns:x="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:o="urn:other"><x:body><x:p><x:r><x:t>prefix x</x:t></x:r><o:r><x:t>other ns</x:t></o:r></x:p>` +
			`<p xmlns="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><r><rPr><b val="0"/></rPr><t>default ns</t></r></p>` +
			`<o:p><x:r><x:t>skipped</x:t></x:r></o:p><mc:AlternateContent xmlns:mc="urn:mc"><x:p/></mc:AlternateContent><x:p><zz:r xmlns:zz="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><zz:t>rebound</zz:t></zz:r></x:p></x:body></x:document>`}))
	add("para-props", pdPkg(
		pdP(`<w:pPr><w:pStyle w:val="Heading1"/><w:jc w:val="CENTER"/><w:spacing w:before="120" w:after=" 60 " w:line="360" w:lineRule="exact"/><w:ind w:left="720" w:right="-10" w:firstLine="200" w:hanging="300"/><w:pageBreakBefore/></w:pPr>`+pdR(`<w:t>a</w:t>`))+
			pdP(`<w:pPr><w:jc w:val="distribute"/><w:spacing w:lineRule="atLeast"/><w:ind w:hanging="x" w:start="5"/><w:pageBreakBefore w:val="off"/><w:framePr w:dropCap="drop" w:lines="3" w:wrap="around" w:hAnchor="text" w:vAnchor="text" w:w="100" w:h="x" w:hSpace="20"/></w:pPr>`)+
			pdP(`<w:pPr><w:jc w:val="end"/><w:spacing w:line="bad" w:lineRule="auto"/><w:tabs><w:tab w:val="center" w:pos="4680"/><w:tab w:pos="x"/><w:tab w:val="clear"/><w:other/></w:tabs><w:numPr><w:ilvl w:val="1"/></w:numPr></w:pPr>`)+
			pdP(`<w:pPr><w:jc w:val="both"/><w:numPr><w:numId w:val="3"/><w:ilvl w:val="x"/><w:unknown/></w:numPr><w:pBdr><w:top w:val="single" w:sz="4" w:color="FF0000"/><w:start w:val="nil"/><w:end w:val="dashed" w:sz="x" w:color="auto"/><w:between w:val="single"/></w:pBdr></w:pPr>`)+
			pdP(`<w:pPr><w:pBdr/><w:numPr><w:numId w:val="bad"/></w:numPr><w:pPrChange w:id="7" w:author="Ann" w:date="2024-01-02T00:00:00Z"><w:pPr><w:jc w:val="right"/><w:sectPr><w:pgSz w:w="1"/></w:sectPr></w:pPr><w:junk/></w:pPrChange></w:pPr>`)+
			pdP(`<w:pPr><w:spacing w:lineRule="exact"/><w:spacing w:line="240"/></w:pPr>`)+
			pdP(`<w:pPr><w:spacing w:before="1" w:before2="2"/><w:pStyle/><w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1" w:bottom="2" w:left="3" w:right="4" w:header="5" w:footer="6" w:gutter="7"/></w:sectPr></w:pPr>`+pdR(`<w:t>end of section</w:t>`))))
	add("run-props", pdPkg(pdP(
		pdR(`<w:rPr><w:b/><w:i w:val="0"/><w:u/><w:sz w:val="28"/><w:color w:val="1F2E3D"/><w:rFonts w:ascii="Arial" w:hAnsi="Times"/><w:rStyle w:val="CodeChar"/><w:strike/><w:vertAlign w:val="superscript"/><w:highlight w:val="darkGreen"/><w:caps/><w:smallCaps w:val="false"/><w:shd w:fill="ABCDEF"/></w:rPr><w:t>all</w:t>`)+
			pdR(`<w:rPr><w:b w:val="FALSE"/><w:i w:val="yes"/><w:u w:val="none" w:color="00FF00"/><w:sz w:val="x"/><w:color w:val="auto"/><w:rFonts w:ascii="" w:hAnsi="Courier New"/><w:dstrike w:val="0"/><w:vertAlign w:val="subscript"/><w:highlight w:val="purple"/><w:shd w:fill="auto"/></w:rPr><w:t>off</w:t>`)+
			pdR(`<w:rPr><w:u w:val="double" w:color="12345"/><w:color w:val="12345G"/><w:rFonts w:eastAsia="X"/><w:vertAlign w:val="baseline"/><w:highlight w:val="none"/><w:rPrChange w:id="3" w:author="Bo"><w:rPr><w:b/><w:sz w:val="40"/></w:rPr><w:x/></w:rPrChange><w:u w:val="off"/></w:rPr><w:t>changed</w:t>`)+
			pdR(`<w:rPr><w:u w:val="wave"/><w:sz w:val=" 24 "/><w:color w:val=" a0b0c0 "/></w:rPr><w:t>wave</w:t>`)+
			pdR(`<w:rPr><w:color w:val="ABCDEF0"/><w:shd w:fill="12345"/><w:highlight w:val="darkYellow"/></w:rPr><w:t>seven digits</w:t>`))))
	add("runs", pdPkg(pdP(
		pdR(`<w:t xml:space="preserve"> lead and trail </w:t><w:t>joined</w:t><w:tab/><w:t>after tab</w:t><w:br/><w:t>line</w:t><w:br w:type="page"/><w:br w:type="column"/><w:br w:type="textWrapping"/><w:t>tail</w:t>`)+
			pdR(`<w:footnoteReference w:id="2"/><w:footnoteReference/><w:endnoteReference w:id="5"/><w:commentReference w:id="0"/><w:separator/><w:continuationSeparator/><w:t>x<![CDATA[<cdata>]]>&amp;&#x263A;</w:t><w:delText>deleted</w:delText><w:sym w:char="F04A"/><w:noBreakHyphen/>`)+
			pdR(`<w:t>a</w:t><w:t></w:t><w:br/><w:br/>`)+pdR(``)+pdR(`<w:rPr><w:b/></w:rPr>`)+
			pdR(drawing(`<wp:inline><wp:extent cx="914400" cy="457200"/><wp:docPr id="1" name="P" descr="alt text" title="T"/><a:graphic><a:graphicData><pic:pic xmlns:pic="urn:pic"><pic:blipFill><a:blip r:embed="rIdImg"/></pic:blipFill></pic:pic></a:graphicData></a:graphic></wp:inline>`)+`<w:t>with image</w:t>`)+
			pdR(drawing(`<wp:anchor><wp:positionH relativeFrom="column"><wp:align> right </wp:align></wp:positionH><wp:positionV><wp:align>top</wp:align></wp:positionV><wp:extent cx="x" cy="-5"/><wp:wrapSquare wrapText="bothSides"/><a:blip r:embed="rIdImg"/></wp:anchor>`))+
			pdR(drawing(`<wp:anchor><wp:wrapTight/><wp:wrapTopAndBottom/><wp:extent cx="1" cy="2"/><wp:extent cx="3"/><a:blip embed="plain"/></wp:anchor>`)+drawing(`<wp:anchor><wp:wrapThrough/><a:blip r:link="x"/></wp:anchor>`)+drawing(`<wp:anchor><wp:wrapNone/><wp:align>left</wp:align><a:blip r:embed=""/></wp:anchor>`)))))
	add("hyperlinks", pdPkg(pdP(
		`<w:hyperlink r:id="rIdLink" w:history="1">`+pdR(`<w:rPr><w:rStyle w:val="Hyperlink"/></w:rPr><w:t>external</w:t>`)+`<w:commentRangeStart w:id="1"/><w:commentRangeEnd w:id="1"/><w:commentRangeStart/><w:other/>`+pdR(drawing(`<a:blip r:embed="rIdImg"/>`)+`<w:t>more</w:t>`)+`</w:hyperlink>`+
			`<w:hyperlink w:anchor="_Toc1">`+pdR(`<w:t>internal</w:t>`)+`</w:hyperlink><w:hyperlink r:id="missing" id="x">`+pdR(`<w:t>dangling</w:t>`)+`</w:hyperlink><w:hyperlink r:id="rIdImg">`+pdR(`<w:t>internal rel</w:t>`)+`</w:hyperlink>`),
		[2]string{"word/_rels/document.xml.rels", pdRels([3]string{"rIdLink", "hyperlink", "https://example.com/a?b=1&amp;c"}, [3]string{"rIdImg", "image", "media/image1.png"}, [3]string{"rIdLink", "hyperlink", "https://example.com/later"})},
		[2]string{"word/media/image1.png", "\x89PNG fake"}, [2]string{"word/media/zz.bin", "z"}))
	add("revisions-comments", pdPkg(pdP(
		`<w:commentRangeStart w:id="0"/><w:ins w:id="1" w:author="A" w:date="d">`+pdR(`<w:t>inserted</w:t>`)+`<w:del w:id="2" w:author="B">`+pdR(`<w:delText>nested del</w:delText>`)+`</w:del><w:hyperlink r:id="rIdLink">`+pdR(`<w:t>link in ins</w:t>`)+`</w:hyperlink><o:x xmlns:o="urn:o"/></w:ins>`+
			`<w:del w:id="x">`+pdR(`<w:delText>gone</w:delText>`)+`</w:del><w:commentRangeEnd w:id="0"/>`+pdR(`<w:commentReference w:id="0"/>`)+`<w:moveFrom w:id="9">`+pdR(`<w:t>moved</w:t>`)+`</w:moveFrom>`),
		[2]string{"word/_rels/document.xml.rels", pdRels([3]string{"rIdLink", "hyperlink", "http://link.example/"}, [3]string{"rIdC", "comments", "comments.xml"})},
		[2]string{"word/comments.xml", `<?xml version="1.0"?><w:comments ` + pdW + `><w:comment w:id="0" w:author="Ann" w:initials="A" w:date="2024-05-06T07:08:09Z">` + pdP(pdR(`<w:t>comment text</w:t>`)) + `<w:tbl><w:tr><w:tc>` + pdP(`<w:hyperlink r:id="rIdLink">`+pdR(`<w:t>c link</w:t>`)+`</w:hyperlink>`) + `</w:tc></w:tr></w:tbl></w:comment><w:comment w:id="0" w:author="Dup"/><w:comment w:author="NoID"/></w:comments>`}))
	add("sdt", pdPkg(
		`<w:sdt><w:sdtPr><w:alias w:val="A"/></w:sdtPr><w:sdtEndPr/><w:sdtContent>`+pdP(pdR(`<w:t>in control</w:t>`))+`<w:sdt><w:sdtContent><w:tbl><w:tr><w:tc>`+pdP(``)+`</w:tc></w:tr></w:tbl><o:x xmlns:o="urn:o"><w:p/></o:x></w:sdtContent></w:sdt>`+pdP(`<w:pPr><w:sectPr><w:pgSz w:w="9999"/></w:sectPr></w:pPr>`)+`</w:sdtContent><w:sdtEndPr><w:sdt/></w:sdtEndPr><w:p/></w:sdt>`+
			pdP(`<w:sdt><w:sdtPr/><w:sdtContent>`+pdR(`<w:t>inline control</w:t>`)+`<w:sdt><w:sdtContent><w:hyperlink r:id="x">`+pdR(`<w:t>deep</w:t>`)+`</w:hyperlink></w:sdtContent></w:sdt><o:y xmlns:o="urn:o"/></w:sdtContent><w:after/></w:sdt>`+`<w:sdt><w:sdtPr/></w:sdt>`)+
			`<w:sdt/><w:customXml>`+pdP(pdR(`<w:t>custom xml block</w:t>`))+`</w:customXml>`+pdP(pdR(`<w:t>after</w:t>`))))
	add("tables", pdPkg(
		`<w:tbl><w:tblPr><w:tblW w:w="5000" w:type="pct"/><w:tblW w:w="9000" w:type="dxa"/><w:jc w:val="center"/><w:tblBorders><w:top w:val="single" w:sz="8" w:color="000000"/><w:left w:val="none"/><w:bottom w:val="nil" w:sz="4"/><w:insideH w:val="single"/></w:tblBorders><w:shd w:val="clear" w:fill="EEEEEE"/><w:tblLayout w:type="fixed"/></w:tblPr><w:tblGrid><w:gridCol w:w="2000"/><w:gridCol w:w="x"/><w:gridCol w:w="3000"/></w:tblGrid>`+
			`<w:tr><w:trPr><w:tblHeader/><w:trHeight w:val="400" w:hRule="exact"/></w:trPr><w:tc><w:tcPr><w:tcW w:w="2000" w:type="dxa"/><w:gridSpan w:val="2"/><w:vMerge w:val="restart"/><w:vAlign w:val="center"/><w:tcBorders><w:top w:val="double" w:sz="12" w:color="FF00FF"/><w:end w:val="single"/></w:tcBorders><w:shd w:fill="FFFF00"/><w:cellIns w:id="4" w:author="C"/></w:tcPr>`+pdP(pdR(`<w:t>A1</w:t>`))+`</w:tc><w:tc><w:tcPr><w:gridSpan w:val="0"/><w:vMerge/><w:tcW w:w="50" w:type="pct"/><w:vAlign w:val="bottom"/><w:cellDel w:id="5"/><w:tcPrChange w:id="6" w:author="D"><w:tcPr><w:shd w:fill="00FF00"/><w:gridSpan w:val="9"/></w:tcPr></w:tcPrChange></w:tcPr></w:tc></w:tr>`+
			`<w:tr><w:trPr><w:tblHeader w:val="0"/><w:trHeight w:val="x"/></w:trPr><w:tc><w:tcPr><w:vMerge w:val="continue"/><w:gridSpan w:val="-2"/></w:tcPr>`+pdP(``)+`</w:tc><w:tc>`+`<w:tbl><w:tr><w:tc>`+pdP(pdR(`<w:t>nested</w:t>`))+`</w:tc></w:tr></w:tbl>`+pdP(``)+`</w:tc><w:customXml/></w:tr><w:tblPrEx/></w:tbl>`+
			`<w:tbl><w:tr/></w:tbl><w:tbl/>`))
	add("sections-headers", portZip([2]string{"[Content_Types].xml", pdCT}, [2]string{"_rels/.rels", pdPkgRel},
		[2]string{"word/document.xml", pdDoc(pdP(`<w:pPr><w:sectPr><w:headerReference w:type="first" r:id="rIdH2"/><w:headerReference r:id="rIdH1"/><w:pgSz w:w="12000" w:h="x"/></w:sectPr></w:pPr>`) + pdP(pdR(`<w:t>body</w:t>`)) +
			`<w:sectPr><w:headerReference w:type="default" r:id="rIdH1"/><w:footerReference w:type="even" r:id="rIdF1"/><w:footerReference w:type="default" id="rIdF1"/><w:pgMar w:left="2000" w:right="bad"/></w:sectPr>` + pdP(pdR(`<w:t>after body sectPr</w:t>`)))},
		[2]string{"word/_rels/document.xml.rels", pdRels([3]string{"rIdH1", "header", "header1.xml"}, [3]string{"rIdH2", "header", "../word/header2.xml"}, [3]string{"rIdF1", "footer", "footer1.xml"}, [3]string{"rIdH3", "header", "missing.xml"})},
		[2]string{"word/header1.xml", `<?xml version="1.0"?><w:hdr ` + pdW + `>` + pdP(pdR(`<w:t>Header one</w:t>`)) + `<w:tbl><w:tr><w:tc>` + pdP(pdR(`<w:t>h cell</w:t>`)) + `</w:tc></w:tr></w:tbl></w:hdr>`},
		[2]string{"word/header2.xml", `<?xml version="1.0"?><w:ftr ` + pdW + `>` + pdP(pdR(`<w:t>wrong root</w:t>`)) + `</w:ftr>`},
		[2]string{"word/footer1.xml", `<?xml version="1.0"?><x xmlns="urn:x"><w:ftr ` + pdW + `>` + pdP(pdR(`<w:t>Footer</w:t>`)) + `</w:ftr></x>`}))
	add("no-sections", pdPkg(pdP(pdR(`<w:t>default page</w:t>`))))
	add("styles", pdPkg(pdP(`<w:pPr><w:pStyle w:val="H1"/></w:pPr>`+pdR(`<w:t>styled</w:t>`)),
		pdStyles(`<w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii="Cambria"/><w:sz w:val="24"/></w:rPr><w:other/></w:rPrDefault><w:pPrDefault><w:pPr><w:spacing w:after="160" w:line="259" w:lineRule="auto"/></w:pPr></w:pPrDefault><w:x/></w:docDefaults>`+
			`<w:latentStyles><w:lsdException w:name="Normal"/><w:style w:styleId="Latent" w:type="paragraph"/></w:latentStyles>`+
			`<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/><w:qFormat/><w:pPr><w:jc w:val="left"/></w:pPr></w:style>`+
			`<w:style w:type="paragraph" w:styleId="H1"><w:name w:val="heading 1"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:rPr><w:b/><w:sz w:val="32"/></w:rPr><w:pPr><w:spacing w:before="240"/><w:outlineLvl w:val="0"/></w:pPr></w:style>`+
			`<w:style w:type="character" w:default="1" w:styleId="DefaultParagraphFont"><w:name w:val="Default Paragraph Font"/></w:style>`+
			`<w:style w:type="paragraph" w:default="0" w:styleId="NotDefault"/><w:style w:type="paragraph" w:default="true" w:styleId="Second"/><w:style w:type="table" w:styleId="Grid"><w:tblPr/></w:style><w:style w:type="paragraph"><w:name w:val="no id"/></w:style><w:style w:styleId="H1" w:type="paragraph"><w:name w:val="dup"/></w:style><o:style xmlns:o="urn:o" w:styleId="foreign"/>`)))
	add("styles-no-defaults", pdPkg(pdP(``), pdStyles(`<w:docDefaults/><w:style w:type="paragraph" w:styleId="A"><w:basedOn w:val="A"/></w:style>`)))
	add("numbering", pdPkg(pdP(`<w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr></w:pPr>`+pdR(`<w:t>item</w:t>`)),
		pdNumbering(`<w:abstractNum w:abstractNumId="10"><w:multiLevelType w:val="hybrid"/><w:lvl w:ilvl="0"><w:start w:val="4"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/><w:pPr><w:ind w:left="720" w:hanging="360"/><w:jc w:val="left"/></w:pPr><w:rPr><w:b/></w:rPr></w:lvl><w:lvl w:ilvl="1"><w:numFmt w:val="lowerLetter"/><w:lvlText w:val="%2)"/><w:start w:val="x"/><w:pPr><w:ind w:left="bad"/></w:pPr></w:lvl><w:lvl w:ilvl="2"><w:numFmt w:val="bullet"/><w:lvlText w:val="&#xF0B7;"/></w:lvl><w:lvl><w:numFmt w:val="upperRoman"/></w:lvl><w:lvl w:ilvl="4"><w:numFmt w:val="lowerRoman"/></w:lvl><w:lvl w:ilvl="5"><w:numFmt w:val="upperLetter"/></w:lvl><w:lvl w:ilvl="6"><w:numFmt w:val="none"/></w:lvl><w:lvl w:ilvl="7"><w:numFmt w:val="ordinal"/></w:lvl></w:abstractNum>`+
			`<w:abstractNum><w:lvl w:ilvl="0"/></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="10"/><w:lvlOverride w:ilvl="0"><w:startOverride w:val="7"/><w:lvl/></w:lvlOverride><w:lvlOverride w:ilvl="1"/></w:num><w:num w:numId="2"/><w:num w:numId="3"><w:abstractNumId w:val="x"/><w:lvlOverride><w:startOverride w:val="bad"/></w:lvlOverride></w:num><w:num><w:abstractNumId w:val="0"/></w:num>`)))
	add("notes", pdPkg(pdP(pdR(`<w:footnoteReference w:id="1"/>`)+pdR(`<w:endnoteReference w:id="1"/>`)),
		[2]string{"word/_rels/document.xml.rels", pdRels([3]string{"rFn", "footnotes", "notes/fn.xml"}, [3]string{"rL", "hyperlink", "https://notes.example/"})},
		[2]string{"word/notes/fn.xml", `<?xml version="1.0"?><w:footnotes ` + pdW + `><w:footnote w:type="separator" w:id="-1">` + pdP(pdR(`<w:separator/>`)) + `</w:footnote><w:footnote w:type="continuationSeparator" w:id="0">` + pdP(pdR(`<w:continuationSeparator/>`)) + `</w:footnote><w:footnote w:id="1">` + pdP(pdR(`<w:t>note one</w:t>`)+`<w:hyperlink r:id="rL">`+pdR(`<w:t>note link</w:t>`)+`</w:hyperlink>`) + `</w:footnote><w:footnote>` + pdP(``) + `</w:footnote></w:footnotes>`},
		[2]string{"word/footnotes.xml", `<?xml version="1.0"?><w:footnotes ` + pdW + `><w:footnote w:id="1">` + pdP(pdR(`<w:t>conventional (not used)</w:t>`)) + `</w:footnote></w:footnotes>`},
		[2]string{"word/endnotes.xml", `<?xml version="1.0"?><w:endnotes ` + pdW + `><w:endnote w:id="1">` + pdP(pdR(`<w:t>end note</w:t>`)) + `</w:endnote><w:footnote w:id="2"/></w:endnotes>`}))
	add("parts", portZip([2]string{"[Content_Types].xml", pdCT},
		[2]string{"_rels/.rels", `<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="a" Type="` + pdRelNS + `officeDocument" Target="/missing.xml"/><Relationship Id="b" Type="` + pdRelNS + `officeDocument" Target="//doc/main.xml"/></Relationships>`},
		[2]string{"doc/main.xml", pdDoc(pdP(pdR(`<w:t>main elsewhere</w:t>`)))},
		[2]string{"doc/_rels/main.xml.rels", pdRels([3]string{"s", "styles", "../word/st.xml"}, [3]string{"n", "numbering", "./num.xml"}, [3]string{"x", "image", "http://remote.example/i.png"}, [3]string{"y", "image", "media/../media/a.png"})},
		[2]string{"word/st.xml", `<?xml version="1.0"?><w:styles ` + pdW + `><w:style w:type="paragraph" w:styleId="S"/></w:styles>`},
		[2]string{"doc/num.xml", `<?xml version="1.0"?><w:numbering ` + pdW + `><w:num w:numId="5"/></w:numbering>`},
		[2]string{"customXml/item1.xml", `<data>1</data>`}, [2]string{"customXml/_rels/item1.xml.rels", `r`}, [2]string{"/customXml/item2.xml", `<data>2</data>`},
		[2]string{"word/media/a.png", "AAAA"}, [2]string{"word/media/b.png", "BB"}, [2]string{"word/media/b.png", "BBBB later"}))
	add("rels-bad", pdPkg(pdP(`<w:hyperlink r:id="h">`+pdR(`<w:t>no rels</w:t>`)+`</w:hyperlink>`),
		[2]string{"word/_rels/document.xml.rels", `<Relationships><Relationship Id="h" Target="x"`}, [2]string{"word/styles.xml", `<?xml version="1.0"?><w:styles ` + pdW + `/>`}))
	add("main-by-convention", portZip([2]string{"[Content_Types].xml", pdCT}, [2]string{"_rels/.rels", `not xml at all <`}, [2]string{"word/document.xml", pdDoc(pdP(pdR(`<w:t>fallback</w:t>`)))}))
	add("doc-outside-body", portZip([2]string{"[Content_Types].xml", pdCT}, [2]string{"word/document.xml", `<?xml version="1.0"?><w:document ` + pdW + `>` + pdP(pdR(`<w:t>outside</w:t>`)) + `<w:background/><w:body>` + pdP(pdR(`<w:t>inside</w:t>`)) + `</w:body><w:body>` + pdP(pdR(`<w:t>second body</w:t>`)) + `</w:body></w:document>`}))
	add("empty-doc", portZip([2]string{"[Content_Types].xml", pdCT}, [2]string{"word/document.xml", ``}))
	add("doc-no-root", portZip([2]string{"[Content_Types].xml", pdCT}, [2]string{"word/document.xml", `<?xml version="1.0"?><!-- c -->`}))
	add("deep-ok", pdPkg(strings.Repeat(`<w:tbl><w:tr><w:tc>`, 20)+pdP(pdR(`<w:t>deep</w:t>`))+strings.Repeat(`</w:tc></w:tr></w:tbl>`, 20)))
	// Malformed parts.
	for i, bad := range []string{
		pdDoc(pdP(pdR(`<w:t>unclosed`))),
		pdDoc(pdP(`<w:pPr><w:jc w:val="x"></w:pPr>`)),
		pdDoc(pdP(pdR(`<w:rPr><w:b></w:rPr>`))),
		pdDoc(`<w:tbl><w:tr><w:tc><w:p></w:tc></w:tr></w:tbl>`),
		pdDoc(`<w:sdt><w:sdtContent><w:p></w:sdtContent></w:sdt>`),
		pdDoc(pdP(`<w:hyperlink><w:r></w:hyperlink>`)),
		pdDoc(pdP(`<w:ins><w:r><w:t>x</w:t></w:r>`)),
		pdDoc(pdP(`<w:r><w:drawing><wp:inline>`)),
		pdDoc(`<w:sectPr><w:pgSz></w:sectPr>`),
		pdDoc(pdP(`<w:pPr><w:numPr><w:numId w:val="1">`)),
		pdDoc(pdP(`<w:pPr><w:tabs><w:tab>`)),
		pdDoc(pdP(pdR(`<w:t>a &nbsp; b</w:t>`))),
		pdDoc(pdP(`<u:r>`)),
		`<?xml version="1.0" encoding="ISO-8859-1"?><w:document ` + pdW + `><w:body/></w:document>`,
		pdDoc(``) + `<trailing>`,
		`<w:document ` + pdW + `><w:body><w:p></w:r></w:body></w:document>`,
		`<w:document ` + pdW + `><w:body>`,
	} {
		add(fmt.Sprintf("bad-doc/%d", i), portZip([2]string{"[Content_Types].xml", pdCT}, [2]string{"word/document.xml", bad}))
	}
	for i, part := range [][2]string{
		{"word/styles.xml", `<w:styles ` + pdW + `><w:style><w:rPr></w:style></w:styles>`},
		{"word/styles.xml", `<w:styles ` + pdW + `><w:docDefaults><w:rPrDefault>`},
		{"word/numbering.xml", `<w:numbering ` + pdW + `><w:abstractNum><w:lvl><w:pPr><w:ind></w:lvl>`},
		{"word/numbering.xml", `<w:numbering ` + pdW + `><w:num><w:lvlOverride>`},
		{"word/footnotes.xml", `<w:footnotes ` + pdW + `><w:footnote w:id="1"><w:p>`},
		{"word/endnotes.xml", `<w:endnotes ` + pdW + `><w:endnote>`},
		{"word/comments.xml", `<w:comments ` + pdW + `><w:comment><w:tbl>`},
		{"word/comments.xml", `<w:comments ` + pdW + `></w:comment>`},
	} {
		add(fmt.Sprintf("bad-part/%d", i), pdPkg(pdP(``), part))
	}
	add("fixed/repeated-attribute", portZip([2]string{"[Content_Types].xml", pdCT}, [2]string{"word/document.xml", `<w:document ` + pdW + `><w:body><w:p a="1" a="2"/></w:body></w:document>`}))
	add("bad-header", pdPkg(pdP(``), [2]string{"word/_rels/document.xml.rels", pdRels([3]string{"h", "header", "header1.xml"})}, [2]string{"word/header1.xml", `<w:hdr ` + pdW + `><w:p>`}))
	add("not-zip", []byte("plain text, not a zip"))
	add("empty", nil)
	add("no-content-types", portZip([2]string{"word/document.xml", pdDoc(``)}))
	add("no-document", portZip([2]string{"[Content_Types].xml", pdCT}, [2]string{"_rels/.rels", pdPkgRel}))
	add("leading-slash-names", portZip([2]string{"/[Content_Types].xml", pdCT}, [2]string{"/word/document.xml", pdDoc(pdP(pdR(`<w:t>slash</w:t>`)))}))
	// Go defects that the port does not copy.
	add("fixed/absolute-targets", pdPkg(pdP(`<w:pPr><w:pStyle w:val="S"/></w:pPr>`+pdR(drawing(`<a:blip r:embed="img"/>`))),
		[2]string{"word/_rels/document.xml.rels", pdRels([3]string{"st", "styles", "/word/custom-styles.xml"}, [3]string{"img", "image", "/word/media/pic.png"})},
		[2]string{"word/custom-styles.xml", `<?xml version="1.0"?><w:styles ` + pdW + `><w:style w:type="paragraph" w:styleId="S"><w:name w:val="absolute"/></w:style></w:styles>`},
		[2]string{"word/media/pic.png", "PIC"}))
	add("fixed/deep-tables", pdPkg(strings.Repeat(`<w:tbl><w:tr><w:tc>`, 65)+pdP(``)+strings.Repeat(`</w:tc></w:tr></w:tbl>`, 65)))
	add("fixed/deep-revisions", pdPkg(pdP(strings.Repeat(`<w:ins>`, 70)+pdR(`<w:t>x</w:t>`)+strings.Repeat(`</w:ins>`, 70))))
	return out
}

// portDocxSeeds are the seeds of pkg/docx FuzzOpenBytes (one in a fixed
// order of parts).
func portDocxSeeds() []portDocxCase {
	const relType = pdRelNS + "officeDocument"
	w := `xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"`
	return []portDocxCase{
		{"seed/self-rel", portZip([2]string{"[Content_Types].xml", pdCT}, [2]string{"_rels/.rels", `<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="r1" Type="` + relType + `" Target="_rels/.rels"/></Relationships>`})},
		{"seed/nowhere-rel", portZip([2]string{"[Content_Types].xml", pdCT}, [2]string{"_rels/.rels", `<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="r1" Type="` + relType + `" Target="nope.xml"/></Relationships>`})},
		{"fixed/seed-deep-tables", portZip([2]string{"[Content_Types].xml", pdCT}, [2]string{"word/document.xml", `<?xml version="1.0"?><w:document ` + w + `><w:body>` + strings.Repeat(`<w:tbl><w:tr><w:tc>`, 20000) + `<w:p><w:r><w:t>x</w:t></w:r></w:p>` + strings.Repeat(`</w:tc></w:tr></w:tbl>`, 20000) + `</w:body></w:document>`})},
		{"fixed/seed-gridspan", portZip([2]string{"[Content_Types].xml", pdCT}, [2]string{"word/document.xml", `<?xml version="1.0"?><w:document ` + w + `><w:body><w:tbl><w:tr><w:tc><w:tcPr><w:gridSpan w:val="2000000000"/></w:tcPr><w:p/></w:tc></w:tr></w:tbl></w:body></w:document>`})},
		{"seed/ilvl", portZip([2]string{"[Content_Types].xml", pdCT}, [2]string{"word/document.xml", `<?xml version="1.0"?><w:document ` + w + `><w:body><w:p><w:pPr><w:numPr><w:ilvl w:val="2000000000"/><w:numId w:val="1"/></w:numPr></w:pPr></w:p></w:body></w:document>`})},
		{"seed/self-based", portZip([2]string{"[Content_Types].xml", pdCT}, [2]string{"word/document.xml", `<?xml version="1.0"?><w:document ` + w + `><w:body><w:p><w:pPr><w:pStyle w:val="A"/></w:pPr></w:p></w:body></w:document>`}, [2]string{"word/styles.xml", `<?xml version="1.0"?><w:styles ` + w + `><w:style w:styleId="A"><w:basedOn w:val="A"/></w:style></w:styles>`})},
		{"seed/content-types-only", portZip([2]string{"[Content_Types].xml", pdCT})},
		{"seed/fake-zip", []byte("PK\x03\x04 not really a zip")},
	}
}

// portDocxWritten are documents of the project's own DOCX writer.
func portDocxWritten(t *testing.T) []portDocxCase {
	var out []portDocxCase
	add := func(name string, doc *Document, err error) {
		if err != nil {
			t.Fatalf("%s: %v", name, err)
		}
		var buf bytes.Buffer
		if err := doc.Write(t.Context(), &buf, FormatDOCX, ConvertOptions{}); err != nil {
			t.Fatalf("%s: write docx: %v", name, err)
		}
		out = append(out, portDocxCase{"written/" + name, buf.Bytes()})
	}
	for _, h := range []struct{ name, src string }{
		{"blocks", `<h1>Title</h1><h3>Three</h3><p>Body <b>bold</b> <i>it</i> <u>u</u> <s>s</s> <sup>sup</sup> <sub>sub</sub> <code>code()</code> <a href="https://x.example/?a=1&b=2">link</a> caf&eacute; &#26085;&#26412; &mdash;</p><blockquote>quoted</blockquote><pre>pre
line</pre><hr><ul><li>one<ul><li>nested</li></ul></li><li>two</li></ul><ol start="4"><li>first</li><li>second</li></ol>`},
		{"table", `<table><thead><tr><th>A</th><th>B</th></tr></thead><tbody><tr><td>1</td><td style="color:#c00020;background:#eef">2</td></tr><tr><td colspan="2">wide</td></tr><tr><td rowspan="2">tall</td><td>x</td></tr><tr><td>y</td></tr></tbody></table><p style="text-align:center;font-size:18pt;color:#205080">styled</p><p style="text-align:right">right</p><p style="text-align:justify">justified text</p>`},
		{"image", `<p>pic</p><img src="data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAIAAAD91JpzAAAAFklEQVR4nGP4z8DAwMDAxMDAwMDAAAANHQEDasKb6QAAAABJRU5ErkJggg==" width="40" height="40"><p>after</p>`},
	} {
		doc, err := OpenHTMLBytes([]byte(h.src))
		add(h.name, doc, err)
	}
	doc, err := OpenBytesAs(FormatPPTX, pptxSpecimen())
	add("pptx-specimen", doc, err)
	doc, err = OpenBytesAs(FormatEPUB, epubSpecimen())
	add("epub-specimen", doc, err)
	return out
}

func portDocxCorpus(t *testing.T) []portDocxCase {
	var cases []portDocxCase
	for _, f := range gendocx.Core {
		cases = append(cases, portDocxCase{"core/" + f.Name, f.Bytes()})
	}
	ext, _ := filepath.Glob("../../testdata/external/docx/*.docx")
	sort.Strings(ext)
	for _, p := range ext {
		b, err := os.ReadFile(p)
		if err != nil {
			t.Fatal(err)
		}
		cases = append(cases, portDocxCase{"external/" + filepath.Base(p), b})
	}
	cases = append(cases, portDocxWritten(t)...)
	cases = append(cases, portDocxCrafted()...)
	return cases
}

// portDocxDamaged are damaged copies: the document part cut, changed or
// shortened and packed again, and bytes of the package changed.
func portDocxDamaged(base []portDocxCase) []portDocxCase {
	r := rand.New(rand.NewSource(11))
	var out []portDocxCase
	for _, c := range base {
		if strings.HasPrefix(c.name, "fixed/") || strings.HasPrefix(c.name, "bad") {
			continue
		}
		parts, ok := portZipEntries(c.data)
		if !ok {
			continue
		}
		for k := 0; k < 4; k++ {
			ps := append([][2]string(nil), parts...)
			for i, p := range ps {
				if !strings.HasSuffix(p[0], "document.xml") || len(p[1]) < 2 {
					continue
				}
				s := []byte(p[1])
				switch k {
				case 0:
					s = s[:r.Intn(len(s))]
				case 1:
					for n := 0; n <= r.Intn(3); n++ {
						s[r.Intn(len(s))] = "<>&\"'/ :=wx1"[r.Intn(12)]
					}
				case 2:
					at := r.Intn(len(s))
					s = append(s[:at:at], s[min(len(s), at+1+r.Intn(60)):]...)
				case 3:
					// Change one byte of the zip below.
				}
				ps[i] = [2]string{p[0], string(s)}
			}
			data := portZip(ps...)
			if k == 3 {
				data = append([]byte(nil), c.data...)
				data[r.Intn(len(data))] ^= byte(1 + r.Intn(255))
			}
			out = append(out, portDocxCase{fmt.Sprintf("%s/m%d", c.name, k), data})
		}
	}
	return out
}

// portDocxGoInput is the package that Go reads in place of data: Go reads
// a w:vMerge with no value as a restart, and ECMA-376 §17.4.85 makes it a
// continue, which the port reads. Go gets the same document with the value
// written. A package that does not unzip is not changed.
func portDocxGoInput(data []byte) []byte {
	zr, err := zip.NewReader(bytes.NewReader(data), int64(len(data)))
	if err != nil {
		return data
	}
	var buf bytes.Buffer
	zw := zip.NewWriter(&buf)
	changed := false
	for _, f := range zr.File {
		// A part that is not changed is copied raw, with its damage.
		if strings.HasSuffix(f.Name, ".xml") {
			if rc, err := f.Open(); err == nil {
				var b bytes.Buffer
				_, err = b.ReadFrom(rc)
				_ = rc.Close()
				if s := pdBareVMerge.ReplaceAllString(b.String(), `<${1}vMerge ${1}val="continue"/>`); err == nil && s != b.String() {
					w, werr := zw.Create(f.Name)
					if werr != nil {
						return data
					}
					_, _ = w.Write([]byte(s))
					changed = true
					continue
				}
			}
		}
		if err := zw.Copy(f); err != nil {
			return data
		}
	}
	if !changed || zw.Close() != nil {
		return data
	}
	return buf.Bytes()
}

var pdBareVMerge = regexp.MustCompile(`<([A-Za-z_][\w.-]*:)?vMerge\s*/>`)

// ---- the model dump; tests/docx.rs writes the same text.

type pdDumper struct{ b strings.Builder }

func (d *pdDumper) f(format string, a ...any) { fmt.Fprintf(&d.b, format, a...) }

func pdColor(c color.RGBA, has bool) string {
	if !has {
		return "-"
	}
	return fmt.Sprintf("%02x%02x%02x", c.R, c.G, c.B)
}

func pdOpt(v int, has bool) string {
	if !has {
		return "-"
	}
	return fmt.Sprint(v)
}

func pdFNV(b []byte) uint64 {
	h := uint64(14695981039346656037)
	for _, c := range b {
		h ^= uint64(c)
		h *= 1099511628211
	}
	return h
}

func (d *pdDumper) mark(m docx.RevisionMark) { d.f("mark %d %q %q\n", m.ID, m.Author, m.Date) }

func (d *pdDumper) borders(b docx.BoxBorders) {
	for _, e := range []docx.Border{b.Top, b.Bottom, b.Left, b.Right} {
		d.f(" [%t %q %d %s]", e.None, e.Style, e.SizeEighthPt, pdColor(e.Color, e.HasColor))
	}
}

func (d *pdDumper) section(s docx.SectionProps) {
	d.f("section %d %d %d %d %d %d %d %d %d %q %q\n", s.PageW, s.PageH, s.MarginTop, s.MarginBottom, s.MarginLeft, s.MarginRight, s.Header, s.Footer, s.Gutter, s.HeaderRefDefault, s.FooterRefDefault)
}

func (d *pdDumper) pprops(p docx.ParagraphProps) {
	d.f("ppr %q %s %s %s %s %d %s %s %s %t", p.StyleID, pdOpt(int(p.Justify), p.HasJustify), pdOpt(int(p.SpacingBefore), p.HasSpacingBefore), pdOpt(int(p.SpacingAfter), p.HasSpacingAfter),
		pdOpt(int(p.Line), p.HasLine), p.LineRule, pdOpt(int(p.IndentLeft), p.HasIndentLeft), pdOpt(int(p.IndentRight), p.HasIndentRight), pdOpt(int(p.FirstLine), p.HasFirstLine), p.PageBreakBefore)
	d.f(" num %s %d", pdOpt(p.NumID, p.HasNum), p.ILvl)
	if p.Borders != nil {
		d.f(" borders")
		d.borders(*p.Borders)
	}
	for _, ts := range p.TabStops {
		d.f(" tab %d %q", ts.PosTwips, ts.Align)
	}
	if f := p.Frame; f != nil {
		d.f(" frame %q %d %q %q %q %d %d %d", f.DropCap, f.Lines, f.Wrap, f.HAnchor, f.VAnchor, f.W, f.H, f.HSpace)
	}
	d.f("\n")
	if p.PPrChange != nil {
		d.f("pprchange ")
		d.mark(p.PPrChange.Mark)
		d.pprops(p.PPrChange.Previous)
	}
	if p.SectPr != nil {
		d.f("p")
		d.section(*p.SectPr)
	}
}

func (d *pdDumper) rprops(p docx.RunProps) {
	b := func(v, has bool) string {
		if !has {
			return "-"
		}
		return fmt.Sprint(v)
	}
	fam := "-"
	if p.Family != "" {
		fam = fmt.Sprintf("%q", p.Family)
	}
	d.f("rpr %s %s %s %s %s %s %s %d %s %q %s %s %q %s %q %s\n", b(p.Bold, p.HasBold), b(p.Italic, p.HasItalic), b(p.Underline, p.HasUnderline), pdOpt(p.SizeHalfPts, p.HasSize), pdColor(p.Color, p.HasColor), fam,
		b(p.Strike, p.HasStrike), p.VertAlign, pdColor(p.Highlight, p.HasHighlight), p.HighlightName, b(p.Caps, p.HasCaps), b(p.SmallCaps, p.HasSmallCaps), p.UnderlineStyle, pdColor(p.UnderlineColor, p.HasUnderlineColor), p.StyleID, pdColor(p.Shd.Fill, p.Shd.HasFill))
	if p.RPrChange != nil {
		d.f("rprchange ")
		d.mark(p.RPrChange.Mark)
		d.rprops(p.RPrChange.Previous)
	}
}

func (d *pdDumper) run(r docx.Run) {
	switch {
	case r.NoteSep != docx.NoteSepNone:
		d.f("sep %d\n", r.NoteSep)
	case r.HasCommentRef:
		d.f("cref %d\n", r.CommentRef)
	case r.Break != docx.BreakNone:
		d.f("br %d\n", r.Break)
	case r.FootnoteRef != 0:
		d.f("fref %d\n", r.FootnoteRef)
	case r.EndnoteRef != 0:
		d.f("eref %d\n", r.EndnoteRef)
	default:
		d.f("text %q\n", r.Text)
	}
	d.rprops(r.Props)
}

func (d *pdDumper) children(cs []docx.ParaChild) {
	for _, c := range cs {
		switch {
		case c.Run != nil:
			d.run(*c.Run)
		case c.Hyperlink != nil:
			h := c.Hyperlink
			d.f("link %q %q %q %d\n", h.RelID, h.Anchor, h.Target, len(h.Runs))
			for _, r := range h.Runs {
				d.run(r)
			}
		case c.Drawing != nil:
			x := c.Drawing
			d.f("drawing %q %d %d %t %q %q %q %q\n", x.RelID, x.WidthEMU, x.HeightEMU, x.Anchored, x.WrapKind, x.AlignH, x.Description, x.Title)
		case c.Revision != nil:
			v := c.Revision
			d.f("rev %d %d %q %q %d\n", v.Kind, v.ID, v.Author, v.Date, len(v.Content))
			d.children(v.Content)
		case c.CommentStart != nil:
			d.f("cstart %d\n", c.CommentStart.ID)
		case c.CommentEnd != nil:
			d.f("cend %d\n", c.CommentEnd.ID)
		}
	}
}

func (d *pdDumper) cprops(p docx.CellProps) {
	d.f("cpr")
	d.borders(p.Borders)
	d.f(" %s %d %d\n", pdColor(p.Shading.Fill, p.Shading.HasFill), p.WidthDxa, p.VAlign)
	if p.TcPrChange != nil {
		d.f("tcprchange ")
		d.mark(p.TcPrChange.Mark)
		d.cprops(p.TcPrChange.Previous)
	}
}

func (d *pdDumper) blocks(bs []docx.Block) {
	for _, b := range bs {
		switch {
		case b.Paragraph != nil:
			d.f("p %d\n", len(b.Paragraph.Content))
			d.pprops(b.Paragraph.Props)
			d.children(b.Paragraph.Content)
		case b.Table != nil:
			t := b.Table
			d.f("tbl %v %d %d %d %t", t.Grid, t.Props.WidthPct, t.Props.WidthDxa, t.Props.Justify, t.Props.LayoutFixed)
			d.borders(t.Props.Borders)
			d.f(" %s %d\n", pdColor(t.Props.Shading.Fill, t.Props.Shading.HasFill), len(t.Rows))
			for _, row := range t.Rows {
				d.f("tr %t %d %d\n", row.Props.IsHeader, row.Props.HeightDxa, len(row.Cells))
				for _, c := range row.Cells {
					d.f("tc %d %d %d\n", c.GridSpan, c.VMerge, len(c.Blocks))
					d.cprops(c.Props)
					if c.Ins != nil {
						d.f("ins ")
						d.mark(*c.Ins)
					}
					if c.Del != nil {
						d.f("del ")
						d.mark(*c.Del)
					}
					d.blocks(c.Blocks)
				}
			}
		}
	}
}

func portDocxDump(doc *docx.Document) string {
	d := &pdDumper{}
	d.section(doc.Section)
	d.f("sections %d\n", len(doc.Sections))
	for _, s := range doc.Sections {
		d.section(s)
	}
	d.f("body %d\n", len(doc.Body))
	d.blocks(doc.Body)
	if s := doc.Styles; s != nil {
		d.f("styles %q %d\n", s.DefaultParaID, len(s.ByID))
		d.rprops(s.DocDefaultRun)
		d.pprops(s.DocDefaultPara)
		var ids []string
		for id := range s.ByID {
			ids = append(ids, id)
		}
		sort.Strings(ids)
		for _, id := range ids {
			st := s.ByID[id]
			d.f("style %q %q %q %q %q\n", id, st.ID, st.Name, st.Type, st.BasedOn)
			d.rprops(st.Run)
			d.pprops(st.Para)
		}
	}
	if n := doc.Numbering; n != nil {
		var ids []int
		for id := range n.Abstract {
			ids = append(ids, id)
		}
		sort.Ints(ids)
		d.f("numbering %d %d\n", len(n.Abstract), len(n.Instances))
		for _, id := range ids {
			var lv []int
			for l := range n.Abstract[id] {
				lv = append(lv, l)
			}
			sort.Ints(lv)
			d.f("abstract %d %d\n", id, len(lv))
			for _, l := range lv {
				x := n.Abstract[id][l]
				d.f("lvl %d %d %q %s %s %s\n", l, x.Format, x.Text, pdOpt(x.Start, x.HasStart), pdOpt(int(x.IndentLeft), x.HasIndentLeft), pdOpt(int(x.Hanging), x.HasHanging))
			}
		}
		ids = ids[:0]
		for id := range n.Instances {
			ids = append(ids, id)
		}
		sort.Ints(ids)
		for _, id := range ids {
			inst := n.Instances[id]
			var ov []int
			for l := range inst.Overrides {
				ov = append(ov, l)
			}
			sort.Ints(ov)
			d.f("num %d %d", id, inst.AbstractID)
			for _, l := range ov {
				d.f(" [%d %s]", l, pdOpt(inst.Overrides[l].Start, inst.Overrides[l].HasStart))
			}
			d.f("\n")
		}
	}
	var keys []string
	for k := range doc.Rels {
		keys = append(keys, k)
	}
	sort.Strings(keys)
	for _, k := range keys {
		r := doc.Rels[k]
		d.f("rel %q %q %q %t %q\n", k, r.ID, r.Target, r.External, r.Type)
	}
	for _, m := range []map[string][]byte{doc.Media, doc.ExtraParts} {
		keys = keys[:0]
		for k := range m {
			keys = append(keys, k)
		}
		sort.Strings(keys)
		d.f("parts %d\n", len(keys))
		for _, k := range keys {
			d.f("part %q %d %x\n", k, len(m[k]), pdFNV(m[k]))
		}
	}
	for _, hf := range []map[string]*docx.HeaderFooter{doc.Headers, doc.Footers} {
		keys = keys[:0]
		for k := range hf {
			keys = append(keys, k)
		}
		sort.Strings(keys)
		d.f("hf %d\n", len(keys))
		for _, k := range keys {
			d.f("hf %q %d\n", k, len(hf[k].Blocks))
			d.blocks(hf[k].Blocks)
		}
	}
	for _, n := range []*docx.Notes{doc.Footnotes, doc.Endnotes} {
		if n == nil {
			d.f("notes -\n")
			continue
		}
		var ids []int
		for id := range n.ByID {
			ids = append(ids, id)
		}
		sort.Ints(ids)
		d.f("notes %d\n", len(ids))
		for _, id := range ids {
			d.f("note %d %d\n", id, len(n.ByID[id]))
			d.blocks(n.ByID[id])
		}
	}
	if doc.Comments == nil {
		d.f("comments -\n")
	} else {
		var ids []int
		for id := range doc.Comments {
			ids = append(ids, id)
		}
		sort.Ints(ids)
		d.f("comments %d\n", len(ids))
		for _, id := range ids {
			c := doc.Comments[id]
			d.f("comment %d %d %q %q %q %d\n", id, c.ID, c.Author, c.Initials, c.Date, len(c.Body))
			d.blocks(c.Body)
		}
	}
	return d.b.String()
}

func TestRecordDOCX(t *testing.T) {
	dir := os.Getenv("OMNIDOC_RECORD_DIR")
	if dir == "" {
		t.Skip("OMNIDOC_RECORD_DIR not set")
	}
	cases := portDocxCorpus(t)
	cases = append(cases, portDocxSeeds()...)
	cases = append(cases, portDocxDamaged(cases)...)
	var buf bytes.Buffer
	buf.WriteString("DOCXR1\x00\x00")
	put := func(b []byte) {
		buf.Write(binary.LittleEndian.AppendUint32(nil, uint32(len(b))))
		buf.Write(b)
	}
	errs := 0
	for _, c := range cases {
		var tr string
		if strings.HasPrefix(c.name, "fixed/") && strings.Contains(c.name, "deep") {
			// Go reads these (slowly for the seed); the port rejects them.
			tr = "skipped"
		} else if doc, err := docx.OpenBytes(t.Context(), portDocxGoInput(c.data)); err != nil {
			tr = "error " + err.Error() + "\n"
			errs++
		} else {
			tr = portDocxDump(doc)
		}
		put([]byte(c.name))
		put(c.data)
		put([]byte(tr))
	}
	if err := os.WriteFile(filepath.Join(dir, "docx.bin"), buf.Bytes(), 0o644); err != nil {
		t.Fatal(err)
	}
	t.Logf("docx.bin: %d cases, %d errors", len(cases), errs)
}

// TestRecordDOCXWrite records the DOCX package writer for the Rust port
// (rust/crates/docx, tests/write.rs): for each package of the reader corpus
// that Go reads, the parts of docx.Bytes of the document, or its error.
func TestRecordDOCXWrite(t *testing.T) {
	dir := os.Getenv("OMNIDOC_RECORD_DIR")
	if dir == "" {
		t.Skip("OMNIDOC_RECORD_DIR not set")
	}
	cases := portDocxCorpus(t)
	cases = append(cases, portDocxSeeds()...)
	cases = append(cases, portDocxDamaged(cases)...)
	var buf bytes.Buffer
	buf.WriteString("DOCXW1\x00\x00")
	put := func(b []byte) {
		buf.Write(binary.LittleEndian.AppendUint32(nil, uint32(len(b))))
		buf.Write(b)
	}
	cases = append(cases, portDocxWriteCrafted()...)
	n, errs := 0, 0
	record := func(name string, data []byte, doc *docx.Document) {
		var tr string
		if out, err := docx.Bytes(t.Context(), doc); err != nil {
			tr = "error " + err.Error() + "\n"
			errs++
		} else {
			tr = portDocxParts(out)
		}
		put([]byte(name))
		put(data)
		put([]byte(tr))
		n++
	}
	for _, c := range cases {
		if strings.HasPrefix(c.name, "fixed/") {
			continue
		}
		doc, err := docx.OpenBytes(t.Context(), portDocxGoInput(c.data))
		if err != nil {
			continue
		}
		record(c.name, c.data, doc)
	}
	// A built document has no package; tests/write.rs builds the same
	// model by name.
	for _, b := range portDocxBuilt() {
		record("built/"+b.name, nil, b.doc)
	}
	if err := os.WriteFile(filepath.Join(dir, "docxw.bin"), buf.Bytes(), 0o644); err != nil {
		t.Fatal(err)
	}
	t.Logf("docxw.bin: %d cases, %d errors", n, errs)
}

// portDocxParts is the transcript of a written package: each part in
// order, as text when it is XML and as its length and hash else.
func portDocxParts(data []byte) string {
	parts, ok := portZipEntries(data)
	if !ok {
		return "bad zip\n"
	}
	var b strings.Builder
	for _, p := range parts {
		if strings.HasSuffix(p[0], ".xml") || strings.HasSuffix(p[0], ".rels") {
			fmt.Fprintf(&b, "part %s\n%s\n", p[0], p[1])
		} else {
			fmt.Fprintf(&b, "part %s %d %x\n", p[0], len(p[1]), pdFNV([]byte(p[1])))
		}
	}
	return b.String()
}

// portDocxWriteCrafted are packages for the parts of the writer that the
// reader corpus does not reach.
func portDocxWriteCrafted() []portDocxCase {
	var out []portDocxCase
	add := func(name string, data []byte) { out = append(out, portDocxCase{"write/" + name, data}) }
	add("escapes", pdPkg(pdP(pdR(`<w:t>a&gt;b&lt;c&amp;d "q" 'a'</w:t>`)+
		`<w:hyperlink w:anchor="x&quot;y&lt;&amp;">`+pdR(`<w:t>in</w:t>`)+`</w:hyperlink>`+
		`<w:hyperlink r:id="rId1x">`+pdR(`<w:t>odd</w:t>`)+`</w:hyperlink>`),
		[2]string{"word/_rels/document.xml.rels", pdRels(
			[3]string{"rId1x", "hyperlink", "https://e.example/?a=1&amp;b=&quot;2&quot;"},
			[3]string{"rId2", "hyperlink", "https://e.example/2"},
			[3]string{"rId10", "hyperlink", "https://e.example/10"},
			[3]string{"rIdA", "hyperlink", "https://e.example/A"},
			[3]string{"rId", "hyperlink", "https://e.example/none"},
			[3]string{"rId-", "hyperlink", "https://e.example/minus"},
			[3]string{"R3f", "hyperlink", "https://e.example/R"},
			[3]string{"zz", "hyperlink", "https://e.example/zz"},
			[3]string{"rIc", "hyperlink", "https://e.example/c"},
			[3]string{"rIe", "hyperlink", "https://e.example/e"},
			[3]string{"rI", "image", "media/a.JPG"})},
		[2]string{"word/media/a.JPG", "jpeg"}, [2]string{"word/media/b.jpg", "jpeg2"}, [2]string{"word/media/noext", "x"},
		[2]string{"word/media/c.xml", "<x/>"}, [2]string{"word/media/d.Rels", "r"}, [2]string{"word/media/e.gif", "g"}, [2]string{"word/media/f.GIF", "g"}))
	add("props", pdPkg(
		pdP(`<w:pPr><w:spacing w:line="300" w:lineRule="atLeast"/><w:ind w:hanging="1"/></w:pPr>`+
			pdR(`<w:rPr><w:u w:val="single" w:color="102030"/><w:rPrChange w:id="4"><w:rPr/></w:rPrChange></w:rPr><w:t>u</w:t>`)+
			pdR(`<w:footnoteReference w:id="0"/>`)+pdR(`<w:endnoteReference w:id="0"/>`)+pdR(`<w:commentReference w:id="0"/>`))+
			`<w:tbl><w:tblPr><w:tblW w:w="2500" w:type="pct"/></w:tblPr><w:tr><w:tc>`+pdP(pdR(`<w:t>c</w:t>`))+`</w:tc></w:tr></w:tbl>`,
		pdStyles(`<w:style w:type="character" w:default="1" w:styleId="Chars"><w:name w:val="chars"/></w:style><w:style w:type="paragraph" w:styleId="Body"/>`),
		pdNumbering(`<w:abstractNum w:abstractNumId="3"><w:lvl w:ilvl="0"><w:numFmt w:val="upperRoman"/><w:pPr><w:ind w:hanging="360"/></w:pPr></w:lvl><w:lvl w:ilvl="1"><w:pPr><w:ind w:left="720"/></w:pPr></w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="3"/></w:num>`)))
	return out
}

type portDocxBuiltCase struct {
	name string
	doc  *docx.Document
}

// portDocxBuilt are documents built in code: the states of the model that
// a read does not give. tests/write.rs builds the same documents.
func portDocxBuilt() []portDocxBuiltCase {
	rgb := func(r, g, b uint8) color.RGBA { return color.RGBA{R: r, G: g, B: b, A: 0xFF} }
	text := func(s string) docx.ParaChild { return docx.ParaChild{Run: &docx.Run{Text: s}} }
	para := func(cs ...docx.ParaChild) docx.Block {
		return docx.Block{Paragraph: &docx.Paragraph{Content: cs}}
	}
	hl := func(name string, c color.RGBA) docx.ParaChild {
		return docx.ParaChild{Run: &docx.Run{Text: "h", Props: docx.RunProps{HasHighlight: true, Highlight: c, HighlightName: name}}}
	}
	link := func(target, anchor, s string) docx.ParaChild {
		return docx.ParaChild{Hyperlink: &docx.Hyperlink{Target: target, Anchor: anchor, Runs: []docx.Run{{Text: s}}}}
	}

	doc := &docx.Document{Styles: docx.DefaultStyles(), Comments: map[int]*docx.Comment{}}
	img := doc.AddImage("pic.png", []byte("png bytes"))
	again := doc.AddImage("pic.png", []byte("other bytes"))
	jpg := doc.AddImage("b.JPG", []byte("jpeg bytes"))
	doc.Rels["custom"] = docx.Relationship{ID: "custom", Target: "word/../customXml/item1.xml", Type: pdRelNS + "customXml"}
	doc.Rels["zz"] = docx.Relationship{ID: "zz", Target: "word/foo.xml", Type: pdRelNS + "footer"}
	doc.Rels["odd"] = docx.Relationship{ID: "odd", Target: "customXml/./x//y.xml", Type: pdRelNS + "customXml"}
	doc.Styles.DefaultParaID = "CodeChar"
	doc.ExtraParts = map[string][]byte{"customXml/item1.xml": []byte("<a/>"), "customXml/item2.xml": []byte("<b/>")}
	doc.Headers = map[string]*docx.HeaderFooter{"h1": {Blocks: []docx.Block{para(text("head"))}}, "zz": {Blocks: []docx.Block{para(text("second"))}}}
	doc.Footers = map[string]*docx.HeaderFooter{"f9": {Blocks: []docx.Block{para(text("foot"))}}}
	doc.Numbering = &docx.Numbering{
		Abstract:  map[int]map[int]docx.NumLevel{1: {0: {Format: docx.NumFmtUpperLetter, Text: "%1)", Hanging: 360, HasHanging: true}}},
		Instances: map[int]docx.NumInstance{5: {AbstractID: 1, Overrides: map[int]docx.LevelOverride{0: {Start: 3, HasStart: true}, 1: {}}}},
	}
	doc.Footnotes = &docx.Notes{ByID: map[int][]docx.Block{1: {para(text("note"))}}}
	doc.Endnotes = &docx.Notes{ByID: map[int][]docx.Block{}}
	doc.Body = []docx.Block{
		para(link("https://a.example/?x=1&y=2", "", "one"), link("https://a.example/?x=1&y=2", "", "two"),
			link("https://b.example/", "frag", "three"), link("", "top", "four"),
			hl("", rgb(0xFF, 0xFF, 0)), hl("none", rgb(1, 2, 3)), hl("", rgb(1, 2, 3)), hl("hex", rgb(0, 0xFF, 0)),
			docx.ParaChild{Run: &docx.Run{CommentRef: 0, HasCommentRef: true}},
			docx.ParaChild{Run: &docx.Run{FootnoteRef: 1}},
			docx.ParaChild{Drawing: &docx.Drawing{RelID: img, WidthEMU: 9144, HeightEMU: 4572, Description: "a \"q\" <b> & c\x1f", Title: "t&"}},
			docx.ParaChild{Drawing: &docx.Drawing{RelID: again, Anchored: true}},
			docx.ParaChild{Drawing: &docx.Drawing{RelID: jpg, Anchored: true, AlignH: "<r>", WrapKind: "through"}},
			text("\tx\t"), text("  "), text("\u00a0nb"), text("c\u0001t\u000bl \ufffe\uffff"),
			docx.ParaChild{Revision: &docx.Revision{Kind: docx.RevisionDelete, ID: 3, Content: []docx.ParaChild{link("https://a.example/?x=1&y=2", "", "gone")}}}),
		{Paragraph: &docx.Paragraph{Props: docx.ParagraphProps{ILvl: 2, NumID: 5, HasNum: true, FirstLine: -720, HasFirstLine: true,
			PPrChange: &docx.ParaPropsChange{Mark: docx.RevisionMark{ID: 8, Author: "A&B"}}},
			Content: []docx.ParaChild{{Run: &docx.Run{Text: "r", Props: docx.RunProps{Family: "Mono", RPrChange: &docx.RunPropsChange{Mark: docx.RevisionMark{ID: 9}}}}}}}},
		{Table: &docx.Table{Props: docx.TableProps{WidthPct: 5000, Justify: docx.JustifyCenter},
			Rows: []docx.TableRow{{Props: docx.RowProps{HeightDxa: 400}, Cells: []docx.TableCell{
				{GridSpan: 0},
				{GridSpan: 2, Props: docx.CellProps{WidthDxa: 100, VAlign: docx.VAlignBottom,
					TcPrChange: &docx.CellPropsChange{Mark: docx.RevisionMark{ID: 1, Date: "d"}, Previous: docx.CellProps{WidthDxa: 50, Shading: docx.Shading{Fill: rgb(1, 2, 3), HasFill: true}, VAlign: docx.VAlignCenter}}},
					Blocks: []docx.Block{para(text("cell"))}},
			}}}}},
	}

	bad := func(name string, child docx.ParaChild, rels map[string]docx.Relationship) portDocxBuiltCase {
		return portDocxBuiltCase{name, &docx.Document{Rels: rels, Body: []docx.Block{para(child)}}}
	}
	imgRel := map[string]docx.Relationship{"rId1": {ID: "rId1", Target: "word/media/x.png", Type: pdRelNS + "image"}}
	return []portDocxBuiltCase{
		{"hand", doc},
		{"empty", &docx.Document{}},
		bad("drawing-no-rel", docx.ParaChild{Drawing: &docx.Drawing{}}, nil),
		bad("drawing-unknown-rel", docx.ParaChild{Drawing: &docx.Drawing{RelID: "rId7"}}, nil),
		bad("drawing-no-media", docx.ParaChild{Drawing: &docx.Drawing{RelID: "rId1"}}, imgRel),
		bad("link-unknown-rel", docx.ParaChild{Hyperlink: &docx.Hyperlink{RelID: "rId4", Runs: []docx.Run{{Text: "x"}}}}, imgRel),
	}
}
