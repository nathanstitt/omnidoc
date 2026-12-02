package omnidoc

// Paint recorder for the Rust port (rust/crates/layout-paint): the Device
// calls of paint.PaintPage for laid out HTML pages.
//
// It reads the documents that the layout recorder wrote
// (pkg/internal/layout/css TestRecordPagedLayouts gives html-docs.bin) and
// adds documents for the paint code: border styles, rounded corners,
// shadows, filters, gradients, background images, object-fit, transforms
// and form controls.
//
//	OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/omnidoc -run TestRecordPaintOps

import (
	"bufio"
	"bytes"
	"context"
	"encoding/base64"
	"encoding/binary"
	"fmt"
	"image"
	"image/color"
	"image/draw"
	"image/png"
	"math"
	"net/url"
	"os"
	"path/filepath"
	"strings"
	"testing"

	gcss "github.com/nathanstitt/omnidoc/pkg/internal/css"
	"github.com/nathanstitt/omnidoc/pkg/internal/html"
	layoutcss "github.com/nathanstitt/omnidoc/pkg/internal/layout/css"
	layoutfont "github.com/nathanstitt/omnidoc/pkg/internal/layout/font"
	"github.com/nathanstitt/omnidoc/pkg/internal/layout/paint"
	"github.com/nathanstitt/omnidoc/pkg/internal/raster"
	"github.com/nathanstitt/omnidoc/pkg/internal/render"
	"github.com/nathanstitt/omnidoc/pkg/resource"
)

// paintRecordScale is device pixels for each point.
const paintRecordScale = 1.5

// paintRecordPages is the limit of recorded pages for each document.
const paintRecordPages = 3

// paintDocs gives documents for the paint code.
func paintDocs() []string {
	// A 6 by 4 image with opaque, transparent and partly transparent pixels.
	img := image.NewNRGBA(image.Rect(0, 0, 6, 4))
	for y := 0; y < 4; y++ {
		for x := 0; x < 6; x++ {
			img.SetNRGBA(x, y, color.NRGBA{R: uint8(40 * x), G: uint8(60 * y), B: 200, A: uint8(255 - 30*((x+y)%4))})
		}
	}
	var pngBytes bytes.Buffer
	_ = png.Encode(&pngBytes, img)
	dataURL := "data:image/png;base64," + base64.StdEncoding.EncodeToString(pngBytes.Bytes())

	var out []string
	styles := []string{"solid", "dashed", "dotted", "double", "groove", "ridge", "inset", "outset"}
	for i, style := range styles {
		radius := []string{"0", "8px", "50%", "12px 4px 20px 0 / 6px"}[i%4]
		out = append(out, fmt.Sprintf(`<style>div{margin:12px;padding:6px;width:200px}`+
			`.a{border:%dpx %s #c33;border-left-color:#36c;border-bottom-width:9px}`+
			`.b{border:4px %s #284;border-radius:%s;background:#ffe}`+
			`.c{border-top:6px %s #000;border-right:2px solid #999;background:#eef;border-radius:%s}</style>`+
			`<div class="a">side borders</div><div class="b">rounded</div><div class="c">two sides</div>`,
			2+i, style, style, radius, style, radius))
	}
	shadows := []string{"4px 4px #0008", "0 0 6px 2px rgba(200,0,0,.6)", "inset 2px 2px 5px #000", "inset 0 0 0 3px #06c",
		"3px 3px 4px -2px #333, -3px -3px 0 #c00", "10px 10px 0 -30px #000", "0 2px 8px #0006, inset 0 1px 3px #fff"}
	for i, shadow := range shadows {
		out = append(out, fmt.Sprintf(`<style>div{margin:30px;padding:10px;width:%dpx;background:#fff;border:1px solid #888;`+
			`box-shadow:%s;border-radius:%s}</style><div>shadow box</div><div style="transform:rotate(%ddeg)">turned</div>`,
			120+i*20, shadow, []string{"0", "6px"}[i%2], i*7))
	}
	filters := []string{"blur(2px)", "drop-shadow(3px 3px 2px #c00)", "grayscale(1)", "sepia(.7)", "invert(1)", "brightness(1.4)",
		"contrast(.5)", "opacity(.4)", "saturate(3)", "hue-rotate(120deg)", "blur(1px) drop-shadow(2px 2px 0 blue) invert(.3)",
		"drop-shadow(0 0 3px)"}
	for i, f := range filters {
		out = append(out, fmt.Sprintf(`<style>.f{filter:%s;margin:20px;padding:8px;width:180px;background:#fd8;border:2px solid #360;color:#104}`+
			`.g{filter:opacity(.8)}</style><div class="f">filtered <b>text</b><div class="g" style="background:#8cf">nested %d</div></div><p>plain</p>`, f, i))
	}
	gradients := []string{"linear-gradient(#f00, #00f)", "linear-gradient(45deg, #ff0 10%, rgba(0,128,0,.5) 60%, transparent)",
		"linear-gradient(to right, red, red 30%, blue 30%, blue)", "radial-gradient(circle, #fff, #06c)",
		"radial-gradient(ellipse at 20% 30%, #f80 0, #000 70%)", "repeating-linear-gradient(90deg, #000 0 5px, #fff 5px 12px)",
		"repeating-radial-gradient(circle at center, #c00 0 6px, #fc0 6px 14px)", "linear-gradient(to bottom left, #0cf, #c0f)"}
	for i, g := range gradients {
		size := []string{"auto", "40px 30px", "50% 100%", "cover"}[i%4]
		repeat := []string{"repeat", "no-repeat", "repeat-x", "repeat-y"}[(i/2)%4]
		out = append(out, fmt.Sprintf(`<style>div{margin:10px;width:240px;height:90px;border:3px solid #333;background:%s;`+
			`background-size:%s;background-repeat:%s;background-position:%s;border-radius:%s}</style><div></div>`+
			`<div style="background-clip:content-box;background-origin:border-box;padding:12px">in</div>`,
			g, size, repeat, []string{"0 0", "center", "10px 20%", "right bottom"}[i%4], []string{"0", "14px"}[i%2]))
	}
	fits := []string{"fill", "contain", "cover", "none", "scale-down"}
	for i, fit := range fits {
		out = append(out, fmt.Sprintf(`<style>img{width:%dpx;height:%dpx;object-fit:%s;object-position:%s;border:2px solid #444;margin:6px}`+
			`div{width:150px;height:60px;margin:8px;background:#eee url(%s) %s;background-size:%s;background-repeat:%s}</style>`+
			`<img src="%s"><img src="%s" style="width:9px;height:40px"><img src="%s" style="width:auto;height:auto"><div></div>`,
			90+i*10, 50-i*5, fit, []string{"50% 50%", "0 0", "100% 20%"}[i%3], dataURL, []string{"0 0", "center", "5px 7px"}[i%3],
			[]string{"auto", "30px 20px", "contain", "cover", "100% 100%"}[i], []string{"repeat", "no-repeat", "repeat-x"}[i%3],
			dataURL, dataURL, dataURL))
	}
	transforms := []string{"rotate(15deg)", "scale(1.5, .8)", "translate(30px, -10px) rotate(-8deg)", "skewX(20deg)", "matrix(1, .2, -.3, 1, 5, 5)"}
	for i, tr := range transforms {
		out = append(out, fmt.Sprintf(`<style>div{margin:40px;padding:6px;width:140px;background:#cde;border:2px dashed #036;transform:%s}`+
			`span{text-decoration:underline;background:#ff0;border:1px solid red;padding:0 3px}s{color:#c00}</style>`+
			`<div>turned <span>inline box</span> <s>struck</s> text %d</div><p style="writing-mode:vertical-rl;height:120px">vertical</p>`, tr, i))
	}
	out = append(out, `<form><input type="text" value="text"><input placeholder="hint"><input type="password" value="secret">`+
		`<input type="checkbox" checked><input type="checkbox" disabled><input type="radio" checked><input type="radio">`+
		`<button>Button</button><input type="submit"><select><option>one<option selected>two</select>`+
		`<textarea rows="3" cols="12">area text</textarea><input type="text" value="off" disabled></form>`,
		`<ul><li>disc</li><li style="list-style-type:square">square</li></ul><ol><li>one</li><li>two</li></ol>`+
			`<table border="1" style="border-collapse:collapse"><tr><td style="border:3px double #c00">a</td><td>b</td></tr></table>`+
			`<div style="overflow:hidden;width:60px;height:20px;border-radius:8px;background:#9c9">clipped long content here</div>`)
	return append(out, svgPaintDocs()...)
}

// svgPaintDocs are HTML documents with SVG content: an inline <svg> (the
// page CSS and the inherited values reach it), an <img> of an SVG document,
// and an SVG background.
func svgPaintDocs() []string {
	uri := func(svg string) string {
		return "data:image/svg+xml;base64," + base64.StdEncoding.EncodeToString([]byte(svg))
	}
	// For a style attribute: a declaration list is divided at each ";", so
	// the URL has none.
	plain := func(dataURL string) string {
		raw, _ := base64.StdEncoding.DecodeString(strings.TrimPrefix(dataURL, "data:image/svg+xml;base64,"))
		return "data:image/svg+xml," + url.PathEscape(string(raw))
	}
	ns := `xmlns="http://www.w3.org/2000/svg"`
	sized := uri(`<svg ` + ns + ` width="40" height="20"><rect width="40" height="20" fill="teal"/><circle cx="10" cy="10" r="8" fill="gold"/></svg>`)
	boxed := uri(`<svg ` + ns + ` viewBox="0 0 10 20"><rect width="10" height="20" fill="navy"/><rect width="5" height="5" fill="red"/></svg>`)
	wide := uri(`<svg ` + ns + ` width="60" viewBox="0 0 30 10"><rect width="30" height="10" fill="green"/></svg>`)
	bare := uri(`<svg ` + ns + `><rect width="300" height="150" fill="orange"/><circle cx="150" cy="75" r="50"/></svg>`)
	tall := uri(`<svg ` + ns + ` height="30"><rect width="20" height="30" fill="purple"/></svg>`)
	broken := uri(`<svg ` + ns + ` width="40" height="20"><rect`)
	notSVG := uri(`<html/>`)
	return []string{
		`<style>#side .c{fill:red;stroke:blue} .icon rect{stroke-width:3} svg{color:orange} p svg circle{fill:currentColor} div > svg rect{opacity:.5} [data-k] .c{stroke-dasharray:2 1} li:nth-child(2) svg rect{fill:lime}</style>` +
			`<div id="side" data-k="1" style="color:green;font-size:20px"><svg class="icon" width="100" height="60"><rect class="c" width="2em" height="20"/><circle cx="60" cy="30" r="10" fill="currentColor"/><text y="55">text</text></svg></div>` +
			`<p style="color:purple;font-family:serif"><svg width="40" height="40"><circle cx="20" cy="20" r="15"/><text y="12" font-size="0.5em">s</text></svg></p>` +
			`<ul><li><svg width="20" height="20"><rect width="20" height="20"/></svg></li><li><svg width="20" height="20"><rect width="20" height="20"/></svg></li></ul>`,
		`<svg viewBox="0 0 10 20"><rect width="10" height="20" fill="navy"/></svg><svg width="60" viewBox="0 0 30 10"><rect width="30" height="10" fill="green"/></svg>` +
			`<svg><rect width="300" height="150" fill="orange"/></svg><svg height="30"><rect width="20" height="30"/></svg><svg></svg>` +
			`<svg width="40" height="20" style="width:90px;height:30px"><rect width="40" height="20" fill="teal"/></svg>` +
			`<svg width="40" height="20" style="width:50%;border:2px solid red;padding:3px;background:#eee"><circle cx="20" cy="10" r="9"/></svg>` +
			`<svg width="40" height="20" style="max-width:20px"><rect width="40" height="20"/></svg><div style="display:flex"><svg viewBox="0 0 4 4" style="flex:1"><rect width="4" height="4" fill="pink"/></svg><span>x</span></div>`,
		fmt.Sprintf(`<img src="%s"><img src="%s"><img src="%s"><img src="%s"><img src="%s"><img src="%s" style="width:90px;height:30px"><img src="%s" width="25"><img src="%s" style="height:40px;object-fit:contain">`,
			sized, boxed, wide, bare, tall, sized, boxed, sized),
		fmt.Sprintf(`<img src="%s"><img src="%s" width="30" height="12" style="background:#fcc"><img src="%s" alt="not svg"><img src="%s" style="width:10px;height:10px;border:1px solid"><p>after</p>`,
			broken, broken, notSVG, notSVG),
		fmt.Sprintf(`<style>div{width:120px;height:60px;margin:4px;border:1px solid #333;background-color:#eef}</style>`+
			`<div style="background-image:url(%s);background-repeat:no-repeat"></div><div style="background-image:url(%s);background-repeat:no-repeat;background-size:60px 50px;background-position:right bottom"></div>`+
			`<div style="background-image:url(%s)"></div><div style="background-image:url(%s);background-repeat:no-repeat;background-size:contain"></div>`+
			`<div style="background-image:url(%s);background-repeat:no-repeat;background-size:cover"></div><div style="background-image:url(%s);background-repeat:no-repeat"></div>`+
			`<div style="background-image:url(%s);background-repeat:no-repeat"></div><div style="background-image:url(%s);background-repeat:no-repeat;background-position:center"></div>`,
			plain(sized), plain(sized), plain(sized), plain(boxed), plain(wide), plain(bare), plain(broken), plain(tall)) +
			`<span style="color:#c0c;font-size:30px"><svg width="20" height="20"><rect width="1em" height="20" fill="currentColor"/></svg></span>`,
	}
}

func TestRecordPaintOps(t *testing.T) {
	dir := os.Getenv("OMNIDOC_RECORD_DIR")
	if dir == "" {
		t.Skip("set OMNIDOC_RECORD_DIR to record paint ops for the Rust port")
	}
	raw, err := os.ReadFile(filepath.Join(dir, "html-docs.bin"))
	if err != nil {
		t.Skipf("no html-docs.bin (run TestRecordPagedLayouts of pkg/internal/layout/css first): %v", err)
	}
	var docs []string
	n := binary.LittleEndian.Uint32(raw)
	raw = raw[4:]
	for i := uint32(0); i < n; i++ {
		l := binary.LittleEndian.Uint32(raw)
		docs = append(docs, string(raw[4:4+l]))
		raw = raw[4+l:]
	}
	layoutDocs := len(docs)
	docs = append(docs, paintDocs()...)

	out, err := os.Create(filepath.Join(dir, "paint-cases.bin"))
	if err != nil {
		t.Fatal(err)
	}
	defer out.Close()
	w := bufio.NewWriterSize(out, 1<<20)
	put := func(v any) { _ = binary.Write(w, binary.LittleEndian, v) }
	_, _ = w.WriteString("OPTV1\x00")
	showcaseDir := filepath.Join("..", "..", "testdata", "htmldoc")
	faces := layoutfont.NewFaceCache()
	put(uint32(len(docs)))
	pageCount, opCount := 0, 0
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
		// The documents of the layout recorder: every fourth (the paint
		// code is the same for each). The paint documents: all.
		record := i >= layoutDocs || i%4 == 0
		root, _, pageRules, running, err := layoutcss.BuildWithFontsPagesRunningMedia(context.Background(), doc, loader, gcss.MediaPrint, nil)
		if err != nil {
			t.Fatalf("document %d: %v", i, err)
		}
		// Not a page with two margin boxes or more: Go paints them in the
		// order of a map iteration, so the op order is not stable.
		for _, rule := range pageRules.Pages {
			if len(rule.Margin) > 1 {
				record = false
			}
		}
		put(record)
		if !record {
			continue
		}
		e := layoutcss.New(faces, loader, nil)
		e.SetAuthorSheets(doc.AuthorSheets)
		pages, err := e.LayoutPagedDoc(context.Background(), root, layoutcss.PagedConfig{
			Paged: true, FallbackW: 420, FallbackH: 300, Pages: pageRules, Running: running,
		})
		if err != nil {
			t.Fatalf("document %d: %v", i, err)
		}
		count := min(len(pages.Pages), paintRecordPages)
		put(uint32(count))
		for k := 0; k < count; k++ {
			page := &pages.Pages[k]
			pw, ph := int(math.Ceil(page.WidthPt*paintRecordScale)), int(math.Ceil(page.HeightPt*paintRecordScale))
			pw, ph = max(1, min(pw, 4000)), max(1, min(ph, 4000))
			img := image.NewRGBA(image.Rect(0, 0, pw, ph))
			bg := color.RGBA{0xFF, 0xFF, 0xFF, 0xFF}
			draw.Draw(img, img.Bounds(), image.NewUniform(bg), image.Point{}, draw.Src)
			var buf bytes.Buffer
			s := &recState{out: bufio.NewWriterSize(&buf, 1<<16), masks: map[*image.Alpha]int32{}}
			_, _ = s.out.WriteString("ODRV1\x00")
			s.u32(uint32(pw))
			s.u32(uint32(ph))
			s.rgba(bg)
			logs := 0
			dev := &recDevice{inner: raster.New(img), s: s}
			paint.PaintPageWithOptions(dev, page, render.Scale(paintRecordScale, paintRecordScale),
				paint.Options{Logf: func(string, ...any) { logs++ }})
			s.u8(opEnd)
			if err := s.out.Flush(); err != nil {
				t.Fatal(err)
			}
			put(uint32(logs))
			put(uint32(buf.Len()))
			_, _ = w.Write(buf.Bytes())
			pageCount++
			opCount += s.ops
		}
	}
	if err := w.Flush(); err != nil {
		t.Fatal(err)
	}
	t.Logf("recorded %d documents, %d pages, %d ops", len(docs), pageCount, opCount)
}
