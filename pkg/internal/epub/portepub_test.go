package epub

// TestRecordEPUB records the reader for the Rust port (rust/crates/omnidoc,
// tests/epub.rs): for each book, the Book fields or the error, and the
// result of Resource on a list of references. It does nothing unless
// OMNIDOC_RECORD_DIR is set.

import (
	"archive/zip"
	"bytes"
	"encoding/binary"
	"encoding/hex"
	"fmt"
	"math/rand"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"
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

const portContainer = `<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="%s" media-type="application/oebps-package+xml"/></rootfiles></container>`

func portOPF(metadata, manifest, spine string) string {
	return `<?xml version="1.0"?><package xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/" version="3.0">` +
		`<metadata>` + metadata + `</metadata><manifest>` + manifest + `</manifest><spine>` + spine + `</spine></package>`
}

func portItem(id, href, media, props string) string {
	s := `<item id="` + id + `" href="` + href + `" media-type="` + media + `"`
	if props != "" {
		s += ` properties="` + props + `"`
	}
	return s + `/>`
}

const portXHTML = "application/xhtml+xml"

// portBook is a book with the package document at OPS/c.opf.
func portBook(opf string, extra ...[2]string) []byte {
	entries := [][2]string{{"META-INF/container.xml", fmt.Sprintf(portContainer, "OPS/c.opf")}, {"OPS/c.opf", opf}}
	return portZip(append(entries, extra...)...)
}

type portCase struct {
	name   string
	data   []byte
	budget int
	probes []string
}

func portCases(t *testing.T) []portCase {
	var cases []portCase
	add := func(name string, data []byte, probes ...string) {
		cases = append(cases, portCase{name: name, data: data, probes: probes})
	}
	for i, s := range epubSeeds() {
		add(fmt.Sprintf("seed/%d", i), s, "c1.xhtml", "../../../etc/passwd", "c.opf")
	}

	ch := func(head, body string) string {
		return `<?xml version="1.0" encoding="UTF-8"?><html xmlns="http://www.w3.org/1999/xhtml"><head>` + head + `</head><body>` + body + `</body></html>`
	}
	items := portItem("c1", "text/c1.xhtml", portXHTML, "") + portItem("c2", "text/c2.xhtml", portXHTML, "") +
		portItem("img", "img/cover.png", "image/png", "") + portItem("css", "css/a.css", "text/css", "")
	parts := [][2]string{
		{"OPS/text/c1.xhtml", ch(`<link rel="stylesheet" href="../css/a.css#x"/><LINK REL=stylesheet HREF='../css/b.css?v=1'><link rel="alternate stylesheet" href="../css/alt.css"/><link rel="icon" href="i.png"/><style>p{color:red}</style><STYLE type="text/css">h1{}</STYLE>`, `<p>One</p><img src="../img/cover.png"/>`)},
		{"OPS/text/c2.xhtml", ch(`<link rel="stylesheet" href="../css/a.css"/><link href="../css/c.css" rel="stylesheet"/>`, `<p>Two <a HREF = "#f">x</a></p>`)},
		{"OPS/img/cover.png", "PNGDATA"},
		{"OPS/css/a.css", "p{}"},
	}
	probes := []string{"text/c1.xhtml", "img/cover.png", "../css/a.css", "css/a.css#frag", "css/a.css?q", "", "#only", "/OPS/css/a.css", "OPS/css/a.css", "missing.png", "./css/../css/a.css", "META-INF/container.xml"}
	spine := `<itemref idref="c1"/><itemref idref="c2"/>`
	add("cover/epub3", portBook(portOPF(`<dc:title> The Title </dc:title><dc:title>Second</dc:title>`,
		strings.Replace(items, `media-type="image/png"`, `media-type="image/png" properties="nav COVER-IMAGE"`, 1), spine), parts...), probes...)
	add("cover/epub2", portBook(portOPF(`<meta name=" Cover " content="img"/>`, items, spine), parts...), probes...)
	add("cover/epub2-empty-content", portBook(portOPF(`<meta name="cover" content=""/><meta name="cover" content="img"/>`, items, spine), parts...))
	add("cover/both", portBook(portOPF(`<meta name="cover" content="c2"/>`,
		strings.Replace(items, `media-type="image/png"`, `media-type="image/png" properties="cover-image"`, 1), spine), parts...))
	add("cover/in-spine", portBook(portOPF(`<meta name="cover" content="c1"/>`, items, spine), parts...))
	add("cover/missing-id", portBook(portOPF(`<meta name="cover" content="nope"/>`, items, spine), parts...))
	add("cover/not-referenced", portBook(portOPF(`<dc:title>T</dc:title><meta name="cover" content="css"/>`, items, spine), parts...))
	add("cover/dup-id", portBook(portOPF(`<meta name="cover" content="img"/>`,
		items+portItem("img", "img/other.png", "image/x-other", ""), spine), parts...))
	add("spine/linear-no", portBook(portOPF(``, items, `<itemref idref="c1" linear="no"/><itemref idref="c2" linear="NO"/>`), parts...))
	add("spine/missing", portBook(portOPF(``, items, `<itemref idref="zz"/><itemref idref="img"/>`), parts...))
	add("spine/none", portBook(portOPF(``, items, ``), parts...))
	add("spine/two-elements", portBook(`<package><metadata><title>A</title></metadata><manifest>`+items+`</manifest><spine><itemref idref="c1"/></spine><metadata><title>B</title></metadata><spine><itemref idref="c2"/></spine></package>`, parts...))
	add("opf/doctype", portBook(`<?xml version="1.0"?><!DOCTYPE package><package><manifest>`+items+`</manifest><spine><itemref idref="c1"/></spine></package>trailing <garbage`, parts...))
	add("opf/latin1", portBook(`<?xml version="1.0" encoding="ISO-8859-1"?><package/>`, parts...))
	add("opf/version", portBook(`<?xml version="1.1"?><package/>`, parts...))
	add("opf/malformed", portBook(`<package><manifest></spine></package>`, parts...))
	add("opf/entity", portBook(`<package><metadata><title>a&nbsp;b</title></metadata></package>`, parts...))
	add("opf/empty", portBook(``, parts...))
	add("opf/nested-title", portBook(portOPF(`<dc:title>out<b>in</b>side<![CDATA[ & c]]></dc:title>`, items, spine), parts...))
	add("opf/root-dir", portZip([2]string{"META-INF/container.xml", fmt.Sprintf(portContainer, "/c.opf")},
		[2]string{"c.opf", portOPF(``, portItem("c1", "c1.xhtml", portXHTML, ""), `<itemref idref="c1"/>`)},
		[2]string{"c1.xhtml", `<p>headless</p><style>no</style>`}), "c1.xhtml", "/c1.xhtml")
	add("opf/missing", portZip([2]string{"META-INF/container.xml", fmt.Sprintf(portContainer, "nope.opf")}))
	add("container/no-rootfiles", portZip([2]string{"META-INF/container.xml", `<container><rootfiles/></container>`}))
	add("container/two-rootfiles", portZip([2]string{"META-INF/container.xml", `<container><rootfiles><rootfile full-path="b.opf"/></rootfiles><rootfiles><rootfile full-path="a.opf"/></rootfiles></container>`},
		[2]string{"b.opf", portOPF(``, portItem("c1", "c1.xhtml", portXHTML, ""), `<itemref idref="c1"/>`)},
		[2]string{"c1.xhtml", `<body>b</body>`}))
	add("container/slash-names", portZip([2]string{"/META-INF/container.xml", fmt.Sprintf(portContainer, "c.opf")},
		[2]string{"/c.opf", portOPF(``, portItem("c1", "c1.xhtml", portXHTML, ""), `<itemref idref="c1"/>`)},
		[2]string{"c1.xhtml", `<body>first</body>`}, [2]string{"/c1.xhtml", `<body>second</body>`}))
	add("container/encryption", portZip([2]string{"META-INF/container.xml", "x"}, [2]string{"META-INF/encryption.xml", "x"}))
	add("container/not-xml", portZip([2]string{"META-INF/container.xml", "not xml"}))
	add("container/missing", portZip([2]string{"a", "b"}))

	chapter := func(name, src string) {
		add("chapter/"+name, portZip([2]string{"META-INF/container.xml", fmt.Sprintf(portContainer, "c.opf")},
			[2]string{"c.opf", portOPF(`<meta name="cover" content="cv"/>`, portItem("c1", "t/c1.xhtml", portXHTML, "")+portItem("cv", "i/c.png", "image/png", ""), `<itemref idref="c1"/>`)},
			[2]string{"t/c1.xhtml", src}))
	}
	chapter("no-close", `<head><style>a</style></head><body class="x">text with no end`)
	chapter("upper", `<HTML><HEAD><Link Rel="StyleSheet" Href="s.css"></HEAD><BODY>up</BODY ></HTML>`)
	chapter("fold", "<head><linK rel=\"ſtylesheet\" href=\"k.css\"><ſtyle>s</ſtyle></head><body>folded</body>")
	chapter("invalid-utf8", "<head><style>\xff\xfe</style><link rel=stylesheet href=\"\xff.css\"></head><body>\xff\xc3<img src='../i/c.png#\xff'></body>")
	chapter("cover-src", `<body><img SRC = '../i/c.png?x=1'></body>`)
	chapter("cover-href-abs", `<body><a href="i/c.png">x</a></body>`)
	chapter("cover-xsrc", `<body><img data-src="../i/c.png"></body>`)
	chapter("cover-datasrc", `<body><img datasrc="../i/c.png"></body>`)
	chapter("cover-empty", `<body><img src=""><img src="#x"></body>`)
	chapter("two-bodies", `<body>a</body><body>b</body>`)
	chapter("style-in-body", `<head><style>h{}</style><style>
multi
line</style><style>unclosed</head><body><style>b{}</style>x</body>`)
	chapter("link-no-href", `<head><link rel="stylesheet"><link rel="stylesheet" href=""><link rel=stylesheet href='a.css' href='b.css'><link rel="stylesheet" href="#only"></head><body>x</body>`)
	chapter("spaces", "<head><link\trel\n=\f'stylesheet'\rhref\v=\"v.css\"><link rel = \"stylesheet\" href = \"s.css\"></head><body\n>x</body\t>")
	chapter("body-attr-gt", `<body data-x="a>b">x</body>`)

	// The total budget, lowered (Go totalPartBudget).
	bomb := buildBook(t, 6, 4096)
	zr, err := zip.NewReader(bytes.NewReader(bomb), int64(len(bomb)))
	if err != nil {
		t.Fatal(err)
	}
	exact := 0
	for _, f := range zr.File[:5] {
		exact += int(f.UncompressedSize64)
	}
	bombProbes := []string{"img00.bin", "img01.bin", "img02.bin", "img03.bin", "img04.bin", "img05.bin"}
	for _, b := range []int{0, 300, 600, 9000, 20000, exact, exact - 1} {
		cases = append(cases, portCase{name: fmt.Sprintf("budget/%d", b), data: bomb, budget: b, probes: bombProbes})
	}

	// Damaged containers.
	base := []portCase(nil)
	for _, c := range cases {
		if strings.HasPrefix(c.name, "cover/epub3") || strings.HasPrefix(c.name, "seed/0") {
			base = append(base, c)
		}
	}
	r := rand.New(rand.NewSource(7))
	for _, c := range base {
		for i := 0; i < 40; i++ {
			m := append([]byte(nil), c.data...)
			switch i % 3 {
			case 0:
				m = m[:r.Intn(len(m))]
			default:
				for k := 0; k <= r.Intn(3); k++ {
					m[r.Intn(len(m))] = byte(r.Intn(256))
				}
			}
			cases = append(cases, portCase{name: fmt.Sprintf("%s/m%d", c.name, i), data: m, probes: c.probes})
		}
	}
	return cases
}

func portTranscript(c portCase) string {
	if c.budget > 0 {
		old := totalPartBudget
		totalPartBudget = c.budget
		defer func() { totalPartBudget = old }()
	}
	book, err := OpenBytes(c.data)
	var b strings.Builder
	if err != nil {
		fmt.Fprintf(&b, "error %s\n", portHex(err.Error()))
	} else {
		fmt.Fprintf(&b, "title %s\n", portHex(book.Title))
		for _, ch := range book.Chapters {
			fmt.Fprintf(&b, "chapter %s\n", portHex(ch))
		}
		for _, s := range book.StylesheetRefs {
			fmt.Fprintf(&b, "css %s\n", portHex(s))
		}
		for _, s := range book.InlineCSS {
			fmt.Fprintf(&b, "style %s\n", portHex(s))
		}
		fmt.Fprintf(&b, "cover %s %s %t\n", portHex(book.CoverHref), portHex(book.CoverMediaType), book.CoverInSpine)
		probes := append([]string{book.CoverHref}, book.StylesheetRefs...)
		for _, p := range append(probes, c.probes...) {
			data, ok := book.Resource(p)
			fmt.Fprintf(&b, "res %s %t %s\n", portHex(p), ok, portHex(string(data)))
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

func TestRecordEPUB(t *testing.T) {
	dir := os.Getenv("OMNIDOC_RECORD_DIR")
	if dir == "" {
		t.Skip("OMNIDOC_RECORD_DIR not set")
	}
	cases := portCases(t)
	var buf bytes.Buffer
	buf.WriteString("EPUBR1\x00\x00")
	for _, c := range cases {
		portWriteRecord(&buf, []byte(c.name))
		portWriteRecord(&buf, c.data)
		portWriteRecord(&buf, binary.LittleEndian.AppendUint32(nil, uint32(c.budget)))
		portWriteRecord(&buf, []byte(strings.Join(c.probes, "\x00")))
		portWriteRecord(&buf, []byte(portTranscript(c)))
	}
	if err := os.WriteFile(filepath.Join(dir, "epub.bin"), buf.Bytes(), 0o644); err != nil {
		t.Fatal(err)
	}
	t.Logf("epub.bin: %d cases", len(cases))
}
