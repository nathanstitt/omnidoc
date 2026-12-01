package css

// Differential cases for the Rust port of box generation
// (rust/crates/layout-css): the box tree of the showcase document and of
// each string literal of the tests of this package that has a tag. It runs
// only when OMNIDOC_RECORD_DIR is set:
//
//	OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/internal/layout/css -run TestRecordBoxTrees

import (
	"bufio"
	"context"
	"encoding/binary"
	"fmt"
	"go/ast"
	"go/parser"
	"go/token"
	"os"
	"path/filepath"
	"reflect"
	"sort"
	"strconv"
	"strings"
	"testing"
	"unsafe"

	"github.com/nathanstitt/omnidoc/pkg/internal/html"
	"github.com/nathanstitt/omnidoc/pkg/internal/layout/cssbox"
	"github.com/nathanstitt/omnidoc/pkg/resource"
)

// portDump writes a value in the form of the CSS recorder
// (pkg/internal/html/portcss_test.go), which the Rust port writes too.
func portDump(b *strings.Builder, v reflect.Value) {
	switch v.Kind() {
	case reflect.Struct:
		b.WriteByte('{')
		for i := 0; i < v.NumField(); i++ {
			b.WriteString(v.Type().Field(i).Name)
			b.WriteByte(':')
			portDump(b, v.Field(i))
			b.WriteByte(';')
		}
		b.WriteByte('}')
	case reflect.String:
		portDumpString(b, v.String())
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
			portDump(b, v.Index(i))
			b.WriteByte(',')
		}
		b.WriteByte(']')
	case reflect.Pointer:
		if v.IsNil() {
			b.WriteString("nil")
			return
		}
		b.WriteByte('&')
		portDump(b, v.Elem())
	case reflect.Map:
		keys := v.MapKeys()
		sort.Slice(keys, func(i, j int) bool { return keys[i].String() < keys[j].String() })
		fmt.Fprintf(b, "map[%d:", len(keys))
		for _, k := range keys {
			portDumpString(b, k.String())
			b.WriteByte('=')
			portDump(b, v.MapIndex(k))
			b.WriteByte(',')
		}
		b.WriteByte(']')
	default:
		panic("portDump: kind " + v.Kind().String())
	}
}

func portDumpString(b *strings.Builder, s string) {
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

// portHTMLLiterals collects each string literal with a tag from the tests of
// this package.
func portHTMLLiterals(t *testing.T) []string {
	seen := map[string]bool{}
	var out []string
	files, _ := filepath.Glob("*_test.go")
	sort.Strings(files)
	for _, file := range files {
		if strings.HasPrefix(file, "port") {
			continue
		}
		f, err := parser.ParseFile(token.NewFileSet(), file, nil, 0)
		if err != nil {
			t.Fatal(err)
		}
		ast.Inspect(f, func(n ast.Node) bool {
			if lit, ok := n.(*ast.BasicLit); ok && lit.Kind == token.STRING {
				s, err := strconv.Unquote(lit.Value)
				if err == nil && len(s) <= 20000 && !seen[s] && strings.Contains(s, "<") && strings.Contains(s, ">") {
					seen[s] = true
					out = append(out, s)
				}
			}
			return true
		})
	}
	return out
}

type portBoxWriter struct {
	w       *bufio.Writer
	dumps   map[string]uint32
	boxes   int
	hostTag func(b *cssbox.Box) string
}

func (p *portBoxWriter) put(v any) { _ = binary.Write(p.w, binary.LittleEndian, v) }

func (p *portBoxWriter) str(s string) {
	p.put(uint32(len(s)))
	_, _ = p.w.WriteString(s)
}

// dump writes a value by reflection; each distinct dump is written one time.
func (p *portBoxWriter) dump(v any) {
	var sb strings.Builder
	portDump(&sb, reflect.ValueOf(v))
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

func (p *portBoxWriter) box(b *cssbox.Box) {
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
		host := ""
		if r.HostParent != nil {
			host = r.HostParent.Tag()
		}
		p.str(host)
	}
	p.put(uint32(len(b.Children)))
	for _, c := range b.Children {
		p.box(c)
	}
}

func TestRecordBoxTrees(t *testing.T) {
	dir := os.Getenv("OMNIDOC_RECORD_DIR")
	if dir == "" {
		t.Skip("set OMNIDOC_RECORD_DIR to record box trees for the Rust port")
	}
	out, err := os.Create(filepath.Join(dir, "boxtree-cases.bin"))
	if err != nil {
		t.Fatal(err)
	}
	defer out.Close()
	p := &portBoxWriter{w: bufio.NewWriterSize(out, 1<<20), dumps: map[string]uint32{}}
	_, _ = p.w.WriteString("OBXV1\x00")

	showcaseDir := filepath.Join("..", "..", "..", "..", "testdata", "htmldoc")
	showcase, err := os.ReadFile(filepath.Join(showcaseDir, "index.html"))
	if err != nil {
		t.Fatal(err)
	}
	docs := append([]string{string(showcase)}, portHTMLLiterals(t)...)
	p.put(uint32(len(docs)))
	for i, src := range docs {
		p.str(src)
		// The showcase has linked stylesheets; they are read from its
		// directory. The other documents have no loader.
		var loader resource.ResourceLoader
		if i == 0 {
			loader = resource.DirLoader{Base: showcaseDir}
		}
		p.put(i == 0)
		doc, err := html.Parse([]byte(src))
		p.put(err == nil)
		if err != nil {
			continue
		}
		for _, media := range []string{"screen", "print"} {
			m := mediaScreenOrPrint(media)
			logs := 0
			root, faces, pages, running, err := BuildWithFontsPagesRunningMedia(context.Background(), doc, loader, m, func(string, ...any) { logs++ })
			if err != nil {
				t.Fatalf("document %d: %v", i, err)
			}
			p.box(root)
			names := make([]string, 0, len(running))
			for name := range running {
				names = append(names, name)
			}
			sort.Strings(names)
			p.put(uint32(len(names)))
			for _, name := range names {
				p.str(name)
				p.box(running[name])
			}
			p.dump(faces)
			p.dump(pages.Pages)
			p.put(uint32(logs))
			p.put(uint32(len(doc.AuthorSheets)))
		}
	}
	if err := p.w.Flush(); err != nil {
		t.Fatal(err)
	}
	t.Logf("recorded %d documents, %d boxes, %d distinct dumps", len(docs), p.boxes, len(p.dumps))
}
