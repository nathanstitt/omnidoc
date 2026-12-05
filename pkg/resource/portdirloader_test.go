package resource

// Differential cases for the Rust port (rust/crates/resource): DirLoader.Load
// for each working directory, base and reference of a small file tree. It runs
// only when OMNIDOC_RECORD_DIR is set:
//
//	OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/resource -run TestRecordDirLoader
//
// A base or a working directory "$ROOT…" is below the root of the tree; the
// base "$CWD" is the absolute working directory. Each case also has the result
// for the absolute form of its base (filepath.Join of the working directory and
// the base).

import (
	"bufio"
	"context"
	"encoding/binary"
	"errors"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

// dirLoaderTree is the file tree of the cases: a path below the root, and its
// content.
var dirLoaderTree = [][2]string{
	{"a.css", "A"},
	{"fonts/f.ttf", "F"},
	{"img/x.png", "X"},
	{"css/s.css", "S"},
	{"sub/doc/p.html", "P"},
	{"sub/doc/img/y.png", "Y"},
	{"sub/doc/IMG.HTM", "H"},
	{"img2/z.png", "Z"},
}

func TestRecordDirLoader(t *testing.T) {
	dir := os.Getenv("OMNIDOC_RECORD_DIR")
	if dir == "" {
		t.Skip("set OMNIDOC_RECORD_DIR to record DirLoader cases for the Rust port")
	}
	root := t.TempDir()
	for _, f := range dirLoaderTree {
		p := filepath.Join(root, f[0])
		if err := os.MkdirAll(filepath.Dir(p), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(p, []byte(f[1]), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	cwds := []string{"$ROOT", "$ROOT/sub", "$ROOT/sub/doc", "$ROOT/css"}
	bases := []string{"", ".", "./", "./.", "sub", "./sub/doc/", "sub/doc", "..", "../", "../..", "css", "img",
		"$CWD", "$ROOT", "$ROOT/sub/doc", "$ROOT/sub/../css"}
	refs := []string{"a.css", "./a.css", "fonts/f.ttf", "img/x.png", "../img/x.png", "../../img/x.png",
		"css/../img/x.png", "..", ".", "", "../a.css", "sub/doc/img/y.png", "img/y.png", "doc/p.html",
		"/a.css", "nope.css", "fonts", "IMG.HTM", "s.css", "../css/s.css", "..\\img/x.png", "x/../../a.css",
		"./../img/x.png", "../../../a.css", "p.html", "../img2/z.png", "img2/z.png",
		"..\\../../../a.css"}
	expand := func(s, cwd string) string {
		s = strings.Replace(s, "$ROOT", root, 1)
		return strings.Replace(s, "$CWD", cwd, 1)
	}

	out, err := os.Create(filepath.Join(dir, "dirloader-cases.bin"))
	if err != nil {
		t.Fatal(err)
	}
	defer out.Close()
	w := bufio.NewWriter(out)
	put := func(v any) { _ = binary.Write(w, binary.LittleEndian, v) }
	str := func(s string) {
		put(uint32(len(s)))
		_, _ = w.WriteString(s)
	}
	_, _ = w.WriteString("ODDL2\x00")
	put(uint32(len(dirLoaderTree)))
	for _, f := range dirLoaderTree {
		str(f[0])
		str(f[1])
	}
	put(uint32(len(cwds) * len(bases) * len(refs)))
	var counts [3]int
	for _, cwd := range cwds {
		abs := expand(cwd, "")
		t.Chdir(abs)
		for _, base := range bases {
			for _, ref := range refs {
				str(cwd)
				str(base)
				str(ref)
				b := expand(base, abs)
				absBase := b
				if !filepath.IsAbs(b) {
					absBase = filepath.Join(abs, b)
				}
				for i, b := range []string{b, absBase} {
					data, ct, err := DirLoader{Base: b}.Load(context.Background(), ref)
					class := uint8(0) // loaded
					text := ""
					switch {
					case errors.Is(err, ErrNotFound):
						class, text = 1, strings.ReplaceAll(err.Error(), root, "$ROOT")
					case err != nil:
						class = 2 // another error (the text is the text of the OS)
					}
					if i == 0 {
						counts[class]++
					}
					put(class)
					str(string(data))
					str(ct)
					str(text)
				}
			}
		}
	}
	if err := w.Flush(); err != nil {
		t.Fatal(err)
	}
	t.Logf("recorded %d cases: %d loaded, %d not found, %d other errors",
		len(cwds)*len(bases)*len(refs), counts[0], counts[1], counts[2])
}
