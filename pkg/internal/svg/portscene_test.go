package svg

// Differential cases for the Rust port (rust/crates/svg): the scene of the
// resvg test files and of generated documents.
//
//	OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/internal/svg -run TestRecordScenes

import (
	"bufio"
	"encoding/binary"
	"fmt"
	"image/color"
	"io/fs"
	"os"
	"path/filepath"
	"sort"
	"strings"
	"testing"

	"github.com/nathanstitt/omnidoc/pkg/internal/render"
)

// portSceneDump writes the text form of a scene. The Rust test makes the
// same text. Each line starts with its depth.
type portSceneDump struct {
	b strings.Builder
}

func (d *portSceneDump) line(depth int, format string, args ...any) {
	fmt.Fprintf(&d.b, "%d ", depth)
	fmt.Fprintf(&d.b, format, args...)
	d.b.WriteByte('\n')
}

func portFs(vs ...float64) string {
	parts := make([]string, len(vs))
	for i, v := range vs {
		parts[i] = "f:" + portF(v)
	}
	return strings.Join(parts, " ")
}

func portM(m render.Matrix) string { return portFs(m.A, m.B, m.C, m.D, m.E, m.F) }

func portPath(p *render.Path) string {
	if p == nil {
		return "-"
	}
	var b strings.Builder
	for _, s := range p.Segments {
		switch s.Kind {
		case render.MoveTo:
			b.WriteString("M " + portFs(s.P0.X, s.P0.Y) + " ")
		case render.LineTo:
			b.WriteString("L " + portFs(s.P0.X, s.P0.Y) + " ")
		case render.CubeTo:
			b.WriteString("C " + portFs(s.P0.X, s.P0.Y, s.P1.X, s.P1.Y, s.P2.X, s.P2.Y) + " ")
			if s.Continuation {
				b.WriteString("c ")
			}
		case render.Close:
			b.WriteString("Z ")
		}
	}
	return b.String()
}

// portSamples are the user-space points where a gradient is sampled.
var portSamples = []float64{-20, 28, 76, 124, 172, 220}

func (d *portSceneDump) gradient(depth int, tag string, g *paintServer) {
	if g == nil {
		return
	}
	var b strings.Builder
	inv, ok := g.m.Invert()
	if ok {
		for _, y := range portSamples {
			for _, x := range portSamples {
				lx, ly := inv.Apply(x, y)
				c, painted := g.shader.ColorAt(lx, ly)
				if !painted {
					b.WriteString("c:none ")
					continue
				}
				b.WriteString("c:" + portRGBA(c) + " ")
			}
		}
	}
	d.line(depth, "%s GR %s %s", tag, portM(g.m), b.String())
}

func (d *portSceneDump) pattern(depth int, tag string, p *patternPaint) {
	if p == nil {
		return
	}
	d.line(depth, "%s PT %s %s %s", tag, portM(p.m), portFs(p.x, p.y, p.cellW, p.cellH), portM(p.contentM))
	d.group(depth+1, p.tile)
}

func (d *portSceneDump) clip(depth int, tag string, c *ClipPath) {
	if c == nil {
		return
	}
	d.line(depth, "%s CP %s %s", tag, portM(c.M), c.Units)
	d.clip(depth+1, "self", c.Self)
	for _, k := range c.Kids {
		d.line(depth+1, "CC %s %d %s", portM(k.M), int(k.Rule), portPath(k.Path))
		if k.Text != nil {
			d.text(depth+2, k.Text)
		}
		d.clip(depth+2, "self", k.Self)
	}
}

func (d *portSceneDump) mask(depth int, tag string, m *Mask) {
	if m == nil {
		return
	}
	d.line(depth, "%s MK %s %s %s %d", tag, m.Units, m.ContentUnits,
		portFs(m.RegionX, m.RegionY, m.RegionW, m.RegionH), int(m.Type))
	d.mask(depth+1, "self", m.Self)
	d.group(depth+1, m.Kids)
}

func (d *portSceneDump) marker(depth int, tag string, m *Marker) {
	if m == nil {
		return
	}
	d.line(depth, "%s MR %s %s %s %s %s %s %s", tag, portFs(m.RefX, m.RefY, m.Width, m.Height),
		portB(m.UnitsStrokeWidth), portB(m.Orient.Auto), portB(m.Orient.Reversed),
		portFs(m.Orient.Angle), portM(m.ViewBoxM), portB(m.ClipToViewport))
	d.group(depth+1, m.Kids)
}

func portInput(in FilterInput) string {
	switch in.Kind {
	case InputSourceGraphic:
		return "SG"
	case InputSourceAlpha:
		return "SA"
	}
	return fmt.Sprintf("R%d", in.Index)
}

func (d *portSceneDump) filter(depth int, f *Filter) {
	if f == nil {
		return
	}
	d.line(depth, "F %s %s %s %s %s [%s]", f.Units, f.PrimitiveUnits,
		portFs(f.RegionX, f.RegionY, f.RegionW, f.RegionH),
		portB(f.RegionInvalid), portB(f.Unbounded), f.Unsupported)
	for _, p := range f.Primitives {
		merge := "-"
		if p.MergeInputs != nil {
			parts := make([]string, len(p.MergeInputs))
			for i, in := range p.MergeInputs {
				parts[i] = portInput(in)
			}
			merge = "[" + strings.Join(parts, ",") + "]"
		}
		d.line(depth+1, "FP %d %s %s %s %s%s%s%s%s%s %s %s %s %s %d %s [%s] %s %d",
			int(p.Kind), portInput(p.In), portInput(p.In2), merge,
			portB(p.HasSubregion), portB(p.HasX), portB(p.HasY), portB(p.HasW), portB(p.HasH),
			portB(p.SubregionInvalid), portFs(p.X, p.Y, p.W, p.H), portRGBA(p.FloodColor),
			portFs(p.Dx, p.Dy), portFs(p.StdDevX, p.StdDevY), int(p.Operator),
			portFs(p.K1, p.K2, p.K3, p.K4), p.BlendMode, portFs(p.Matrix[:]...), int(p.Space))
	}
}

func (d *portSceneDump) text(depth int, t *Text) {
	anchors := make([]string, len(t.Anchors))
	for i, a := range t.Anchors {
		anchors[i] = fmt.Sprint(a)
	}
	var lengths strings.Builder
	for _, l := range t.Lengths {
		fmt.Fprintf(&lengths, "%d-%d:%s:%s ", l.Start, l.End, portFs(l.Target), portB(l.Glyphs))
	}
	d.line(depth, "T %s %s [%s] %s", portM(t.M), portFs(t.Opacity), strings.Join(anchors, ","), lengths.String())
	d.clip(depth+1, "clip", t.ClipPath)
	d.mask(depth+1, "mask", t.Mask)
	d.filter(depth+1, t.Filter)
	// The style, the clip path and the mask of a run of characters are
	// written with its first character.
	var prev *TextChar
	for i := range t.Chars {
		c := &t.Chars[i]
		d.line(depth+1, "C %d %s %s%s %s %s", c.R, portFs(c.AbsX, c.AbsY), portB(c.HasAbsX), portB(c.HasAbsY),
			portFs(c.DX, c.DY), portFs(c.RotateDeg))
		line := portStyleLine(c.Style)
		same := prev != nil && portStyleLine(prev.Style) == line && prev.clipPath == c.clipPath &&
			prev.mask == c.mask && prev.fillGradient == c.fillGradient && prev.strokeGradient == c.strokeGradient &&
			prev.fillPattern == c.fillPattern && prev.strokePattern == c.strokePattern
		if !same {
			d.line(depth+2, "ST %s", line)
			for _, dec := range c.Style.decorations {
				d.line(depth+2, "D %s %s", dec.line, portStyleLine(*dec.style))
			}
			d.gradient(depth+2, "fill", c.fillGradient)
			d.gradient(depth+2, "stroke", c.strokeGradient)
			d.pattern(depth+2, "fill", c.fillPattern)
			d.pattern(depth+2, "stroke", c.strokePattern)
			d.clip(depth+2, "clip", c.clipPath)
			d.mask(depth+2, "mask", c.mask)
		}
		prev = c
	}
}

func (d *portSceneDump) group(depth int, g *Group) {
	d.line(depth, "G %s %s %s", portM(g.M), portFs(g.Opacity), portPath(g.ViewportClip))
	d.clip(depth+1, "clip", g.ClipPath)
	d.mask(depth+1, "mask", g.Mask)
	d.filter(depth+1, g.Filter)
	for _, k := range g.Kids {
		d.node(depth+1, k)
	}
}

func (d *portSceneDump) node(depth int, n Node) {
	switch n := n.(type) {
	case *Group:
		d.group(depth, n)
	case *Shape:
		d.line(depth, "S %s %s", portM(n.M), portPath(n.Path))
		d.line(depth+1, "ST %s", portStyleLine(n.Style))
		d.gradient(depth+1, "fill", n.FillGradient)
		d.gradient(depth+1, "stroke", n.StrokeGradient)
		d.pattern(depth+1, "fill", n.FillPattern)
		d.pattern(depth+1, "stroke", n.StrokePattern)
		d.clip(depth+1, "clip", n.ClipPath)
		d.mask(depth+1, "mask", n.Mask)
		d.filter(depth+1, n.Filter)
		d.marker(depth+1, "start", n.MarkerStart)
		d.marker(depth+1, "mid", n.MarkerMid)
		d.marker(depth+1, "end", n.MarkerEnd)
	case *Text:
		d.text(depth, n)
	}
}

func portSceneText(doc *Document) string {
	d := &portSceneDump{}
	in := doc.intrinsic
	d.line(0, "DOC %s %s %s%s%s %s", portFs(doc.WidthPt, doc.HeightPt), portM(doc.rootM),
		portB(in.HasWidth), portB(in.HasHeight), portB(in.HasRatio),
		portFs(in.Width, in.Height, in.RatioW, in.RatioH))
	d.group(1, doc.root)
	return d.b.String()
}

type portSceneWriter struct {
	w     *bufio.Writer
	cases int
}

func (p *portSceneWriter) str(s string) {
	_ = binary.Write(p.w, binary.LittleEndian, uint32(len(s)))
	_, _ = p.w.WriteString(s)
}

// add records one document. With embed false the Rust test reads the
// source from the repository.
func (p *portSceneWriter) add(name string, src []byte, embed bool, host *portHost) {
	p.cases++
	logs := 0
	var hc *HostContext
	if host != nil {
		hc = host.context()
		hc.Color = host.color
		hc.FontSizePt = host.fontSizePt
		hc.FontFamily = host.fontFamily
	}
	doc, err := ParseWithHost(src, hc, func(string, ...any) { logs++ })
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
		_ = binary.Write(p.w, binary.LittleEndian, uint32(len(host.sheets)))
		for _, s := range host.sheets {
			p.str(s)
		}
		_ = binary.Write(p.w, binary.LittleEndian, uint32(len(host.ancestors)))
		for _, s := range host.ancestors {
			p.str(s)
		}
		_, _ = p.w.Write([]byte{host.color.R, host.color.G, host.color.B, host.color.A})
		_ = binary.Write(p.w, binary.LittleEndian, host.fontSizePt)
		p.str(host.fontFamily)
	}
	if err != nil {
		_ = p.w.WriteByte(1)
		return
	}
	_ = p.w.WriteByte(0)
	_ = binary.Write(p.w, binary.LittleEndian, uint32(logs))
	p.str(portSceneText(doc))
}

// portSceneDocs are documents for the paths of the scene builder that the
// resvg files do not reach, or reach in one form only.
func portSceneDocs() map[string]string {
	svg := func(attrs, body string) string {
		return `<svg ` + portNS + ` xmlns:xlink="http://www.w3.org/1999/xlink" ` + attrs + `>` + body + `</svg>`
	}
	docs := map[string]string{}
	// The size of the root.
	for i, attrs := range []string{
		``, `width="100"`, `height="50"`, `width="100" height="50"`, `viewBox="0 0 40 20"`,
		`width="100" viewBox="0 0 40 20"`, `height="100" viewBox="0 0 40 20"`,
		`width="50%" height="20" viewBox="0 0 40 20"`, `width="0" height="-5"`, `viewBox="0 0 0 20"`,
		`viewBox="bogus" width="10mm" height="1in"`, `width="100" height="50" viewBox="10 10 40 20" preserveAspectRatio="xMaxYMin slice"`,
		`width=" 20% " height="abc"`, `opacity="0.5" fill="red" display="none" overflow="visible" mask="url(#m)"`,
		`style="opacity: 30%; color: blue" transform="scale(2)"`,
	} {
		docs[fmt.Sprintf("root/%02d", i)] = svg(attrs, `<rect width="10" height="10" fill="currentColor"/>`)
	}
	shape := `<rect id="r" x="10" y="20" width="60" height="40"/>`
	docs["node/kinds"] = svg(``, `<g transform="translate(5)" opacity="0.5">`+shape+`</g><defs>`+shape+`</defs><title>t</title><image/><svg><rect/></svg><a>`+shape+`</a><foo><bar>`+shape+`</bar></foo><tspan>x</tspan><textPath>x</textPath><switch><rect/></switch><x:rect xmlns:x="urn:x"/><g display="none">`+shape+`</g><rect width="0" height="5"/><circle r="5" visibility="hidden"/><g transform="bogus"><path d="M0 0 L5 5"/></g><g visibility="hidden"><rect width="5" height="5" visibility="visible"/></g>`)
	docs["node/shapes"] = svg(``, `<circle cx="50" cy="50" r="20"/><ellipse cx="50" cy="50" rx="20" ry="10"/><line x1="0" y1="0" x2="10" y2="10" stroke="red"/><polyline points="0,0 10,0 10,10"/><polygon points="0,0 10,0 10,10"/><path d="M10 10 h 20 v 20 z"/><rect width="10" height="10" rx="3" transform="rotate(30 5 5)"/><ellipse rx="50%" ry="5"/><ellipse ry="20%" cx="5"/><circle r="10%"/><rect width="50%" height="5" rx="1%"/>`)
	// Gradients.
	grads := `<linearGradient id="a"><stop offset="0" stop-color="red"/><stop offset="1" stop-color="blue" stop-opacity="0.5"/></linearGradient>` +
		`<linearGradient id="b" href="#a" x1="0.2" x2="80%" gradientTransform="rotate(30)" spreadMethod="reflect"/>` +
		`<linearGradient id="c" xlink:href="#b" gradientUnits="userSpaceOnUse" x1="10" y1="10%" x2="150" spreadMethod="repeat"/>` +
		`<radialGradient id="d" href="#a" fx="0.3" r="40%"/>` +
		`<radialGradient id="e" gradientUnits="userSpaceOnUse" cx="100" cy="100" r="80" fy="60"><stop offset="20%" stop-color="currentColor" color="green"/><stop offset="10%" stop-color="#00f"/><stop offset="bogus" stop-color="bogus"/><stop offset="2" stop-color="inherit" stop-opacity="150%"/><stop style="stop-color: red"/></radialGradient>` +
		`<linearGradient id="f"/><linearGradient id="g" href="#g2"/><linearGradient id="g2" href="#g"><stop stop-color="lime"/></linearGradient>` +
		`<linearGradient id="h" href="#nope" gradientTransform="bogus"><stop offset="0.5" stop-color="red"/></linearGradient>` +
		`<radialGradient id="i" href="#p"><stop stop-color="red"/></radialGradient><pattern id="p" width="10" height="10"><rect width="5" height="5"/></pattern>` +
		`<linearGradient id="j" href="#r"><stop stop-color="red"/></linearGradient>` +
		`<radialGradient id="k" gradientUnits="userSpaceOnUse"><stop stop-color="red"/><stop offset="1" stop-color="blue"/></radialGradient>` +
		`<linearGradient id="l" color="teal"><stop stop-color="currentColor" color="lime"/><stop offset="1" stop-color="currentColor"/></linearGradient>`
	var uses strings.Builder
	for _, id := range []string{"a", "b", "c", "d", "e", "f", "g", "g2", "h", "i", "j", "k", "l", "nope", "r"} {
		fmt.Fprintf(&uses, `<rect x="20" y="30" width="120" height="80" fill="url(#%s)" stroke="url(#%s) green"/>`, id, id)
	}
	docs["paint/gradients"] = svg(`viewBox="0 0 200 200"`, `<defs>`+grads+`</defs>`+uses.String()+
		`<line x1="0" y1="5" x2="50" y2="5" stroke="url(#a)"/><rect width="0" height="5" fill="url(#c)"/><path d="M0 0" fill="url(#a)"/>`+
		`<text x="10" y="50" fill="url(#a)" stroke="url(#c)">ab<tspan fill="url(#d)" y="80">c</tspan>d</text>`)
	docs["paint/radial-user"] = svg(`viewBox="0 0 200 100"`, `<radialGradient id="a" gradientUnits="userSpaceOnUse" r="30%" cx="40%" cy="50%" fx="45%"><stop stop-color="red"/><stop offset="1" stop-color="blue"/></radialGradient><radialGradient id="b" gradientUnits="userSpaceOnUse"><stop stop-color="red"/><stop offset="1" stop-color="blue"/></radialGradient><rect width="200" height="100" fill="url(#a)" stroke="url(#b)"/>`)
	// Patterns.
	pats := `<pattern id="a" width="0.25" height="0.25"><rect width="5" height="5" fill="red"/></pattern>` +
		`<pattern id="b" href="#a" patternUnits="userSpaceOnUse" x="5" y="5%" width="20" height="20" patternTransform="rotate(45)"/>` +
		`<pattern id="c" width="0.5" height="0.5" patternContentUnits="objectBoundingBox"><circle cx="0.1" cy="0.1" r="0.1"/></pattern>` +
		`<pattern id="d" width="20" height="20" patternUnits="userSpaceOnUse" viewBox="0 0 10 10" preserveAspectRatio="none"><rect width="5" height="5"/></pattern>` +
		`<pattern id="e" width="20" height="20" patternUnits="userSpaceOnUse" viewBox="bogus" patternTransform="bogus"><rect width="5" height="5"/></pattern>` +
		`<pattern id="f" width="0" height="10"><rect width="5" height="5"/></pattern>` +
		`<pattern id="g" width="10" height="10"/><pattern id="h" width="10" height="10"><rect width="5" height="5" display="none"/></pattern>` +
		`<pattern id="i" width="0.3" height="0.3"><rect width="5" height="5" fill="url(#i)"/><rect width="5" height="5" fill="url(#j)"/></pattern>` +
		`<pattern id="j" width="0.3" height="0.3"><rect width="5" height="5" fill="url(#i)" stroke="url(#a)"/></pattern>` +
		`<pattern id="k" href="#h"><x:y xmlns:x="urn:x"/></pattern><pattern id="l" width="0.2" height="0.2" opacity="0.5" fill="red"><rect width="5" height="5"/><g><use href="#u"/></g></pattern><rect id="u" width="3" height="3"/>`
	uses.Reset()
	for _, id := range []string{"a", "b", "c", "d", "e", "f", "g", "h", "i", "j", "k", "l"} {
		fmt.Fprintf(&uses, `<rect x="20" y="30" width="120" height="80" fill="url(#%s)"/><rect width="0" height="80" stroke="url(#%s)"/>`, id, id)
	}
	docs["paint/patterns"] = svg(`viewBox="0 0 200 200" fill="green"`, `<defs>`+pats+`</defs>`+uses.String())
	// Clip paths.
	clips := `<clipPath id="a"><rect width="50" height="50"/><circle r="20" clip-rule="evenodd" transform="translate(5)"/></clipPath>` +
		`<clipPath id="b" clipPathUnits="objectBoundingBox" transform="scale(0.5)" clip-path="url(#a)"><rect width="1" height="1" clip-path="url(#a)"/><g><rect/></g><text x="5" y="20" clip-path="url(#c)">hi</text><rect width="5" height="5" display="none"/><rect width="5" height="5" visibility="hidden"/></clipPath>` +
		`<clipPath id="c" clip-path="url(#c)"><use href="#r"/><use href="#g"/><use href="#u2"/><use id="u2" href="#r" x="5" y="6" transform="scale(2)"/><use href="#t"/><use href="#rc"/></clipPath>` +
		`<clipPath id="d" clip-path="url(#e)"><rect width="5" height="5"/></clipPath><clipPath id="e" clip-path="url(#d)"><rect width="6" height="6"/></clipPath>` +
		`<rect id="r" width="9" height="9" transform="rotate(10)" clip-rule="evenodd"/><g id="g"><rect width="1" height="1"/></g><text id="t">x</text><rect id="rc" width="4" height="4" clip-path="url(#c2)"/>` +
		`<clipPath id="c2"><use href="#rc"/><rect width="2" height="2"/></clipPath><mask id="m"/>`
	uses.Reset()
	for _, ref := range []string{"url(#a)", "url(#b)", "url(#c)", "url(#d)", "url(#e)", "url(#c2)", "url(#nope)", "url(#m)", "url(#a", "url('#a')", "URL( #a )", "none", "circle(5px)", "url(a.svg#a)"} {
		fmt.Fprintf(&uses, `<rect width="80" height="80" clip-path="%s"/><g clip-path="%s"><rect width="5" height="5"/></g>`, ref, ref)
	}
	docs["clip/paths"] = svg(`viewBox="0 0 200 200"`, `<defs>`+clips+`</defs>`+uses.String()+`<text clip-path="url(#a)">a<tspan clip-path="url(#d)">b</tspan>c</text>`)
	// Masks.
	masks := `<mask id="a"><rect width="50" height="50" fill="white"/></mask>` +
		`<mask id="b" maskUnits="userSpaceOnUse" x="5" y="10%" width="50" height="60" maskContentUnits="objectBoundingBox" mask-type="alpha" mask="url(#a)" opacity="0.5" fill="red"><rect width="1" height="1"/></mask>` +
		`<mask id="c" mask="url(#d)"><rect width="5" height="5"/></mask><mask id="d" mask=" url(#c)"><rect width="6" height="6"/></mask>` +
		`<mask id="e" mask="url(#e)" style="mask-type: alpha"><rect width="5" height="5" mask="url(#e)"/></mask>` +
		`<mask id="f" x="0.1" width="50%"><rect width="5" height="5" mask="url(#a)"/><g mask="url(#b)"/></mask>` +
		`<g fill="blue" font-size="30"><mask id="g" mask="url(#h)"><rect width="1em" height="5"/></mask></g><mask id="h" mask="url(#nope)"><rect width="5" height="5"/></mask><clipPath id="cp"/>`
	uses.Reset()
	for _, ref := range []string{"url(#a)", "url(#b)", "url(#c)", "url(#d)", "url(#e)", "url(#f)", "url(#g)", "url(#h)", "url(#nope)", "url(#cp)", "url(#a", "none"} {
		fmt.Fprintf(&uses, `<rect width="80" height="80" mask="%s"/><g mask="%s"><rect width="5" height="5"/></g>`, ref, ref)
	}
	docs["mask/masks"] = svg(`viewBox="0 0 200 100"`, `<defs>`+masks+`</defs>`+uses.String()+`<text mask="url(#a)">a<tspan mask="url(#b)">b</tspan></text>`)
	// Markers.
	markers := `<marker id="a"><circle r="1"/></marker>` +
		`<marker id="b" markerWidth="10" markerHeight="5%" refX="2" refY="1" viewBox="0 0 20 20" preserveAspectRatio="xMinYMin" orient="auto" markerUnits="userSpaceOnUse" overflow="visible" fill="red"><rect width="50%" height="5"/></marker>` +
		`<marker id="c" orient="auto-start-reverse" viewBox="bogus"><path d="M0 0 L2 2" marker-end="url(#c)" marker-start="url(#d)"/></marker>` +
		`<marker id="d" orient=" 45deg "><path d="M0 0 L2 2" marker-mid="url(#c)"/></marker><marker id="e" orient="bogus" markerWidth="0"/><marker id="f" orient="1.5rad" markerHeight="-1"/>` +
		`<g fill="green" stroke-width="3"><marker id="g" orient="30"><rect width="1" height="1"/><use href="#mr"/></marker></g><rect id="mr" width="2" height="2"/>`
	uses.Reset()
	for _, id := range []string{"a", "b", "c", "d", "e", "f", "g", "nope", "mr"} {
		fmt.Fprintf(&uses, `<path d="M10 10 L50 10 L50 50" marker-start="url(#%s)" marker-mid="url(#%s)" marker-end="url(#%s)"/>`, id, id, id)
	}
	docs["marker/markers"] = svg(`viewBox="0 0 200 200"`, `<defs>`+markers+`</defs>`+uses.String()+
		`<rect width="5" height="5" marker-start="url(#a)"/><line x2="5" marker="url(#a)"/><polyline points="0,0 5,5" style="marker: url(#b); marker-mid: none"/><polygon points="0,0 5,5 5,0" marker-end="url(#a"/><g marker-start="url(#a)"><path d="M0 0 L1 1"/><line x2="3" marker-start="none"/></g>`)
	// use and symbol.
	docs["use/basic"] = svg(`viewBox="0 0 200 100"`, `<defs><rect id="r" width="10" height="10"/><g id="g" opacity="0.5"><rect width="5" height="5"/></g>`+
		`<symbol id="s" viewBox="0 0 10 10" opacity="0.7"><rect width="10" height="10"/></symbol><symbol id="s2" overflow="visible" preserveAspectRatio="none" viewBox="0 0 5 10"><circle r="50%"/></symbol><symbol id="s3" viewBox="bogus"/><svg id="n"><rect/></svg></defs>`+
		`<use href="#r"/><use xlink:href="#r" x="20" y="5%" transform="scale(2)" fill="red" opacity="0.3"/><use href="#g" style="fill: blue"/><use href="#s" width="40" height="20"/><use href="#s"/><use href="#s2" width="50%" height="0"/><use href="#s2" width="50%" height="10"/><use href="#s3" width="bogus"/>`+
		`<use href="#n"/><use href="#nope"/><use href="other.svg#r"/><use/><use href="#"/><use href="#r" display="none"/><use href="#r" filter="url(#nope)"/><use href="#r" filter="blur(2px)"/><use href="#t"/><text id="t" x="5" y="50">txt</text>`)
	docs["use/cycles"] = svg(``, `<use id="a" href="#a"/><use id="b" href="#c"/><use id="c" href="#b"/><g id="g"><rect width="5" height="5"/><use href="#g"/></g><use href="#g"/>`+
		`<symbol id="s"><use href="#s"/><rect width="1" height="1"/></symbol><use href="#s"/><use id="d" href="#e"/><g id="e"><use href="#d"/><circle r="3"/></g>`)
	docs["use/chain"] = svg(``, `<defs><rect id="g0" width="1" height="1"/>`+func() string {
		var b strings.Builder
		for i := 1; i <= 70; i++ {
			fmt.Fprintf(&b, `<g id="g%d"><use href="#g%d" x="1"/></g>`, i, i-1)
		}
		return b.String()
	}()+`</defs><use href="#g62"/><use href="#g63"/><use href="#g64"/><use href="#g65"/><use href="#g70"/>`)
	docs["use/use"] = svg(``, `<rect id="r" width="1" height="1"/><use id="a" href="#r"/><use href="#a"/><use id="b" href="#a"/>`)
	docs["use/viewport"] = svg(`width="100" height="50" viewBox="0 0 40 20"`, `<defs><rect id="r" width="1" height="1"/><linearGradient id="lg" gradientUnits="userSpaceOnUse"><stop stop-color="red"/><stop offset="1" stop-color="blue"/></linearGradient>`+
		`<symbol id="s4"><use href="#r" x="50%" y="50%"/><rect width="5" height="5" fill="url(#lg)"/></symbol><marker id="mk" markerWidth="8" markerHeight="6"><use href="#r" x="50%" y="50%"/></marker></defs>`+
		`<use href="#r" x="50%" y="50%"/><rect width="30" height="10" fill="url(#lg)"/><use href="#s4" width="16" height="12"/><use href="#s4"/><path d="M1 1 L5 5" marker-end="url(#mk)"/>`)
	// Filters.
	prims := `<feFlood flood-color="red" flood-opacity="0.5" result="f"/><feOffset in="SourceAlpha" dx="3" dy="bogus" x="5" y="10%" width="50%" height="20"/>` +
		`<feGaussianBlur stdDeviation="2 3" in="f"/><feGaussianBlur stdDeviation="-1"/><feGaussianBlur stdDeviation="1 2 3"/><feGaussianBlur stdDeviation="4" result="f"/>` +
		`<feComposite in="f" in2="SourceGraphic" operator="arithmetic" k1="0.1" k2="0.2" k3="0.3" k4="0.4"/><feComposite operator=" xor " in2="nope"/><feComposite operator="bogus"/>` +
		`<feBlend mode="multiply" in2="f"/><feBlend mode="normal"/><feBlend mode=" color-dodge "/><feBlend mode="bogus"/>` +
		`<feColorMatrix type="saturate" values="0.5"/><feColorMatrix type="saturate"/><feColorMatrix type="hueRotate" values="90"/><feColorMatrix type="hueRotate" values="1 2"/><feColorMatrix type="luminanceToAlpha"/>` +
		`<feColorMatrix type="matrix" values="1 0 0 0 0 0 1 0 0 0 0 0 1 0 0 0 0 0 0.5 0"/><feColorMatrix values="1 2 3"/><feColorMatrix type="bogus" values=""/>` +
		`<feMerge><feMergeNode in="f"/><feMergeNode in="SourceGraphic"/><feMergeNode/><x:feMergeNode xmlns:x="urn:x"/><g/></feMerge><feMerge/>` +
		`<feDropShadow dx="1" dy="2" stdDeviation="3" flood-color="blue" result="ds"/><feDropShadow stdDeviation="-1" flood-color="inherit"/><feDropShadow width="-5" result="bad"/><feOffset in="ds"/><feOffset in="bad"/>` +
		`<feFlood flood-color="currentColor" color="green"/><feFlood flood-color="inherit"/><feFlood flood-color="bogus" flood-opacity="150%"/><feFlood flood-color="" flood-opacity="bogus"/><feFlood style="flood-color: red"/>` +
		`<feOffset width="-1"/><feOffset height="-1" x="bogus"/><x:feOffset xmlns:x="urn:x"/><feUnknown/><feFlood color-interpolation-filters="sRGB"/><feFlood color-interpolation-filters="inherit"/><feFlood color-interpolation-filters="bogus"/>`
	filters := `<filter id="a">` + prims + `</filter>` +
		`<filter id="b" filterUnits="userSpaceOnUse" x="5" y="10%" width="50" height="60%" primitiveUnits="objectBoundingBox" color-interpolation-filters="sRGB" flood-color="lime">` + prims + `</filter>` +
		`<filter id="c" width="0"><feFlood/></filter><filter id="d" height="-1" filterUnits="userSpaceOnUse"><feFlood/></filter><filter id="e"/>` +
		`<filter id="f"><feFlood/><feTurbulence/><feImage/><feOffset/></filter><filter id="g"><feMorphology/></filter>` +
		`<filter id="h">` + strings.Repeat(`<feOffset dx="1"/>`, 70) + `</filter><filter id="i">` + strings.Repeat(`<feDropShadow/>`, 14) + `</filter>` +
		`<g color-interpolation-filters="sRGB"><filter id="j"><feFlood/><feFlood color-interpolation-filters="linearRGB"/></filter></g><clipPath id="cp"/>`
	uses.Reset()
	for _, ref := range []string{"url(#a)", "url(#b)", "url(#c)", "url(#d)", "url(#e)", "url(#f)", "url(#g)", "url(#h)", "url(#i)", "url(#j)", "url(#nope)", "url(#cp)", "url(#a", "none", " url(#a) ", "bogus",
		"blur(2px)", "blur(0)", "blur(1em)", "blur(1.5ex)", "blur(50%)", "blur(bogusem)", "drop-shadow(2px 3px 4px red)", "drop-shadow(1px 1px)", "drop-shadow(1px 1px currentColor)", "drop-shadow(1px 1px bogus)",
		"hue-rotate(90deg)", "saturate(0.5)", "grayscale(1.5)", "sepia(0.4)", "invert(30%)", "brightness(1.2)", "contrast(0.8)", "opacity(0.5)",
		"blur(1px) url(#a) saturate(2)", "url(#a) blur(1px)", "url(#f) blur(1px)", "url(#c) blur(1px)", "url(#nope) blur(1px)", "url(#h) blur(1px)", "blur(1px) bogus(2)", "blur(", "url(#a) url(#a)",
		strings.Repeat("blur(1px) ", 20) + strings.Repeat("drop-shadow(1px 1px) ", 14)} {
		fmt.Fprintf(&uses, `<rect width="80" height="80" filter="%s"/>`, ref)
	}
	docs["filter/filters"] = svg(`viewBox="0 0 200 100" color="purple" font-size="10"`, `<defs>`+filters+`</defs>`+uses.String()+
		`<g filter="url(#a)"><rect width="5" height="5"/></g><g filter="url(#nope)"><rect width="5" height="5"/></g><g filter="blur(1px)"/><text filter="url(#e)">a</text><text filter="url(#nope)">a</text><text filter="invert(1)">a</text>`)
	// Text.
	docs["text/space"] = svg(``, `<text>  a  b <tspan> c </tspan> d  </text><text xml:space="preserve">  a  b <tspan xml:space="default"> c  d </tspan> e </text><text> <tspan> </tspan> </text><text/><text>`+"\n\ta\r\n b\t"+`</text><text>a<tspan> </tspan>b</text><text>a <tspan>b</tspan></text><text><tspan>a </tspan> <tspan xml:space="bogus">b</tspan></text><text xml:space="preserve"> </text><text>a <tspan/></text><text>a <tspan> </tspan> </text><text>a <tspan> b </tspan><tspan> </tspan></text>`)
	docs["text/positions"] = svg(`font-size="20"`, `<text x="10 20, 30" y="5" dx="1 2" dy="3" rotate="10 20">abcdef</text><text x="10"><tspan x="50 60" y="7">ab</tspan>cd<tspan dy="5" rotate="45">ef</tspan></text><text x="1 bogus 3">abc</text><text rotate="bogus" dx="1em 2">abc</text><text x="">a</text>`+
		`<text x="5">a<tspan x="9"> </tspan>b</text><text y="1mm 2in">ab</text><text x="10" textLength="100">abc<tspan textLength="2em" lengthAdjust="spacingAndGlyphs">de</tspan></text><text textLength="-5">a</text><text textLength="bogus">a</text><text textLength="1e9">a</text><text textLength="50"/><text textLength="50"><tspan textLength="10"> </tspan>a  </text>`)
	docs["text/styles"] = svg(`font-size="20"`, `<text fill="red" text-decoration="underline" baseline-shift="super" dominant-baseline="middle">a<tspan fill="blue" text-decoration="overline" baseline-shift="sub" font-size="50%">b</tspan><tspan display="none">c</tspan><tspan visibility="hidden">d</tspan>e</text>`+
		`<g text-decoration="line-through" baseline-shift="5" dominant-baseline="hanging" fill="green"><text stroke="black">a<tspan>b</tspan></text></g><text visibility="hidden">a</text><text opacity="0.4" transform="rotate(5)">a</text><text display="none">a</text>`+
		`<text>a<title>t</title><desc>d</desc><metadata>m</metadata><tref href="#x"/><textPath href="#p">on <tspan>path</tspan></textPath><a>link</a><x:b xmlns:x="urn:x">foreign</x:b><textPath display="none">no</textPath><foo display="none">no</foo>z</text>`+
		`<text writing-mode="tb" text-orientation="upright" letter-spacing="2" word-spacing="1em" text-anchor="middle" direction="rtl" unicode-bidi="bidi-override">a b</text>`)
	docs["text/deep"] = svg(``, `<text>`+strings.Repeat(`<tspan>a`, 70)+strings.Repeat(`</tspan>`, 70)+`z</text>`)
	return docs
}

func TestRecordScenes(t *testing.T) {
	dir := os.Getenv("OMNIDOC_RECORD_DIR")
	if dir == "" {
		t.Skip("set OMNIDOC_RECORD_DIR to record the scenes")
	}
	f, err := os.Create(filepath.Join(dir, "svg-scenes.bin"))
	if err != nil {
		t.Fatal(err)
	}
	p := &portSceneWriter{w: bufio.NewWriter(f)}

	docs := portSceneDocs()
	names := make([]string, 0, len(docs))
	for n := range docs {
		names = append(names, n)
	}
	sort.Strings(names)
	for _, n := range names {
		p.add(n, []byte(docs[n]), true, nil)
	}
	p.add("error/not-svg", []byte(`<html/>`), true, nil)
	p.add("error/empty", nil, true, nil)

	// An inline <svg>: the sheets, the ancestors and the inherited values
	// of the host.
	inline := `<svg ` + portNS + ` id="r" class="icon" font-size="2em"><style>rect{opacity:0.7}</style><g><rect id="a" class="c" width="1em" height="5" fill="currentColor"/><text>t</text></g>` +
		`<defs><clipPath id="cp"><rect class="c" width="5" height="5"/></clipPath><mask id="m"><rect class="c" width="5" height="5"/></mask></defs><rect class="c" clip-path="url(#cp)" mask="url(#m)" width="9" height="9"/></svg>`
	sheet := `#side .c{fill:red; stroke:blue} .icon rect{stroke-width:3} svg{color:orange}`
	hosts := []*portHost{
		{},
		{sheets: []string{sheet}},
		{ancestors: []string{"div#side", "body"}},
		{sheets: []string{sheet}, ancestors: []string{"div#side", "body"}, color: color.RGBA{R: 1, G: 2, B: 3, A: 255}, fontSizePt: 30, fontFamily: "Host Font"},
		{color: color.RGBA{R: 9, G: 8, B: 7, A: 255}},
		{color: color.RGBA{R: 9, G: 8, B: 7, A: 0}, fontSizePt: -1},
		{fontSizePt: 24},
		{fontFamily: "serif"},
	}
	for i, h := range hosts {
		p.add(fmt.Sprintf("host/%d", i), []byte(inline), true, h)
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
	t.Logf("svg-scenes.bin: %d documents", p.cases)
}
