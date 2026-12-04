package omnidoc

// TestRecordDOCXBoxes records the lowering of DOCX to boxes for the Rust
// port (rust/crates/omnidoc/src/docx.rs, tests/docx_boxes.rs): for each
// package that the reader opens, the box tree of the body, the running
// header and footer, and the @page rules of the section. It does nothing
// unless OMNIDOC_RECORD_DIR is set.

import (
	"bufio"
	"bytes"
	"encoding/binary"
	"fmt"
	"image"
	"image/png"
	"os"
	"path/filepath"
	"reflect"
	"sort"
	"strconv"
	"strings"
	"testing"
	"unsafe"

	"github.com/nathanstitt/omnidoc/pkg/docx"
	docxcssbox "github.com/nathanstitt/omnidoc/pkg/internal/cssbox"
	"github.com/nathanstitt/omnidoc/pkg/internal/layout/cssbox"
	"github.com/nathanstitt/omnidoc/pkg/internal/style"
)

// pdbDump is portDump of pkg/internal/layout/css/portboxes_test.go.
func pdbDump(b *strings.Builder, v reflect.Value) {
	switch v.Kind() {
	case reflect.Struct:
		b.WriteByte('{')
		for i := 0; i < v.NumField(); i++ {
			b.WriteString(v.Type().Field(i).Name)
			b.WriteByte(':')
			pdbDump(b, v.Field(i))
			b.WriteByte(';')
		}
		b.WriteByte('}')
	case reflect.String:
		pdbDumpString(b, v.String())
	case reflect.Bool:
		if v.Bool() {
			b.WriteByte('t')
		} else {
			b.WriteByte('f')
		}
	case reflect.Int, reflect.Int8, reflect.Int16, reflect.Int32, reflect.Int64:
		b.WriteString(strconv.FormatInt(v.Int(), 10))
	case reflect.Uint, reflect.Uint8, reflect.Uint16, reflect.Uint32, reflect.Uint64:
		b.WriteString(strconv.FormatUint(v.Uint(), 10))
	case reflect.Float32, reflect.Float64:
		f := v.Float()
		fmt.Fprintf(b, "f%016x", *(*uint64)(unsafe.Pointer(&f)))
	case reflect.Slice, reflect.Array:
		fmt.Fprintf(b, "[%d:", v.Len())
		for i := 0; i < v.Len(); i++ {
			pdbDump(b, v.Index(i))
			b.WriteByte(',')
		}
		b.WriteByte(']')
	case reflect.Pointer:
		if v.IsNil() {
			b.WriteString("nil")
			return
		}
		b.WriteByte('&')
		pdbDump(b, v.Elem())
	case reflect.Map:
		keys := v.MapKeys()
		sort.Slice(keys, func(i, j int) bool { return keys[i].String() < keys[j].String() })
		fmt.Fprintf(b, "map[%d:", len(keys))
		for _, k := range keys {
			pdbDumpString(b, k.String())
			b.WriteByte('=')
			pdbDump(b, v.MapIndex(k))
			b.WriteByte(',')
		}
		b.WriteByte(']')
	default:
		panic("pdbDump: kind " + v.Kind().String())
	}
}

func pdbDumpString(b *strings.Builder, s string) {
	b.WriteByte('"')
	for i := 0; i < len(s); i++ {
		c := s[i]
		if c < 0x20 || c >= 0x7F || c == '"' || c == '\\' {
			fmt.Fprintf(b, "\\x%02x", c)
		} else {
			b.WriteByte(c)
		}
	}
	b.WriteByte('"')
}

// pdbWriter is portBoxWriter of pkg/internal/layout/css/portboxes_test.go.
type pdbWriter struct {
	w     *bufio.Writer
	dumps map[string]uint32
	boxes int
}

func (p *pdbWriter) put(v any) { _ = binary.Write(p.w, binary.LittleEndian, v) }

func (p *pdbWriter) str(s string) {
	p.put(uint32(len(s)))
	_, _ = p.w.WriteString(s)
}

func (p *pdbWriter) dump(v any) {
	var sb strings.Builder
	pdbDump(&sb, reflect.ValueOf(v))
	s := sb.String()
	i, ok := p.dumps[s]
	if !ok {
		p.dumps[s] = uint32(len(p.dumps))
		p.put(uint32(0xFFFFFFFF))
		p.str(s)
		return
	}
	p.put(i)
}

func (p *pdbWriter) box(b *cssbox.Box) {
	p.boxes++
	p.put([5]uint8{uint8(b.Kind), uint8(b.Display), uint8(b.Formatting), uint8(b.Float), uint8(b.Position)})
	p.put([3]int32{int32(b.ColSpan), int32(b.RowSpan), int32(b.HeadingLvl)})
	p.str(b.RunningName)
	p.str(b.SemTag)
	p.str(b.Href)
	p.str(b.Text)
	p.dump(b.Style)
	p.put(b.Marker != nil)
	if b.Marker != nil {
		p.str(b.Marker.Text)
		p.put(b.Marker.Outside)
	}
	p.put(b.Replaced != nil)
	if r := b.Replaced; r != nil {
		p.str(r.Tag)
		p.put(uint8(r.Control))
		p.str(r.Text)
		keys := make([]string, 0, len(r.Attrs))
		for k := range r.Attrs {
			keys = append(keys, k)
		}
		sort.Strings(keys)
		p.put(uint32(len(keys)))
		for _, k := range keys {
			p.str(k)
			p.str(r.Attrs[k])
		}
		p.str("")
	}
	p.put(uint32(len(b.Children)))
	for _, c := range b.Children {
		p.box(c)
	}
}

// portDocxLowerFixed are Go defects of the lowering that the port does not
// copy.
func portDocxLowerFixed() []portDocxCase {
	tc := func(vm string) string {
		return `<w:tc><w:tcPr>` + vm + `</w:tcPr>` + pdP(pdR(`<w:t>c</w:t>`)) + `</w:tc>`
	}
	var levels strings.Builder
	for i := 0; i <= 12; i++ {
		fmt.Fprintf(&levels, `<w:lvl w:ilvl="%d"><w:numFmt w:val="decimal"/><w:lvlText w:val="%%%d."/></w:lvl>`, i, i+1)
	}
	var gridSpan portDocxCase
	for _, c := range portDocxSeeds() {
		if c.name == "fixed/seed-gridspan" {
			gridSpan = c
		}
	}
	return []portDocxCase{
		// A gridSpan of 2000000000: the port caps it at 1000.
		gridSpan,
		// A plain cell ends the vertical merge of its column; Go extends
		// the merge of row 0 over row 1 to the continue cell of row 2.
		{"fixed/row-span-ends", pdPkg(`<w:tbl><w:tr>` + tc(`<w:vMerge w:val="restart"/>`) + tc(``) + `</w:tr><w:tr>` + tc(``) + tc(``) + `</w:tr><w:tr>` + tc(`<w:vMerge/>`) + tc(``) + `</w:tr></w:tbl>`)},
		// Levels above 8 nest at level 8; Go makes a container for each
		// level up to ilvl.
		{"fixed/list-level-cap", pdPkg(pdP(`<w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr></w:pPr>`+pdR(`<w:t>zero</w:t>`))+
			pdP(`<w:pPr><w:numPr><w:ilvl w:val="12"/><w:numId w:val="1"/></w:numPr></w:pPr>`+pdR(`<w:t>twelve</w:t>`)),
			pdNumbering(`<w:abstractNum w:abstractNumId="0">`+levels.String()+`</w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>`))},
	}
}

// pdRedPNG is a red 8x8 PNG.
func pdRedPNG() []byte {
	m := image.NewRGBA(image.Rect(0, 0, 8, 8))
	for i := 0; i < len(m.Pix); i += 4 {
		m.Pix[i], m.Pix[i+3] = 0xFF, 0xFF
	}
	var b bytes.Buffer
	if err := png.Encode(&b, m); err != nil {
		panic(err)
	}
	return b.Bytes()
}

// portDocxLowerCases are the cases of the lowering: lists, tables, runs and
// headers beyond the reader corpus.
func portDocxLowerCases() []portDocxCase {
	num := pdNumbering(`<w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:start w:val="3"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/></w:lvl><w:lvl w:ilvl="1"><w:numFmt w:val="lowerRoman"/><w:lvlText w:val="(%2)"/></w:lvl><w:lvl w:ilvl="2"><w:numFmt w:val="bullet"/><w:lvlText w:val=""/></w:lvl><w:lvl w:ilvl="3"><w:numFmt w:val="upperLetter"/><w:lvlText w:val="no placeholder"/></w:lvl><w:lvl w:ilvl="4"><w:numFmt w:val="none"/></w:lvl><w:lvl w:ilvl="5"><w:numFmt w:val="upperRoman"/><w:lvlText w:val="%9%"/></w:lvl></w:abstractNum>` +
		`<w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num><w:num w:numId="2"><w:abstractNumId w:val="0"/><w:lvlOverride w:ilvl="0"><w:startOverride w:val="10"/></w:lvlOverride></w:num>`)
	item := func(ilvl, numID int, text string) string {
		return pdP(fmt.Sprintf(`<w:pPr><w:numPr><w:ilvl w:val="%d"/><w:numId w:val="%d"/></w:numPr></w:pPr>`, ilvl, numID) + pdR(`<w:t>`+text+`</w:t>`))
	}
	lists := item(0, 1, "a") + item(1, 1, "a.i") + item(1, 1, "a.ii") + item(3, 1, "jump") + item(0, 1, "b") + item(2, 1, "bullet") + item(4, 1, "none") + item(5, 1, "roman") +
		pdP(pdR(`<w:t>break</w:t>`)) + item(0, 1, "c") + item(0, 2, "other list") + item(-1, 1, "negative") + item(0, 7, "unknown num") +
		pdP(`<w:pPr><w:numPr><w:ilvl w:val="1"/><w:numId w:val="1"/></w:numPr></w:pPr>`+pdR(`<w:drawing><wp:anchor><wp:wrapSquare/><wp:positionH><wp:align>left</wp:align></wp:positionH><a:blip r:embed="i"/></wp:anchor></w:drawing>`)+pdR(`<w:t>float first</w:t>`)) +
		pdP(`<w:pPr><w:numPr><w:numId w:val="1"/></w:numPr></w:pPr>`+pdR(`<w:t>x</w:t><w:br w:type="page"/><w:t>after page break</w:t>`)) + item(1, 1, "deeper after split")
	styles := pdStyles(`<w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii="Georgia"/><w:sz w:val="20"/><w:color w:val="333333"/></w:rPr></w:rPrDefault><w:pPrDefault><w:pPr><w:spacing w:after="100" w:line="276" w:lineRule="auto"/><w:pageBreakBefore w:val="0"/></w:pPr></w:pPrDefault></w:docDefaults>` +
		`<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:pPr><w:jc w:val="both"/></w:pPr><w:rPr><w:i/></w:rPr></w:style>` +
		`<w:style w:type="paragraph" w:styleId="Heading2"><w:basedOn w:val="Normal"/><w:pPr><w:spacing w:before="200" w:line="300" w:lineRule="exact"/><w:ind w:left="100" w:hanging="50"/><w:pBdr><w:top w:val="single" w:sz="4"/></w:pBdr></w:pPr><w:rPr><w:b/><w:sz w:val="32"/><w:vertAlign w:val="subscript"/><w:caps/></w:rPr></w:style>` +
		`<w:style w:type="paragraph" w:styleId="Heading 9"><w:basedOn w:val="Heading2"/></w:style><w:style w:type="paragraph" w:styleId="Loop1"><w:basedOn w:val="Loop2"/><w:rPr><w:u/></w:rPr></w:style><w:style w:type="paragraph" w:styleId="Loop2"><w:basedOn w:val="Loop1"/><w:rPr><w:strike/></w:rPr><w:pPr><w:spacing w:line="360" w:lineRule="atLeast"/></w:pPr></w:style>` +
		`<w:style w:type="character" w:styleId="CodeChar"><w:rPr><w:rFonts w:ascii="Courier New"/><w:shd w:fill="EEEEEE"/></w:rPr></w:style><w:style w:type="paragraph" w:styleId="Code Block"/><w:style w:type="paragraph" w:styleId="IntenseQuote"/>`)
	paras := pdP(`<w:pPr><w:pStyle w:val="Heading2"/></w:pPr>`+pdR(`<w:t>Heading two</w:t>`)) + pdP(`<w:pPr><w:pStyle w:val="Heading 9"/><w:spacing w:line="0"/></w:pPr>`+pdR(`<w:t>Heading nine</w:t>`)) +
		pdP(`<w:pPr><w:pStyle w:val="Loop1"/></w:pPr>`+pdR(`<w:t>loop</w:t>`)) + pdP(`<w:pPr><w:pStyle w:val="Loop2"/><w:jc w:val="center"/></w:pPr>`+pdR(`<w:t>loop two</w:t>`)) +
		pdP(`<w:pPr><w:pStyle w:val="Heading0"/></w:pPr>`+pdR(`<w:t>not a heading</w:t>`)) +
		pdP(pdR(`<w:drawing><wp:inline><wp:wrapSquare/><wp:positionH><wp:align>left</wp:align></wp:positionH><a:blip r:embed="i"/></wp:inline></w:drawing>`)) +
		pdP(`<w:pPr><w:pStyle w:val="Code Block"/></w:pPr>`+pdR(`<w:rPr><w:rStyle w:val="CodeChar"/></w:rPr><w:t>code()</w:t>`)+pdR(`<w:rPr><w:rStyle w:val="Code"/><w:highlight w:val="yellow"/><w:shd w:fill="00FF00"/></w:rPr><w:t>code2</w:t>`)) +
		pdP(`<w:pPr><w:pStyle w:val="IntenseQuote"/><w:pageBreakBefore/></w:pPr>`+pdR(`<w:rPr><w:smallCaps/><w:u/><w:strike/><w:vertAlign w:val="superscript"/></w:rPr><w:t>quote</w:t>`)+pdR(`<w:footnoteReference w:id="3"/>`)+pdR(`<w:endnoteReference w:id="0"/>`)+pdR(`<w:t>a</w:t><w:br/><w:t>b</w:t><w:br w:type="column"/>`)) +
		pdP(pdR(`<w:t>x</w:t><w:br w:type="page"/><w:br w:type="page"/>`)+`<w:hyperlink r:id="L">`+pdR(`<w:rPr><w:b/></w:rPr><w:t>link</w:t>`)+pdR(`<w:br/>`)+`</w:hyperlink><w:hyperlink w:anchor="a">`+pdR(`<w:t>anchor only</w:t>`)+`</w:hyperlink><w:del>`+pdR(`<w:delText>gone</w:delText>`)+`</w:del><w:ins>`+pdR(`<w:t>kept</w:t>`)+`<w:ins>`+pdR(`<w:t>kept2</w:t>`)+`</w:ins></w:ins><w:commentRangeStart w:id="1"/>`+pdR(`<w:commentReference w:id="1"/>`)) +
		pdP(pdR(`<w:drawing><wp:inline><wp:extent cx="1270000" cy="635000"/><a:blip r:embed="i"/></wp:inline></w:drawing><w:drawing><wp:anchor><wp:wrapSquare/><wp:positionH><wp:align>right</wp:align></wp:positionH><wp:extent cx="12699" cy="0"/><a:blip r:embed="i"/></wp:anchor></w:drawing><w:drawing><wp:anchor><wp:wrapTight/><wp:positionH><wp:align>left</wp:align></wp:positionH><a:blip r:embed="i"/></wp:anchor></w:drawing><w:drawing><wp:anchor><wp:wrapSquare/><wp:positionH><wp:align>center</wp:align></wp:positionH><a:blip r:embed="i"/></wp:anchor></w:drawing>`))
	tables := `<w:tbl><w:tblPr><w:tblW w:w="4000" w:type="pct"/><w:tblBorders><w:top w:val="single" w:sz="12" w:color="FF0000"/><w:bottom w:val="nil" w:sz="8"/><w:left w:val="dashed" w:sz="0"/><w:right w:val="single" w:sz="3"/></w:tblBorders><w:shd w:fill="F0F0F0"/></w:tblPr>` +
		`<w:tr><w:trPr><w:tblHeader/></w:trPr><w:tc><w:tcPr><w:gridSpan w:val="2"/><w:vMerge w:val="restart"/><w:shd w:fill="AABBCC"/><w:vAlign w:val="bottom"/><w:tcW w:w="3000"/><w:tcBorders><w:left w:val="single" w:sz="4" w:color="00FF00"/></w:tcBorders></w:tcPr>` + item(0, 1, "in cell") + item(0, 1, "in cell 2") + `</w:tc><w:tc>` + pdP(pdR(`<w:t>h2</w:t>`)) + `</w:tc></w:tr>` +
		`<w:tr><w:tc><w:tcPr><w:gridSpan w:val="2"/><w:vMerge/></w:tcPr></w:tc><w:tc><w:tcPr><w:vAlign w:val="center"/></w:tcPr>` + pdP(``) + `</w:tc></w:tr>` +
		`<w:tr><w:tc><w:tcPr><w:gridSpan w:val="2"/><w:vMerge/></w:tcPr></w:tc><w:tc><w:tcPr><w:vMerge w:val="restart"/></w:tcPr></w:tc></w:tr><w:tr><w:tc/><w:tc/><w:tc><w:tcPr><w:vMerge/></w:tcPr></w:tc></w:tr></w:tbl>` +
		`<w:tbl><w:tblPr><w:tblW w:w="7200" w:type="dxa"/></w:tblPr><w:tr><w:tc><w:tcPr><w:vMerge/></w:tcPr></w:tc></w:tr></w:tbl>`
	sect := `<w:sectPr><w:headerReference w:type="default" r:id="H"/><w:footerReference w:type="default" r:id="F"/><w:pgSz w:w="11907" w:h="16839"/><w:pgMar w:top="1417" w:right="1133" w:bottom="1134" w:left="1418" w:header="708" w:footer="708" w:gutter="0"/></w:sectPr>`
	rels := [2]string{"word/_rels/document.xml.rels", pdRels([3]string{"L", "hyperlink", "https://example.org/x"}, [3]string{"i", "image", "media/i.png"}, [3]string{"H", "header", "header1.xml"}, [3]string{"F", "footer", "footer1.xml"})}
	hdr := [2]string{"word/header1.xml", `<?xml version="1.0"?><w:hdr ` + pdW + `>` + pdP(`<w:pPr><w:jc w:val="right"/></w:pPr>`+pdR(`<w:t>Header</w:t>`)+`<w:hyperlink r:id="L">`+pdR(`<w:t>hdr link</w:t>`)+`</w:hyperlink>`) + item(0, 1, "header list") + `</w:hdr>`}
	ftr := [2]string{"word/footer1.xml", `<?xml version="1.0"?><w:ftr ` + pdW + `><w:tbl><w:tr><w:tc>` + pdP(pdR(`<w:t>footer cell</w:t>`)) + `</w:tc></w:tr></w:tbl></w:ftr>`}
	png := [2]string{"word/media/i.png", "\x89PNG\r\n\x1a\n"}
	return []portDocxCase{
		{"lower/lists", pdPkg(lists, num, rels, png)},
		{"lower/lists-no-numbering", pdPkg(lists)},
		{"lower/paragraphs", pdPkg(paras, styles, rels, png)},
		{"lower/paragraphs-no-styles", pdPkg(paras, rels)},
		{"lower/tables", pdPkg(tables, num)},
		{"lower/sections", pdPkg(pdP(pdR(`<w:t>body</w:t>`))+sect, rels, hdr, ftr, num)},
		{"lower/default-page-break", pdPkg(pdP(pdR(`<w:t>one</w:t>`))+pdP(`<w:pPr><w:pageBreakBefore w:val="0"/></w:pPr>`+pdR(`<w:t>two</w:t>`)),
			pdStyles(`<w:docDefaults><w:pPrDefault><w:pPr><w:pageBreakBefore/></w:pPr></w:pPrDefault></w:docDefaults>`))},
		// An external relationship is not loaded, also when its target is
		// the name of a media part.
		{"lower/external-image", pdPkg(pdP(pdR(`<w:drawing><wp:inline><wp:extent cx="5080000" cy="5080000"/><a:blip r:embed="x"/></wp:inline></w:drawing>`)),
			[2]string{"word/_rels/document.xml.rels", `<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="x" Type="` + pdRelNS + `image" Target="word/media/i.png" TargetMode="External"/></Relationships>`},
			[2]string{"word/media/i.png", string(pdRedPNG())})},
		{"lower/header-only", pdPkg(pdP(``)+`<w:sectPr><w:headerReference r:id="H"/><w:footerReference r:id="missing"/><w:pgSz w:w="12241"/></w:sectPr>`, rels, hdr)},
	}
}

func TestRecordDOCXBoxes(t *testing.T) {
	dir := os.Getenv("OMNIDOC_RECORD_DIR")
	if dir == "" {
		t.Skip("OMNIDOC_RECORD_DIR not set")
	}
	var cases []portDocxCase
	for _, c := range portDocxCorpus(t) {
		if !strings.HasPrefix(c.name, "fixed/") {
			cases = append(cases, c)
		}
	}
	cases = append(cases, portDocxLowerCases()...)
	cases = append(cases, portDocxDamaged(cases)...)
	cases = append(cases, portDocxLowerFixed()...)
	f, err := os.Create(filepath.Join(dir, "docx-boxes.bin"))
	if err != nil {
		t.Fatal(err)
	}
	p := &pdbWriter{w: bufio.NewWriterSize(f, 1<<20), dumps: map[string]uint32{}}
	_, _ = p.w.WriteString("ODXB1\x00")
	p.put(uint32(len(cases)))
	opened := 0
	for _, c := range cases {
		p.str(c.name)
		p.str(string(c.data))
		d, err := docx.OpenBytes(t.Context(), portDocxGoInput(c.data))
		p.put(err == nil)
		if err != nil {
			continue
		}
		opened++
		r := style.NewResolver(d, nil)
		p.box(docxcssbox.Lower(d, r))
		running := docxcssbox.LowerRunning(d, r)
		names := make([]string, 0, len(running))
		for n := range running {
			names = append(names, n)
		}
		sort.Strings(names)
		p.put(uint32(len(names)))
		for _, n := range names {
			p.str(n)
			p.box(running[n])
		}
		g := docxcssbox.Geometry(d)
		p.dump(docxPageSheet(g, running[docxcssbox.RunningHeaderName] != nil, running[docxcssbox.RunningFooterName] != nil).Pages)
	}
	if err := p.w.Flush(); err != nil {
		t.Fatal(err)
	}
	if err := f.Close(); err != nil {
		t.Fatal(err)
	}
	t.Logf("docx-boxes.bin: %d cases, %d opened, %d boxes", len(cases), opened, p.boxes)
}

// TestRecordDOCXFrontend records the DOCX frontend in the format of
// TestRecordXLSXFrontend: the reader corpus, the seeds and the lowering
// cases, with no damaged copies (the reader test has them).
func TestRecordDOCXFrontend(t *testing.T) {
	dir := os.Getenv("OMNIDOC_RECORD_DIR")
	if dir == "" {
		t.Skip("OMNIDOC_RECORD_DIR not set")
	}
	var cases []xlsxFrontCase
	all := append(portDocxCorpus(t), portDocxSeeds()...)
	for _, c := range append(all, portDocxLowerCases()...) {
		if strings.HasPrefix(c.name, "fixed/") {
			continue
		}
		cases = append(cases, xlsxFrontCase{name: c.name, data: c.data, goData: portDocxGoInput(c.data)})
	}
	recordFrontend(t, filepath.Join(dir, "docx-frontend.bin"), FormatDOCX, cases, func([]byte, []string) (string, bool) { return "", false })
}
