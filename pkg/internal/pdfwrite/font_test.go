package pdfwrite

import (
	"bytes"
	"fmt"
	"regexp"
	"strings"
	"testing"

	"github.com/nathanstitt/omnidoc/pkg/internal/font"
	"github.com/nathanstitt/omnidoc/testdata/gen"
)

// serializeWithFont emits fe's face tree, keeps it reachable, and serializes.
func serializeWithFont(t *testing.T, w *writer, fontRef Ref) []byte {
	t.Helper()
	holder := w.alloc()
	w.put(holder, Dict{"X": fontRef})
	root := w.alloc()
	w.put(root, Dict{"Type": Name("Catalog")})
	w.setRoot(root)
	var buf bytes.Buffer
	if err := w.serialize(&buf); err != nil {
		t.Fatalf("serialize: %v", err)
	}
	return buf.Bytes()
}

// TestEmbedFontProducesType0AndToUnicode checks the TrueType embed path emits a
// Type0/Identity-H CID font tree with a FontFile2 program and a ToUnicode CMap.
func TestEmbedFontProducesType0AndToUnicode(t *testing.T) {
	face, ok := font.LoadStandard("Courier", font.Style{}) // Courier -> Inconsolata (TrueType)
	if !ok {
		t.Fatal("no Courier")
	}
	if _, kind := face.ProgramBytes(); kind != font.ProgramKindTrueType {
		t.Fatalf("expected TrueType face, got kind %v", kind)
	}
	w := newWriter()
	fe := newFontEmbedder()
	for _, r := range []rune{'A', 'B'} {
		gid, _ := face.GID(r)
		code, embedded := fe.use(face, gid, []rune{r})
		if !embedded {
			t.Fatalf("TrueType glyph %d not embeddable", gid)
		}
		if uint16(code) != gid {
			t.Errorf("TrueType code = %d; want GID %d", code, gid)
		}
	}
	fontRef := fe.emit(w, face)
	if fontRef == 0 {
		t.Fatal("emit returned 0 for a TrueType face")
	}
	out := serializeWithFont(t, w, fontRef)
	for _, want := range []string{"/Type0", "/Identity-H", "/CIDFontType2", "/ToUnicode", "/FontFile2"} {
		if !bytes.Contains(out, []byte(want)) {
			t.Errorf("output missing %q", want)
		}
	}
}

// TestEmbedType1ProducesSimpleFontFile checks the classic Type1 embed path (the
// default Helvetica/Times substitutes are Type1 PFB) emits a simple /Type1 font
// with a /FontFile carrying Length1/Length2/Length3, an /Encoding /Differences, and
// a /ToUnicode, so default-font text is real, searchable text.
func TestEmbedType1ProducesSimpleFontFile(t *testing.T) {
	face, ok := font.LoadStandard("Helvetica", font.Style{}) // -> TeX Gyre Heros (Type1)
	if !ok {
		t.Fatal("no Helvetica")
	}
	if _, kind := face.ProgramBytes(); kind != font.ProgramKindType1 {
		t.Fatalf("expected Type1 face, got kind %v", kind)
	}
	w := newWriter()
	fe := newFontEmbedder()
	for _, r := range []rune{'H', 'i'} {
		gid, _ := face.GID(r)
		code, embedded := fe.use(face, gid, []rune{r})
		if !embedded {
			t.Fatalf("Type1 glyph %d not embeddable", gid)
		}
		if code > 255 {
			t.Errorf("Type1 code = %d; want a single byte", code)
		}
	}
	fontRef := fe.emit(w, face)
	if fontRef == 0 {
		t.Fatal("emit returned 0 for a Type1 face")
	}
	out := serializeWithFont(t, w, fontRef)
	for _, want := range []string{"/Subtype /Type1", "/ToUnicode", "/FontFile ", "/Length1", "/Length2", "/Length3", "/Differences", "/Widths"} {
		if !bytes.Contains(out, []byte(want)) {
			t.Errorf("output missing %q", want)
		}
	}
}

// TestType1OverflowFallsBack asserts that beyond 256 glyphs a Type1 face reports
// the glyph as not embeddable (the device then paints an outline fill).
func TestType1Overflow(t *testing.T) {
	face, _ := font.LoadStandard("Helvetica", font.Style{})
	fe := newFontEmbedder()
	// Assign 256 distinct fake GIDs; the 257th must overflow.
	for gid := uint16(1); gid <= 256; gid++ {
		if _, ok := fe.use(face, gid, []rune{rune(gid)}); !ok {
			t.Fatalf("glyph %d unexpectedly not embeddable within the 256 cap", gid)
		}
	}
	if _, ok := fe.use(face, 9999, []rune{'z'}); ok {
		t.Fatal("257th distinct Type1 glyph should overflow (not embeddable)")
	}
}

// TestSubsetRetainsUsedGlyphsOnly checks the TrueType subsetter shrinks the program
// while keeping it a loadable SFNT (glyph indices preserved via glyf zeroing).
func TestSubsetRetainsUsedGlyphsOnly(t *testing.T) {
	face, _ := font.LoadStandard("Courier", font.Style{}) // Inconsolata (TrueType)
	data, kind := face.ProgramBytes()
	if kind != font.ProgramKindTrueType {
		t.Skip("bundled monospace is not TrueType")
	}
	gidA, _ := face.GID('A')
	gidB, _ := face.GID('B')

	sub, err := subsetTrueType(data, []uint16{gidA, gidB})
	if err != nil {
		t.Fatalf("subsetTrueType: %v", err)
	}
	if len(sub) == 0 || len(sub) >= len(data) {
		t.Fatalf("subset size %d not smaller than original %d", len(sub), len(data))
	}
	// The subset must still be a parseable SFNT the font package can load, and 'A'
	// must still resolve to its outline (indices preserved).
	f2, err := font.LoadSFNT(sub)
	if err != nil {
		t.Fatalf("subset not loadable: %v", err)
	}
	if f2.Outline(gidA) == nil {
		t.Fatal("subset dropped the retained glyph 'A'")
	}
}

// TestPFBToType1 checks the PFB decoder splits the bundled substitute into the
// three Type1 segments with sane lengths.
func TestPFBToType1(t *testing.T) {
	face, _ := font.LoadStandard("Helvetica", font.Style{})
	data, _ := face.ProgramBytes()
	prog, l1, l2, l3, err := pfbToType1(data)
	if err != nil {
		t.Fatalf("pfbToType1: %v", err)
	}
	if l1 <= 0 || l2 <= 0 || l3 <= 0 {
		t.Fatalf("segment lengths: L1=%d L2=%d L3=%d; all should be > 0", l1, l2, l3)
	}
	if len(prog) != l1+l2+l3 {
		t.Fatalf("program length %d != L1+L2+L3 (%d)", len(prog), l1+l2+l3)
	}
	if !bytes.HasPrefix(prog, []byte("%!")) {
		t.Fatalf("Type1 program should start with %%! header")
	}
}

// embedRunes records each rune of s against face and returns the codes used.
func embedRunes(t *testing.T, fe *fontEmbedder, face *font.Face, s string) []uint16 {
	t.Helper()
	var codes []uint16
	for _, r := range s {
		gid, ok := face.GID(r)
		if !ok {
			t.Fatalf("no glyph for %q", r)
		}
		code, embedded := fe.use(face, gid, []rune{r})
		if !embedded {
			t.Fatalf("glyph %d for %q not embeddable", gid, r)
		}
		codes = append(codes, code)
	}
	return codes
}

// A CFF-flavoured OpenType face goes out as a CIDFontType0 with its CFF table in
// /FontFile3 /Subtype /CIDFontType0C (ISO 32000-2 Table 124) — not as a CIDFontType2
// with /FontFile2, which declares a TrueType program and is what made poppler
// warn "Mismatch between font type and embedded font file". It is named after
// its PostScript name, untagged because the whole program is embedded, and the
// Type0 name carries the CMap suffix Table 119 asks for.
func TestEmbedCFFOpenTypeAsCIDFontType0(t *testing.T) {
	face, err := font.LoadSFNT(gen.SourceSansOTF())
	if err != nil {
		t.Fatal(err)
	}
	fe := newFontEmbedder()
	for i, code := range embedRunes(t, fe, face, "AB") {
		if gid, _ := face.GID(rune('A' + i)); code != gid {
			t.Errorf("name-keyed CFF code = %d, want the GID %d", code, gid)
		}
	}
	w := newWriter()
	out := serializeWithFont(t, w, fe.emit(w, face))
	for _, want := range []string{"/Subtype /CIDFontType0", "/FontFile3", "/Subtype /CIDFontType0C",
		"/FontName /SourceSans3-Regular", "/BaseFont /SourceSans3-Regular-Identity-H"} {
		if !bytes.Contains(out, []byte(want)) {
			t.Errorf("output missing %q", want)
		}
	}
	for _, unwanted := range []string{"/CIDFontType2", "/FontFile2", "/CIDToGIDMap", "DTACUL", "/OpenType"} {
		if bytes.Contains(out, []byte(unwanted)) {
			t.Errorf("output contains %q", unwanted)
		}
	}
}

// A CID-keyed CFF program reaches its glyphs through its charset, so the codes
// (and the /W keys) are CIDs, not GIDs.
func TestEmbedCIDKeyedCFFEmitsCIDs(t *testing.T) {
	face, err := font.LoadSFNT(gen.SourceSansCIDKeyedOTF())
	if err != nil {
		t.Fatal(err)
	}
	fe := newFontEmbedder()
	codes := embedRunes(t, fe, face, "A")
	gid, _ := face.GID('A')
	want := gid + gen.CIDKeyedCIDOffset
	if codes[0] != want {
		t.Fatalf("CID-keyed code = %d, want CID %d (GID %d + offset)", codes[0], want, gid)
	}
	w := newWriter()
	out := serializeWithFont(t, w, fe.emit(w, face))
	if !bytes.Contains(out, []byte(fmt.Sprintf("/W [%d [", want))) {
		t.Errorf("/W is not keyed by CID %d", want)
	}
}

// A subset is tagged (§9.6.4) and two subsets in one file never share a tag,
// even of the same font with the same glyphs; a whole Type1 program is not.
func TestEmbeddedFontNames(t *testing.T) {
	fe := newFontEmbedder()
	var names []string
	for range 2 {
		face, _ := font.LoadStandard("Courier", font.Style{}) // a fresh Inconsolata face each time
		embedRunes(t, fe, face, "AB")
		w := newWriter()
		out := serializeWithFont(t, w, fe.emit(w, face))
		m := regexp.MustCompile(`/FontName /([A-Z]{6})\+Inconsolata-Regular`).FindSubmatch(out)
		if m == nil {
			t.Fatalf("TrueType subset not named TAG+Inconsolata-Regular:\n%s", out)
		}
		names = append(names, string(m[1]))
	}
	if names[0] == names[1] {
		t.Errorf("two subsets share the tag %s", names[0])
	}

	t1, _ := font.LoadStandard("Helvetica", font.Style{})
	embedRunes(t, fe, t1, "H")
	w := newWriter()
	if out := serializeWithFont(t, w, fe.emit(w, t1)); !bytes.Contains(out, []byte("/BaseFont /TeXGyreHeros-Regular")) {
		t.Errorf("Type1 font not named after its /FontName:\n%s", out)
	}
}

func TestPostScriptNameSanitized(t *testing.T) {
	for in, want := range map[string]string{
		"Source Sans 3/Bold(x)": "SourceSans3Boldx",
		"":                      "Embedded",
		"\x00\x01":              "Embedded",
		strings.Repeat("A", 80): strings.Repeat("A", 63),
	} {
		if got := postScriptName(in); got != want {
			t.Errorf("postScriptName(%q) = %q, want %q", in, got, want)
		}
	}
}
