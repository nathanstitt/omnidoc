package pptx

// TestRecordPPTX records the reader for the Rust port (rust/crates/omnidoc,
// tests/pptx.rs): for each package, the Presentation fields or the error.
// It does nothing unless OMNIDOC_RECORD_DIR is set.

import (
	"archive/zip"
	"bytes"
	"encoding/binary"
	"encoding/hex"
	"fmt"
	"math/rand"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"testing"
	"time"

	genpptx "github.com/nathanstitt/omnidoc/testdata/gen/pptx"
)

func portHex(s string) string { return "x" + hex.EncodeToString([]byte(s)) }

func portZip(entries ...[2]string) []byte {
	var buf bytes.Buffer
	z := zip.NewWriter(&buf)
	stamp := time.Date(2000, 1, 1, 0, 0, 0, 0, time.UTC)
	for _, e := range entries {
		w, err := z.CreateHeader(&zip.FileHeader{Name: e[0], Method: zip.Deflate, Modified: stamp})
		if err != nil {
			panic(err)
		}
		if _, err := w.Write([]byte(e[1])); err != nil {
			panic(err)
		}
	}
	if err := z.Close(); err != nil {
		panic(err)
	}
	return buf.Bytes()
}

const (
	portRels  = `<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">`
	portRelNS = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/"
)

func portRel(id, typ, target string) string {
	return `<Relationship Id="` + id + `" Type="` + portRelNS + typ + `" Target="` + target + `"/>`
}

func portSld(body string) string {
	return `<?xml version="1.0"?><p:sld ` + ns + `><p:cSld><p:spTree>` + body + `</p:spTree></p:cSld></p:sld>`
}

func portSp(ph, xfrm, paras string) string {
	s := `<p:sp><p:nvSpPr><p:cNvPr id="2" name="s"/><p:cNvSpPr/><p:nvPr>` + ph + `</p:nvPr></p:nvSpPr><p:spPr>` + xfrm + `</p:spPr><p:txBody><a:bodyPr/>` + paras + `</p:txBody></p:sp>`
	return s
}

func portXfrm(x, y, w, h int) string {
	return fmt.Sprintf(`<a:xfrm><a:off x="%d" y="%d"/><a:ext cx="%d" cy="%d"/></a:xfrm>`, x, y, w, h)
}

func portPara(s string) string { return `<a:p><a:r><a:t>` + s + `</a:t></a:r></a:p>` }

// portDeck is a package: one presentation with the slides, each with its
// layout (slideLayout1) and its own extra relationships.
func portDeck(pres string, slides []string, slideRels []string, layout, master string, extra ...[2]string) []byte {
	var ids, rels strings.Builder
	for i := range slides {
		fmt.Fprintf(&ids, `<p:sldId id="%d" r:id="rId%d"/>`, 256+i, i+1)
		rels.WriteString(portRel(fmt.Sprintf("rId%d", i+1), "slide", fmt.Sprintf("slides/slide%d.xml", i+1)))
	}
	if pres == "" {
		pres = `<?xml version="1.0"?><p:presentation ` + ns + `><p:sldIdLst>%s</p:sldIdLst><p:sldSz cx="9144000" cy="6858000"/></p:presentation>`
	}
	entries := [][2]string{
		{"[Content_Types].xml", `<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"/>`},
		{"_rels/.rels", portRels + portRel("rId1", "officeDocument", "ppt/presentation.xml") + `</Relationships>`},
		{"ppt/presentation.xml", strings.Replace(pres, "%s", ids.String(), 1)},
		{"ppt/_rels/presentation.xml.rels", portRels + rels.String() + `</Relationships>`},
		{"ppt/slideLayouts/slideLayout1.xml", layout},
		{"ppt/slideLayouts/_rels/slideLayout1.xml.rels", portRels + portRel("rId1", "slideMaster", "../slideMasters/slideMaster1.xml") + `</Relationships>`},
		{"ppt/slideMasters/slideMaster1.xml", master},
	}
	for i, s := range slides {
		r := portRel("rIdL", "slideLayout", "../slideLayouts/slideLayout1.xml")
		if i < len(slideRels) {
			r += slideRels[i]
		}
		entries = append(entries, [2]string{fmt.Sprintf("ppt/slides/slide%d.xml", i+1), s},
			[2]string{fmt.Sprintf("ppt/slides/_rels/slide%d.xml.rels", i+1), portRels + r + `</Relationships>`})
	}
	return portZip(append(entries, extra...)...)
}

func portLayout(tag, body string) string {
	return `<?xml version="1.0"?><p:` + tag + ` ` + ns + `><p:cSld><p:spTree>` + body + `</p:spTree></p:cSld></p:` + tag + `>`
}

type portCase struct {
	name string
	data []byte
}

// PortCases are the packages of the recording; the frontend recorder of
// pkg/omnidoc takes some of them.
func PortCases() []portCase {
	var cases []portCase
	add := func(name string, data []byte) { cases = append(cases, portCase{name, data}) }
	for i, s := range pptxSeeds() {
		add(fmt.Sprintf("seed/%d", i), s)
	}
	png := []byte("\x89PNG\r\n\x1a\n" + strings.Repeat("\x00", 40))
	emptyLayout := portLayout("sldLayout", "")
	emptyMaster := portLayout("sldMaster", "")
	one := func(name, slide string) {
		add(name, portDeck("", []string{slide}, nil, emptyLayout, emptyMaster))
	}

	// Inheritance of placeholder frames.
	master := portLayout("sldMaster", portSp(`<p:ph type="title"/>`, portXfrm(100, 200, 300, 400), "")+
		portSp(`<p:ph type="body" idx="1"/>`, portXfrm(1000, 2000, 3000, 4000), "")+
		portSp(`<p:ph idx="7"/>`, portXfrm(7, 7, 7, 7), "")+
		portSp(`<p:ph/>`, portXfrm(5, 5, 5, 5), "")+
		portSp(`<p:ph type="dt"/>`, ``, ""))
	layout := portLayout("sldLayout", portSp(`<p:ph type="body" idx="1"/>`, portXfrm(12700, 25400, 38100, 50800), "")+
		portSp(`<p:ph type="ftr" idx="9"/>`, `<a:xfrm><a:off x="x" x="127"/><a:ext cx="254"/></a:xfrm>`, ""))
	inherit := portSld(portSp(`<p:ph type="title"/>`, ``, portPara("T")) +
		portSp(`<p:ph type="body" idx="1"/>`, ``, portPara("exact")) +
		portSp(`<p:ph type="body" idx="42"/>`, ``, portPara("type only")) +
		portSp(`<p:ph type="nope" idx="7"/>`, ``, portPara("idx only")) +
		portSp(`<p:ph idx="9"/>`, ``, portPara("idx of a typed")) +
		portSp(`<p:ph type="sldNum"/>`, ``, portPara("both empty")) +
		portSp(`<p:ph type="dt"/>`, ``, portPara("no frame")) +
		portSp(`<p:ph type="body" idx="1"/>`, portXfrm(1, 2, 3, 4), portPara("own frame")) +
		portSp(`<p:ph type="ctrTitle"/>`, `<a:xfrm><a:off x="0" y="0"/></a:xfrm>`, portPara("ctr")) +
		portSp(``, ``, portPara("plain")))
	add("inherit/master-layout", portDeck("", []string{inherit}, nil, layout, master))
	add("inherit/no-master", portZip([2]string{"[Content_Types].xml", "x"},
		[2]string{"ppt/presentation.xml", `<p:presentation ` + ns + `><p:sldIdLst><p:sldId r:id="a" id="b"/><p:sldId id="1" r:id="s"/></p:sldIdLst></p:presentation>`},
		[2]string{"ppt/_rels/presentation.xml.rels", portRels + portRel("s", "slide", "slides/s.xml") + portRel("a", "slide", "slides/s.xml") + `</Relationships>`},
		[2]string{"ppt/slides/s.xml", inherit},
		[2]string{"ppt/slides/_rels/s.xml.rels", portRels + portRel("l", "slideLayout", "/ppt/layout.xml") + `</Relationships>`},
		[2]string{"ppt/slides/ppt/layout.xml", layout}))
	add("inherit/bad-layout", portDeck("", []string{inherit}, nil, `<p:sldLayout><p:sp>`, master))

	// Paragraphs and runs.
	paras := `<a:p><a:pPr lvl="1" algn="ctr"><a:buChar char="-"/></a:pPr><a:r><a:rPr b="true" i="0" sz="1850"><a:solidFill><a:srgbClr val="aa00ff"/></a:solidFill></a:rPr><a:t>one &amp; &lt;two&gt;</a:t></a:r><a:br/><a:r><a:t>after</a:t></a:r></a:p>` +
		`<a:p><a:pPr lvl="0" algn="r"><a:buAutoNum type="arabicPeriod"/></a:pPr><a:r><a:rPr b="1" b="0" sz="x"/><a:t>n1</a:t></a:r></a:p>` +
		`<a:p><a:pPr lvl="0" algn="just"><a:buChar char="-"/></a:pPr><a:r><a:t>switch</a:t></a:r></a:p>` +
		`<a:p><a:pPr lvl="2"><a:buChar char="-"/></a:pPr><a:r><a:t>deep</a:t></a:r></a:p>` +
		`<a:p><a:pPr lvl="x" algn="l"><a:buAutoNum/></a:pPr><a:r><a:t>bad lvl</a:t></a:r></a:p>` +
		`<a:p><a:pPr lvl="-3"><a:buChar/></a:pPr><a:r><a:t>neg</a:t></a:r></a:p>` +
		`<a:p><a:pPr lvl="99999999999999999999"><a:buChar/></a:pPr><a:r><a:t>huge</a:t></a:r></a:p>` +
		`<a:p><a:pPr><a:buChar/><a:buNone/></a:pPr><a:r><a:rPr sz="+1200"><a:srgbClr val="12345"/><a:srgbClr val="00ff00"/><a:srgbClr val="ff0000"/></a:rPr><a:t>no bullet</a:t></a:r></a:p>` +
		`<a:p><a:r><a:rPr><a:srgbClr val="éèê"/></a:rPr><a:t>uni</a:t></a:r><a:r><a:t>a<!--c-->b<![CDATA[<c>]]></a:t>loose</a:r><a:fld><a:t>field</a:t></a:fld><a:t>bare</a:t></a:p>` +
		`<a:p><a:r><a:t>outer</a:t><a:p><a:r><a:t>inner</a:t></a:r></a:p><a:t>more</a:t></a:r></a:p>` +
		`<a:p><a:r><a:t>&#9731;
line</a:t></a:r></a:p>`
	one("text/paras", portSld(portSp(``, portXfrm(127000, 254000, 2540000, 1270000), paras)))
	one("text/title-paras", portSld(portSp(`<p:ph type="title"/>`, portXfrm(0, 0, 100, 100), paras)))
	one("text/blank", portSld(portSp(``, portXfrm(0, 0, 1, 1), `<a:p><a:r><a:t>  </a:t></a:r><a:br/></a:p>`)+portSp(``, ``, ``)))
	one("text/ext-list", portSld(`<p:sp><p:spPr>`+portXfrm(12700, 12700, 127000, 127000)+`</p:spPr><p:txBody><a:p><a:r><a:t>x</a:t></a:r></a:p></p:txBody><p:extLst><p:ext uri="u"/></p:extLst></p:sp>`))
	one("text/dup-type", portSld(portSp(`<p:ph type="body" type="title"/>`, portXfrm(0, 0, 1, 1), portPara("dup type"))))
	one("text/runs-edge", portSld(portSp(``, portXfrm(0, 0, 1, 1), `<a:p><a:r><a:t>a</a:t></a:r><a:p/><a:r><a:t>b</a:t></a:r></a:p>`+
		`<a:p><a:r><a:br/><a:rPr b="1"/><a:t>after br</a:t></a:r><a:t><a:r>loose run</a:r></a:t><a:r><a:t>c</a:t></a:r></a:p>`)))
	one("text/two-ph", portSld(`<p:sp><p:nvSpPr><p:nvPr><p:ph type="title" idx="3" type="body"/><p:ph idx="4"/></p:nvPr></p:nvSpPr><p:txBody>`+portPara("p")+`</p:txBody></p:sp>`))
	one("text/nested-sp", portSld(`<p:grpSp><p:sp>`+portXfrm(1, 1, 1, 1)+`<p:sp><p:txBody>`+portPara("in")+`</p:txBody></p:sp><p:txBody>`+portPara("out")+`</p:txBody></p:sp></p:grpSp>`))
	one("order/titles", portSld(portSp(``, portXfrm(500, 100, 1, 1), portPara("b"))+portSp(``, portXfrm(100, 100, 1, 1), portPara("a"))+
		portSp(`<p:ph type="title"/>`, portXfrm(0, 900, 1, 1), portPara("t2"))+portSp(`<p:ph type="ctrTitle"/>`, portXfrm(0, 900, 1, 1), portPara("t1"))+
		portSp(``, portXfrm(100, 100, 1, 1), portPara("a2"))+portSp(``, portXfrm(0, 50, 1, 1), portPara("top"))))

	// Tables.
	tbl := `<p:graphicFrame><p:xfrm><a:off x="12700" y="25400"/><a:ext cx="1270000" cy="635000"/></p:xfrm><a:graphic><a:graphicData><a:tbl>` +
		`<a:tr><a:tc gridSpan="3" rowSpan="2"><a:txBody><a:p><a:r><a:rPr b="1"/><a:t>A</a:t></a:r></a:p><a:p><a:r><a:t>B</a:t></a:r></a:p></a:txBody></a:tc><a:tc hMerge="true"/><a:tc gridSpan="x" rowSpan="1" vMerge="false"><a:txBody><a:p><a:r><a:t>C</a:t></a:r></a:p></a:txBody></a:tc></a:tr>` +
		`<a:tr><a:tc vMerge="1"/><a:tc gridSpan="0"><a:txBody><a:p><a:r><a:t>D &amp;</a:t></a:r><a:br/></a:p></a:txBody></a:tc></a:tr><a:tr/>` +
		`</a:tbl></a:graphicData></a:graphic></p:graphicFrame>` +
		`<p:graphicFrame><p:xfrm><a:off x="0" y="0"/></p:xfrm><a:graphic><a:graphicData><c:chart/></a:graphicData></a:graphic></p:graphicFrame>`
	one("table/spans", portSld(tbl))

	// Pictures.
	pic := func(rid string, xfrm string) string {
		return `<p:pic><p:blipFill><a:blip r:embed="` + rid + `"/></p:blipFill><p:spPr>` + xfrm + `</p:spPr></p:pic>`
	}
	picSlide := portSld(pic("rImg", portXfrm(12700, 12700, 254000, 127000)) + pic("rMissing", portXfrm(0, 0, 1, 1)) +
		pic("rLayout", portXfrm(0, 0, 1, 1)) + pic("rExt", portXfrm(0, 0, 1, 1)) + pic("rEmpty", "") + pic("", portXfrm(0, 0, 1, 1)) +
		pic("rAbs", portXfrm(25400, 0, 12700, 12700)) + pic("rExt2", portXfrm(0, 12700, 12700, 12700)) + `<p:pic><a:blip r:embed="rImg" r:embed="rEmpty"/></p:pic>`)
	add("pic/rels", portDeck("", []string{picSlide}, []string{
		portRel("rImg", "image", "../media/i.png") + portRel("rMissing", "image", "../media/none.png") +
			portRel("rLayout", "slideLayout", "../media/i.png") + `<Relationship Id="rExt" Type="` + portRelNS + `image" Target="http://x/i.png" TargetMode="External"/>` +
			portRel("rEmpty", "image", "../media/empty.gif") + portRel("rAbs", "image", "/ppt/media/i.png") + portRel("rImg", "image", "../media/j.jpg") +
			`<Relationship Id="rExt2" Type="` + portRelNS + `image" Target="ppt/media/i.png" TargetMode="External"/>`,
	}, emptyLayout, emptyMaster, [2]string{"ppt/media/i.png", string(png)}, [2]string{"ppt/media/j.jpg", "\xff\xd8\xff\xe0jpeg"},
		[2]string{"ppt/media/empty.gif", ""}, [2]string{"ppt/slides/ppt/media/i.png", "GIF89a"}))

	// The presentation part.
	pres := func(body string) string {
		return `<?xml version="1.0"?><p:presentation ` + ns + `><p:sldIdLst>%s</p:sldIdLst>` + body + `</p:presentation>`
	}
	s1 := []string{portSld(portSp(``, portXfrm(0, 0, 1, 1), portPara("s")))}
	for name, body := range map[string]string{
		"size/none":     ``,
		"size/two":      `<p:sldSz cx="12700000"/><p:sldSz cy="6350000" type="custom"/>`,
		"size/negative": `<p:sldSz cx="-5" cy="100"/>`,
		"size/bad":      `<p:sldSz cy="7" cx=" 12" cx="x"/>`,
		"size/space":    `<p:sldSz cx=" 254000 " cy="+127000"/>`,
		"size/range":    `<p:sldSz cx="99999999999999999999" cy="1"/>`,
		"size/odd":      `<p:sldSz cx="12345" cy="7"/>`,
		"size/no-cy":    `<p:sldSz cx="127000"/>`,
	} {
		add(name, portDeck(pres(body), s1, nil, emptyLayout, emptyMaster))
	}
	add("pres/doctype-trailing", portDeck(`<?xml version="1.0"?><!DOCTYPE p><p:presentation `+ns+`><p:sldIdLst>%s</p:sldIdLst></p:presentation><junk`, s1, nil, emptyLayout, emptyMaster))
	add("pres/latin1", portDeck(`<?xml version="1.0" encoding="latin1"?><p:presentation/>`, s1, nil, emptyLayout, emptyMaster))
	add("pres/malformed", portDeck(`<p:presentation><p:sldIdLst>%s</p:presentation>`, s1, nil, emptyLayout, emptyMaster))
	add("pres/empty", portDeck(`%s`, s1, nil, emptyLayout, emptyMaster))
	add("pres/order", portZip([2]string{"[Content_Types].xml", "x"},
		[2]string{"_rels/.rels", portRels + portRel("r", "officeDocument", "/deck/main.xml") + `</Relationships>`},
		[2]string{"deck/main.xml", `<presentation><sldIdLst><sldId id="b"/><sldId id="a"/><sldId id="x"/><sldId id="l"/><sldId id="b"/></sldIdLst></presentation>`},
		[2]string{"deck/_rels/main.xml.rels", portRels + portRel("a", "slide", "a.xml") + portRel("b", "slide", "./sub/../b.xml") + portRel("l", "slideLayout", "a.xml") + portRel("x", "slide", "missing.xml") + `</Relationships>`},
		[2]string{"deck/a.xml", portSld(portSp(``, ``, portPara("A")))},
		[2]string{"deck/b.xml", portSld(portSp(``, ``, portPara("B")))}))
	add("pres/main-missing", portZip([2]string{"[Content_Types].xml", "x"},
		[2]string{"_rels/.rels", portRels + portRel("r", "officeDocument", "nope.xml") + `</Relationships>`},
		[2]string{"ppt/presentation.xml", `<p/>`}))
	add("pres/no-main", portZip([2]string{"/[Content_Types].xml", "x"}))
	add("pres/bad-rels", portDeck("", s1, nil, emptyLayout, emptyMaster, [2]string{"ppt/_rels/presentation.xml.rels", "<Relationships>"}))

	// Slides.
	hidden := func(attr string) string {
		return `<?xml version="1.0"?><p:sld ` + attr + ` ` + ns + `><p:cSld><p:spTree>` + portSp(``, ``, portPara(attr)) + `</p:spTree></p:cSld></p:sld>`
	}
	add("slide/hidden", portDeck("", []string{hidden(`show="0"`), hidden(`show="false"`), hidden(`show="1"`), hidden(`p:show="0"`), `<!-- c --><p:sldX show="0">` + portSp(``, ``, portPara("other root")) + `</p:sldX>`}, nil, emptyLayout, emptyMaster))
	add("slide/malformed", portDeck("", []string{portSld(portSp(``, ``, portPara("ok"))), `<p:sld><p:sp><a:p></p:sp></p:sld>`}, nil, emptyLayout, emptyMaster))
	add("slide/truncated-p", portDeck("", []string{`<p:sld><p:sp><a:p><a:r><a:t>x`}, nil, emptyLayout, emptyMaster))
	add("slide/truncated-sp", portDeck("", []string{`<p:sld><p:sp>`}, nil, emptyLayout, emptyMaster))
	add("slide/truncated-tc", portDeck("", []string{`<p:sld><p:graphicFrame><a:tr><a:tc>`}, nil, emptyLayout, emptyMaster))
	add("slide/truncated-root", portDeck("", []string{`<p:sld><p:cSld>`}, nil, emptyLayout, emptyMaster))
	add("slide/over-cap", portDeck("", []string{portSld(portSp(``, ``, portPara("kept"))), `<p:sld>` + strings.Repeat(" ", maxPartSize) + `</p:sld>`}, nil, emptyLayout, emptyMaster))
	add("slide/encoding", portDeck("", []string{`<?xml version="1.0" encoding="UTF-16"?><p:sld/>`}, nil, emptyLayout, emptyMaster))
	add("slide/empty", portDeck("", []string{``, `<p:sld/>`}, nil, emptyLayout, emptyMaster))
	add("slide/trailing", portDeck("", []string{portSld(portSp(``, ``, portPara("one"))) + portSp(``, ``, portPara("after root"))}, nil, emptyLayout, emptyMaster))

	// The generator decks.
	add("gen/default", genpptx.New().AddSlide(portSld(portSp(`<p:ph type="title"/>`, portXfrm(0, 0, 9144000, 1000000), portPara("Gen")))).Bytes())

	// Damaged packages.
	r := rand.New(rand.NewSource(11))
	var base []portCase
	for _, c := range cases {
		if c.name == "inherit/master-layout" || c.name == "text/paras" || c.name == "table/spans" || c.name == "pic/rels" {
			base = append(base, c)
		}
	}
	for _, c := range base {
		for i := 0; i < 30; i++ {
			m := append([]byte(nil), c.data...)
			if i%3 == 0 {
				m = m[:r.Intn(len(m))]
			} else {
				for k := 0; k <= r.Intn(3); k++ {
					m[r.Intn(len(m))] = byte(r.Intn(256))
				}
			}
			add(fmt.Sprintf("%s/m%d", c.name, i), m)
		}
	}
	return cases
}

func portG(f float64) string { return strconv.FormatFloat(f, 'g', -1, 64) }

func portParas(b *strings.Builder, indent string, paras []Paragraph) {
	for _, p := range paras {
		fmt.Fprintf(b, "%spara %d %q %q\n", indent, p.Level, p.Bullet, p.Align)
		for _, r := range p.Runs {
			fmt.Fprintf(b, "%s run %s %t %t %s %q\n", indent, portHex(r.Text), r.Bold, r.Italic, portG(r.SizePt), r.ColorRGB)
		}
	}
}

func portTranscript(data []byte) string {
	p, err := OpenBytes(data)
	var b strings.Builder
	if err != nil {
		fmt.Fprintf(&b, "error %s\n", portHex(err.Error()))
		return b.String()
	}
	fmt.Fprintf(&b, "size %s %s\n", portG(p.SlideWPt), portG(p.SlideHPt))
	for _, s := range p.Slides {
		b.WriteString("slide\n")
		for _, sh := range s.Shapes {
			fmt.Fprintf(&b, " shape %d %s %s %s %s %t\n", sh.Kind, portG(sh.XPt), portG(sh.YPt), portG(sh.WPt), portG(sh.HPt), sh.IsTitle)
			portParas(&b, "  ", sh.Paragraphs)
			if sh.Image.Data != nil {
				fmt.Fprintf(&b, "  image %q %s\n", sh.Image.Name, portHex(string(sh.Image.Data)))
			}
			for _, row := range sh.Table {
				b.WriteString("  row\n")
				for _, c := range row {
					fmt.Fprintf(&b, "   cell %d %d %t\n", c.GridSpan, c.RowSpan, c.Merged)
					portParas(&b, "    ", c.Paragraphs)
				}
			}
		}
	}
	s := b.String()
	if len(s) > 1<<20 {
		h := uint64(14695981039346656037)
		for i := 0; i < len(s); i++ {
			h = (h ^ uint64(s[i])) * 1099511628211
		}
		s = fmt.Sprintf("big %d %016x\n", len(s), h)
	}
	return s
}

func portWriteRecord(buf *bytes.Buffer, b []byte) {
	var n [4]byte
	binary.LittleEndian.PutUint32(n[:], uint32(len(b)))
	buf.Write(n[:])
	buf.Write(b)
}

func TestRecordPPTX(t *testing.T) {
	dir := os.Getenv("OMNIDOC_RECORD_DIR")
	if dir == "" {
		t.Skip("OMNIDOC_RECORD_DIR not set")
	}
	cases := PortCases()
	var buf bytes.Buffer
	buf.WriteString("PPTXR1\x00\x00")
	for _, c := range cases {
		portWriteRecord(&buf, []byte(c.name))
		portWriteRecord(&buf, c.data)
		portWriteRecord(&buf, []byte(portTranscript(c.data)))
	}
	if err := os.WriteFile(filepath.Join(dir, "pptx.bin"), buf.Bytes(), 0o644); err != nil {
		t.Fatal(err)
	}
	t.Logf("pptx.bin: %d cases", len(cases))
}
