package omnidoc

// TestRecordRTF records the RTF converter for the Rust port
// (rust/crates/omnidoc, tests/rtf.rs): the HTML and the log messages of
// rtf.ToHTML for each document. TestRecordRTFFrontend records the frontend
// in the format of TestRecordXLSXFrontend. They do nothing unless
// OMNIDOC_RECORD_DIR is set.

import (
	"bytes"
	"encoding/binary"
	"encoding/hex"
	"fmt"
	"image"
	"image/color"
	"image/png"
	"math/rand"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/nathanstitt/omnidoc/pkg/internal/rtf"
	"github.com/nathanstitt/omnidoc/pkg/resource"
)

// portRTFSeeds are the seeds of pkg/internal/rtf FuzzToHTML.
func portRTFSeeds() []string {
	return []string{
		`{\rtf1 hello}`,
		`{\rtf1\ansi\deff0{\fonttbl{\f0 Times;}}\f0\fs24 text\par}`,
		`{\rtf1{\colortbl;\red255\green0\blue0;}\cf1 red\par}`,
		`{\rtf1{\ls1\ilvl2000000000 x\par}}`,
		`{\rtf1{\ls1\ilvl-5 x\par}}`,
		`{\rtf1\paperw2000000000\paperh2000000000 x\par}`,
		`{\rtf1\li2000000000 x\par}`,
		`{\rtf1\fs2000000000 x\par}`,
		`{\rtf1\ucr2000000000\u65 x\par}`,
		`{\rtf1\u-2000000000 x\par}`,
		`{\rtf1` + strings.Repeat("{", 50000) + strings.Repeat("}", 50000) + `}`,
		`{\rtf1` + strings.Repeat("{", 50000),
		`{\rtf1` + strings.Repeat(`{\*\unknown `, 10000) + `x`,
		`{\rtf1\trowd\cellx1000\cellx2000 a\cell b\cell\row}`,
		`{\rtf1\trowd` + strings.Repeat(`\cellx1000`, 10000) + ` a\cell\row}`,
		`{\rtf1` + strings.Repeat(`\trowd\cellx100 a\cell\row`, 5000) + `}`,
		`{\rtf1{\pict\pngblip 89504e470d0a1a0a}}`,
		`{\rtf1{\pict\jpegblip ffd8ffe0}}`,
		`{\rtf1{\pict\pngblip ` + strings.Repeat("41", 10000) + `}}`,
		`{\rtf1{\pict\picw2000000000\pich2000000000\pngblip 89}}`,
		`{\rtf1 \'e9\'e8\'ff}`,
		`{\rtf1 \'zz}`,
		`{\rtf1 \u233\'3f x}`,
		`{\rtf1}`, `{}`, `{\rtf1`, `}`, ``, `not rtf at all`,
		`{\rtf1\` + strings.Repeat("a", 10000) + ` x}`,
	}
}

func portRTFPNG(t *testing.T) string {
	img := image.NewRGBA(image.Rect(0, 0, 12, 8))
	for y := range 8 {
		for x := range 12 {
			img.Set(x, y, color.RGBA{R: uint8(x * 20), G: 0x60, B: uint8(y * 30), A: 0xFF})
		}
	}
	var buf bytes.Buffer
	if err := png.Encode(&buf, img); err != nil {
		t.Fatal(err)
	}
	return hex.EncodeToString(buf.Bytes())
}

type portRTFCase struct {
	name string
	data []byte
}

// portRTFCrafted are documents for each part of the converter. The names
// that start with "fixed/" are Go defects that the port does not copy.
func portRTFCrafted(t *testing.T) []portRTFCase {
	png := portRTFPNG(t)
	docs := []struct{ name, src string }{
		{"emphasis", "{\\rtf1\\ansi\n{\\b bold} plain {\\i italic \\i0 upright}\\par\n\\ul underlined\\ulnone\\strike struck\\strike0 done\\par\n\\b0 \\b1 on\\b-0 neg zero\\i5 five\\plain plain\\par}"},
		{"tables-of-fonts", "{\\rtf1\\ansi\\deff0\n{\\fonttbl{\\f0\\froman Times New Roman;}{\\f1\\fmodern Courier New;}{\\f2 Fira Mono;}{\\f3{\\*\\panose 0204}Ar'ial;}{\\f4 ;}\\f5 Loose;}\n{\\colortbl ;\\red255\\green0\\blue0;\\red0\\green128\\blue0;;\\red300\\green-4\\blue16;}\n{\\f1\\fs20\\cf1 red courier ten}\\par\n{\\f2 mono}{\\f3 apos}{\\f4 empty}{\\f5 loose}{\\f9 missing}\\par\n{\\cf2\\highlight1 green on red}{\\cf3 auto}{\\cf4\\cb2 clamp}{\\cf9 out}{\\cf0 zero}{\\chcbpat1 pat}\\par\n{\\fs-4 neg}{\\fs25 half}\\par}"},
		{"alignment", "{\\rtf1\\ansi\n\\qc centered\\par\n\\pard\\qr right side\\par\n\\pard\\li720\\fi-360\\sb120\\sa60 indented\\par\\qj justified\\ql left\\par}"},
		{"escapes", "{\\rtf1\\ansi\\uc1\ncaf\\'e9 \\'93quoted\\'94\\'80\\'81\\'9f\\par\n\\u26085?\\u26412? unicode with fallback\\par\n\\bullet\\endash\\emdash\\lquote\\rquote\\ldblquote\\rdblquote\\~x\\_y\\-z\\par\n\\uc2\\u8364 ab rest\\uc0\\u8364 none\\par\\u-3913?\\u1114112?\\u55296?\\par\n<tag> & \"quotes\" 'apos'\\par\\'4\\par\\\\\\{\\}\\par}"},
		{"fallback-hex", "{\\rtf1\\uc1\\u8212\\'97 dash\\uc2\\u8364\\'80\\'80 euro\\u8364\\u8212 nested\\par}"},
		{"hyperlink", "{\\rtf1\\ansi\nVisit {\\field{\\*\\fldinst HYPERLINK \"https://example.com/a?b=1&c=<2>\"}{\\fldrslt the site}} now.\\par\n{\\field{\\*\\fldinst{ hyperlink  http://plain.example/x  \\\\o \"tip\"}}{\\fldrslt plain}}\\par\n{\\field{\\*\\fldinst PAGE}{\\fldrslt 3}}\\par{\\field{\\*\\fldinst HYPERLINK \"unterminated}{\\fldrslt u}}\\par{\\field{\\*\\fldinst HYPERLINK}{\\fldrslt empty}}\\par{\\fldrslt no field}\\par\n{\\field{\\fldinst HYPERLINK \"http://unstarred\"}{\\fldrslt unstarred}}\\par}"},
		{"table", "{\\rtf1\\ansi\n\\trowd\\cellx2000\\cellx4000\n\\intbl A1\\cell B1\\cell\\row\n\\trowd\\trhdr\\cellx2000\\cellx4000\n\\intbl {\\b H}\\par second para\\cell\\qc B2\\cell\\row\n\\row\\pard after table\\par\n\\trowd\\intbl \\cell\\cell\\row\n{\\pard{\\pntext 1.\\tab}\\ls1 list\\par}\\trowd\\intbl X\\cell\\row\\pard tail\\par}"},
		{"picture", "{\\rtf1\\ansi\n{\\pict\\pngblip\\picwgoal1440\\pichgoal720 " + png + "}\\par\n{\\pict\\jpegblip ffd8 ffe0\t0010}{\\pict\\wmetafile8 0102}{\\pict\\pngblip 0g}{\\pict\\pngblip 012}{\\pict\\pngblip }{\\pict\\pngblip \\'e9}{\\pict\\pngblip " + string([]byte{0xff, 0x41}) + "}{\\pict\\pngblip 4é}{\\pict\\pngblip 4 }{\\pict\\picwgoal7\\pngblip{\\*\\blipuid 1234}" + png + "}\\par}"},
		{"geometry", "{\\rtf1\\ansi\\paperw12240\\paperh15840\\margl1440\\margr1440\\margt720\\margb720\nbody\\par}"},
		{"geometry-default", "{\\rtf1\\paperw11906\\paperh16838 body\\par}"},
		{"geometry-half", "{\\rtf1\\paperw11906 body\\par}"},
		{"unknown", "{\\rtf1\\ansi\n{\\*\\themedata 0011aabbcc}\n{\\*\\unknowndest secret payload {\\b deep}}\n{\\info{\\title T}}{\\header head}{\\footer foot}\n\\nosuchcontrolword42 visible\\par\\* star then text\\par{\\*}{\\* \\b x}\\par}"},
		{"stylesheet", "{\\rtf1\\ansi\n{\\stylesheet{\\s0 Normal;}{\\s1 heading 1;}{\\s2 Heading  2;}{\\s3 heading 9;}{\\s4 heading x;}{\\s15 Quote;}{\\s16 CodeBlock;}{\\s17 HorizontalRule;}{\\*\\cs10 Default Paragraph Font;}{\\s18 Block  Quote;}{\\s19 HTML Preformatted;}{\\s20 one;two;}}\n{\\pard\\s1\\b\\fs48 Top Title\\par}\n{\\pard\\s2\\b\\fs36 Section\\par}{\\pard\\s3 nine\\par}{\\pard\\s4 x\\par}\n{\\pard\\s15\\li720 a quoted line\\par}\n{\\pard\\s16 code\\line text\\par}\n{\\pard\\s17 \\par}{\\pard\\s18 bq\\par}{\\pard\\s19 pre\\par}{\\pard\\s20 one\\par}{\\pard\\s10 cs\\par}{\\pard\\s1 one\\par}{\\pard\\s2 two\\par}\n{\\pard plain body\\par}{\\pard\\outlinelevel0\\b Fallback Title\\par}{\\pard\\outlinelevel8 deep\\par}{\\pard\\s1\\outlinelevel3 both\\par}}"},
		{"lists", "{\\rtf1\\ansi\n{\\pard{\\pntext \\bullet\\tab}\\ilvl0\\ls1 one\\par}\n{\\pard{\\pntext \\bullet\\tab}\\ilvl0\\ls1 two\\par}\n{\\pard{\\pntext \\bullet\\tab}\\ilvl1\\ls1 nested\\par}{\\pard{\\pntext \\bullet\\tab}\\ilvl3\\ls1 deep\\par}{\\pard\\ilvl1\\ls1 back\\par}\n{\\pard after\\par}\n{\\pard{\\pntext 1.\\tab}\\ilvl0\\ls2 first\\par}\n{\\pard{\\listtext iv)\\tab}\\ilvl0\\ls2 second\\par}{\\pard{\\pntext a.}\\ilvl0\\ls3 alpha\\par}{\\pard{\\pntext x}\\ls3 xx\\par}{\\pard{\\pntext {\\b 2.}\\line}\\ls0 bold marker\\par}{\\pard\\ls4\\ilvl99 capped\\par}\n{\\pard{\\pntext 1.\\tab}\\ilvl0\\ls2 alpha\\par}{\\pard{\\pntext 1.\\tab}\\ilvl0\\ls3 beta\\par}}"},
		{"header-row", "{\\rtf1\\ansi\n\\trowd\\trhdr\\cellx4000\\cellx8000\n{\\intbl {\\b Item}\\cell}{\\intbl {\\b Qty}\\cell}\\row\n\\trowd\\cellx4000\\cellx8000\n\\intbl Apple\\cell 3\\cell\\row\\pard x\\par}"},
		{"newlines", "{\\rtf1 a\r\nb\\\nc\\\rd\\par\n\r\n\\tab t\\line l\\par}"},
		{"star-group", "{\\rtf1{\\*\\fldinst HYPERLINK x}text{\\*\\pntext p}\\par}"},
		{"bom", "\ufeff \t{\\rtf1 bom\\par}"},
		{"late-signature", "            {\\rtf1 late\\par}"},
		{"utf8-raw", "{\\rtf1 café \xff\xfe raw\\par\\u233 \xff\xfe after\\par}"},
		{"plain-href", "{\\rtf1{\\field{\\*\\fldinst HYPERLINK \"http://a\"}{\\fldrslt \\b bold\\plain plain}}\\par}"},
		{"runs", "{\\rtf1{\\b a}{\\b b}{\\i c}\\b\\b0 d{}\\par\\par}"},
		{"unclosed", "{\\rtf1 text {\\b bold"},
		{"pict-root", "{\\rtf1\\pict\\pngblip " + png + "}"},
		{"gaps", "{\\rtf1{\\colortbl\\red1\\green2\\blue3;\\red9\\green9\\blue9;}{\\stylesheet{\\s1 heading 1;}{\\cs10 Char;}}{\\stylesheet{\\s2 heading 3;}{\\cs11 C;}}{\\stylesheet heading 2;}{\\stylesheet{\\s5 heading \\'31;}{\\s6 Horizontal Rule;}}{\\listtable{\\list listed}}a\\*{\\b b}c\\par{\\pard\\s5\\cf0 h\\par}{\\pard\\s6 \\par}{\\pard\\s10 cs\\par}{\\pard\\s1 one\\par}{\\pard\\s2 two\\par}{\\pict\\pngblip 8950{4e47}0d0a1a0a}\\par{\\field{\\*\\fldinst HYPERLINK \"http://a\"}{\\fldrslt a{\\field{\\*\\fldinst HYPERLINK}{\\fldrslt b}}}}\\par}"},
		// Go defects that the port does not copy.
		{"fixed/param-overflow", "{\\rtf1\\fs99999999999999999999 big\\li-99999999999999999999 x\\par}"},
		{"fixed/u-range", "{\\rtf1\\u4294967361 A\\u-4294967231 B\\par}"},
		{"fixed/bin", "{\\rtf1{\\pict\\pngblip\\bin8 \x89PNG\r\n\x1a\n}{\\*\\objdata\\bin3 {}\\}after\\bin2 {}\\par}"},
		{"fixed/fallback-dest", "{\\rtf1{\\fonttbl{\\f0 \\u23435?\\u20307? Song;}}{\\stylesheet{\\s1 \\u8212- heading 1;}}{\\pard\\s1\\f0 x\\par}{\\pard{\\pntext \\u8226?\\tab}\\ls1 item\\par}}"},
		{"fixed/font-escape", "{\\rtf1{\\fonttbl{\\f0 a\"b<c>&d;}}\\f0 x\\par}"},
		{"fixed/hyperlink-local", "{\\rtf1{\\field{\\*\\fldinst HYPERLINK \\\\l \"anchor\"}{\\fldrslt local}}\\par}"},
		{"fixed/hyperlink-unicode", "{\\rtf1{\\field{\\*\\fldinst ɑɑɑɑɑɑ hyperlink \"http://u\"}{\\fldrslt u}}\\par}"},
	}
	var out []portRTFCase
	for _, d := range docs {
		out = append(out, portRTFCase{d.name, []byte(d.src)})
	}
	return out
}

// portRTFWritten are documents of the project's own RTF writer.
func portRTFWritten(t *testing.T) []portRTFCase {
	var out []portRTFCase
	add := func(name string, doc *Document, err error) {
		if err != nil {
			t.Fatalf("%s: %v", name, err)
		}
		var buf bytes.Buffer
		if err := doc.Write(t.Context(), &buf, FormatRTF, ConvertOptions{}); err != nil {
			t.Fatalf("%s: write rtf: %v", name, err)
		}
		out = append(out, portRTFCase{"written/" + name, buf.Bytes()})
	}
	for _, h := range []struct{ name, src string }{
		{"blocks", `<h1>Title</h1><h3>Three</h3><p>Body <b>bold</b> <i>it</i> <u>u</u> <s>s</s> <code>code()</code> <a href="https://x.example/?a=1&b=2">link</a> caf&eacute; &#26085;&#26412; &mdash;</p><blockquote>quoted</blockquote><pre>pre
line</pre><hr><ul><li>one<ul><li>nested</li></ul></li><li>two</li></ul><ol><li>first</li><li>second</li></ol>`},
		{"table", `<table><thead><tr><th>A</th><th>B</th></tr></thead><tbody><tr><td>1</td><td style="color:#c00020">2</td></tr><tr><td colspan="2">wide</td></tr></tbody></table><p style="text-align:center;font-size:18pt;color:#205080">styled</p>`},
		{"image", `<p>pic</p><img src="data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAIAAAD91JpzAAAAFklEQVR4nGP4z8DAwMDAxMDAwMDAAAANHQEDasKb6QAAAABJRU5ErkJggg==" width="40" height="40">`},
	} {
		doc, err := OpenHTMLBytes([]byte(h.src))
		add(h.name, doc, err)
	}
	idx, err := os.ReadFile("../../testdata/htmldoc/index.html")
	if err != nil {
		t.Fatal(err)
	}
	doc, err := OpenHTMLBytes(idx, WithResourceLoader(resource.DirLoader{Base: "../../testdata/htmldoc"}))
	add("htmldoc", doc, err)
	doc, err = OpenBytesAs(FormatPPTX, pptxSpecimen())
	add("pptx-specimen", doc, err)
	doc, err = OpenBytesAs(FormatEPUB, epubSpecimen())
	add("epub-specimen", doc, err)
	return out
}

func portRTFCases(t *testing.T) []portRTFCase {
	var cases []portRTFCase
	for i, s := range portRTFSeeds() {
		cases = append(cases, portRTFCase{fmt.Sprintf("seed/%d", i), []byte(s)})
	}
	crafted := portRTFCrafted(t)
	written := portRTFWritten(t)
	cases = append(cases, crafted...)
	cases = append(cases, written...)
	r := rand.New(rand.NewSource(5))
	for _, c := range append(crafted, written...) {
		if strings.HasPrefix(c.name, "fixed/") {
			continue
		}
		for i := 0; i < 6; i++ {
			m := append([]byte(nil), c.data...)
			switch i % 3 {
			case 0:
				m = m[:r.Intn(len(m))]
			case 1:
				for k := 0; k <= r.Intn(4); k++ {
					m[r.Intn(len(m))] = "{}\\;'* 0123456789abcdefuxbin\""[r.Intn(29)]
				}
			default:
				p := r.Intn(len(m))
				m = append(m[:p:p], m[min(len(m), p+r.Intn(40)):]...)
			}
			cases = append(cases, portRTFCase{fmt.Sprintf("%s/m%d", c.name, i), m})
		}
	}
	return cases
}

func TestRecordRTF(t *testing.T) {
	dir := os.Getenv("OMNIDOC_RECORD_DIR")
	if dir == "" {
		t.Skip("OMNIDOC_RECORD_DIR not set")
	}
	cases := portRTFCases(t)
	var buf bytes.Buffer
	buf.WriteString("RTFR1\x00\x00\x00")
	put := func(b []byte) {
		buf.Write(binary.LittleEndian.AppendUint32(nil, uint32(len(b))))
		buf.Write(b)
	}
	for _, c := range cases {
		var logs []string
		html, err := rtf.ToHTML(c.data, func(f string, a ...any) { logs = append(logs, fmt.Sprintf(f, a...)) })
		var tr strings.Builder
		if err != nil {
			fmt.Fprintf(&tr, "error %s\n", hex.EncodeToString([]byte(err.Error())))
		} else {
			fmt.Fprintf(&tr, "html %s\n", hex.EncodeToString([]byte(html)))
		}
		for _, l := range logs {
			fmt.Fprintf(&tr, "log %s\n", hex.EncodeToString([]byte(l)))
		}
		put([]byte(c.name))
		put(c.data)
		put([]byte(tr.String()))
	}
	if err := os.WriteFile(filepath.Join(dir, "rtf.bin"), buf.Bytes(), 0o644); err != nil {
		t.Fatal(err)
	}
	t.Logf("rtf.bin: %d cases", len(cases))
}

func TestRecordRTFFrontend(t *testing.T) {
	dir := os.Getenv("OMNIDOC_RECORD_DIR")
	if dir == "" {
		t.Skip("set OMNIDOC_RECORD_DIR to record the RTF frontend")
	}
	var cases []xlsxFrontCase
	for _, c := range append(portRTFCrafted(t), portRTFWritten(t)...) {
		if strings.HasPrefix(c.name, "fixed/") {
			continue
		}
		// "tables-of-fonts" is not here: it names Arial, and sysfont gives
		// "Arial Unicode MS" for it on macOS, so Go falls back to another
		// font; Rust finds Arial (rust/PORTING.md, the OS fonts).
		switch c.name {
		case "emphasis", "escapes", "hyperlink", "table", "picture", "geometry", "stylesheet", "lists", "header-row", "bom",
			"written/blocks", "written/table", "written/image", "written/htmldoc", "written/pptx-specimen", "written/epub-specimen":
			cases = append(cases, xlsxFrontCase{name: c.name, data: c.data})
		}
	}
	cases = append(cases, xlsxFrontCase{name: "bad/not-rtf", data: []byte("plain text")}, xlsxFrontCase{name: "bad/empty", data: nil})
	recordFrontend(t, filepath.Join(dir, "rtf-frontend.bin"), FormatRTF, cases, func(data []byte, _ []string) (string, bool) {
		html, err := rtf.ToHTML(data, nil)
		return html, err == nil
	})
}
