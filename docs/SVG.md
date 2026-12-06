# SVG — status and open work

SVG ships as an input format (8 PRs: core, styling, paint servers, groups/clip/mask,
`use`/`symbol`/markers, text, filters, HTML/EPUB integration) and as an **output** format
(`crates/omnidoc/src/svgwrite.rs`). The full shipped inventory is in [../FEATURES.md](../FEATURES.md); this
file holds what is NOT done.

**Vector-native throughout.** An SVG reaching PDF via `<img>`, inline markup,
`background-image`, or an EPUB cover emits real path operators, never a rasterized image —
asserted on the emitted PDF, not on pixels. Routing SVG through the raster image path
(`ImageCache` in `crates/layout-css/src/images.rs`) would silently undo that; use the
`omnidoc_layout::VectorScene`/`VectorItem` seam instead.

## Not implemented — the SVG WRITER (`crates/omnidoc/src/svgwrite.rs`)

- **`<text>` output with embedded fonts.** Glyphs are emitted as `<path>` outlines. The pipeline
  already carries what real text needs (`omnidoc_render::GlyphRef` has `face`, `gid` and `chars`,
  and the concrete `omnidoc_font::Face` is recoverable through `GlyphFace::as_any`, exactly as
  `crates/pdfwrite/src/device.rs` does), so the blocker is purely font embedding:

  - there is **no WOFF/WOFF2 encoder** in the repo — `decode_woff1`/`decode_woff2`
    (`crates/font/src/woff.rs`) are decode-only and `pub(crate)`. WOFF2 output would need a
    Brotli encoder.
  - decisively, the bundled substitutes are **TeX Gyre Type1 `.pfb`** (`crates/font/assets/standard/`),
    which browsers cannot load through `@font-face` at all — so the default-font case, the common
    one, cannot produce working `<text>` regardless of the encoder.

  Closing it means a text mode in `SvgOptions` emitting `data:font/ttf;base64` `@font-face` for SFNT
  faces and falling back to outlines otherwise, mirroring pdfwrite's per-glyph
  embeddable-or-outline degradation. The registry would mirror `FontEmbedder` in
  `crates/pdfwrite/src/font.rs` (a table keyed by face, with deterministic ordering), swapping `/F0`
  names for CSS families. Note it could **never cover PDF input**: `draw_glyph` in
  `crates/content/src/interp.rs` calls `Device::fill_glyph` with an already-flattened outline and
  `omnidoc_content::Glyph` carries no face or glyph id, so PDF text would need a new interpreter
  seam. Scope it to reflow inputs.

- **Glyph hoisting does not apply to PDF input.** Reflow input (HTML/DOCX/SVG) reaches the
  Device through `draw_glyph`, which carries `face`+`gid`, so each outline is defined once in
  `<defs>` and referenced with `<use>` — measured 9.2× smaller on a text page. A PDF's text
  arrives through `fill_glyph` with an already-flattened, already-positioned outline
  (`draw_glyph` in `crates/content/src/interp.rs`), so there is no identity to key a definition on
  and every occurrence emits its own inline path.

  This shares a root cause with the deferred `<text>` mode above — both need
  `omnidoc_content::GlyphSource` to surface the face and the glyph id so the interpreter can
  populate a `GlyphRef`. Doing that once would fix
  both, and would shrink PDF-to-SVG output on text-heavy documents by roughly the same factor.

- **Native `<clipPath>` for a clip-path union.** `Device::build_clip_mask` returns
  `GroupMask` (`Arc<AlphaMask>`), which collapses the `MaskPath` union to pixels, so a group's clip
  is embedded as a rasterized `<mask>`. SVG can express the union natively and would stay
  resolution-independent, but only by keeping the path list, which the return type forbids. The
  way around it is the one `crates/pdfwrite/src/device.rs` uses for its soft masks: recognize a
  mask that the backend built by identity (`Arc::ptr_eq`) — see the notes on the `Device` trait
  in `crates/render/src/device.rs`.

- **PDF-sourced gradients rasterize.** `Shader::describe` is gated on `alpha_from_fn`
  (`crates/raster/src/shading.rs`), so only CSS/SVG-constructed gradients describe themselves; a
  gradient that came from a PDF `/Shading` dictionary takes the sampled-`<image>` fallback. This
  is an upstream decision (round-tripping a parsed shading back into a description risks the
  CMYK/component-count confusion `alpha_from_fn` exists to avoid), not a writer limitation.
  Gradients from HTML/SVG input stay native.

- **Stroke width is isotropic on the PDF path.** `stroke_paint` in `crates/content/src/interp.rs` scales line width by
  `ctm.scale_factor()`, a single scalar, so a non-uniform CTM loses stroke anisotropy before the
  Device sees it. Pre-existing and inherited, not introduced by the writer; SVG's `vector-effect`
  cannot recover it.

- **No round-trip test.** No test reads the SVG output back through `crates/svg` and compares
  pixels. The Go round-trip tests were deleted at cut-over. Their results apply to a new test:
  of 35 core fixtures, 18 were pixel-compared and 17 were skipped, because they measure a READER
  gap and not the writer. 10 emit `<image>` (9 `image-*` plus `inline-image`), 5 are `shading-*`
  (PDF shadings are not self-describing upstream, so they take the sampled-`<image>` fallback and
  hit the same gap), and 2 are `blend-*` (`mix-blend-mode` is not honored by the reader).
  Implementing `<image>` in the reader would close 15 of the 17. On the 45 pages of the htmldoc
  specimen, 8 pages embed an `<image>` and need a loose bound until the reader draws `<image>`.

- **A cross-backend antialiasing seam at gradient edges.** Measured (in Go) on htmldoc page 39: the only
  pixels differing between a direct raster and the SVG round-trip are the single antialiased rows
  at each gradient swatch's top and bottom edge — 1920 of 907200 (0.21%), max channel delta 33,
  with every interior pixel byte-identical. The raster path fills a rect directly; the SVG path
  fills a `<rect>` carrying a gradient reference, and the two rasterizations disagree on edge
  coverage by a fraction of a pixel. A round-trip test needs a budget of 0.3% rather than 0.2%
  for this reason alone, with a per-channel tolerance of ±4.

## Not implemented — the SVG READER (`crates/svg`)

- **`<image>`**, which the writer now emits (for raster content, masks, and sampled shadings) and
  the reader cannot draw. Verified by measurement: a document whose only content is a solid-blue
  `<image>` rasterizes blank white.

  This is the single highest-value gap to close. It blocks 15 of the 17 skipped round-trip
  fixtures (see above), and it also silently breaks **masks on re-read**: `svgwrite` emits a
  group's mask as `<mask mask-type="alpha">` wrapping an `<image>`, so on the way back in the
  mask content renders as nothing, which SVG interprets as "masked out entirely" — a masked
  element disappears rather than showing at partial coverage. The emitted markup is correct
  (browsers render it), so this is a reader limitation, not a writer one.

- **`<textPath>`** (44 corpus fixtures) — needs arc-length parameterization of an `omnidoc_render::Path`
  plus per-glyph tangent frames. `omnidoc_render::vertices` gives tangents at *vertices*, not at an
  arbitrary distance along a curve, so it is a start and not a solution. Degrades to a straight
  baseline with a log.

- **`writing-mode` — remaining work.** Vertical `<text>` ships (see FEATURES.md): the pen walks
  down the page, `text-orientation` turns each glyph, and `text-anchor`, decorations and bidi
  reordering all follow the run's own axis. What is left:

  - **Four resvg fixtures are held back**, of the 23 in the upstream `text/writing-mode/` tranche:
    `japanese-with-tb`, `tb-and-punctuation`, `mixed-languages-with-tb`, and
    `mixed-languages-with-tb-and-underline`. Each is set in CJK, no bundled face covers it, and
    they render as columns of `.notdef` boxes — committing those goldens would lock in tofu as
    expected output. They land with a CJK face, if one is ever vendored (check `DEPENDENCIES.md`).
    The other 19 were in `testdata/svg/resvg/text/writing-mode/`, which was deleted at cut-over.
  - **Missing glyphs on the SVG text path.** In Go, the held-back fixtures rendered full columns
    of `.notdef` with no log line. The Rust SVG text path (`crates/svg-draw/src/text.rs`) gives
    its logger to `shape` (`crates/inline/src/shape.rs`), which writes `no glyph for U+…` one time
    for each character. No test checks this line on the SVG path yet.
  - **Multi-line stacking.** One `<text>` is one vertical run, so `vertical-lr` places its run
    identically to `vertical-rl` — the two differ only in the side subsequent lines stack from.
    SVG 1.1's `tb`/`tb-rl` resolve onto `vertical-rl`.
  - **`glyph-orientation-vertical`/`-horizontal`**, the deprecated SVG 1.1 spellings of what
    `text-orientation` now does. Not parsed; a document using them gets the `mixed` default.
  - **letter-spacing/word-spacing on an UPRIGHT vertical run.** Those are defined along the inline
    axis, and an upright glyph's advance comes from the font's vertical metric rather than from the
    spacing-adjusted horizontal one. A *sideways* run honours them, since it advances by the
    adjusted horizontal extent.

- **Filters not implemented** (each renders the element unfiltered with a log): `feTurbulence`,
  `feConvolveMatrix`, `feDiffuseLighting`/`feSpecularLighting` + light sources, `feMorphology`,
  `feImage`, `feTile`, `feComponentTransfer`, `feDisplacementMap`. `enable-background` is dropped
  outright (removed from the spec, implemented by no browser), as is `<tref>`.

## Known approximations

- **`preserveAspectRatio` on an EMBEDDED SVG** — `fit_scene_to` (`crates/layout-css/src/svg.rs`) scales per-axis, so a CSS box whose
  aspect differs from the document's squashes where a browser re-applies the SVG's own
  `preserveAspectRatio` against the used size and letterboxes. Exact whenever CSS sizing preserved
  the ratio (unsized `<img>`, one axis given, matching box) — the common case. Needs the parsed
  value retained on `omnidoc_svg::scene::Scene`; `Scene::parse_with_host` consumes it into `root_m` and discards it.

- **A non-uniform transform rasterizes a filter region at the wrong aspect** — `filter_space` derives
  a single uniform scale (`crates/svg-draw/src/filter.rs`); a per-axis filter space threaded through
  `filter_m`/`post_m` and every primitive's subregion math would fix it. One corpus fixture measures
  2.78% differing pixels; the tolerance was NOT widened to hide it.

- **Only some computed CSS properties inherit across the HTML→SVG boundary.** Inline `<svg>` is
  REPLACED content: box generation re-serializes the markup and `crates/svg` re-parses it through
  `Scene::parse_with_host(data, host)`. The `HostContext` (`crates/svg/src/cascade.rs`,
  filled by `svg_host_context` in `crates/layout-css/src/replaced.rs`) carries the author style
  sheets, the ancestors, `color`, the font size and the font family. No other inherited property
  crosses, for example `letter-spacing` and `word-spacing`. Measured in Go:
  `<div style="letter-spacing:20px"><svg><text>III</text></svg></div>` renders ink spanning
  x=[2..26], identical to no declaration at all, while an SVG-internal `letter-spacing="20"`
  correctly spans x=[2..106].

  Closing it means adding the other inherited values to `HostContext` and seeding the SVG root's
  `Style` from them — a change worth doing once for the entire inherited set, not one property
  at a time.
