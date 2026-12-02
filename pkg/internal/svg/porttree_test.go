package svg

// Differential cases for the Rust port (rust/crates/svg): the element tree
// and the document index of the resvg test files, of edge cases, and of
// damaged variants.
//
//	OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/internal/svg -run TestRecordTrees

import (
	"bufio"
	"encoding/binary"
	"errors"
	"fmt"
	"io/fs"
	"os"
	"path/filepath"
	"sort"
	"strings"
	"testing"
)

// portEsc makes a string one line.
func portEsc(s string) string {
	return strings.NewReplacer("\\", "\\\\", "\n", "\\n", "\r", "\\r").Replace(s)
}

// portTreeDump is the text form of a tree and its index. The Rust test
// makes the same text.
func portTreeDump(root *element) string {
	var b strings.Builder
	num := map[*element]int{}
	var order []*element
	var number func(el *element)
	number = func(el *element) {
		num[el] = len(order)
		order = append(order, el)
		for _, k := range el.kids {
			number(k)
		}
	}
	number(root)

	for _, el := range order {
		parent := -1
		if el.parent != nil {
			parent = num[el.parent]
		}
		fmt.Fprintf(&b, "E %s|%s|%d\n", el.space, el.local, parent)
		keys := make([]string, 0, len(el.attrs))
		for k := range el.attrs {
			keys = append(keys, k)
		}
		sort.Strings(keys)
		for _, k := range keys {
			fmt.Fprintf(&b, "A %s=%s\n", portEsc(k), portEsc(el.attrs[k]))
		}
		fmt.Fprintf(&b, "I %s\n", portEsc(el.id))
		fmt.Fprintf(&b, "C %s\n", portEsc(strings.Join(el.classes, ",")))
		fmt.Fprintf(&b, "T %s\n", portEsc(el.text))
		for _, c := range el.content {
			if c.el != nil {
				fmt.Fprintf(&b, "K e%d\n", num[c.el])
			} else {
				fmt.Fprintf(&b, "K t%s\n", portEsc(c.text))
			}
		}
	}

	var warns []string
	idx := buildIndex(root, func(key, _ string) { warns = append(warns, key) })
	table := func(tag string, m map[string]*element) {
		keys := make([]string, 0, len(m))
		for k := range m {
			keys = append(keys, k)
		}
		sort.Strings(keys)
		for _, k := range keys {
			fmt.Fprintf(&b, "%s %s %d\n", tag, portEsc(k), num[m[k]])
		}
	}
	table("ID", idx.ids)
	table("DEF", idx.defs)
	for _, sheet := range idx.sheets {
		decls := 0
		for _, r := range sheet.Rules {
			decls += len(r.Declarations)
		}
		fmt.Fprintf(&b, "S %d %d %d\n", len(sheet.Rules), decls, len(sheet.Unsupported))
	}
	for _, w := range warns {
		fmt.Fprintf(&b, "W %s\n", portEsc(w))
	}
	return b.String()
}

type portTreeWriter struct {
	w     *bufio.Writer
	cases int
}

func (p *portTreeWriter) str(s string) {
	_ = binary.Write(p.w, binary.LittleEndian, uint32(len(s)))
	_, _ = p.w.WriteString(s)
}

// add records one document. group: 0 the document is XML, 1 it is damaged.
// With embed false the Rust test reads the source from the repository.
func (p *portTreeWriter) add(group uint8, name string, src []byte, embed bool) {
	p.cases++
	logs := 0
	root, err := parseXML(src, func(string, ...any) { logs++ })
	status, dump := uint8(0), ""
	switch {
	case errors.Is(err, errNotSVG):
		status = 1
	case err != nil:
		status = 2
	default:
		dump = portTreeDump(root)
	}
	_ = p.w.WriteByte(group)
	p.str(name)
	if embed {
		_ = p.w.WriteByte(1)
		p.str(string(src))
	} else {
		_ = p.w.WriteByte(0)
	}
	_ = p.w.WriteByte(status)
	_ = binary.Write(p.w, binary.LittleEndian, uint32(logs))
	p.str(dump)
}

const portNS = `xmlns="http://www.w3.org/2000/svg"`

// portTreeEdges are documents that are XML (or that the two readers read in
// the same way) and that use each rule of xml.go and index.go.
func portTreeEdges() map[string]string {
	deep := func(n int) string {
		return "<svg " + portNS + ">" + strings.Repeat("<g>", n) + "<a/>" +
			strings.Repeat("</g>", n) + "<rect/></svg>"
	}
	return map[string]string{
		"empty":            ``,
		"space-only":       " \n ",
		"comment-only":     `<!-- x -->`,
		"root-html":        `<html><body/></html>`,
		"root-no-ns":       `<svg><rect/></svg>`,
		"root-other-ns":    `<svg xmlns="urn:x"/>`,
		"root-g":           `<g ` + portNS + `/>`,
		"root-prefix":      `<s:svg xmlns:s="http://www.w3.org/2000/svg"><s:rect s:fill="red" fill="blue" s:id="a"/><rect/></s:svg>`,
		"root-undeclared":  `<s:svg><rect/></s:svg>`,
		"decl-doctype":     `<?xml version="1.0" encoding="UTF-8"?>` + "\n" + `<!DOCTYPE svg PUBLIC "-//W3C//DTD SVG 1.1//EN" "http://www.w3.org/Graphics/SVG/1.1/DTD/svg11.dtd">` + "\n<svg " + portNS + `><rect/></svg>` + "\n",
		"pi-in-body":       `<svg ` + portNS + `><?php x ?><rect/>a<?b?>b</svg>`,
		"text-order":       `<svg ` + portNS + `><text>A<tspan>B</tspan>C<!-- x -->D<![CDATA[E<&]]>F</text></svg>`,
		"text-entities":    `<svg ` + portNS + `><text>a&amp;b&lt;c&gt;d&quot;e&apos;f&#65;&#x42;&nbsp;&copy;&eacute;</text></svg>`,
		"text-unknown-ent": `<svg ` + portNS + `><text>a&unknown;b</text></svg>`,
		"text-crlf":        "<svg " + portNS + "><text>a\r\nb\rc\n d</text></svg>",
		"text-space":       "<svg " + portNS + ">  <g>\n\t<rect/>  </g>  </svg>",
		"attr-entities":    `<svg ` + portNS + ` a="1&amp;2&lt;3&#65;&#x42;&nbsp;" b='q"q' c="q'q"/>`,
		"attr-space":       "<svg " + portNS + " d=\"M 1 2\n\tL 3 4\r\nZ\"  class=\" a\tb\n c \" id = \"r\"/>",
		"attr-xlink":       `<svg ` + portNS + ` xmlns:xlink="http://www.w3.org/1999/xlink"><use xlink:href="#a"/><use href="#b" xlink:href="#c"/><use xlink:href="#c" href="#b"/><use xlink:title="t" xlink:href=""/></svg>`,
		"attr-xlink-undef": `<svg ` + portNS + `><use xlink:href="#a"/></svg>`,
		"attr-xml-space":   `<svg ` + portNS + ` xml:space="preserve" xml:lang="en" space="x"><text xml:space="default"> a </text></svg>`,
		"attr-foreign":     `<svg ` + portNS + ` xmlns:o="urn:o" o:fill="red" o:id="x" xmlns:s="http://www.w3.org/2000/svg" s:stroke="blue"/>`,
		"attr-xmlns":       `<svg ` + portNS + ` xmlns:a="urn:a"><g xmlns="urn:b"><rect/><a:x/></g><g xmlns=""><rect/></g></svg>`,
		"class-empty":      `<svg ` + portNS + ` class="   "><g class=""/><g class="a"/><g class="a a b"/></svg>`,
		"id-dup":           `<svg ` + portNS + ` id="r"><rect id="a"/><defs id="d"><rect id="a"/><g><rect id="b"/></g><defs><g id="c"/></defs></defs><rect id="b"/><rect id=""/></svg>`,
		"id-foreign":       `<svg ` + portNS + `><x:g xmlns:x="urn:x" id="f"><rect id="g" xmlns="http://www.w3.org/2000/svg"/></x:g><x:defs xmlns:x="urn:x"><g id="h"/></x:defs></svg>`,
		"style-types":      `<svg ` + portNS + `><style>rect{fill:red}</style><style type="text/css">a{b:c}d{e:f;g:h}</style><style type=" Text/CSS ; charset=utf-8">a{b:c}</style><style type="text/nonsense">a{b:c}</style><style type="">a{b:c}</style><style>   </style><style/></svg>`,
		"style-import":     `<svg ` + portNS + `><style>@IMPORT url(a.css); circle{fill:red}</style><style>/* @import */</style></svg>`,
		"style-cdata":      `<svg ` + portNS + `><defs><style><![CDATA[ .a > b { fill: red } c:hover { x: y } ]]></style></defs></svg>`,
		"style-foreign":    `<svg ` + portNS + `><x:style xmlns:x="urn:x">a{b:c}</x:style><style>a{b:c}<g/>d{e:f}</style></svg>`,
		"style-selectors":  `<svg ` + portNS + `><style>a:has(b){c:d} e::before{f:g} h{i:j}</style></svg>`,
		"deep-1023":        deep(1022),
		"deep-1024":        deep(1023),
		"deep-1025":        deep(1024),
		"deep-5000":        deep(5000),
		"bom":              "\xef\xbb\xbf<svg " + portNS + "><rect/></svg>",
		"unicode":          `<svg ` + portNS + ` id="é" class="α β"><text>日本語 😀</text></svg>`,
		"self-closed-root": `<svg ` + portNS + `/>`,
		"after-root-space": `<svg ` + portNS + `><rect/></svg>` + "\n<!-- end -->\n",
	}
}

// portTreeDamaged are documents that are not XML. The two readers do not
// stop at the same place in each of them, so the Rust test compares the
// result class and counts the equal trees.
func portTreeDamaged() map[string]string {
	return map[string]string{
		"open-root":         `<svg`,
		"open-root-attr":    `<svg ` + portNS,
		"truncated":         `<svg ` + portNS + `><g><rect/></g><circle`,
		"truncated-open":    `<svg ` + portNS + `><g><rect/>`,
		"truncated-text":    `<svg ` + portNS + `><text>abc`,
		"wrong-end":         `<svg ` + portNS + `><g><rect/></h><circle/></svg>`,
		"extra-end":         `<svg ` + portNS + `><g/></g></svg><rect/>`,
		"two-roots":         `<svg ` + portNS + `><a/></svg><svg ` + portNS + `><b/></svg>`,
		"text-after-root":   `<svg ` + portNS + `/>trailing`,
		"unquoted-attr":     `<svg ` + portNS + `><rect width=10 height="5"/><circle/></svg>`,
		"no-value-attr":     `<svg ` + portNS + `><rect hidden/><circle/></svg>`,
		"dup-attr":          `<svg ` + portNS + `><rect x="1" x="2"/></svg>`,
		"lt-in-attr":        `<svg ` + portNS + `><rect x="a<b"/><circle/></svg>`,
		"dangling-amp":      `<svg ` + portNS + ` a="x & y"><text>a & b &; &#; &#xZZ;</text></svg>`,
		"bad-utf8-in-body":  "<svg " + portNS + "><g/>\xff<rect/></svg>",
		"bad-utf8-at-start": "\xff\xfe<svg " + portNS + "/>",
		"latin1-decl":       `<?xml version="1.0" encoding="ISO-8859-1"?><svg ` + portNS + `><rect/></svg>`,
		"comment-dashes":    `<svg ` + portNS + `><!-- a -- b --><rect/></svg>`,
		"open-comment":      `<svg ` + portNS + `><rect/><!-- a`,
		"open-cdata":        `<svg ` + portNS + `><rect/><![CDATA[ a`,
		"garbage":           "\x00\x01\x02 not xml",
		"entity-decl":       `<!DOCTYPE svg [<!ENTITY e "v">]><svg ` + portNS + `><text>&e;</text></svg>`,
	}
}

func TestRecordTrees(t *testing.T) {
	dir := os.Getenv("OMNIDOC_RECORD_DIR")
	if dir == "" {
		t.Skip("set OMNIDOC_RECORD_DIR to record the element trees")
	}
	sorted := func(m map[string]string) []string {
		keys := make([]string, 0, len(m))
		for k := range m {
			keys = append(keys, k)
		}
		sort.Strings(keys)
		return keys
	}

	// The small file: the Rust crate has a copy, so its test needs no Go
	// toolchain.
	write := func(name string, fill func(p *portTreeWriter)) {
		f, err := os.Create(filepath.Join(dir, name))
		if err != nil {
			t.Fatal(err)
		}
		p := &portTreeWriter{w: bufio.NewWriter(f)}
		fill(p)
		if err := p.w.Flush(); err != nil {
			t.Fatal(err)
		}
		if err := f.Close(); err != nil {
			t.Fatal(err)
		}
		t.Logf("%s: %d cases", name, p.cases)
	}
	write("svg-tree-cases.bin", func(p *portTreeWriter) {
		edges := portTreeEdges()
		for _, k := range sorted(edges) {
			p.add(0, "edge/"+k, []byte(edges[k]), true)
		}
		damaged := portTreeDamaged()
		for _, k := range sorted(damaged) {
			p.add(1, "damaged/"+k, []byte(damaged[k]), true)
		}
	})

	// The large file: the resvg files, and damaged variants of each tenth.
	root := filepath.Join("..", "..", "..", "testdata", "svg", "resvg")
	var files []string
	_ = filepath.WalkDir(root, func(path string, d fs.DirEntry, err error) error {
		if err == nil && !d.IsDir() && strings.HasSuffix(path, ".svg") {
			files = append(files, path)
		}
		return nil
	})
	sort.Strings(files)
	if len(files) == 0 {
		t.Fatal("no resvg files")
	}
	write("svg-trees.bin", func(p *portTreeWriter) {
		seed := uint32(1)
		next := func(n int) int {
			seed = seed*1664525 + 1013904223
			return int(seed>>8) % n
		}
		for i, path := range files {
			src, err := os.ReadFile(path)
			if err != nil {
				t.Fatal(err)
			}
			rel, _ := filepath.Rel(root, path)
			rel = filepath.ToSlash(rel)
			p.add(0, rel, src, false)
			if i%10 != 0 || len(src) < 8 {
				continue
			}
			for v := 0; v < 3; v++ {
				cut := src[:1+next(len(src)-1)]
				p.add(1, fmt.Sprintf("%s#cut%d", rel, v), cut, true)
				flip := append([]byte(nil), src...)
				flip[next(len(flip))] = "<>&\"'/ \xff="[next(9)]
				p.add(1, fmt.Sprintf("%s#flip%d", rel, v), flip, true)
			}
		}
	})
}
