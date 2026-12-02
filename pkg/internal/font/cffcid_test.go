package font

import (
	"reflect"
	"testing"

	"github.com/nathanstitt/omnidoc/testdata/gen"
)

// A CID-keyed program yields its charset; a name-keyed one is not CID-keyed.
func TestCFFGIDToCID(t *testing.T) {
	if _, ok := CFFGIDToCID(gen.SourceSansOTF()); ok {
		t.Error("name-keyed Source Sans 3 reported as CID-keyed")
	}
	otf := gen.SourceSansCIDKeyedOTF()
	m, ok := CFFGIDToCID(otf)
	if !ok {
		t.Fatal("CID-keyed fixture not recognised")
	}
	if m[0] != 0 || m[1] != 1+gen.CIDKeyedCIDOffset || m[len(m)-1] != uint16(len(m)-1+gen.CIDKeyedCIDOffset) {
		t.Errorf("charset = [%d %d ... %d], want [0 %d ... %d]", m[0], m[1], m[len(m)-1],
			1+gen.CIDKeyedCIDOffset, len(m)-1+gen.CIDKeyedCIDOffset)
	}
	// The rewritten program still parses and draws like the source font.
	face, err := LoadSFNT(otf)
	if err != nil {
		t.Fatalf("LoadSFNT: %v", err)
	}
	ref, _ := LoadSFNT(gen.SourceSansOTF())
	gid, _ := face.GID('A')
	got, want := face.Outline(gid), ref.Outline(gid)
	if got == nil || want == nil || !reflect.DeepEqual(got.Segments, want.Segments) {
		t.Error("the CID-keyed rewrite does not draw 'A' like the source font")
	}
}

// Malformed input is a miss, never a panic: every prefix of a real CID-keyed
// program, and a few corruptions, go through the parser.
func TestCFFGIDToCIDMalformed(t *testing.T) {
	cff := extractCFF(t, gen.SourceSansCIDKeyedOTF())
	for n := 0; n < len(cff); n += 97 {
		CFFGIDToCID(cff[:n])
	}
	for _, i := range []int{2, 3, 5, 40, 200} {
		bad := append([]byte(nil), cff...)
		bad[i] ^= 0xff
		CFFGIDToCID(bad)
	}
	if _, ok := CFFGIDToCID(nil); ok {
		t.Error("nil input reported as CID-keyed")
	}
}

func extractCFF(t *testing.T, otf []byte) []byte {
	t.Helper()
	tables, _, err := ParseSFNTTables(otf)
	if err != nil {
		t.Fatal(err)
	}
	return tables["CFF "]
}
