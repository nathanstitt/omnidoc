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
| `pkg/internal/filter` `filter.go`, `ascii.go`, `flate.go`, `lzw.go`, `predictor.go` | `crates/filter` | Ported |
| `pkg/internal/filter` `ccitt.go`, `ccitt_tables.go`, `jbig2decode.go` | — | Not ported. `CCITTFaxDecode` returns `Unsupported` until then (`PORT-TODO`) |
| `pkg/internal/filter/testhook.go` (`SetMaxDecodedSizeForTest`) | `decode_with_limit` | Replaced: the limit is a parameter |
| `compress/zlib`, `compress/flate` | `miniz_oxide` 0.8 (core API) | Replaced |

`crates/raster-bench` and Go `pkg/omnidoc/devicerecord_test.go` are port scaffolding (parity unit 2).
Go `pkg/internal/filter/portcases_test.go` records the cases that
`crates/filter/tests/differential.rs` replays.

## Test correspondence

| Go test file | Rust tests |
| --- | --- |
| `render/matrix_test.go` (8), `render/path_test.go` (5) | `crates/render/src/matrix.rs`, `path.rs` (same names) |
| `raster/blend_test.go` `TestSeparableBlendMath` | `crates/render/src/blend.rs` `separable_values` |
| `raster/device_test.go` (8), `group_test.go` (5), `clipmask_test.go` (5), `blend_test.go` (3), `offscreen_test.go` (4), `stroke_test.go` (8), `drawglyph_test.go` (1) | `crates/raster/tests/device.rs` (same names in snake case) |
| `filter/filter_test.go` (10) | `crates/filter/tests/filter.rs` (same names in snake case, and 3 new tests of the error kinds and the limit) |
| `filter/ccitt_test.go`, `jbig2decode_test.go` | Not ported: their code is not ported |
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
- Filter: `decode` returns `Cow`. A chain with no stage, and a stage with no predictor, gives the
  input back with no copy, as Go returns the same slice.
- Filter: the error is `Error { stage, filter, kind, message }`. `ErrorKind` has one variant for
  each Go sentinel (`Unsupported`, `TooLarge`, `Ccitt`) and `Malformed` for the other errors.
- Filter: predictor parameters that make Go index out of range (negative `Colors`) give a
  `Malformed` error. Go panics, and the page-level `recover` catches it.
- Filter: a PNG predictor with a row longer than the data returns empty output with no
  allocation. Go allocates two rows of `Columns` size first.
- Filter: the LZW table stops at 4096 entries. Go lets it grow; the extra entries cannot be read.

## Quirks kept

- A `restore` on the base clip level removes the clip. In a group it is a no-op.
- A stroke width of 0 or less is 1 px. A miter limit below 1 is 10.
- A `LineTo` or `CubeTo` with no current point starts a subpath as the Go stroker did.
- `clamp8` rounds half up; CMYK conversion is the naive `(1−c)(1−k)`.
- Blend math keeps the Go `math.Min`/`math.Max` NaN result.
- Filter: predictor arithmetic on `Colors`, `BitsPerComponent` and `Columns` wraps as Go `int`
  does. A bytes-per-pixel of 0 (negative `Colors`) makes PNG "Sub" add each byte to itself.
- Filter: an ASCII85 group above `s8W-!` wraps to 32 bits and is not an error.
- Filter: a truncated Flate, LZW, ASCII or run-length stream gives the bytes decoded so far.
- Filter: a zlib stream with a wrong Adler-32 is decoded again as raw deflate, and is an error
  only if that fails also. The zlib header test is the Go test (no preset dictionary).

## Open triage (owner decision)

The differential run found two cases where the Go render does not agree with the SVG
specification and the Rust render does. The Rust behaviour comes from `kurbo`; it is not a change
made for the port. Until the owner decides, these pages stay above the raster limit.

| Pages | Go | Rust | Specification |
| --- | --- | --- | --- |
| `svg-painting-stroke-miterlimit-{default,invalid-value,value-with-percent}` | Draws the full miter tip | Bevel | Miter ratio is 4.12, the default limit is 4: bevel |
| `svg-painting-stroke-dashoffset-negative-value` | Starts with a long dash | Starts in the gap | Offset −15 on `10 20` starts 15 into the gap |

Options: (1) keep the Rust result and record a dated contract change; (2) reproduce the Go result
in `RasterDevice::stroke`.

Filter: on a truncated deflate stream, Go `compress/flate` drops a last match whose bits end
exactly at the end of the data (verified with the Go standard library alone and with an
independent bit-level decode). `miniz_oxide` emits the match, so the Rust output is the Go output
and then 258 bytes at most that the stream does encode. 16 of the 8372 recorded cases. The
differential test counts them as a named class. Options: (1) keep the Rust result; (2) write a
deflate decoder that reproduces the Go result.

The other 19 pages above 1 %, by cause. Four pairs were compared by eye; the others are assigned
by fixture type and are not all examined.

- Dense text (5 PDF pages) and dense small shapes (4 pattern pages, 3 marker pages): antialiasing.
- Dashes on a circle (6 pages): the dashes drift by about 1 px along the arc. `kurbo` and
  `rasterx` measure the length of a cubic differently.
- `stroke-control-points-clamping-1`: not examined.

## Follow-ups (after parity)

- Give `begin_group` the opacity, blend mode and masks, so a group can be a native vello layer.
- Sample a shading only in the exact clip, not its bounding box.
- Go `TestHTMLDocShowcase` needs a loopback socket and fails in a sandbox without one.

## Verification (2026-12-01)

- `cargo test --all`: 70 passed (21 render, 35 raster, 14 filter).
- Filter differential run: 8372 cases compared (Go: 3099 ok, 14 unsupported, 23 too large, 5234
  error, 2 panic). 0 differences that are not explained; 16 in the pending truncated-match class.
  The cases include the Go traps for this package: wraparound and negative predictor parameters,
  an empty and a nil-stage chain, and each error sentinel.
- `cargo clippy --all-targets`: no warnings. `cargo fmt --all` applied to the new files only.
- `go vet ./pkg/omnidoc/` and `go test ./pkg/omnidoc -run TestRecordDeviceOps`: pass.
- Differential run, unit 2: 984 pages compared. 639 are in ±4 / 0.2 %. 23 are above 1 %; they are
  not examined yet.
- Not run: the full Go suite (`go test ./...`), the concurrency check, the Go-trap corpus.
