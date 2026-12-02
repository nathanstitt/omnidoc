package omnidoc

import (
	"fmt"
	"strings"
)

// svgDrawDocs are SVG documents for the paths of the SVG draw
// (pkg/internal/svg/draw) that the resvg files do not reach: the limits, an
// opacity with a filter, a clip path or a marker, and filters that cannot
// run. TestRecordDeviceOps records them as "svgx-<name>" and writes each
// source next to its recording, for the Rust port (rust/crates/svg-draw).
func svgDrawDocs() map[string]string {
	svg := func(body string) string {
		return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 200 200">` + body + `</svg>`
	}
	defs := `<defs>` +
		`<linearGradient id="lg"><stop stop-color="red"/><stop offset="1" stop-color="blue"/></linearGradient>` +
		`<pattern id="pt" width="0.25" height="0.25"><rect width="20" height="20" fill="green"/><circle cx="30" cy="30" r="8" fill="url(#lg)"/></pattern>` +
		`<clipPath id="cp"><circle cx="100" cy="100" r="70"/></clipPath>` +
		`<clipPath id="cpb" clipPathUnits="objectBoundingBox" clip-path="url(#cp)"><rect x="0.1" y="0.1" width="0.8" height="0.5"/><rect x="0.4" y="0.4" width="0.5" height="0.5" clip-path="url(#cp)"/></clipPath>` +
		`<mask id="mk"><rect x="20" y="20" width="160" height="160" fill="white"/><circle cx="100" cy="100" r="30"/></mask>` +
		`<mask id="mkb" maskContentUnits="objectBoundingBox" mask-type="alpha" mask="url(#mk)"><rect width="1" height="0.5" fill-opacity="0.5"/></mask>` +
		`<mask id="mk0" width="0"><rect width="200" height="200" fill="white"/></mask>` +
		`<filter id="bl"><feGaussianBlur stdDeviation="3"/></filter>` +
		`<filter id="blu" filterUnits="userSpaceOnUse" x="10" y="10" width="150" height="150" primitiveUnits="objectBoundingBox"><feOffset dx="0.1" dy="0.05"/><feGaussianBlur stdDeviation="0.02"/></filter>` +
		`<filter id="mg"><feFlood flood-color="red" flood-opacity="0.5" x="20" y="20" width="60" height="60" result="a"/><feOffset in="SourceGraphic" dx="10" result="b"/><feMerge><feMergeNode in="a"/><feMergeNode in="b"/></feMerge></filter>` +
		`<filter id="un"><feTurbulence/></filter>` +
		`<filter id="big" filterUnits="userSpaceOnUse" x="-2000" y="-2000" width="4000" height="4000"><feOffset dx="5"/></filter>` +
		`<filter id="off" filterUnits="userSpaceOnUse" x="900" y="900" width="50" height="50"><feOffset dx="5"/></filter>` +
		`<filter id="bad"><feOffset width="-1"/></filter><filter id="zero" width="0"><feOffset/></filter>` +
		`<marker id="ma" markerWidth="6" markerHeight="6" refX="3" refY="3" orient="auto"><path d="M0 0 L6 3 L0 6 z" fill="red"/></marker>` +
		`<marker id="mr" markerWidth="8" markerHeight="4" refX="1" refY="2" orient="auto-start-reverse" viewBox="0 0 16 8" overflow="visible" markerUnits="userSpaceOnUse"><rect width="16" height="8" fill="blue" fill-opacity="0.5"/></marker>` +
		`<marker id="md" markerWidth="4" markerHeight="4" refX="2" refY="2" orient="30"><circle cx="2" cy="2" r="2" fill="green"/></marker>` +
		`<symbol id="sy" viewBox="0 0 10 10"><circle cx="5" cy="5" r="8" fill="orange"/></symbol>` +
		`</defs>`
	path := `d="M30 40 L90 40 C120 40 120 100 90 100 L30 100 z M140 30 L170 60 L140 90"`
	docs := map[string]string{
		"group-opacity":    `<g opacity="0.5"><rect x="20" y="20" width="80" height="80" fill="red"/><g opacity="0.5"><rect x="60" y="60" width="80" height="80" fill="blue"/></g></g><g opacity="0"><rect width="50" height="50"/></g><g opacity="1.5"><rect x="150" width="20" height="20"/></g>`,
		"group-clip-mask":  `<g clip-path="url(#cp)" mask="url(#mk)" opacity="0.8"><rect width="200" height="200" fill="red"/></g><g clip-path="url(#cpb)"><rect x="10" y="10" width="100" height="100"/></g><g mask="url(#mkb)"><rect x="10" y="10" width="100" height="100"/></g><g mask="url(#mk0)"><rect width="50" height="50"/></g>`,
		"group-filter":     `<g filter="url(#bl)" opacity="0.5" clip-path="url(#cp)" mask="url(#mk)"><rect x="30" y="30" width="100" height="100" fill="red"/><circle cx="150" cy="150" r="20"/></g><g filter="url(#blu)" opacity="0.7"><rect x="40" y="40" width="60" height="60" fill="blue"/></g><g filter="url(#bl)" opacity="0"><rect width="9" height="9"/></g><g filter="url(#bl)"/>`,
		"shape-opacity":    `<path ` + path + ` opacity="0.5" fill="red" stroke="blue" stroke-width="6" marker-start="url(#ma)" marker-mid="url(#md)" marker-end="url(#mr)"/><path ` + path + ` transform="translate(0 100)" opacity="0.5" fill="none" stroke="blue" stroke-width="3" stroke-dasharray="5 3" stroke-dashoffset="2" marker-start="url(#mr)" marker-end="url(#ma)"/>`,
		"shape-clip-mask":  `<path ` + path + ` opacity="0.6" clip-path="url(#cpb)" mask="url(#mkb)" fill="red" stroke="black" stroke-width="4" marker-mid="url(#ma)"/><rect x="100" y="100" width="80" height="80" clip-path="url(#cp)" fill="url(#lg)"/><rect x="5" y="150" width="40" height="40" mask="url(#mk0)"/>`,
		"shape-filter":     `<rect x="30" y="30" width="80" height="80" fill="red" stroke="blue" stroke-width="5" filter="url(#bl)" opacity="0.5" clip-path="url(#cp)" mask="url(#mk)"/><path ` + path + ` transform="translate(0 90) rotate(10)" fill="url(#lg)" stroke="black" filter="url(#mg)" opacity="0.7" marker-end="url(#ma)"/><rect x="150" width="40" height="40" filter="url(#blu)" clip-path="url(#cpb)"/>`,
		"filter-fallbacks": `<rect x="10" y="10" width="50" height="50" fill="red" filter="url(#un)"/><rect x="70" y="10" width="50" height="50" fill="red" filter="url(#un)" opacity="0.5"/><rect x="10" y="70" width="50" height="50" filter="url(#big)" opacity="0.5"/><rect x="70" y="70" width="50" height="50" filter="url(#off)"/><rect x="130" y="10" width="50" height="50" filter="url(#bad)"/><rect x="130" y="70" width="50" height="50" filter="url(#zero)"/><g filter="url(#un)" opacity="0.4" clip-path="url(#cp)"><rect x="10" y="130" width="50" height="50"/></g><rect x="70" y="130" width="50" height="50" filter="blur(2px) drop-shadow(3px 3px 2px red)" opacity="0.9"/><line x1="130" y1="150" x2="180" y2="150" stroke="black" filter="url(#bl)"/>`,
		"gradient-rule":    `<path d="M20 20 H120 V120 H20 z M50 50 H90 V90 H50 z" fill-rule="evenodd" fill="url(#lg)"/><path d="M20 20 H120 V120 H20 z M50 50 H90 V90 H50 z" transform="translate(70 70)" fill-rule="evenodd" fill="url(#lg) red" opacity="0.5" stroke="url(#lg) black"/><path d="M5 150 H60 V195 H5 z M20 160 H40 V180 H20 z" fill-rule="evenodd" fill="url(#pt)"/><path d="M5 150 H60 V195 H5 z M20 160 H40 V180 H20 z" transform="translate(0 -145)" fill-rule="evenodd" fill="url(#pt) green"/>`,
		"pattern-nesting": `<defs>` + func() string {
			var b strings.Builder
			b.WriteString(`<pattern id="n0" width="0.5" height="0.5"><rect width="30" height="30" fill="red"/></pattern>`)
			for i := 1; i <= 6; i++ {
				fmt.Fprintf(&b, `<pattern id="n%d" width="0.5" height="0.5"><rect width="60" height="60" fill="url(#n%d)" stroke="black"/></pattern>`, i, i-1)
			}
			return b.String()
		}() + `</defs><rect width="200" height="200" fill="url(#n6)"/><rect width="100" height="100" fill="url(#n3)" opacity="0.5"/>`,
		"pattern-cells":      `<defs><pattern id="tiny" patternUnits="userSpaceOnUse" width="0.5" height="0.5"><rect width="0.25" height="0.25"/></pattern><pattern id="skew" patternUnits="userSpaceOnUse" width="20" height="10" x="3" y="4" patternTransform="rotate(30) skewX(20)" viewBox="0 0 2 1"><rect width="1" height="1" fill="teal"/></pattern></defs><rect width="200" height="200" fill="url(#tiny)"/><rect x="50" y="50" width="100" height="100" fill="url(#skew)" opacity="0.5"/>`,
		"group-nesting":      strings.Repeat(`<g opacity="0.9">`, 20) + `<rect width="100" height="100" fill="red" stroke="blue" opacity="0.5"/><rect x="50" y="50" width="100" height="100" clip-path="url(#cp)"/>` + strings.Repeat(`</g>`, 20),
		"filter-nesting":     strings.Repeat(`<g filter="url(#bl)">`, 6) + `<rect x="50" y="50" width="100" height="100" fill="red"/>` + strings.Repeat(`</g>`, 6),
		"use-symbol":         `<use href="#sy" x="10" y="10" width="60" height="40" opacity="0.5"/><use href="#sy" x="100" y="10" width="60" height="40" overflow="visible" filter="url(#bl)"/><g transform="rotate(20 100 100)"><use href="#sy" x="50" y="100" width="80" height="80"/></g>`,
		"markers":            `<path d="M20 20 L60 20 L60 60 z" stroke="black" fill="none" marker-start="url(#ma)" marker-mid="url(#ma)" marker-end="url(#ma)"/><path d="M100 20 A30 30 0 0 1 160 20 A30 30 0 0 1 100 20" stroke="black" fill="none" marker-mid="url(#mr)" marker-start="url(#mr)"/><polyline points="20,100 50,130 20,160 20,160 60,160" stroke="black" stroke-width="3" fill="none" marker-start="url(#md)" marker-mid="url(#ma)" marker-end="url(#mr)"/><line x1="100" y1="100" x2="100" y2="100" stroke="black" marker-start="url(#ma)" marker-end="url(#ma)"/><path d="M120 120 L180 120 M120 150 L180 180" stroke="black" stroke-width="0" marker-end="url(#ma)" marker-start="url(#mr)"/>`,
		"mask-in-mask":       `<defs><mask id="m1" mask="url(#m2)"><rect width="200" height="200" fill="white"/></mask><mask id="m2" maskUnits="userSpaceOnUse" x="50" y="50" width="100" height="100"><rect width="200" height="200" fill="white" opacity="0.5"/><g mask="url(#mk)"><rect width="200" height="200" fill="white"/></g></mask></defs><rect width="200" height="200" fill="red" mask="url(#m1)"/><g mask="url(#m1)" opacity="0.5"><circle cx="100" cy="100" r="90" fill="url(#pt)"/></g>`,
		"alpha-into-group":   `<defs><marker id="mg1" markerWidth="10" markerHeight="10" refX="5" refY="5"><g opacity="0.5"><rect width="10" height="10" fill="red"/><g opacity="0.5" clip-path="url(#cp)"><circle cx="5" cy="5" r="5"/></g></g></marker><pattern id="pg1" width="0.5" height="0.5"><g opacity="0.5"><rect width="30" height="30" fill="blue"/></g></pattern></defs><path d="M30 30 L100 30 L100 100" opacity="0.5" fill="none" stroke="black" stroke-width="2" marker-start="url(#mg1)" marker-end="url(#mg1)"/><rect x="20" y="110" width="80" height="80" fill="url(#pg1)" opacity="0.5"/>`,
		"filter-merge-union": `<defs><filter id="mg2"><feFlood flood-color="blue" flood-opacity="0.5" x="20" y="20" width="40" height="40" result="a"/><feMerge><feMergeNode in="SourceGraphic"/><feMergeNode in="a"/></feMerge></filter></defs><rect x="40" y="40" width="100" height="100" fill="red" filter="url(#mg2)"/>`,
		"text-bidi":          `<text x="20" y="30" font-size="16">abc<tspan direction="rtl">אבג دمج</tspan>def</text><text x="150" y="60" font-size="16" direction="rtl" dx="0 5 5 9">אבג abc</text><text x="20" y="90" font-size="16" x="20 60 100">אבגדה</text><text x="150" y="120" font-size="16" direction="rtl" unicode-bidi="bidi-override" dx="2 2 2">abc</text><text x="100" y="150" font-size="16" text-anchor="end" direction="rtl">abc אבג</text>`,
		"text-decoration":    `<text x="10" y="30" font-size="20"><tspan text-decoration="underline">ab</tspan><tspan text-decoration="overline">cd</tspan><tspan text-decoration="line-through" fill="red">ef</tspan></text><text x="10" y="70" font-size="20" text-decoration="underline overline line-through" opacity="0.5" fill="blue" stroke="black" stroke-width="0.5">gh<tspan dy="10" fill="green">ij</tspan><tspan rotate="20">kl</tspan></text><g text-decoration="underline" fill="purple"><text x="10" y="120" font-size="20" fill="orange">mn<tspan font-size="10">op</tspan></text></g>`,
		"text-groups":        `<text x="10" y="40" font-size="30"><tspan mask="url(#mk)">ab</tspan><tspan mask="url(#mkb)">cd</tspan><tspan clip-path="url(#cp)" mask="url(#mk)">ef</tspan>gh</text><text x="10" y="100" font-size="40" clip-path="url(#cpb)" mask="url(#mkb)" opacity="0.6">clip</text><text x="10" y="160" font-size="30" fill-rule="evenodd" fill="red" stroke="blue" stroke-dasharray="2 1">eo<tspan fill="url(#lg)" stroke="url(#lg) black">gr</tspan><tspan fill="url(#pt)">pt</tspan></text>`,
		"text-filter":        `<text x="20" y="50" font-size="30" filter="url(#bl)" opacity="0.5" clip-path="url(#cp)">a<tspan opacity="0.5">b</tspan><tspan opacity="0.3">c</tspan></text><text x="20" y="110" font-size="30" filter="url(#mg)">d<tspan opacity="0.4">e</tspan></text><g filter="url(#bl)"><text x="20" y="170" font-size="30">in group</text><rect x="150" y="150" width="20" height="20"/></g>`,
		"text-spacing":       `<text x="190" y="30" font-size="16" text-anchor="end" letter-spacing="5" word-spacing="10">a b&#160;c</text><text x="100" y="60" font-size="16" text-anchor="middle" textLength="150">ab<tspan textLength="30" lengthAdjust="spacingAndGlyphs">cd</tspan>ef</text><text x="10" y="90" font-size="16" xml:space="preserve">a   b  c</text><text x="10" y="120" font-size="16" textLength="80" lengthAdjust="spacingAndGlyphs" rotate="10">squeeze this text</text>`,
		"text-vertical":      `<text x="30" y="20" font-size="16" writing-mode="tb" textLength="150">ab 日本 cd</text><text x="80" y="20" font-size="16" writing-mode="vertical-rl" text-orientation="upright" letter-spacing="3" text-anchor="middle">abc日本</text><text x="130" y="20" font-size="16" writing-mode="tb" text-orientation="sideways" text-decoration="underline" dominant-baseline="central">ab日</text><text x="170" y="20" font-size="16" writing-mode="tb" clip-path="url(#cp)" rotate="30">日本ab</text>`,
		"text-baseline":      `<text x="10" y="40" font-size="20">a<tspan dominant-baseline="hanging">b</tspan><tspan dominant-baseline="middle">c</tspan><tspan dominant-baseline="central">d</tspan><tspan dominant-baseline="text-after-edge">e</tspan><tspan alignment-baseline="before-edge">f</tspan><tspan alignment-baseline="baseline" dominant-baseline="hanging">g</tspan><tspan baseline-shift="super">h</tspan><tspan baseline-shift="-30%">i</tspan></text><defs><clipPath id="tc"><text x="20" y="150" font-size="60">CLIP</text></clipPath></defs><rect width="200" height="200" fill="url(#lg)" clip-path="url(#tc)"/><text x="10" y="190" font-size="0">zero</text><text x="100" y="190" font-family="No Such Family" font-weight="bold" font-style="italic" font-size="12">bold italic</text>`,
		"filter-bbox":        `<g filter="url(#bl)" transform="translate(20 20) scale(0.5)"><rect width="100" height="100" fill="red"/><g transform="rotate(45)"><rect x="100" width="50" height="50"/></g></g><g filter="url(#mg)" clip-path="url(#cpb)" mask="url(#mkb)"><rect x="100" y="100" width="80" height="60" fill="blue"/></g>`,
	}
	out := make(map[string]string, len(docs))
	for name, body := range docs {
		out[name] = svg(defs + body)
	}
	// A page of more than 4 million pixels: the surface of the filter is
	// above the limit, and the element is drawn with no filter.
	out["filter-pixel-cap"] = `<svg xmlns="http://www.w3.org/2000/svg" width="1100" height="1100">` + defs +
		`<rect width="1100" height="1100" fill="red" filter="url(#bl)" opacity="0.5"/><rect x="100" y="100" width="50" height="50" filter="url(#bl)"/></svg>`
	return out
}
