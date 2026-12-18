# Architecture

The code is a Cargo workspace at the repository root (`Cargo.toml`, `crates/*`). Each
layer is one or more crates. Keep the layers separate, and make each one testable
alone. Cargo does not permit cyclic dependencies between crates.

## The PDF layers

`omnidoc-pdf` parse · `omnidoc-filter` stream decode · `omnidoc-content` content-stream
interpreter · `omnidoc-render` the device-independent paint operations (the `Device` trait)
and the geometry types · `omnidoc-raster` bitmap backend (on `vello_cpu`), with the PDF
function objects (`function` module) of its shadings and tint transforms ·
`omnidoc-pdfwrite` PDF-writer backend · `omnidoc` public API, with the SVG-writer backend
(`svgwrite` module) · `omnidoc-cli` thin CLI (binary `omnidoc`).

The structure of a PDF (reading order, headings, tables) is recovered by the `extract`
module of the `omnidoc` crate. It lowers positioned glyphs and ruling lines to the same
box tree that the reflow engine uses. Thus the structure writers also work for a PDF.

## The reflow pipeline

**Reflowable documents** share a second pipeline. These are DOCX, HTML, and each format
that lowers to HTML first: Markdown, text, CSV/TSV, XLSX, XLS, RTF, PPTX, EPUB, ODF
(ODT, ODS, ODP) and images. The frontends that lower to HTML are in the `omnidoc` crate
(`frontends.rs`, `markdown.rs`, `rtf.rs`, `pptx.rs`, `epub.rs`, `xlsx.rs`, `odf.rs`).
This pipeline meets the PDF pipeline at `Device`.

There is **one recursive, format-neutral box model**: `BoxNode` in
`omnidoc-layout-css`. Each node has a resolved `ComputedStyle` (from `omnidoc-css`).
The CSS layout engine (`Engine` in `omnidoc-layout-css`) reads it, and it drives
**each** reflow format. A reflow frontend is a parse and lower step that makes a
`BoxNode` tree:

- DOCX → `BoxNode`: `omnidoc-docx` reads the package into its model. The cascade and
  the lowering are in `crates/omnidoc/src/docx.rs` (`Resolver`, `lower`).
- HTML → `BoxNode`: `omnidoc-html` parses, `omnidoc-css` does the cascade, and
  `omnidoc-layout-css` generates the boxes (`build`).

A frontend never does line breaking or pagination. The engine uses one **inline-layout
core**, `omnidoc-inline`: shaping (`shape`), line breaking (`break_lines`), lines
(`make_line`) and alignment and justification (`place`). `omnidoc-layout` has the shared
output types (`Pages`, `Page`, `Item`). `omnidoc-layout-paint` paints the items of a page
on a `Device` (`paint_page`). Font outlines come from `omnidoc-font`.
`omnidoc-layout-font` loads the faces for reflow text (`@font-face`, a font directory,
system fonts, bundled substitutes) and keeps them in a `FaceCache`.

## SVG

**SVG** is a third frontend. It does NOT go through `BoxNode`, because SVG is not
reflowable. `omnidoc-svg` parses to its own read-only scene (shapes, groups, paint
servers, clips and masks, text, filters). `omnidoc-svg-draw` paints that scene directly
on a `Device`. It uses `omnidoc-css` for the cascade, `omnidoc-inline` for text shaping,
and `omnidoc-font` and `omnidoc-layout-font` for faces. `shape` is a function apart from
line breaking, so SVG does not use `break_lines`, `make_line` or `place`.
`omnidoc-svg-filter` holds the filter pixel math. `omnidoc-filtereffects` is a parser
for the CSS `filter` function list, with no dependencies. The SVG frontend and the HTML
filter path of `omnidoc-layout-paint` both use it.

SVG goes into HTML and EPUB through the `VectorScene` trait and the `VectorItem` item
(`Item::Vector`) of `omnidoc-layout`, beside the image items. `omnidoc-layout-paint`
paints it (`paint_vector`). This seam keeps an embedded SVG **vector** in a PDF, not a
bitmap. If you send it through the raster image path, the PDF gets a bitmap again, and
nothing reports it.

## The `Device` seam

The `Device` trait (`omnidoc-render`) is the seam. The PDF interpreter, the reflow
engine (DOCX/HTML) and the SVG painter do not know the backend. Thus you can add a
backend and not change parsing, interpretation or layout. (`omnidoc-svg` and
`omnidoc-layout-paint` use the `Shading` type of `omnidoc-raster` for gradients.)

The SVG writer (`svgwrite` module of `omnidoc`) shows what that seam gives. All three frontends paint through
`Device`, so one backend gives vector SVG output for **each** input format, PDF also,
with no work for each format. `Document::write_svg` paints through `paint_vector`
(`crates/omnidoc/src/document.rs`), not through the laid-out pages. An open PDF has no
laid-out pages, so a writer that reads them works only for reflow documents. This is
why `Document::write_pdf` is reflow-only. `paint_vector` gives the `Device` to each
frontend. `omnidoc_raster::run_page` does the PDF page setup for the raster and the SVG
backends, so the two cannot become different.

The `Device` trait is not an extension point. Each implementation is in this
repository, and no function of the `omnidoc` crate accepts a `Device` from the caller.

## Threads and faults

`Document::rasterize_pages` renders pages on `RasterOptions::workers` threads
(`std::thread::scope`). All threads read the same `Document`.

One bad page must not stop a batch. The layout and the paint of a page run in
`std::panic::catch_unwind`. A panic there becomes an error or an empty page for that
page only.

## What the API does not have

- **No cancellation.** There is no context, token or deadline (owner decision). The
  HTTP loader has a time limit of 30 s for each request. See "Cancellation" in
  [port/PORTING.md](port/PORTING.md).
- **No region rendering.** Go `RasterizePageRegion` is not ported (owner decision). See
  "Region rendering" in [port/PORTING.md](port/PORTING.md).

## Resources and HTTP

`omnidoc-resource` loads the resources that a document refers to: stylesheets, images
and fonts. `DirLoader` reads them from a directory. `HttpLoader` fetches them over
HTTP(S) with `ureq` and `rustls`. `Document::open_url` uses it for the page and for its
resources. `ring`, which `rustls` uses, is the only C code in the build.
