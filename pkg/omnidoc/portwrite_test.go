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
	"crypto/sha256"
	"encoding/binary"
	"encoding/hex"
	"errors"
	"fmt"
	"image/color"
	"image/png"
	"os"
	"path/filepath"
	"sort"
	"strings"
	"testing"

	"github.com/nathanstitt/omnidoc/pkg/internal/boxwalk"
	"github.com/nathanstitt/omnidoc/pkg/internal/layout/cssbox"
	"github.com/nathanstitt/omnidoc/pkg/resource"
)

type portWriteCase struct {
	name   string
	format Format
	sheets []string
	data   []byte
	// goData, if set, is what Go opens in place of data: the same document
	// written so that Go does not meet one of its defects.
	goData []byte
}

// portWriteHTML are crafted HTML documents for the writers.
func portWriteHTML() map[string]string {
	return map[string]string{
		"empty":             ``,
		"prose":             `<h1>Title</h1><p>One <b>two</b> three.</p><ul><li>a</li><li>b</li></ul>`,
		"one-table":         `<table><tr><th>A</th><th>B</th></tr><tr><td>1</td><td>2</td></tr></table>`,
		"two-tables":        `<p>x</p><table><tr><td>1</td></tr></table><p>y</p><table><tr><td>2</td><td>3</td></tr></table>`,
		"quotes":            `<table><tr><td>a,b</td><td>say "hi"</td><td>tab	in</td><td>\.</td><td></td></tr></table>`,
		"leading-space":     `<table><tr><td>&nbsp;x</td><td>&#x2003;y</td><td> z </td></tr></table>`,
		"colspan":           `<table><tr><td colspan="3">wide</td></tr><tr><td>1</td><td>2</td><td>3</td></tr></table>`,
		"rowspan":           `<table><tr><td rowspan="3">tall</td><td>a</td></tr><tr><td>b</td></tr><tr><td>c</td></tr></table>`,
		"rowspan-past":      `<table><tr><td rowspan="4">tall</td><td>a</td></tr></table>`,
		"both-spans":        `<table><tr><td colspan="2" rowspan="2">big</td><td>r</td></tr><tr><td>s</td></tr><tr><td>1</td><td>2</td><td>3</td></tr></table>`,
		"short-rows":        `<table><tr><td>1</td><td>2</td><td>3</td></tr><tr><td>4</td></tr><tr></tr></table>`,
		"groups":            `<table><thead><tr><td>h</td></tr></thead><tfoot><tr><td>f</td></tr></tfoot><tbody><tr><td>b</td></tr></tbody></table>`,
		"nested":            `<table><tr><td>out<table><tr><td>in1</td><td>in2</td></tr></table>after</td><td>z</td></tr></table>`,
		"blocks-in-cell":    `<table><tr><td><p>one</p><p>two</p><ul><li>three</li></ul></td></tr></table>`,
		"styled-cell":       `<table><tr><td>a<b>b</b><i>c</i> <a href="x">d</a><code>e</code></td></tr></table>`,
		"image-cell":        `<table><tr><td>see <img alt="pic, one" src="data:,"> here</td><td><img src="data:,"></td></tr></table>`,
		"caption":           `<table><caption>Cap</caption><tr><td>1</td></tr></table>`,
		"div-table":         `<div style="display:table"><div style="display:table-row"><div style="display:table-cell">x</div></div></div>`,
		"empty-table":       `<table></table><table><tr></tr></table>`,
		"table-in-div":      `<div><section><table><tr><td>deep</td></tr></table></section></div>`,
		"whitespace":        "<table><tr><td>  a \n\t b  </td><td>\n</td></tr></table>",
		"unicode":           `<table><tr><td>é ü 漢字 🙂</td><td>ﬁ</td></tr></table>`,
		"overlap":           `<table><tr><td>a</td><td rowspan="2">b</td></tr><tr><td colspan="3">c</td></tr></table>`,
		"display-none":      `<table><tr><td>a</td><td style="display:none">b</td><td>c</td></tr></table>`,
		"block-in-inline":   `<table><tr><td><span>a<div>b</div>c</span></td><td><em>x<p>y</p></em></td></tr></table>`,
		"control-cell":      `<table><tr><td>a<input value="v" alt="q">b</td><td><input type="image" alt="go"><button>ok</button></td><td><svg width="4" height="4"></svg>s</td></tr></table>`,
		"md-headings":       `<h1>One</h1><h2>Two <em>em</em></h2><h3></h3><h6>Six</h6><h4><b>bold</b> head</h4>`,
		"md-inline":         `<p>a <b>b</b> <i>i</i> <s>s</s> <del>d</del> <code>c*d</code> <a href="u (1).html">l <b>x</b></a> <span style="text-decoration:line-through">t</span></p>`,
		"md-nest":           `<p><a href="h"><s><i><b>all</b></i></s></a><b>x</b><b>y</b></p>`,
		"md-escape":         "<p>a*b_c [d] `e` \\f # g | h</p>",
		"md-pre":            "<pre>  line 1\n\n  *line* 2\n</pre><pre>\n</pre>",
		"md-quote":          `<blockquote><p>one</p><p>two</p><blockquote>deep</blockquote></blockquote><blockquote>inline <b>q</b></blockquote><blockquote></blockquote>`,
		"md-hr":             `<p>a</p><hr><p>b</p>`,
		"md-lists":          `<ul><li>one<ul><li>two<ol><li>three</li></ol></li></ul></li><li><p>para</p></li></ul><ol start="7"><li>seven</li><li>eight</li></ol><ol type="a"><li>x</li></ol><ol type="I"><li>y</li></ol><ul style="list-style:none"><li>none</li></ul>`,
		"md-tasks":          `<ul><li><input type="checkbox" checked> done</li><li><input type="checkbox"> todo</li><li><p><input type="checkbox"> in p</p></li></ul>`,
		"md-stray-li":       `<div><li>alone</li></div><li>bare</li>`,
		"md-images":         `<p>a <img alt="pic [1]" src="data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg=="> <img alt="same" src="data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg=="> <img src="data:image/svg+xml,%3Csvg%20xmlns='http://www.w3.org/2000/svg'/%3E"> <img alt="far" src="http://example.com/a b(1).png"> <img alt="none"> <img alt="bad" src="data:image/png;base64,!!!"> <img src="data:application/x-thing,abc"></p>`,
		"md-align":          `<table><thead><tr><th style="text-align:center">c</th><th style="text-align:right">r</th><th style="text-align:left">l</th><th>d</th></tr></thead><tr><td>1</td><td>2</td><td>3</td><td>4</td></tr></table>`,
		"md-pipes":          `<table><tr><th>a|b</th></tr><tr><td><p>one</p><p>two | three</p></td></tr><tr><td><b>bold</b> <i>it</i> a_b</td></tr></table>`,
		"md-header-later":   `<table><tr><td>body</td></tr><tr><th>late head</th></tr></table>`,
		"md-cell-image":     `<table><tr><th>h</th></tr><tr><td><img alt="cell_pic" src="data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg=="></td></tr></table>`,
		"md-multibyte":      `<p>ééééééééééééééééééééééééééééé 漢字漢字漢字漢字漢字漢字 🙂🙂🙂🙂🙂🙂🙂🙂</p>`,
		"md-wide-plain":     `<table><caption>Cap <b>b</b></caption><tr><td>short</td><td>a much longer cell</td></tr><tr><td>x</td><td></td></tr></table>`,
		"md-li-in-li":       `<div style="display:list-item">outer<div style="display:list-item">mid<div style="display:list-item">inner</div></div></div>`,
		"md-task-not-box":   `<ul><li><input type="text" value="t"> field</li><li><ul><li><input type="checkbox"> nested</li></ul>after</li></ul>`,
		"md-marker-strings": `<ul style='list-style-type:"."'><li>dot</li></ul><ul style='list-style-type:"3)"'><li>paren</li></ul><ul style='list-style-type:"x"'><li>ex</li></ul>`,
		"md-pre-newlines":   "<pre>\n\n\nx\n\n</pre><p>after</p>",
		"md-quote-li":       `<blockquote><li>quoted item</li></blockquote>`,
		"md-caption-only":   `<table><caption>only</caption></table>`,
		"html-attr-escape":  `<p><img src="a.png?x=1&amp;y=&quot;2&quot;" alt="&lt;b&gt; &amp; &quot;q&quot;"> <a href="u?a=1&amp;b=&quot;">l</a> 1 &lt; 2 &amp; 3</p>`,
		"html-late-thead":   `<table><tbody><tr><td>b</td></tr></tbody><thead><tr><td>h</td></tr></thead></table>`,
		"rtf-stray-li":      `<p>x</p><li>stray</li>`,
		"rtf-links":         `<p><a href="x">a</a><a href="y">b</a></p>`,
		"rtf-pre-tab":       "<pre>a\tb</pre>",
		"rtf-ff":            `<p>a&#12;b c</p>`,
		"xlsx-numbers":      `<table><tr><th>007</th><th>1e5</th><th>1000000</th><th>-0</th></tr><tr><td>NaN</td><td>+Inf</td><td>-Inf</td><td>3.14</td></tr><tr><td>9223372036854775807</td><td>12345678901234567890</td><td>+5</td><td>0x1p4</td></tr><tr><td> 5</td><td>1_000</td><td>.5</td><td>5.</td></tr><tr><td>inf</td><td>nan</td><td>1e400</td><td></td></tr></table>`,
		"xlsx-names":        `<p>before</p><table><caption>A/B:C*D?E[F]G\H</caption><tr><td>1</td></tr></table><table><caption>a/b:c*d?e[f]g\h</caption><tr><td>2</td></tr></table><table><caption>This caption is far longer than thirty-one bytes</caption><tr><td>3</td></tr></table><table><caption>This caption is far longer than thirty-one bytes too</caption><tr><td>4</td></tr></table><table><tr><td>5</td></tr></table><table><caption>   </caption><tr><td>6</td></tr></table><table><caption>Table 5</caption><tr><td>7</td></tr></table><table><caption>abcdefghijklmnopqrstuvwxyzab cdef</caption><tr><td>8</td></tr></table><table><caption>abcdefghijklmnopqrstuvwxyzab cdef</caption><tr><td>9</td></tr></table><table><caption>abcdefghijklmnopqrstuvwxyzab cdef</caption><tr><td>10</td></tr></table><table><caption>Q "x" &amp; y</caption><tr><td>11</td></tr></table><p>after</p><div>more</div>`,
		"xlsx-spans":        `<table><tr><th colspan="2">wide</th><th rowspan="3">tall</th></tr><tr><td rowspan="2" colspan="2">box &amp; &lt;x&gt; "q"</td></tr><tr></tr><tr><td>a</td><td></td><td>c</td></tr></table><table><tr><td>a</td><td colspan="2" rowspan="2">big</td></tr><tr><td colspan="2">w</td></tr></table>`,
		"xlsx-empty-header": `<table><thead><tr><th></th><td>x</td></tr></thead><tr><td>y</td></tr></table>`,
		"xml-chars":         `<table><tr><td>x&#1;y&#11;z&#xFFFE;w</td></tr></table><p>p&#2;q</p>`,
		"pptx-slides": `<p>intro <a href="https://a.example/">link</a></p><h1></h1><p>after empty</p><h1> </h1><h2 style="text-align:center">Two <i>it</i></h2><h3>three</h3><blockquote><p>quoted</p></blockquote><pre>line1

  line2
</pre><hr><ol><li>one<ul><li>sub</li></ul></li><li><input type="checkbox" checked> done</li></ol><p style="text-align:right">r</p><p style="text-align:justify">j</p><h1>Pics</h1><p><img alt="q &quot;x&quot; &lt;" src="data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==" width="2000" height="10"> <img alt="dot" src="data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==" width="0" height="x"> <img alt="a &amp; &quot;b&quot;" src=""> <img alt="bad" src="data:,x"> <b> </b></p><p><b>x</b><img alt="mid" src="data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg=="><i>y</i></p><table><caption style="text-align:center">Cap</caption></table><p>pending</p><table><thead><tr><th colspan="2">h</th></tr></thead><tr><td rowspan="2">a <a href="x">l</a></td><td>b</td></tr><tr><td>c &lt;d&gt;</td></tr><tr><td>short</td></tr></table>`,
		"epub-chapters": `<p>pre</p><div><h1>  One <b>bold</b> </h1><p>a</p></div><h2>sub</h2><h1><img alt="x" src="data:,y"></h1><p>b <img alt="d" src="data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg=="></p><h1>A &amp; "B" &lt;C&gt;</h1><hr><table><tr><td>t</td></tr></table>`,
		"epub-empty":    ``,
		"epub-control":  `<h1>c&#1;t</h1><p>x</p>`,
		"docx-img-link": `<p><a href="https://x.example/"><img alt="i" src="data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg=="> after</a> <a href="https://y.example/"><img src="data:,bad" alt="alt in link"> and text</a></p>`,
		"docx-borders":  `<table><tr><td style="border:1px hidden red">h</td><td style="border-top:0.7px solid blue;border-left:0.1em dashed">e</td></tr></table>`,
		"zero-gif":      `<p><img alt="z" src="data:image/gif;base64,R0lGODlhAAAAAAAAAAA7"></p>`,
		"rtf-gif":       `<p><img src="data:image/gif;base64,R0lGODlhAwABAIAAAP8AAAAA/ywAAAAAAwABAAACAkRQADs="></p>`,
		"th-bold-row":   `<table><tr><td style="font-weight:bold">x</td><td><b>y</b></td></tr></table>`,
	}
}

func portWriteCases(t *testing.T) []portWriteCase {
	var cases []portWriteCase
	add := func(name string, format Format, data []byte, sheets ...string) {
		cases = append(cases, portWriteCase{name: name, format: format, sheets: sheets, data: data})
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
	// Go writes the cells of a table in plain text as Markdown, and the alt
	// text of an image with its Markdown escapes; Rust writes plain text.
	add("fixed/plain-text", FormatHTML, []byte(`<table><caption>Cap <b>b</b></caption><tr><th>H_1</th><th>wide header</th></tr><tr><td><p><b>a</b>|b</p><p>c</p></td></tr></table><p><img alt="a_b [c]" src="data:,x"></p>`))
	// Go writes a table cell with no ImageSrc hook: with ImageDir, a data:
	// image in a cell stays inline. Rust writes it to a file.
	// Go multiplies the width by 9525 EMU with int64 wrap, and writes a
	// negative extent; Rust saturates.
	add("fixed/huge-image-size", FormatHTML, []byte(`<p><img alt="w" src="data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==" width="1000000000000000" height="9223372036854775807"></p>`))
	// A data: image with no resource loader, and one that does not decode
	// (rule docx-data-uri).
	add("html/docx-data-uri", FormatHTML, []byte(`<p>a <img alt="dot" src="data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg=="> b <img alt="bad" src="data:image/png;base64,AAAA"></p>`))
	// Sheet names: a cut at 31 UTF-16 units and not at a byte, and no
	// apostrophe or control character at an end (rule fixed/xlsx-sheet-names).
	add("fixed/xlsx-sheet-names", FormatHTML, []byte(`<table><caption>abcdefghijklmnopqrstuvwxyzabcdé</caption><tr><td>1</td></tr></table><table><caption>abcdefghijklmnopqrstuvwxyzabcdé</caption><tr><td>2</td></tr></table><table><caption>'quoted'</caption><tr><td>3</td></tr></table><table><caption>c&#1;t</caption><tr><td>4</td></tr></table><table><caption>&#1;</caption><tr><td>5</td></tr></table>`))
	// A later span takes a slot of an earlier one (rules xlsx-overlap and
	// pptx-overlap).
	add("fixed/span-overlap", FormatHTML, []byte(`<table><tr><td>a</td><td colspan="2" rowspan="2">big</td></tr><tr><td colspan="2">w</td></tr></table>`))
	// The blocks of a table cell are paragraphs (rule pptx-cell-blocks).
	add("fixed/pptx-cell-blocks", FormatHTML, []byte(`<table><tr><td><p>one</p><div><p>two</p><p>three</p></div></td><td><div></div></td></tr></table>`))
	add("fixed/cell-image-export", FormatHTML, []byte(`<table><tr><th>h</th></tr><tr><td><img alt="p" src="data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg=="></td></tr></table>`))
	// List markers that box generation takes from DOCX numbering.
	item := func(num int, text string) string {
		return pdP(fmt.Sprintf(`<w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="%d"/></w:numPr></w:pPr>`, num) + pdR(`<w:t>`+text+`</w:t>`))
	}
	var nums strings.Builder
	for i, lvl := range []string{"%1)", ".", "(%1)", "%1.%1", "x%1."} {
		fmt.Fprintf(&nums, `<w:abstractNum w:abstractNumId="%d"><w:lvl w:ilvl="0"><w:numFmt w:val="decimal"/><w:lvlText w:val="%s"/></w:lvl></w:abstractNum>`, i, lvl)
	}
	fmt.Fprintf(&nums, `<w:abstractNum w:abstractNumId="5"><w:lvl w:ilvl="0"><w:numFmt w:val="none"/><w:lvlText w:val="%%1."/></w:lvl></w:abstractNum>`)
	for i := range 6 {
		fmt.Fprintf(&nums, `<w:num w:numId="%d"><w:abstractNumId w:val="%d"/></w:num>`, i+1, i)
	}
	add("docx/writer-markers", FormatDOCX, pdPkg(item(1, "paren")+item(2, "dot")+item(3, "parens")+item(4, "two dots")+item(5, "letters")+item(6, "no number"), pdNumbering(nums.String())))
	glob("../../testdata/htmldoc/*.html", FormatHTML)
	// The same page with the loader of its directory, so that the writers
	// that embed images fetch them (PNG, JPEG, GIF, HEIC and WebP).
	if b, err := os.ReadFile("../../testdata/htmldoc/index.html"); err == nil {
		add("dir/htmldoc/index.html", FormatHTML, b)
	}
	add("dir/htmldoc/images.html", FormatHTML, []byte(`<p>jpeg <img src="img/photo.jpg" alt="j"> heic <img src="img/quad.heic"> webp <img src="img/quad.webp" width="7"> png <img src="img/tile.png" width="10" height="0"> gif <img src="img/icon.gif" height="+3"></p>`+
		`<p>missing <img src="none.png" alt="gone"> outside <img src="../../go.mod" alt="up"> text <img src="index.html" alt="html"> again <img src="img/tile.png" alt="again"></p>`))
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
			// Go reads a bare <w:vMerge/> as a new merge (portdocx_test.go).
			cases[len(cases)-1].goData = portDocxGoInput(c.data)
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

// portPlainDefect reports whether a box tree has a table or an image: Go
// writes the cells of a table in plain text as Markdown, and the alt text
// of an image with its Markdown escapes. Rust writes plain text, so the
// plain text of such a document is not compared (rule plain-text).
func portPlainDefect(root *cssbox.Box) bool {
	if root == nil {
		return false
	}
	if root.Display == cssbox.DisplayTable || (root.Kind == cssbox.BoxReplaced && root.Replaced != nil && root.Replaced.Tag == "img") {
		return true
	}
	for _, c := range root.Children {
		if portPlainDefect(c) {
			return true
		}
	}
	return false
}

// portPPTXSkip names the rule by which a PPTX output is not compared. Go
// makes the runs of a table cell when it writes the slide, and the picture
// of an image in a cell is then never written (its media part is left with
// no reference); Rust writes the picture after the table (rule
// pptx-cell-image). When a later span takes slots of an earlier span, Go
// writes merge cells that overlap; Rust gives a span only to a cell that
// owns all its slots (rule pptx-overlap).
func portPPTXSkip(_ *Document, root *cssbox.Box) string {
	if portCellImage(root) {
		return "pptx-cell-image"
	}
	if portSpanOverlap(root) {
		return "pptx-overlap"
	}
	if portCellBlocks(root) {
		return "pptx-cell-blocks"
	}
	return ""
}

// portCellBlocks reports whether a table cell of a box tree has more than
// one block with inline content: Go writes the text of the cell as one
// paragraph with nothing between the blocks; Rust writes a paragraph for
// each block (rule pptx-cell-blocks).
func portCellBlocks(b *cssbox.Box) bool {
	if b == nil {
		return false
	}
	if b.Display == cssbox.DisplayTableCell {
		return portInlineBlocks(b) > 1 || portCellBlocks(&cssbox.Box{Children: b.Children})
	}
	for _, c := range b.Children {
		if portCellBlocks(c) {
			return true
		}
	}
	return false
}

func portInlineBlocks(b *cssbox.Box) int {
	if boxwalk.HasInlineContent(b) {
		return 1
	}
	n := 0
	for _, c := range b.Children {
		n += portInlineBlocks(c)
	}
	return n
}

// portSpanOverlap reports whether a table of a box tree has a cell that
// does not own each slot of its spans.
func portSpanOverlap(root *cssbox.Box) bool {
	if root == nil {
		return false
	}
	if root.Display == cssbox.DisplayTable {
		g := boxwalk.BuildOccupancyGrid(root)
		for idx, c := range g.Cells {
			for r := c.Row; r < c.Row+c.RowSpan && r < len(g.Slots); r++ {
				for col := c.Col; col < c.Col+c.ColSpan && col < g.Cols; col++ {
					if g.Slots[r][col] != idx {
						return true
					}
				}
			}
		}
	}
	for _, c := range root.Children {
		if portSpanOverlap(c) {
			return true
		}
	}
	return false
}

// portCellImage reports whether a table of a box tree has an image: Go
// writes a table cell with no ImageSrc hook, so a data: image in a cell
// stays inline with ImageDir (rule cell-image-export).
func portCellImage(root *cssbox.Box) bool {
	if root == nil {
		return false
	}
	if root.Display == cssbox.DisplayTable {
		return portPlainDefect(&cssbox.Box{Children: root.Children, Kind: cssbox.BoxBlock})
	}
	for _, c := range root.Children {
		if portCellImage(c) {
			return true
		}
	}
	return false
}

// portDocxWrite is Go WriteDOCX with the rule docx-data-uri: Go loads an
// image only through the resource loader of the document, so a data: image
// of a document with no loader (HTML opened from bytes) is its alt text. A
// data: URL needs no loader (Go WriteRTF and the layout load it with
// resource.LoadDataURL); Rust embeds it. For such a document the recorder
// gives Go a loader of data: URLs only, writes the log of a missing loader
// for the other images, and logs "rule docx-data-uri" (tests/write.rs
// counts the rule).
func portDocxWrite(d *Document, out *bytes.Buffer, opts DOCXOptions) error {
	rr, ok := d.r.(*reflowRenderer)
	if !ok || rr.loader != nil || !portHasDataImage(rr.root) {
		return d.WriteDOCX(context.Background(), out, opts)
	}
	rr.loader = portDataLoader{}
	defer func() { rr.loader = nil }()
	logf := opts.Logf
	opts.Logf = func(f string, a ...any) {
		m := fmt.Sprintf(f, a...)
		if src, ok := strings.CutPrefix(m, "docxwrite: fetching image "); ok && strings.HasSuffix(src, ": "+portNoLoader+"; keeping alt text") {
			m = "docxwrite: no resource loader to fetch image " + strings.TrimSuffix(src, ": "+portNoLoader+"; keeping alt text") + "; keeping alt text"
		}
		logf("%s", m)
	}
	logf("rule docx-data-uri")
	return d.WriteDOCX(context.Background(), out, opts)
}

const portNoLoader = "port: no loader"

// portDataLoader loads data: URLs only.
type portDataLoader struct{}

func (portDataLoader) Load(_ context.Context, ref string) ([]byte, string, error) {
	if !strings.HasPrefix(ref, "data:") {
		return nil, "", errors.New(portNoLoader)
	}
	return resource.LoadDataURL(ref)
}

func portHasDataImage(b *cssbox.Box) bool {
	if b == nil {
		return false
	}
	if rc := b.Replaced; rc != nil && rc.Tag == "img" && strings.HasPrefix(rc.Attrs["src"], "data:") {
		return true
	}
	for _, c := range b.Children {
		if portHasDataImage(c) {
			return true
		}
	}
	return false
}

// portImageFiles lists the files of an image directory: name, size and
// the start of the SHA-256.
func portImageFiles(dir string) string {
	var sb strings.Builder
	entries, _ := os.ReadDir(dir)
	for _, e := range entries {
		b, _ := os.ReadFile(filepath.Join(dir, e.Name()))
		sum := sha256.Sum256(b)
		fmt.Fprintf(&sb, "file %s %d %x\n", e.Name(), len(b), sum[:4])
	}
	return sb.String()
}

// portPict replaces the data of each RTF picture with "png WxH HASH" of
// its pixels (8-bit RGBA, not premultiplied) or "jpeg HASH" of its bytes:
// a transcoded PNG has the same pixels, not the same bytes, in Go and Rust.
func portPict(rtf []byte) []byte {
	s := string(rtf)
	var out strings.Builder
	for {
		i := strings.Index(s, `{\pict`)
		if i < 0 {
			out.WriteString(s)
			return []byte(out.String())
		}
		sp := i + strings.IndexByte(s[i:], ' ')
		end := sp + strings.IndexByte(s[sp:], '}')
		out.WriteString(s[:sp+1])
		data, err := hex.DecodeString(s[sp+1 : end])
		switch {
		case err != nil:
			out.WriteString("bad hex")
		case strings.Contains(s[i:sp], `\pngblip`):
			out.WriteString(portPNGPixels(data))
		default:
			sum := sha256.Sum256(data)
			fmt.Fprintf(&out, "jpeg %x", sum[:4])
		}
		s = s[end:]
	}
}

// portPNGPixels is "png WxH HASH" of the pixels of a PNG (8-bit RGBA, not
// premultiplied).
func portPNGPixels(data []byte) string {
	img, err := png.Decode(bytes.NewReader(data))
	if err != nil {
		return "bad png"
	}
	b := img.Bounds()
	pix := make([]byte, 0, b.Dx()*b.Dy()*4)
	for y := b.Min.Y; y < b.Max.Y; y++ {
		for x := b.Min.X; x < b.Max.X; x++ {
			c := color.NRGBAModel.Convert(img.At(x, y)).(color.NRGBA)
			pix = append(pix, c.R, c.G, c.B, c.A)
		}
	}
	sum := sha256.Sum256(pix)
	return fmt.Sprintf("png %dx%d %x", b.Dx(), b.Dy(), sum[:4])
}

// portDocxOut is the transcript of a written DOCX package: each part in
// order, the XML as text, a PNG as its pixels (a transcoded PNG has the same
// pixels, not the same bytes, in Go and Rust), other media as length and
// hash.
func portDocxOut(data []byte) string {
	if len(data) == 0 {
		return ""
	}
	parts, ok := portZipEntries(data)
	if !ok {
		return "bad zip"
	}
	var b strings.Builder
	// The EPUB mimetype entry is first and stored.
	if len(data) >= 38 && string(data[30:38]) == "mimetype" {
		fmt.Fprintf(&b, "first mimetype method %d\n", int(data[8])|int(data[9])<<8)
	}
	for _, p := range parts {
		switch {
		case strings.HasSuffix(p[0], ".xml") || strings.HasSuffix(p[0], ".rels") || strings.HasSuffix(p[0], ".xhtml") || strings.HasSuffix(p[0], ".opf") || p[0] == "mimetype":
			fmt.Fprintf(&b, "part %s\n%s\n", p[0], p[1])
		case strings.HasSuffix(p[0], ".png"):
			fmt.Fprintf(&b, "part %s %s\n", p[0], portPNGPixels([]byte(p[1])))
		default:
			sum := sha256.Sum256([]byte(p[1]))
			fmt.Fprintf(&b, "part %s %d %x\n", p[0], len(p[1]), sum[:4])
		}
	}
	return b.String()
}

// portWriters are the writers of the recording, by name. skip, when set,
// names the rule by which the output is not compared.
var portWriters = []struct {
	name  string
	write func(d *Document, out *bytes.Buffer, logf func(string, ...any)) error
	skip  func(d *Document, root *cssbox.Box) string
}{
	{"csv", func(d *Document, out *bytes.Buffer, logf func(string, ...any)) error {
		return d.WriteCSV(context.Background(), out, CSVOptions{Logf: logf})
	}, nil},
	{"tsv", func(d *Document, out *bytes.Buffer, logf func(string, ...any)) error {
		return d.WriteTSV(context.Background(), out, CSVOptions{Logf: logf})
	}, nil},
	{"md", func(d *Document, out *bytes.Buffer, logf func(string, ...any)) error {
		return d.WriteMarkdown(context.Background(), out, MarkdownOptions{Logf: logf})
	}, nil},
	{"md60", func(d *Document, out *bytes.Buffer, logf func(string, ...any)) error {
		return d.WriteMarkdown(context.Background(), out, MarkdownOptions{Logf: logf, MaxBytes: 60})
	}, nil},
	{"text", func(d *Document, out *bytes.Buffer, logf func(string, ...any)) error {
		return d.WriteText(context.Background(), out, MarkdownOptions{Logf: logf})
	}, func(_ *Document, root *cssbox.Box) string {
		if portPlainDefect(root) {
			return "plain-text"
		}
		return ""
	}},
	{"html", func(d *Document, out *bytes.Buffer, logf func(string, ...any)) error {
		return d.WriteHTML(context.Background(), out, HTMLWriteOptions{Logf: logf})
	}, nil},
	{"html-frag", func(d *Document, out *bytes.Buffer, logf func(string, ...any)) error {
		return d.WriteHTML(context.Background(), out, HTMLWriteOptions{Logf: logf, Fragment: true})
	}, nil},
	{"html-img", func(d *Document, out *bytes.Buffer, logf func(string, ...any)) error {
		dir, err := os.MkdirTemp("", "portimg")
		if err != nil {
			return err
		}
		defer os.RemoveAll(dir)
		err = d.WriteHTML(context.Background(), out, HTMLWriteOptions{Logf: logf, Fragment: true, ImageDir: dir, ImageRef: "pics"})
		out.WriteString(portImageFiles(dir))
		return err
	}, nil},
	{"rtf", func(d *Document, out *bytes.Buffer, logf func(string, ...any)) error {
		var b bytes.Buffer
		err := d.WriteRTF(context.Background(), &b, RTFOptions{Logf: logf})
		out.Write(portPict(b.Bytes()))
		return err
	}, nil},
	{"rtf-page", func(d *Document, out *bytes.Buffer, logf func(string, ...any)) error {
		var b bytes.Buffer
		err := d.WriteRTF(context.Background(), &b, RTFOptions{Logf: logf, PageWidthPt: 300.03, PageHeightPt: 500, MarginPt: -1})
		out.Write(portPict(b.Bytes()))
		return err
	}, nil},
	{"rtf-tiny", func(d *Document, out *bytes.Buffer, logf func(string, ...any)) error {
		var b bytes.Buffer
		err := d.WriteRTF(context.Background(), &b, RTFOptions{Logf: logf, PageWidthPt: 20.5, MarginPt: 10.03})
		out.Write(portPict(b.Bytes()))
		return err
	}, nil},
	{"docx", func(d *Document, out *bytes.Buffer, logf func(string, ...any)) error {
		var b bytes.Buffer
		err := portDocxWrite(d, &b, DOCXOptions{Logf: logf})
		out.WriteString(portDocxOut(b.Bytes()))
		return err
	}, nil},
	{"docx-page", func(d *Document, out *bytes.Buffer, logf func(string, ...any)) error {
		var b bytes.Buffer
		err := portDocxWrite(d, &b, DOCXOptions{Logf: logf, PageWidthPt: 300.03, PageHeightPt: 500, MarginPt: -1})
		out.WriteString(portDocxOut(b.Bytes()))
		return err
	}, nil},
	{"docx-tiny", func(d *Document, out *bytes.Buffer, logf func(string, ...any)) error {
		var b bytes.Buffer
		err := portDocxWrite(d, &b, DOCXOptions{Logf: logf, PageWidthPt: 20.5, PageHeightPt: -3, MarginPt: 10.03})
		out.WriteString(portDocxOut(b.Bytes()))
		return err
	}, nil},
	{"xlsx", func(d *Document, out *bytes.Buffer, logf func(string, ...any)) error {
		var b bytes.Buffer
		err := d.WriteXLSX(context.Background(), &b, XLSXOptions{Logf: logf})
		out.WriteString(portDocxOut(b.Bytes()))
		return err
	}, nil},
	{"pptx", func(d *Document, out *bytes.Buffer, logf func(string, ...any)) error {
		var b bytes.Buffer
		err := d.WritePPTX(context.Background(), &b, PPTXOptions{Logf: logf})
		out.WriteString(portDocxOut(b.Bytes()))
		return err
	}, portPPTXSkip},
	{"pptx-size", func(d *Document, out *bytes.Buffer, logf func(string, ...any)) error {
		var b bytes.Buffer
		err := d.WritePPTX(context.Background(), &b, PPTXOptions{Logf: logf, SlideWidthPt: 300.03, SlideHeightPt: 60.5})
		out.WriteString(portDocxOut(b.Bytes()))
		return err
	}, portPPTXSkip},
	{"pptx-half", func(d *Document, out *bytes.Buffer, logf func(string, ...any)) error {
		var b bytes.Buffer
		err := d.WritePPTX(context.Background(), &b, PPTXOptions{Logf: logf, SlideWidthPt: 0, SlideHeightPt: 300})
		out.WriteString(portDocxOut(b.Bytes()))
		return err
	}, portPPTXSkip},
	{"pptx-flat", func(d *Document, out *bytes.Buffer, logf func(string, ...any)) error {
		var b bytes.Buffer
		err := d.WritePPTX(context.Background(), &b, PPTXOptions{Logf: logf, SlideWidthPt: 300, SlideHeightPt: 0})
		out.WriteString(portDocxOut(b.Bytes()))
		return err
	}, portPPTXSkip},
	{"epub", func(d *Document, out *bytes.Buffer, logf func(string, ...any)) error {
		var b bytes.Buffer
		err := d.WriteEPUB(context.Background(), &b, EPUBOptions{Logf: logf})
		out.WriteString(portDocxOut(b.Bytes()))
		return err
	}, nil},
	{"epub-title", func(d *Document, out *bytes.Buffer, logf func(string, ...any)) error {
		var b bytes.Buffer
		err := d.WriteEPUB(context.Background(), &b, EPUBOptions{Logf: logf, Title: `T & "x" <y>`})
		out.WriteString(portDocxOut(b.Bytes()))
		return err
	}, nil},
	{"md-img", func(d *Document, out *bytes.Buffer, logf func(string, ...any)) error {
		dir, err := os.MkdirTemp("", "portimg")
		if err != nil {
			return err
		}
		defer os.RemoveAll(dir)
		err = d.WriteMarkdown(context.Background(), out, MarkdownOptions{Logf: logf, ImageDir: dir, ImageRef: "imgs/"})
		out.WriteString(portImageFiles(dir))
		return err
	}, func(_ *Document, root *cssbox.Box) string {
		if portCellImage(root) {
			return "cell-image-export"
		}
		return ""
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
		if dir, ok := strings.CutPrefix(c.name, "dir/"); ok {
			opts = append(opts, WithResourceLoader(resource.DirLoader{Base: filepath.Join("../../testdata", filepath.Dir(dir))}))
		}
		if strings.HasPrefix(c.name, "fixed/") {
			bytesOut([]byte("fixed\n"))
			continue
		}
		in := c.data
		if c.goData != nil {
			in = c.goData
		}
		doc, err := OpenBytesAs(c.format, in, opts...)
		if err != nil {
			fmt.Fprintf(&tr, "open: %v\n", err)
		} else {
			opened++
			root, _ := structureRoot(doc, "")
			for _, wr := range portWriters {
				if wr.skip != nil {
					if rule := wr.skip(doc, root); rule != "" {
						fmt.Fprintf(&tr, "%s skipped %s\n", wr.name, rule)
						continue
					}
				}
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
