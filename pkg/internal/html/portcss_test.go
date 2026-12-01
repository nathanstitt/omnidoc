package html

// Differential cases for the Rust port of pkg/internal/css (rust/crates/css).
//
// TestRecordCSS writes what the Go CSS engine gives for a corpus: each string
// literal of the CSS, layout and HTML tests, the user-agent stylesheet, and the
// showcase document. It is in this package because the corpus needs the HTML
// parser and the user-agent stylesheet, and the css package cannot import
// them. Values are dumped by reflection, so that unexported fields are in the
// dump. It is port scaffolding and runs only when OMNIDOC_RECORD_DIR is set:
//
//	OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/internal/html -run TestRecordCSS

import (
	"bufio"
	"encoding/binary"
	"fmt"
	"go/ast"
	"go/parser"
	"go/token"
	"os"
	"path/filepath"
	"reflect"
	"regexp"
	"sort"
	"strconv"
	"strings"
	"testing"

	"github.com/nathanstitt/omnidoc/pkg/internal/css"
)

// portDump writes a value in a form that the Rust port writes too: structs as
// {Name:value;}, strings with each unusual byte as \xNN, floats as their bits,
// slices as [n:v,v,], pointers as nil or &v, maps with sorted keys.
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
		fmt.Fprintf(b, "f%016x", mathFloat64bits(v.Float()))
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

func mathFloat64bits(f float64) uint64 {
	return *(*uint64)(reflect.ValueOf(&f).UnsafePointer())
}

func portDumpOf(v any) string {
	var b strings.Builder
	portDump(&b, reflect.ValueOf(v))
	return b.String()
}

// portNode is a DOM element for the cascade with no HTML parser behind it.
type portNode struct {
	tag     string
	attrs   map[string]string
	parent  *portNode
	sibling [4]int
}

func (n *portNode) Tag() string { return n.tag }
func (n *portNode) ID() string  { return n.attrs["id"] }
func (n *portNode) Classes() []string {
	return strings.Fields(n.attrs["class"])
}
func (n *portNode) Parent() css.Node {
	if n.parent == nil {
		return nil
	}
	return n.parent
}
func (n *portNode) Attr(k string) (string, bool) { v, ok := n.attrs[k]; return v, ok }
func (n *portNode) SiblingIndex() (int, int, int, int) {
	return n.sibling[0], n.sibling[1], n.sibling[2], n.sibling[3]
}

// portProperties are the properties that the cascade reads.
var portProperties = strings.Fields(`display color background-color background-image filter
background-repeat background-position background-size background-origin background-clip
background-attachment box-shadow background font font-family font-size font-weight font-style
line-height text-align text-indent text-decoration text-decoration-line text-transform transform
white-space overflow-wrap word-wrap word-break letter-spacing word-spacing list-style-type
list-style-position list-style counter-reset counter-increment counter-set content margin-top
margin-right margin-bottom margin-left margin padding-top padding-right padding-bottom
padding-left padding width height min-width max-width min-height max-height box-sizing
object-fit object-position overflow text-overflow -webkit-line-clamp line-clamp
-webkit-box-orient overflow-x overflow-y break-before page-break-before break-after
page-break-after break-inside page-break-inside page string-set widows orphans border-collapse
border-spacing table-layout vertical-align caption-side empty-cells direction writing-mode
text-orientation unicode-bidi float clear position top right bottom left z-index
border-top-width border-right-width border-bottom-width border-left-width border-top-color
border-right-color border-bottom-color border-left-color border-top-style border-right-style
border-bottom-style border-left-style border-width border-style border-color border border-top
border-right border-bottom border-left border-radius border-top-left-radius
border-top-right-radius border-bottom-right-radius border-bottom-left-radius flex-direction
flex-wrap flex-flow justify-content align-items align-self column-gap row-gap flex-grow
flex-shrink flex-basis order flex gap grid-template-columns grid-template-rows
grid-template-areas grid-auto-columns grid-auto-rows grid-auto-flow grid-column grid-row
grid-area justify-items justify-self align-content place-items place-content place-self
grid-template grid --custom not-a-property`)

// portLiterals collects each string literal of the test files in dirs.
func portLiterals(t *testing.T, dirs ...string) []string {
	seen := map[string]bool{}
	var out []string
	add := func(s string) {
		if len(s) > 4000 || seen[s] || !strings.ContainsAny(s, "abcdefghijklmnopqrstuvwxyz0123456789#") {
			return
		}
		seen[s] = true
		out = append(out, s)
	}
	for _, dir := range dirs {
		files, _ := filepath.Glob(filepath.Join(dir, "*_test.go"))
		sort.Strings(files)
		for _, file := range files {
			if strings.HasPrefix(filepath.Base(file), "port") {
				continue
			}
			f, err := parser.ParseFile(token.NewFileSet(), file, nil, 0)
			if err != nil {
				t.Fatal(err)
			}
			ast.Inspect(f, func(n ast.Node) bool {
				if lit, ok := n.(*ast.BasicLit); ok && lit.Kind == token.STRING {
					if s, err := strconv.Unquote(lit.Value); err == nil {
						add(s)
					}
				}
				return true
			})
		}
	}
	return out
}

func TestRecordCSS(t *testing.T) {
	dir := os.Getenv("OMNIDOC_RECORD_DIR")
	if dir == "" {
		t.Skip("set OMNIDOC_RECORD_DIR to record CSS cases for the Rust port")
	}
	out, err := os.Create(filepath.Join(dir, "css-cases.bin"))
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
	// Dumps repeat: each distinct dump is written one time, then its index.
	dumpIndex := map[string]uint32{}
	dump := func(v any) {
		s := portDumpOf(v)
		i, ok := dumpIndex[s]
		if !ok {
			i = uint32(len(dumpIndex))
			dumpIndex[s] = i
			put(uint32(0xFFFFFFFF))
			str(s)
			return
		}
		put(i)
	}
	_, _ = w.WriteString("OCSV1\x00")

	root := filepath.Join("..", "..", "..")
	literals := portLiterals(t,
		filepath.Join(root, "pkg", "internal", "css"),
		filepath.Join(root, "pkg", "internal", "layout", "css"),
		".")
	showcase, err := os.ReadFile(filepath.Join(root, "testdata", "htmldoc", "index.html"))
	if err != nil {
		t.Fatal(err)
	}
	var cssFiles []string
	for _, name := range []string{"reset.css", "main.css"} {
		data, err := os.ReadFile(filepath.Join(root, "testdata", "htmldoc", "css", name))
		if err != nil {
			t.Fatal(err)
		}
		cssFiles = append(cssFiles, string(data))
	}

	// A: stylesheets.
	sheets := append([]string{uaSource}, cssFiles...)
	for _, l := range literals {
		if strings.ContainsAny(l, "{@") {
			sheets = append(sheets, l)
		}
	}
	put(uint32(len(sheets)))
	for _, src := range sheets {
		str(src)
		sheet := css.Parse(src)
		dump(sheet)
		dump(sheet.RulesForMedia(css.MediaPrint))
		// The @page rules that apply to pages 0 to 2, with and with no name.
		names := []string{""}
		for _, p := range sheet.Pages {
			if p.Name != "" {
				names = append(names, p.Name)
			}
		}
		put(uint32(len(names)))
		for _, name := range names {
			str(name)
			for i := 0; i < 3; i++ {
				for _, blank := range []bool{false, true} {
					up := sheet.ResolvePage(i, name, blank)
					// Go gives the margin boxes in map order.
					sort.Slice(up.MarginBoxes, func(a, b int) bool { return up.MarginBoxes[a].Slot < up.MarginBoxes[b].Slot })
					dump(up)
				}
			}
		}
	}

	// B: declaration lists and colours.
	put(uint32(len(literals)))
	for _, l := range literals {
		str(l)
		dump(css.ParseDeclarations(l))
		c, ok := css.ParseColorValue(l)
		put(ok)
		put([4]uint8{c.R, c.G, c.B, c.A})
	}

	// C: each literal as the value of each property, on one element. Only a
	// style that is not the initial style is written. Then the same value
	// through a custom property.
	put(uint32(len(portProperties)))
	for _, p := range portProperties {
		str(p)
	}
	resolver := css.NewResolver(nil, nil)
	initial := css.InitialStyle()
	var changed uint32
	type hit struct{ lit, prop uint32 }
	var hits []hit
	styles := map[hit]css.ComputedStyle{}
	for li, l := range literals {
		if len(l) > 300 || strings.ContainsAny(l, ";{}<") {
			continue
		}
		for pi, p := range portProperties {
			n := &portNode{tag: "div", attrs: map[string]string{"style": p + ":" + l}, sibling: [4]int{1, 1, 1, 1}}
			cs := resolver.ComputeRoot(n)
			if !reflect.DeepEqual(cs, initial) {
				h := hit{uint32(li), uint32(pi)}
				hits = append(hits, h)
				styles[h] = cs
				changed++
			}
		}
	}
	put(changed)
	for _, h := range hits {
		put(h.lit)
		put(h.prop)
		dump(styles[h])
		l, p := literals[h.lit], portProperties[h.prop]
		n := &portNode{tag: "div", attrs: map[string]string{"style": "--v:" + l + ";" + p + ":var(--v)"}, sibling: [4]int{1, 1, 1, 1}}
		dump(resolver.ComputeRoot(n))
		n = &portNode{tag: "div", attrs: map[string]string{"style": p + ":var(--none," + l + ") !important;" + p + ":var(--none)"}, sibling: [4]int{1, 1, 1, 1}}
		dump(resolver.ComputeRoot(n))
	}

	// D: the cascade on documents: the showcase, and each literal that is HTML.
	docs := []string{string(showcase)}
	for _, l := range literals {
		if strings.Contains(l, "<") && strings.Contains(l, ">") {
			docs = append(docs, l)
		}
	}
	styleRE := regexp.MustCompile(`(?is)<style[^>]*>(.*?)</style>`)
	put(uint32(len(docs)))
	elements := 0
	for di, src := range docs {
		doc, err := Parse([]byte(src))
		put(err == nil)
		if err != nil {
			continue
		}
		// The author sheets as source text: the linked files for the
		// showcase, and each <style> block.
		var author []string
		if di == 0 {
			author = append(author, cssFiles...)
		}
		for _, m := range styleRE.FindAllStringSubmatch(src, -1) {
			author = append(author, m[1])
		}
		put(uint32(len(author)))
		origin := []css.OriginSheet{{Sheet: UAStylesheet, Origin: css.OriginUA}}
		for _, a := range author {
			str(a)
			origin = append(origin, css.OriginSheet{Sheet: css.Parse(a), Origin: css.OriginAuthor})
		}
		for _, media := range []css.Media{css.MediaScreen, css.MediaPrint} {
			logs := 0
			r := css.NewResolver(origin, func(string, ...any) { logs++ })
			r.SetMedia(media)
			var walk func(e *Element, parent css.ComputedStyle, isRoot bool)
			walk = func(e *Element, parent css.ComputedStyle, isRoot bool) {
				elements++
				put(uint8(1))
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
				var cs css.ComputedStyle
				if isRoot {
					cs = r.ComputeRoot(e)
				} else {
					cs = r.Compute(e, parent)
				}
				dump(cs)
				for _, child := range e.children {
					if el, ok := child.(*Element); ok {
						walk(el, cs, false)
					}
				}
				put(uint8(0))
			}
			walk(doc.Root, css.ComputedStyle{}, true)
			put(uint32(logs))
		}
	}

	// E: counters.
	styleNames := strings.Fields("disc circle square none decimal decimal-leading-zero lower-roman upper-roman lower-alpha lower-latin upper-alpha upper-latin lower-greek bogus")
	values := []int{-5, -1, 0, 1, 2, 3, 4, 9, 10, 26, 27, 52, 53, 99, 702, 703, 1994, 3999, 4000, 1000000}
	put(uint32(len(styleNames) * len(values)))
	for _, s := range styleNames {
		for _, v := range values {
			str(s)
			put(int64(v))
			str(css.FormatCounter(v, s))
		}
	}

	// F: gradient and track geometry, for each gradient and grid template of
	// the styles above.
	var grads []*css.Gradient
	var tracks []css.TrackList
	seenG, seenT := map[string]bool{}, map[string]bool{}
	for _, h := range hits {
		cs := styles[h]
		for _, layer := range cs.BackgroundLayers {
			if g := layer.Gradient; g != nil && !seenG[portDumpOf(g)] {
				seenG[portDumpOf(g)] = true
				grads = append(grads, g)
			}
		}
		for _, tl := range []css.TrackList{cs.GridTemplateColumns, cs.GridTemplateRows} {
			if !tl.IsEmpty() && !seenT[portDumpOf(tl)] {
				seenT[portDumpOf(tl)] = true
				tracks = append(tracks, tl)
			}
		}
	}
	put(uint32(len(grads)))
	for _, g := range grads {
		l, p := "", ""
		for _, h := range hits {
			for _, layer := range styles[h].BackgroundLayers {
				if layer.Gradient != nil && portDumpOf(layer.Gradient) == portDumpOf(g) {
					l, p = literals[h.lit], portProperties[h.prop]
				}
			}
		}
		str(p)
		str(l)
		var geo []float64
		for _, box := range [][2]float64{{300, 150}, {100, 400}, {0, 50}} {
			x0, y0, x1, y1, length := g.GradientLine(box[0], box[1])
			rx, ry := g.RadialRadii(box[0], box[1], 100, 40, 16)
			geo = append(geo, x0, y0, x1, y1, length, rx, ry)
		}
		dump(geo)
		dump(css.NormalizeStops(g.Stops, 200, 16))
		dump(css.NormalizeStops(g.Stops, 0, 16))
	}
	put(uint32(len(tracks)))
	for _, tl := range tracks {
		l, p := "", ""
		for _, h := range hits {
			cs := styles[h]
			if portDumpOf(cs.GridTemplateColumns) == portDumpOf(tl) || portDumpOf(cs.GridTemplateRows) == portDumpOf(tl) {
				l, p = literals[h.lit], portProperties[h.prop]
			}
		}
		str(p)
		str(l)
		dump(tl.Expand(0))
		dump(tl.ExpandGap(500, 10))
	}

	if err := w.Flush(); err != nil {
		t.Fatal(err)
	}
	t.Logf("recorded %d sheets, %d literals, %d property values, %d documents (%d elements, 2 media), %d gradients, %d track lists, %d distinct dumps",
		len(sheets), len(literals), changed, len(docs), elements, len(grads), len(tracks), len(dumpIndex))
}
