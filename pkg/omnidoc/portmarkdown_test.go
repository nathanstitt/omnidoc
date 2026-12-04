package omnidoc

// Differential cases for the Rust Markdown frontend (rust/crates/omnidoc
// markdown.rs, on comrak; Go uses goldmark): the CommonMark spec examples,
// the goldmark GFM extension examples (tables, strikethrough, task lists,
// autolinks), nesting cases and the Markdown files of the repository. For
// each it records the HTML of markdown.ToHTML (or its error); for the
// repository files and every 25th example also the open result and two
// rasters.
//
//	OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/omnidoc -run TestRecordMarkdown

import (
	"bufio"
	"encoding/binary"
	"encoding/json"
	"fmt"
	"image"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"

	mdfront "github.com/nathanstitt/omnidoc/pkg/internal/markdown"
)

type mdCase struct {
	name   string
	src    []byte
	render bool
}

func goldmarkExamples(t *testing.T) []mdCase {
	out, err := exec.Command("go", "list", "-m", "-f", "{{.Dir}}", "github.com/yuin/goldmark").Output()
	if err != nil {
		t.Fatal(err)
	}
	dir := strings.TrimSpace(string(out))
	var cases []mdCase
	var spec []struct {
		Markdown string `json:"markdown"`
		Example  int    `json:"example"`
		Section  string `json:"section"`
	}
	b, err := os.ReadFile(filepath.Join(dir, "_test", "spec.json"))
	if err != nil {
		t.Fatal(err)
	}
	if err := json.Unmarshal(b, &spec); err != nil {
		t.Fatal(err)
	}
	for _, e := range spec {
		cases = append(cases, mdCase{fmt.Sprintf("spec/%d %s", e.Example, e.Section), []byte(e.Markdown), e.Example%25 == 0})
	}
	for _, f := range []string{"table", "strikethrough", "tasklist", "linkify"} {
		b, err := os.ReadFile(filepath.Join(dir, "extension", "_test", f+".txt"))
		if err != nil {
			t.Fatal(err)
		}
		// Each example: a number, "//- - -//", the Markdown, "//- - -//", the
		// HTML, "//= = =//".
		for i, block := range strings.Split(string(b), "//= = = = = = = = = = = = = = = = = = = = = = = =//") {
			parts := strings.Split(block, "//- - - - - - - - -//\n")
			if len(parts) < 3 {
				continue
			}
			src := strings.ReplaceAll(parts[1], "→", "\t")
			cases = append(cases, mdCase{fmt.Sprintf("%s/%d", f, i), []byte(src), i%5 == 0})
		}
	}
	return cases
}

func TestRecordMarkdown(t *testing.T) {
	dir := os.Getenv("OMNIDOC_RECORD_DIR")
	if dir == "" {
		t.Skip("set OMNIDOC_RECORD_DIR to record the Markdown frontend")
	}
	root := filepath.Join("..", "..")
	cases := goldmarkExamples(t)
	files, err := exec.Command("git", "-C", root, "ls-files", "*.md").Output()
	if err != nil {
		t.Fatal(err)
	}
	for _, p := range strings.Fields(string(files)) {
		if strings.HasPrefix(p, "docs/superpowers") || strings.HasPrefix(p, "rust/") {
			continue
		}
		b, err := os.ReadFile(filepath.Join(root, p))
		if err != nil {
			t.Fatal(err)
		}
		cases = append(cases, mdCase{p, b, true})
	}
	cases = append(cases,
		mdCase{"nesting/at-cap", []byte(strings.Repeat("- ", 1024) + "x\n"), false},
		mdCase{"nesting/over", []byte(strings.Repeat("- ", 1025) + "x\n"), true},
		mdCase{"nesting/quotes-over", []byte("ok\n\n" + strings.Repeat("> ", 1025) + "x\n"), false},
		mdCase{"nesting/ordered", []byte(strings.Repeat("1. ", 1025) + "x\n"), false},
		mdCase{"nesting/in-fence", []byte("```\n" + strings.Repeat("- ", 2000) + "\n```\n"), false},
		mdCase{"nesting/tilde-fence", []byte("~~~~\n" + strings.Repeat("> ", 2000) + "\n~~~\n" + strings.Repeat("> ", 2000) + "\n~~~~\n"), false},
		mdCase{"nesting/unclosed-fence", []byte("```\n" + strings.Repeat("- ", 2000) + "\n"), false},
		mdCase{"nesting/indented-fence", []byte("    ```\n" + strings.Repeat("- ", 1100) + "\n"), false},
		mdCase{"nesting/tabs", []byte(strings.Repeat("-\t", 1025) + "x\n"), false},
		mdCase{"nesting/no-space", []byte(strings.Repeat("-", 3000) + "\n" + strings.Repeat("1.", 2000) + "\n"), false},
		mdCase{"nesting/plus", []byte(strings.Repeat("+ ", 1025) + "x\n"), false},
		mdCase{"nesting/paren", []byte(strings.Repeat("1) ", 1025) + "x\n"), false},
		mdCase{"nesting/long-close", []byte("```\n" + strings.Repeat("- ", 2000) + "\n`````\n" + strings.Repeat("- ", 1100) + "\n"), false},
		mdCase{"nesting/two-backticks", []byte("``\n" + strings.Repeat("- ", 1100) + "\n"), false},
		mdCase{"table/aligned", []byte("| a | b | c | d |\n|:--|--:|:-:|---|\n| 1 | 2 | 3 | 4 |\n"), true},
		mdCase{"empty", nil, true},
		mdCase{"raw-html", []byte("<div style=\"color:red\">raw <b>html</b></div>\n\n<script>x</script>\n"), true},
		mdCase{"invalid-utf8", []byte("# T\xffitle\n\nbody \xc3\n"), true},
		mdCase{"crlf", []byte("# a\r\n\r\n* b\r\n* c\r\n"), true},
	)

	f, err := os.Create(filepath.Join(dir, "markdown-cases.bin"))
	if err != nil {
		t.Fatal(err)
	}
	w := bufio.NewWriter(f)
	put := func(v any) { _ = binary.Write(w, binary.LittleEndian, v) }
	bytesOut := func(b []byte) { put(uint32(len(b))); _, _ = w.Write(b) }
	put(uint32(len(cases)))
	rasters := 0
	for _, c := range cases {
		bytesOut([]byte(c.name))
		bytesOut(c.src)
		html, err := mdfront.ToHTML(c.src)
		if err != nil {
			bytesOut([]byte("error: " + err.Error()))
		} else {
			bytesOut(html)
		}
		var tr strings.Builder
		var images []*image.RGBA
		if c.render {
			doc, err := OpenBytesAs(FormatMarkdown, c.src, WithLogf(func(string, ...any) {}))
			if err != nil {
				fmt.Fprintf(&tr, "open: %v\n", err)
			} else {
				n := doc.PageCount()
				fmt.Fprintf(&tr, "format %q, %d pages\n", doc.Format(), n)
				for i := 0; i < min(n, 2); i++ {
					wpt, hpt, _ := doc.PageSize(i)
					fmt.Fprintf(&tr, "page %d size %g x %g\n", i, wpt, hpt)
				}
				for _, ro := range []RasterOptions{{MaxWidthPx: 200, MaxHeightPx: 200}, {DPI: 30}} {
					img, err := doc.RasterizePage(t.Context(), 0, ro)
					if err != nil {
						fmt.Fprintf(&tr, "raster: %v\n", err)
						continue
					}
					m := toRGBA(img)
					fmt.Fprintf(&tr, "raster %dx%d\n", m.Rect.Dx(), m.Rect.Dy())
					images = append(images, m)
				}
			}
		}
		bytesOut([]byte(tr.String()))
		put(uint32(len(images)))
		for _, m := range images {
			put([2]uint32{uint32(m.Rect.Dx()), uint32(m.Rect.Dy())})
			bytesOut(m.Pix)
			rasters++
		}
	}
	if err := w.Flush(); err != nil {
		t.Fatal(err)
	}
	if err := f.Close(); err != nil {
		t.Fatal(err)
	}
	t.Logf("markdown-cases.bin: %d cases, %d rasters", len(cases), rasters)
}
