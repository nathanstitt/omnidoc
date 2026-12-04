package omnidoc

// TestRecordPPTXFrontend records the PPTX frontend for the Rust port
// (rust/crates/omnidoc, tests/pptx.rs) in the format of
// TestRecordXLSXFrontend, and TestRecordSniff records http.DetectContentType
// (rust/crates/omnidoc, tests/sniff.rs). They do nothing unless
// OMNIDOC_RECORD_DIR is set.

import (
	"bytes"
	"encoding/binary"
	"fmt"
	"image"
	"image/color"
	"image/jpeg"
	"image/png"
	"math/rand"
	"net/http"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/nathanstitt/omnidoc/pkg/internal/pptx"
	genpptx "github.com/nathanstitt/omnidoc/testdata/gen/pptx"
)

func portPPTXSlide(body string) string {
	return `<?xml version="1.0"?><p:sld ` + pptxNS + `><p:cSld><p:spTree>` + body + `</p:spTree></p:cSld></p:sld>`
}

func portPPTXShape(ph string, x, y, w, h int, paras string) string {
	return fmt.Sprintf(`<p:sp><p:nvSpPr><p:nvPr>%s</p:nvPr></p:nvSpPr><p:spPr><a:xfrm><a:off x="%d" y="%d"/><a:ext cx="%d" cy="%d"/></a:xfrm></p:spPr><p:txBody>%s</p:txBody></p:sp>`, ph, x, y, w, h, paras)
}

func pptxFrontCases(t *testing.T) []xlsxFrontCase {
	var cases []xlsxFrontCase
	add := func(name string, data []byte) {
		cases = append(cases, xlsxFrontCase{name: name, data: data})
	}
	add("specimen", pptxSpecimen())

	lists := `<a:p><a:pPr algn="ctr"/><a:r><a:rPr sz="2000" b="1"/><a:t>Plan &amp; goals</a:t></a:r></a:p>` +
		`<a:p><a:pPr lvl="0"><a:buChar/></a:pPr><a:r><a:t>One</a:t></a:r></a:p>` +
		`<a:p><a:pPr lvl="1"><a:buChar/></a:pPr><a:r><a:rPr i="1"><a:solidFill><a:srgbClr val="2060c0"/></a:solidFill></a:rPr><a:t>One a</a:t></a:r></a:p>` +
		`<a:p><a:pPr lvl="2"><a:buAutoNum/></a:pPr><a:r><a:t>deep</a:t></a:r><a:br/><a:r><a:t>second line</a:t></a:r></a:p>` +
		`<a:p><a:pPr lvl="0"><a:buAutoNum/></a:pPr><a:r><a:t>Two</a:t></a:r></a:p>` +
		`<a:p><a:pPr algn="r"/><a:r><a:t>right</a:t></a:r></a:p>`
	add("lists", genpptx.New().AddSlide(portPPTXSlide(
		portPPTXShape(`<p:ph type="title"/>`, 457200, 228600, 8000000, 900000, `<a:p><a:r><a:t>Lists</a:t></a:r></a:p>`)+
			portPPTXShape(``, 457200, 1300000, 6000000, 4000000, lists))).Bytes())

	tbl := `<p:graphicFrame><p:xfrm><a:off x="457200" y="457200"/><a:ext cx="6000000" cy="2000000"/></p:xfrm><a:graphic><a:graphicData><a:tbl>` +
		`<a:tr><a:tc gridSpan="2"><a:txBody><a:p><a:r><a:rPr b="1"/><a:t>Head</a:t></a:r></a:p></a:txBody></a:tc><a:tc hMerge="1"/><a:tc rowSpan="2"><a:txBody><a:p><a:r><a:t>Tall</a:t></a:r></a:p></a:txBody></a:tc></a:tr>` +
		`<a:tr><a:tc><a:txBody><a:p><a:r><a:t>a</a:t></a:r></a:p><a:p><a:r><a:t>b</a:t></a:r></a:p></a:txBody></a:tc><a:tc><a:txBody><a:p><a:r><a:t>c &lt; d</a:t></a:r></a:p></a:txBody></a:tc><a:tc vMerge="1"/></a:tr>` +
		`</a:tbl></a:graphicData></a:graphic></p:graphicFrame>`
	add("table", genpptx.New().SetSlideSize(9144000, 6858000).AddSlide(portPPTXSlide(tbl)).
		AddSlide(portPPTXSlide(portPPTXShape(``, 0, 0, 0, 0, `<a:p><a:r><a:t>second slide, no frame</a:t></a:r></a:p>`))).Bytes())

	img := image.NewRGBA(image.Rect(0, 0, 24, 16))
	for y := range 16 {
		for x := range 24 {
			img.Set(x, y, color.RGBA{R: uint8(x * 10), G: 0x80, B: uint8(y * 15), A: 0xFF})
		}
	}
	var pbuf, jbuf bytes.Buffer
	if err := png.Encode(&pbuf, img); err != nil {
		t.Fatal(err)
	}
	if err := jpeg.Encode(&jbuf, img, &jpeg.Options{Quality: 90}); err != nil {
		t.Fatal(err)
	}
	pic := func(rid string, x, y, w, h int) string {
		return fmt.Sprintf(`<p:pic><p:blipFill><a:blip r:embed="%s"/></p:blipFill><p:spPr><a:xfrm><a:off x="%d" y="%d"/><a:ext cx="%d" cy="%d"/></a:xfrm></p:spPr></p:pic>`, rid, x, y, w, h)
	}
	b := genpptx.New().SetSlideSize(6096000, 3429000)
	ip := b.AddMedia("a.png", pbuf.Bytes())
	ij := b.AddMedia("b.jpeg", jbuf.Bytes())
	is := b.AddMedia("c.svg", []byte(`<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><rect width="10" height="10" fill="red"/></svg>`))
	add("pictures", b.AddSlide(portPPTXSlide(pic("rId100", 254000, 254000, 2540000, 1693333)+pic("rId101", 3048000, 254000, 2540000, 1693333)+
		pic("rId102", 254000, 2200000, 635000, 635000)+portPPTXShape(``, 3048000, 2200000, 2540000, 500000, `<a:p><a:r><a:t>caption</a:t></a:r></a:p>`)), ip, ij, is).Bytes())

	add("order", genpptx.New().AddSlide(portPPTXSlide(
		portPPTXShape(``, 4000000, 2000000, 3000000, 600000, `<a:p><a:r><a:t>right</a:t></a:r></a:p>`)+
			portPPTXShape(``, 500000, 2000000, 3000000, 600000, `<a:p><a:r><a:t>left</a:t></a:r></a:p>`)+
			portPPTXShape(`<p:ph type="title"/>`, 500000, 5000000, 8000000, 900000, `<a:p><a:pPr><a:buChar/></a:pPr><a:r><a:t>Title last in the part</a:t></a:r></a:p>`)+
			portPPTXShape(``, 500000, 1000000, 8000000, 600000, `<a:p><a:r><a:t>top</a:t></a:r></a:p>`))).Bytes())
	add("size/wide", genpptx.New().SetSlideSize(20000000, 2000000).AddSlide(portPPTXSlide(
		portPPTXShape(``, 1000000, 500000, 18000000, 1000000, `<a:p><a:r><a:rPr sz="4000"/><a:t>Wide banner</a:t></a:r></a:p>`))).Bytes())
	add("size/default", genpptx.New().SetSlideSize(0, 0).AddSlide(portPPTXSlide(
		portPPTXShape(``, 0, 0, 0, 0, `<a:p><a:r><a:t>default size</a:t></a:r></a:p>`))).Bytes())
	add("empty-deck", genpptx.New().Bytes())
	add("bad/not-zip", []byte("PK\x03\x04 nope"))
	add("bad/empty", nil)
	add("bad/malformed-slide", genpptx.New().AddSlide(`<p:sld><p:sp><a:p></p:sp></p:sld>`).Bytes())
	return cases
}

func TestRecordPPTXFrontend(t *testing.T) {
	dir := os.Getenv("OMNIDOC_RECORD_DIR")
	if dir == "" {
		t.Skip("set OMNIDOC_RECORD_DIR to record the PPTX frontend")
	}
	recordFrontend(t, filepath.Join(dir, "pptx-frontend.bin"), FormatPPTX, pptxFrontCases(t), func(data []byte, _ []string) (string, bool) {
		pres, err := pptx.OpenBytes(data)
		if err != nil {
			return "", false
		}
		return presentationToHTML(pres), true
	})
}

func TestRecordSniff(t *testing.T) {
	dir := os.Getenv("OMNIDOC_RECORD_DIR")
	if dir == "" {
		t.Skip("set OMNIDOC_RECORD_DIR to record http.DetectContentType")
	}
	sigs := []string{"<!DOCTYPE HTML", "<HTML", "<HEAD", "<SCRIPT", "<IFRAME", "<H1", "<DIV", "<FONT", "<TABLE", "<A", "<STYLE", "<TITLE", "<B", "<BODY", "<BR", "<P", "<!--",
		"<?xml", "%PDF-", "%!PS-Adobe-", "\xFE\xFF\x00\x00", "\xFF\xFE\x00\x00", "\xEF\xBB\xBF\x00", "\x00\x00\x01\x00", "\x00\x00\x02\x00", "BM", "GIF87a", "GIF89a",
		"RIFF\x01\x02\x03\x04WEBPVP", "\x89PNG\x0D\x0A\x1A\x0A", "\xFF\xD8\xFF", "FORM\x00\x00\x00\x00AIFF", "ID3", "OggS\x00", "MThd\x00\x00\x00\x06",
		"RIFF\x00\x00\x00\x00AVI ", "RIFF\x00\x00\x00\x00WAVE", "\x1A\x45\xDF\xA3", strings.Repeat("\x00", 34) + "LP", "\x00\x01\x00\x00", "OTTO", "ttcf", "wOFF", "wOF2",
		"\x1F\x8B\x08", "PK\x03\x04", "Rar!\x1A\x07\x00", "Rar!\x1A\x07\x01\x00", "\x00\x61\x73\x6D",
		"\x00\x00\x00\x18ftypmp42\x00\x00\x00\x00mp41isom", "\x00\x00\x00\x14ftypisom\x00\x00\x00\x00mp41", "\x00\x00\x00\x10ftypmp4X\x00\x00\x00\x00", "\x00\x00\x00\x40ftypqt  ",
		"\x00\x00\x00\x14ftypXXXXmp4 \x00\x00\x00\x00", "\x00\x00\x00\x13ftypmp42\x00\x00\x00\x00mp41isom"}
	var inputs [][]byte
	for _, s := range sigs {
		for _, v := range []string{s, strings.ToLower(s), s + " ", s + ">", s + "x", " \t\n" + s + " ", s[:len(s)-1], "\x0c" + s + ">", s + strings.Repeat("a", 600)} {
			inputs = append(inputs, []byte(v))
		}
	}
	for _, s := range []string{"", " ", "plain text\n", "text\x08", "text\x0b", "text\x1b", "text\x1c", "\x7f\x80\xff", strings.Repeat(" ", 600) + "<html>", "<html", "<p>", "<pre>"} {
		inputs = append(inputs, []byte(s))
	}
	r := rand.New(rand.NewSource(3))
	for i := 0; i < 2000; i++ {
		n := r.Intn(40)
		if i%5 == 0 {
			n = r.Intn(700)
		}
		b := make([]byte, n)
		for k := range b {
			if i%2 == 0 {
				b[k] = byte(r.Intn(256))
			} else {
				const alpha = " \t<>!-HTMLPhtmlp?xRIFFWEBPVP\x00\x01ftypmp4"
				b[k] = alpha[r.Intn(len(alpha))]
			}
		}
		inputs = append(inputs, b)
	}
	var buf bytes.Buffer
	buf.WriteString("SNIFF1\x00\x00")
	put := func(b []byte) {
		buf.Write(binary.LittleEndian.AppendUint32(nil, uint32(len(b))))
		buf.Write(b)
	}
	for _, in := range inputs {
		put(in)
		put([]byte(http.DetectContentType(in)))
	}
	if err := os.WriteFile(filepath.Join(dir, "sniff.bin"), buf.Bytes(), 0o644); err != nil {
		t.Fatal(err)
	}
	t.Logf("sniff.bin: %d inputs", len(inputs))
}
