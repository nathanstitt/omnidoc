package svg

// Differential cases for the Rust port (rust/crates/svg): the cascade and
// the computed style of each element of the resvg test files and of
// generated documents.
//
//	OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/internal/svg -run TestRecordStyles

import (
	"bufio"
	"encoding/binary"
	"fmt"
	"image/color"
	"io/fs"
	"math"
	"os"
	"path/filepath"
	"sort"
	"strings"
	"testing"

	"github.com/nathanstitt/omnidoc/pkg/internal/css"
)

// portHostNode is an ancestor of an inline <svg> in a host document.
type portHostNode struct {
	tag, id string
	classes []string
	parent  *portHostNode
}

func (n *portHostNode) Tag() string                { return n.tag }
func (n *portHostNode) ID() string                 { return n.id }
func (n *portHostNode) Classes() []string          { return n.classes }
func (n *portHostNode) Attr(string) (string, bool) { return "", false }
func (n *portHostNode) Parent() css.Node {
	if n.parent == nil {
		return nil
	}
	return n.parent
}

// portHost is the host of a case: stylesheets, and the ancestors of the
// <svg> element as "tag#id.class.class", the parent first.
type portHost struct {
	sheets    []string
	ancestors []string
	// The values that the <svg> inherits (the scene recorder).
	color      color.RGBA
	fontSizePt float64
	fontFamily string
}

func (h *portHost) context() *HostContext {
	if h == nil {
		return nil
	}
	ctx := &HostContext{}
	for _, s := range h.sheets {
		ctx.Sheets = append(ctx.Sheets, css.Parse(s))
	}
	var first, last *portHostNode
	for _, a := range h.ancestors {
		n := &portHostNode{}
		parts := strings.Split(a, ".")
		n.classes = parts[1:]
		n.tag, n.id, _ = strings.Cut(parts[0], "#")
		if last == nil {
			first = n
		} else {
			last.parent = n
		}
		last = n
	}
	if first != nil {
		ctx.Parent = first
	}
	return ctx
}

func portF(v float64) string { return fmt.Sprintf("%016x", math.Float64bits(v)) }

func portRGBA(c color.RGBA) string { return fmt.Sprintf("%02x%02x%02x%02x", c.R, c.G, c.B, c.A) }

func portB(v bool) string {
	if v {
		return "1"
	}
	return "0"
}

// portStyleLine is the text form of a style. The Rust test makes the same
// text. A float is the hexadecimal form of its bits, after "f:".
func portStyleLine(s Style) string {
	var b strings.Builder
	f := func(v float64) { b.WriteString("f:" + portF(v) + " ") }
	t := func(v string) { b.WriteString("[" + portEsc(v) + "] ") }
	t(portB(s.hasFill) + portRGBA(s.fill))
	t(s.fillServer)
	f(s.fillOpacity)
	t(fmt.Sprint(int(s.fillRule)))
	t(portB(s.hasStroke) + portRGBA(s.stroke))
	t(s.strokeServer)
	f(s.strokeOpacity)
	f(s.strokeWidth)
	t(fmt.Sprint(int(s.cap), int(s.join)))
	f(s.miterLimit)
	t(fmt.Sprint(len(s.dashes)))
	for _, d := range s.dashes {
		f(d)
	}
	f(s.dashOffset)
	t(portRGBA(s.color))
	f(s.opacity)
	t(portB(s.display) + portB(s.visible) + fmt.Sprint(int(s.clipRule)))
	t(s.clipPathRef)
	t(s.maskRef)
	t(s.filterRef)
	t(s.maskType)
	t(s.overflow)
	t(s.markerStartRef)
	t(s.markerMidRef)
	t(s.markerEndRef)
	t(s.fontFamily)
	f(s.fontSizePt)
	t(portB(s.fontBold) + portB(s.fontItalic) + fmt.Sprint(s.fontWeight))
	t(s.textAnchor)
	t(s.direction)
	t(s.unicodeBidi)
	f(s.letterSpacingPt)
	f(s.wordSpacingPt)
	t(s.dominantBaseline)
	t(s.alignmentBaseline)
	t(s.parentDominantBaseline)
	t(s.parentAlignmentBaseline)
	t(portB(s.setDominantBaseline))
	f(s.baselineShiftPt)
	t(portB(s.fontStretchIgnored) + portB(s.fontVariantIgnored) + portB(s.kerningIgnored))
	t(s.writingMode)
	t(s.textOrientation)
	t(portRGBA(s.fillRGBA()) + portRGBA(s.strokeRGBA()))
	t(fmt.Sprint(len(s.decorations)))
	return b.String()
}

// portStyleDump has, for each element in document order: the style, its
// decoration lines with the style of each, and the style after
// rebaseDecorations and resetBaselines.
func portStyleDump(root *element, host *portHost) (string, int) {
	logs := 0
	logf := func(string, ...any) { logs++ }
	idx := buildIndex(root, nil)
	ctx := &cascadeCtx{idx: idx, logf: logf, host: host.context()}
	var b strings.Builder
	var walk func(el *element, parent Style)
	walk = func(el *element, parent Style) {
		st := parent.apply(el, ctx)
		fmt.Fprintf(&b, "S %s\n", portStyleLine(st))
		for _, d := range st.decorations {
			fmt.Fprintf(&b, "D %s %s\n", d.line, portStyleLine(*d.style))
		}
		re := st.rebaseDecorations().resetBaselines()
		fmt.Fprintf(&b, "R %s\n", portStyleLine(re))
		for _, d := range re.decorations {
			fmt.Fprintf(&b, "D %s %s\n", d.line, portStyleLine(*d.style))
		}
		for _, k := range el.kids {
			walk(k, st)
		}
	}
	walk(root, defaultStyle())
	return b.String(), logs
}

type portStyleWriter struct {
	w     *bufio.Writer
	cases int
	skip  int
}

func (p *portStyleWriter) str(s string) {
	_ = binary.Write(p.w, binary.LittleEndian, uint32(len(s)))
	_, _ = p.w.WriteString(s)
}

func (p *portStyleWriter) list(l []string) {
	_ = binary.Write(p.w, binary.LittleEndian, uint32(len(l)))
	for _, s := range l {
		p.str(s)
	}
}

// add records one document. With embed false the Rust test reads the
// source from the repository.
func (p *portStyleWriter) add(name string, src []byte, embed bool, host *portHost) {
	root, err := parseXML(src, nil)
	if err != nil {
		p.skip++
		return
	}
	p.cases++
	dump, logs := portStyleDump(root, host)
	p.str(name)
	if embed {
		_ = p.w.WriteByte(1)
		p.str(string(src))
	} else {
		_ = p.w.WriteByte(0)
	}
	if host == nil {
		_ = p.w.WriteByte(0)
	} else {
		_ = p.w.WriteByte(1)
		p.list(host.sheets)
		p.list(host.ancestors)
	}
	_ = binary.Write(p.w, binary.LittleEndian, uint32(logs))
	p.str(dump)
}

// portStyleValues are the values of each property: each accepted form, the
// limits, and values that do not parse.
var portStyleValues = map[string][]string{
	"color":              {"red", "#0f0", "rgb(1,2,3)", "currentColor", "  blue ", "transparent", "rgba(0,0,0,0.5)", "nonsense", "RED"},
	"fill":               {"red", "none", "currentColor", " currentColor ", "url(#g)", "url(#g) red", "url(#g) nonsense", "URL(#g)", `url( "#g" )`, "url('#g') none", "url(#g", "url(", "#12345", "  #abc  ", "NONE", "CurrentColor", "url(#g)blue", "rgb(10%, 20%, 30%)"},
	"stroke":             {"blue", "none", "currentColor", "url(#g)", "url(#g) #f00", "url(#g) currentColor", "bogus"},
	"fill-opacity":       {"0.5", "50%", "50% ", " 50%", "2", "-1", "1e-1", ".5", "0.5 ", "abc", "%", "150%", "0", "1"},
	"stroke-opacity":     {"0.25", "25%", "x"},
	"opacity":            {"0.5", "50%", "-3", "7", "x"},
	"fill-rule":          {"evenodd", "nonzero", "EvenOdd", " evenodd", "x"},
	"clip-rule":          {"evenodd", "nonzero", "x"},
	"stroke-width":       {"2", "2px", "1em", "10%", "-1", "0", "abc", "1in", " 3 ", "2.5e1", "1pt", "1mm"},
	"stroke-linecap":     {"round", "butt", "square", "Round", "x"},
	"stroke-linejoin":    {"round", "miter", "bevel", "arcs", "miter-clip", "x"},
	"stroke-miterlimit":  {"10", "1", "0.5", "abc", " 4 ", "1e1"},
	"stroke-dasharray":   {"5 3", "none", "5,3", "0 0", "5 -3", "abc", "5", " 5 3 ", "1e1 2", "5px 3px", "0", "1 2 3", "5, 3, 2"},
	"stroke-dashoffset":  {"3", "-3", "2px", "abc", "1em", "0"},
	"display":            {"none", "inline", "None", " none", "block"},
	"visibility":         {"hidden", "visible", "collapse", "x", "Hidden"},
	"clip-path":          {"url(#c)", "none", " url(#c) ", "none ", "circle(5px)"},
	"mask":               {"url(#k)", "none", " url(#k) "},
	"filter":             {"url(#f)", "none", "blur(2px)", " none "},
	"mask-type":          {"alpha", "luminance", "Alpha", "x"},
	"overflow":           {"visible", "scroll", "hidden", "auto", " Visible ", "x"},
	"marker-start":       {"url(#m)", "none", " url(#m) "},
	"marker-mid":         {"url(#m)", "none"},
	"marker-end":         {"url(#m)", "none"},
	"font":               {"italic bold 12px serif", "caption", "Status-Bar", "12px", "bold", "12px/14px 'A B', serif", "small-caps condensed bolder larger X", "lighter 2em x", "normal normal 10pt a", "abc def", "italic", "12px ''", "ITALIC BOLD 12PX Serif", "oblique 150% a, b", "bold -2px a", "xx-large a", "ultra-expanded 1ex a", "12px/ a", "/12px a", " 12px  a  b "},
	"font-family":        {"serif", `'A B', "C", ,d`, "''", " x ", ",", "Arial, sans-serif", `"unterminated`, "'a'b'"},
	"font-size":          {"12", "12px", "12pt", "2em", "2ex", "150%", "xx-small", "x-small", "small", "medium", "large", "x-large", "xx-large", "smaller", "larger", "-1", "-1em", "abcem", "em", "abc", "1e1", " 20 ", "LARGE", "1in", "%", "0", "1e", "1.5EM"},
	"font-weight":        {"bold", "normal", "bolder", "lighter", "100", "550", "600", "1000", "1001", "0", "0.5", "abc", "BOLD", "1e2", "599.9", " 700 "},
	"font-style":         {"italic", "normal", "oblique", "ITALIC", "x"},
	"font-stretch":       {"condensed", "normal", "Normal", "75%"},
	"font-variant":       {"small-caps", "normal", "NORMAL"},
	"kerning":            {"0", "auto", "2"},
	"font-kerning":       {"none", "normal", "auto"},
	"writing-mode":       {"tb", "horizontal-tb", "lr", "lr-tb", "rl", "rl-tb", "tb-rl", "vertical-rl", "vertical-lr", "x", "TB"},
	"text-orientation":   {"upright", "mixed", "sideways", "sideways-right", "x"},
	"text-anchor":        {"middle", "start", "end", "MIDDLE", "x"},
	"direction":          {"rtl", "ltr", "RTL", "x"},
	"unicode-bidi":       {"bidi-override", "normal", "embed", "isolate"},
	"letter-spacing":     {"2", "normal", "2px", "1em", "1ex", "50%", "-3", "abc", "1e9", "-1e9", "0.1em"},
	"word-spacing":       {"3", "normal", "0.5em", "x"},
	"dominant-baseline":  {"middle", "auto", "alphabetic", "baseline", "central", "hanging", "text-before-edge", "text-after-edge", "before-edge", "after-edge", "ideographic", "mathematical", "no-change", "reset-size", "use-script", "x", "INHERIT", " inherit ", "MIDDLE"},
	"alignment-baseline": {"central", "auto", "baseline", "hanging", "ideographic", "x", "MIDDLE"},
	"baseline-shift":     {"sub", "baseline", "super", "2", "2px", "1em", "50%", "-50%", "abc", "SUB", "1e9", "0.3ex"},
	"text-decoration":    {"underline", "none", "overline", "line-through", "underline overline", "underline,line-through", "blink", "underline wavy", "UNDERLINE", "none underline", "overline underline overline"},
}

var portStyleCommon = []string{"inherit", "", " ", "INHERIT", " inherit"}

func portXMLEsc(s string) string {
	return strings.NewReplacer("&", "&amp;", "<", "&lt;", `"`, "&quot;").Replace(s)
}

// portStyleDocs are documents with one property on a parent and a child:
// as a presentation attribute and in a style attribute.
func portStyleDocs() (names []string, docs map[string]string) {
	docs = map[string]string{}
	props := make([]string, 0, len(portStyleValues))
	for p := range portStyleValues {
		props = append(props, p)
	}
	sort.Strings(props)
	for _, prop := range props {
		values := append(append([]string(nil), portStyleValues[prop]...), portStyleCommon...)
		parents := portStyleValues[prop][:2]
		for vi, v := range values {
			for pi, pv := range parents {
				if pi == 1 && vi >= len(portStyleValues[prop]) {
					continue
				}
				name := fmt.Sprintf("attr/%s/%d-%d", prop, vi, pi)
				docs[name] = fmt.Sprintf(
					`<svg %s font-size="20" color="green" font-weight="300"><g %s="%s"><rect %s="%s"><title/></rect><tspan %s="%s"/></g></svg>`,
					portNS, prop, portXMLEsc(pv), prop, portXMLEsc(v), prop, portXMLEsc(v))
			}
			name := fmt.Sprintf("style/%s/%d", prop, vi)
			docs[name] = fmt.Sprintf(
				`<svg %s style="font-size: 10pt; color: #123"><text style="%s: %s"><tspan style="%s: %s !important" %s="%s">x</tspan></text></svg>`,
				portNS, prop, portXMLEsc(parents[0]), prop, portXMLEsc(v), prop, portXMLEsc(parents[1]))
		}
	}

	// The cascade: specificity, order, importance, media, the marker
	// shorthand, and selectors that are not supported.
	sheet := func(css, body string) string {
		return `<svg ` + portNS + `><style>` + portXMLEsc(css) + `</style>` + body + `</svg>`
	}
	rect := `<g id="g" class="k"><rect id="a" class="c d" fill="black" stroke-width="9" style="stroke: blue; opacity: 0.3"/></g>`
	docs["cascade/specificity"] = sheet(`rect{fill:red} .c{fill:green} #a{fill:blue} .c.d{fill:orange} g rect{fill:pink}`, rect)
	docs["cascade/order"] = sheet(`rect{fill:red} rect{fill:green} .c{stroke-width:1} .d{stroke-width:2}`, rect)
	docs["cascade/important"] = sheet(`rect{fill:red !important; stroke: red !important; opacity: 0.9 !important} #a{fill:blue; opacity: 0.1 !important}`, rect)
	docs["cascade/inline-important"] = sheet(`#a{fill:blue !important}`, `<rect id="a" style="fill: green !important; fill: red"/>`)
	docs["cascade/inline-normal"] = sheet(`#a{fill:blue}`, `<rect id="a" fill="black" style="fill: green"/>`)
	docs["cascade/media"] = sheet(`@media print{rect{fill:red}} @media screen{rect{stroke:green}} @media all{rect{opacity:0.5}} @media (min-width: 1px){rect{stroke-width:7}}`, rect)
	docs["cascade/marker"] = sheet(`rect{marker:url(#m)} #a{marker-mid:none}`, `<rect id="a" marker-start="url(#x)" marker-end="url(#y)"/><rect marker-start="url(#x)" style="marker-start:url(#z); marker:url(#w)"/><rect style="marker:url(#w); marker-end:none"/>`)
	docs["cascade/selector-list"] = sheet(`rect, #a, .zz{fill:red} #a, rect{stroke:green} g #a, .c{opacity:0.5}`, rect)
	docs["cascade/unsupported"] = sheet(`g > rect{fill:red} rect:hover{fill:green} rect[fill]{stroke:red} *{opacity:0.5} rect + rect{fill:blue}`, rect+rect)
	docs["cascade/case"] = sheet(`RECT{fill:red} lineargradient{color:blue} .C{stroke:green}`, rect+`<linearGradient id="lg"/>`)
	docs["cascade/two-sheets"] = `<svg ` + portNS + `><style>#a{fill:red} rect{stroke:red}</style>` + rect + `<style>#a{fill:green} rect{stroke:green !important}</style></svg>`
	docs["cascade/descendant"] = sheet(`svg g rect{fill:red} g g rect{fill:green} .k .c{stroke:red} svg svg rect{opacity:0.5}`, rect+`<g><g><rect/></g></g>`)
	docs["cascade/inherit"] = sheet(`g{fill:red; font-size: 30px; text-decoration: underline} rect{fill:inherit; font-size: 50%; text-decoration: overline}`, rect+`<g><text><tspan text-decoration="line-through">x</tspan></text></g>`)
	docs["cascade/foreign"] = sheet(`rect{fill:red} div{fill:green}`, `<x:rect xmlns:x="urn:x" fill="blue"><rect/></x:rect><div xmlns="urn:h"><rect xmlns="http://www.w3.org/2000/svg"/></div>`)
	docs["cascade/server-reset"] = sheet(``, `<g fill="url(#g)" stroke="url(#h) red"><rect fill="red" stroke="blue"/><rect fill="bogus" stroke="bogus"/><rect fill="currentColor" stroke="none"/><rect fill="inherit"/><text text-decoration="underline"><tspan text-decoration="overline">x</tspan></text></g>`)
	docs["cascade/pseudo"] = sheet(`rect:first-child{fill:red} rect:nth-child(2){fill:green} rect:not(.c){stroke:red} :root{opacity:0.5}`, rect+rect)

	names = make([]string, 0, len(docs))
	for n := range docs {
		names = append(names, n)
	}
	sort.Strings(names)
	return names, docs
}

func TestRecordStyles(t *testing.T) {
	dir := os.Getenv("OMNIDOC_RECORD_DIR")
	if dir == "" {
		t.Skip("set OMNIDOC_RECORD_DIR to record the styles")
	}
	f, err := os.Create(filepath.Join(dir, "svg-styles.bin"))
	if err != nil {
		t.Fatal(err)
	}
	p := &portStyleWriter{w: bufio.NewWriter(f)}

	names, docs := portStyleDocs()
	for _, n := range names {
		p.add(n, []byte(docs[n]), true, nil)
	}

	// An inline <svg>: the sheets and the ancestors of the host document.
	inline := `<svg ` + portNS + ` id="r" class="icon"><style>rect{opacity:0.7} #a{stroke:blue}</style><g><rect id="a" class="c"/></g></svg>`
	hosts := map[string]*portHost{
		"host/empty":         {},
		"host/sheets-only":   {sheets: []string{`rect{fill:red} #a{stroke:red} svg{color:blue} div rect{opacity:0.2}`}},
		"host/parent-only":   {ancestors: []string{"div#side.box", "body", "html"}},
		"host/descendant":    {sheets: []string{`#side rect{fill:red} .box .icon g{stroke:green} body svg{color:blue} html body div svg g rect{opacity:0.2} p rect{fill:blue}`}, ancestors: []string{"div#side.box", "body", "html"}},
		"host/two-sheets":    {sheets: []string{`rect{fill:red}`, `rect{fill:green !important} #a{stroke:red !important}`}, ancestors: []string{"p"}},
		"host/tie":           {sheets: []string{`#a{stroke:red} rect{opacity:0.1} .c{fill:red}`}, ancestors: []string{"div"}},
		"host/media":         {sheets: []string{`@media print{rect{fill:red}} @media screen{rect{fill:green}}`}},
		"host/class-on-host": {sheets: []string{`.dark .c{fill:white} .dark.box rect{stroke:white} section.dark > svg rect{opacity:0.3}`}, ancestors: []string{"section.dark.box", "body"}},
	}
	hostNames := make([]string, 0, len(hosts))
	for n := range hosts {
		hostNames = append(hostNames, n)
	}
	sort.Strings(hostNames)
	for _, n := range hostNames {
		p.add(n, []byte(inline), true, hosts[n])
	}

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
	for _, path := range files {
		src, err := os.ReadFile(path)
		if err != nil {
			t.Fatal(err)
		}
		rel, _ := filepath.Rel(root, path)
		p.add(filepath.ToSlash(rel), src, false, nil)
	}

	if err := p.w.Flush(); err != nil {
		t.Fatal(err)
	}
	if err := f.Close(); err != nil {
		t.Fatal(err)
	}
	t.Logf("svg-styles.bin: %d documents (%d not parsed)", p.cases, p.skip)
}
