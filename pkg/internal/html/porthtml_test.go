package html

// Differential cases for the Rust port of this package (rust/crates/html).
//
// TestRecordHTML parses a corpus (the showcase document, each string literal
// of the tests that has a tag, and documents with deep nesting) and writes
// the DOM that Parse gives: each element with its attributes, its sibling
// positions and the markup of an inline <svg>, each text node, the parsed
// <style> sheets and the <link> references. It also writes the user-agent
// stylesheet source. It is port scaffolding and runs only when
// OMNIDOC_RECORD_DIR is set:
//
//	OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/internal/html -run TestRecordHTML

import (
	"bufio"
	"encoding/binary"
	"errors"
	"os"
	"path/filepath"
	"sort"
	"strings"
	"testing"
)

func TestRecordHTML(t *testing.T) {
	dir := os.Getenv("OMNIDOC_RECORD_DIR")
	if dir == "" {
		t.Skip("set OMNIDOC_RECORD_DIR to record HTML cases for the Rust port")
	}
	if err := os.WriteFile(filepath.Join(dir, "ua.css"), []byte(uaSource), 0o644); err != nil {
		t.Fatal(err)
	}
	out, err := os.Create(filepath.Join(dir, "html-cases.bin"))
	if err != nil {
		t.Fatal(err)
	}
	defer out.Close()
	w := bufio.NewWriterSize(out, 1<<20)
	put := func(v any) { _ = binary.Write(w, binary.LittleEndian, v) }
	str := func(s string) {
		put(uint32(len(s)))
		_, _ = w.WriteString(s)
	}
	_, _ = w.WriteString("OHTV1\x00")

	root := filepath.Join("..", "..", "..")
	showcase, err := os.ReadFile(filepath.Join(root, "testdata", "htmldoc", "index.html"))
	if err != nil {
		t.Fatal(err)
	}
	docs := []string{string(showcase)}
	for _, l := range portLiterals(t,
		filepath.Join(root, "pkg", "internal", "css"),
		filepath.Join(root, "pkg", "internal", "layout", "css"),
		filepath.Join(root, "pkg", "internal", "svg"),
		filepath.Join(root, "pkg", "omnidoc"),
		".") {
		if strings.Contains(l, "<") {
			docs = append(docs, l)
		}
	}
	// Nesting near the limit, with the tags that the limit does not count.
	for _, n := range []int{509, 510, 511, 512, 600} {
		docs = append(docs,
			strings.Repeat("<div>", n)+"x"+strings.Repeat("</div>", n),
			strings.Repeat("<p>", n)+"x",
			strings.Repeat("<br><img><span/>", n)+"x",
			strings.Repeat("<b><i>", n/2)+"x",
			"<script>"+strings.Repeat("<div>", n)+"</script><style>"+strings.Repeat("<p>", n)+"</style>y",
			"<!--"+strings.Repeat("<div>", n)+"-->z",
			strings.Repeat("<div></div>", n),
			strings.Repeat("<ul><li>", n/2)+"x",
		)
	}

	put(uint32(len(docs)))
	elements, failed := 0, 0
	for _, src := range docs {
		str(src)
		doc, err := Parse([]byte(src))
		switch {
		case err == nil:
			put(uint8(0))
		case errors.Is(err, ErrTooDeeplyNested):
			put(uint8(1))
		default:
			put(uint8(2))
		}
		if err != nil {
			failed++
			continue
		}
		var walk func(e *Element)
		walk = func(e *Element) {
			elements++
			str(e.tag)
			keys := make([]string, 0, len(e.attrs))
			for k := range e.attrs {
				keys = append(keys, k)
			}
			sort.Strings(keys)
			put(uint32(len(keys)))
			for _, k := range keys {
				str(k)
				str(e.attrs[k])
			}
			str(e.id)
			put(uint32(len(e.classes)))
			for _, c := range e.classes {
				str(c)
			}
			a, b, c, d := e.SiblingIndex()
			put([4]int32{int32(a), int32(b), int32(c), int32(d)})
			foreign, isForeign := e.ForeignSource()
			put(isForeign)
			str(foreign)
			put(uint32(len(e.children)))
			for _, child := range e.children {
				switch n := child.(type) {
				case *Element:
					put(uint8(1))
					walk(n)
				case *Text:
					put(uint8(2))
					str(n.Data)
				}
			}
		}
		walk(doc.Root)
		put(uint32(len(doc.StyleSheets)))
		for _, sheet := range doc.StyleSheets {
			str(portDumpOf(sheet))
		}
		put(uint32(len(doc.LinkRefs)))
		for _, ref := range doc.LinkRefs {
			str(ref)
		}
	}
	if err := w.Flush(); err != nil {
		t.Fatal(err)
	}
	t.Logf("recorded %d documents (%d do not parse), %d elements", len(docs), failed, elements)
}
