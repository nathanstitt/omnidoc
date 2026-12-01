# Porting notes

The contract is [PARITY-CONTRACT.md](PARITY-CONTRACT.md). This file has only what a reviewer needs.

## Item correspondence

| Go | Rust | State |
| --- | --- | --- |
| `pkg/internal/render` `device.go`, `paint.go`, `color.go`, `matrix.go`, `path.go`, `blend.go` | `crates/render` | Ported |
| `pkg/internal/render/vertex.go` | — | Not ported |
| `pkg/internal/raster` `device.go`, `stroke.go`, `blend.go`, `geom.go` | `crates/raster` (`RasterDevice`) | Ported on `vello_cpu` |
| `pkg/internal/raster` `page.go`, `image.go`, `shading.go`, `shading_mesh.go` | — | Not ported (needs `pdf`, `content`, `function`) |
| `golang.org/x/image/vector`, `srwiley/rasterx` | `vello_cpu` 0.4 | Replaced |

`crates/raster-bench` and Go `pkg/omnidoc/devicerecord_test.go` are port scaffolding (parity unit 2).

## Test correspondence

| Go test file | Rust tests |
| --- | --- |
| `render/matrix_test.go` (8), `render/path_test.go` (5) | `crates/render/src/matrix.rs`, `path.rs` (same names) |
| `raster/blend_test.go` `TestSeparableBlendMath` | `crates/render/src/blend.rs` `separable_values` |
| `raster/device_test.go` (8), `group_test.go` (5), `clipmask_test.go` (5), `blend_test.go` (3), `offscreen_test.go` (4), `stroke_test.go` (8), `drawglyph_test.go` (1) | `crates/raster/tests/device.rs` (same names in snake case) |
| `render/vertex_test.go`, `raster/golden_test.go`, `page_test.go`, `shading*_test.go`, `image*_test.go`, `jbig2*_test.go`, `inline_image_test.go`, `imagecs_test.go` | Not ported: their code is not ported |

## Intended divergences

- Pixels differ from the Go rasterizer (see the contract for the measured baseline).
- Blend modes are `BlendMode`, parsed one time. An unknown name is source-over, as in Go, but the
  parse is at the caller.
- `ShadingDescriber` is `Shader::describe` with a default of `None`.
- A nil `GroupMask` is `None`; a mask is `Arc<AlphaMask>`.
- `image.Image` is an RGBA8 `Pixmap` with an alpha kind. Gray, CMYK and encoded passthrough are not
  modelled yet; `pdfwrite` will need them.
- `Segment` is an enum. `continuation` exists only on `CubeTo` (Go set it only there).
- `Matrix::default()` is the identity (the Go zero value is all zeros). `Matrix.Mul` is `then`.
- `Path.Clone` on nil and `TransformPath(nil)` have no equivalent: a path is not optional.
- `RasterDevice::new` returns `None` above 65535 px on a side (`vello_cpu` limit). Go had no limit.
- The device is deferred. Pixels exist only after `finish()`; Go painted into a caller-owned image.
- `NewRegion` / `WriteBounds` (sub-region render) are not ported.
- `SetLogf` is not ported. The Go device logs no degradation on these paths today.
- `build_clip_mask` unions children with source-over (`a + b − ab`); Go used `max`. They differ
  only where two antialiased edges overlap.
- An image edge is antialiased; Go tested the pixel center.

## Quirks kept

- A `restore` on the base clip level removes the clip. In a group it is a no-op.
- A stroke width of 0 or less is 1 px. A miter limit below 1 is 10.
- A `LineTo` or `CubeTo` with no current point starts a subpath as the Go stroker did.
- `clamp8` rounds half up; CMYK conversion is the naive `(1−c)(1−k)`.
- Blend math keeps the Go `math.Min`/`math.Max` NaN result.

## Follow-ups (after parity)

- Give `begin_group` the opacity, blend mode and masks, so a group can be a native vello layer.
- Sample a shading only in the exact clip, not its bounding box.
- Go `TestHTMLDocShowcase` needs a loopback socket and fails in a sandbox without one.

## Verification (2026-12-01)

- `cargo test --all`: 56 passed (21 render, 35 raster).
- `cargo clippy --all-targets`: no warnings. `cargo fmt --all` applied to the new files only.
- `go vet ./pkg/omnidoc/` and `go test ./pkg/omnidoc -run TestRecordDeviceOps`: pass.
- Differential run, unit 2: 984 pages compared. 639 are in ±4 / 0.2 %. 23 are above 1 %; they are
  not examined yet.
- Not run: the full Go suite (`go test ./...`), the concurrency check, the Go-trap corpus.
