package main

// The recorder of the command line for the Rust port
// (rust/crates/omnidoc-cli/tests/cli.rs). It builds the command, runs it
// in a directory of input files with each argument list, and records the
// exit code, stdout, stderr and the files that the run wrote. It runs only
// with OMNIDOC_RECORD_DIR set.

import (
	"bufio"
	"bytes"
	"encoding/base64"
	"encoding/binary"
	"errors"
	"image"
	"image/color"
	"image/png"
	"io/fs"
	"os"
	"os/exec"
	"path/filepath"
	"sort"
	"strings"
	"testing"

	"github.com/nathanstitt/omnidoc/testdata/gen"
	gendocx "github.com/nathanstitt/omnidoc/testdata/gen/docx"
	genxlsx "github.com/nathanstitt/omnidoc/testdata/gen/xlsx"
)

func portCLIPNG(t *testing.T) []byte {
	img := image.NewRGBA(image.Rect(0, 0, 12, 8))
	for y := range 8 {
		for x := range 12 {
			img.Set(x, y, color.RGBA{uint8(x * 20), uint8(y * 30), 90, 255})
		}
	}
	var b bytes.Buffer
	if err := png.Encode(&b, img); err != nil {
		t.Fatal(err)
	}
	return b.Bytes()
}

// portCLICases are the argument lists (without the program name). The
// files of portCLIInputs are in the working directory.
var portCLICases = [][]string{
	// The commands.
	{},
	{"help"}, {"-h"}, {"--help"},
	{"version"}, {"-v"}, {"--version"},
	{"bogus"}, {"Convert"},

	// convert: the input and the output.
	{"convert", "-h"}, {"convert", "--help"}, {"convert", "-help"},
	{"convert"},
	{"convert", "in.html"},
	{"convert", "a", "b", "c"},
	{"convert", "--in", "in.html", "--out", "o.md", "x"},
	{"convert", "--in", "in.html", "o.md"},
	{"convert", "--out", "o.md", "in.html"},
	{"convert", "--in", "in.html", "in.md", "o.md"},
	{"convert", "--in=in.html", "--out=o.txt"},
	{"convert", "o.md", "--in", "in.html"},
	{"convert", "in.html", "o.md", "--", "--title"},
	{"convert", "--", "in.html", "o.md"},

	// convert: flag syntax.
	{"convert", "--bogus", "in.html", "o.md"},
	{"convert", "in.html", "o.md", "--workers"},
	{"convert", "in.html", "o.md", "--workers", "abc"},
	{"convert", "in.html", "o.md", "--workers=0x2"},
	{"convert", "in.html", "o.md", "--workers=0b11"},
	{"convert", "in.html", "o.md", "--workers=0o7"},
	{"convert", "in.html", "o.md", "--workers=010"},
	{"convert", "in.html", "o.md", "--workers=1_0"},
	{"convert", "in.html", "o.md", "--workers=_1"},
	{"convert", "in.html", "o.md", "--workers=0x"},
	{"convert", "in.html", "o.md", "--workers=99999999999999999999"},
	{"convert", "in.html", "o.md", "--workers=-99999999999999999999"},
	{"convert", "in.html", "o.md", "--workers=+3"},
	{"convert", "in.html", "o.md", "--workers", "0"},
	{"convert", "in.html", "o.md", "--workers=-3"},
	{"convert", "in.html", "o.md", "--margin=1e400"},
	{"convert", "in.html", "o.md", "--margin=abc"},
	{"convert", "in.html", "o.md", "--margin=0x1p-2"},
	{"convert", "in.html", "o.md", "-v=maybe"},
	{"convert", "in.html", "o.md", "-v=0"},
	{"convert", "in.html", "o.md", "-plain=T"},
	{"convert", "in.html", "o.md", "---x"},
	{"convert", "in.html", "o.md", "-=x"},
	{"convert", "in.html", "o.md", "--title="},
	{"convert", "in.html", "o.md", "--page-size", "a4"},
	{"convert", "in.html", "o.md", "--page-size="},
	{"convert", "in.html", "o.md", "--page-size", "tall"},

	// convert: the formats.
	{"convert", "in.html", "o.unknownext"},
	{"convert", "in.html", "o.unknownext", "--to", "txt"},
	{"convert", "in.html", "o.md", "--to", "bogus"},
	{"convert", "in.html", "o.md", "--from", "bogus"},
	{"convert", "in.html", "-"},
	{"convert", "in.html", "-", "--to", "md"},
	{"convert", "in.html", "-", "--to", "html", "--fragment"},
	{"convert", "in.html", "-", "--to", "pdf"},
	{"convert", "noext", "o.md"},
	{"convert", "noext", "o.md", "--from", "html"},
	{"convert", "in.csv", "o.md", "--from", "txt"},
	{"convert", "garbage.bin", "o.txt", "--from", "csv"},
	{"convert", "in.md", "o.html", "--from", "md"},
	{"convert", "in.md", "o.html"},
	{"convert", "garbage.bin", "o.md"},
	{"convert", "missing.html", "o.md"},
	{"convert", "-", "o.md"},
	{"convert", "in.html", "nodir/o.md"},
	{"convert", "in.pdf", "o.pdf"},
	{"convert", "in.pdf", "o.md"},
	{"convert", "in.pdf", "o.txt", "--plain"},
	{"convert", "in.html", "o.md", "--plain"},
	{"convert", "simple.html", "o.md", "--plain"},
	{"convert", "simple.html", "o.md", "-plain=1"},
	{"convert", "simple.html", "o.txt"},
	{"convert", "print.html", "o.md"},
	{"convert", "print.html", "o.md", "--print"},
	{"convert", "print.html", "o.pdf", "--print"},
	{"convert", "print.html", "o.pdf"},
	{"convert", "print.html", "o.png", "--dpi", "20"},
	{"convert", "fonts.pdf", "o.png", "--dpi", "40"},
	{"convert", "fonts.pdf", "o.png", "--dpi", "40", "--bundled-fonts"},
	{"convert", "fonts.pdf", "o.svg", "--bundled-fonts"},
	{"convert", "fonts.pdf", "o.svg"},
	{"convert", "fonts.pdf", "o.md", "--bundled-fonts"},
	{"convert", "print.html", "o.pdf", "--page-height", "500", "--margin", "-0.5"},
	{"convert", "print.html", "o.pdf", "--page-height", "500", "--margin", "72"},
	{"convert", "print.html", "o.pdf", "--page-height", "500"},

	{"convert", "in.html", "o.pdf", "--page-width", "400"},
	{"convert", "in.html", "o.pdf", "--page-height", "300"},
	{"convert", "in.html", "o.docx", "--page-width", "400", "--page-height", "500", "--margin", "20"},
	{"convert", "in.html", "o.html"},
	{"convert", "in.html", "o.html", "--fragment"},
	{"convert", "in.html", "o.txt"},
	{"convert", "in.html", "o.csv"},
	{"convert", "in.csv", "o.xlsx"},
	{"convert", "in.csv", "o.tsv"},
	{"convert", "in.html", "o.pdf", "--title", "The Title", "--margin", "0"},
	{"convert", "in.html", "o.pdf", "--page-width", "300", "--page-height", "400", "--margin", "10"},
	{"convert", "in.html", "o.pdf", "--print"},
	{"convert", "in.html", "o.docx"},
	{"convert", "in.html", "o.docx", "--page-width", "500"},
	{"convert", "in.html", "o.rtf"},
	{"convert", "in.html", "o.epub"},
	{"convert", "in.html", "o.pptx"},
	{"convert", "in.html", "o.xls"},
	{"convert", "in.docx", "o.md"},
	{"convert", "in.xlsx", "o.csv"},
	{"convert", "in.xlsx", "o.csv", "--sheet", "Second"},
	{"convert", "in.xlsx", "o.csv", "--sheet", "Second,First", "--sheet", " Secrets "},
	{"convert", "in.xlsx", "o.csv", "--sheet", "Nope"},
	{"convert", "in.xlsx", "o.csv", "--sheet", ",,"},
	{"convert", "page.html", "o.md", "--images-dir", "imgs"},
	{"convert", "page.html", "o.html", "--images-dir", "imgs"},
	{"convert", "page.html", "-", "--to", "md", "--images-dir", "imgs"},
	{"convert", "page.html", "o.pdf", "--images-dir", "imgs"},
	{"convert", "-v", "page.html", "o.md"},
	{"convert", "datauri.html", "o.md", "--images-dir", "imgs"},
	{"convert", "datauri.html", "o.md", "--images-dir", "$DIR/imgs"},
	{"convert", "datauri.html", "$DIR/o.md", "--images-dir", "imgs"},
	{"convert", "datauri.html", "$DIR/o.md", "--images-dir", "$DIR/x/../imgs"},
	{"convert", "datauri.html", "-", "--to", "md", "--images-dir", "imgs"},
	{"convert", "datauri.html", "o.md", "--images-dir", "nodir/deeper"},
	{"convert", "datauri.html", "o.md", "--images-dir", "./a/../imgs"},
	{"convert", "datauri.html", "-", "--to", "md", "--images-dir", "./imgs"},
	{"convert", "datauri.html", "sub/o.md", "--images-dir", "."},
	{"convert", "datauri.html", "sub/o.md", "--images-dir", "imgs"},
	{"convert", "datauri.html", "sub/o.md", "--images-dir", "sub"},
	{"convert", "datauri.html", "o.md"},
	{"convert", "datauri.html", "o.docx"},
	{"convert", "imgmd.md", "o.html", "--images-dir", "imgs"},
	{"convert", "imgmd.md", "o.html", "--images-dir", "imgs", "--fragment"},
	{"convert", "-v", "broken.html", "o.png", "--dpi", "20"},
	{"convert", "https://example.invalid/page", "o.md"},
	{"convert", "https://example.invalid/page", "o.md", "--from", "pdf"},
	{"convert", "http://example.invalid/page", "o.md", "--from", "html"},

	// convert: image and SVG output.
	{"convert", "in.html", "o.png", "--dpi", "30"},
	{"convert", "in.html", "o.jpg", "--dpi", "30", "--quality", "40"},
	{"convert", "in.html", "o.webp", "--dpi", "30"},
	{"convert", "in.html", "-", "--to", "png"},
	{"convert", "in.html", "o.png", "--max-width", "-1"},
	{"convert", "in.html", "o.png", "--max-height", "-1"},
	{"convert", "multi.pdf", "o.png", "--pages", "1-2"},
	{"convert", "multi.pdf", "o.webp", "--pages", "all"},
	{"convert", "multi.pdf", "q-%d.png", "--pages", "all", "--dpi", "20"},
	{"convert", "multi.pdf", "q-%d.svg", "--pages", "all"},
	{"convert", "multi.pdf", "o-%d.png", "--dpi", "20", "--pages", "1, 3"},
	{"convert", "multi.pdf", "o-%d.png", "--dpi", "20", "--pages", "1 -2"},
	{"convert", "multi.pdf", "o-%d.png", "--dpi", "20", "--pages", " "},
	{"convert", "in.html", "o.png", "--max-width", "120"},
	{"convert", "in.html", "o.png", "--max-height", "90", "--dpi", "20"},
	{"convert", "in.html", "o.png", "--crop", "center", "--dpi", "20"},
	{"convert", "in.html", "o.png", "--crop-size", "20x20", "--dpi", "20"},
	{"convert", "in.html", "o.png", "--crop", "middle", "--crop-size", "20x20"},
	{"convert", "in.html", "o.png", "--crop", "top", "--crop-size", "20"},
	{"convert", "in.html", "o.png", "--crop", "top", "--crop-size", "0x20"},
	{"convert", "in.html", "o.png", "--crop", "top", "--crop-size", "20xq"},
	{"convert", "in.html", "o.png", "--crop", " Smart ", "--crop-size", "20X30", "--dpi", "20"},
	{"convert", "in.html", "o.png", "--crop", "west", "--crop-size", "x20x30", "--dpi", "20"},
	{"convert", "in.html", "o.png", "--crop", "west", "--crop-size", "20xx30", "--dpi", "20"},
	{"convert", "in.html", "o.png", "--dpi", "-5", "--max-width", "40"},
	{"convert", "in.html", "o.png", "--dpi", "NaN"},
	{"convert", "in.html", "o.jpg", "--dpi", "20", "--quality", "-4"},
	{"convert", "multi.pdf", "o.png", "--dpi", "20"},
	{"convert", "multi.pdf", "o.png", "--dpi", "20", "--page", "3"},
	{"convert", "multi.pdf", "o.png", "--dpi", "20", "--page", "4"},
	{"convert", "multi.pdf", "o.png", "--dpi", "20", "--page", "0"},
	{"convert", "multi.pdf", "o.png", "--dpi", "20", "--pages", "all"},
	{"convert", "multi.pdf", "o-%d.png", "--dpi", "20", "--pages", " ALL "},
	{"convert", "multi.pdf", "o-%d.jpg", "--dpi", "20", "--pages", "3-2,1,2"},
	{"convert", "multi.pdf", "o-%d.webp", "--dpi", "20", "--pages", "2- 3"},
	{"convert", "multi.pdf", "o-%d.png", "--dpi", "20", "--pages", ","},
	{"convert", "multi.pdf", "o-%d.png", "--dpi", "20", "--pages", "1-x"},
	{"convert", "multi.pdf", "o-%d.png", "--dpi", "20", "--pages", "x-1"},
	{"convert", "multi.pdf", "o-%d.png", "--dpi", "20", "--pages", "q"},
	{"convert", "multi.pdf", "o-%d.png", "--dpi", "20", "--pages", "0-1"},
	{"convert", "multi.pdf", "o-%d.png", "--dpi", "20", "--pages", "2-4"},
	{"convert", "multi.pdf", "o-%d.png", "--dpi", "20", "--pages", "-2"},
	{"convert", "multi.pdf", "o-%d.png", "--dpi", "20", "--pages", "1,,2"},
	{"convert", "multi.pdf", "o-%d.png", "--dpi", "20", "--pages", "1-2", "--workers", "1"},
	{"convert", "multi.pdf", "nodir/o-%d.png", "--dpi", "20", "--pages", "1-2"},
	{"convert", "multi.pdf", "o.svg"},
	{"convert", "multi.pdf", "o.svg", "--pages", "1-2"},
	{"convert", "multi.pdf", "o-%d.svg", "--pages", "1-2"},
	{"convert", "multi.pdf", "-", "--to", "svg"},
	{"convert", "in.html", "o.svg", "--page", "9"},
	{"convert", "in.html", "nodir/o-%d.svg", "--pages", "all"},
	{"convert", "pic.png", "o.svg"},
	{"convert", "pic.png", "o.jpg"},
	{"convert", "pic.png", "o.png"},
	{"convert", "in.svg", "o.png"},
	{"convert", "in.svg", "o.svg"},

	// rasterize.
	{"rasterize", "-h"}, {"rasterize", "--help"},
	{"rasterize"},
	{"rasterize", "--in", "multi.pdf", "multi.pdf", "--out", "o.png"},
	{"rasterize", "multi.pdf", "in.pdf", "--out", "o.png"},
	{"rasterize", "multi.pdf"},
	{"rasterize", "multi.pdf", "--out", "o.png", "-v"},
	{"rasterize", "multi.pdf", "--out", "o.png", "--dpi", "0"},
	{"rasterize", "multi.pdf", "--out", "o.png", "--dpi", "-2.5"},
	{"rasterize", "multi.pdf", "--out", "o.png", "--dpi", "1e30"},
	{"rasterize", "multi.pdf", "--out", "o.png", "--dpi", "NaN"},
	{"rasterize", "multi.pdf", "--out", "o.png", "--dpi", "+Inf"},
	{"rasterize", "multi.pdf", "--out", "o.png", "--dpi", "0.5"},
	{"rasterize", "multi.pdf", "--out", "o.png", "--max-height", "-1"},
	{"rasterize", "multi.pdf", "--out", "o.png", "--format", "gif"},
	{"rasterize", "multi.pdf", "--out", "o.png", "--format", "JPG"},
	{"rasterize", "multi.pdf", "--out", "o.png", "--format", "jpg", "--dpi", "20"},
	{"rasterize", "multi.pdf", "--out", "o.png", "--format", "jpeg", "--dpi", "20"},
	{"rasterize", "multi.pdf", "--out", "o.JPEG", "--dpi", "20"},
	{"rasterize", "multi.pdf", "--out", "o.webp", "--dpi", "20"},
	{"rasterize", "multi.pdf", "--out", "o.webp", "--format", "png", "--dpi", "20"},
	{"rasterize", "multi.pdf", "--out", "o.gif", "--dpi", "20"},
	{"rasterize", "multi.pdf", "--out", "o", "--dpi", "20"},
	{"rasterize", "multi.pdf", "--out", "o.png", "--workers", "0"},
	{"rasterize", "multi.pdf", "--out", "o.png", "--page-size", "a4"},
	{"rasterize", "missing.pdf", "--out", "o.png"},
	{"rasterize", "garbage.bin", "--out", "o.png"},
	{"rasterize", "multi.pdf", "--out", "o.png", "--pages", "1-3"},
	{"rasterize", "multi.pdf", "--out", "o-%d.jpg", "--pages", "1-3", "--dpi", "20"},
	{"rasterize", "multi.pdf", "--out", "o-%d.webp", "--pages", "1-3", "--dpi", "20"},
	{"rasterize", "multi.pdf", "--out", "o-%d.png", "--pages", "1-3", "--format", "jpg", "--dpi", "20"},
	{"rasterize", "multi.pdf", "--out", "o-%d.png", "--page", "2", "--dpi", "20"},
	{"rasterize", "multi.pdf", "--out", "o-%d-%s.png", "--pages", "1-2", "--dpi", "20"},
	{"rasterize", "multi.pdf", "--out", "o.png", "--page", "9"},
	{"rasterize", "multi.pdf", "--out", "o.png", "--crop", "south", "--crop-size", "16x9", "--dpi", "20"},
	{"rasterize", "multi.pdf", "--out", "o.png", "--crop", "south"},
	{"rasterize", "multi.pdf", "--out", "o.png", "--max-width", "50", "--max-height", "50"},
	{"rasterize", "multi.pdf", "--out", "o.png", "--max-width", "50", "--dpi", "10"},
	{"rasterize", "multi.pdf", "--out", "o.png", "--max-height", "2000"},
	{"rasterize", "multi.pdf", "--out", "o.png", "--max-width", "2000"},
	{"rasterize", "print.html", "--out", "o.png", "--dpi", "20"},
	{"rasterize", "in.html", "--out", "o.png", "--dpi", "20", "--page-size="},
	{"rasterize", "fonts.pdf", "--out", "o.png", "--dpi", "40", "--bundled-fonts"},
	{"rasterize", "fonts.pdf", "--out", "o.png", "--dpi", "40"},
	{"rasterize", "multi.pdf", "--out", "q-%d.png", "--pages", "all", "--dpi", "20"},
	{"rasterize", "--out", "o.png", "--dpi=20", "--in", "in.html"},
	{"rasterize", "in.html", "--out", "o.png", "--dpi=20", "--page-size", "tall"},
	{"rasterize", "in.xlsx", "--out", "o.png", "--dpi=20"},
	{"rasterize", "in.docx", "--out", "o.png", "--dpi=20"},
	{"rasterize", "https://example.invalid/page", "--out", "o.png"},
	{"rasterize", "multi.pdf", "--out", "nodir/o.png", "--dpi", "20"},
	{"rasterize", "multi.pdf", "--out", "o.png", "--quality", "500", "--format", "jpg", "--dpi", "20"},
}

func portCLIInputs(t *testing.T) []struct {
	name string
	data []byte
} {
	html := `<html><head><title>T</title></head><body><h1>Heading</h1><p>Some <b>bold</b> text.</p>` +
		`<table><tr><th>Name</th><th>Qty</th></tr><tr><td>Apple</td><td>3</td></tr></table></body></html>`
	return []struct {
		name string
		data []byte
	}{
		{"in.html", []byte(html)},
		{"noext", []byte(html)},
		{"in.md", []byte("# Title\n\nA paragraph with *emphasis*.\n\n| A | B |\n|---|---|\n| 1 | 2 |\n")},
		{"in.csv", []byte("Name,Qty\nApple,3\n\"Pear, green\",4\n")},
		{"in.pdf", gen.TextPDF()},
		{"multi.pdf", gen.MultiPagePDF(3)},
		{"in.docx", gendocx.Core[0].Bytes()},
		{"in.xlsx", genxlsx.Core[4].Bytes()},
		{"garbage.bin", []byte{0, 1, 2, 3}},
		{"page.html", []byte(`<html><body><p>text</p><img src="pic.png" alt="a picture"></body></html>`)},
		{"broken.html", []byte(`<html><body><p>x</p><img src="nothere.png"><img src="data:image/png;base64,AAAA"></body></html>`)},
		{"pic.png", portCLIPNG(t)},
		{"datauri.html", []byte(`<html><body><p>text</p><img src="data:image/png;base64,` + base64.StdEncoding.EncodeToString(portCLIPNG(t)) + `" alt="a picture"></body></html>`)},
		{"imgmd.md", []byte("# Pic\n\n![a picture](data:image/png;base64," + base64.StdEncoding.EncodeToString(portCLIPNG(t)) + ")\n")},
		{"simple.html", []byte(`<html><body><h1>Head</h1><p>Some <b>bold</b> and <i>slanted</i> text.</p><ul><li>one</li><li>two</li></ul></body></html>`)},
		{"print.html", []byte(`<html><head><style>@media print { .screen { display: none } } @media screen { .print { display: none } }</style></head><body>` +
			`<div class="screen" style="height:300px;background:#c00">screen only</div><div class="print" style="height:300px;background:#00c">print only</div></body></html>`)},
		{"fonts.pdf", gen.WeightedFontsPDF()},
		{"sub/keep.txt", []byte("keep")},
		{"q-2.png/keep.txt", []byte("keep")},
		{"q-2.svg/keep.txt", []byte("keep")},
		{"in.svg", []byte(`<svg xmlns="http://www.w3.org/2000/svg" width="40" height="30"><rect width="40" height="30" fill="#c33"/></svg>`)},
	}
}

func TestRecordCLI(t *testing.T) {
	dir := os.Getenv("OMNIDOC_RECORD_DIR")
	if dir == "" {
		t.Skip("OMNIDOC_RECORD_DIR is not set")
	}
	bin := filepath.Join(t.TempDir(), "omnidoc")
	if out, err := exec.Command("go", "build", "-o", bin, ".").CombinedOutput(); err != nil {
		t.Fatalf("go build: %v\n%s", err, out)
	}
	work := t.TempDir()
	inputs := portCLIInputs(t)
	isInput, isRoot := map[string]bool{}, map[string]bool{}
	for _, in := range inputs {
		p := filepath.Join(work, in.name)
		if err := os.MkdirAll(filepath.Dir(p), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(p, in.data, 0o644); err != nil {
			t.Fatal(err)
		}
		isInput[in.name] = true
		isRoot[strings.Split(in.name, "/")[0]] = true
	}

	f, err := os.Create(filepath.Join(dir, "cli.bin"))
	if err != nil {
		t.Fatal(err)
	}
	w := bufio.NewWriter(f)
	put := func(v any) { _ = binary.Write(w, binary.LittleEndian, v) }
	bytesOut := func(b []byte) { put(uint32(len(b))); _, _ = w.Write(b) }
	str := func(s string) { bytesOut([]byte(s)) }

	str(work)
	put(uint32(len(inputs)))
	for _, in := range inputs {
		str(in.name)
		bytesOut(in.data)
	}
	put(uint32(len(portCLICases)))
	for _, args := range portCLICases {
		expanded := make([]string, len(args))
		for i, a := range args {
			expanded[i] = strings.ReplaceAll(a, "$DIR", work)
		}
		cmd := exec.Command(bin, expanded...)
		cmd.Dir = work
		var stdout, stderr bytes.Buffer
		cmd.Stdout, cmd.Stderr = &stdout, &stderr
		code := 0
		if err := cmd.Run(); err != nil {
			var exit *exec.ExitError
			if !errors.As(err, &exit) {
				t.Fatalf("%v: %v", args, err)
			}
			code = exit.ExitCode()
		}
		put(uint32(len(args)))
		for _, a := range args {
			str(a)
		}
		put(uint32(code))
		bytesOut(stdout.Bytes())
		str(strings.ReplaceAll(stderr.String(), work, "$DIR"))

		// The files that the run wrote, then removed for the next run.
		var outs []string
		_ = filepath.WalkDir(work, func(p string, d fs.DirEntry, err error) error {
			if err != nil || d.IsDir() {
				return err
			}
			rel, _ := filepath.Rel(work, p)
			if !isInput[rel] {
				outs = append(outs, rel)
			}
			return nil
		})
		sort.Strings(outs)
		put(uint32(len(outs)))
		for _, rel := range outs {
			data, err := os.ReadFile(filepath.Join(work, rel))
			if err != nil {
				t.Fatal(err)
			}
			str(filepath.ToSlash(rel))
			bytesOut(data)
		}
		for _, rel := range outs {
			_ = os.Remove(filepath.Join(work, rel))
		}
		entries, _ := os.ReadDir(work)
		for _, e := range entries {
			if !isRoot[e.Name()] {
				_ = os.RemoveAll(filepath.Join(work, e.Name()))
			}
		}
	}
	if err := w.Flush(); err != nil {
		t.Fatal(err)
	}
	if err := f.Close(); err != nil {
		t.Fatal(err)
	}
}
