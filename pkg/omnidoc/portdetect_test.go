package omnidoc

// Differential cases for the Rust format detection (rust/crates/omnidoc):
// DetectFormat on each test file with four hints, built inputs and damaged
// variants; ParseFormat, FormatFromMIME, FormatFromPath, MIME and
// CanConvert on lists of words.
//
//	OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/omnidoc -run TestRecordDetect

import (
	"archive/zip"
	"bufio"
	"bytes"
	"compress/gzip"
	"encoding/binary"
	"fmt"
	"hash/crc32"
	"io/fs"
	"os"
	"path/filepath"
	"sort"
	"strings"
	"testing"

	"github.com/nathanstitt/omnidoc/pkg/internal/cfb/cfbtest"
)

var detectHints = []string{"", "x.pdf", "photo.bin", "notes.TXT"}

func detectTranscript(data []byte, name string) string {
	var b strings.Builder
	for _, h := range append(append([]string{}, detectHints...), filepath.Base(name)) {
		fmt.Fprintf(&b, "%q: %q\n", h, DetectFormat(data, h))
	}
	return b.String()
}

func TestRecordDetect(t *testing.T) {
	dir := os.Getenv("OMNIDOC_RECORD_DIR")
	if dir == "" {
		t.Skip("set OMNIDOC_RECORD_DIR to record the format detection")
	}
	type input struct {
		name string
		data []byte
	}
	var inputs []input
	add := func(name string, data []byte) { inputs = append(inputs, input{name, data}) }
	root := filepath.Join("..", "..")
	var files []string
	for _, top := range []string{"testdata", "pkg"} {
		_ = filepath.WalkDir(filepath.Join(root, top), func(p string, d fs.DirEntry, err error) error {
			if err != nil || d.IsDir() {
				return nil
			}
			rel, _ := filepath.Rel(root, p)
			if top == "pkg" && !strings.Contains(rel, "/testdata/") {
				return nil
			}
			files = append(files, rel)
			return nil
		})
	}
	sort.Strings(files)
	for _, rel := range files {
		data, err := os.ReadFile(filepath.Join(root, rel))
		if err != nil {
			t.Fatal(err)
		}
		add(rel, data)
	}

	zipOf := func(names ...string) []byte {
		var buf bytes.Buffer
		w := zip.NewWriter(&buf)
		for _, n := range names {
			f, _ := w.Create(n)
			_, _ = f.Write([]byte("x"))
		}
		_ = w.Close()
		return buf.Bytes()
	}
	epub := func(mt string, method uint16) []byte {
		var buf bytes.Buffer
		w := zip.NewWriter(&buf)
		f, _ := w.CreateHeader(&zip.FileHeader{Name: "mimetype", Method: method})
		_, _ = f.Write([]byte(mt))
		f, _ = w.Create("META-INF/container.xml")
		_, _ = f.Write([]byte("<container/>"))
		_ = w.Close()
		return buf.Bytes()
	}
	add("built/zip-docx", zipOf("[Content_Types].xml", "word/document.xml"))
	add("built/zip-docx-loose", zipOf("[Content_Types].xml", "word/other.xml"))
	add("built/zip-xlsx-loose", zipOf("[Content_Types].xml", "xl/other.xml"))
	add("built/zip-pptx-loose", zipOf("[Content_Types].xml", "ppt/other.xml"))
	add("built/zip-pptx", zipOf("ppt/presentation.xml"))
	add("built/zip-xlsx", zipOf("xl/workbook.xml"))
	add("built/zip-word-no-types", zipOf("word/x.xml"))
	add("built/zip-plain", zipOf("a.txt", "b/c.txt"))
	add("built/zip-empty", zipOf())
	add("built/epub", epub("application/epub+zip", zip.Store))
	add("built/epub-deflated", epub("application/epub+zip", zip.Deflate))
	add("built/epub-spaces", epub("  application/epub+zip\n", zip.Store))
	add("built/epub-wrong", epub("application/zip", zip.Store))
	add("built/epub-long", epub("application/epub+zip"+strings.Repeat(" ", 60)+"x", zip.Store))
	gz := func(s string, name string) []byte {
		var buf bytes.Buffer
		w := gzip.NewWriter(&buf)
		w.Name = name
		_, _ = w.Write([]byte(s))
		_ = w.Close()
		return buf.Bytes()
	}
	svg := `<?xml version="1.0"?><!-- c --><!DOCTYPE svg><svg xmlns="http://www.w3.org/2000/svg"/>`
	add("built/svgz", gz(svg, "a.svg"))
	add("built/svgz-html", gz("<html><body/></html>", ""))
	add("built/svgz-two-members", append(gz("  ", ""), gz(svg, "")...))
	add("built/svgz-late", gz(strings.Repeat(" ", 5000)+svg, ""))
	g := gz(svg, "")
	g[len(g)-6] ^= 1
	add("built/svgz-bad-crc", g)
	add("built/svgz-cut", gz(svg, "")[:30])
	first := gz("  ", "")
	first[len(first)-8] ^= 1 // the CRC of the first member
	add("built/svgz-two-members-bad-crc", append(first, gz(svg, "")...))
	add("built/svgz-name-511", gz(svg, strings.Repeat("n", 511)))
	add("built/svgz-name-512", gz(svg, strings.Repeat("n", 512)))
	withHCRC := func(good bool) []byte {
		g := gz(svg, "")
		h := append([]byte{}, g[:10]...)
		h[3] |= 2
		sum := uint16(crc32.ChecksumIEEE(h))
		if !good {
			sum ^= 1
		}
		h = binary.LittleEndian.AppendUint16(h, sum)
		return append(h, g[10:]...)
	}
	add("built/svgz-hcrc", withHCRC(true))
	add("built/svgz-hcrc-bad", withHCRC(false))
	hcrc := []byte{0x1f, 0x8b, 8, 2, 0, 0, 0, 0, 0, 3}
	add("built/gzip-hcrc-bad", append(hcrc, 0, 0, 3, 0))
	add("built/gzip-bad-method", []byte{0x1f, 0x8b, 7, 0, 0, 0, 0, 0, 0, 3, 1, 2, 3})
	add("built/gzip-short", []byte{0x1f, 0x8b, 8})
	long := append([]byte{0x1f, 0x8b, 8, 8, 0, 0, 0, 0, 0, 3}, bytes.Repeat([]byte("n"), 600)...)
	add("built/gzip-long-name", append(long, 0, 3, 0))
	wb := cfbtest.Build(false, []cfbtest.Stream{{Path: []string{"Workbook"}, Data: bytes.Repeat([]byte{1}, 5000)}})
	add("built/cfb-workbook", wb)
	add("built/cfb-book", cfbtest.Build(false, []cfbtest.Stream{{Path: []string{"Book"}, Data: []byte{1, 2}}}))
	add("built/cfb-word", cfbtest.Build(false, []cfbtest.Stream{{Path: []string{"WordDocument"}, Data: []byte{1, 2}}}))
	add("built/cfb-workbook-storage", cfbtest.Build(false, []cfbtest.Stream{{Path: []string{"Workbook", "x"}, Data: []byte{1, 2}}}))
	add("built/cfb-signature-only", append(append([]byte{}, cfbtest.Signature...), make([]byte, 40)...))
	ftyp := func(major string, compat ...string) []byte {
		body := append([]byte(major), 0, 0, 0, 0)
		for _, c := range compat {
			body = append(body, c...)
		}
		out := binary.BigEndian.AppendUint32(nil, uint32(8+len(body)))
		return append(append(out, "ftyp"...), body...)
	}
	add("built/ftyp-heic", ftyp("heic", "mif1"))
	add("built/ftyp-mif1-heic", ftyp("mif1", "miaf", "heic"))
	add("built/ftyp-mif1", ftyp("mif1", "miaf"))
	add("built/ftyp-avif", ftyp("avif", "mif1"))
	add("built/ftyp-mp4", ftyp("isom", "iso2"))
	add("built/ftyp-short", ftyp("heic")[:11])
	small := ftyp("heic", "mif1")
	binary.BigEndian.PutUint32(small, 12)
	add("built/ftyp-heic-size-12", small)
	f := ftyp("mif1", "heic")
	binary.BigEndian.PutUint32(f, 15)
	add("built/ftyp-size-small", f)
	f = ftyp("mif1", "heic")
	binary.BigEndian.PutUint32(f, 100)
	add("built/ftyp-size-past-end", f)
	add("built/riff-wave", append([]byte("RIFF\x24\x00\x00\x00"), "WAVE"...))
	add("built/riff-short", []byte("RIFF\x24\x00\x00\x00WEB"))
	add("built/pdf-late", append(bytes.Repeat([]byte(" "), 1019), "%PDF-1.7"...))
	add("built/pdf-too-late", append(bytes.Repeat([]byte(" "), 1020), "%PDF-1.7"...))
	add("built/rtf", []byte(`{\rtf1 hi}`))
	for _, s := range []string{
		"<svg>", "<SVG ", "<svg", "<svgx>", "<svg:svg>", "<svg:svg", "<svg:svgx", "<svg:svg/", "<svg:SVG\t",
		"\xEF\xBB\xBF  <svg/>", "<?xml?><!-- a --><!DOCTYPE x [ ]><svg>", "<?xml", "<!-- x", "<!DOCTYPE",
		"<!-- c --><html>", "<?xml version='1.0'?><html>", "<html>", "<HTML ", "<html", "<p>", "<p", "<pre>",
		"<a href>", "<b>", "<br/>", "<br>", "<!DOCTYPE html>", "  \n<body>", "<h1>", "<h2>", "<table>",
		"<title>", "<style>", "<font>", "<div>", "<iframe>", "<script>", "<head>", "\xEF\xBB\xBF<!--",
		"hello world", "", "\x00\x01", "<\xc3\xa9>", "\f<div\f",
	} {
		add("text/"+s, []byte(s))
	}

	seed := uint32(23)
	next := func(n int) int {
		seed = seed*1664525 + 1013904223
		return int(seed>>8) % n
	}
	base := len(inputs)
	for i, in := range inputs[:base] {
		if len(in.data) < 16 || len(in.data) > 1<<20 {
			continue
		}
		ext := strings.ToLower(filepath.Ext(in.name))
		special := strings.HasPrefix(in.name, "built/") || ext == ".xls" || ext == ".docx" || ext == ".xlsx" || ext == ".svgz" || ext == ".heic" || ext == ".webp"
		if !special && i%25 != 0 {
			continue
		}
		for v := 0; v < 4; v++ {
			d := append([]byte(nil), in.data...)
			if v%2 == 0 {
				d = d[:1+next(len(d)-1)]
			} else {
				for k := 0; k < 1+v; k++ {
					d[next(len(d))] ^= uint8(1 + next(255))
				}
			}
			add(fmt.Sprintf("%s#damaged%d", in.name, v), d)
		}
	}

	out, err := os.Create(filepath.Join(dir, "detect-cases.bin"))
	if err != nil {
		t.Fatal(err)
	}
	w := bufio.NewWriter(out)
	put := func(v any) { _ = binary.Write(w, binary.LittleEndian, v) }
	bytesOut := func(b []byte) { put(uint32(len(b))); _, _ = w.Write(b) }
	put(uint32(len(inputs)))
	for _, in := range inputs {
		bytesOut([]byte(in.name))
		bytesOut(in.data)
		bytesOut([]byte(detectTranscript(in.data, in.name)))
	}

	// The word functions.
	var words strings.Builder
	for _, s := range []string{
		"pdf", "PDF", " .Docx ", "html", "htm", "XHTML", "markdown", "md", "text", "txt", "plain", "csv", "tsv",
		"tab", "xlsx", "xlsm", "xls", "rtf", "pptx", "pptm", "epub", "png", "jpeg", "jpg", "heic", "heif", "webp",
		"svg", "svgz", "", "doc", "..pdf", " pdf ", "PDFİ", "ﬀ", "jpéG",
	} {
		f, err := ParseFormat(s)
		fmt.Fprintf(&words, "parse %q: %q %v\n", s, f, err)
	}
	for _, s := range []string{
		"application/pdf", "application/x-pdf", "Application/PDF", "text/html; charset=utf-8", "text/html;",
		"text/html ;x", " TEXT/PLAIN ", "text/plain;charset=\"", "text/x-unknown", "text/", "text",
		"application/xhtml+xml", "text/markdown", "text/x-markdown", "text/csv", "application/csv",
		"text/tab-separated-values", "application/rtf", "text/rtf", "application/epub+zip", "image/png",
		"image/jpeg", "image/jpg", "image/heic", "image/heif", "image/webp", "image/svg+xml",
		"application/vnd.ms-excel", "application/msword", "application/vnd.ms-word",
		"application/vnd.ms-powerpoint", "image/heic-sequence", "image/heif-sequence", "application/zip",
		"application/octet-stream", "application/json", "", ";", "image/png;;", "TEXT/Ｈtml",
		"application/vnd.openxmlformats-officedocument.wordprocessingml.document",
		"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
		"application/vnd.openxmlformats-officedocument.presentationml.presentation",
		" text/csv", "text/csv ",
	} {
		fmt.Fprintf(&words, "mime %q: %q\n", s, FormatFromMIME(s))
	}
	for _, s := range []string{
		"a.pdf", "A.PDF", "dir/x.docx", "x.htm", "x.html", "x.xhtml", "x.md", "x.markdown", "x.txt", "x.text",
		"x.csv", "x.tsv", "x.tab", "x.xlsx", "x.xlsm", "x.xls", "x.rtf", "x.pptx", "x.pptm", "x.epub", "x.png",
		"x.jpg", "x.jpeg", "x.heic", "x.heif", "x.webp", "x.svg", "x.svgz", "x", "x.", ".pdf", "dir.pdf/x",
		"x.tar.gz", "", "x.PDFİ", "dir/.svg", "x.Ｐdf",
	} {
		fmt.Fprintf(&words, "path %q: %q\n", s, FormatFromPath(s))
	}
	all := []Format{FormatUnknown, FormatPDF, FormatDOCX, FormatHTML, FormatMarkdown, FormatText, FormatCSV,
		FormatTSV, FormatXLSX, FormatXLS, FormatRTF, FormatPPTX, FormatEPUB, FormatPNG, FormatJPEG, FormatHEIC,
		FormatWebP, FormatSVG}
	for _, from := range all {
		fmt.Fprintf(&words, "mime-of %q: %q in=%v out=%v\n", from, from.MIME(), from.ValidInput(), from.ValidOutput())
		for _, to := range all {
			fmt.Fprintf(&words, "convert %q %q: %v\n", from, to, CanConvert(from, to))
		}
	}
	bytesOut([]byte(words.String()))
	if err := w.Flush(); err != nil {
		t.Fatal(err)
	}
	if err := out.Close(); err != nil {
		t.Fatal(err)
	}
	t.Logf("detect-cases.bin: %d inputs", len(inputs))
}
