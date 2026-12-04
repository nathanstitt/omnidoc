package css

// Differential cases for the Rust port of the CSS layout engine
// (rust/crates/layout-css): the items of the one-page layout of the
// documents of TestRecordBoxTrees, at a viewport of 800 points. It runs
// only when OMNIDOC_RECORD_DIR is set:
//
//	OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/internal/layout/css -run TestRecordLayouts

import (
	"bufio"
	"bytes"
	"context"
	"encoding/binary"
	"fmt"
	"github.com/nathanstitt/omnidoc/pkg/internal/markdown"
	"image/color"
	"os"
	"path/filepath"
	"strings"
	"testing"

	gcss "github.com/nathanstitt/omnidoc/pkg/internal/css"
	"github.com/nathanstitt/omnidoc/pkg/internal/html"
	"github.com/nathanstitt/omnidoc/pkg/internal/layout"
	layoutfont "github.com/nathanstitt/omnidoc/pkg/internal/layout/font"
	"github.com/nathanstitt/omnidoc/pkg/resource"
)

// portItemNumbers gives an item as numbers, which the Rust port compares
// with a tolerance.
func portItemNumbers(it *layout.Item) []float64 {
	var n []float64
	b := func(v bool) float64 {
		if v {
			return 1
		}
		return 0
	}
	col := func(c color.RGBA) { n = append(n, float64(c.R), float64(c.G), float64(c.B), float64(c.A)) }
	radii := func(r layout.CornerRadii) {
		n = append(n, r.TL[0], r.TL[1], r.TR[0], r.TR[1], r.BR[0], r.BR[1], r.BL[0], r.BL[1])
	}
	rule := func(r *layout.RuleItem) {
		n = append(n, r.XPt, r.YPt, r.WPt, r.HPt)
		col(r.Color)
		radii(r.Radii)
	}
	switch it.Kind {
	case layout.GlyphKind:
		g := &it.Glyph
		n = append(n, g.XPt, g.YPt, g.SizePt, g.Rotate)
		col(g.Color)
		n = append(n, float64(g.GID), b(g.Outline != nil), b(g.Face != nil), float64(len(g.Runes)))
		for _, r := range g.Runes {
			n = append(n, float64(r))
		}
	case layout.RuleKind, layout.BackgroundKind, layout.ClipPushKind:
		rule(&it.Rule)
	case layout.BorderKind:
		bd := &it.Border
		n = append(n, bd.XPt, bd.YPt, bd.WPt, bd.HPt)
		col(bd.Color)
		n = append(n, float64(bd.Style), float64(bd.Side), b(bd.Ring != nil))
		if r := bd.Ring; r != nil {
			radii(r.Outer)
			radii(r.Inner)
			n = append(n, r.Top, r.Right, r.Bottom, r.Left)
		}
	case layout.ImageKind:
		im := &it.Image
		bounds := im.Img.Bounds()
		n = append(n, im.XPt, im.YPt, im.WPt, im.HPt, float64(im.Fit), im.PosX, im.PosY, float64(bounds.Dx()), float64(bounds.Dy()))
	case layout.BackgroundImageKind:
		bg := &it.BgImage
		n = append(n, b(bg.Img != nil), b(bg.Scene != nil), bg.SceneW, bg.SceneH, bg.IntrinsicW, bg.IntrinsicH,
			bg.OriginX, bg.OriginY, bg.OriginW, bg.OriginH, bg.ClipX, bg.ClipY, bg.ClipW, bg.ClipH,
			float64(bg.SizeKind), bg.SizeW, bg.SizeH, bg.PosXFrac, bg.PosYFrac, bg.PosXPx, bg.PosYPx,
			b(bg.PosXIsPct), b(bg.PosYIsPct), b(bg.RepeatX), b(bg.RepeatY), b(bg.Gradient != nil))
		if g := bg.Gradient; g != nil {
			n = append(n, float64(g.Kind), g.X0, g.Y0, g.X1, g.Y1, g.CX, g.CY, g.RX, g.RY, b(g.Repeating), float64(len(g.Stops)))
			for _, s := range g.Stops {
				n = append(n, s.Pos)
				col(s.Color)
			}
		}
	case layout.VectorKind:
		v := &it.Vector
		n = append(n, v.XPt, v.YPt, v.WPt, v.HPt, b(v.Scene != nil))
	case layout.TransformPushKind:
		m := it.Transform
		n = append(n, m.A, m.B, m.C, m.D, m.E, m.F)
	case layout.FilterPushKind:
		f := &it.Filter
		n = append(n, f.XPt, f.YPt, f.WPt, f.HPt, float64(len(f.Funcs)))
		for _, c := range f.ShadowColors {
			col(c)
		}
	case layout.ShadowKind:
		s := &it.Shadow
		n = append(n, s.XPt, s.YPt, s.WPt, s.HPt, s.OffsetX, s.OffsetY, s.Blur, s.Spread, b(s.Inset))
		col(s.Color)
	}
	return n
}

// portFlexDocs gives generated flex documents: each has borders and
// backgrounds, so that the geometry shows in the items too.
func portFlexDocs() []string {
	const items = `<div class="i" style="width:120px">alpha beta</div>` +
		`<div class="i" style="flex:1 1 60px;margin:4px">gamma<br>delta epsilon</div>` +
		`<div class="i" style="flex:2 0 auto;align-self:%s;order:%d;min-width:30px;max-width:260px">zeta eta theta iota</div>` +
		`<span>loose text</span>` +
		`<div class="i" style="margin-left:auto;height:%s;font-size:20px">k</div>`
	var out []string
	n := 0
	for _, dir := range []string{"row", "row-reverse", "column", "column-reverse"} {
		for _, wrap := range []string{"nowrap", "wrap", "wrap-reverse"} {
			for _, justify := range []string{"flex-start", "flex-end", "center", "space-between", "space-around", "space-evenly"} {
				n++
				align := []string{"stretch", "flex-start", "flex-end", "center", "baseline"}[n%5]
				self := []string{"auto", "center", "flex-end", "stretch", "baseline"}[(n/5)%5]
				content := []string{"normal", "center", "space-between", "flex-end", "space-around", "stretch"}[n%6]
				width := []string{"700px", "300px", "auto", "150px"}[n%4]
				height := []string{"auto", "220px", "90px"}[n%3]
				gap := []string{"0", "6px 10px", "1em"}[(n/2)%3]
				rtl := []string{"ltr", "rtl"}[(n/7)%2]
				itemH := []string{"auto", "30px"}[(n/3)%2]
				body := fmt.Sprintf(items, self, n%3-1, itemH)
				out = append(out, fmt.Sprintf(`<style>.c{display:flex;flex-direction:%s;flex-wrap:%s;justify-content:%s;`+
					`align-items:%s;align-content:%s;width:%s;height:%s;gap:%s;direction:%s;border:2px solid #333;padding:3px}`+
					`.i{border:1px solid #06c;background:#def;padding:2px}</style><div class="c">%s</div><p>after</p>`,
					dir, wrap, justify, align, content, width, height, gap, rtl, body))
			}
		}
	}
	return out
}

// portTableDocs gives generated table documents: border models, layout
// algorithms, spans, captions, column and row groups, alignment.
func portTableDocs() []string {
	const rows = `<caption style="caption-side:%s">A caption of the table</caption>` +
		`<colgroup style="background:#fee"><col style="width:%s"><col span="2" style="background:#efe"></colgroup>` +
		`<thead style="background:#ddd"><tr><th>Head one</th><th colspan="2">Head two and three</th><th>H4</th></tr></thead>` +
		`<tfoot><tr style="background:#eef"><td>foot</td><td>f2</td><td></td><td style="width:%s">f4</td></tr></tfoot>` +
		`<tbody><tr><td rowspan="2" style="vertical-align:%s">tall cell with some words that wrap</td>` +
		`<td style="border:3px %s #c00;font-size:20px">b</td><td>c<br>c2<br>c3</td><td style="vertical-align:%s">d</td></tr>` +
		`<tr><td colspan="2" style="width:%s;padding:6px">wide cell</td><td rowspan="3">r3</td></tr>` +
		`<tr><td></td><td style="border-style:hidden">x</td><td><div style="height:30px;background:#9cf">block</div></td></tr></tbody>` +
		`<tr><td>loose row</td><td colspan="9">far</td></tr>`
	var out []string
	n := 0
	for _, collapse := range []string{"separate", "collapse"} {
		for _, algo := range []string{"auto", "fixed"} {
			for _, width := range []string{"auto", "100%", "420px", "60%", "90px"} {
				for _, dir := range []string{"ltr", "rtl"} {
					n++
					side := []string{"top", "bottom"}[n%2]
					colW := []string{"auto", "80px", "25%"}[n%3]
					footW := []string{"auto", "40px", "30%"}[(n/2)%3]
					va1 := []string{"top", "middle", "bottom", "baseline"}[n%4]
					va2 := []string{"baseline", "bottom", "middle", "top"}[(n/3)%4]
					bs := []string{"solid", "double", "dashed", "dotted", "ridge"}[n%5]
					wide := []string{"auto", "200px", "50%"}[(n/4)%3]
					spacing := []string{"2px", "0", "6px 3px"}[n%3]
					empty := []string{"show", "hide"}[(n/5)%2]
					body := fmt.Sprintf(rows, side, colW, footW, va1, bs, va2, wide)
					out = append(out, fmt.Sprintf(`<style>table{border-collapse:%s;table-layout:%s;width:%s;direction:%s;`+
						`border-spacing:%s;empty-cells:%s;border:2px solid #333}td,th{border:1px solid #666;padding:2px}</style>`+
						`<p>before</p><table>%s</table><p>after</p>`, collapse, algo, width, dir, spacing, empty, body))
				}
			}
		}
	}
	return out
}

// portGridDocs gives generated grid documents: track lists, placement,
// auto flow, spans, named areas, alignment, gaps.
func portGridDocs() []string {
	const items = `<div class="i" style="grid-column:%s">one</div>` +
		`<div class="i" style="grid-row:span 2;font-size:22px">two two two</div>` +
		`<div class="i" style="grid-area:%s">three<br>lines<br>here</div>` +
		`<div class="i" style="justify-self:%s;align-self:%s">4</div>` +
		`<div class="i" style="width:60px;height:%s">five</div>` +
		`loose text <b>bold</b>` +
		`<div class="i" style="grid-column:-2;grid-row:%s">six six</div>` +
		`<div class="i">seven</div><div class="i" style="grid-column:span 3">eight is a long item with words</div>`
	columns := []string{"100px 1fr 2fr", "repeat(3, 1fr)", "auto auto auto", "minmax(60px, 1fr) 120px auto 10%",
		"repeat(auto-fill, 110px)", "none", "min-content max-content 1fr", "2fr minmax(0, 1fr)"}
	var out []string
	n := 0
	for _, cols := range columns {
		for _, flow := range []string{"row", "column", "row dense", "column dense"} {
			for _, display := range []string{"grid", "inline-grid"} {
				n++
				rows := []string{"none", "40px auto", "repeat(2, minmax(30px, auto))", "1fr 2fr 1fr"}[n%4]
				areas := []string{"none", `"a a b" "c d b"`, `"a b" "a c" ". c"`}[n%3]
				autoRows := []string{"auto", "50px", "minmax(20px, auto) 35px"}[(n/2)%3]
				autoCols := []string{"auto", "70px", "1fr"}[(n/3)%3]
				justify := []string{"normal", "center", "space-between", "end", "stretch", "space-evenly"}[n%6]
				alignC := []string{"normal", "end", "center", "stretch", "space-around"}[(n/2)%5]
				justifyI := []string{"stretch", "start", "center", "end"}[n%4]
				alignI := []string{"stretch", "center", "baseline", "end", "start"}[(n/3)%5]
				width := []string{"auto", "640px", "300px"}[n%3]
				height := []string{"auto", "400px", "150px"}[(n/4)%3]
				gap := []string{"0", "8px", "4px 12px"}[(n/5)%3]
				dir := []string{"ltr", "rtl"}[(n/7)%2]
				col := []string{"auto", "2", "1 / 3", "span 2", "2 / span 2", "-1"}[n%6]
				area := []string{"auto", "a", "c", "2 / 1 / 4 / 3", "b"}[n%5]
				js := []string{"auto", "end", "center", "start"}[(n/2)%4]
				as := []string{"auto", "start", "end", "center", "baseline"}[(n/3)%5]
				itemH := []string{"auto", "30px"}[(n/2)%2]
				row := []string{"auto", "1", "3", "span 2"}[(n/3)%4]
				body := fmt.Sprintf(items, col, area, js, as, itemH, row)
				out = append(out, fmt.Sprintf(`<style>.g{display:%s;grid-template-columns:%s;grid-template-rows:%s;`+
					`grid-template-areas:%s;grid-auto-flow:%s;grid-auto-rows:%s;grid-auto-columns:%s;justify-content:%s;`+
					`align-content:%s;justify-items:%s;align-items:%s;width:%s;height:%s;gap:%s;direction:%s;`+
					`border:2px solid #333;padding:3px}.i{border:1px solid #06c;background:#def;padding:2px}</style>`+
					`<p>before</p><div class="g">%s</div><p>after</p>`,
					display, cols, rows, areas, flow, autoRows, autoCols, justify, alignC, justifyI, alignI, width, height, gap, dir, body))
			}
		}
	}
	return out
}

// portFragments writes the geometry of a fragment tree, in tree order.
func portFragments(put func(any), f *Fragment, count *int) {
	*count++
	put([4]float64{f.X, f.Y, f.W, f.H})
	put([4]uint32{uint32(len(f.Children)), uint32(len(f.Floats)), uint32(len(f.Positioned)), uint32(len(f.Lines))})
	for _, c := range f.Children {
		portFragments(put, c, count)
	}
	for _, c := range f.Floats {
		portFragments(put, c, count)
	}
}

// portPagedDocs gives generated documents for pagination: @page rules
// with sizes, margins, margin boxes, named pages, marks and bleed; forced
// and avoided breaks; widows and orphans; tables with headers; floats and
// positioned boxes; running elements and named strings.
func portPagedDocs() []string {
	para := strings.Repeat("The quick brown fox jumps over the lazy dog and runs far away. ", 9)
	long := strings.Repeat("Pack my box with five dozen liquor jugs, then send it to the port. ", 30)
	var rows strings.Builder
	for i := 0; i < 14; i++ {
		fmt.Fprintf(&rows, `<tr><td>row %d</td><td>%s</td><td style="background:#efe">c%d</td></tr>`, i, para[:60+i*17], i)
	}
	var items strings.Builder
	for i := 0; i < 12; i++ {
		fmt.Fprintf(&items, `<div class="it" style="height:%dpx">item %d</div>`, 40+i*13, i)
	}
	var out []string
	n := 0
	for _, size := range []string{"300pt 400pt", "A5", "400pt 260pt landscape", ""} {
		for _, margin := range []string{"30pt 40pt", "0", "50pt 20pt 60pt 35pt"} {
			for _, extra := range []string{"", "marks:crop cross;bleed:6pt;", "marks:crop;", "bleed:4pt;"} {
				n++
				sizeDecl := ""
				if size != "" {
					sizeDecl = "size:" + size + ";"
				}
				widows := []int{2, 1, 4}[n%3]
				orphans := []int{2, 3, 1}[(n/2)%3]
				collapse := []string{"separate", "collapse"}[n%2]
				inside := []string{"auto", "avoid"}[(n/3)%2]
				h2break := []string{"page", "auto", "always", "avoid"}[n%4]
				bodyDeco := []string{"", "border:3px solid #933;background:#fffbe6;", "background:#eef;"}[n%3]
				fixed := []string{"bottom:4px;right:6px", "top:5px;left:5px", "bottom:10px;top:auto;left:0"}[n%3]
				named := []string{"", "page:wide;", "page:narrow;"}[(n/2)%3]
				rel := []string{"", "position:relative;top:6px;left:9px;"}[(n/5)%2]
				filter := []string{"", "filter:blur(2px);", "filter:drop-shadow(2px 2px 2px #000);"}[(n/7)%3]
				out = append(out, fmt.Sprintf(`<style>`+
					`@page{%smargin:%s;%s@top-center{content:"Doc " counter(page) " / " counter(pages);font-size:9pt;color:#333}`+
					`@bottom-right{content:string(chapter);text-align:right}@top-left{content:element(hdr)}`+
					`@bottom-left-corner{content:"c"}@left-middle{content:string(chapter, first)}@bottom-center{content:counter(page, upper-roman)}}`+
					`@page :first{margin-top:70pt;@top-center{content:"First"}}`+
					`@page wide{size:520pt 300pt;margin:25pt;@top-right{content:"wide " string(chapter, start)}}`+
					`@page narrow{size:240pt 380pt;margin:18pt}`+
					`body{%s}p{widows:%d;orphans:%d;margin:8px 0}h2{string-set:chapter "Ch. " content();break-before:%s;break-after:avoid}`+
					`table{border-collapse:%s;width:100%%;border:2px solid #333}td,th{border:1px solid #777;padding:3px}`+
					`.keep{break-inside:%s;border:2px solid #06c;padding:5px;background:linear-gradient(#fff,#cde)}`+
					`.flex{display:flex;flex-wrap:wrap;gap:6px;border:1px solid #999}.it{width:110px;background:#fdd;border:1px solid #c66}`+
					`.grid{display:grid;grid-template-columns:1fr 1fr;gap:5px}`+
					`.hdr{position:running(hdr);font-size:8pt;border-bottom:1px solid #000}.fx{position:fixed;%s;width:60px;background:#ff0}`+
					`.fl{float:right;width:90px;height:150px;background:#cfc;margin:4px}.alt{%s}.long{%s%sbackground:#f7f7f7 linear-gradient(90deg,#fff,#eee);border:1px solid #aaa;padding:4px}`+
					`</style><div class="hdr">Running <b>header</b></div><div class="fx">fixed</div>`+
					`<h1>Title</h1><p>%s</p><div class="fl">float</div><p>%s</p>`+
					`<h2>One</h2><div class="keep"><p>%s</p><p>%s</p></div><p class="long">%s</p>`+
					`<h2>Two</h2><table><caption>Rows</caption><thead><tr><th>A</th><th>B</th><th>C</th></tr></thead><tbody>%s</tbody></table>`+
					`<div class="alt"><h2>Three</h2><p>%s</p><div class="flex">%s</div></div>`+
					`<div style="break-before:page"><p>after a forced break</p><div class="grid">%s</div><p style="break-after:page">x</p><p>%s</p></div>`+
					`<div><div><p>nested</p><p style="break-before:always">nested forced</p><p>%s</p></div></div>`+
					`<div>%s<p>after loose text</p></div>%s<p>last</p>`,
					sizeDecl, margin, extra, bodyDeco, widows, orphans, h2break, collapse, inside, fixed, named, rel, filter,
					para, para, para, para, long, rows.String(), para, items.String(), items.String(), long, para, long, long))
			}
		}
	}
	return out
}

// portItems writes the items of a page.
func portItems(put func(any), page *layout.Page) int {
	put([2]float64{page.WidthPt, page.HeightPt})
	put(uint32(len(page.Items)))
	for k := range page.Items {
		it := &page.Items[k]
		n := portItemNumbers(it)
		put(uint8(it.Kind))
		put(uint32(len(n)))
		put(n)
	}
	return len(page.Items)
}

// TestRecordPagedLayouts records the pages of each document in two modes:
// LayoutPaged at 800 by 260 points (screen media), and LayoutPagedDoc with
// the @page rules and a fallback page of 420 by 300 points (print media).
func TestRecordPagedLayouts(t *testing.T) {
	dir := os.Getenv("OMNIDOC_RECORD_DIR")
	if dir == "" {
		t.Skip("set OMNIDOC_RECORD_DIR to record paged layouts for the Rust port")
	}
	out, err := os.Create(filepath.Join(dir, "paged-cases.bin"))
	if err != nil {
		t.Fatal(err)
	}
	defer out.Close()
	w := bufio.NewWriterSize(out, 1<<20)
	put := func(v any) { _ = binary.Write(w, binary.LittleEndian, v) }
	_, _ = w.WriteString("OPGV1\x00")

	showcaseDir := filepath.Join("..", "..", "..", "..", "testdata", "htmldoc")
	showcase, err := os.ReadFile(filepath.Join(showcaseDir, "index.html"))
	if err != nil {
		t.Fatal(err)
	}
	docs := append([]string{string(showcase)}, portHTMLLiterals(t)...)
	docs = append(docs, portPagedDocs()...)
	// The sources, for the paint recorder (pkg/omnidoc TestRecordPaintOps).
	var srcs bytes.Buffer
	_ = binary.Write(&srcs, binary.LittleEndian, uint32(len(docs)))
	for _, src := range docs {
		_ = binary.Write(&srcs, binary.LittleEndian, uint32(len(src)))
		srcs.WriteString(src)
	}
	if err := os.WriteFile(filepath.Join(dir, "html-docs.bin"), srcs.Bytes(), 0o644); err != nil {
		t.Fatal(err)
	}
	faces := layoutfont.NewFaceCache()
	put(uint32(len(docs)))
	pageCount, items := 0, 0
	for i, src := range docs {
		put(uint32(len(src)))
		_, _ = w.WriteString(src)
		var loader resource.ResourceLoader
		if i == 0 {
			loader = resource.DirLoader{Base: showcaseDir}
		}
		put(i == 0)
		doc, err := html.Parse([]byte(src))
		put(err == nil)
		if err != nil {
			continue
		}
		for mode := 0; mode < 2; mode++ {
			media := gcss.MediaScreen
			if mode == 1 {
				media = gcss.MediaPrint
			}
			root, _, pageRules, running, err := BuildWithFontsPagesRunningMedia(context.Background(), doc, loader, media, nil)
			if err != nil {
				t.Fatalf("document %d: %v", i, err)
			}
			logs := 0
			e := New(faces, loader, func(string, ...any) { logs++ })
			e.SetAuthorSheets(doc.AuthorSheets)
			var pages *layout.Pages
			if mode == 0 {
				pages, err = e.LayoutPaged(context.Background(), root, 800, 260)
			} else {
				pages, err = e.LayoutPagedDoc(context.Background(), root, PagedConfig{
					Paged: true, FallbackW: 420, FallbackH: 300, Pages: pageRules, Running: running,
				})
			}
			if err != nil {
				t.Fatalf("document %d: %v", i, err)
			}
			c := pages.CanvasBackground
			put([4]uint8{c.R, c.G, c.B, c.A})
			put(uint32(logs))
			put(uint32(len(pages.Pages)))
			for k := range pages.Pages {
				items += portItems(put, &pages.Pages[k])
				pageCount++
			}
		}
	}
	if err := w.Flush(); err != nil {
		t.Fatal(err)
	}
	t.Logf("recorded %d documents, %d pages, %d items", len(docs), pageCount, items)
}

func TestRecordLayouts(t *testing.T) {
	dir := os.Getenv("OMNIDOC_RECORD_DIR")
	if dir == "" {
		t.Skip("set OMNIDOC_RECORD_DIR to record layouts for the Rust port")
	}
	out, err := os.Create(filepath.Join(dir, "layout-cases.bin"))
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
	_, _ = w.WriteString("OLYV2\x00")

	showcaseDir := filepath.Join("..", "..", "..", "..", "testdata", "htmldoc")
	showcase, err := os.ReadFile(filepath.Join(showcaseDir, "index.html"))
	if err != nil {
		t.Fatal(err)
	}
	docs := append([]string{string(showcase)}, portHTMLLiterals(t)...)
	docs = append(docs, portFlexDocs()...)
	docs = append(docs, portTableDocs()...)
	docs = append(docs, portGridDocs()...)
	// Markdown documents of the repository, as the Markdown frontend makes
	// them: long text in table cells with right alignment.
	for _, p := range []string{"testdata/fonts/PROVENANCE.md"} {
		src, err := os.ReadFile(filepath.Join("..", "..", "..", "..", p))
		if err != nil {
			t.Fatal(err)
		}
		h, err := markdown.ToHTML(src)
		if err != nil {
			t.Fatal(err)
		}
		docs = append(docs, string(h))
	}
	faces := layoutfont.NewFaceCache()
	put(uint32(len(docs)))
	items, fragments := 0, 0
	for i, src := range docs {
		str(src)
		var loader resource.ResourceLoader
		if i == 0 {
			loader = resource.DirLoader{Base: showcaseDir}
		}
		put(i == 0)
		doc, err := html.Parse([]byte(src))
		put(err == nil)
		if err != nil {
			continue
		}
		root, _, _, _, err := BuildWithFontsPagesRunningMedia(context.Background(), doc, loader, gcss.MediaScreen, nil)
		if err != nil {
			t.Fatalf("document %d: %v", i, err)
		}
		// The fragment tree, from a box tree and a layout of its own:
		// Layout takes the canvas background out of the box tree.
		treeRoot, _, _, _, err := BuildWithFontsPagesRunningMedia(context.Background(), doc, loader, gcss.MediaScreen, nil)
		if err != nil {
			t.Fatalf("document %d: %v", i, err)
		}
		propagateCanvasBackground(treeRoot)
		tree := New(faces, loader, nil)
		tree.SetAuthorSheets(doc.AuthorSheets)
		portFragments(put, tree.layoutTree(context.Background(), treeRoot, 800), &fragments)
		logs := 0
		e := New(faces, loader, func(string, ...any) { logs++ })
		e.SetAuthorSheets(doc.AuthorSheets)
		pages, err := e.Layout(context.Background(), root, 800)
		if err != nil {
			t.Fatalf("document %d: %v", i, err)
		}
		page := &pages.Pages[0]
		put([2]float64{page.WidthPt, page.HeightPt})
		c := pages.CanvasBackground
		put([4]uint8{c.R, c.G, c.B, c.A})
		put(uint32(logs))
		put(uint32(len(page.Items)))
		for k := range page.Items {
			it := &page.Items[k]
			n := portItemNumbers(it)
			put(uint8(it.Kind))
			put(uint32(len(n)))
			put(n)
			items++
		}
	}
	if err := w.Flush(); err != nil {
		t.Fatal(err)
	}
	t.Logf("recorded %d documents, %d items, %d fragments", len(docs), items, fragments)
}
