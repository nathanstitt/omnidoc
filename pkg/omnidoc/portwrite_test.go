package omnidoc

// Differential cases for the Rust structure writers (rust/crates/omnidoc,
// tests/write.rs). Each case opens a document of one format with bundled
// fonts and records the output and the log lines of each writer. PDF
// inputs are not in the set: their structure comes from extraction, which
// is a later leaf.
//
//	OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/omnidoc -run TestRecordWriters

import (
	"bufio"
	"bytes"
	"context"
	"encoding/binary"
	"fmt"
	"os"
	"path/filepath"
	"sort"
	"strings"
	"testing"
)

type portWriteCase struct {
	name   string
	format Format
	sheets []string
	data   []byte
}

// portWriteHTML are crafted HTML documents for the writers.
func portWriteHTML() map[string]string {
	return map[string]string{
		"empty":           ``,
		"prose":           `<h1>Title</h1><p>One <b>two</b> three.</p><ul><li>a</li><li>b</li></ul>`,
		"one-table":       `<table><tr><th>A</th><th>B</th></tr><tr><td>1</td><td>2</td></tr></table>`,
		"two-tables":      `<p>x</p><table><tr><td>1</td></tr></table><p>y</p><table><tr><td>2</td><td>3</td></tr></table>`,
		"quotes":          `<table><tr><td>a,b</td><td>say "hi"</td><td>tab	in</td><td>\.</td><td></td></tr></table>`,
		"leading-space":   `<table><tr><td>&nbsp;x</td><td>&#x2003;y</td><td> z </td></tr></table>`,
		"colspan":         `<table><tr><td colspan="3">wide</td></tr><tr><td>1</td><td>2</td><td>3</td></tr></table>`,
		"rowspan":         `<table><tr><td rowspan="3">tall</td><td>a</td></tr><tr><td>b</td></tr><tr><td>c</td></tr></table>`,
		"rowspan-past":    `<table><tr><td rowspan="4">tall</td><td>a</td></tr></table>`,
		"both-spans":      `<table><tr><td colspan="2" rowspan="2">big</td><td>r</td></tr><tr><td>s</td></tr><tr><td>1</td><td>2</td><td>3</td></tr></table>`,
		"short-rows":      `<table><tr><td>1</td><td>2</td><td>3</td></tr><tr><td>4</td></tr><tr></tr></table>`,
		"groups":          `<table><thead><tr><td>h</td></tr></thead><tfoot><tr><td>f</td></tr></tfoot><tbody><tr><td>b</td></tr></tbody></table>`,
		"nested":          `<table><tr><td>out<table><tr><td>in1</td><td>in2</td></tr></table>after</td><td>z</td></tr></table>`,
		"blocks-in-cell":  `<table><tr><td><p>one</p><p>two</p><ul><li>three</li></ul></td></tr></table>`,
		"styled-cell":     `<table><tr><td>a<b>b</b><i>c</i> <a href="x">d</a><code>e</code></td></tr></table>`,
		"image-cell":      `<table><tr><td>see <img alt="pic, one" src="data:,"> here</td><td><img src="data:,"></td></tr></table>`,
		"caption":         `<table><caption>Cap</caption><tr><td>1</td></tr></table>`,
		"div-table":       `<div style="display:table"><div style="display:table-row"><div style="display:table-cell">x</div></div></div>`,
		"empty-table":     `<table></table><table><tr></tr></table>`,
		"table-in-div":    `<div><section><table><tr><td>deep</td></tr></table></section></div>`,
		"whitespace":      "<table><tr><td>  a \n\t b  </td><td>\n</td></tr></table>",
		"unicode":         `<table><tr><td>é ü 漢字 🙂</td><td>ﬁ</td></tr></table>`,
		"overlap":         `<table><tr><td>a</td><td rowspan="2">b</td></tr><tr><td colspan="3">c</td></tr></table>`,
		"display-none":    `<table><tr><td>a</td><td style="display:none">b</td><td>c</td></tr></table>`,
		"block-in-inline": `<table><tr><td><span>a<div>b</div>c</span></td><td><em>x<p>y</p></em></td></tr></table>`,
		"control-cell":    `<table><tr><td>a<input value="v" alt="q">b</td><td><input type="image" alt="go"><button>ok</button></td><td><svg width="4" height="4"></svg>s</td></tr></table>`,
		"th-bold-row":     `<table><tr><td style="font-weight:bold">x</td><td><b>y</b></td></tr></table>`,
	}
}

func portWriteCases(t *testing.T) []portWriteCase {
	var cases []portWriteCase
	add := func(name string, format Format, data []byte, sheets ...string) {
		cases = append(cases, portWriteCase{name, format, sheets, data})
	}
	crafted := portWriteHTML()
	names := make([]string, 0, len(crafted))
	for n := range crafted {
		names = append(names, n)
	}
	sort.Strings(names)
	for _, n := range names {
		add("html/"+n, FormatHTML, []byte(crafted[n]))
	}
	glob := func(pattern string, format Format) {
		files, _ := filepath.Glob(pattern)
		sort.Strings(files)
		for _, f := range files {
			b, err := os.ReadFile(f)
			if err != nil {
				t.Fatal(err)
			}
			add(strings.TrimPrefix(f, "../../"), format, b)
		}
	}
	// Go builds an occupancy grid with no limit: this cell takes
	// 1000 x 65534 slots and more than 4 GB. Go does not open it; Rust
	// drops the cell (tests/write.rs).
	add("fixed/huge-span", FormatHTML, []byte(`<table><tr><td colspan="1000" rowspan="65534">x</td></tr><tr><td>y</td></tr></table>`))
	glob("../../testdata/htmldoc/*.html", FormatHTML)
	glob("../../*.md", FormatMarkdown)
	glob("../../docs/*.md", FormatMarkdown)
	glob("../../testdata/svg/*.svg", FormatSVG)
	add("csv/basic", FormatCSV, []byte("a,b\n1,\"x, y\"\n"))
	add("tsv/basic", FormatTSV, []byte("a\tb\n1\t2\n"))
	add("text/basic", FormatText, []byte("line one\n\nline two\n"))
	skip := func(name string) bool { return strings.HasPrefix(name, "fixed/") }
	for _, c := range portDocxCorpus(t) {
		if !skip(c.name) {
			add("docx/"+c.name, FormatDOCX, c.data)
		}
	}
	for _, c := range append(portRTFCrafted(t), portRTFWritten(t)...) {
		if !skip(c.name) {
			add("rtf/"+c.name, FormatRTF, c.data)
		}
	}
	for _, set := range []struct {
		format Format
		cases  []xlsxFrontCase
	}{
		{FormatXLSX, xlsxFrontCases(t)},
		{FormatXLS, xlsFrontCases(t)},
		{FormatEPUB, epubFrontCases(t)},
		{FormatPPTX, pptxFrontCases(t)},
	} {
		for _, c := range set.cases {
			if c.goData != nil || skip(c.name) {
				continue
			}
			add(fmt.Sprintf("%s/%s", set.format, c.name), set.format, c.data, c.sheets...)
		}
	}
	return cases
}

// portWriters are the writers of the recording, by name.
var portWriters = []struct {
	name  string
	write func(d *Document, out *bytes.Buffer, logf func(string, ...any)) error
}{
	{"csv", func(d *Document, out *bytes.Buffer, logf func(string, ...any)) error {
		return d.WriteCSV(context.Background(), out, CSVOptions{Logf: logf})
	}},
	{"tsv", func(d *Document, out *bytes.Buffer, logf func(string, ...any)) error {
		return d.WriteTSV(context.Background(), out, CSVOptions{Logf: logf})
	}},
}

func TestRecordWriters(t *testing.T) {
	dir := os.Getenv("OMNIDOC_RECORD_DIR")
	if dir == "" {
		t.Skip("OMNIDOC_RECORD_DIR is not set")
	}
	cases := portWriteCases(t)
	f, err := os.Create(filepath.Join(dir, "write.bin"))
	if err != nil {
		t.Fatal(err)
	}
	w := bufio.NewWriter(f)
	put := func(v any) { _ = binary.Write(w, binary.LittleEndian, v) }
	bytesOut := func(b []byte) { put(uint32(len(b))); _, _ = w.Write(b) }
	put(uint32(len(cases)))
	opened := 0
	for _, c := range cases {
		bytesOut([]byte(c.name))
		bytesOut([]byte(c.format))
		bytesOut([]byte(strings.Join(c.sheets, "\x00")))
		put(uint32(len(c.sheets)))
		bytesOut(c.data)
		var tr strings.Builder
		opts := []OpenOption{WithBundledFonts(), WithLogf(func(string, ...any) {})}
		if len(c.sheets) > 0 {
			opts = append(opts, WithSheets(c.sheets...))
		}
		if strings.HasPrefix(c.name, "fixed/") {
			bytesOut([]byte("fixed\n"))
			continue
		}
		doc, err := OpenBytesAs(c.format, c.data, opts...)
		if err != nil {
			fmt.Fprintf(&tr, "open: %v\n", err)
		} else {
			opened++
			for _, wr := range portWriters {
				var out bytes.Buffer
				var logs []string
				err := wr.write(doc, &out, func(f string, a ...any) { logs = append(logs, fmt.Sprintf(f, a...)) })
				fmt.Fprintf(&tr, "%s %q\n", wr.name, out.String())
				for _, l := range logs {
					fmt.Fprintf(&tr, "%s log %q\n", wr.name, l)
				}
				if err != nil {
					fmt.Fprintf(&tr, "%s error %q\n", wr.name, err.Error())
				}
			}
		}
		bytesOut([]byte(tr.String()))
	}
	if err := w.Flush(); err != nil {
		t.Fatal(err)
	}
	if err := f.Close(); err != nil {
		t.Fatal(err)
	}
	t.Logf("write.bin: %d cases, %d opened", len(cases), opened)
}
