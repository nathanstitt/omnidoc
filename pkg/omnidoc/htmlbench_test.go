package omnidoc

// A timing of the Go HTML pipeline on one file, to compare with the Rust
// port (rust/crates/html-bench). It runs only when OMNIDOC_BENCH_HTML names
// a file; the linked resources are read from the directory of the file.
//
//	OMNIDOC_BENCH_HTML=/abs/page.html go test ./pkg/omnidoc -run TestBenchHTMLFile -v

import (
	"context"
	"image/color"
	"image/png"
	"os"
	"path/filepath"
	"sort"
	"testing"
	"time"

	"github.com/nathanstitt/omnidoc/pkg/resource"
)

func TestBenchHTMLFile(t *testing.T) {
	path := os.Getenv("OMNIDOC_BENCH_HTML")
	if path == "" {
		t.Skip("set OMNIDOC_BENCH_HTML to time the HTML pipeline on a file")
	}
	src, err := os.ReadFile(path)
	if err != nil {
		t.Fatal(err)
	}
	const w, h, iters = 1920, 480, 15
	ctx := context.Background()
	var open, raster, total []float64
	for i := 0; i < iters; i++ {
		t0 := time.Now()
		doc, err := OpenHTMLBytes(src, WithPageSize(w, h), WithResourceLoader(resource.DirLoader{Base: filepath.Dir(path)}))
		if err != nil {
			t.Fatal(err)
		}
		// The page count makes the layout run.
		if doc.PageCount() < 1 {
			t.Fatal("no page")
		}
		t1 := time.Now()
		img, err := doc.RasterizePage(ctx, 0, RasterOptions{MaxWidthPx: w, MaxHeightPx: h, Background: color.White})
		if err != nil {
			t.Fatal(err)
		}
		t2 := time.Now()
		open = append(open, t1.Sub(t0).Seconds()*1000)
		raster = append(raster, t2.Sub(t1).Seconds()*1000)
		total = append(total, t2.Sub(t0).Seconds()*1000)
		if i == iters-1 {
			if out := os.Getenv("OMNIDOC_BENCH_PNG"); out != "" {
				f, err := os.Create(out)
				if err != nil {
					t.Fatal(err)
				}
				_ = png.Encode(f, img)
				_ = f.Close()
			}
		}
	}
	median := func(v []float64) float64 {
		sort.Float64s(v)
		return v[len(v)/2]
	}
	t.Logf("%s: %dx%d: parse+layout %.2f ms | paint+raster %.2f ms | total %.2f ms", path, w, h, median(open), median(raster), median(total))
}
