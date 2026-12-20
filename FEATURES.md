# Features

Everything that has shipped. Every feature that lands gets a bullet here in the same PR — each one a
pointer, with the design and rationale left to the commit and PR history.

What is *not* done yet, and the known approximations, live in the per-subsystem docs:
[docs/PDF.md](docs/PDF.md), [docs/DOCX.md](docs/DOCX.md),
[docs/CSS-LAYOUT.md](docs/CSS-LAYOUT.md), and [docs/SVG.md](docs/SVG.md).

omnidoc is a Rust workspace. The library facade is the crate `omnidoc` (`crates/omnidoc`), and
the command is the binary `omnidoc` (`crates/omnidoc-cli`). The project was first written in Go.
The Rust port has the Go behaviour, with the differences that
[docs/port/PORTING.md](docs/port/PORTING.md) records. A crate path in this file is the Rust
crate that holds the feature now. The port was checked against the Go results with differential
tests; those tests and their recordings were removed at the cut-over, so a test or golden that
this file names from the Go era is history, not a current test. The `testdata/` corpus (the
external documents, the resvg fixtures and the goldens) is not in the repository now, so a
`testdata/` path in this file is also history.

**PDF pipeline** (`crates/pdf`, `crates/content`, `crates/raster`):

- **Parsing**: classic xref tables, xref streams (`/Type /XRef`), and object streams (`/ObjStm`).
  A broken `startxref` falls back to an object-scan rebuild.
- **Bounded against hostile input** (`crates/pdf`): object nesting is capped at 256
  (`MAX_OBJECT_DEPTH`; both `parse_array` and `parse_dict_or_stream`, which recurse through each other); the page-tree walk
  marks visited object numbers, so a node whose `Kids` point back at an earlier node cannot fan out
  — that is exponential *below* the depth cap, and produced 67 million pages from a 1.7 KB file;
  an object stream's `/N` is checked against what its data can hold before sizing a slice, and a
  stream whose `/N` refers back into itself is refused rather than recursing through `Document`;
  a stream `/Length` is bounds-checked without integer overflow; and a decoded stream is capped at
  `omnidoc_filter::MAX_DECODED_SIZE` (512 MB) *during* decompression, so a flate bomb never allocates its
  output. These matter beyond fidelity: a stack overflow and an out-of-memory abort the process,
  and `catch_unwind` cannot catch them, so the per-page panic guard depends on
  them. Every one was found by fuzzing, not by reading the code.
- **Fuzz targets** (`fuzz/`, its own Cargo workspace): 25 cargo-fuzz targets, one for each parser that a
  host runs on untrusted files (`Document::open_bytes_as` for each input format, format detection with each
  writer, the DOCX, XLSX, XLS and HTML reader crates, and the DOCX `Editor` and XLSX `apply_workbook` edit
  paths), with seeds from `testdata/` (`fuzz/seed.sh`) and
  dictionaries. The CI job `fuzz` builds them and replays the seeds. See [docs/TESTING.md](docs/TESTING.md).
- **Every raster allocation is bounded** (`MAX_PIXELS` in `crates/raster`, 2^27 px): the page canvas and every image
  decoded onto it both take their dimensions from the file, so both are capped. The page path
  compares in `f64` (which cannot wrap); the image path compares by **division**, so a large
  `/Width` × `/Height` product cannot overflow past the check. An image above the cap is an
  error before allocation. A refused image
  is logged and skipped; the rest of the page still renders.
- **A blank page and an unreadable one are different values** (`Page::content_bytes`): a page with no
  `/Contents` (or an empty array) is a blank page — no bytes, no error, which is legal and common.
  A `/Contents` that is *present but does not resolve to a stream* is an error, so a broken PDF
  does not convert to a zero-byte file with no error and no
  diagnostic. Structure-extraction failures reach the log function of the open options
  (`OpenOptions::logf`) too.
- **Encryption** (`crates/pdf/src/crypt.rs`): Standard Security Handler with an empty user password, over
  RC4 (V1/V2), AES-128 (V4/AESV2), and AES-256 (V5/R6/AESV3). A doc with a real password returns
  `Error::NeedsPassword`; an unsupported handler returns `Error::Encrypted`.
- **Filters** (`crates/filter`): Flate, LZW, ASCIIHex, ASCII85, and RunLength, all with PNG/TIFF predictors, plus
  CCITTFax (Group 4 / Group 3 1D+2D) and DCTDecode (JPEG, through `zune-jpeg`). JBIG2 runs through the `hayro-jbig2`
  decoder, in the image path of `crates/raster` (`decode_image_xobject`), with a work budget of 64
  units (about one decoded pixel each) for each pixel of the image, at least 2^26, plus an
  allowance for the decoder's checks at each row and segment, and a memory limit of four page
  bitmaps plus 32 MiB (for the page, and again for its `/JBIG2Globals`); over either the image
  fails to decode with a warning. The 32 MiB is the default of
  `OpenOptions::jbig2_dictionary_bytes` (the fuzz targets set 16 MiB). JPX/JPEG2000 is pending: the image path gives an "unsupported
  image filter" error for it.
- **Content interpreter** (`crates/content`): path construction and painting, graphics state,
  device color, Separation/DeviceN spot color through the tint-transform `/Function`, clipping, the
  text operators including text render modes, and `Do` XObjects.
- **Fills**: nonzero and even-odd winding, rasterized by `vello_cpu` (`RasterDevice` in `crates/raster`).
- **Strokes** (`crates/raster`, on `vello_cpu`): joins (miter/round/bevel, with limit), caps, dashes.
  A miter over the limit is a bevel, and a negative dash offset starts in the gap, as the
  specification says (the Go port drew the miter tip and started with a dash).
- **Form XObjects**: recursion with `/Matrix`, scoped `/Resources`, a depth guard, and the mandatory
  `/BBox` clip.
- **Fonts** (`crates/font`, on `skrifa`): embedded TrueType (FontFile2), CFF/Type1C
  (FontFile3), classic Type1 (FontFile, eexec), Type0/CIDFont (Identity-H/V), and symbolic subset
  TrueType. An embedded sfnt with no `cmap` table (PDF does not require one for CIDFontType2) loads
  with an empty `cmap` added, so glyphs come from `/CIDToGIDMap`, glyph names, or raw codes; web
  fonts without a `cmap` are still rejected, as browsers do. A CIDFontType0 with a CID-keyed CFF
  program (bare, or the `CFF ` table of an OpenType file) and no `/CIDToGIDMap` finds the glyph of
  a CID through the CFF charset (ISO 32000-1, 9.7.4.2); a name-keyed CFF takes the CID as the
  glyph id. **A malformed font program cannot take the process down**:
  the font parse (`crates/font`, on `skrifa`) checks the bounds of its tables, and a malformed
  program is a load failure, not a panic. It
  matters because a font program is untrusted document input, embedded in a PDF or fetched as a web
  font, and the parse runs during the open, before the per-page panic guard; a caller falls back
  to a substitute face, which is what an unreadable font should do anyway. Non-embedded base-14 faces come from bundled substitutes (`crates/font/src/standard.rs`: TeX Gyre
  Heros/Termes, Inconsolata) in **regular/bold/italic/bold-italic** variants, chosen from the
  `/BaseFont` name plus descriptor `/Flags` in PDF, or from the computed `Style` in reflow.
  **Installed system fonts are the DEFAULT** source for non-embedded fonts. An `OsFontProvider`
  (`crates/layout-font`) resolves them via `fontdb`, which scans the OS font dirs including
  macOS `.ttc` collections, and falls through to the bundled substitutes. Hermetic **bundled-only**
  mode is an opt-out: `--bundled-fonts` on the CLI, or `RasterOptions::bundled_fonts`,
  `SvgOptions::bundled_fonts`, `OpenOptions::bundled_fonts()` and `ConvertOptions::bundled_fonts`
  in the library. `PdfOptions` has no bundled-fonts option: the layout is made when the document
  opens, so the open options choose the fonts. The golden tests pin it. An
  explicit `RasterOptions::font_provider` (or reflow `OpenOptions::system_font_provider`) still overrides both.
  Those seams are typed with the **public traits `omnidoc_font::Provider` and
  `omnidoc_layout_font::SystemFontProvider`** (`load_styled(family, bold, italic)` and
  `load_local(name)`), so an
  application can implement them, and **`omnidoc_layout_font::DiskFontProvider { dir }`** is the ready-made
  implementation over a directory of font files. A document opened from a file finds the fonts
  in its directory first, then the installed fonts (`ChainFontProvider`); with bundled fonts, it
  finds the fonts in its directory only. (The Go opener used the directory fonts in place of the
  installed fonts, so a file never found an installed family; the port does not copy that
  defect.) `SvgOptions::font_provider` takes the same type as `RasterOptions::font_provider`.
  Each system match is **verified against the face's own `name` table** (`Face::family_name`) and
  rejected when that names a different family, with a log line. A declared name may extend the request with style words — `Barlow Condensed SemiBold`
  satisfies `Barlow Condensed` — but a merely-shared prefix does not (`Times New Roman` ≠ `Times`).
  A face that declares no readable family is accepted rather than rejected. `fontdb` reads the
  family names of all the installed faces, so a request for a family that no face has is a miss,
  not some other installed font. `@font-face` with `url()` stays the reliable route for a family
  that the host does not have.
- **Font-family terminal fallback** (`crates/layout-font/src/cache.rs`): when **no** candidate in a
  `font-family` list resolves, the engine degrades to the bundled serif and logs once per
  (list, style). Previously it resolved to nothing and the caller skipped the run, which rendered a
  page whose every family was unavailable as an empty box. The fallback is style-aware — bold and
  italic select the matching bundled face. A list ending in a generic keyword is unaffected;
  showcase §29.
- **Transparency**: ExtGState alpha `/ca`/`/CA`, plus all PDF blend modes, separable and
  non-separable, via `/BM` (`BlendMode` in `crates/render/src/blend.rs`).
- **Shadings** (`crates/raster/src/shading.rs`, `omnidoc_render::Shader`): axial, radial and function-based
  shadings via `sh`; shading patterns (PatternType 2) via `scn`; and mesh shadings (Types 4–7,
  `mesh.rs`), where Coons and tensor patches are tessellated with a bilinear-corner
  approximation. Tiling patterns (PatternType 1) are pending. Axial and radial shadings are a 1-D
  function of the parametric value, so their colours are memoized in a 4096-entry table over the
  `/Domain` on first paint: the `/Function` runs once per table entry rather than once per pixel.
  The table quantizes the parameter, bounded by test to at most 1/255 on any channel — inside the
  golden suites' own tolerance.
- **Images** (`crates/raster/src/image.rs`): DeviceGray/RGB/CMYK/Indexed/ICCBased at 1–16 bpc,
  baseline JPEG, `/SMask` alpha, `/ImageMask` stencils, `/Decode` arrays on both the raw and DCT
  paths, and inline images (`BI`/`ID`/`EI`). The JPEG chroma is interpolated. An `/Alternate`
  chain of an ICCBased space stops at 16 levels.
- **Page geometry**: `/Rotate` (0/90/180/270), MediaBox/CropBox.
- **Concurrency**: `Document::rasterize_pages` runs on `RasterOptions::workers` threads (the
  number of processors if 0) and gives the results in input order. A per-page panic guard
  (`catch_unwind`) stops one bad page from killing a batch; a page that panics gives the
  background only. Crafted-PDF panic sites are guarded directly.

**Reflow engine (HTML + DOCX)** — shared CSS layout engine (`crates/layout-css`), covered by
`html-*` / `docx-*` / `htmldoc-*` goldens, WPT-style reftests, and per-algorithm unit suites. Each
bullet's design rationale is in its PR:

- **CSS parse + cascade** (`crates/css`): dependency-free tokenizer and parser, selector matching with
  specificity, the full cascade (specificity, source order, inheritance, `!important`, inline
  `style`, origins), and shorthand expansion.
- **Custom properties + `var()`** (CSS Variables 1; `crates/css/src/customprop.rs`, `varsubst.rs`):
  `--*` properties cascade by the normal rules and INHERIT. They are stored as raw token streams,
  the same treatment `filter` already gets, and substituted at computed-value time. Substitution
  runs between the cascade and value parsing, so `var()` works in every property, shorthands
  included: `border: var(--rule)` expands normally once substituted. Fallbacks (`var(--x, blue)`),
  nested fallbacks, recursive substitution (`--a: var(--b)`), and the case-sensitivity rule that
  keeps `--Foo` and `--foo` distinct all work. Cycles are detected exactly, via an active-reference
  set rather than a depth guess; a depth cap bounds non-cyclic exponential fan-out. An unresolvable
  reference is **invalid at computed-value time**, not a dropped declaration: per spec the property
  falls back to its inherited-or-initial value as though `unset` were specified, rather than leaving
  an earlier declaration showing. This is the one case where the engine must NOT treat a bad value
  as "keep the previous one". `:root` landed here too (`crates/css/src/selector.rs`), since that is where a
  palette normally gets declared.
- **HTML frontend — box generation** (`crates/html` on `html5ever`, `crates/layout-css` `build.rs`/`boxtree.rs`): owned DOM, UA stylesheet,
  anonymous-box fixups, whitespace collapsing, and `display:none` pruning. `<link>` resolves through
  `omnidoc_resource::ResourceLoader`.
- **Block + inline normal flow** (`crates/inline`, `crates/layout-css` `engine.rs`+`inline_layout.rs`,
  `crates/layout-paint`, `Document::open_html_file`/`open_html_bytes`): the box model — width/`auto`/%, `box-sizing`,
  min/max, margins including vertical collapsing, padding, borders, backgrounds — plus the IFC
  (shaping and breaking, `text-align`, `line-height`) and the fragment tree. **Horizontal `auto`
  margins** resolve per CSS 2.1 §10.3.3 (`resolve_auto_margins_x`), so `margin: 0 auto` centres a
  fixed-width block: two auto margins split the leftover evenly, one absorbs all of it and pushes
  the box to the opposite edge, and the leftover is measured from the BORDER box. An over-wide box
  clamps to a zero margin and overflows right rather than being dragged off the left edge. Vertical
  auto margins stay 0 in normal flow (§10.6.3); flex and grid resolve their own. Showcase §44.
  **Margin collapsing
  degrades honestly:** collapsing is pairwise between adjacent siblings and through parent/first-
  and last-child, but an EMPTY block's own top and bottom margins do not collapse THROUGH it
  (CSS 2.1 §8.3.1), so an empty `<div style="margin:40px 0">` between two paragraphs opens a gap up
  to twice a browser's. That now logs once per layout rather than diverging silently.
- **Replaced content + images** (`crates/layout-css/src/images.rs`+`replaced.rs`): the size of an
  `<img>` comes from the header of its file, with no decode of the pixels. The CSS replaced-sizing
  uses that size, and the pixels decode on the first paint through `png`, `zune-jpeg` and `gif`
  for PNG/JPEG/GIF, `crates/heif` for HEIC, and `image-webp` for WebP. The image paints via
  `Device::draw_image`, honoring `object-fit`/`object-position`. A header that gives more than
  2^27 pixels (the cap of the raster) is an error: the image lays out as an image that failed to
  load, and the decode refuses the same sizes. **Degrades:** a file with a valid header and bad
  pixel data lays out at the size of its header, and its box paints no image; the failed decode
  logs a warning at the first paint, not at the layout.
  A decode error has the text of the former Go decoders for the container checks
  (`crates/layout-css/src/decode_errors.rs`).
- **Floats + clear** (`crates/layout-css/src/floats.rs`): a per-BFC float context, narrowing and wrapping,
  `clear`, and a paint layer of its own.
- **Positioning** (`crates/layout-css`): relative, as a paint-time offset;
  absolute/fixed, out-of-flow and resolved in two passes against the containing block; and stacking
  contexts. **Degrades honestly:** `position: relative` on a NON-REPLACED INLINE box moves nothing —
  an inline generates no fragment, so there is nothing to carry the offset — and a non-zero offset
  now logs once per layout instead of vanishing silently. A zero/absent offset stays quiet, since
  that is the establish-a-containing-block idiom and it works. Block-level relative is exact.
- **Overflow clipping** (`crates/css` `overflow`, the `Item::ClipPush`/`Item::ClipPop` items of `crates/layout`): clipping to the padding
  box, BFC establishment, and deferred float interactions. All four clip keywords are honored —
  `hidden`/`scroll`/`auto`/**`clip`**, where `clip` differs only in forbidding programmatic
  scrolling and allowing `overflow-clip-margin`, neither of which exists in the single-tall-page
  model. So are **`overflow-x`/`overflow-y`** and the **two-value shorthand**: they fold onto the
  one clip flag this engine models, with the *clipping* keyword winning when the axes disagree. That
  deliberately over-clips `visible hidden`, because dropping the clip is the worse error.
  Showcase §31.
- **`max-height`/`min-height` on auto-height blocks** (`crates/layout-css/src/geom.rs` `clamp_auto_height`):
  `max-height` previously applied only on the fixed-height path, so `max-height` *without* `height`
  never bounded anything and a clip built from that height clipped nothing. It now clamps the auto
  height after float enclosure and before the clip rect, so box, clip, and parent advance agree.
  `min-height` applies after `max-height` per CSS 10.7. Anonymous boxes are exempt: they copy the
  parent's computed style for inherited text properties but have no properties of their own
  (CSS 9.2.1.1), and clamping them truncated boxes the author never sized.
- **Full z-index stacking** (`crates/layout-css/src/fragment.rs`): the Appendix E bands — negative-z behind
  in-flow, then auto/0 in doc order, then positive — plus relative clip-escape (sub-project 6b).
- **CSS 2.1 §17 tables** (`crates/layout-css` `table.rs`+`fixup.rs`):
  anonymous-table fixup, the grid model, fixed and auto column-width solving, colspan/rowspan,
  `vertical-align`, captions, `<col>`/`<colgroup>`, and both `border-collapse` models.
- **Bounded span and track counts** (`crates/layout-css` `build.rs`+`table.rs`, `crates/css/src/grid.rs`):
  the table grid and the grid occupancy map both materialize one entry per covered slot, so a count
  named in markup is an allocation, not a description. `colspan`/`<col span>` clamp to 1000 and
  `rowspan` to 65534 (HTML's own ceilings), a `rowspan` is additionally clipped to the rows the
  document actually has, and an explicit track list, grid line number, or `span` count is bounded at
  100,000 tracks. Without these a `<td colspan="900000000">` or `repeat(200000000, 1px)` did not
  render slowly — it did not return. Clamping rather than rejecting matches HTML: an over-large span
  means "span everything", and the grid-extent pass trims it to the real count anyway.
- **Web fonts** (`crates/css/src/fontface.rs`, `crates/font` `face.rs`/`woff.rs`,
  `crates/layout-font`): `@font-face` capture, WOFF1/WOFF2 decode including the glyf/loca transform,
  `local()` through `DiskFontProvider`, and
  family-fallback-list resolution.
  **Degrades honestly:** two `@font-face` descriptors are recognized but not implemented —
  `unicode-range` (so a family split across subsetted faces uses the WHOLE face for every rune) and
  `font-display` (no async loading exists in synchronous layout). Both are now reported through
  `Stylesheet::unsupported` and logged once by a caller that has a logger, not dropped
  with no record. The face itself still loads either way — unlike a
  dropped SELECTOR, a dropped descriptor does not disable its rule, and the diagnostic says so.
- **Flexbox** (`crates/layout-css` `flex.rs`+`fixup.rs`): axis-abstracted layout, §9.7
  flexible-length resolution, `justify-content`/`align-items`/`align-self`, `inline-flex`, and
  **multi-line wrapping**. Wrapping covers `flex-wrap: wrap`/`wrap-reverse`, §9.3 line collection,
  `align-content` — including the flex `stretch` initial, which differs from the shared grid default
  — the cross-axis gap between lines, and the `flex-flow` shorthand. justify-content and baseline
  groups resolve per LINE; the §9.4 step-8 cross clamp is gated to single-line containers.
  wrap-reverse XORs with the RTL cross flip. Wrapped rows paginate between lines for free, since
  the page split of a flex or grid container is geometry-driven.
- **CSS Grid** (explicit grid; `crates/layout-css` `grid.rs`+`fixup.rs`): §11 track-sizing and §8 placement (spans, named areas, sparse and dense
  auto-placement), item and content-distribution alignment, `inline-grid`, and a cross-cutting
  baseline backport covering grid, flex, and table cells.
- **`Document::open_url` + HTTP loader** (`crates/resource/src/http.rs`, `HttpLoader`, on `ureq` with `rustls`): fetches HTML over HTTP(S) and resolves
  relative refs, handles `data:` URIs, and does URL-userinfo Basic auth, redacted from logs
  (`redact`). The loader follows at most 10 redirects itself, and sends the `Authorization`
  header of a redirect only to the same scheme, host and port. A proxy comes from
  `HTTP_PROXY`/`HTTPS_PROXY`/`NO_PROXY` (`crates/resource/src/proxy.rs`) and must be an HTTP
  proxy. Each request has a time limit of 30 s. The TLS roots are the Mozilla roots
  (`webpki-roots`), not the roots of the operating system. `Document::open`, `open_as` and
  `convert_file` call `open_url` for an http(s) path.
- **Pagination** (`crates/layout-css` `paginate.rs`+`split.rs`, `OpenOptions::page_size`): fixed-height page fragmentation,
  the break cascade, between-block and forced breaks, and per-page distribution of
  relative/abs/fixed/float boxes and the html/body border.
- **Per-page bottom-anchored `position: fixed`** (`crates/layout-css/src/paginate.rs`): a `bottom`-anchored
  fixed box sits at the bottom of every page, not below every page (where a resolve against the
  full single-tall document height puts it). Top-anchored boxes are
  untouched, since their Y is already the page-local offset, and a percentage `bottom` is declined
  rather than mis-shifted.
- **Repeated `<thead>` on continuation pages** (`crates/layout-css` `split.rs`, `table.rs`): a table
  split across pages repeats its header group on every page it spans, wherever the table starts on
  the page, so a long table keeps its column headings. `<tfoot>` is drawn once, at the end of the
  table. Grid construction flattens the head/body/footer distinction away, so the header's bottom
  Y is recorded on the table fragment as `header_bottom` and the cells above it are deep-cloned onto
  each tail. The tail's own `header_bottom` is then re-anchored to its copy, so a table spanning three
  or more pages keeps repeating. A top `<caption>` stays with the table's first part and is not
  repeated. The copy of the header goes above the split line, and the top of the tail moves up by
  the height of the header: the rows of the tail and the content after the table do not move, so
  a split costs the rows of its page, not the rest of the document. The page of the tail starts
  at the top of the copy, so the rows land where they would if they moved down. A float or a
  positioned box takes its page from the split line, not from the top of the copy, so a box just
  above the split stays on its page. A `border-collapse: collapse` table
  keeps its grid lines on every page: the strips are divided at the split (a row rule on the
  split line closes the head and opens the tail; a column rule through a row split mid-cell is
  clipped to each side), and the header's rules repeat with the header.
- **Mid-cell table splitting** (`crates/layout-css/src/split.rs`): a table row taller than the page —
  including a single-row table — splits THROUGH its cells rather than overflowing and being clipped.
  A cell's content is an ordinary fragment spine, so the recursive splitter handles it with no
  relayout. Cells fragment independently: one that cannot break rides the tail whole while its
  row-mates split. Breaking between whole rows is still preferred when a row boundary is available.
- **Mid-block forced breaks** (`crates/layout-css` `split.rs` `split_at_forced_break`, `paginate.rs`): a `break-before` or
  `break-after` on a nested block sitting at neither its ancestor's leading nor trailing edge
  splits that ancestor at the break position; it is not dropped. It uses the
  recursive splitter, and the split Y comes from the author's break rather than the page boundary,
  so it applies even when the page is not full.
- **Recursive spine splitting** (`crates/layout-css/src/split.rs`): a child straddling a page boundary
  is itself split rather than riding the tail whole, so a `section > div > p` spine breaks at a line
  boundary inside the paragraph instead of leaving the head page blank below the last whole child.
  The page bottom is in absolute page space and the fragment
  tree shares one coordinate system, so the split is valid at any depth. `break-inside: avoid` stops
  the recursion.
- **Page-split correctness** (`crates/layout-css/src/split.rs`): a split routes out-of-flow
  children — floats and positioned boxes — to the fragment whose band contains them, and does not
  drop them from both. The per-page shift of one part does not move the background image,
  the clip chain or the collapsed borders of the other part. It also clamps a clipping
  fragment's `clip_rect` to its own extent. All of it hangs off the single `split_any_block_for_page`
  dispatch point.
- **CSS Paged Media** (`crates/css/src/page.rs`, `crates/layout-css` `paginate.rs`+`marginbox.rs`,
  `OpenOptions::default_paged`): `@page` size, margins, named and pseudo
  pages, and the 16 margin boxes; `break-inside`; widows and orphans via mid-block line
  fragmentation; running headers and footers with page counters; `@page marks`/`bleed`;
  `string-set`/`string()`; `position: running()`/`content: element()`; and named-page multi-width
  reflow. Margin boxes inherit font family, size, weight, style and color from the root element;
  their own declarations override. `@page`-level font declarations are not applied. The html/body
  wrapper's border and background are one box sliced across pages on both the single-geometry and
  the named-page paths: the top edge (with the wrapper's top padding) on the first page only, the
  bottom edge on the last page only, and on every other page the box runs to the content bottom.
- **`white-space`** (`crates/css` + `crates/inline`): normal/nowrap/pre/pre-wrap/pre-line, plus tab
  stops.
- **`overflow-wrap` / `word-break` — mid-word line breaking** (`crates/css`,
  `crates/inline` `breaking.rs` + `grapheme.rs`): `overflow-wrap: normal | break-word |
  anywhere`, plus the legacy `word-wrap` alias that sets the same property, and `word-break:
  normal | break-all | keep-all`. Both inherit. `break-word` and `anywhere` break inside a word only
  as a LAST RESORT — a word that fits on a line of its own is moved down whole — while
  `break-all` is eager and chops at the line edge regardless. `keep-all` suppresses mid-word
  breaking. `anywhere` and `break-all` additionally shrink intrinsic **min-content** width (CSS
  Text 3 §5.5) while `break-word` deliberately does not, and that is the only difference between
  `break-word` and `anywhere`. Every break lands on a **grapheme-cluster boundary**: full UAX #29
  extended clusters (GB3–GB13, including emoji ZWJ sequences and regional-indicator flag pairs),
  read from the UCD tables in `crates/inline/src/tables.rs`, so no combining mark,
  jamo, or emoji is ever split. `white-space: nowrap` outranks all of it. Untouched callers — DOCX,
  SVG text, any page not setting these — keep the whitespace-only breaking path byte-identical.
- **`letter-spacing` / `word-spacing` on the CSS text path** (`crates/css`,
  `crates/inline/src/shape.rs`, `crates/layout-css/src/inline_layout.rs`): `letter-spacing: normal | <length>` and
  `word-spacing: normal | <length>`, both inherited, both taking NEGATIVE lengths that tighten,
  in `px`/`pt`/`em`. `letter-spacing` is added after **every** typographic character unit including
  the last one on a line. That matches Chrome, Firefox and Safari rather than CSS Text 3's literal
  "between" wording, so a right-aligned tracked line correctly stops one tracking-width short of the
  edge. `word-spacing` is added only at word separators, U+0020 and U+00A0, per CSS Text 3 §8.2;
  U+00A0 takes the spacing without becoming a break opportunity. `normal` is modeled as the zero
  length, since the spec's only distinction is latitude this engine's justifier never takes, so it
  correctly RESETS an inherited value. Both resolve against the run's own font size and fold into
  `Glyph::advance` at shaping time, so **line breaking, min/max-content sizing, tab stops, and
  justification all compose with no change to any of them**: a justified line still lands flush
  because word-spacing widens the gaps before the slack is computed. Per-glyph advances are floored
  at zero, so a large negative tracking overlaps glyphs the way browsers do rather than producing
  negative advances the greedy breaker cannot represent. Bidi control marks stay zero-width.
  Untouched callers — DOCX, PDF, any page not setting these — are byte-identical.
  Two limits are recorded rather than implied. Tracking is applied to cursive scripts, where CSS
  Text 3 says it should be suppressed for joined runs, because the join data of the shaper (`harfrust`) is not surfaced
  through this engine's complex-shaping result. And these properties still do **not** inherit into
  an inline `<svg>` — nothing does, because inline SVG is replaced content re-parsed in isolation
  (see `docs/SVG.md`).
- **List markers + CSS counters** (`crates/css/src/counter.rs`, `crates/layout-css/src/counters.rs`,
  `crates/font/src/bullet.rs`): `list-style-*`, `counter-reset`/`-increment`/`-set`, `content: counter()`,
  and synthetic bullet outlines.
- **`background-image`** (`crates/css/src/background.rs`, `crates/layout-css/src/background.rs` + paint):
  `url(..)` with `-repeat`/`-position`/`-size`/`-origin`/`-clip`.
- **The `background` shorthand validates before it commits** (`parse_background_shorthand` in
  `crates/css/src/apply.rs`): every component must classify, and if any one does not, the WHOLE
  declaration is discarded with no longhand touched. That is CSS 2.1 §4.2 and CSS Syntax 3, which
  treat an invalid declaration as never having entered the cascade. It is also what makes the
  standard fallback idiom work: `background: red` followed by `background: linear-gradient(…)`
  leaves red standing on an engine that cannot parse the gradient. An expander that reset first and
  tolerated unknown components would turn every such fallback transparent. Verified against
  Blink and Gecko, including the case where a bad component sits beside a good one
  (`notacolour url(x.png)` applies neither).
- **CSS gradients as a background image** (`crates/css/src/gradient.rs`, `crates/layout`,
  `crates/layout-paint/src/background.rs`): `linear-gradient()`, `radial-gradient()` and both
  `repeating-*` forms. Linear takes an `<angle>` in any CSS unit (`deg`/`grad`/`rad`/`turn`),
  `to <side>`, or `to <corner>`. The corner case computes the spec's aspect-dependent
  gradient line, perpendicular to the box's other diagonal, and **not** 45°, which is only
  right on a square. Radial crosses `circle`/`ellipse` with
  `closest-side`/`closest-corner`/`farthest-side`/`farthest-corner`, and also takes explicit
  `<length-percentage>` radii and `at <position>`. Colour stops take positions in `%` or
  lengths, with the full CSS normalization: omitted endpoints default to 0%/100%, an
  unpositioned run is spread evenly between its bracketing stops, and a decreasing position
  is corrected UP to the running maximum. That last is a forward clamp producing a hard break
  — never a sort, which would reorder the author's colours. Two stops at one position give a
  hard colour break. Interpolation is in **premultiplied alpha**, matching browsers: fading to
  `transparent` stays in its own hue instead of showing the grey/black band a straight-RGBA
  ramp produces.
  Gradients paint through the **same shading seam SVG paint servers use**
  (`omnidoc_raster` `Shading::new_axial`/`new_radial` → `Device::fill_shading`), so they are
  evaluated per device pixel rather than baked to a bitmap, and the PDF writer emits a native
  `/Shading` dictionary for them. A gradient has no intrinsic size, so it takes the
  background-origin box's. That is what makes `background-size`/`-position`/`-repeat`/`-origin`/
  `-clip` all apply to it through the unchanged geometry path: its geometry resolves in
  TILE space, so a resized gradient really is resized.
  **Degrades honestly:** a colour hint — a bare `<length-percentage>` between two stops —
  needs a non-linear ramp the shared seam cannot express, so it is REJECTED at parse time, as
  are `conic-gradient()`, a unitless angle, and a one-stop list. The declaration is dropped,
  so the background colour still paints rather than a subtly wrong ramp appearing. An ending
  shape with a zero radius, such as `closest-side` centred on a box corner, establishes no
  geometry: nothing paints, the background colour remains, and the skip is logged one time.
- **CSS Color 4 colour values — ONE grammar for the whole engine** (`crates/css/src/color.rs`; `crates/svg`
  delegates to it): the full named-colour table in `color.rs` (the CSS keywords,
  `rebeccapurple` and `transparent` included); all four hex forms (`#rgb`/`#rgba`/`#rrggbb`/`#rrggbbaa`); and
  `rgb()`/`rgba()`/`hsl()`/`hsla()` in both the legacy comma syntax and the modern space syntax with
  `/` alpha, taking integer or percentage channels. Alpha is LIVE end to end: parsing yields a
  `Rgba8` that the painter hands to the device unchanged and the rasteriser composites. A pixel
  check confirmed it — `background:rgba(0,0,0,0.9)` on an 80×80 box paints all 6400 pixels.
  The grammar is in `crates/css` because `crates/svg` already depends
  on it. A malformed value gives `None` (`parse_color_value`), so
  the declaration drops and the prior value stands — through the `background` shorthand as well as
  through the longhands (`background-color`, `color`, `border-*-color`).
- **`border-radius`** (`crates/css/src/radius.rs`, `crates/layout/src/radii.rs`,
  `used_radii` in `crates/layout-css/src/geom.rs` + paint): CSS Backgrounds 3 §5 in full — the shorthand
  taking 1–4 values in CORNER order (diagonal pairing, not `expand_box`'s clockwise side rule), the
  `/` form for elliptical corners, all four longhands, and percentages. A corner's two semi-axes
  resolve against DIFFERENT bases, the horizontal one against the border box's width and the
  vertical one against its height, which is why radii stay unresolved `Length` pairs until layout.
  The §5.1 overlap correction scales all eight components by one shared factor `f = min` over sides,
  so `border-radius:100px` on an 80×80 box yields a true circle rather than four separately-clamped
  arcs. Backgrounds fill the rounded path directly, so the backend antialiases the arcs itself;
  background IMAGES are bracketed by a rounded clip, since `Device::draw_image` has no shape parameter.
  Borders paint as one even-odd RING, the outer rounded rect minus the inner, where the inner radius
  is the outer minus the border width floored at zero. A uniformly-thick rounded border is NOT the
  outer path stroked, and a border thicker than its radius correctly squares the inner corner while
  the outside stays round. PDF keeps real curves: `crates/pdfwrite` emits the same Béziers as `c` operators
  natively, for both the fill and the `W n` clip. DOCX is unaffected, as that writer builds a
  document model rather than painting and has no rounded-box primitive to target.
  **Degradations, logged by the layout engine and covered by tests:** a rounded border is filled in
  ONE colour as SOLID, so per-side border colours and the non-solid styles (dashed/dotted/double/
  ridge/groove/inset/outset) are approximated on a rounded box. Square-cornered boxes still paint
  four fully-styled strips and are byte-identical.

- **`box-shadow`, outer and `inset`** (CSS Backgrounds 3 §6 — `crates/css/src/boxshadow.rs`,
  `crates/layout-css`, `crates/layout-paint/src/shadow.rs`). The parser takes the full grammar,
  `&&` combinator included: `inset`, the 2–4 lengths and the colour may appear in **any order**, so
  `inset red 2px 2px` and `2px 2px inset red` name the same shadow. Comma-separated **lists** paint
  in the spec's order, so the **first shadow is on top**. Error handling is the engine's usual — one
  malformed entry kills the whole declaration. A negative *blur* is an error; a negative *spread* is
  legal and shrinks the shadow. An omitted colour, and the `currentColor` keyword, resolve to the
  element's own `color` at layout time, where the cascade is still reachable.
  **`inset` is a genuinely different rendering, not a sign flip.** An outer shadow fills the region
  OUTSIDE the border box, so a transparent box shows a ring rather than a filled blob. An inset one
  fills whatever part of the PADDING box its own shape does not cover and can never escape that box,
  however far you offset it; its spread sign inverts too, because shrinking the lit interior thickens
  the band. The two also occupy **different slots of the paint order** — outer behind the background,
  inset over both backgrounds but under the border — so a list carrying both shows both.
  The blur is `sigma = radius/2`, per the spec's "the shadow's edge transitions over a distance
  equal to the blur radius, centred on the edge". It runs through **the `feGaussianBlur` of
  `crates/svg-filter`**: the repo keeps exactly one blur implementation, shared by SVG filters, the CSS
  `filter` shorthand and this. A shadow's silhouette is one uniform colour, so it takes that
  blur's **alpha-only entry point** (`blur_alpha`) — the same three box passes over a coverage
  plane instead of four RGBA channels, with no RGBA-to-float conversions. A test asserts the two agree channel-for-channel.
  Square corners only: the shadow shape is a rectangle, and `border-radius` does not change it.
- **A `box-shadow` with no blur stays fully vector, including in PDF.** It is a plain even-odd fill
  of the box's shape, so the common patterns — a hard offset, a spread ring, an `inset` colour
  spine — cost no rasterization anywhere. A **blurred** shadow needs an offscreen raster surface via
  `Device::render_offscreen`, and the PDF writer (`PageDevice` in `crates/pdfwrite`) returns `None` from that by design: PDF has
  no blur operator, and a blur has no vector representation. There — and whenever the surface would
  be degenerate, off-canvas, or over the per-shadow pixel cap — the shadow **degrades to the same
  shape with a HARD edge**, at the same place and size. That follows the "a visible approximation
  beats a blank" rule the CSS `filter` path already uses, and is deliberately NOT a rasterization of
  the page. **That degradation is SILENT**: the shadow paint (`crates/layout-paint/src/shadow.rs`)
  writes no log line for it. **DOCX output carries no shadow at all.**
  The DOCX writer (`crates/omnidoc/src/write/docx.rs`) reads the box tree directly rather than the painted item list, so
  it never sees a shadow item, and it has no `box-shadow` analogue to map one onto.
- **Sub-region rasterization is not ported.** The Go `Document.RasterizePageRegion` (a rect of a
  page in page-absolute device pixels) is not in the Rust API (owner decision; see "Region
  rendering" in [docs/port/PORTING.md](docs/port/PORTING.md)). Rasterize the full page with
  `Document::rasterize_page`.
- **Link pseudo-classes + `text-decoration: underline`** (`crates/css/src/selector.rs`, `crates/html/src/ua.css`):
  `:link`/`:visited` plus general pseudo-class parsing.
- **Inline emphasis UA defaults** (`crates/html/src/ua.css`): `strong`/`b` bold, `em`/`i`/`cite`/`var`/`dfn`
  italic, `u`/`ins` underlined. Each resolves to the same computed style as its CSS equivalent, and
  they nest without flattening. These tags used to be structurally present — they even survived
  conversion to Markdown — yet looked identical to plain text in every rasterized format. The sheet
  spells the weight `bold` rather than the spec's `bolder`, because the cascade's `font-weight` is
  the binary bold/normal the four-style bundled families can express and it rejects the relative
  keywords; `bolder` would drop as invalid and the emphasis would stay invisible. A test pins this.
  `<small>`/`<big>` are omitted rather than given a hardcoded px size. `<mark>` carries the standard
  yellow highlight — it landed with inline-box backgrounds below, and before that the rule would
  have cascaded and painted nothing. Showcase §30.
- **`transform`** (`crates/css/src/transform.rs`, `crates/layout-css/src/fragment.rs`): the 2D functions, composed
  left to right — `translate`/`translateX`/`translateY` taking lengths and percentages of the box's
  own size, `scale`/`scaleX`/`scaleY`, `rotate`, `skew`/`skewX`/`skewY`, and `matrix()`. It is a
  PAINT-time effect and changes no layout (CSS Transforms 1 §3): the box keeps the space it
  occupied, and the matrix brackets its already-flattened items. A transformed element establishes a
  stacking context and a BFC, as the spec requires. That is also what lets the bracket wrap its
  background and content together rather than splitting them across Appendix E's phases. Not
  modeled: the 3D functions (`translate3d`, `rotateX`, `perspective`, `matrix3d`), refused rather
  than flattened since the engine has no 3D pipeline; and `transform-origin`, which is always the
  box centre. Showcase §42.
- **Absolute positioning in flex containers, and flex-derived heights** (`crates/layout-css` `flex.rs`,
  `engine.rs`): an abs/fixed child of a flex container is out of flow and honours its offsets (CSS
  Flexbox §4.1) instead of being laid out as a flex item pinned to the edge. `top`+`bottom` with
  `height: auto` sizes the box to the space between them (CSS 10.6.4), matching what `left`+`right`
  already did. And an element whose height comes from flex layout — `align-items: stretch` or its
  own `flex: 1` — resolves `justify-content` for its own children, because the cross size is now
  definite BEFORE its interior lays out rather than written onto the fragment afterwards.
  Showcase §41.
- **SVG presentation attributes inherit from the root** (`crates/svg/src/scene/mod.rs` `root_style`): `fill`,
  `stroke`, `stroke-width`, caps/joins/dashes and the rest of the inherited vocabulary set on the
  root `<svg>` now reach its children, as CSS inheritance requires. Only the font and text
  properties used to carry across; the root's paint properties were resolved and then discarded. An
  icon authored as `<svg stroke="…">` with detail paths inheriting it painted its filled parts and
  none of its strokes. The set is built by INVERSION: start from the root's resolved style and clear
  only what CSS marks non-inherited (`opacity`, `clip-path`, `mask`, `filter`, `mask-type`,
  `overflow`, `display`), so a property added later defaults to inheriting rather than to being
  dropped. Showcase §40.
- **Comma-separated `background` / `background-image` layer lists** (`crates/css/src/apply.rs`,
  `crates/layout-css/src/background.rs`): multiple layers paint, first layer on top, with the
  background-color behind them. So `background: <gradient>, <color>` — the ordinary way to give a
  gradient a fallback — works. It used to make the whole declaration unparseable, so the element
  painted NOTHING and it read as "gradients are unsupported". A colour is accepted in the final
  layer only (CSS Backgrounds §3.10); one earlier invalidates the declaration, as does any
  unparseable layer. Known limit: `background-size`/`-repeat`/`-position`/`-origin`/`-clip` are
  single-valued and apply to every layer. Genuinely per-layer values are a separate slice.
  Showcase §39.
- **Margins on flex children** (`crates/layout-css/src/flex.rs`): honoured on both axes, `margin: auto`
  absorbing free space included (CSS Flexbox §8.1). Flex layout used to be margin-blind, taking an
  item's size and position from its border box, so a margin on a flex child did nothing while the
  identical rule on a block child worked. Margins now count where they must: line packing uses the
  OUTER size, free-space distribution and `justify-content` position the margin box, the line grows
  to hold a cross margin, and `stretch` fills the line less the item's cross margins. An auto-height
  container's own content extent also encloses its children's margin boxes, so a trailing margin
  does not overflow the container that should have grown for it. Showcase §38.
- **`line-height`, all forms** (`crates/css/src/value.rs`, `crates/layout-css/src/inline_layout.rs`): `em`,
  `%`, lengths, `normal`, and the commonest spelling of all, the **unitless multiplier**
  (`line-height: 1.5`). The unitless form used to be rejected as an invalid length and the
  declaration dropped, so every block used the font-metric height and the property looked inert.
  Units differ where it matters: a NUMBER inherits as a number and re-multiplies against each
  descendant's own font size, while `em`/`%` compute against the declaring element and inherit as a
  fixed length (CSS 2.1 §10.8.1). A unitless number is still not a valid length elsewhere —
  `width: 5` remains invalid. Showcase §37.
- **Colour fonts / emoji** (`crates/font` `colr.rs`, `bitmap.rs`,
  `crates/layout-paint/src/colrgradient.rs`): colour glyphs paint in colour, through both families of
  table. **`COLR`/`CPAL`** (v0 and v1) decode to layered outlines. Those are vector, so they scale
  like text, and they carry per-layer **full affine transforms** (translation, mirror, rotation,
  scale) and **linear/radial gradients** with pad/repeat/reflect spreads. **`sbix`** (Apple) and
  **`CBDT`/`CBLC`** (Google) decode PNG strikes, picking the strike nearest the used size and
  preferring a larger one so the image is downscaled rather than enlarged; these do NOT scale like
  outlines. A `.ttc` collection resolves its first face's tables. Emoji in ordinary prose reach an
  **installed** colour font through the script-fallback chain (Apple Color Emoji, Segoe UI Emoji,
  Noto Color Emoji…), because a colour emoji font is far too large to bundle. An emoji sequence
  (a ZWJ sequence, a flag, a skin tone, a keycap, U+FE0F; one UAX #29 extended grapheme cluster
  of at most 32 characters) takes one font for the whole cluster and is shaped there, so the
  font's ligature draws it as one glyph. The fonts are the face of the run if it has the first
  character, its fallback in the family list, then the emoji fonts; with U+FE0F or a keycap, an
  author font with a colour glyph for the first character, then the emoji fonts, then the other
  author fonts. The first one whose shaping gives no `.notdef` wins; with none, each character
  takes its own font. Each cluster is scanned once. A bitmap glyph is drawn upright
  (the top row of its PNG at the top) and turns with its glyph. A face holds its font
  file once: the colour tables are ranges of it, an installed collection face is read table by
  table, and each installed file is one face for all styles and lookups, so the memory of emoji
  text is about the size of the emoji font (192 MB for Apple Color Emoji), not a multiple of it. On
  a host with none,
  the run degrades to the missing-glyph path. A colour glyph keeps the FONT's palette rather than
  the CSS `color`, unless the font opts a layer into the foreground via the palette sentinel.
  Showcase §36. Not modeled: **sweep (conic) gradients** and **composite paints**, refused as a
  whole so the glyph falls back to its monochrome outline rather than a plausible wrong colour;
  CPAL light/dark palette variants (the first palette is used); and non-PNG strike payloads.
- **`text-overflow: ellipsis` and `-webkit-line-clamp`** (`crates/inline/src/ellipsis.rs`,
  `crates/layout-css/src/inline_layout.rs`): single-line ellipsis truncation and N-line clamping, the two ways CSS
  truncates text. Truncation runs in GLYPH units, dropping whole glyphs until the ellipsis fits, so
  a cut never lands mid-character and the line never spills past the clip edge. Trailing whitespace
  is dropped before the ellipsis, and the ellipsis inherits the styling of the glyph it follows.
  `-webkit-line-clamp` (and the unprefixed `line-clamp`) is a LAYOUT effect: the box stops after N
  line boxes and its height shrinks to them, matching the height a browser reports, and the final
  line is marked only when text actually remains. `text-overflow` applies only where the box clips,
  so an `overflow: visible` box still overflows visibly, as browsers do. When even the ellipsis
  alone does not fit it is still rendered (CSS Overflow 3 §5). `text-overflow: clip` (the initial)
  and an over-large clamp are both inert. Showcase §35. Not modeled: `text-overflow`'s custom
  `<string>` and two-value forms, and per-axis clamping.
- **Host CSS cascades into inline `<svg>`** (`crates/svg` `HostContext`/`parse_with_host`,
  `crates/layout-css` `replaced.rs`/`svg.rs`): a page author sheet styles inline SVG children, so
  `.icon { fill: blue }` works the way CSS says it should. Class, element, id, grouped, and
  **descendant selectors rooted outside the `<svg>`** all match, because the ancestor chain
  continues past the SVG root into the host tree — `#sidebar .icon` matches rather than silently
  doing nothing. `currentColor` resolves against the `color` the `<svg>` box inherits, and the
  host's font-size and font-family seed the SVG root. Precedence follows CSS: presentation
  attributes (zero specificity) < host sheets < the SVG's own `<style>` (the more specific context
  wins a tie) < inline `style=`. The inline-SVG parse cache is keyed by markup **plus the host
  context**, so two byte-identical subtrees under different rules, colors, or ancestors do not
  collide. An `<img src="*.svg">` is deliberately NOT reached: a referenced SVG is a separate
  document that CSS does not cascade into, and a test pins that direction too. Showcase §34.
- **`color-mix()`** (`crates/css/src/color.rs`): CSS Color 5 §3, in every
  interpolation space — `srgb`, `srgb-linear`, `hsl`, `hwb`, `lab`, `lch`, `oklab`, `oklch`, `xyz`,
  `xyz-d50`, `xyz-d65` — plus all four hue-interpolation modes (`shorter`/`longer`/`increasing`/
  `decreasing hue`) for the polar spaces. Percentages may precede or follow either colour; omitted
  ones fill the remainder; two that sum under 100% normalize the weights **and** scale the result's
  alpha. Interpolation is premultiplied per CSS Color 4 §12.3, so a semi-transparent input
  contributes proportionally less hue. It evaluates inside the single shared colour grammar, so it
  works in every property that takes a colour, and it nests. Expected values are pinned to
  **Chrome**, captured by canvas readback rather than derived from the implementation's own
  arithmetic. Two divergences are deliberate, both toward exactness. Mixing with `transparent`
  leaves the opaque colour's channels untouched — Chrome rounds up to 2/255 through an intermediate
  space — which makes `color-mix(in srgb, X N%, transparent)` exactly `rgba(X, N/100)`. And nested
  mixes stay unquantized between levels. An unknown space or a malformed component drops the
  declaration per CSS error handling. Showcase §33. Gamut mapping is not modeled — out-of-gamut
  results clamp.
- **Inline-box backgrounds and borders** (`crates/inline` `InlineBoxStyle`,
  `crates/layout-css/src/fragment.rs` `append_inline_box_decorations`): `background-color`, a uniform solid
  `border`, and horizontal `padding` on a non-replaced inline box (`<span>`, `<em>`, `<a>`…). Line
  breaking flattens inline boxes into glyph runs, so every glyph carries the box's identity and
  consecutive glyphs coalesce **per line box** — a span that wraps paints one rect per line, the
  same shape `text-decoration` uses. Identity is the box, not a color: two adjacent spans with the
  same background stay two rects. Inkless glyphs survive this pass so a background stays continuous
  across intra-span spaces. Padding is part of LAYOUT, riding on a zero-ink edge glyph at each
  boundary, which lets the breaker, intrinsic sizing and alignment reserve it by reading advances
  alone. The rect is the content area — tallest ascent plus deepest descent among its glyphs — so a
  span mixing font sizes is sized to its largest. Not modeled: background images, vertical
  padding/margins (which per CSS 10.6.1 overflow the line box rather than growing it), and per-edge
  or rounded inline borders. Showcase §32.
- **Legacy presentational-attribute hints** (`crates/css/src/hints.rs`): `bgcolor`/`align`/`valign`/
  `width`/`cellspacing`/`cellpadding`/`border`/`<font>`/`<ol type/start>`/`<body link>`/`dir`… map to
  CSS below author rules, so HN renders with its bgcolor.
- **Direction-relative alignment + bidi plumbing** (`crates/css` `cascade.rs`, `hints.rs`,
  `crates/layout-css/src/inline_layout.rs`) — RTL slice 1 of 5. `text-align: start|end|match-parent`, whose
  initial value is now `start` — byte-identical for LTR, since every consumer defaults to left.
  `unicode-bidi` parsed and stored, but not inherited. The global `dir` attribute as a hint: the
  selector engine has no attribute selectors, so the spec's `[dir=rtl]` UA rules are not
  expressible, and hint rank is equivalent. `bdi`/`bdo` isolation. `effective_direction` — an
  anonymous box's style has an empty `direction`, not `"ltr"`; never read the field
  directly. And the RTL text-indent edge. `dir=auto` degrades + logs.
- **`writing-mode`: vertical text, single line** (`crates/css`,
  `crates/layout-css` `inline_layout.rs`, `fragment.rs`): `horizontal-tb` (the initial value) is
  honoured; `vertical-rl` **lays out** — the baseline runs down the page, every glyph on a line
  shares one X, and the pen advances along Y by the font's vertical metric. An auto-sized box grows
  along the text's own axis, so a vertical label sizes itself instead of overflowing. The deprecated
  SVG 1.1 spellings (`lr`, `lr-tb`, `rl`, `rl-tb`) resolve to `horizontal-tb`, matching the SVG path;
  `sideways-rl`/`sideways-lr` are dropped rather than folded into a vertical value. Inherited
  (CSS Writing Modes 4 §3.1) — pinned by a test, since `inherit_from` silently resets an unregistered
  field instead of inheriting it. Shown in `testdata/htmldoc/` §43.

  Implemented by transposing at the `layout_inline` boundary: shaping is shared (it is
  axis-independent), and a separate emit path walks the pen down. Horizontal documents take the
  identical path they did before — pinned by a test, and by the whole golden corpus rendering
  unchanged. `LineFragment::vertical` marks the line; `GlyphFragment::y` carries the per-glyph offset
  and is zero on every horizontal line, so existing whole-line Y shifts (block stacking, table rows,
  pagination) keep working untouched.

  **Not implemented, each logged:** vertical line *wrapping* (one line only — a longer run overflows
  and says so); `vertical-lr`'s stacking direction (it lays out as `vertical-rl` and logs, since the
  two differ only in which side subsequent lines stack from and there is one line); atomic inline
  boxes; hard line breaks; **float avoidance** — a vertical line beside a float is drawn straight
  *through* it, the one gap here that produces overlapping ink rather than missing ink, so it is
  logged rather than left to be discovered; **shrink-to-fit sizing** — an inline-block or float in a
  vertical mode is still measured on the horizontal axis, so its cross size comes out as long as its
  text (transposing that means turning the intrinsic-measure seam table/grid/flex sizing all share);
  and text-decoration and inline-box backgrounds, skipped because every span the painter computes is
  an X range and drawing them would rule a line across the page instead of beside the text.
- **`text-orientation`** (`crates/css`, `crates/layout-css/src/inline_layout.rs`,
  `crates/layout-paint/src/lib.rs`): `mixed` (the initial value) | `upright` | `sideways`, plus the CSS
  Writing Modes 3 alias `sideways-right`. Decides, per glyph, whether it stands upright in a vertical
  line or lies on its side. Inherited (§5.1) and a no-op in a horizontal writing mode, per spec — but
  parsed and carried there anyway, since a value set on a horizontal ancestor must still reach a
  vertical descendant. Shown in `testdata/htmldoc/` §43.

  The rotation composes into the **per-glyph matrix paint already builds** (`GlyphItem::rotate`,
  applied inside `paint_glyph`), not an `Item::TransformPush`/`TransformPop` bracket around the run: the turn is about
  each glyph's own origin, so a shared bracket would need a per-glyph translation anyway and would not
  amortize, while costing two display-list items and a recursive paint call per push — on the hottest
  path in painting, under the *initial* value. Zero rotation is skipped rather than multiplied
  through, so every glyph emitted before this existed paints byte-identically.

  A rotated glyph advances the pen by its **horizontal** extent, since it is lying on its side; an
  upright one advances a full em. That is what makes `sideways` proportional and `upright`
  fixed-pitch — a `sideways` run is shorter than the `upright` one for the same string.

  **Which glyphs stay upright under `mixed` approximates Unicode's `Vertical_Orientation`
  (UAX #50)** — the port has no copy of that table. The check covers the
  scripts a vertical line is actually set in (Han, Hiragana, Katakana, Hangul, Bopomofo, Yi) plus the
  CJK punctuation and full-width blocks that the script tables exclude, and **errs toward rotating**:
  a wrongly-rotated glyph is visibly odd, while a wrongly-upright one silently looks like `upright`
  was intended. Vendoring the real table is the correct fix and is recorded as outstanding.

  **Not implemented:** vertical alternate glyph forms (the `vert`/`vrt2` GSUB features) — a rotated
  glyph is the rotated Latin form, not a purpose-designed vertical one. `text-combine-upright` is out
  of scope. The `mixed` upright case **cannot be shown in the visual showcase**: no bundled face
  covers CJK, so it would render as empty boxes; the showcase says so and the case is covered by unit
  tests against the classifier instead.
- **Vertical `<text>` in SVG** (`crates/svg/src/style.rs`, `crates/svg-draw/src/text.rs`): `writing-mode` and
  `text-orientation` are honoured on the SVG path, which places `<text>` through its own layout
  rather than the CSS inline layer. The pen walks down the page by the font's vertical advance, and
  `text-anchor`, text decoration, bidi reordering and the chunk model all follow the run's own inline
  axis rather than assuming X. SVG 1.1's `tb`/`tb-rl`
  resolve onto `vertical-rl` so the renderer has one vocabulary; `sideways-rl`/`sideways-lr` are
  reported rather than folded into a mode the author did not ask for. Shown in `testdata/htmldoc/`
  §43 alongside the CSS demos.

  **The orientation classifier and the vertical advance are shared with the CSS path**
  (`glyph_rotation` / `vertical_advance_pt` in `crates/inline/src/orientation.rs`), so
  the two agree by construction rather than by two implementations happening to match — which
  matters most for the UAX #50 approximation, where a drift between them would be invisible.

  Three passes are axis-aware rather than assuming X: `apply_anchors` (a chunk aligns along its own
  axis), `reorder_chunk` (the bidi slot redeal), and `paint_decoration_segment` (the rule's span). The
  decoration rect is built in the segment's unrotated frame and carried through the same matrix the
  glyph is, so an underline turns with the text instead of staying axis-aligned.

  **`direction: rtl` does not flip a vertical chunk's anchor.** `direction` reverses the inline axis,
  and in a vertical mode that axis runs top-to-bottom for both ltr and rtl — an rtl vertical run
  reverses the order *lines* stack in, which is the multi-line case this does not reach. Applying the
  horizontal flip would move a vertical chunk to the wrong end of its own axis.

  **`writing-mode` on a `<tspan>` is ignored** — the property establishes the mode for a whole
  `<text>` (SVG 1.1 §10.7.2) — while still INHERITING from an ancestor, so a `<g writing-mode="tb">`
  around a `<text>` applies. The distinction matters because style resolves per character here: a
  tspan declaration that were honoured would turn only the glyphs it covers, mid-run.

  **19 of the 23 upstream `text/writing-mode/` fixtures are vendored**, goldens eyeballed. The four
  held back are CJK-set and render as `.notdef` columns against the bundled faces, so their goldens
  would lock in tofu as expected output; they land with a CJK face. See `docs/SVG.md`.

  **Not implemented:** multi-line stacking (one `<text>` is one vertical run, so `vertical-lr` places
  identically to `vertical-rl`); the deprecated `glyph-orientation-vertical`/`-horizontal`;
  letter/word-spacing on an *upright* vertical run, whose advance comes from the font's vertical
  metric rather than the spacing-adjusted horizontal one (a *sideways* run honours them).
- **Box-level RTL — tables, flex, grid** (`crates/layout-css` `table.rs`/`flex.rs`/`grid.rs`) — RTL
  slice 2 of 5, retiring **all three** "laying out LTR" logs. Tables mirror their solved column
  x-offsets, and `build_collapsed_borders` flips its index→physical-side mapping — without that flip,
  collapsed borders resolve against the wrong neighbor with no log. Flex resolves direction in
  `axis_for`: a row XORs `reverse_main`, so RTL composes with `row-reverse`, and a column flips the
  CROSS axis, the case the old guard skipped silently. Grid mirrors track positions AND resolves
  `justify-items`/`justify-self` `start`/`end` logically; both flips are required, verified
  independently by mutation. This also fixes `cross_offset` ignoring the Box Alignment `start`/`end`
  spellings. Showcase §15 + 4 WPT reftests. (Text WITHIN a line is reordered by the next slice; at
  this point it still rendered in logical order.).
- **Arabic contextual shaping** (`crates/inline/src/complex.rs`) — RTL slice 4 of 5. A run of
  joining script — Arabic, Syriac, Thaana — is shaped as a whole segment through `harfrust`, which
  resolves the font's GSUB tables so letters take their initial/medial/final/isolated forms and
  ligatures fuse. Hebrew is non-joining and stays on the cheap per-rune path. Shaping runs RIGHT-TO-LEFT,
  so each letter takes its joining form from its neighbours in reading order, and the shaper's
  visual output is reversed back to logical order so the pipeline stays logical up to the single
  L2 reorder, which restores the shaper's order. GPOS mark placement is kept as a per-glyph paint
  shift (`x_shift_pt`, and `baseline_shift_pt` for y) that moves a mark's ink without moving the pen or
  reordering glyphs. A cluster's runes ride on one glyph; its other glyphs carry the cluster's first
  rune as `bidi_rune`, which the bidi reorder uses as their class, so a whole cluster stays in its
  right-to-left run even after Latin text (`Name: بيت`). CSS lines,
  margin boxes and SVG text (including sideways glyphs in a vertical run) all apply it, so an Arabic
  dot sits on its letter in the raster and the PDF alike, also at the end of a word and after Latin
  text. Glyphs carry their cluster's runes exactly once, so `/ToUnicode` neither duplicates
  nor drops text. Showcase §15 "Real script".
- **Bundled RTL faces + per-character font fallback** (`crates/font/src/standard.rs`, `crates/layout-font/src/cache.rs`,
  `crates/inline/src/shape.rs`): Noto Sans Hebrew and Noto Naskh Arabic (both OFL 1.1, no Reserved
  Font Name) ship alongside the Latin substitutes. Each bundled face covers exactly ONE script — the
  Latin faces have no Hebrew or Arabic, the Noto faces have no Latin — so the covering face resolves
  per **rune**, not per run. Per-character font fallback (CSS Fonts 4 §5.3): a character the run's
  face lacks is looked up in each later family of the `font-family` list, then the bundled script
  faces (Hebrew, Arabic, Greek, Cyrillic), then the fonts of a caller-supplied directory
  (`OpenOptions::fallback_font_dir`), then installed fallback families (Noto, DejaVu and the platform CJK,
  Indic, Thai and symbol fonts; emoji fonts first for emoji). Each candidate must have the glyph.
  Bundled mode (`OpenOptions::bundled_fonts`) skips installed fonts, unless the caller supplies a provider,
  but keeps the supplied directory. A directory face serves every style (no bold/italic
  selection). The directory skips font collections (`.ttc`, `.otc`) and unreadable files with a log. Answers cache
  per (rune, family list, style). The installed font files that a document loads are bounded by
  `OpenOptions::installed_font_budget` (default 512 MiB, each file counted once): a file that does
  not fit is skipped with one log line for each file, and the lookup goes on as if the family were
  not installed. A provider that implements `SystemFontProvider::locate` (the disk, installed and
  chain providers do) names the file and face before the read: each file is read one time for a
  document, in all styles, and a file over the budget is not read. A provider with no `locate`
  is read for each family and style, and its files are compared by their bytes.
  A fallback glyph carries the face it resolved from, since a GID is
  only meaningful against its own face.
- **Vertical font metrics** (`crates/font` `program.rs`, `face.rs`): `Face::glyph_v_advance` and
  `Face::v_metrics` expose `vmtx`/`vhea` alongside the horizontal `glyph_advance`/`metrics`, for
  vertical writing modes. **The advance is a POSITIVE downward distance in em units**, so no
  caller carries a sign convention. A caller with the wrong sign would run the pen backwards up
  the page with nothing to catch it, so a test pins it. **`glyph_v_advance` answers for every face:** where the font states no
  vertical advance — a TrueType face without `vmtx`, or a format carrying none at all like Type1 and
  bare CFF — one em is synthesized, which is the correct fallback and what browsers do. That is the
  COMMON path, not an edge case: **the bundled `sans-serif` and `serif` faces are Type1**, so nearly
  every HTML page takes it and only `monospace` carries real metrics. The synthesis lives here, where
  the em size is known, rather than in each caller — a caller improvising one would reach for the
  glyph's horizontal advance and space a vertical line by how wide each letter is. `v_metrics` keeps
  the distinction that matters, returning `None` unless the face genuinely carries `vhea`, so a
  synthesized metric is never presented as authored. Covered across bundled faces (Inconsolata
  `.ttf`, TeX Gyre Heros `.pfb`) and asserted for every generic family.
- **`.notdef` for unmappable runes** (`crates/font/src/face.rs`, `crates/inline/src/shape.rs`): a rune that
  neither the run's family nor any script fallback can map now draws the tofu box instead of rendering
  as NOTHING. `Face::notdef_glyph` follows the browser order. It takes the font's own glyph 0 when that
  has geometry — DejaVu draws a hollow box, Noto a box of hex digits — and otherwise synthesizes a
  hollow rectangle. That second branch is the one the bundled TeX Gyre substitutes take, since all of
  them ship a BLANK `.notdef`. The box carries a non-zero advance so line-breaking measures the text at
  its true width. The runes of the glyph are retained so bidi sees the character's real class and SVG's
  glyph→character mapping still locates it. The face of the glyph is cleared so every backend fills the same
  outline: handing a text backend GID 0 would emit the font's blank `.notdef`, making the box visible
  in a raster and invisible in a PDF of the same page. **Each distinct missing rune is warned about
  exactly once per `shape` call**, through the `logf` the CSS engine and the SVG text path thread in.
  On the SVG side that logger is a constructor argument (`omnidoc_svg_draw::Renderer::new(scene, logf)`, as
  `OsFontProvider::with_logf`) rather than a field left to default, so a renderer that can
  draw a page of tofu is never silent by accident. All three entry points carry it — standalone
  `.svg`, inline `<svg>`, and an SVG background — each pinned end to end. The family named in the
  message is the one actually tried: SVG appends a generic fallback to every list, and since SVG's
  own initial family is `sans-serif`, `family_with_fallback` does not append a generic the list already
  ends with (it still does when the generic appears earlier but not last, since only the final entry
  makes the chain terminal). Invisible characters are excluded (`invisible` in `shape.rs`): a space variant,
  format control, or variation selector draws no ink even where it IS mapped, so giving it a box would
  invent a mark the author never wrote. This repo's own showcase carries a U+202F that regressed exactly
  that way before the exclusion existed. It applies to the shared CSS/SVG text path; DOCX/PDF and any
  page whose glyphs all resolve stay byte-identical. Showcase §19.
- **Inline bidi reordering** (`crates/inline/src/bidi.rs`) — RTL slice 3 of 5. Shaping and breaking stay
  in LOGICAL order; once the break is chosen, `make_visual_line` applies UAX#9 rule L2 per line plus rule
  L4 bracket mirroring. `Glyph::runes` keeps the ORIGINAL character, so `/ToUnicode` recovers the authored
  text. The UAX#9 levels come from the `unicode-bidi` crate; the reorder is the port's own. Line metrics are
  computed on the logical slice, because the space that ends the text reorders to an RTL line's visual
  START. Bidi control characters now survive shaping as zero-width glyphs; they were being dropped,
  silently discarding directional intent. (Arabic reordered correctly at this point but still rendered
  as isolated forms; the cluster model arrives in slice 4, below.).
- **Column flex vertical content sizing** (`crates/layout-css/src/flex.rs`): a column container's main axis is
  vertical, so `flex-basis: auto`/`content` and the `min:auto` automatic minimum now resolve to the
  item's content HEIGHT rather than a max-content WIDTH compared against a vertical budget. The height
  is measured by laying the item out at its cross width and reading the fragment height back
  (`measure_column_main_content`), the same two-phase pattern grid uses for row tracks. An auto-width
  column item's cross width is also clamped to the container, fixing a ~2.5x overflow for prose.
  Backlog H4.
- **Static form controls** (`crates/layout-css/src/control.rs`): `<input>`/`<button>`/`<textarea>`/
  `<select>` render as static native widgets — classic chrome, non-interactive.
- **End-to-end "specimen" showcase** (`testdata/htmldoc/`, `htmldoc-*` goldens): one multi-file doc
  exercising every HTML/CSS/image slice, served over loopback HTTP via `Document::open_url` + `OpenOptions::page_size`.

**DOCX frontend** (`Document::open`/`open_bytes`, or `open_as`/`open_bytes_as` with `Format::Docx`):

- **Parse + cascade** (`crates/docx`, the crate `omnidoc-docx`; the cascade is in `crates/omnidoc/src/docx.rs`): the ZIP/OPC container, `document.xml`
  (paragraphs, runs, `w:t`/`w:br`/`w:tab`), run and paragraph properties, section geometry
  (`w:sectPr`), and the full `docDefaults → basedOn → direct` cascade.
- **Zip bombs are bounded in aggregate, not just per part** (`MAX_TOTAL_PART_BYTES`, 512 MiB, in
  `crates/docx/src/package.rs`; the same
  budget in `crates/omnidoc/src/epub.rs`): both readers cap each part at 256 MiB, but both do bulk reads —
  `word/media/*` for DOCX, every container entry for EPUB — so N parts each just under the per-part
  cap multiplied. Measured, a 4 MB `.docx` holding 20 compressible media parts decompressed to
  **4.2 GB** and drove peak RSS to 6 GB, with every individual part inside its limit the whole way.
  Over-budget parts are dropped, so a hostile document degrades to missing images rather than
  taking the process down; DOCX takes parts in sorted order so the truncation is deterministic. PPTX and XLSX need no such budget — they fetch one part at a
  time and never accumulate.
- **CSS-engine convergence** (`crates/layout-css/src/boxtree.rs`): DOCX lowers straight to the box tree (`BoxNode`) +
  `ComputedStyle` and runs through the shared CSS engine, with page geometry supplied as a
  synthesized `@page` stylesheet.
- **DOCX fidelity**: lists/numbering, tables, images, headers/footers, and multi-section documents.
  Lowering lets most of these reuse the CSS engine's existing vocabulary.
- Native DOCX pagination applies the page size and margins of each Next Page section.
  Default headers and footers carry forward when the next section inherits them. An image in a
  header, a footer, a note or a comment loads by the relationships of its own part, keyed by part
  and id: an id that the main part also has does not show the image of the main part.
- **DOCX notes and comments on pages** (`crates/omnidoc/src/docx_notes.rs`, the page area in
  `crates/layout-css/src/footnotes.rs`): a footnote is at the foot of the page of its reference,
  under the separator of the notes part (Word's 2-inch line when the part has none), as Word and
  LibreOffice show it; a table cell, a hyperlink or an inserted revision can hold the reference.
  All notes of a page are there in full but the last: it can continue at the foot of the next
  page, under the continuation separator (the width of the column), before that page's notes. A
  note with no lines that does not fit takes the line of its reference to the next page. Endnotes
  are at the end of the document after their separator, or at the end of their section with
  `w:endnotePr/w:pos` `sectEnd`; a footnote with `w:pos` `sectEnd` or `docEnd` goes there too.
  Notes are numbered in the order of their references with `numFmt` (decimal, Roman, letters,
  `decimalZero`, `chicago`, `none`), `numStart` and the restart `eachSect` of the section's
  `w:footnotePr`/`w:endnotePr` over those of `settings.xml` (footnotes decimal, endnotes lower
  Roman by default); the number of a note is also at the start of its first paragraph. Comments:
  the page model has no balloon area, so the comments with a reference are a list after the
  endnotes, each "**[initials N] author:** text", with the mark `[initials N]` at the reference.
  The model keeps the note properties of a section (`SectionProps::footnote_pr`, `endnote_pr`,
  written again by the writer) and `Document::note_settings` reads those of the settings part.
  The text, Markdown and HTML writers get the footnotes after the body, then the endnotes and
  the comments. A paged CSS layout puts the body that a box carries in `BoxNode::footnote` at the
  foot of the page of the box (`PagedConfig::footnotes` gives the separators).
- A paragraph with an atomic inline (an image, an inline-block) that a page break splits keeps
  its lines in two parts, each atomic with its line; the writers keep the text of a paragraph
  around an inline-block with no blocks in it.
- DOCX saves retain unchanged style and numbering XML, referenced theme, settings and
  font table parts, table style IDs, and run-level markup compatibility choices such as
  grouped shapes with tracked text. Numbered list instances support replacement levels.
- **DOCX editor** (`omnidoc_docx::Editor`: `open`, `document`, `set_document`, `save`): a host
  opens an existing package, replaces the model, and saves into the same package. The save
  renders each part from the current model and from the model as read and compares the bytes:
  an equal part keeps its stored ZIP entry (not decompressed, same compression method), so an
  unchanged document saves with each entry equal to the source. Each part that the model does
  not read (document properties, custom XML items and their properties, comment extensions, a
  glossary) is copied as stored. Each header, footer, notes and comments part has its own
  relationships in the model (`HeaderFooter::rels`, `Notes::rels`, `Document::comment_rels`,
  in both read modes): an image or hyperlink in it names an id of its own part, the writer
  checks it there and writes the relationships part of that part, and
  `Document::add_image_in(&Story, ..)` adds an image relationship to a header, footer, notes or
  comments part. A header or footer that the model removes goes with its relationship, its
  relationships part, its content type and the section references to it; removed footnotes,
  endnotes or comments go with their relationship, relationships part and content type, and
  removed comments also take the parts that describe them (`commentsExtended`, `commentsIds`,
  `commentsExtensible`). A new image (`Document::add_image`) adds its part, its relationship
  and the default content type of its extension. `[Content_Types].xml` changes only when a
  part is added or removed, keeps the entries of the parts that the model does not read, and
  matches part names without ASCII case. The editor
  reads with `ReadOptions { keep_unknown: true }` (also `Document::open_bytes_with`): each
  element that the model does not read at body, cell, paragraph, revision and run level (for
  example bookmarks, proofing marks, fields, `w14:` elements, a drawing that is not an image)
  is a `RawXml` node (`Block::Unknown`, `ParaChild::Unknown`, `RunContent::Unknown`) with the
  namespaces that it uses declared on it, and the writer writes it back at its place. The
  layout skips these nodes. `Document::open_bytes` drops them, as before. The mode also keeps,
  in the `kept` field (`Kept`) of each paragraph, run, hyperlink, revision, image, table, row,
  cell and section: the attributes that the model does not read (`w14:paraId`, `w:rsid*`), each
  child of `w:pPr`, `w:rPr`, `w:sectPr`, `w:tblPr`, `w:trPr` and `w:tcPr` as written (with the
  writer's children for the properties as read), `w:tblPrEx` and the elements between rows and
  cells, the content controls around blocks and inline content (`w:sdtPr`, `w:sdtEndPr`), and
  the `w:drawing` frame of an image. A changed part merges: each property child whose model value
  did not change stays as written, a changed one is written from the model, and a new one goes
  in its schema position. An image keeps its frame; a new size, image or alt text is set in the
  frame. The root start tag of the body, header, footer, note and comment parts (all namespace
  declarations, `mc:Ignorable`) and the elements of `w:document` before `w:body` are kept, and
  a new drawing gets an id above each drawing id in kept XML. The save logs a WARN line only for
  what a changed part loses: the markup of a changed property child that the model does not
  read (`w:eastAsia` of a changed `w:rFonts`), the frame of an image whose placement changed,
  the non-run children of a hyperlink, and unread attributes of a break, a reference, a note or
  a comment.
- **JSON form of the models** (feature `serde` of `omnidoc-docx` and `omnidoc-xlsx`, off by
  default): `Document` and `Workbook`, and each type in them, derive `Serialize` and
  `Deserialize`. Field names are camelCase, an enum is tagged with `"type"` (a variant with a
  value keeps it in `"value"`), a byte field is base64 text, an integer map key is a JSON
  string, and an `Arc<Style>` is written as a value (two cells that shared one style read back
  with two equal `Arc`s). A key that the type does not have is an error, in a struct and in an
  enum object. A missing field is an error, except an `Option` field, which reads as `None`.
  The `cells` of a sheet is the dense grid: an array of rows with one cell for each place of the
  used range, blank places too. A row that is shorter than the longest row reads back padded
  with default cells (`Cell::default()`), so it writes back at the full length; ragged rows are
  not an error. The dense form of a range over `MAX_GRID_CELLS` places is an error of the
  write (`a used range of RxC cells is too large for the dense JSON form`): a sheet of one cell
  at XFD1048576 would write 2^34 cells. `==` on `Cells` walks the places up to the same size; over it,
  `==` compares the cells as the file has them (the stored cells and the blank cells).
  A finite float is a JSON number; NaN and the two infinities are the texts `"NaN"`,
  `"Infinity"` and `"-Infinity"`, and the reader refuses any other text in a float field. A
  Rust reader of the form must turn on the feature `float_roundtrip` of `serde_json`, or a
  float can change by 1 ULP (`JSON.parse` of JavaScript is exact). The form also reads with the
  feature `arbitrary_precision` of `serde_json` on (which Cargo turns on for the whole build when
  one crate asks for it), in any key order; `tests/serde-arbitrary-precision` (a crate outside
  the workspace, run by CI) checks this for each fixture.
  `crates/docx/tests/serde_golden.json` and `crates/xlsx/tests/serde_golden.json` pin the form.
- **`omnidoc_xlsx::File::apply_workbook`** makes an editor file hold a whole `Workbook`: sheets
  (add, delete, rename, order, visibility), cell values, formulas and styles, merges, row and
  column sizes and hidden state, row styles, default sizes, frozen panes, tab colour, grid lines,
  comments, hyperlinks, conditional formats, auto filter, defined names and `date1904`. It reads
  each item first and calls a setter only when the item differs (a NaN equals a NaN), so a model
  that came from the file changes no part, and a changed cell dirties its own sheet only. A model
  sheet matches the file sheet of the same name (else of the same name in another case); the
  sheets left over on both sides match by position, as renames. Extra file sheets are deleted, new
  model sheets are added, and `move_sheet` puts the sheets in the order of the model, so a delete
  or a reorder moves no sheet part: the data that the model does not hold (tables, pivot tables,
  drawings, charts, images, data validation, protection, page setup) stays with its sheet name.
  A cell keeps its `xf` when the xf has the model's style. A cell outside the model grid is
  removed, so it takes the style of its row or column. A blank place of the model (a place that
  `Cells` does not store) is written only where the file has a cell; elsewhere it gets no
  element, so an apply visits the cells of the model and of the file, not each place of the used
  range. The blank cell of a column is written as the column style (`SheetEdit::set_col_style`,
  in the range of the model); the blank cell of a row comes from `row_styles`. A row blank cell
  that `row_styles` does not give, and a default blank cell with a style other than xf 0, are
  logged with a WARN and skipped. A changed cached value of a formula
  rewrites only the value, so an array or shared formula stays one; a cached date is written
  from its time in the date system of the file. A `col` that the editor writes for a hidden
  column or a column style, with no width in the model, gets the default column width with no
  `customWidth` (some readers take a `col` with no width for width 0); the reader reads such a
  default width as no width, so the model round-trips. An error value must be an Excel error
  code (`SheetEdit::set_error` and
  `set_formula` refuse another text). A sheet list that a file cannot hold (a name that is
  empty, longer than 31 characters, with `[ ] : * ? / \`, with an apostrophe at an end, or
  `History`; two names that differ only in case; no visible sheet) is an error before the first
  change; after another error the file can be partly changed and the caller drops it. Logged
  with a WARN and skipped: a model with no sheet, a different default font, a default row
  height of 0 on a sheet that has one, and a default column width of 0 (a file always has one).

**HTML/DOCX → PDF writer** (`crates/pdfwrite`, the crate `omnidoc-pdfwrite`; `Document::write_pdf`, `PdfOptions`):

- A second `Device` (`PageDevice`) that emits a real PDF with **selectable/searchable text**. TrueType goes
  out as Type0/Identity-H CIDFontType2 with a glyf-subsetted `/FontFile2`. An embedded SFNT has no
  colour or bitmap tables (`sbix`, `CBDT`/`CBLC`, `COLR`/`CPAL`, `SVG `, `EBDT`/`EBLC`/`EBSC`,
  `bdat`/`bloc`, and `bhed` beside a `head`): a reader draws only outlines, and the writer draws
  colour glyphs itself. A rebuilt SFNT has a correct `head.checkSumAdjustment`. Equal images
  are one image object in the file (a repeated emoji, a logo on each page), up to 32 MiB of
  distinct images kept to compare; after that, an image is written again for each page. The image
  of a colour glyph is decoded and encoded one time for each document (up to 32 MiB). A colour
  glyph is also text in render mode 3 (not seen), so an emoji extracts and is found by a search;
  a bitmap-only emoji font (CBDT) is embedded with empty glyphs for its codes and ToUnicode. The bundled substitutes
  go out as simple `/Type1` with `/FontFile` (codes in the order of first use, at most 256); an
  OpenType CFF face goes out as `/FontFile3 /OpenType`. Every face carries `/ToUnicode`. Pages are painted
  on `PdfOptions::workers` threads, and the output does not change with the number of threads.
  `@media print` is captured (`crates/css/src/media.rs`): the layout is made when the document
  opens, so print media is an open option (`OpenOptions::print_media`). `PdfOptions::print` is
  read only by a conversion (`convert`, CLI `--print`); `write_pdf` does not read it. The
  `Device::draw_glyph` seam rasterizes via the outline.
- **Text runs**: the glyphs that follow one another in paint order with the same alpha and blend
  mode are one text object (one `BT`/`ET`). A `rg` or a `Tf` is written only when the colour or
  the font changes, a `Tm` only for a new baseline, size, slant or rotation, and the glyphs of a
  baseline are one `TJ` array. Each adjustment of the array (in 1000 units of the em) moves the
  pen from the end of the glyph before, by its `/W` width, to the laid-out origin of the next
  glyph; glyphs with no adjustment share one string. The writer follows the pen as a reader
  computes it from the written numbers, so a rounding does not add up along a line: each glyph
  is within 0.00005 point of its laid-out origin, as with one `Tm` for each glyph. A glyph that
  an adjustment cannot place that near gets its own `Tm`. A glyph less than one em above or
  below the baseline (a dot or a mark of Arabic) gets a `Ts` (text rise, with 9 decimals), not
  a `Tm` to it and one back; the end of the text object sets the rise back to 0. Any other
  paint, clip, save or group closes the text object first, so the paint order is the same. For a 61 KB Markdown file the
  page content is about a tenth of the size it was with one text object for each glyph.
- **Clusters keep their text** (`/ActualText`, ISO 32000-1 14.9.4): a glyph with characters
  starts a cluster, and the glyphs with none that follow it (marks, the dots that a Naskh face
  draws as glyphs of their own, the other glyphs of a letter) are part of it. When the
  ToUnicode CMap of the codes does not give the characters of the cluster (more than one glyph,
  a glyph that maps to other characters, such as a dotless tooth that several Arabic letters
  share, or a glyph with no characters), each glyph is a `/Span`: the widest glyph (the base)
  has the characters of the cluster as its `/ActualText`, each other glyph an empty one. So a
  reader gets each character once, at the base, and Arabic and Hebrew come back in logical
  order from omnidoc and from `pdftotext`. A glyph that maps to its characters has no span.
- When `PdfOptions::page_height_pt` is set, a taller layout page is cut into bands between items.
  Each band is clipped to its content area, and only the items that can touch a band are painted
  on it. A blank page is written as a blank page, so a blank document is a valid PDF.
- Soft masks are native `/SMask` forms (`/S /Alpha` for an alpha mask, `/S /Luminosity` for a
  luminance mask). Linear and radial gradients are type 2 and 3 shadings with stitching
  functions. An image is RGB with straight colours and a DeviceGray `/SMask`. A shading with no
  native form (a repeating or conic gradient) is sampled into an image at 1 pixel for each point.
  A CSS or SVG filter paints unfiltered, with a log line. A form for a group or a mask carries
  its own `/Font` resources. The Go writer had defects here (premultiplied image colours, a
  flipped sampled shading, opaque text, `/S /Luminosity` for an alpha mask, no fonts in a form);
  the port does not copy them.
- **`/ExtGState` resource emission**: a partially-transparent fill, stroke, glyph, or image now
  survives into PDF output as `/ca` (non-stroking) or `/CA` (stroking) alpha, and a non-Normal blend
  mode as `/BM`. A scoped `q`/`Q` wraps the state so it never leaks into later content. States
  deduplicate by content, so many shapes sharing one alpha/blend emit a single `/ExtGState`
  resource. Fully-opaque, Normal-blend output is unchanged byte-for-byte — no resource and no `gs`
  operator are emitted.

**Any → SVG writer** (`crates/omnidoc/src/svgwrite.rs`, `SvgDevice`; `Document::write_svg`, `SvgOptions`, CLI `convert <in> <out>.svg`):

- A third `Device` that serializes paint operations to SVG markup. It works for **every**
  input format, PDF included, because all three frontends already paint through `omnidoc_render::Device` —
  the PDF content interpreter, the reflow paint layer, and the SVG painter alike — so no
  per-format work exists. Output is **genuinely vector**: `<path>` geometry, `<clipPath>`,
  `<mask>`, and native `<linearGradient>`/`<radialGradient>`, not a rasterized page wrapped in an
  `<image>`. Device space is already top-left/Y-down, matching SVG's user space, so there is no
  page-level flip (contrast pdfwrite's `1 0 0 -1 0 H cm`).
- `write_svg` paints a PDF page with `omnidoc_raster::run_page` and a reflow page with
  `paint_page`, so it is not reflow-only. `run_page` shares
  the PDF page matrix/resource setup between the raster and SVG backends, so a page rendered to
  SVG and the same page rasterized cannot drift. A panic while painting is an error; the output
  then holds the start of the document.
- **Streamed.** The markup goes to the output while the page is painted; only the content of an
  open group waits for the end of its group (the group element gets its opacity, blend mode and
  masks there). Each definition comes just before its first use: a glyph outline in a
  `<defs>`, a `<clipPath>`, `<mask>` or gradient where it is (they never render in place). A
  mask image holds only the bounds of the pixels that it covers, plus 2 pixels, not the page.
- **Text is glyph outlines, not `<text>`** — stated plainly rather than approximated. The pipeline
  carries enough identity for real text on the reflow path (a `GlyphRef` has the face, the glyph id and the runes),
  but the bundled substitutes are TeX Gyre Type1 `.pfb`, which browsers cannot load via
  `@font-face`, and the repo has no WOFF/WOFF2 encoder — so `<text>` would render with whatever
  the viewer happened to substitute. Outlines render identically everywhere. Each unique
  outline is defined once in `<defs>` and referenced with `<use>` (one definition for each
  distinct outline, also when two face objects have the same outline), which measured
  **9.2× smaller** output on an HTML text page (1.09 MB → 118 KB) versus inlining transformed
  copies. Each `<use>` carries an `aria-label` with the source characters it stands for (escaped
  for XML; characters that XML does not allow are dropped), so the
  text stays recoverable by a screen reader or a scraper. Output is not text-selectable; that cost
  is the trade.
  - **The hoisting applies to reflow input only** (HTML/DOCX/SVG), not to PDF. A PDF's text
    reaches the Device through `Device::fill_glyph` with an already-flattened, already-positioned outline
    (`crates/content/src/interp.rs`) rather than through `Device::draw_glyph`, so there is no glyph identity
    to key a definition on and PDF text emits inline paths. Closing that needs the same new
    interpreter seam the deferred `<text>` mode would — see `docs/SVG.md`.
- One page per document, like an image: `SvgOptions::page` selects it on the generic `convert`
  path (`write_svg` takes the page as a parameter), and the CLI reuses the same `%d` fan-out, page-selection flags, and per-page error
  handling as image output.
- **Canvas background follows the same precedence as rasterization** — a CSS-propagated
  root/body background (the browser's background-propagation rule) wins over
  `SvgOptions::background`. Only the fallback differs, deliberately: with neither set the page
  stays **transparent**, where rasterization commits to opaque white, since a vector document
  composited over an unknown backdrop should not carry an assumed backdrop of its own. The
  canvas colour is written as its straight colour, not divided again from an 8-bit
  premultiplied value (the Go writer gave `#fd0000` for `rgba(255,0,0,.5)`).
- A mask that covers no area hides its group, so the content of a `clipPath` with no valid
  child does not show.
- Degradations: a `Shader` that cannot describe itself (mesh shadings, a focal radius, and **PDF-sourced shadings**,
  which are deliberately not self-describing upstream) is sampled and embedded as an `<image>`;
  a sampled shading above 2^27 pixels is skipped with a log line. A blend mode is always a
  parsed `BlendMode`, so no unknown mode reaches the writer.
  Masks and filters likewise embed a bitmap rather than being dropped — `SvgDevice` uses
  the raster backend (`crates/raster`) for `build_clip_mask`/`build_luminance_mask`/`render_offscreen`
  instead of taking the degradations `Device` permits a vector backend, so filters work on
  SVG output where they cannot on PDF output.
- **Masks emit `mask-type="alpha"`, with coverage in the alpha channel.** A `GroupMask` is already
  final coverage (reduced via sRGB Rec. 709, per this engine's documented choice of sRGB over SVG
  1.1's linearRGB — see `crates/svg/src/scene/mask.rs`). Encoding it as gray under the default *luminance*
  mask-type would make the viewer convert it a second time, in linearRGB, turning coverage 128
  into 55 — an error of 73/255 that reads as a far-too-dark mask. `mask-type="alpha"` takes the
  channel verbatim with no conversion in any viewer; the RGB channels are white so a viewer that
  ignores `mask-type` degrades to a too-permissive mask rather than an invisible one.

**HTML/DOCX → Markdown & plain text** (`crates/omnidoc/src/write/markdown.rs`, `Document::write_markdown`
+ `write_text`, `MarkdownOptions`, CLI `convert .. out.md`):

- A conversion backend that walks the shared box tree rather than the paint seam, because it
  needs structure rather than glyphs. One walker therefore serves both HTML and DOCX. Both frontends
  capture small additive semantic annotations on `BoxNode` — `sem_tag`/`heading_lvl`/`href` — which
  carry the facts computed style drops: heading level, link URLs, and DOCX style identity. Layout,
  raster, and PDF ignore them, so those paths stay byte-identical. The output is GFM: headings,
  bold/italic/strikethrough/code, links, images, blockquotes, fenced code, nested and task lists,
  thematic breaks, and **high-fidelity pipe tables** with alignment, captions, and colspan/rowspan
  expanded by content duplication. The occupancy grid of a table (`build_occupancy_grid` in
  `crates/omnidoc/src/write/boxwalk.rs`) has a budget of 2^22 slots; a cell that makes the grid
  larger is dropped.
- `MarkdownOptions::max_bytes` cuts the output at a character boundary. Plain text
  (`write_text`) writes a table cell as plain text, with the blocks of the cell joined by a
  space, and an image alt text with no Markdown escapes.

**PDF → Markdown & HTML** (`crates/omnidoc/src/extract/`, `crates/omnidoc/src/write/html.rs`, `Document::write_html`,
`HtmlWriteOptions`, CLI `convert in.pdf out.md` / `out.html`):

- Structure recovery from a PDF's positioned glyphs and vector paths. The content interpreter has
  optional, paint-neutral capture sinks — `omnidoc_content::Options::text_sink`/`graphics_sink`, where `None` keeps
  output byte-identical. The extractor reconstructs words→lines→**XY-cut** reading-order blocks,
  handling columns, and does **automatic table recognition**: lattice from ruling lines, stream from
  whitespace, auto-selected between them (one table for each page). It all lowers to a synthetic box tree the Markdown
  writer reuses. The HTML writer serializes the box tree to HTML with native
  `colspan`/`rowspan`. The first writer that asks for the tree of a PDF document makes it (lazy
  extraction, held in a `OnceLock`). A `/ToUnicode` code that maps to more than one character
  (a ligature `fi`, an emoji sequence) gives each of them, in the extent of its glyph. ToUnicode CMaps
  (Type0/CID text), font weight/slant, and scanned-PDF OCR are follow-ups.
- **Line grouping**: the glyphs are sorted by baseline and then x, and a glyph joins a line when
  its baseline is within the tolerance of the largest font size of the line. So near lines do not
  mix, and a small glyph after a large one does not cut the line (the Go extractor had both
  defects; the port does not copy them).
- **Turned text**: each glyph has the direction of its baseline to the nearest quarter turn
  (to the right, down, to the left, up), and is turned back by it before the line grouping. The
  glyphs of each direction make lines of their own. So Latin text in vertical writing, a
  rotated page and a rotated table give words, not one letter for each line. The ruling lines
  turn with the direction of the most glyphs of the page, so a turned table keeps its text in
  its cells. The images do not turn: on a page with mostly turned text, an image is not placed
  in the reading order of the text.
- **Word gaps**: a space glyph, or a gap wider than 0.15 em more than the letter-spacing of the
  line, ends a word. The letter-spacing of a line is its smallest gap between two glyphs that
  are not spaces, when that gap is above 0 and at most half an em, the gaps are not all equal
  (equal gaps are the word gaps of one-letter words, as poppler reads them), and more than half
  of the gaps, and at least 3, are equal to it (gaps of two widths are the word gaps of a
  formula such as `a + b = c`). So letter-spaced text (CSS `letter-spacing`, or `Tc`) keeps its
  words and is not read one letter at a time.
  The em of a gap is the smaller size of the two glyphs at it, so the space after a large word
  (a drop cap, a `30px` span) in smaller text is a word gap.
- **`/ActualText`** (ISO 32000-1 14.9.4): a `BDC` with an `/ActualText`, inline or in the
  `/Properties` of the resources, gives its text in place of the text of its glyphs (UTF-16BE,
  UTF-8 or PDFDocEncoding). The characters share the extent of the glyphs of the sequence, on
  the baseline and in the font of the widest glyph; right-to-left text is placed from right to
  left, so that the reorder of a right-to-left word gives it in logical order. An empty
  `/ActualText` gives no text. An `/ActualText` inside another one is part of it. A form ends
  only the sequences that it opens, and those end with the form. `BMC`, `BDC`, `EMC`, `MP` and
  `DP` are no longer logged as unsupported operators. Bounded: an `/ActualText`
  of more than 1024 characters is not used, the `/ActualText` of one page gives at most 65536
  characters, and at most 256 sequences are open in each other; past a limit the glyphs keep
  their own text, with a log line.
- **Bounded**: a ruling grid of more than 100 000 cells (`MAX_LATTICE_CELLS`) makes no table, with a
  log line. The images that the extraction of a document keeps have a budget of 512 MiB of RGBA
  pixels; an image past it is dropped, with one log line. An image made upright has at most
  4096 × 4096 pixels.
- **Images are carried through** (`crates/omnidoc/src/extract/images.rs`). The extractor's device records every
  image the interpreter draws, and image XObjects and inline images decode through the same
  raster image path a page render uses, when a writer first asks for the image (a lazy `src`):
  the plain text writer drops images and decodes none. An image that declares more than
  `OpenOptions::image_pixel_limit` pixels (default 2^27) is dropped before any decode, with a
  warning. Each image lowers to a block-level
  `<p><img src="data:…">` placed among the prose by its top edge and column (an image in the left column
  of a two-column page lands in the left column's flow; a page of only pictures, like a scan, yields just
  them). The CTM's flips and rotations, `/Rotate` included, are baked into the pixels because an `<img>`
  carries no transform. Opaque images encode as JPEG when that is under half the PNG size, else PNG;
  translucent ones as PNG. Because the tree is shared, Markdown, HTML, DOCX, PPTX, RTF, and EPUB all carry
  the picture (the PDF backend supplies a `data:` loader, `DataUriLoader`, to the media-embedding writers; EPUB keeps
  the `data:` source inline like every EPUB it writes); plain text and CSV/TSV/XLSX drop it by design.
  Marks under 2pt on a side (a stretched 1-pixel spacer) are skipped with a debug log. A clip path crops the
  picture to the clip's BOUNDING BOX (nested clips intersect, q/Q scopes them), and an image the clip hides
  entirely is skipped with a log; a non-rectangular clip (a circle crop) keeps its whole bounding square.
  Not honored, and silent: blend modes and constant alpha on a picture.
- **Images as files** (`--images-dir DIR`; `MarkdownOptions`/`HtmlWriteOptions` `image_dir` + `image_ref`).
  Markdown and HTML output can save each embedded `data:` image into a directory and link it, instead of
  inlining base64. Files are named by a hash of their bytes (the start of its SHA-256), so the same picture is one file and output is
  deterministic; the directory is created only when there is an image. An image in a table cell
  is written to a file too. The CLI links relative to the output
  file; the API's `image_ref` sets the link prefix (default: the directory's base name). Any source works,
  not only PDF; remote and relative references are left alone. A write failure keeps the inline image
  and logs it. The CLI rejects the flag for other output formats.
- **Right-to-left text extracts in LOGICAL order** (`crates/omnidoc/src/extract/bidi.rs`). A PDF stores glyphs
  by POSITION, so sorting a line left-to-right yielded RTL script reversed. Each maximal RTL run is
  reversed back at BOTH levels the PDF mirrors: the characters within a word, and the order of
  consecutive RTL words. This runs after word grouping, which splits on x-gaps and would break on
  reordered glyphs, so each word keeps the geometry that table/block detection needs. No-op for
  Latin.

**Unified conversion core** (`crates/omnidoc/src` `format.rs`+`detect.rs`+`document.rs`+`convert.rs`+
`image_out.rs`, CLI `convert`):

- One `Format` enum and a capability table: `can_convert`, plus the error kinds
  `ErrorKind::UnknownFormat`/`UnsupportedFormat`/`SameFormat`. `detect_format` is content-first — magic, then the
  extension hint, then a WHATWG HTML sniff, with no UTF-8⇒text fallback. `Document::open`/`open_bytes`/`open_reader` sniff
  any supported format and the PDF path stays byte-identical; `open_as`/`open_bytes_as` skip detection.
- **Branchable errors, not string matching**: `Error::kind` gives an `ErrorKind`.
  `ErrorKind::NoStructure` (the document carries no box tree the
  structure writers can walk — an SVG, whose renderer lays out pages but keeps no tree; also a
  PDF for `write_pdf`) and `ErrorKind::PageOutOfRange`. Every writer that raises them uses the
  same kind and the same text. A sheet name that no sheet has is `ErrorKind::SheetNotFound` in
  `omnidoc` and `omnidoc_xlsx::Error::SheetNotFound` in the XLSX crate. `svg → md` gives
  `NoStructure` and does not write an empty file.
- **A size limit or a budget is `ErrorKind::TooLarge`**, not `Other`: the sheet cell budget of
  an XLSX, XLS, CSV or TSV open (and the reader caps of the XLS file and its streams), the pixel limit of a
  page, the limit of a crop, an SVGZ or an ODF part that decompresses past its cap, a response body
  or a PDF stream over its cap, a HEIF image over the size limits, an image or a package that the
  output format cannot hold. A corrupt file stays `Other`.
- **No cancellation.** The Rust API has no context, token or deadline: an open, a raster or a
  conversion cannot be cancelled (owner decision; see "Cancellation" in
  [docs/port/PORTING.md](docs/port/PORTING.md)). The Go `WithContext` option is not ported. The
  HTTP loader keeps its time limit of 30 s for each request.
- Every opener stamps `Document::format`. Generic `convert`/`convert_file`/`Document::write`
  dispatch any valid input→output pair. `convert` and `convert_file` check the pair with
  `can_convert` before any layout; `convert_file` writes through a buffer and gives a flush
  error only when the conversion succeeded. Same-format conversion is a deliberate
  `ErrorKind::SameFormat`, and only on the generic path. PNG/JPEG/WebP are output formats via
  `Document::write_image`/`encode_image`: convert-to-image writes one page (`ImageOptions::page`), and multi-page goes through CLI `%d`
  fan-out. SVG is both an input and an output format (`write_svg`), sharing the image path's
  one-page-per-file shape and `%d` fan-out. The CLI is `convert <in> <out>` with `--from`/`--to`, and all subcommands share one
  detection-based opener — so rasterize does not assume unknown extensions are PDF, and
  `--print` applies print media. A new format lands by flipping its capability bit and
  adding one match arm in `open_detected`/`Document::write`.

**Markdown + plain-text input** (`crates/omnidoc/src/markdown.rs` via `comrak`,
`crates/omnidoc/src/frontends.rs`):

- Both `.md` (CommonMark + GFM: tables, strikethrough, task lists, autolinks, raw-HTML
  passthrough) and `.txt` (escaped `<pre>` + `pre-wrap`; hard line breaks preserved, long
  lines soft-wrap, and.txt→.md is a lossless fenced block) open through the HTML pipeline
  via `Document::open`/`open_bytes` (or `open_as` with `Format::Markdown`/`Format::Text`). Every `OpenOptions` setting applies, and md→md round-trips are a
  fixed point. Detection is extension-only, with no content magic — the hint step outranks
  HTML sniffing by design. Landed with a cross-cutting inline-core fix: empty forced lines
  (blank lines in pre/pre-wrap/pre-line) now get a CSS strut height instead of collapsing
  (`crates/inline` shape/break). All prior goldens stayed byte-identical.
- **Bounded block nesting** (`MAX_BLOCK_NESTING`, 1024 markers per line; `ErrorKind::TooDeeplyNested`):
  a Markdown block parser can be quadratic in the containers opened on ONE line (measured on the
  former Go parser: 50,000 `- ` markers
  take 10.8s, and 200,000, a 400 KB file, never finish). It is DEPTH that costs, not size: the same
  50,000 items spread over 50,000 lines parse in 79ms, so the bound is per line rather than a
  document-size cap that would reject large legitimate files. A linear pre-scan counts the leading
  marker run and declines the source before the parser sees it. Fenced code blocks are skipped — a
  README showing example Markdown inside ``` opens no containers, and costs 238µs rather than
  seconds.

**DOCX writer** (`crates/omnidoc/src/write/docx.rs`, `Document::write_docx`, `DocxOptions`, CLI `convert.. out.docx`):

- Everything →.docx: HTML, Markdown, text, and PDF via extraction. It is a box-tree STRUCTURE
  writer — boxwalk-based like the Markdown one, and not layout-faithful — emitting native Word
  constructs chosen so our own reader round-trips them: HeadingN pStyles (plus rPr scale),
  direct-rPr emphasis, `w:hyperlink` + External rels, Quote/CodeBlock/HorizontalRule styles (the
  reader maps the latter two to pre/hr, and `w:rStyle` is now parsed so CodeChar marks inline code),
  one-paragraph code blocks via `w:br`, per-instance ordered-list numbering, and deterministic OPC
  output. Backed by a round-trip parity matrix (HTML→docx→md ≡ HTML→md), reopen-verified units, and
  a `docxout-basic` golden. Landed with a cross-cutting lowering fix: consecutive DOCX list
  paragraphs now group into nested list-container boxes, so mixed bodies no longer drop non-list
  content from Markdown/HTML conversion and nested lists keep their depth. Tables ship natively —
  `build_occupancy_grid` → `w:tbl`/`gridSpan`/explicit `vMerge` chains, per-cell
  borders/shading, and `tblHeader` rows, with a lowering addition marking header-row cells bold so
  headers round-trip; captions become a bold Caption style. Images embed as deduped media parts and
  `wp:inline` drawings (PNG, JPEG and GIF as they are; HEIC and WebP written as PNG), fetched
  through the resource loader of the source document. A `data:` image needs no loader, so it
  embeds also for a document with no loader (HTML opened from bytes); another image with no
  loader degrades to alt text plus a log. Characters that XML 1.0 does not allow are dropped
  from the package parts. The writer builds an `omnidoc_docx::Document` and writes it with
  `to_bytes`.

**CSV/TSV input + output** (`crates/omnidoc/src/frontends.rs`, `crates/omnidoc/src/write/csv.rs`,
`Format::Csv`/`Format::Tsv`, `Document::write_csv`/`write_tsv`, `CsvOptions`):

- Input: a port of the Go `encoding/csv` rules (lazy quotes, ragged rows padded, BOM/CRLF) becomes an HTML table
  with the first row as header, through the reflow pipeline. The padded table (rows x the
  widest row) counts against the sheet cell budget (`OpenOptions::sheet_cell_budget`), checked
  before the padding. CSV and TSV are distinct formats, so
  csv ⇄ tsv are real conversions; detection is extension-only. Output: a tables-only structure
  writer over the boxwalk occupancy grid. Spans are duplicated (the GFM strategy), multiple tables
  are blank-line separated, prose is dropped and logged, and table-less documents produce empty
  output plus a loud log. That writer is what makes **PDF → CSV table extraction** work through the
  existing lattice/stream recognizer. A field is quoted, as in Go `encoding/csv`, when it holds
  the separator, a quote, a line end, a leading white space, or `\.`.

**XLSX input** (`crates/xlsx`, the public crate `omnidoc-xlsx`: `Workbook::open`/`open_bytes`; frontend
`crates/omnidoc/src/xlsx.rs`, `Format::Xlsx`):

- Read-only cached-value extraction, with no formula evaluation. Covers an OPC container
  (`crates/zip`, with the XML of `quick-xml` and `crates/xml`), shared and
  rich strings, styles (bold/italic/fill/alignment), dates via builtin plus heuristic numFmt codes
  against the 1900 (Lotus-leap-safe) or 1904 epoch, General/percent number rendering, and
  `mergeCells` → native spans. Hidden sheets are skipped, but hidden rows and columns still render
  because they are view state, not data. Visible sheets become `<h2>`-headed ruled tables through
  the HTML pipeline, and a bold first row becomes the header row via the writers' existing
  detector. ZIP detection is generalized to an OPC classifier: `word/`→DOCX, `xl/`→XLSX.
- **Sheet selection** via the `OpenOptions::sheets(names)` open option and the repeatable,
  comma-separated `convert --sheet` CLI flag: render only the named worksheets, in the given order,
  instead of every visible sheet. A single selected sheet drops its heading, an explicitly named
  hidden sheet renders, and an unknown name fails with `ErrorKind::SheetNotFound`. `sheets` is an
  option of `OpenOptions` and stays inert for non-XLSX inputs.
- **Sparse cells**: `Sheet::cells` is a `Cells` (`crates/xlsx/src/cells.rs`). It keeps the cells
  of the file, plus one blank cell for each row or column style and one for the rest of the used
  range. A sheet of one cell at XFD1048576 is one cell, so the XLSX and XLS readers have no cap on
  a used range.
- **Sheet cell budget** (`OpenOptions::sheet_cell_budget`, XLSX, XLS, CSV and TSV input): the
  most cells that the rendered sheets may lay out, summed over the sheets. The frontend writes
  each place of a used range as a bordered `td`, so the count is the count of laid-out cells, not
  of cells with content. Over the budget, the open fails before the layout with the
  `GridTooLarge { rows, cols, limit }` error of the reader (`omnidoc_xlsx::Error` or
  `omnidoc_xls::Error`; for CSV and TSV, `omnidoc_xlsx::Error` as the source of "read CSV" or
  "read TSV"): the used range of the sheet that passed the budget, and the budget. The areas of
  the merges of the sheets (each clipped to its used range) are a second sum against the same
  budget, checked before a place of a merge is written: a valid sheet's merges cover its range
  once at most, so only a sheet with overlapping merges passes it. The default is
  `omnidoc_xlsx::MAX_GRID_CELLS` (2^23 cells); the fuzz targets set 3 000.

**XLSX output** (`crates/omnidoc/src/write/xlsx.rs`, `Document::write_xlsx`, `XlsxOptions`, `convert.. out.xlsx`):

- A tables-only writer sharing `collect_tables`/`cell_plain_text` (`boxwalk.rs`) with the CSV writer. It emits one
  worksheet per table with caption-derived names (sanitized, unique, at most 31 UTF-16 units, the
  Excel limit; an apostrophe at an end and control characters are removed), native
  `mergeCells` spans, a bold header xf that the reader's header detector picks up so headers
  round-trip, inlineStr and numeric cells, and deterministic OPC. Clean numbers stay numbers, which
  makes csv→xlsx→csv byte-identical, while `007` stays text. The text `NaN`, `+Inf` and `-Inf`
  stays text. A merged range is written only when its cell has all the slots of its rectangle, so
  merged ranges never overlap. Table-less documents write one empty
  sheet plus a loud log. The writer writes the package itself (not through the `omnidoc-xlsx`
  editor). v1 punts: alignment/fill write-back, typed date cells.

**Compound File Binary reader** (`crates/cfb`, the OLE2 container of legacy `.xls`/`.doc`/`.ppt`):

- In memory. Reads the v3 (512-byte) and v4 (4096-byte) sector layouts, the header DIFAT
  and the DIFAT chain past 109 FAT sectors, the FAT, the mini FAT and mini stream (streams under
  4096 bytes), and the directory red-black tree. Streams are found by path, case-insensitively.
  A cyclic chain, a cyclic sibling link, a sector past the end of the file, or a stream larger than
  its chain or than the 256 MiB cap gives a corrupt-file error, never a hang or a panic. An unpadded last
  sector is accepted.

**XLS input** (`crates/xls`, the public crate `omnidoc-xls`: `open`, `open_bytes`, `is_xls`; frontend
`crates/omnidoc/src/xlsx.rs`; `Format::Xls`, `convert list.xls..`):

- Reads legacy Excel workbooks — BIFF8 (Excel 97–2003) and BIFF5/BIFF7 (Excel 5.0/95, byte
  strings decoded through the `CODEPAGE` record) — from the `Workbook` or `Book` stream of a
  compound file, into the same `omnidoc_xlsx::Workbook` model the XLSX reader returns, so one code path reads
  both. BIFF2–4 give `Error::UnsupportedVersion`; a `FILEPASS` record gives `Error::Encrypted`; a
  compound file without a workbook stream gives `Error::NotXls`. The code pages are
  `charmap.rs` (generated) and `encoding_rs`.
- Records: `BOF`/`EOF` (embedded chart substreams skipped), `BOUNDSHEET` (names, hidden/very
  hidden; chart sheets as empty sheets, VBA modules dropped), `SST` with `CONTINUE` (strings split
  mid-characters with the compressed/UTF-16 switch, rich-text and phonetic blocks skipped),
  `LABELSST`, `LABEL`, `RSTRING`, `NUMBER`, `RK`, `MULRK`, `BOOLERR`, `FORMULA` (cached number,
  string via the following `STRING`, bool, error, empty), `BLANK`, `MULBLANK`, `MERGEDCELLS`,
  `DATEMODE`, `CODEPAGE`, `FORMAT`, `XF`, `FONT`, `PALETTE`, `ROW`, `COLINFO`, `DEFCOLWIDTH`,
  `STANDARDWIDTH`, `DEFAULTROWHEIGHT`, `WINDOW2`, `PANE`, `SHEETEXT`.
- Cells: the dense padded grid, `text` through the number format with the formatter shared with
  the XLSX reader (`omnidoc_xlsx::numfmt`), so a number and a format code give the same `text` from
  either format; a date-coded number is `Value::Date`. Each cell carries its resolved `style` (font,
  fill, borders, alignment, number format, protection, palette colours as RGB); `style_id` is the
  BIFF XF index (style and cell XFs share one table). Padding cells take the row format, else the
  column format, else XF 15.
- Sheet facts: merges, row heights and hidden rows, column widths and hidden columns, default
  row height and column width, frozen panes, hidden gridlines, tab colour.
- Not read (BACKLOG L1–L4): formula source text (`Cell::formula` is empty), defined names,
  hyperlinks, notes, conditional formats, autofilters — skipped silently, as the reader has no
  logger. Number formats beyond dates and percents show as General, as in the XLSX reader.
- The cells are sparse, as in the XLSX reader, so the reader has no cap on a used range. The
  omnidoc open caps the cells that it lays out with `OpenOptions::sheet_cell_budget` (see XLSX
  input), and over the budget fails with `Error::GridTooLarge { rows, cols, limit }`, so a small
  file cannot force a huge grid.
- `detect_format`: a compound file with a `Workbook`/`Book` stream is `xls`; a readable compound
  file without one (`.doc`, `.ppt`) is unknown even when named `.xls`; a damaged one falls back
  on the extension so the reader reports the damage. `.xls` extension, `--from xls`, and
  `application/vnd.ms-excel` map to `Format::Xls`. Input only; every output converts from it.

**Stream + MIME input surface** (`crates/omnidoc/src` `format.rs`/`document.rs`, first tinycld-adoption PR):

- `Format::from_mime`/`Format::mime` strip params and case-fold. Explicit-Unknown pins cover legacy
  binary Office — never the OOXML cousins — plus HEIC *sequences*, zip, and octet-stream.
  Unlisted `text/*` maps to `Format::Text`,
  with `text/rtf` excepted. The
  `Document::open_reader` stream entry point is fully buffered. `MarkdownOptions::max_bytes` is a
  cap on text output at a character boundary, for search-index extraction. The capability gate for hosts is
  `Format::from_mime(mt).valid_input()`.
- **No cancellable render.** The Go `WithContext` option, the context of `OpenReaderAs`, and the
  cancellation checks in shaping, layout and rasterization are not ported (owner decision; see
  "Cancellation" in [docs/port/PORTING.md](docs/port/PORTING.md)). An open or a raster runs to
  its end. Add a cancel token when a Rust caller needs it.

**DOCX reader fidelity — the public-model PR 1/3** (`crates/docx`, the public crate `omnidoc-docx`:
`Document::open`/`open_bytes`; a supported read+write document model consumed externally by tinycld/text):

- New model coverage: tracked changes (w:ins/w:del as `ParaChild::Revision` containers, `w:delText`,
  rPr/pPr/tcPr `*Change` before-states, cellIns/cellDel), comments (part, range markers, and
  reference runs, with markers inside hyperlinks hoisted outward), endnotes (a `Notes` container
  with a public `by_id` and a shared footnote/endnote parser), drop-cap frames, anchored-drawing
  wrap facts, `Border` style names, paragraph-attached section properties, a numbering restructure
  (`abstract_nums`/`instances`/`start`/`start_at`), run shading, `Relationship::kind`, `Hyperlink::target`
  resolved at parse, `Style::name`, and `Document::extra_parts` holding customXml verbatim. Rendering
  pins: revisions render the FINAL state ("No Markup"), comments stay invisible, and the drop cap
  degrades. Rendering upgrades: endnote markers, run shading, list start/override seeding, and
  anchored square-wrap images as CSS floats.

**DOCX model writer — the public-model PR 2/3** (`crates/docx/src/write.rs`: `Document::to_bytes`/`save`):

- No cancellation: the reader and the writer take no context (see "Cancellation" in
  [docs/port/PORTING.md](docs/port/PORTING.md)).
- A full-vocabulary deterministic OPC emitter in the `omnidoc-docx` crate itself:
  schema-ordered props, rels preserved with structural/hyperlink rels allocated, tabs/delText/
  xml:space mirrored, a Word-complete drawing scaffold, and zero section properties falling back to
  Letter defaults. `ErrorKind::InvalidDocument` hard-fails rather than dropping content; a
  package larger than 4 GB gives `ErrorKind::TooLarge` (the ZIP writer has no ZIP64). Adds
  `default_styles()`/`Document::add_image` constructors, and the crate doc declares the vocabulary plus an
  additive-only stability promise. The relationships part has a total order: the numbered ids
  `rIdN` by number, and the other ids before or after them as text. Characters
  that XML 1.0 does not allow (C0 controls) are dropped, so the package is always well-formed
  XML (the Go writer wrote them). The Parse∘Write ≡ id round-trip contract holds.

**XLSX reader enrichment — calc-adoption PR 1/5** (`crates/xlsx`):

- An additive structured read surface. `Cell::value` is typed `Value::Empty`/`String`/`Number`/`Bool`/`Date`/`Error`,
  with dates going through the shared serial logic. `Cell::formula` EXPANDS shared formulas per
  member via a lexical A1 shifter: anchors stay fixed, literals and sheet names are opaque, and "("
  marks a function call. `Cell::style_id`/`Cell::style` carry the full
  font/fill/alignment/border-with-diagonal/numFmt/protection vocabulary, and Color keeps rgb OR
  indexed OR theme+tint. Sheet facts cover the visibility enum, tab color, frozen panes, sparse row
  heights, row styles, col widths, and defaults. Also workbook `date1904` + `defined_names`, 1-based
  coordinate helpers (`cell_ref`, `parse_cell_ref`, `column_name`, `parse_range`), and the complete builtin numFmt id table. The display path stays
  byte-identical: `text` is untouched and the formatter keeps its subset.

**XLSX preservation-first editor core — calc-adoption PR 2/5** (`crates/xlsx/src/edit/`: `File::edit`/`File::new`/`File::save`):

- No cancellation: the reader and the editor take no context (see "Cancellation" in
  [docs/port/PORTING.md](docs/port/PORTING.md)). `File::edit` only indexes
  the package (parts parse lazily on access).
- Open-mutate-save under the strongest preservation contract. Untouched parts copy byte-verbatim at
  the zip layer (`crates/zip` writer), so a no-op edit+save is part-for-part byte-identical and reads never dirty
  anything. Dirty parts re-serialize through the DOM of `crates/xml` (`omnidoc_xlsx::dom`):
  unknown elements, attrs, and prefixes survive in order, DOCTYPE is rejected, and
  parse→serialize→reparse gives an equal tree. Sheet ops cover add/delete/move/rename and
  visibility with last-visible guards, plus tab color. Typed cell writes on `SheetEdit` are `set_string` (inlineStr),
  `set_number`, `set_bool`, and `set_date` with xf-clone date-format ensuring, alongside an ATOMIC
  `set_formula(src, cached)`. `clear_cell` keeps style, `cells` iterates, and merges, frozen panes,
  dimension, row heights, and col widths all range-split. A stale calcChain is dropped on the first
  value edit — part, CT, and rel. Saves are deterministic; the editor uses
  1-based coordinates.

**XLSX style read-modify-write — calc-adoption PR 3/5** (`crates/xlsx`, `SheetEdit::patch_cell_style`):

- The patch-not-replace overlay contract. `StylePatch` has an optional value for each leaf — fonts, fills,
  alignment, borders with a clear, numFmt, and empty-string clears — and applies by CLONING the cell's xf
  plus its font/fill/border records and editing nodes. Unmodeled facets therefore ride along:
  diagonal borders, indent, rotation, protection, theme colors, and unknown children such as font
  `scheme`. Records dedupe semantically (equal XML trees). numFmt patterns
  reuse builtin ids deterministically, then reuse custom codes, and otherwise allocate ≥164. Adds
  whole-style `set_cell_style`, row-style variants (`patch_row_style`, `set_row_style`,
  `clear_row_style`), column styles (`set_col_style`, `clear_col_style`), and memoized `cell_style` reads.

**RTF input** (`crates/omnidoc/src/rtf.rs`, `Format::Rtf`, `convert in.rtf..`):

- A dependency-free tokenizer and converter producing HTML through the reflow pipeline. It handles
  paragraph and character formatting with 0-toggles, font and color tables, alignment and indents,
  cp1252 plus `\uN`/`\ucN` escapes, hyperlink fields, `\trowd` tables, `\pngblip`/`\jpegblip`
  pictures as data: URIs (other picture types are logged and skipped), and `\paperw`-family page
  geometry lowered to `@page`. The degrade story is the RTF resilience rule: unknown words are
  skipped and unknown `{\*}` destinations ignored. Wiring: `{\rtf` magic, `.rtf`, MIME rows
  flipped, and the input capability bit. Landed with a cross-cutting engine fix — **data: image
  URIs decode without a resource loader**, because `omnidoc_resource::load_data_url` short-circuits the image
  cache, which is the browser rule. Text is bytes: a document in UTF-8 reads correctly, and
  `\ansicpg` is not read. The log messages go to `OpenOptions::logf`.
- **Robust against bad input** (the port does not copy these Go defects): a control-word
  parameter saturates at the limit of `i64`; a `\u` value out of the range of a character is
  U+FFFD; `\binN` data is skipped (in a picture, it is the picture data); the `\u` alternative
  characters are skipped in each destination; a font name is escaped in the `style` attribute;
  `HYPERLINK \l` (a bookmark) is plain text.
- **Bounded list nesting** (`MAX_LIST_LEVEL`, 64): the HTML emitter opens one `<ul>`/`<ol>` per
  `\ilvl` level, so an unbounded value is an unbounded write rather than a deep list — a 34-byte
  document with `\ilvl2000000000` never finished, and `\ilvl100000` turned 30 bytes into 1.4 MB of
  markup. RTF allows levels 0–8 and Word exposes nine, so the clamp cannot reach a real document.

**RTF output** (`crates/omnidoc/src/write/rtf.rs`, `Document::write_rtf`, `RtfOptions`, `convert.. out.rtf`):

- Everything →.rtf, through a box-tree STRUCTURE writer that is boxwalk-based in the Markdown/DOCX
  shape, with mappings chosen so our own reader round-trips them. Block semantics ride on
  stylesheet names — `\sN` "heading N" plus `\outlinelevel`, and Quote/CodeBlock/HorizontalRule —
  and the reader now parses the stylesheet and maps the names back, which also upgrades real Word
  files. Lists use `\ls`/`\ilvl` plus a literal `\pntext` marker, and the reader now captures those
  markers into nested `<ul>`/`<ol>`. Inline code rides on the monospace font, which the reader maps
  back to `<code>`. Also HYPERLINK fields, `\trowd` tables with `\trhdr` header rows that the
  reader turns into `<th>`, spans DUPLICATED into covered slots (the GFM strategy, so
  round-tripped grids match direct conversion), captions as a bold line, `\pict` png/jpeg (data:
  URIs embed loaderless and round-trip byte-identically; GIF, HEIC and WebP are decoded and
  written as PNG by `write/imageconv.rs`), and `\uN?` escapes including surrogate
  pairs. The blocks of a table cell are separated by `\line`, as `<br>` in HTML. Output is
  deterministic. RTF is in the convert matrix as input AND output.

**PPTX output** (`crates/omnidoc/src/write/pptx.rs`, `Document::write_pptx`, `PptxOptions`, `convert.. out.pptx`):

- Everything →.pptx, through a box-tree STRUCTURE writer. Every `<h1>`/`<h2>` starts a new slide with
  that heading as the title placeholder, and the following blocks become the body: text box
  paragraphs, `buChar`/`buAutoNum`+`lvl` lists, native `a:tbl` with `gridSpan`/`rowSpan` plus
  `hMerge`/`vMerge` continuations, and `p:pic` media parts with loaderless data:-URI embedding.
  Logged degrades: h3–h6 become bold paragraphs, quote and code flatten, links drop their targets,
  and hr is skipped. OPC output is deterministic. PPTX is in the convert matrix as input AND
  output. A nested-list `<ul>` opens INSIDE its parent `<li>`, so the structure writers keep
  nested items.
- Table cells: each block of a cell with inline content is its own paragraph; a picture in a
  cell is written after the table; a span is given only to a cell that has all the slots of its
  spans, so merges never overlap (its other slots are empty cells). A very large image extent
  saturates; it does not wrap to a negative value. The Go writer had these defects; the port
  does not copy them.

**EPUB output** (`crates/omnidoc/src/write/epub.rs`, `Document::write_epub`, `EpubOptions`, `convert.. out.epub`)
— **completes the any⇄any table: every format is both an input AND an output** (fifteen today, with HEIC the one input-only addition since):

- Deterministic EPUB 3 built ON the HTML writer, since content documents ARE XHTML: an
  XHTML mode self-closes voids, and an image hook (`image_src`) rewrites srcs during
  serialization. The package carries a stored `mimetype` first entry (`omnidoc_zip::Writer::add_stored`), container.xml, an OPF (title
  from the option, else the first `<h1>`, else "Document"; fixed dcterms:modified), and a
  `nav.xhtml` TOC. Chapters split at `<h1>`, and a heading-less document becomes one chapter.
  Images land as deduped manifest items via the loader seam, while data: URIs stay inline and
  round-trip verbatim. Each chapter is written from a new container box that holds the blocks
  of the chapter. The bodies have no character that XML does not allow. EPUB is in the convert
  matrix as input AND output.

**DOCX writer unification** (`crates/omnidoc/src/write/docx.rs` → `omnidoc_docx::Document::to_bytes`) — the public-model
PR 3/3:

- The box-tree walk of the DOCX writer BUILDS an `omnidoc_docx::Document` — `default_styles`/`add_image` plus model
  paragraphs, runs, hyperlinks, tables, and drawings, with parse-shaped runs — and serializes via
  `to_bytes`. That leaves ONE OPC emitter for the repo. Model fields carry each fact: `ParagraphProps::borders` (w:pBdr, so HorizontalRule keeps its visible rule),
  `NumLevel::indent_left`/`hanging` for per-level list indents, and `TableProps::layout_fixed`.
  A linked image survives the round trip BESIDE
  its link group (the reader does not drop drawings inside w:hyperlink).

**PPTX input** (`crates/omnidoc/src/pptx.rs`, `Format::Pptx`, `convert deck.pptx..`):

- A hand-rolled PresentationML reader covering visible slides' shape trees: text frames with
  level, bullet, and alignment plus run b/i/sz/color, pictures, and spanned tables. Frames resolve
  through slide→layout→master placeholder inheritance, and hidden slides are skipped. Animations,
  SmartArt, and themes are out of scope, though content still extracts. The frontend renders one
  fixed-size page per slide with absolutely positioned frames, pictures as data: URIs, titles as
  h2, and bullets as nested ul/ol with kind-switch handling; shapes are ordered title-first and
  top-down for the structure writers. `classify_opc` knows ppt/; `.pptx`/`.pptm` are recognized;
  the presentationml MIME row is set; and the input capability bit is set.

**EPUB input** (`crates/omnidoc/src/epub.rs`, `Format::Epub`, `convert book.epub..`):

- A container reader: container.xml leads to the OPF for title, manifest, and spine, skipping
  `linear="no"`; EPUB 2 and 3 both go through the spine, and NCX is ignored. Spine documents' body
  markup concatenates in reading order, with each chapter getting `break-before: page` when
  paginated, alongside collected package CSS and inline styles. Images, fonts, and linked CSS
  resolve from the container through a loader adapter following the OPF-directory layout every
  real-world book uses; the dir-loader default is skipped so the container loader wins. DRM
  (META-INF/encryption.xml) is refused with the error "epub: encrypted (DRM-protected) books are
  not supported". Detection uses the OCF
  `mimetype` zip entry in `classify_opc` and `.epub`; the MIME row and the input capability
  bit are set.

**PNG/JPEG input — images as documents** (`crates/omnidoc/src/frontends.rs`, `Format::Png`/`Format::Jpeg`):

- The any⇄any principle applied to the image formats. An image opens as a single page exactly its
  pixel size, with the format stamped from the actual encoding via the header readers
  (`crates/omnidoc/src/image_config.rs`) and the pixels
  embedded as a data: URI through the reflow pipeline. image→PDF fills the page edge to edge,
  image→JPEG transcodes, markdown carries a data: URI, and plain-text and tables-only
  outputs are empty by design. png→png stays `ErrorKind::SameFormat`.
- image→image keeps the source pixel size: with no `RasterOptions::dpi` (none, or not above 0) and
  no largest raster, the page of an image document (one point for each pixel) rasterizes at 72
  dpi, so a W×H input gives a W×H output (the CLI sets no default dpi itself). A PNG or WebP
  target at that size encodes the decoded source pixels with no raster (straight alpha), so each
  pixel, a translucent one too, is exact. A JPEG target is rasterized on the white page. An
  explicit `dpi`, largest raster or background wins; with a set `dpi` a source that has alpha is
  rasterized on a transparent background for PNG/WebP (an opaque source keeps the white page).
  Other inputs keep 150 dpi on white. `Document::image_pixels` and `image_pixels_pages` make this
  choice for `write_image` and the CLI. A page size of the caller does not apply to an image
  input. EXIF orientation is not applied (as before).

**HEIF/HEIC input — in-tree HEVC intra decoder** (`crates/heif`, the crate `omnidoc-heif`; `crates/hevc`):

- A from-scratch, in-tree HEVC intra-only decoder sitting beneath a HEIF container layer. The
  decoder covers CABAC, all 35 intra modes, residual coding with sign hiding, deblocking, SAO, and
  WPP plus tiles — the full toolset real HEIC encoders emit — for Main/Main 10/Main Still, 4:2:0,
  8/10-bit. The container layer handles grids of tiles, auxiliary alpha, irot/imir/clap, and nclx
  colour. It is bit-exact against reference decodes on a 42-fixture corpus. WPP rows, tiles and
  the tiles of a grid decode in series (the Go decoder ran them in parallel; the output is the
  same). `.heic`
  is a document input, works inside HTML/EPUB `<img>`, and transcodes to PNG inside
  DOCX/PPTX/RTF/EPUB outputs (`crates/omnidoc/src/write/imageconv.rs`). Image *sequences* (msf1) and AVIF stay
  refused.

**WebP input + output** (decode with `image-webp`, in `crates/layout-css/src/images.rs` and
`crates/omnidoc/src/write/imageconv.rs`; encode with the lossless encoder of `image-webp`, in
`crates/omnidoc/src/image_out.rs`):

- Still WebP decodes everywhere the other raster formats do. `.webp` is a document input
  (`Format::WebP`, MIME `image/webp`), content-first `detect_format` recognizes it by magic — the RIFF
  `WEBP` form type, so WAV/AVI stay unknown — it works inside HTML/EPUB `<img>` by content type or
  by sniffing, and it transcodes to PNG inside DOCX/PPTX/RTF/EPUB outputs (`write/imageconv.rs`).
  Lossy VP8, lossless VP8L, and the extended VP8X container with an alpha plane are all covered.
  A lossy image gives the pixels of the Go decoder (the Y, U and V planes are converted with the
  Go formula and the nearest chroma sample).
- **Animated WebP is reported as unsupported, not as broken.** The image frontend and the image
  decoder of the layout read the animation flag of the VP8X container and give the error
  "webp: animated images are not supported".
- **Output is lossless VP8L**, wired as a full image target: `convert`/`Document::write_image`/`encode_image`
  to `Format::WebP`, the CLI's `rasterize --format webp`, and any `.webp` output path, which also
  infers the `rasterize` subcommand. A side above `WEBP_MAX_DIMENSION` (16383 pixels) is a clean error,
  not a truncated file.
- **WebP output is a PNG-class target, not a JPEG-class one.** The encoder is lossless only,
  so a photographic page encoded to WebP comes out much
  larger than a lossy encoder would produce, possibly larger than the equivalent JPEG — ask for
  JPEG when the output needs to be small. `ImageOptions::quality` is a **no-op** for WebP: two
  quality values produce byte-identical output.
- The WebP encoder writes into a buffer, and the buffer is written once, with its error checked,
  so a failed write (full disk, closed pipe) is an error, not a successful encode.
- No animated output: the toolkit rasterizes pages to still images, so a multi-page document
  becomes one file per page through the `%d` fan-out, never one animation.
- `rasterize` takes its encoding from the output extension when `--format` is absent, so
  `--out page.jpg` writes a JPEG, not a PNG under a .jpg name. An
  explicit `--format` still wins.

**XLSX conditional formats + cell notes — calc-adoption PR 4/5** (`crates/xlsx`):

- Conditional formats get one raw-fidelity read path serving the Workbook AND the editor:
  `CfRule` typed fields, a resolved dxf, and a VERBATIM `raw`, so data bars and color scales pass
  through byte-faithfully. `SheetEdit::set_conditional_formats` replaces wholesale — raw rules re-emit verbatim
  with renumbered priorities, while typed rules mint deduped dxfs. For notes, `Comment` (1-based
  A1-space) reads on both views, and `set_comment`/`remove_comment` regenerate the comments part and
  the legacy VML wholesale, wiring rels, content-types, and legacyDrawing on first use. The
  editor reads the current bytes of a sheet's rels, and an original part can be regenerated
  through the dirty machinery.

**XLSX pivots + defined-names write — calc-adoption PR 5/5** (`crates/xlsx/src/edit/pivots.rs`):

- `File::pivot_tables` reads each definition joined with its cache for source and field names.
  `remove_pivot_tables` wipes to a clean slate: parts, rels, workbook caches, and CTs.
  `add_pivot_table` writes a cache with `refreshOnLoad` and empty records, so definitions round-trip
  and values recompute; it does the full wiring in one call and takes axis and value fields by
  source header name, hard-erroring on unknowns. `set_defined_names`/`defined_names` replace and
  read the workbook names, including sheet-local and hidden ones. A deleted part can be
  written again, so remove-then-add works in one session — calc's save shape.
- Pivot layout facts read AND write, so they survive calc's remove-then-add save. The `x="-2"`
  "Values" placeholder is `values_axis`/`values_position`, never an empty-named axis field. The
  reader also honors `dataOnRows`/`dataPosition` when no placeholder element exists and the table
  has two or more values. The writer emits the placeholder only for two or more values, as Excel
  does: where asked, else last on the column axis. `PivotValueField::num_fmt` resolves through the styles part: the dataField's `numFmtId`,
  else the source pivotField's. On write it maps General to 0 and a builtin code to its id with no
  styles part needed. It reuses or allocates a custom id only after every check has passed, and
  `add_pivot_table` checks every part it wires before the first change, so a refused table leaves
  the file unchanged. A style edit on a workbook with no styles part creates one, wired into the
  workbook rels and content types. A "General" format allocates no custom record.
  `PivotTable::axis_sort` carries `sortType` ascending/descending per axis field. `PivotTable::location_info` (a `PivotLocation`) carries the
  `<location>` offsets and page counts. They describe the layout as read, so a caller that
  changes the fields sets it to `None`. The data, row-header, column-header, grand-total, missing, and error captions
  (with the `showMissing`/`showError` flags) round-trip too. A bad axis or sort name is a hard error.
- `PivotTable::cache_fields` keeps the cache's source-column names. A read fills them from the
  database fields; a calculated or grouping field (`databaseField="0"`) is left out, so a re-add
  of such a pivot still works. `add_pivot_table` names each column by its header's display text,
  but it keeps the producer's name while that name still names the header: the same text, the text
  plus a repeat count, or the same date or number in another format. So a re-add keeps Google's
  `12/6/24` and `" 2"`, a renamed header takes its new text, and a resized source range is
  harmless. A numeric header is not an anonymous field name. Repeats are numbered left to
  right, so cache names stay unique, and a source with 20 blank-looking headers does not write 20
  cache fields named `" "`. Checked against calc's real Google Sheets export: both pivots survive
  remove-then-add with every cache name unchanged.

**XLSX sheet view, autoFilter, hyperlinks, default font** (`crates/xlsx`, requested by tinycld calc):

- `Sheet::hide_grid_lines` (first `sheetView` has `showGridLines="0"`; the default shows them) and
  `SheetEdit::show_grid_lines`/`set_show_grid_lines`.
  Showing removes the attribute on every view; hiding creates the view when absent. Panes,
  selections, and other attributes stay, and a no-op leaves the part byte-verbatim.
- `Sheet::auto_filter` / `SheetEdit::auto_filter` share one raw-fidelity parse. `AutoFilter::ref` has its `$`
  anchors stripped. Each column reads typed: value list with blank and date groups, custom
  (AND/OR, default operator `equal`), top10, dynamic, color (dxf resolved), and icon. A verbatim
  `raw` per column and verbatim `extra` children (`sortState`, `extLst`) pass through.
  `set_auto_filter` replaces the filter. A raw column re-emits verbatim (with `colId` restamped)
  only while its typed fields still match what `raw` encodes, so a typed edit is never lost. Typed
  columns synthesize, and a color filter mints a deduped dxf. A `col_id` outside the range or used
  twice is refused, as is a column with two filter kinds or a custom criterion
  with other than one or two comparisons. A date group always writes the required `year` and
  `dateTimeGrouping` (derived from the deepest part set). The hidden sheet-local
  `_xlnm._FilterDatabase` name follows: set to the quoted, absolute range, or removed with `None`.
  Only that one `definedName` is touched. `None` on a sheet with no autoFilter changes nothing,
  so an Advanced Filter's database name survives. Removing a filter also clears `sheetPr
  filterMode`. A write that changes nothing leaves the part byte-verbatim. Row visibility is not
  recomputed: rows a removed filter hid stay hidden, because the file does not say which hidden
  rows it hid.
- `Sheet::hyperlinks` / `SheetEdit::hyperlinks` resolve `r:id` through the sheet rels. External
  targets stay verbatim in the rels reader; they are not joined as part paths.
  `set_hyperlinks` replaces the set wholesale. It drops only hyperlink relationships, adds one
  `TargetMode="External"` relationship per URL, and keeps `location`/`display`/`tooltip`. Writing
  back the links just read is a no-op. A URL is stored with the characters a URI may not hold
  (space, controls, quote, angle brackets, backslash, caret, backtick, braces, pipe)
  percent-escaped, as Excel stores it, and reads back in that form. One longer than Excel's 2079
  characters is refused, and a link with no URL and no location is an error. Both
  views read a hyperlink target as written, even without `TargetMode`. ISO-strict sheets resolve,
  and a rewrite keeps the strict relationship type. A corpus test writes back every sheet's
  gridlines, filter, and links as read and requires every part unchanged — calc's save loop.
- Relationship-id attributes declare their namespace. A sheet the editor created has no
  `xmlns:r`, so every
  `r:id` the editor writes (sheet, pivot cache, legacy drawing, hyperlink) reuses the bound
  prefix, transitional or strict, or declares one; `set_comment` never writes `legacyDrawing`
  with an unbound `r:` prefix.
- Defined names retain their additional XML attributes when a named range is read,
  edited and written back, including comments, function flags and extension attributes.
- `File::move_sheet` and `File::delete_sheet` keep sheet-local defined names on their sheet: `localSheetId`
  follows the move, and a deleted sheet's local names go, as in Excel. Every `workbookView`'s
  `activeTab` and `firstSheet` follow the same way. A deleted active tab passes, as in Excel, to the
  next visible sheet (the previous one when none follows), which also gets `tabSelected`.
  `SheetEdit::set_name` rewrites the sheet's own built-in local names (`_FilterDatabase`, `Print_Area`,
  `Print_Titles`) to the new name, quoted as needed. The rewrite respects reference boundaries and
  skips string literals. Other formulas and names keep the old name (backlog X1).
- `SheetEdit::default_row_height`/`default_col_width` read the sheet defaults (the same values as the
  `Sheet` fields), and `set_default_row_height(pt)`/`set_default_col_width(chars)` write
  `<sheetFormatPr>`. A row height must be above 0 and at most 409 pt, and is written with
  `customHeight="1"`, as Excel does. A width must be above 0 and at most 255 characters. Other attributes stay, and an unchanged value leaves the part
  byte-verbatim. A created `sheetFormatPr` needs the schema's required `defaultRowHeight`. It gets
  Excel's 12.75 for an Arial 10 workbook, else 15 (Calibri 11). That is an approximation for other
  fonts: Excel derives the height from hinted metrics this package does not have.
- `serial_1900`/`serial_from_1900` convert a serial between a `date1904` workbook and the 1900
  system (1462 days), for a 1900-based formula engine. The `serial` of `Value::Date` stays the stored serial.
- Grid padding cells (no `<c>` element) carry the style an empty cell shows in Excel: the row's
  style (`customFormat`), else the column's `<col style>`, else xf 0. `style_id` matches. So
  each cell has a `style`, padding cells too.
- `Workbook::default_font` / `File::default_font()` give the Normal style's font: the
  `builtinId="0"` cellStyle → its `cellStyleXfs` record → fonts, else record 0, else `fonts[0]`. A
  cell font with no `<sz>` or `<name>` resolves to the default font's size and family in
  `Style::font`, as Excel and Google Sheets show it. Differential (dxf) fonts stay sparse.
- `Sheet::default_col_width` is in character units and is never zero. A declared `defaultColWidth`
  is kept verbatim. Otherwise it derives from `baseColWidth` (default 8) per ECMA-376 §18.3.1.81:
  the digits plus 5 px of padding, rounded up to a multiple of 8 px (Microsoft KB 214123), then
  truncated to 1/256. Calibri 11 and Arial 10 give 9.140625, the "8.43" in Excel's UI. The
  widest-digit widths come from a table measured from the font files (Calibri via Carlito,
  Cambria via Caladea, Helvetica, Arial, Times, Courier, Verdana, Tahoma, Georgia, Trebuchet,
  Comic Sans, Roboto, Open Sans, and the Liberation/Arimo/Tinos/Cousine equivalents). An unknown
  family silently uses Calibri's width, because this path has no logger.
- Hidden rows and columns: `Sheet::hidden_rows`/`hidden_cols` (zero-based, `<col>` ranges expanded
  per column) and `SheetEdit::row_hidden`/`set_row_hidden`, `col_hidden`/`set_col_hidden` (1-based).
  They cover rows a filter hid, rows and columns hidden by hand, and collapsed outline groups, all
  of which the file marks `hidden="1"`. A hidden row keeps its `ht` in `row_heights`, and showing
  it keeps the height. `set_col_hidden` splits a covering `<col>` range, so the column keeps its
  width and style and its neighbours keep theirs. A column no range covers is hidden with a new
  `<col>` at the sheet's default width. Showing drops a row or `<col>` element left with nothing
  else to say, and a write that changes nothing leaves the part byte-verbatim. An out-of-range
  row or column returns an error. `set_col_width`/`clear_col_width` split ranges the same way, so a
  width change keeps the column's hidden flag and style. Every split keeps `<cols>` min-ascending.
  Rows a sheet hides by default (`sheetFormatPr zeroHeight="1"`) are not read (backlog X2).

**External office corpus — real-world DOCX/XLSX preservation fixtures**
(`testdata/external/{docx,xlsx}`):

- 24 committed files authored by Word, Mac Office, Excel, and LibreOffice: Apache-2.0 from POI,
  MPL-2.0 from LibreOffice core, and MIT from Open-XML-SDK including an ISO-strict workbook.
  Per-file provenance and license texts live in each dir's README, isolated like the CC-BY-SA PDF
  corpus. Three sweeps cover them: the xlsx preservation contract (pinned feature counts, a no-op
  Edit+Save that is BYTE-IDENTICAL, and edit+reopen), the docx save-cycle contract (the Parse∘Write
  fixed point — the external half this contract always promised), and a full-pipeline
  open/raster/convert smoke. Comment references with id 0 are kept (`RunContent::CommentRef`
  holds the id; both Word and LibreOffice number comments from 0). A bare `<w:ilvl>` without a
  `numId`, which Word's own Subtitle style emits, is kept on write.

**DOCX model — content controls, drawing title, note separators** (`crates/docx`, additive
read+write vocabulary for the tinycld text adoption path):

- **`w:sdt` content controls unwrapped** — block, inline, and nested structured-document-tag
  wrappers now have their `w:sdtContent` parsed transparently, as if the wrapper were absent, so
  the inner text, tables, and lists survive parsing instead of being silently dropped. Empty and
  unbound controls drain cleanly and contribute nothing.
- **`Drawing::title`** — `wp:docPr@title` is parsed and written, kept distinct from
  `@descr`/`description` because Word's alt-text dialog exposes both.
- **`RunProps::highlight_name`** — the raw `w:highlight` name, such as `darkGreen`, is preserved so a
  consumer can apply its own palette; the writer prefers it over remapping the resolved RGBA.
- **`VerbatimChar`** character style in `default_styles()` — the pandoc/HTML-export inline-code
  synonym of `CodeChar` that other tools recognize on read.
- Footnotes and endnotes preserve each explicit `w:type` by note ID, including
  `separator`, `continuationSeparator`, `continuationNotice`, and `normal`. A note that
  omitted the attribute keeps it omitted. `RunContent::NoteSep` preserves the
  `<w:separator/>` and `<w:continuationSeparator/>` marks inside the note body.
- **val-less `<w:u>` fix** — a bare `<w:u w:color=../>`, Word's shorthand for single underline, now
  reads as underline-ON, not underline-off.

**Page geometry + fit-within raster sizing** (`crates/omnidoc/src/document.rs`, CLI `--max-width/--max-height`):

- `Document::page_size(i)` reports points, post-/Rotate for PDF, so it is always the rendered aspect.
  `RasterOptions::max_width_px`/`max_height_px` give fit-within-box sizing, resolved per page to a
  concrete DPI above the backends. Painting is untouched: fit ≡ explicit-DPI, pixel-identical and
  test-pinned, with ceil-safe exact fits. Alongside the box, DPI becomes a resolution CEILING —
  zero fills the box, upscaling vector-sharp, while a positive value gives downscale-only
  thumbnails. CLI flags land on `rasterize` and `convert` image output, where an unset `--dpi`
  means pure fit (the flag parser records which flags were set).

**Exact-size cropping incl. classical saliency** (`crates/omnidoc/src/crop.rs`, module `omnidoc::crop`;
`ImageOptions::crop`, CLI `--crop/--crop-size`):

- Fit-within sizing preserves aspect, so it can never fill a non-matching target — a 4:3 source
  into 720×720 comes back 720×540. `crop::rect`/`crop::scale` fill the box instead, offering center
  and N/S/E/W gravities, an explicit caller-supplied rectangle (`Strategy::Rect`), and a
  content-aware `Strategy::Saliency`. `ImageOptions::crop` is an `Option` applied inside
  `encode_image`, so every existing caller stays byte-identical; `Document::write_image` and `convert` both
  honour it. The window is resized with the Catmull-Rom kernel, with the same weights and the
  same order of sums as the former Go code, so the pixels are the same. Sizes are `u32`.
- Saliency is classical — no model, no training data. Sobel edge energy, HSV-style
  saturation, a deliberately wide luma-independent YCbCr skin box, and a radial centre prior sum
  into a per-pixel score map. Candidate windows are then evaluated through a summed-area table at
  O(1) per candidate, scanned in order. Ties resolve to the centred window, then to the first
  window, so results are deterministic.
  Scoring weights are `Option<f64>` (`crop::Weights`) so an explicit zero disables a term — a plain
  `f64` cannot distinguish "off" from "unset". Skin weight defaults *below* edge weight
  deliberately: published YCbCr skin ranges underweight darker skin tones, so skin nudges the crop
  rather than deciding it.
- **Bounded**: an output of more than 2^24 pixels (`crop::MAX_OUTPUT_PIXELS`) and a saliency crop
  of an image of more than 2^24 pixels (`MAX_SALIENCY_PIXELS`) give `ErrorKind::TooLarge`.
- `crop::scale_rect`, `encode_image_rect` and `Document::write_image_rect` report the source rectangle
  that was cropped. For saliency the window is chosen from image content, so it cannot be derived
  from the options; feeding the reported rect back as `Options::rect` with `Strategy::Rect` replays a
  byte-identical crop, which is what lets a caller persist a smart crop.

**SVG input — core scene graph** (`crates/svg` parse to a `Scene`, `crates/svg-draw` scene → `Device`;
`Format::Svg`, `convert in.svg..`):

- Standalone `.svg` and gzipped `.svgz` documents open as a single vector page. An XML-prologed
  SVG — `<?xml ..?>` before the root — sniffs as SVG, not as HTML.
  Content sniffing, the `.svg`/`.svgz` extensions, and `image/svg+xml` MIME all route correctly,
  including a namespace-prefixed `<svg:svg>` root.
- The full path `d` grammar: all commands, relative and absolute, implicit repeats, with arcs and
  quadratics converted to cubics. Also the six basic shapes
  (`rect`/`circle`/`ellipse`/`line`/`polyline`/`polygon`), transform lists, and `viewBox` +
  `preserveAspectRatio`. Solid fill and stroke arrive through inherited presentation attributes with
  the full CSS color syntax (`fill-rule`, opacities, dashes, caps, joins, miter limit).
- Rasterization renders at device resolution. PDF output keeps REAL VECTORS through an
  `Item::Vector` item (`VectorItem`) instead of rasterizing to an embedded image, so an SVG circle reaches PDF
  with no image XObject. An unclosed subpath fills correctly, also for the PDF content
  interpreter's `f` operator on unclosed paths.
- Group opacity composites correctly through the `Device::begin_group`/`end_group`
  offscreen-compositing primitive that BOTH backends implement. This covers `<g opacity>`, opacity on
  the root `<svg>` element, and nested groups multiplying. Overlapping children inside an opacity
  group blend once, at the flattened result, rather than each child's own paint alpha double-darkening
  the overlap. The same primitive fixes the analogous double-paint case on a single shape carrying
  both a fill AND a stroke at element `opacity` < 1, where the stroke's inner edge overlaps the fill.
  A shape routes through a group only when it has both a fill and a stroke and opacity < 1, so the
  common opaque/single-paint shape stays on the cheap per-paint path and allocates nothing offscreen.
  In PDF output, `begin_group`/`end_group` emit a real
  `/Group << /S /Transparency /CS /DeviceRGB /I true >>` Form XObject: children paint into their own
  content stream and resources, then the group composites back with one `/GSn gs /Fmn Do` referencing
  an ExtGState that carries the group's `/ca` and `/BM`. A fully-opaque, ungrouped document's PDF
  output has no group.
- `clip-path`/`<clipPath>`: a clipPath's children form a UNION, not an intersection. A new
  `Device::build_clip_mask(&[MaskPath]) -> GroupMask` primitive flattens them, rasterizing EACH
  child under its OWN `clip-rule` and combining coverage with source-over (`a + b − ab`; the Go
  port used `max()`, and the two differ only where two antialiased edges overlap). That is the
  correctness-critical design point: two non-overlapping children pushed as separate `push_clip` calls
  would intersect to empty. Everything below ships. `clipPathUnits` defaults to `userSpaceOnUse`, and
  `objectBoundingBox` reuses the same pre-transform `Path::bounds()` mapping gradients use.
  `clip-rule` is a new inherited property, applied per-child, so nonzero and evenodd can mix within
  one clipPath. A `clip-path` on the `<clipPath>` element itself intersects the whole union; one on a
  child intersects that child before it joins the union. An explicit shape/`<text>`/`<use>` allowlist
  governs valid children, so a `<g>`/`<image>`/`<switch>` child is dropped rather than recursed into
  as a forgiving container. An empty `<clipPath>` with no valid children clips its target to NOTHING
  — distinct from `clip-path="none"` or an unresolved reference, which clip not at all. Both
  `display:none` and `visibility:hidden` remove a clip child from the union, verified against the
  resvg corpus's reference renders. fill/stroke/opacity/filter/mask on a clip child have no effect;
  only geometry, transform, clip-rule, and clip-path matter. Resolution happens during `Scene::parse`, like
  paint servers, behind a `building_clip` recursion guard so a self-referencing or
  mutually-cyclic clipPath terminates. raster implements `build_clip_mask` exactly, per-child rasterize
  plus source-over union. pdfwrite has no offscreen surface to rasterize a pixel-exact per-child-rule union
  into, so it returns a documented rectangular bounding-box approximation — applied for real,
  fed through the same `/SMask` machinery a luminance mask uses (a DeviceGray coverage image behind a
  soft mask). A PDF clip-path is therefore a real restriction, if a rectangular-approximate
  one, rather than an inert no-op. An empty clip path clips everything in PDF output too.
- `mask`/`<mask>`: the LUMINANCE of the mask's rendered content becomes per-pixel alpha, not its
  geometry. The `Device::build_luminance_mask` primitive (a size, an alpha-only flag and a paint
  callback; it gives a `GroupMask`)
  carries this: the backend hands back a scratch surface, `crates/svg-draw` paints the mask's
  subtree into it through the ordinary `Device` seam without ever importing a concrete backend, and
  the backend converts the result to a mask. Luminance defaults to sRGB
  (`0.2126R+0.7152G+0.0722B`, times the pixel's own alpha) rather than SVG 1.1's linearRGB, matching
  browsers, SVG2, and resvg — following the letter of SVG 1.1 here would make every mask golden
  visibly wrong. `mask-type` (SVG2, a non-inherited property of the SVG cascade and style, `crates/svg` `cascade.rs`/`style.rs`)
  selects `luminance`, the default, or `alpha`, which reads the pixel's own alpha channel directly.
  `maskUnits` and `maskContentUnits` both ship and reuse the clip-path objectBoundingBox mapping:
  `maskUnits` defaults to `objectBoundingBox` with a `-10%/-10%/120%/120%` region, a real 10% bleed
  past the masked element's bbox, while `maskContentUnits` defaults to `userSpaceOnUse` — the
  OPPOSITE default. A `transform` on the `<mask>` element itself is ignored; only a transform on the
  masked element applies. An empty `<mask>` with no children makes its target FULLY TRANSPARENT,
  distinct from `mask="none"` or an unresolved reference, which mask not at all. Mask, clip-path, and
  opacity compose in that order — clip → mask → opacity — by giving the masks and the opacity to a
  single `begin_group` call. Nested masks, where one mask references another, terminate, as do
  self-referencing and cyclic mask chains, guarded by a `building_mask` recursion guard mirroring
  `building_clip`. Resolution happens during `Scene::parse`, like clip-path. raster implements
  `build_luminance_mask` exactly: it renders into a scratch pixmap and converts per pixel.
  pdfwrite renders the mask's content into a SECOND, nested Form XObject
  (`/Group << /S /Transparency /CS /DeviceGray >>`) and wires it into the group's own ExtGState as
  `/SMask << /S /Luminosity /G <form> /BC [0] >>` — a real PDF luminosity soft mask, not an
  approximation. The black backdrop `/BC [0]` is mandatory: without it, the area outside the mask
  form's own content is undefined where SVG requires fully transparent. An alpha mask is written
  with `/S /Alpha`. `crates/content`, the PDF
  *reader*, reads `/SMask` too. An ExtGState soft mask renders through
  `Device::build_luminance_mask` exactly as the writer produces it, scoped per paint operator: fills,
  strokes, `sh`, image and inline-image `Do`, and a form XObject's entire nested content. Text glyph
  fill/stroke is the one documented gap, since masking each glyph individually would reintroduce the
  per-child compositing seam this whole feature exists to avoid. The reader support makes the
  SVG → PDF → reopen → raster round trip genuine end-to-end proof for masks, independently
  cross-checked against Poppler's own renderer.
- Known gaps in the group/clip/mask feature, each verified by rendering rather than merely inferred.
  **`build_clip_mask`'s pdfwrite approximation is rectangular, not exact** — a non-rectangular
  `<clipPath>` union, say two non-overlapping circles, clips to the union's BOUNDING BOX in PDF
  output rather than its true shape. Only the PDF writer degrades, because it has no offscreen
  surface to rasterize a pixel-exact union into; raster stays pixel-exact through the per-child
  rasterize + source-over-union primitive. **Glyph fill/stroke is not soft-mask-wrapped** —
  the ExtGState soft-mask support of `crates/content` scopes to fills, strokes, `sh`, images, and nested
  form XObjects, but not per-glyph text painting, which would reintroduce the per-child compositing
  seam this feature exists to eliminate. **`reflect`/`repeat` gradient spreads still rasterize** in
  PDF output; see the alpha-gradient shading lift above, where only `pad` gets a native
  `/Shading`/`/Extend`. **`objectBoundingBox` clip-path/mask units on a `<g>` target degrade to
  `userSpaceOnUse`** with an Identity mapping. A `<g>` has no single path to measure a bounding box
  from the way a shape does, so `crates/svg-draw` has no bounds for a group target, and the
  clip-units and mask-region resolution falls back to Identity instead of resolving the group's
  real post-layout bbox. Verified against the resvg corpus's `mask/on-group-with-transform.svg` and
  `mask/half-width-region-with-rotation.svg`: both render blank under this engine — a graceful
  degradation, not a crash — where resvg produces a correctly bbox-relative result.
- **SVG `<filter>` — the primitives real documents use.** `crates/svg/src/scene/filter.rs` resolves the graph,
  `crates/svg-filter` holds the pixel math, and `crates/svg-draw/src/filter.rs` drives it. The `filter`
  property runs through the same presentation-attribute and cascade path as `clip-path`/`mask`, and
  the `<filter>` element resolves at PARSE time, since the document index is gone once `Scene::parse`
  returns. That resolution covers `filterUnits`/`primitiveUnits` with their opposite defaults of
  `objectBoundingBox` and `userSpaceOnUse`; the `x`/`y`/`width`/`height` region, which defaults to
  **-10%,-10%,120%,120%** so a filter has room to bleed past its source; per-primitive subregions;
  and the `result`/`in`/`in2` wiring with the implicit `SourceGraphic`/`SourceAlpha` inputs. A cycle
  is impossible BY CONSTRUCTION rather than by a runtime guard, because `in` may only name an EARLIER
  `result` — the resolved graph is a strictly backward DAG that the renderer evaluates in one forward
  pass. An `in` naming an undefined result falls back to the previous primitive's output, per spec.
- **Filters run in linearRGB by default** — the one place this engine departs from sRGB, and the
  likeliest source of subtly-wrong output. `color-interpolation-filters` defaults to `linearRGB`, and
  the `sRGB` opt-out is supported. A filter therefore converts sRGB → linear, operates, and converts
  back, using the exact IEC 61966-2-1 transfer function INCLUDING its linear segment near zero. A
  `pow(2.2)` approximation is wrong across the range and worst in the near-black values a shadow's
  falloff is made of. The inverse is computed rather than table-driven: a 256-entry inverse table
  quantizes the dark end enough to band exactly those gradients.
- **Filter error handling is the OPPOSITE of clip-path/mask's**, and the corpus pins each case. An
  unresolvable `filter="url(#missing)"` means the element is **not rendered at all**, not merely
  unfiltered. An empty `<filter>` outputs transparent black, so the element disappears rather than
  passing through. A zero or negative region, or primitive subregion, likewise disables the element.
  An `objectBoundingBox` region on an element with no bounding box — an empty group — disables it,
  while a `userSpaceOnUse` region on that same group still paints.
- **`feGaussianBlur` uses the spec's own three-box approximation**, not a hand-rolled Gaussian
  convolution: `d = floor(s·3·√(2π)/4 + 0.5)`, three boxes of `d` when `d` is odd, and for an even
  `d` two boxes centred on OPPOSITE pixel boundaries so their half-pixel shifts cancel, plus one of
  `d+1`. Ignore that odd/even split and the blur comes out correct in shape but visibly TRANSLATED.
  `stdDeviation` takes one or two numbers, each axis independent. A negative value, an empty value,
  or more than two values is an error that disables the PRIMITIVE, so the element renders **unblurred
  rather than blank**. **The blur operates on PREMULTIPLIED values** — the one primitive where that
  matters most, since averaging straight colour across a transparent edge weights the transparent
  pixels' meaningless black equally and darkens every blurred edge. A blur costs O(pixels) per pass
  whatever the box width. The deviation is also clamped so the box never spans more than half the
  extent it blurs across: past that the window sits almost entirely off-buffer and the element decays
  toward NOTHING rather than becoming more blurred.
- **`feComposite`** — the five Porter-Duff operators (`over`, `in`, `out`, `atop`, `xor`) plus
  `arithmetic` with its `k1..k4`. Both run on premultiplied values and clamp the result, not the
  coefficients, to [0,1]. The corpus's `k4="100"` fixture renders opaque white, which proves the
  reference feeds the coefficients through verbatim despite its own `<desc>` claiming otherwise. An
  unrecognized `operator` falls back to `over` rather than disabling the primitive.
- **`feMerge`/`feMergeNode`** — composites its inputs in DOCUMENT order, which is painting order, so
  the first node is the bottom of the stack. It is exactly a fold of `over`, asserted against
  `composite` directly so an `feMerge` cannot drift from the equivalent `feComposite` chain.
- **`feBlend`** — `normal` plus the fifteen CSS/PDF blend modes: `multiply`, `screen`, `overlay`,
  `darken`, `lighten`, `color-dodge`, `color-burn`, `hard-light`, `soft-light`, `difference`,
  `exclusion`, and the four non-separable `hue`/`saturation`/`color`/`luminosity`. The blend
  FUNCTIONS are in `crates/render/src/blend.rs` and are **shared with the raster backend's PDF `/BM`
  compositing** rather than reimplemented — one `color_burn`, two consumers. Compositing follows the
  full CSS formula, so a source over a TRANSPARENT backdrop comes through unblended instead of
  multiplied against the backdrop's meaningless colour.
- **`feColorMatrix`** — `matrix` (5x4), `saturate`, `hueRotate` and `luminanceToAlpha`. Each
  shorthand expands into a matrix at PARSE time, so the renderer implements one operation.
  **It operates UN-premultiplied**, the exact opposite of blur and composite. Tests mutation-prove
  both directions, since getting either backwards is the classic bug. `luminanceToAlpha` uses SVG's
  BT.709 filter weights (0.2125/0.7154/0.0721), deliberately not the 0.3/0.59/0.11 set PDF's blend
  functions use for the same-sounding quantity. An unrecognized `type` is treated as `matrix`, so
  `type="qwe"` with a full `values` list still applies it; a `values` list that is not exactly 20
  numbers falls back to the identity.
- **`feDropShadow` is EXPANDED into its five-primitive chain**, not special-cased: blur → offset →
  flood → composite(`in`) → merge. A test asserts the shorthand and the hand-written chain produce
  **byte-identical** pixels. It therefore inherits the chain's premultiplication, fractional
  resampling and colour-space handling instead of re-deriving them.
- **The CSS `filter:` shorthand** — `blur()`, `drop-shadow()`, `brightness()`, `contrast()`,
  `grayscale()`, `sepia()`, `saturate()`, `hue-rotate()`, `invert()`, `opacity()`, and `url()`, in
  any combination, composing in sequence. Each lowers to its spec-defined primitive chain rather
  than to separate pixel code. The parser lives in **`crates/filtereffects`, deliberately shared**:
  `filter` is one property with one grammar, so the HTML/CSS side consumes this parser instead of
  growing a second one. Error handling is CSS's, and the corpus tests it hard. **One invalid
  function invalidates the WHOLE declaration** — the element renders completely unfiltered, not with
  the functions that did parse — while an unresolvable `url()` inside a list is merely dropped.
  `blur(50%)` and `hue-rotate(45)` are both invalid, since a percentage is not a `<length>` and a CSS
  `<angle>` requires a unit, even though `blur(1mm)` and `hue-rotate(45deg)` are fine. Unlike the
  `<filter>` element, a filter function has **no filter region**, so a large `drop-shadow()` spreads
  across the canvas instead of being clipped to a box barely larger than its element.
- **Filters apply BEFORE clip-path, mask and opacity**, per SVG's rendering model. All three are
  stripped from the filter's source pass and applied to the filtered RESULT, so a blur spreads past
  a clip's edge and is then cut off hard by it. Clipping the filter's INPUT instead would remove the
  content the blur spreads from, which reads as a too-soft blur rather than as a mis-ordered clip.
- **The remaining nine primitives degrade to the UNFILTERED element with a warn-once log naming
  each**: `feTurbulence`, `feConvolveMatrix`, `feDiffuseLighting`/`feSpecularLighting`,
  `feMorphology`, `feImage`, `feTile`, `feComponentTransfer`, and `feDisplacementMap`. A visible
  approximation beats a blank, and an unknown primitive never silently yields an empty result.
  `enable-background` is DROPPED outright rather than deferred, since the spec removed it and no
  browser implements it, so its `BackgroundImage`/`BackgroundAlpha` inputs resolve like any other
  unknown name.
- **Filters rasterize, including in PDF output — stated plainly rather than discovered later.** This
  is the one place the series' vector-native principle does not apply. A blur has no vector
  representation and PDF has no filter operator, so **any filtered element is rasterized**, at a
  resolution taken from the filter region and the current transform. Every PDF producer does the same
  with SVG filters, but it is a real trade-off rather than a free lunch. The seam is
  `Device::render_offscreen`, a third member of the `build_clip_mask`/`build_luminance_mask` family.
  It hands back a group's rasterized PIXELS instead of a coverage mask, which keeps
  rasterization in the backend and `crates/svg-draw` backend-agnostic. `crates/pdfwrite` returns `None`
  from it — the documented "cannot rasterize offscreen" degradation — and the caller then paints the
  element unfiltered. PDF output keeps the content visible and correctly placed, minus the filter's
  visual effect.
- **A filter on `<text>` uses REAL placed-glyph bounds** — `text_user_bounds`, computed from the shaped
  glyphs — never the build-time `text_bbox` estimate of `crates/svg`. That estimate assumes a half em per
  character and measures 0.53x–2.25x off. An `objectBoundingBox` filter region built on it would
  visibly clip the filtered result, not merely shift a gradient.
- **Filters are bounded against a build-time DoS.** The region is intersected with the part of the
  canvas it could actually reach BEFORE any buffer is allocated, so a crafted `width="400000"` costs
  the same pixels a sane region would. On top of that, a hard per-region pixel cap, a primitive-count
  cap, and a filter-nesting-depth cap each degrade to the unfiltered element with a log rather than
  allocating unboundedly.
- **`<use>` and `<symbol>` instantiation.** A `<use>` instantiates its href target as if it were a
  deep clone spliced in at the `<use>`'s own position. The clone inherits from the USE SITE, not from
  the target's document parent, so the target's own attributes win where it sets them and the
  `<use>`'s cascade shows through everywhere else — `style-inheritance-1.svg` and
  `complex-style-resolving-order.svg` pin this down. Instantiation is therefore deliberately NEVER
  memoized by target id: two `<use>`s of one target under different inherited style must produce
  genuinely different shapes, the opposite of the idempotent `clip_memo`/`mask_memo` by-id caching. The
  `<use>`'s `x`/`y` and its own `transform` compose under the target's, and its element `opacity`
  composites on the wrapper Group exactly like a `<g opacity>`'s does. A `<symbol>` target
  additionally establishes a real second viewport, per SVG2 §5.6. That viewport is sized from the
  `<use>`'s own `width`/`height`, lacuna 100% of the current viewport, and mapped through the
  symbol's `viewBox`/`preserveAspectRatio` with the same machinery as the root `<svg>`;
  `userSpaceOnUse` percentages inside resolve against the symbol's extent. Its default
  `overflow:hidden` clips to the viewport rect through a cheap axis-aligned `viewport_clip` on the group — a
  plain `push_clip` with no offscreen compositing pass — resolved through the cascade, so
  `style="overflow:visible"` disables it. A `<symbol>`'s own `transform` is ignored per SVG 1.1.
  `<use>` also works as a `<clipPath>` child. Both cycle shapes terminate. An href chain
  (`#u1` → `#u2` → `#u1`) is one. Tree recursion is the other: a `<use>` targeting its own DOM
  ancestor, or a descendant `<use>` targeting an enclosing one. Tree recursion is unreachable by
  href-following alone, and a `building_use` "id currently on the call stack" guard catches it, keyed
  on BOTH the `<use>`'s own id and its target's. A long ACYCLIC chain of distinct targets is bounded
  separately by `MAX_USE_DEPTH` (64).
- **`<marker>` painting** on `path`, `line`, `polyline`, and `polygon` — the SVG 1.1 markerable set.
  `marker-start`/`-mid`/`-end` and the `marker` shorthand all resolve through the cascade and
  inherit, so a marker set on a `<g>` reaches its shapes. Markers place at every vertex with correct
  per-vertex tangents, including a synthesized vertex for a closed subpath per SVG 1.1 §11.6.3. They
  honor `orient="auto"`, `orient="auto-start-reverse"`, or an explicit angle, plus `refX`/`refY`,
  `markerWidth`/`markerHeight`, `markerUnits` (`strokeWidth` default vs. `userSpaceOnUse`), and their
  own `viewBox`/`preserveAspectRatio`. A marker clips to its viewport BY DEFAULT, since
  `overflow:hidden` is a marker's initial value — the opposite of most SVG elements. Markers are
  memoized by id in `marker_memo`, like `clip_memo`/`mask_memo`, because resolution is idempotent here.
  A marker whose own content carries a `marker-*` property is guarded against self-reference by
  `building_marker` and against a long acyclic chain by `MAX_MARKER_CHAIN_DEPTH` (64).
- Known scope limits of `<use>`/`<symbol>`/`<marker>`, each degrading rather than failing. **A nested
  `<svg>` as a `<use>` target is not supported** — it establishes its own viewport, which this slice
  does not implement, so the reference resolves to nothing SILENTLY, with no log line unlike
  most degradations here. That defers the corpus's seven `xlink-to-svg-element*.svg` fixtures.
  **Markers paint only on `path`/`line`/`polyline`/`polygon`.** SVG 2 extends the markerable set to
  the remaining shapes and this engine does not follow it, so a `marker-*` property reaching a
  `<circle>`/`<rect>`/`<ellipse>` by inheritance paints nothing — the corpus's `marker-on-circle.svg`,
  `marker-on-rect.svg`, and `marker-on-rounded-rect.svg` assert exactly that. **A `<use>` inside a
  `<clipPath>` may not itself target another `<use>`.** **Total `<use>`/`<symbol>` instantiations per
  document are capped at `MAX_USE_NODES` (100,000)**, logged once through `logf` when exhausted. That
  cap is a build-time DoS bound: `MAX_USE_DEPTH` limits recursion depth but not breadth, and a graph
  where each level references the previous level twice expands ~4× per level entirely inside `Scene::parse`,
  where the draw-time `MAX_DRAW_CALLS` of `crates/svg-draw` can never fire. The budget is a monotonic
  whole-document total, because a per-subtree counter would reset on every sibling and let such a
  graph through. It sits about an order of magnitude above the largest realistic icon sprite sheet,
  so legitimate documents are never truncated.
- **`<text>` and `<tspan>` as vector outlines** — the core text pipeline. The SAME `inline::shape` the
  CSS reflow engine uses shapes SVG text; there is no second shaper. `shape` is a pure function that
  is not fused to line-breaking, so SVG calls it and walks the flat `Vec<Glyph>` accumulating advances,
  skipping `break_lines`/`make_line`/`place` entirely — those need a width to wrap against, and SVG text
  does not wrap. Arabic shaping (harfrust) and per-rune script fallback happen inside `shape`, so SVG
  gets them for free, and `inline::reorder` supplies UAX#9 bidi on the same flat slice. The supported
  set starts with the per-character `x`/`y`/`dx`/`dy`/`rotate` LISTS under SVG's full rule set: an
  absolute reset starts a new text chunk, relative offsets accumulate, and a short list stops
  applying — except `rotate`, whose last value persists. Then `text-anchor` (`start`/`middle`/`end`),
  resolved per CHUNK and DIRECTION-RELATIVE, so `start` anchors the right edge in an rtl chunk.
  Then `<tspan>` nesting with an inherited position cursor and per-tspan style. Then `font-family`,
  `font-size` (including `em`/`ex`/percentage against the parent, and the CSS size keywords),
  `font-weight` (including `bolder`/`lighter`), and `font-style`. Finally `direction`,
  `unicode-bidi: bidi-override`, both `xml:space` modes, and the SVG 2 `clip-path`/`mask`/`opacity`
  properties on a `<tspan>`. `<text>` also works as `<clipPath>` and `<mask>` geometry.
- SVG text paints through `Device::fill_glyph`/`stroke`, **never `draw_glyph`**. It therefore routes
  through the same `paint_fill`/`paint_stroke` helpers a `<path>` uses and gets gradients, patterns,
  and independent fill+stroke for free. `draw_glyph` emits PDF text-showing operators, which cannot
  express a per-glyph transform (SVG's `rotate`), independent fill and stroke on one glyph, or a
  glyph acting as clip/mask geometry. **The cost, stated plainly: SVG text in PDF output is vector
  outlines, not selectable or searchable text.**
- Known scope limits of SVG text, each degrading with a log. **`<textPath>`** renders its text on a
  straight baseline, since arc-length parameterization of a `render::Path` is a subsystem of its own.
  **`<tref>` is dropped, not deferred** —
  SVG 2 removed it and no current browser implements it. A ligature or cursive join spanning a
  `<tspan>` boundary does not form, since the two sides reach the shaper as separate runs. An
  `objectBoundingBox` paint server on text resolves against an approximated box, because a text
  chunk's true box needs shaping, which happens a layer away from where paint servers resolve;
  `userSpaceOnUse` is exact. A `<tspan>` nesting cap and a whole-document character budget
  (`MAX_TEXT_CHARS`, 200,000) bound text against hostile input, both logged once.
- **Safe on hostile input**: `Scene::parse` survives arbitrary bytes through XML parsing, the
  cascade, and scene building. A `<text>` position list whose recorded character range outlives
  the characters after a trailing space is stripped does not cause an index panic, and a
  `closepath` followed by numbers does not repeat forever (no hang). The `open_svg` fuzz target
  (`fuzz/`) runs this path.
- **Bounded HTML nesting** (`crates/html`, `MAX_NESTING_DEPTH` 510): the nesting is counted on the
  tokens that go to the `html5ever` tree builder, in one pass, and a deeper document gives
  `ParseError::TooDeeplyNested` rather than a tree. More than 512 open elements
  (`MAX_OPEN_ELEMENTS`) give `ParseError::TooManyOpenElements`. The limit also bounds the depth
  of each recursive walk of the tree. Box generation applies its own `MAX_BOX_TREE_DEPTH` (1024)
  for the same reason: deep recursion can exhaust the stack.
- **`letter-spacing` and `word-spacing` on SVG text** — applied as a post-shaping advance adjustment
  on the flat glyph slice, resolved per SOURCE CHARACTER, so a `<tspan letter-spacing="10">` inside a
  `<text letter-spacing="3">` widens only its own gaps. Values may be a bare number, any absolute
  unit, `em`/`ex`/`%` against the element's own `font-size`, `normal`, or negative. `letter-spacing`
  widens the gap AFTER each character except the last in the whole `<text>`. That is CSS Text 3's
  rule rather than SVG 1.1's literal wording, and it matches resvg, whose
  `letter-spacing/filter-bbox.svg` asserts the flush trailing edge with a filter region and states
  the rule in its own `<desc>`. `word-spacing` adds at each space character. **Deliberate asymmetry:
  neither property exists anywhere else in this engine — not in `crates/css`, not in `crates/layout-css` —
  so both work in SVG and are inert in HTML/DOCX.** Wiring them into CSS reflow means threading them
  through line-breaking and justification, a materially larger job. The asymmetry is recorded on the
  `Style` fields so it does not read as a bug.
- **`textLength` and `lengthAdjust`** — force a range's advance to an exact width.
  `lengthAdjust="spacing"`, the default, distributes the difference into the interior gaps only, so
  the leading and trailing edges are untouched; `lengthAdjust="spacingAndGlyphs"` scales the glyph
  OUTLINES horizontally as well. Both work on `<text>` and on `<tspan>`, and both nest: the innermost
  wins for the characters they share, and a nested `spacingAndGlyphs` COMPOUNDS its outline scale
  onto the outer one so the outline and the advance never drift apart. `textLength` is an XML
  attribute, not a presentation attribute, so it neither cascades nor inherits. The edge cases fall
  out without a special case — a target smaller than the natural width overlaps the glyphs, exactly
  zero collapses them onto a point, and a negative value is invalid and ignored. A single-character
  range has no interior gap for `"spacing"` to use, so it stays at its natural width rather than
  dividing by zero.
- **`dominant-baseline` and `alignment-baseline`** — `auto`, `alphabetic`, `middle`, `central`,
  `hanging`, `text-before-edge`/`before-edge`, and `text-after-edge`/`after-edge`. Each resolves
  against the GLYPH's own `Face::metrics()`, so a per-rune script fallback hangs each character from
  its own font. `alignment-baseline` wins when set and defers at `auto`, and its `baseline` keyword
  DEFERS to the parent's dominant baseline rather than resetting to alphabetic. Scoping matches
  resvg: `dominant-baseline` propagates inside a `<text>` subtree but does not arrive from a `<g>`
  above it, while `alignment-baseline` is non-inherited with an explicit `inherit` that reaches back
  for the parent's value. `ideographic`, `mathematical`, `use-script`, `no-change`, and `reset-size`
  **degrade to the alphabetic baseline with a warn-once**, since they need OS/2 and BASE table
  metrics that the font layer does not read. `middle` uses the conventional 0.5 em x-height substitute
  (`X_HEIGHT_EM_FALLBACK`) for the same reason — the OS/2 x-height is not read.
- **`baseline-shift`** — `sub`, `super`, lengths, and percentages against the element's own
  `font-size`, CUMULATIVE through nested `<tspan>`s per SVG2 §11.10.2, with the `baseline` keyword
  contributing zero WITHOUT resetting the accumulation. A shift written on the `<text>` element
  itself, or inherited from above it, is inert: the accumulation starts at zero there, and only a
  `<tspan>` inward can add to it. resvg asserts this four ways, each overlaying an unshifted
  reference the shifted text must exactly cover. `sub`/`super` use the conventional ∓0.2 em / ±0.4
  em offsets, since the font's OS/2 sub/superscript offsets are not parsed.
- **`text-decoration`** — `underline`, `overline`, and `line-through`, in any combination and either
  separator, drawn as filled rectangles, and stroked as well when the declaring element has a stroke.
  **A rule takes the paint AND the font metrics of the element that DECLARED it, not of the
  descendant characters it covers**, so `<text fill="red" text-decoration="underline"><tspan
  fill="blue">x</tspan></text>` underlines in RED, and a decoration declared at `font-size:200` draws
  a thick rule over 48 px text. There is one bend: a decoration inherited from ABOVE the `<text>`
  keeps its line but adopts the `<text>`'s paint, which is what resvg's `outside-the-text-element.svg`
  and `style-resolving-2.svg` both assert. A rule spans the whole run that inherited the same
  declaration, crossing `<tspan>` boundaries, and is emitted once per baseline FRAME rather than once
  per run. It therefore staircases with a `dy`/`y` list and tilts per glyph with a `rotate` list,
  matching the references. Underline and overline paint under the glyphs, line-through over them.
  Position and thickness use conventional em fractions (`UNDERLINE_OFFSET_EM`, `STRIKE_OFFSET_EM`,
  `DECORATION_THICKNESS_EM` in `crates/svg-draw`), because the font layer does not read the `post`
  table, so the underline position and thickness of a face are unavailable.
- **The `font` shorthand** — expands to `font-style`, `font-weight`, `font-size`, and `font-family`,
  discarding an optional `/line-height` since SVG text does not wrap. Per CSS Cascade §3 it **RESETS
  every longhand it covers to that longhand's initial value whether or not the value names it**, so
  `font="40px X"` inside a `<g font-weight="bold">` renders REGULAR. `font-variant` and
  `font-stretch`, tracked here only as degradation flags, clear alongside, so a shorthand cannot
  leave an ancestor's stale diagnostic attached. `bolder`/`lighter` still step from the inherited
  weight: the reset governs where a slot starts, not what an explicitly-named relative keyword
  measures against. A value that does not yield BOTH a size and a family is invalid per CSS and
  applies nothing rather than half of itself — not even the reset. The system-font keywords
  (`caption`, `icon`, …) name platform UI fonts this engine cannot resolve, so they are logged and
  ignored.
- **`font-stretch`, `font-variant`, `kerning`, and `font-kerning` ship as honest no-ops**, each
  logged once. Stated plainly rather than approximated: the bundled families in `crates/font/assets/standard`
  have no condensed, expanded, or small-caps variant, no synthetic stretching or obliquing exists
  anywhere in the engine, OpenType feature settings are not plumbed through the shaper, and no GPOS
  kerning-pair pass runs for simple scripts. There is therefore no kerning to disable and no length
  that could replace it. A synthetic squeeze or a fabricated small-caps would change advances and
  glyph shapes in ways no font designer sanctioned and no other renderer reproduces.
- `<image>` is the one element still refused, degrading with a `logf` debug line rather than
  failing (filters and inline `<svg>`/`<img src=*.svg>` in HTML, once deferred alongside it, have
  since shipped — see the SVG filters and "SVG in HTML" entries below).
- 100 curated fixtures from the resvg suite's `text/**` tranche land with SVG text, with committed
  goldens: `text/` (25), `tspan/` (25), `text-anchor/` (11), `font-size/` (16), `font-weight/` (12),
  `font-family/` (6), `font-style/` (3), `direction/` (1), `unicode-bidi/` (1). Most of that suite
  names a font this repo does not bundle, so every golden differs from resvg's reference in glyph
  SHAPE. Each file was vendored only because its claim is GEOMETRIC — anchoring, per-character
  positioning, whitespace, clipping — and survives substitution, and each was compared against the
  reference by eye first. Fixtures whose reference cannot be matched for font reasons were SKIPPED
  with the reason recorded, rather than committing a golden that locks in a substituted rendering as
  if it were correct; see `testdata/svg/resvg/README.md`. The sweep found five real bugs in SVG text:
  `clip-path`/`mask` ignored on a `<tspan>`; bidi reordered before the pen walk, so an absolute `x`
  landed on the wrong glyph; `text-anchor` not direction-relative; `unicode-bidi: bidi-override`
  doing nothing to Latin; and source indentation stealing the following `<tspan>`'s `x`. It found two
  more outside the SVG package: font glyph outlines carried a leading drawing op before any move-to,
  so every glyph's bounds stretched back to the origin, and the bidi reorder emitted a multi-rune
  cluster glyph once per RUNE, returning more glyphs than it was given.
- 98 further `text/**` fixtures land with the spacing, length, baseline, and decoration properties
  above, all with committed goldens: `baseline-shift/` (22), `text-decoration/` (20),
  `dominant-baseline/` (17), `alignment-baseline/` (11), `textLength/` (10), `letter-spacing/` (7),
  `word-spacing/` (6), `lengthAdjust/` (2), `font/` (2), `font-kerning/` (1). Every one was compared
  against resvg's reference PNG by eye before vendoring. The sweep settled four behaviours the spec
  leaves ambiguous: `letter-spacing`'s trailing gap, whose paint an inherited decoration takes,
  `baseline-shift`'s inertness on `<text>` itself, and the opposite `inherit` scoping of the two
  baseline-selection properties. It also caught two outright bugs before any golden was committed.
  `alignment-baseline="baseline"` was resetting to alphabetic instead of deferring, and a decoration
  was one rectangle across the whole run instead of one per baseline frame, which flattened the
  `dy`-list staircase and merged the `rotate`-list's four tilted segments. One more was fixed at the
  source: the Go font-size code silently dropped every ABSOLUTE-unit `font-size`, so `font-size="40px"`
  fell back to the inherited value with an "unparseable" log, because the branch for
  px/pt/pc/mm/cm/in was unreachable. No vendored fixture caught it, since the resvg
  text corpus writes bare numbers throughout. Fixtures whose reference cannot be matched — the `(UB)`
  cases, the ones needing `<textPath>`/`writing-mode`/filters, unbundled fonts, real GPOS kerning, or
  the OS/2 and BASE metrics the two degraded baselines want — were SKIPPED with the reason recorded
  in `testdata/svg/resvg/README.md`.
- 74 curated fixtures from the resvg test suite's `masking/**` tranche land with this feature:
  `clipPath/` (37) and `mask/` (37), all with committed goldens. (MIT, commit
  `d8e064337faf01bc5a9579187a56dbdbe3eacc72`; see `testdata/svg/resvg/README.md` for the earlier
  tranches' counts.) This tranche's goldens were additionally cross-checked pixel-for-pixel against
  resvg's own reference PNGs, not just inspected visually against fixture intent — the strongest
  verification available. The sweep found and fixed three real bugs: a `visibility:hidden` clipPath
  child wrongly kept in the union, nested and self-referencing masks composing via `min` instead of
  multiplication, and a clipPath child's own nested `clip-path` resolving in the wrong coordinate
  space when the child carried its own transform.

**SVG input — CSS styling** (`crates/svg`, `crates/css`):

- An SVG-local cascade in `crates/svg/src/cascade.rs` mirrors the ladder of `crates/css` minus the UA
  origin. Its rungs are `<style>` sheets — including CDATA-wrapped rule bodies, with a non-CSS
  `type=` correctly skipped — the `style=""` inline attribute, `class`, and presentation attributes
  folded in as the lowest-priority cascade origin. The supported selectors are type, class, id,
  universal, descendant, and grouping, with full specificity comparison and `!important`. Type
  matching is case-insensitive but preserves the authored case, so `linearGradient`/`clipPath` and
  friends stay addressable. An SVG element has parent/id/class tracking, and `CssNode` implements the
  `css::Node` trait, which lets the shared selector matcher run unmodified over the SVG tree. A document index pre-pass
  collects stylesheets — plus an id/defs table later slices use — once per document rather than per
  element. The style resolves every presentation property through the cascade: fill/stroke
  variants, opacity, fill-rule, linecap/linejoin/miterlimit, dasharray/dashoffset, display,
  visibility, and color. `transform` and shape geometry stay XML-attribute-only, matching SVG 1's
  separation of presentation from geometry.
- Known gaps that fail safe rather than mismatch. Attribute selectors (`[foo]`) parse without
  erroring but never match. The combinators (`>`, `+`, `~`) match since 2026-12-05 (rule
  `css-selector-combinators`). `@import` is read in HTML since 2026-12-05 (rule
  `css-import-sheet-urls`), and in the `<style>` of an SVG file or an inline `<svg>` since
  2026-12-06 (rule `svg-style-import`, with the loader of the document); an SVG image (`<img>`,
  a background) loads no other resource, so its `@import` is skipped with a log line, as in a
  browser. The selector gaps are shared with HTML
  (`crates/css`) — see [docs/CSS-LAYOUT.md](docs/CSS-LAYOUT.md), "Selectors".
- Two shared `crates/css` rules also apply to HTML: `!important` is recognized with
  no preceding whitespace (`red!important`), and `/* */` comments inside a `style=""` attribute value
  are stripped before parsing, as in a `<style>` sheet's rule body.
- 13 curated fixtures from the same resvg test suite covering selector kinds, specificity,
  `!important`, cascade order, and CDATA — with committed goldens.

**SVG input — paint servers** (`crates/svg` gradient/pattern resolution, `crates/svg-draw` fill dispatch,
`crates/raster` shading, `crates/pdfwrite` native `/Shading` emission):

- `<linearGradient>` and `<radialGradient>`, with both `gradientUnits` values — `objectBoundingBox`
  by default and `userSpaceOnUse`, percentages allowed in either — plus `gradientTransform` and all
  three `spreadMethod` values (`pad`/`reflect`/`repeat`). `<stop>` parsing covers `offset` as a
  number or percentage, clamped to `[0,1]` and non-decreasing across the list, so an out-of-order
  stop clamps forward rather than sorting. `stop-color` takes the full color grammar plus
  `currentColor`, resolved against the stop's own `color`. `stop-opacity` composes in as REAL alpha,
  so a fading stop shows whatever is behind the shape instead of a black composite.
- `xlink:href`/`href` reference chains. Inheritance is per-attribute, with the nearest element
  winning as the walk moves outward, while stop inheritance is all-or-nothing. A cross-type href — a
  `linearGradient` hrefing a `radialGradient` or the reverse — inherits attributes and stops but
  paints as the referencing element's own kind. Chain walking is cycle-safe: 2-cycles, 3-cycles, and
  self-referencing chains all terminate and degrade to "own stops win" or "paints nothing" rather
  than looping.
- `<pattern>`: `patternUnits`/`patternContentUnits` in both unit systems, percentages included; a
  `viewBox` on the pattern, which takes precedence over `patternContentUnits` when both are set and
  resolves through an href chain; `preserveAspectRatio`; `patternTransform`, which composes correctly
  with the referencing shape's own `transform`; the `x`/`y` cell offset; and attribute and child
  inheritance via href, including a pattern nested inside another pattern's tile. A self-referencing
  tile or a mutual two-pattern cycle terminates through a build-time guard, degrading to "unpainted
  fill, the tile's own stroke still shows" rather than recursing forever.
- An unresolved `url(#id)` reference with no fallback color paints nothing, not the inherited solid
  color: the style clears `has_fill`/`has_stroke` for a still-unresolved reference instead of
  leaving the previous cascade value in place.
- PDF output emits a native `/Shading` dictionary for an axial or radial gradient whose stops are all
  fully opaque and whose `spreadMethod` is `pad`. The seam is `Shader::describe`, a provided
  method that the SVG-built shadings of `crates/raster` implement and the `AlphaShader` of
  `crates/svg-draw` delegates through. The dictionary carries `/ShadingType 2`/`3`,
  `/Coords`, `/ColorSpace /DeviceRGB`, `/Extend [true true]`, and a `/Function`: a single
  `FunctionType 2` (exponential, linear) for two stops, or a `FunctionType 3` stitching function over
  one `FunctionType 2` per segment for more. It paints with `sh` under the shape's existing clip.
  Coincident stop offsets — a hard color break — are nudged apart by a sub-point epsilon so
  `/Bounds` stays strictly increasing without visibly smearing the break. The proof goes beyond a
  well-formed dictionary: an opaque multi-stop gradient renders two ways, SVG→raster directly and
  SVG→PDF→reopen→raster, and the two are asserted pixel-for-pixel equivalent.
  A gradient with `stop-opacity` < 1 ALSO emits vector output now that luminosity soft masks exist.
  The color ramp still emits as the native `/DeviceRGB` `/Shading` above, paired with a second,
  parallel `/DeviceGray` shading — one gray component per stop, equal to that stop's own alpha —
  painted into a Form XObject and wired in as the `sh` operator's ExtGState `/SMask`. It uses the
  same `/Coords`, `/Extend`, and offset segmentation as the color shading, so the two agree
  pixel-for-pixel. This lifts a real, previously-shipped fallback rather than adding scope: **only
  the alpha half lifts** — a `reflect`/`repeat` spread still has no native `/Extend` equivalent and
  still rasterizes into an image XObject, logged once with the reason, exactly as before.
- Known gaps, each verified by rendering rather than merely inferred, and excluded from the golden
  corpus rather than locked in as correct. **Gradient/pattern strokes** (`stroke="url(#g)")`) degrade
  to the paint's fallback color, or to no stroke, with a one-per-document warn-once log:
  the raster stroker has no stroke-to-outline conversion to clip a shading or tile
  against. **SVG2 `fr`**, the radial focal radius, is not read at all. A radial gradient's focal
  point is not projected onto the `r` circle boundary when `fx`/`fy` lies outside it, as the spec
  requires. A radial gradient with `r="0"` does not yet paint the spec-required solid fill of the
  last stop's color. `<pattern overflow="visible">` is not honored, so every tile clips to its own
  cell. And a `<stop>`'s `currentColor`/`inherit` only ever resolves against the stop's own
  attributes, never a real ancestor's `color`/`stop-color`, because `resolve_stop_color` in
  `crates/svg/src/scene/paint.rs` has no inherited-style walk from a stop up through its parent gradient or an
  enclosing `<g>`.
- 110 curated fixtures from the same resvg test suite covering both gradient types, patterns, stop
  parsing, and the reference-chain/cycle machinery above — with committed goldens.

**SVG in HTML** (`crates/html` foreign-content capture, `crates/layout-css` vector carrier,
`crates/svg` intrinsic sizing):

- **`<img src="*.svg">` and inline `<svg>` render as VECTORS end to end — never rasterized.** Both
  route through the `VectorItem` / `VectorScene` seam
  (`crates/layout`), and `paint_vector` in `crates/layout-paint` hands the scene straight to the `Device`.
  On `crates/pdfwrite` that emits real path operators, so a PDF built from an HTML page with an
  SVG image contains **no image XObject at all**. The path
  deliberately avoids `ImageCache`/`decode_image_bytes`, since they carry a
  pixmap and would force exactly that bitmap round trip. The fragment's `vector: Option<VectorContent>` is
  the parallel carrier that keeps the scene itself, and `SvgCache` the parallel document cache.
- **Intrinsic sizing takes the SVG's UN-DEFAULTED size** through the scene's `intrinsic` field
  (`IntrinsicSize`: optional width, height and ratio). By the time a scene exists,
  `resolve_size` has already applied CSS's 300×150 default and the viewBox-extent fallback. That is
  correct for a standalone SVG, which is its own sizing authority. It is wrong for an embedded one,
  where the outer `<img>`'s CSS supplies an axis and the SVG must contribute only a ratio. All four
  cases ship. Explicit `width`/`height` is honored. viewBox-only plus one CSS axis derives the other
  from the ratio, so `<img src="ratio.svg" style="width:600px">` on a 2:1 viewBox is 600×300, not
  600×150. A `width` attribute alone derives the height from the ratio. Neither a size nor a ratio
  falls back to 300×150. The used size then drives the DRAWING as well as the box: a scene whose box
  differs from its own viewport is scaled through the ctm, which stays vector because a coordinate
  transform is not a resample. When the box already matches, nothing wraps the scene at all.
- **Inline `<svg>` re-serializes rather than bridging DOM to DOM.** `html5ever` fully implements
  HTML5 foreign content: the subtree arrives in the SVG namespace with its camelCase names already
  REPAIRED (`clippath`→`clipPath`, `lineargradient`→`linearGradient`,
  `gradientunits`→`gradientUnits`, …). `crates/html` captures that subtree as markup
  (`foreign_source()`) and `crates/svg` re-parses it, which keeps the SVG parser as the single
  source of truth. A DOM-to-SVG-AST bridge would instead duplicate that
  package's whole element/attribute construction against a second node type, and every future parser
  fix would have to land twice. The camelCase round trip is load-bearing — losing it silently kills
  every gradient and clip. The serializer reinstates the `xmlns` declaration
  inline SVG is allowed to omit, plus `xmlns:xlink` when the subtree actually uses the legacy prefix.
  Without either, the XML parser of `crates/svg` rejects the markup outright.
- **`<svg>` is replaced content**, so box generation stops there. `<circle>`/`<path>` no longer
  generate meaningless HTML block boxes, and an SVG-internal `<style>` no longer leaks into the HOST
  document's cascade — its rules stay scoped to the SVG, where `crates/svg` runs its own cascade. An
  `<svg>` behaves as a normal atomic inline: it sits on a line with text, stacks in block flow, and
  carries backgrounds/borders/margins like any replaced element.
- **Untrusted-input bounds.** An SVG reached from an `<img>` is untrusted, and the own
  budgets of `crates/svg` — the `<use>` instantiation budget and the `<text>` character budget — bound EXPANSION,
  not the size of the source document. A 32 MB source cap (`MAX_SVG_BYTES`) therefore applies before parsing, and logs
  when it fires. Every degradation path reserves the box and paints nothing rather than panicking:
  unfetchable, wrong content type, unparseable, over-cap, and malformed inline markup.
- **The vector path is chosen by CONTENT TYPE, never by sniffing bytes.** An unknown or empty
  content type falls through to the raster path, so an unrecognized binary blob is never fed to an
  XML parser. A `data:` URI SVG works too, carrying its own type and bypassing the loader entirely.
- **`background-image: url(*.svg)` is vector too.** A background image resolves through the SVG cache
  first (`background_source`), not only through the image cache of `<img>`, so an SVG background
  does not dead-end invisibly. `BackgroundImageItem` carries a `scene` alongside `img`,
  exactly one of which is set. The two share the geometry model verbatim: tile size, position,
  origin box and clip box are computed identically (`tile_size`), and only the
  final draw call differs — `draw_image` for a raster source, a scaled ctm handed to the scene for a
  vector one. As with `<img>`, an SVG background emits path operators and **no image
  XObject**.
- **`background-size` uses the SVG's real intrinsic ratio.** `cover`/`contain`, and a single-axis
  explicit size, go through `svg_intrinsic` — the same un-defaulted accessor the replaced path uses.
  A viewBox-only SVG therefore contains and covers by its viewBox ratio rather than by the 300×150
  default size. All four size modes ship: `cover`, `contain`,
  explicit lengths with either axis auto, and the initial `auto`.
- **`background-repeat` TILING of an SVG is deliberately NOT implemented, and degrades visibly.**
  Repeating a vector source interacts with the SVG's own viewBox/`preserveAspectRatio` mapping in a
  corner most engines special-case, and a subtly wrong tile grid would be a silent fidelity bug. A
  tiling declaration instead paints the image ONCE — correctly sized, positioned, and clipped, never
  blank — and logs a warn-once naming the ref. The raster path is untouched and still tiles; the
  suppression does not leak onto raster backgrounds.

**EPUB cover images** (`crates/omnidoc/src/epub.rs`):

- **The OPF manifest's cover image is surfaced and rendered**, not only when some chapter
  happens to `<img>` it (a minority of real books). The book's `cover_href`/`cover_media_type`
  report it.
- **Both real-world conventions resolve**: the EPUB 3 manifest property `properties="cover-image"`,
  and the EPUB 2 de-facto `<meta name="cover" content="itemID">`. Plenty of EPUB 3 files ship both
  for reader compatibility, so both are read, and the normative EPUB 3 property wins when they
  disagree.
- **Any image format works.** An SVG cover reaches the page through the same vector seam as any
  other `<img src="*.svg">`, so it stays vector and stays sharp at any zoom. A JPEG/PNG cover takes
  the raster path. Neither is privileged, and both are tested.
- **The cover renders alone on the first page, ahead of the spine.** That is what a cover is, and it
  is also the only position available: a cover-image manifest item is not part of the reading order,
  so it has no place within the spine to occupy. `max-width: 100%` constrains it, so a typical
  oversized cover scales down whole rather than being clipped to a corner crop. Only the width is
  bounded. The engine has no `vh` unit, and a percentage height on a replaced element has no basis
  in its single-axis model, so a height bound would be dropped — one of the two silently.
- **`cover_in_spine` guards the duplicate.** Many EPUB 3 books put a cover XHTML document in the
  spine that `<img>`s the same manifest item, and prepending the image would then show it twice.
  Detection works both ways — the cover item IS a spine document, or a spine document references it
  — and the prepend is skipped. A book with **no** declared cover is byte-for-byte unchanged: no
  section, and no `break-before` on the first chapter, so it gains no leading blank page.

**Unsupported-selector diagnostic** (`crates/css`, shared by HTML/DOCX/SVG):

- **A selector dropped for an unimplemented construct says so, once.** `crates/css` supports type,
  class, id, universal, descendant, grouping and the structural pseudo-classes. It has no child
  (`>`), sibling (`+`, `~`), attribute, or namespace selectors. Those already failed SAFE — the rule
  goes inert and never mis-matches — but they failed SILENTLY. Design-tool SVG exports lean on
  `[class^="cls-"]` and `.icon > path`, so an inline `<svg>` carrying its own `<style>` lost those
  rules with no hint why. **The selector ENGINE is unchanged** (see docs/CSS-LAYOUT.md,
  "Selectors"). Only the diagnostic ships here — the cheap half that item already identifies as
  worth doing first.
- The style sheet parser does not log: the UA sheet (`ua_stylesheet`) is parsed one time with no
  caller to hold a logger. The records instead ride on the sheet's `unsupported` list
  as data, deduplicated and capped, and the two places that already hold both a logger and every
  sheet drain them: `Resolver::new` for HTML/DOCX, and the index of `crates/svg` for SVG-internal `<style>`.
- **Warn-once per CONSTRUCT, not per selector**, and never for a UA sheet. A framework stylesheet
  can hold hundreds of `>` rules, and blaming the author for the engine's own UA sheet would fire on
  every document ever rendered. Every supported
  selector form records nothing; a drop for a non-construct reason such as a pseudo-element, `:not`,
  or `:is` records nothing; and valid `An+B` syntax is never mis-reported as a sibling combinator,
  including `:nth-child(2n+1)` and the spaced `:nth-last-child(2n + 1)` the parser already could not
  handle.
- Known scope limits, each recorded rather than silently missing. `letter-spacing`/`word-spacing` do
  not inherit across the HTML→SVG boundary, because the computed style of `crates/css` has no such fields. SVG
  background tiling degrades to one paint, as above. And the selector engine itself is NOT fixed —
  only the diagnostic. (CSS `filter:` on HTML boxes was listed here as deferred; it has since
  shipped — see below.)

**CSS `filter:` on HTML boxes** (`crates/css` cascade, `crates/layout-css` bracket emission,
`crates/layout-paint` the pixel chain; showcase section 18):

- **All ten shorthand functions render**: `blur()`, `drop-shadow()`, `grayscale()`, `sepia()`,
  `saturate()`, `hue-rotate()`, `invert()`, `brightness()`, `contrast()`, `opacity()`. A list
  composes **left to right**, each function consuming the previous one's output. The effect applies
  to the element's WHOLE rendering — background and border as well as contents and descendants. That
  is the one structural difference from the clip bracket, whose pair deliberately excludes the box's
  own border box.
- **No new pixel math.** Every function lowers to the Filter Effects specification's own equivalent
  primitive and runs through **`crates/svg-filter`**, the same code the `<filter>` element
  uses. The blur premultiplication, the colour-matrix arithmetic and the colour-space handling are
  therefore inherited rather than reimplemented, and the two spellings of `filter: invert(1)` cannot
  drift apart. The parser is the already-shared `crates/filtereffects`.
- The spec expresses four of them — `invert`/`brightness`/`contrast`/`opacity` — as an
  **`feComponentTransfer` with LINEAR transfer functions**, a primitive the SVG series deliberately
  deferred. Rather than revive it, each is written as the equivalent affine per-channel map and
  evaluated through `feColorMatrix`, which computes exactly `slope·v + intercept` per channel. A
  linear transfer function IS an affine map, so this is an exact reformulation, not an approximation.
- **The CSS functions run in sRGB**, not the linearRGB that SVG's own primitives default to. Getting
  this backwards makes every `blur()` and `drop-shadow()` visibly lighter than a browser's.
- **`drop-shadow()`'s colour is resolved at LAYOUT time.** An omitted colour, like `currentColor`,
  means the element's own `color` property, and only the cascade knows that. It rides on the item as
  `FilterItem::shadow_colors`.
- **CSS does not clip a filter to a region**, unlike SVG's `filterUnits`/`x`/`y`/`width`/`height`.
  The offscreen surface therefore covers the border box UNIONED with what the bracketed items
  actually paint, grown by three standard deviations for a blur plus a drop-shadow's own offset. A
  border-box-sized surface would crop a blur dead at the box edge and drop overflowing content
  outright.
- **A filtered box establishes a BFC and a stacking context.** Both are spec-required and both are
  load-bearing. The BFC makes the box flatten in ONE pass, so a single balanced
  bracket wraps decorations and content together. The stacking context stops a positioned descendant
  bubbling past the bracket and rendering unfiltered.
- **`rem` in a filter length resolves against the ROOT font size**, per CSS Values, using a root size
  recorded once per layout at `layout_tree`. The cascade's own length parser still folds `rem` into
  `em` for every other property — a separate, pre-existing approximation this does not change.
- Error handling matches CSS's. `filter: none` and **any** invalid value leave rendering
  **byte-identical** to a document with no declaration, because an invalid declaration is ignored
  ENTIRELY rather than applying the entries that did parse.

Honest degradations. Every one of them logs on the raster path, and the one place a
cap stays silent is named explicitly below rather than glossed. `crates/layout-paint`
takes the same optional `logf` the rest of the engine uses — see the painter's
own entry further down:

- **PDF output paints filtered content UNFILTERED.** The `render_offscreen` of `crates/pdfwrite`
  declines by design, since PDF has no filter operator and a blur has no vector representation. The
  bracket degrades to a plain transparency group: the content is present, correctly placed, and
  still **vector**, with no image XObject emitted — asserted directly on the operators. Rasterizing
  a page region to fake the effect is deliberately refused. Logged once per document.
- **The page-break approximation.** Brackets are page-local, because pagination splits the fragment
  tree rather than the item list, so a box straddling a break emits its own balanced pair on each
  page. That is **exact** for the eight per-pixel colour adjustments and an **approximation** for
  the two spatial ones: a blur cannot sample content that fell on the other page, so the seam
  differs from an unbroken render. Logged once per document for a split `blur()`/`drop-shadow()`
  only; a split `grayscale()` stays silent.
- **`filter: url(#id)` is dropped** with a warn-once. It references an SVG `<filter>` element, which
  an HTML box tree cannot resolve. The surrounding shorthand functions still apply.
- A degenerate, off-device, or over-cap region degrades to painting the content unfiltered, **logged
  once per page** with the specific cause named. Over-cap, off-device, and degenerate-box are three
  different problems, so they read as three different lines. The cap is `MAX_CSS_FILTER_PIXELS`, 4M
  pixels — the same bound the SVG side uses, and meaningful for the same reason, since the surface
  is clipped to the device and its origin shifted to (0,0) before allocating. Note 4M is NOT above
  every legitimate page: a 300 DPI A4 page is ~8.7M pixels, so a full-page filter renders filtered
  at 72 and 150 DPI and unfiltered at 300. The over-cap line names the cap and points at the DPI,
  since that outcome is otherwise unexplainable from the output. The surface also covers the border
  box UNIONED with the bracketed content's extents, because CSS does not clip a filter's input, so
  one far-flung positioned descendant inflates the hull and can reach the cap on an otherwise modest
  box.
- Filters nested more than 4 deep degrade to unfiltered, **logged once per page**, matching the SVG
  side's nesting bound. Each live level holds its own offscreen surface, so depth bounds concurrent
  memory rather than just CPU.
- **Still silent, deliberately:** the two caps above do NOT log on the **PDF** path. `crates/pdfwrite`
  calls `paint_page` with no logger, because its `render_offscreen` always declines and it already
  reports once per document that every filter in the file paints unfiltered. A second, narrower
  reason for a subset of brackets would annotate an outcome already stated for all of them, and it
  would have to fire from the concurrent per-band render phase, where the once-per-page flags are
  per-band and so could repeat. A PDF caller therefore learns THAT its filters were not applied, but
  not that a particular one would also have exceeded a cap.
- Not implemented: `backdrop-filter`, which needs the backdrop rather than the element's own pixels
  and is a different mechanism entirely, and native PDF filter emulation via soft masks.

**An optional diagnostics logger on the painter.** `paint_page(dev, page, mat, logf)` in
`crates/layout-paint` takes the logger as a direct argument (Go had a separate
`PaintPageWithOptions` entry point; Rust has one function). The logger type matches every other
degradation logger in the engine (`Renderer::new(scene, logf)` in `crates/svg-draw`, the `logf`
of the raster and PDF options), so one logger threads through the whole pipeline. With no logger
the per-page hot path captures nothing. Notices are warn-once **per cause, per page**, allocated
per call and never stored, so the concurrent page fan-out cannot race on them or suppress each
other's first line. The raster/reflow backend passes the caller's `logf` through automatically.
Attaching a logger moves no pixels.

**ODF (odt, ods, odp) input** (`crates/omnidoc/src/odf.rs`, `Format::Odt`/`Ods`/`Odp`; read only, so a
conversion to ODF gives `UnsupportedOutput`):

- Reads an OpenDocument package with `omnidoc-zip` and `omnidoc-xml` (no new dependency) into HTML, as the
  PPTX, RTF and XLSX frontends do, and the HTML pipeline does the rest. Templates (`ott`, `ots`, `otp`)
  read as their document type. Detection reads the `mimetype` entry, or the root media type of
  `META-INF/manifest.xml` when `mimetype` is missing. An encrypted package is the error
  `OdfError::Encrypted`: encryption data for `content.xml`, or for `encrypted-package` (an ODF 1.4 package
  that is encrypted as a whole). Other ODF types (graphics, chart, formula, text-master, database) and
  flat ODF (`fodt`, `fods`, `fodp`) are not read.
- All the resources are in the package (pictures are `data:` URLs), so the folder of the file gives no
  loader and no fonts, as for EPUB; a loader of the caller is kept.
- Text: `text:h` to `h1`-`h6`, `text:p`, `text:span`, `text:s` (at most 1000 spaces each) and tabs (adjacent
  ones in one `white-space: pre-wrap` span), line breaks, numbered and bulleted lists (by the list style of
  `content.xml` or `styles.xml`), links, tables with spans and repeated cells and rows (trailing empty ones
  dropped), footnotes and endnotes (a marker and a `section.notes` list at the end), fields (their stored
  text), and pictures of the package (PNG, JPEG, GIF, SVG) as `data:` images (each picture is read once,
  also when many frames show it). Spreadsheets give an `h2` with the sheet name and a table for each sheet
  (a sheet with no name is "Sheet N"); a cell with a value and no text gives the value. Presentations give
  one `section` for each page, with the page size of the first page's master page.
- Headers and footers of a text document: the master pages that the body uses (the master page of the
  paragraph, heading or table style that starts a page; the first page uses that of the first block, else
  "Standard", else the first master page) give their `style:header` and `style:footer`, and the `-first` and
  `-left` forms, except those with `style:display="false"`. The headers come before the body and the
  footers after it (the footers after the notes), once for each document and not on each page: each
  master page that the body uses is given one time, in the order of its first use, with its first-page,
  page and left forms in that order.
- Skipped, each with one `tracing::warn!` line for each document that counts the cases (a hostile file
  cannot write millions of lines):
  - the styles of runs and paragraphs (fonts, colours, sizes): the output has the structure and the
    text, not the look;
  - `office:annotation` (comments);
  - tracked deletions (`text:deletion`); the body already holds the current text;
  - sections with `text:display="none"` (hidden sections);
  - a picture that is not in the package, that is not PNG, JPEG, GIF or SVG, or that is past
    `MAX_PICTURE_BYTES`, and an embedded object with no picture;
  - speaker notes (`presentation:notes`) that hold text; the empty notes that LibreOffice writes for each
    page are not counted;
  - presentation header, footer and date declarations; the master pages of a presentation are read only
    for the page size, so the text of a slide header or footer is not in the output;
  - the headers and footers of the master pages of a spreadsheet (print headers: the sheet name and the
    page number);
  - rows, cells, text boxes, shapes and notes nested more than `MAX_CONTEXTS` (16) deep, with their
    content.
- Given, with a counted line: a hidden sheet (`table:display="false"` in its table style; the hidden state
  is a style), and a section with `text:display="condition"` (the condition is not evaluated).
- Not applied, with a counted line: the outline numbering. A heading at a level of the outline style that
  has a number format is given with no number, unless it holds a stored `text:number` (then that is its
  text) or it is in a list (then the list numbers it).
- Limits of `content.xml`, each an error of the open: `MAX_PART_SIZE` (256 MiB), and the budget of 512 MiB
  for all the parts read ("the parts of the ODF file are larger than … bytes in all").
- Limits with a line when reached: `META-INF/manifest.xml` at most 1 MiB, as in detection (a larger one is
  skipped, and the check for encryption is not made); `styles.xml` and each picture at most `MAX_PART_SIZE`
  and within the budget; `MAX_DEPTH` 256 nested elements (the deeper content is skipped); `MAX_CONTEXTS` 16
  nested rows, cells, boxes and notes; `MAX_EXPANDED_CELLS` 1,000,000 cells for each document;
  `MAX_EXPANDED_SPACES` 1,048,576 spaces and tabs from `text:s` and `text:tab` for each document (past it
  each gives one plain space or tab); `MAX_REPEATED_BYTES` 64 MiB of HTML that the copies of repeated cells
  and rows add (the first copy of a cell does not count); and `MAX_PICTURE_BYTES` 512 MiB of `data:` URLs
  for each document. A cut by the cell or repeat limit skips the rest of that table and the later tables.
- The Text and Markdown writers collapse the spaces and tabs that `text:s` and `text:tab` give, and write
  a line break as a space; HTML keeps them.
