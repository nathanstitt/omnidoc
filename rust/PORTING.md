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
| `pkg/internal/filter` `filter.go`, `ascii.go`, `flate.go`, `lzw.go`, `predictor.go`, `ccitt.go`, `ccitt_tables.go` | `crates/filter` | Ported. The CCITT tables are generated from the Go file |
| `pkg/internal/filter/jbig2decode.go` | — | Not ported. It belongs to the image path (`raster/image.go`) and will use `hayro-jbig2` |
| `pkg/internal/filter/testhook.go` (`SetMaxDecodedSizeForTest`) | `decode_with_limit` | Replaced: the limit is a parameter |
| `compress/zlib`, `compress/flate` | `miniz_oxide` 0.8 (core API) | Replaced |
| `pkg/pdf` (all files) | `crates/pdf` | Ported |
| `pkg/internal/function` (all files) | `crates/function` | Ported. `Func` (an interface with five implementers) is the enum `Function` |
| `math.Pow`, `Sin`, `Cos`, `Atan2`, `Log`, `Log10` | `libm` crate | Replaced. Not the platform C library, so a result is the same on each platform |
| `crypto/md5`, `crypto/sha256`, `crypto/sha512`, `crypto/aes` | `md-5`, `sha2`, `aes` (RustCrypto) | Replaced. CBC and RC4 are written in `crypt.rs` |

`crates/raster-bench` and Go `pkg/omnidoc/devicerecord_test.go` are port scaffolding (parity unit 2).
Go `pkg/internal/filter/portcases_test.go` records the cases that
`crates/filter/tests/differential.rs` replays. Go `pkg/pdf/portcases_test.go` records the dumps
that `crates/pdf/src/differential.rs` compares.

## Test correspondence

| Go test file | Rust tests |
| --- | --- |
| `render/matrix_test.go` (8), `render/path_test.go` (5) | `crates/render/src/matrix.rs`, `path.rs` (same names) |
| `raster/blend_test.go` `TestSeparableBlendMath` | `crates/render/src/blend.rs` `separable_values` |
| `raster/device_test.go` (8), `group_test.go` (5), `clipmask_test.go` (5), `blend_test.go` (3), `offscreen_test.go` (4), `stroke_test.go` (8), `drawglyph_test.go` (1) | `crates/raster/tests/device.rs` (same names in snake case) |
| `filter/filter_test.go` (10) | `crates/filter/tests/filter.rs` (same names in snake case, and 3 new tests of the error kinds and the limit) |
| `filter/ccitt_test.go` (10) | `crates/filter/tests/differential.rs` `ccitt_cases`. The Go tests are round trips through a test encoder; the 2738 committed cases hold the output of that encoder for each test image and parameter set, with the Go result. The encoder is not ported |
| `filter/jbig2decode_test.go` | Not ported: its code is not ported |
| `function/function_test.go` (22) | `crates/function/tests/differential.rs`: 278 committed functions (each function of the Go tests, and more), 2974 evaluations with the Go results; and the unit tests of `postscript.rs` |
| `pdf/pdf_test.go`, `contents_test.go`, `malformed_test.go` (tests that parse a generated fixture) | `crates/pdf/src/differential.rs` `core_cases`: 44 committed fixtures, each with the Go dump of the trailer, the pages, the content and each object |
| `pdf/crypt_test.go` | `differential.rs` `decrypt_standard` |
| `pdf/pdf_test.go` concurrency and size-limit tests | `differential.rs` `concurrent_access_gives_the_same_objects`, `decoded_size_limit_is_an_error_class` |
| `pdf/content_scan_test.go` | `content_scan.rs` tests |
| `pdf/fuzz_test.go` | Not ported as a fuzz target. `differential` compares 1831 damaged variants with Go, and `garbage_is_an_error_and_not_a_panic` has the seed inputs |
| lexer and parser cases of `pdf_test.go` | `lexer.rs`, `parser.rs` tests |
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
- Function: a result of `pow`, `sin`, `cos`, `atan2` or `log` can differ from Go in the last bits
  (Go has its own implementations). Go on arm64 also fuses a multiply and an add into one
  operation, and Rust does not. The differential test accepts a relative difference of 1e-12.
- Function: a sampled function whose sample count overflows is a parse error. Go multiplies with
  wraparound, parses a table of the wrong size, and panics at each evaluation.
- Function: `Function::parse` takes a document, not an optional one; `Document::empty()` is the
  Go nil document.
- PDF: `Object` is an enum; the compound variants hold an `Arc`. A key that is absent is `None`,
  which is not `Object::Null` (Go: a nil interface and `Null{}`).
- PDF: `Dict` iterates in key order (a Go map is random). `debug()` prints in that order, and a
  real with the Rust float format, not `%g`.
- PDF: `Page` has no pointer to its document. `content_bytes` takes the document.
- PDF: `Document::page` returns `Option`; Go returns an error for a bad index.
- PDF: the decoded-size limit is an argument (`parse_with_limit`), not a package variable.
- PDF: the error is `Error::{Io, Encrypted, NeedsPassword, Filter, Malformed}`. `Filter` holds
  the filter error, so its kind is the class that Go finds with `errors.Is`.
- PDF: with no trailer and two catalog objects, the rebuild takes the catalog with the lowest
  object number. Go ranges over a map, so its choice is random.
- PDF: `ContentScanner` gives an operator as a `String` (lossy for bytes that are not UTF-8).
- PDF: `decoded_stream` loses the image filter name when the decode fails (Go returns the two).
- Filter: `decode` returns `Cow`. A chain with no stage, and a stage with no predictor, gives the
  input back with no copy, as Go returns the same slice.
- Filter: the error is `Error { stage, filter, kind, message }`. `ErrorKind` has one variant for
  each Go sentinel (`Unsupported`, `TooLarge`, `Ccitt`) and `Malformed` for the other errors.
- Filter: predictor parameters that make Go index out of range (negative `Colors`) give a
  `Malformed` error. Go panics, and the page-level `recover` catches it.
- Filter: a PNG predictor with a row longer than the data returns empty output with no
  allocation. Go allocates two rows of `Columns` size first.
- Filter: the CCITT decoder stops with `TooLarge` when its output passes the limit (a row can
  cost one bit of input). Go checks the size only after the stage.
- Filter: `CcittParams.end_of_block` is not read. The Go decoder stores it and does not read it.
- Filter: the LZW table stops at 4096 entries. Go lets it grow; the extra entries cannot be read.

## Quirks kept

- A `restore` on the base clip level removes the clip. In a group it is a no-op.
- A stroke width of 0 or less is 1 px. A miter limit below 1 is 10.
- A `LineTo` or `CubeTo` with no current point starts a subpath as the Go stroker did.
- `clamp8` rounds half up; CMYK conversion is the naive `(1−c)(1−k)`.
- Blend math keeps the Go `math.Min`/`math.Max` NaN result.
- Function: an empty array is "missing" (a nil slice in Go), except `/Bounds` of a stitching
  function with one sub-function (an accepted Go defect).
- Function: a PostScript word is a number if Go `strconv.ParseFloat` accepts it: underscores
  between digits, hexadecimal floats, `inf`, `nan`; a value that overflows is an operator.
- Function: a program error gives zeros that are not clamped to `/Range`; a short stack is
  right-aligned in the outputs; `div`, `idiv` and `mod` by zero give 0; `not` of a value that is
  not 0 or 1 is the bitwise complement.
- Function: a float goes to an integer with saturation, NaN to 0 (in Go it depends on the CPU).
- Function: a sampled function with many dimensions of size 1 visits 2^m corners, as Go does.
- PDF: numbers go through `f64` in the lexer, so an integer above 2^53 loses precision. A value
  out of the integer range saturates (in Go the result depends on the CPU).
- PDF: an empty `/Kids` array counts as no array (it is a nil slice in Go), so such a node with
  `/Contents` or `/MediaBox` and no `/Type` is a page.
- PDF: `/DP` is read only if `/DecodeParms` is absent; a null `/DecodeParms` hides `/DP`.
- PDF: a lexer error in the two tokens after an integer, or in the token after `>>`, fails the
  object.
- PDF: cross-reference entries that were read before an error stay, and the rebuild adds to them.
- PDF: only the empty user password is tried. `aes_cbc_decrypt` gives malformed input back as it
  is, less the IV block.
- Filter: predictor arithmetic on `Colors`, `BitsPerComponent` and `Columns` wraps as Go `int`
  does. A bytes-per-pixel of 0 (negative `Colors`) makes PNG "Sub" add each byte to itself.
- Filter: an ASCII85 group above `s8W-!` wraps to 32 bits and is not an error.
- Filter: a truncated Flate, LZW, ASCII or run-length stream gives the bytes decoded so far.
- Filter: a zlib stream with a wrong Adler-32 is decoded again as raw deflate, and is an error
  only if that fails also. The zlib header test is the Go test (no preset dictionary).

## Go defects not reproduced (owner decision, 2026-12-01)

The differential runs found four cases where the Go result does not agree with the
specification or the data, and the Rust result does. The owner accepted the Rust result for each;
the contract records them. The Rust behaviour comes from `kurbo` and `miniz_oxide`.

| Cases | Go | Rust |
| --- | --- | --- |
| `svg-painting-stroke-miterlimit-{default,invalid-value,value-with-percent}` | Draws the full miter tip at ratio 4.12 with limit 4 | Bevel |
| `svg-painting-stroke-dashoffset-negative-value` | Starts with a long dash | Starts 15 into the gap |
| Truncated deflate stream (16 of 8372 filter cases) | `compress/flate` drops the last complete symbol (a match or a literal) | Emits the match (258 bytes at most) |
| Stitching function with one sub-function and `/Bounds []` | Reads the empty array as missing; the function does not parse | Parses |

## Raster pages above 1 %

The other 19 pages above 1 %, by cause. Four pairs were compared by eye; the others are assigned
by fixture type and are not all examined.

- Dense text (5 PDF pages) and dense small shapes (4 pattern pages, 3 marker pages): antialiasing.
- Dashes on a circle (6 pages): the dashes drift by about 1 px along the arc. `kurbo` and
  `rasterx` measure the length of a cubic differently.
- `stroke-control-points-clamping-1`: not examined.

The pages above the limit, with their causes, are in `crates/raster-bench/allow-1pct.txt`. CI runs
`raster-bench --limit 1 --allow` on the PDF, DOCX and SVG recordings: a page above the limit that
is not in the file fails, and so does an entry that is no longer above it.

## Font leaf: survey of the replaced library (in progress, 2026-12-01)

`skrifa` 0.50 (with the `type1` feature) replaces the Go `textlayout` library. It reads SFNT,
Type 1 (PFB and PFA) and standalone CFF, so `hayro-font` is not necessary. Go records, for 20
fixture fonts, the values that the Go glyph program layer gives; `crates/font/tests/programs.rs`
compares. The survey reports and does not fail yet. No font code is ported.

Agree for all 20 fonts: units per em, glyph count, glyph names (a name that `skrifa` synthesizes
is "no name", as in Go), and the character map of the SFNT fonts.

To reproduce in the port (found in the `textlayout` source and confirmed by the survey):

- Go ends a contour with a line back to its start if the contour is not there already; `skrifa`
  leaves that to the close. With that rule the TrueType outlines agree to 2e-16 em, and all 2478
  CFF outlines (standalone and in OpenType) have the same bits.
- Type 1: `closepath` adds that line and leaves the current point of the Go library where it was,
  so the next `moveto` adds the line a second time. Each contour but the last gets two closing
  lines. With that rule all Type 1 outlines have the same bits, but the glyphs below.
- Go gives no character map for a standalone CFF font. `skrifa` makes one from the glyph names.
- Type 1 character map: the Go library sets `cmap[GlyphToRune(name)] = gid` for each glyph in
  order, so the last glyph wins (`$` maps to `dollar.oldstyle`, not `dollar`) and each name with no
  character goes to U+0000. The Go `Face` looks up by glyph name first and uses this map last.
  The port must build the same map from the names; it needs a port of `GlyphToRune`.

Go defects seen (not decided):

- Type 1: 2 to 5 glyphs in each bundled font have no outline and advance 0 in Go (`hyphen.alt`,
  `tie`, `undertie`); the Go charstring interpreter fails on them. `skrifa` draws them.

TrueType (`glyf`) outlines: 469 of 34 000 glyphs differ, for three causes that are all in the
Go library code (`truetype/rd_outlines.go`):

- A contour whose last point is on the curve always ends with a line to its first point, also
  when the two points are equal (a zero-length line). `skrifa` does not emit that line.
- A contour whose first point is off the curve starts, in Go, at the first on-curve point that
  follows; `skrifa` starts at the last point, as FreeType does. The shape is the same, but the
  segments are rotated, so the op stream differs in structure (134 glyphs).
- `skrifa` rounds the points of a scaled composite component to integer units; Go keeps the
  fraction (0.495 font unit at most in the fixtures; in the accepted tolerance).

Plan: for `glyf` outlines the port reads the raw contour points from `read-fonts` and runs a port
of the Go segment builder and composite assembly, so that these three differences do not occur.
CFF and Type 1 outlines come from `skrifa` with the two closing-line rules.

## Follow-ups (after parity)

- No pull request until the port is complete (owner decision, 2026-12-01). The work stays on one
  local branch with a commit for each leaf.
- Generate the third-party notices for a binary release (`cargo about`).

- Give `begin_group` the opacity, blend mode and masks, so a group can be a native vello layer.
- Sample a shading only in the exact clip, not its bounding box.
- Go `TestHTMLDocShowcase` needs a loopback socket and fails in a sandbox without one.

## Verification (2026-12-01)

- `cargo test --all`: 98 passed (21 render, 35 raster, 17 filter, 18 pdf, 7 function).
- Filter differential run: 11110 cases compared (Go: 4209 ok, 14 unsupported, 23 too large, 5234
  error, 2 panic, 1628 CCITT error). 0 differences that are not explained; 16 in the accepted
  truncated-match class. The cases include the Go traps for this package: wraparound and negative
  predictor parameters, an empty and a nil-stage chain, and each error sentinel.
- Function differential run: 278 functions compared (Go parses 224), 2974 evaluations: 2885 have
  the same bits as Go, 45 are near (1e-12), 44 are Go panics that Rust reports as a parse error
  (the sample count that wraps). 0 differences.
- PDF differential run: 1881 documents compared (50 fixtures and 1831 damaged variants; Go parses
  1279 and gives an error class for 602). 0 differences that are not explained; 1 stream in the
  accepted truncated-symbol class. The check of that class is exact: the Go length and hash must
  be those of a prefix of the Rust output.
- Differential run, unit 2: 984 pages compared. 639 are in ±4 / 0.2 %. 23 are above 1 %; they are
  not examined yet.
- Not run: the full Go suite (`go test ./...`); `golangci-lint` (the local binary is built with
  Go 1.26 and cannot read the Go 1.27 standard library; CI has its own); the new CI job itself.
