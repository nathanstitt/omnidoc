# Parity contract — Omnidoc Go → Rust (v2.0)

> **Historical record.** The port is complete (cut-over 2026-12-05). At cut-over we deleted the Go
> code, the Go recorders and the differential tests. Thus the commands and the file paths below
> that name `pkg/`, `cmd/`, `rust/`, `OMNIDOC_RECORD_DIR` or `raster-bench` are historical. A path
> under `rust/crates/` is now under `crates/`.

Status: accepted by the owner on 2026-12-01 (parity units, raster limit, glyph tolerance).

## End state

**A — replacement.** A Rust workspace replaces the Go module. No bindings, no cgo. Work is done in
`rust/`. At cut-over the Go code is deleted and the workspace moves to the repository root. Users
who import the Go module lose the library at v2.0.

## Unit of parity

There are four units. Each has a different comparison, because the Rust port does not use the Go
rasterizer, shaper or font parser.

1. **Device op stream** (frontends: parse, cascade, layout, interpretation). One page of one input
   document gives one sequence of `render::Device` calls. This unit does not depend on the
   rasterizer, so it is the primary evidence for all code above the `Device` seam.
2. **Raster page** (the raster backend). One op stream gives one RGBA page.
3. **Library function** (leaf packages with no pixels: filters, parsers, codecs). One call with
   recorded arguments gives one result or one error class.
4. **Output file** (writers: PDF, SVG, DOCX, XLSX, PPTX, EPUB, HTML, Markdown, RTF, CSV; text
   extraction) and **CLI invocation** (argv in; files, stdout and exit code out).

## Acceptable differences

- Pixels, in the limits of "Measurement" below. The rasterizer is `vello_cpu`, not
  `x/image/vector` + `rasterx`.
- Op stream: coordinates that differ by 1e-6 device pixels or less.
- Glyph outlines: a coordinate that differs by 0.5 font unit or less (owner decision, 2026-12-01).
  `skrifa` replaces the Go font library and, for example, rounds the points of a scaled composite
  component to integer units. A difference in the number or kind of segments is not in this
  tolerance.
- A float result that differs from Go in the last bits (relative 1e-12): Go has its own `pow`,
  `sin`, `cos`, `atan2` and `log`, and on arm64 it fuses a multiply and an add. The Rust port uses
  the `libm` crate, so its results are the same on each platform. Where such a bit decides a
  line break, the layout differs; each case is a named, counted rule (two at present, rule
  "fused multiply-add": the table of `testdata/fonts/PROVENANCE.md`, and a filter region bound
  in the SVG writer test).
- Glyph positions that differ because `harfrust` and the Go HarfBuzz port disagree, if the
  difference is 0.05 px or less at 150 DPI. A larger difference is a defect
  until it is examined and recorded here.
- Decoded JPEG images: compared by luma, mean difference 3 at most (owner decision, 2026-12-01:
  "more tolerance is fine"). The Rust decoder (`zune-jpeg`) interpolates the chroma planes, as
  libjpeg does; Go `image/jpeg` repeats the chroma samples, so chroma differs at sharp colour
  edges (up to 112 of 255 in the 16 px checkerboard fixture). The lossless image filters,
  JBIG2 and CCITT included, stay exact.
- Damaged font programs: the two font libraries do not accept the same damaged fonts (measured:
  agreement on 745 of 900 damaged variants). Rust must not panic; the count is reported (owner
  decision, 2026-12-01).
- Byte encoding of PNG, zip and deflate streams. Compare the decoded content.
- Wording of log and error messages.
- An SVG document that is not well-formed XML (owner decision, 2026-12-01): the XML reader is
  `quick-xml`, not a port of `encoding/xml`. Rust can reject it, or keep other elements than Go.
  Rust must not panic; the harness reports the counts.
- An XLSX part with no root element in the editor (rule "Go panic"): Go panics; Rust gives
  the zero value of a read and an error from a change. The state after it must still match.
- The error text of an XLSX part that is not well-formed XML (rule "XML error text"). The XML
  reader is `quick-xml`; the part fails at the same point as in Go, but with another message.
  A number that does not parse keeps the Go text.
- The HTML of the Markdown frontend (owner decision, 2026-12-03). The parser is `comrak`, not
  a port of `goldmark`. The HTML is compared after a syntax rule (XHTML void elements, attribute
  order); the cases that still differ are a named list in `crates/omnidoc/tests/markdown.rs`
  (8 of 774), and the test fails on a new one. The nesting-limit error is exact.
- Timing and the order of work between threads.
- Order of map iteration in an output, only where Go did not sort it.

## Performance before exact parity (owner decision, 2026-12-01)

The dashboard on the embedded target (`PORTING.md`, "HTML render speed") must render faster. The
owner accepts a slight variation in rendering where it gives performance. Rules for such a
change:

- It is measured: the notes give the time before and after.
- It is listed in `PORTING.md` with what varies, and the differential harness has a named rule
  for it with a count.
- A change that gives speed and no variation needs no rule.

## Accepted Go defects

The Rust result is the contract for these. Each is a dated owner decision.

- 2026-12-01: a miter join above the miter limit is a bevel. (Go drew the full tip at ratio 4.12
  with limit 4.)
- 2026-12-01: a negative dash offset shifts the pattern as the SVG specification says.
- 2026-12-01: a truncated deflate stream gives all the complete symbols. (Go `compress/flate`
  drops the last complete symbol, a match or a literal; the Rust output is the Go output and then
  258 bytes at most.)

- 2026-12-01: a stitching function (type 3) with one sub-function and an empty `/Bounds` array
  parses. (Go reads the empty array as missing and rejects the function, so the gradient is lost.)

- 2026-12-01: a Type 1 glyph whose charstring uses `div` is drawn. (The Go parser has no `div`
  operator; such a glyph has no outline and advance 0 in Go. In a bundled font with no
  `/Encoding`, code 0 then shows `hyphendbl.alt`, where Go shows nothing.) Note (2026-12-05):
  no longer true for code 0; rule `type1-cmap-standard-names` does not map U+0000.

- 2026-12-03: a translucent canvas background is written premultiplied into the page image.
  (Go writes the straight colour into the premultiplied image, an invalid pixel such as
  (0,0,255,128).)

- 2026-12-01: a byte order mark at the start of an HTML document is dropped. (In Go it is a text
  node under `<html>`.)

The harness has one named rule for each, and the report gives the count.

## Unacceptable differences

- An op that is missing, added, reordered or of a different kind.
- A different page count or page size.
- A different error class or exit code. The Go sentinel errors (`ErrRegionUnsupported`,
  `ErrUnsupportedScheme`, and the others found in phase 1) each get one Rust error variant.
- An input that Go accepts and Rust rejects, and the reverse (but damaged font programs, above).
- A degradation that Go logs and Rust does silently.
- A panic on malformed input. One bad page must not stop a batch.
- Decoded image samples from the lossless filters (Flate, LZW, CCITT, JBIG2, predictors).
- Text content of an output file or of text extraction.

## Measurement

- **Corpus:** `gen.Core` (37 pages), `testdata/external` PDF (16) and DOCX (13), the `htmldoc`
  showcase (51), and the resvg SVG suite (867). 984 pages. New formats add their fixtures as their
  frontend is ported.
- **Recorder:** Go `pkg/omnidoc/devicerecord_test.go` writes the op stream and the Go render of
  each page (`OMNIDOC_RECORD_DIR`).
- **Unit 1:** the Rust frontend records its op stream in the same format. The harness compares the
  two streams op by op and reports pages compared and pages that differ.
- **Unit 1, content interpreter:** 90 content streams, 18 053 Device calls, with resources for
  fonts, forms and ExtGState values.
- **Unit 1, HTML paint:** 175 pages of 169 HTML documents (3024 Device calls) through the Rust
  parse, box generation, layout and paint against the Go pipeline. An image from a rasterized
  surface (blurred shadow, CSS filter): mean difference 1.0 at most.
- **Unit 1, SVG draw:** 893 pages (208 844 Device calls) of the resvg files and of 26 generated
  documents. Rules: arc split, 4 pages; combined clip mask (pixels not compared), 14 pages.
- **Unit 1, PDF end to end:** the 53 recorded PDF pages (17 823 Device calls) through the full
  Rust pipeline against the full Go pipeline.
- **Unit 2:** `raster-bench` replays the Go op stream on the Rust backend and compares the page
  with the Go render. A pixel differs if a channel is more than 4 away. Baseline, measured
  2026-12-01 with `vello_cpu` 0.4.0: median 0.03 % of pixels differ, 95th percentile 0.73 %,
  maximum 4.41 %. Limit: 1 % for each page; each page above the limit (23
  today) is examined by eye and listed in `PORTING.md` with its cause.
- **Rust goldens:** generated from the Rust render after that examination. The Go golden PNGs are
  not reused. The Go rule stays: ±4 for each channel, 0.2 % pixel budget, against the Rust goldens.
- **Unit 3:** a Go test records each call with its result; a Rust test replays the file. Filters:
  11110 cases (valid, truncated and corrupted input for each filter, chains, the size limit).
  The 2738 CCITT cases are committed, so they run with no Go toolchain.
  Functions: 278 functions, 2974 evaluations (committed).
  Fonts: 20 font programs (55 667 glyphs) and the 54 fonts of 48 PDFs (55 918 glyphs).
  Faces: 999 font files (972 damaged WOFF files), 100 bundled lookups; 514 faces, 837 184 values.
  CSS: 283 sheets, 4604 literals, 85 171 property values in 3 forms, 525 documents (8572 element
  styles); 276 020 values.
  HTML: 1319 documents (committed).
  Filter grammar: 1960 values (committed). Layout geometry: 400 cases (committed).
  Data URLs: 373 URLs (committed).
  Inline text: 256 cases, 9536 glyphs, 13 998 checks.
  Box generation: 472 documents, 11 952 boxes.
  CSS layout (block, inline, flex, grid, table, floats, positioning, SVG content, images): 648
  documents, 5774 fragments, 82 402 items.
  SVG filter primitives: 1280 calls (committed); float channels within 1e-5.
  SVG geometry: 2550 cases (committed); path coordinates within 1e-6; rule: arc split, 4 cases.
  GIF and WebP images: 28 inputs and 78 damaged inputs; 5070 YCbCr conversions (committed).
  Text, CSV, TSV, image and SVG frontends: 462 cases; the generated HTML and the open result exactly (the XML error text excepted), 532 rasters by mean channel difference with counted bounds. Image headers and gzip: 414 inputs, the result and the error text exactly (the flate offset excepted).
  Document API (HTML and PDF): 95 cases; the transcript of each open, size, raster and error; 555 rasters by mean channel difference (3 or less), with four counted rules.
  Format detection: 3042 inputs with five hints each; the format words (460 lines).
  ZIP archives: 579 inputs (289 opened); the transcript of each entry and read, error text included.
  CFB containers: 955 inputs (407 opened); the transcript of each list and read, error text included.
  HEIF and HEVC: 105 files (85 images) and 296 damaged files; each byte of each image.
  SVG document tree: 906 documents, 9751 elements (committed); 544 damaged documents (result
  class and no panic; the count with the tree of Go is reported).
  SVG cascade and style: 2333 documents, 11 787 elements.
  Path vertices: 125 paths, 417 vertices, 121 bisectors (committed).
  SVG scene: 910 documents, 12 814 lines; floats within 1e-6, gradient samples within 1; rule:
  arc split, 5 lines.
  CSS pagination: 1040 layouts, 3804 pages, 1 316 719 items; rule: margin box order (Go map
  iteration), 1416 pages in this recording.
  PDF: 1881 documents (50 fixtures, 1831 damaged variants); the dump of each is the error class,
  or the trailer, the pages, the page content and each object. 44 fixtures are committed.
- **Unit 4:** each Go output file and the Rust output file are compared after decoding
  (decompressed streams, parsed XML, extracted text).
- **CI:** the harness runs on each commit from the first ported leaf. The report gives the
  denominator.
- **Go traps** (one case each, added as the code that has them is ported): integer wraparound,
  zero-value struct, nil map or nil slice, mutated subslice, caller that matches an error sentinel.
- **Concurrency:** the multi-page render runs with more than one worker under the differential
  harness.

## Not ported

- `pkg/internal/filter/jbig2` (vendored): replaced by `hayro-jbig2`.
- `hayro-ccitt` is not used. The Go CCITT decoder is project code (375 lines and tables), and a
  direct port gives the Go result on damaged streams.
- The Go test-only recorder. It is deleted at cut-over.
- Code that phase 1 finds to be dead. Each item is listed here before it is skipped.

## Changes

- 2026-12-03: the Markdown frontend uses `comrak`; its HTML differences are a named list
  (accepted by the owner). The owner accepted the BSD-3-Clause, BSD-2-Clause and
  Unicode-DFS-2016 licences and the Rust result for the translucent canvas. Rule "fused multiply-add" for a line break decided by an FMA.

- 2026-12-01: the owner selected a Rust XML crate for SVG; a malformed document can be
  rejected.
- 2026-12-01: the owner accepted slight variation in rendering where it gives performance.
- 2026-12-01: the owner delegated three decisions ("use best judgement, more tolerance is fine"):
  the Type 1 `div` glyphs (Rust result), damaged font programs (exception), JPEG samples (±2).
- 2026-12-01: the owner accepted a separate tolerance for glyph outlines (0.5 font unit).
- 2026-12-01: the owner accepted the Rust result for a fourth Go defect (empty `/Bounds`).
- 2026-12-01: the owner accepted the parity units, the 1 % raster limit and the 0.05 px glyph
  tolerance. The status is no longer a draft.
- 2026-12-01: the owner accepted the Rust result for three Go defects (see "Accepted Go defects").
- 2026-12-01: added the library-function unit (filters).
- 2026-12-01: first draft. Rasterizer selected by benchmark: `vello_cpu`, single-threaded for each
  page.
