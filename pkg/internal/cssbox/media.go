package cssbox

import (
	"strconv"

	"github.com/nathanstitt/omnidoc/pkg/docx"
	gcss "github.com/nathanstitt/omnidoc/pkg/internal/css"
	lcssbox "github.com/nathanstitt/omnidoc/pkg/internal/layout/cssbox"
	"github.com/nathanstitt/omnidoc/pkg/resource"
)

// MediaLoader builds an in-memory ResourceLoader that resolves a drawing's "src"
// (set on the replaced image box) to media bytes: a body drawing's src is its
// relationship id in the document rels, a header/footer drawing's is the media
// part name (partImageSrc), so every media part is also keyed by its name. A
// document with no media yields an empty loader (every Load misses -> the engine
// paints a placeholder). Content type is left "" so the engine sniffs the format
// from the bytes.
func MediaLoader(d *docx.Document) resource.MapLoader {
	m := resource.MapLoader{}
	if d == nil {
		return m
	}
	for name, data := range d.Media {
		m[name] = resource.Resource{Data: data}
	}
	for id, rel := range d.Rels {
		if rel.External {
			continue
		}
		if data, ok := d.Media[rel.Target]; ok {
			m[id] = resource.Resource{Data: data}
		}
	}
	return m
}

// emuPerPt is the EMU-to-point conversion (914400 EMU = 1 inch = 72 pt).
const emuPerPt = 12700

// drawingBox lowers a DOCX drawing into an inline replaced image box. src is the
// rel id (resolved by MediaLoader); the extent (EMU) becomes width/height point
// attributes so the CSS replaced-sizing uses them (CSS width/height would
// override, but a DOCX drawing has no CSS). The box inherits the paragraph style
// so it flows inline. An ANCHORED drawing with square wrap and a left/right
// alignment lowers to a CSS float (text wraps beside it — the engine's float
// machinery); other anchor modes degrade to inline flow.
func drawingBox(dr *docx.Drawing, para gcss.ComputedStyle) *lcssbox.Box {
	cs := para
	cs.Display = "inline-block"
	// Reset block-level indent margins: this is an inline-block atom, so the
	// paragraph's MarginLeft/Right (from w:ind) would otherwise be applied a second
	// time as the image's own margins (double-indent).
	cs.MarginLeft = gcss.Length{}
	cs.MarginRight = gcss.Length{}
	cs.MarginTop = gcss.Length{}
	cs.MarginBottom = gcss.Length{}
	cs.TextIndent = gcss.Length{}
	attrs := map[string]string{"src": dr.RelID}
	if dr.WidthEMU > 0 {
		attrs["width"] = strconv.Itoa(int(dr.WidthEMU / emuPerPt))
	}
	if dr.HeightEMU > 0 {
		attrs["height"] = strconv.Itoa(int(dr.HeightEMU / emuPerPt))
	}
	return &lcssbox.Box{
		Kind:     lcssbox.BoxReplaced,
		Display:  lcssbox.DisplayInlineBlock,
		Style:    cs,
		Replaced: &lcssbox.ReplacedContent{Tag: "img", Attrs: attrs},
	}
}
