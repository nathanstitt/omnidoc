![omnidoc — any document to any other document](docs/assets/omnidoc-banner.svg)

[![CI](https://github.com/nathanstitt/omnidoc/actions/workflows/ci.yml/badge.svg)](https://github.com/nathanstitt/omnidoc/actions/workflows/ci.yml)
[![MIT](https://img.shields.io/badge/license-MIT-c8401a?labelColor=211c17)](LICENSE)

omnidoc is a document toolkit in Rust. It parses, lays out, rasterizes, extracts,
converts and edits documents. It has its own PDF interpreter and its own CSS layout
engine. It has no native bindings and no copyleft dependencies.

omnidoc reads and writes fifteen formats, and converts between any two of them.

Version 2.0 is the Rust port of the Go module. The Go library is not available from
version 2.0, and there is no Go binding. The record of the port is
[docs/port/PORTING.md](docs/port/PORTING.md) and
[docs/port/PARITY-CONTRACT.md](docs/port/PARITY-CONTRACT.md).

## Fifteen formats, in and out

Each supported format is an input **and** an output. All 225 ordered pairs convert.
A conversion from a format to the same format gives `ErrorKind::SameFormat`.

> `pdf` · `docx` · `xlsx` · `pptx` · `epub` · `rtf` · `html` · `md` · `txt` · `csv` · `tsv` · `png` · `jpeg` · `webp` · `svg`

SVG is vector in **both** directions. A standalone `.svg` or `.svgz` file opens as a
vector page and converts to PDF as path operators, not as an image. On output, each
document (a PDF also) becomes `<path>` geometry, `<clipPath>` and `<mask>`, not a
bitmap in an `<image>`. Text is written as glyph outlines. Thus it renders the same
everywhere, but you cannot select it. Each glyph has an `aria-label` with its source
characters. As with image output, one SVG file holds one page.

Two things still embed a bitmap, only where SVG has no equivalent: the rasterized
input of a filter, and a gradient that cannot describe its own geometry. Each
gradient from a PDF `/Shading` is in the second group. CSS and SVG gradients become
`<linearGradient>` and `<radialGradient>`. See [docs/SVG.md](docs/SVG.md).

Five formats are input-only: **`heic`**, **`xls`**, **`odt`**, **`ods`** and **`odp`**.

- HEIF/HEIC still images decode through the HEVC intra decoder in the
  `omnidoc-hevc` crate. Thus an iPhone photo converts to each of the fifteen outputs,
  and goes into an HTML or EPUB `<img>` with no change.
- Legacy Excel `.xls` workbooks (BIFF8, and BIFF5/BIFF7) are read by the
  `omnidoc-cfb` and `omnidoc-xls` crates into the same model as `.xlsx`.
- OpenDocument text, spreadsheets and presentations (`.odt`, `.ods`, `.odp`, and
  their templates) are read to HTML, which the HTML pipeline then converts. The text
  and the structure are read, not the styles. See `FEATURES.md` for each skip.

WebP input can be lossy VP8, lossless VP8L, and alpha. WebP output is lossless
VP8L, so it replaces PNG, not JPEG.

```sh
omnidoc convert report.docx report.pdf         # typeset through the CSS engine
omnidoc convert https://example.com page.png   # fetch, lay out, rasterize
omnidoc convert statement.pdf tables.xlsx      # tables from ruling lines and whitespace
omnidoc convert book.epub book.docx            # ebook to Word, with the images
omnidoc convert notes.md deck.pptx             # each heading becomes a slide
omnidoc convert photo.heic photo.webp          # iPhone photo to lossless WebP
omnidoc convert diagram.pdf diagram.svg        # PDF to SVG paths, not a bitmap
omnidoc convert -v scanned.pdf notes.md        # report what did not convert
omnidoc rasterize input.pdf --page 1 --out page1.png --dpi 150
```

Conversions **degrade, they do not fail**. When a page cannot be read or a
construct is not supported, omnidoc skips it and converts the remaining document.
To find out what was skipped, use `-v`. It writes each degradation to stderr: a
skipped page, a font that could not be resolved, a construct that was dropped.
`-v` is off by default. Use it when an output has less content than the input.
With `--log-format json`, `-v` writes one JSON object for each degradation, with
its level, target, message and the spans (the document, the page) that it is in.

`convert` finds the input format from the **content first** (magic bytes, OPC/zip
classification, HTML sniffing), then from the extension. It finds the output format
from the output extension. `--from` and `--to` override the two. HTML input can also
be an `http(s)` URL. omnidoc then resolves relative resources, `data:` URIs and web
fonts. Image and SVG output write one page by default. To write more pages, use
`--pages all` and a `%d` in the output name (`page-%d.png`, `page-%d.svg`).

There are two types of thumbnail:

- `--max-width` and `--max-height` fit the render in a bound. You do not need to
  know the page sizes before.
- `--crop <strategy> --crop-size WxH` fills an exact pixel box. The strategies are
  `center`, `north`, `south`, `east`, `west` and `saliency`. For example, a crop
  gives a 720×720 square, where a fit gives 720×540.

`--crop saliency` selects the window from the image content: Sobel edge energy,
saturation, a skin-colour term and a centre term. It uses no model.

Run `omnidoc convert -h` and `omnidoc rasterize -h` for all the flags.

## Quick start

Download the archive for your platform from the
[GitHub releases](https://github.com/nathanstitt/omnidoc/releases). Or build the CLI
from source (Rust 1.92 or later):

```sh
cargo install --git https://github.com/nathanstitt/omnidoc omnidoc-cli
```

The library crate is `omnidoc`. It is not on crates.io. Add it as a git dependency:

```toml
[dependencies]
omnidoc = { git = "https://github.com/nathanstitt/omnidoc" }
```

```rust
use omnidoc::{convert, convert_file, ConvertOptions, Document, Format, OpenOptions, RasterOptions};

// `open` finds the format from the content and the name: PDF, DOCX, XLSX, EPUB, RTF, HTML, ...
let doc = Document::open("input.pdf", OpenOptions::new())?;

// Rasterize one page. `rasterize_pages` renders many pages on `workers` threads.
let opts = RasterOptions { dpi: Some(150.0), ..Default::default() };
let pixmap = doc.rasterize_page(0, &opts)?;

// Or convert in one call, from any input format to any output format.
convert_file("report.docx", "report.pdf", &ConvertOptions::default())?;

// Streams also work. Give the formats when there is no file name.
let opts = ConvertOptions {
    from: Format::Pdf,
    to: Format::Markdown,
    ..Default::default()
};
convert(input, &mut output, &opts)?;
```

For a host that receives uploads: `Document::open_reader` and
`Document::open_bytes_as` accept data that has no file name. `Format::from_mime`
maps a content type to a format, and `Format::valid_input` tells if omnidoc can
read it. `Document::open_url` opens a web page. `omnidoc::encode_image` writes a
`Pixmap` as PNG, JPEG or WebP. Each error is an `omnidoc::Error`.
`Error::kind` gives its `ErrorKind`, and `source()` gives the cause. Match on
the kind, not on the text.

The degradations are `tracing` events at level WARN. Each call that works on a
document opens a span (`omnidoc.open`, `omnidoc.rasterize`, `omnidoc.write`,
`omnidoc.convert`), and the worker threads of a call carry the subscriber and
the span of the caller. To see the warnings, install a subscriber, for example
with `tracing-subscriber`:

```rust
tracing_subscriber::fmt()
    .with_max_level(tracing::Level::WARN)
    .with_writer(std::io::stderr)
    .init();
```

Install a global subscriber, as above. With only scoped subscribers
(`tracing::subscriber::with_default`), `tracing-core` can record a log call as
"never" when a thread with no subscriber reaches it first, and a scoped
subscriber then does not get that event.

The API has no cancellation (no context, token or deadline), and no region
rendering. These are owner decisions. See the sections "Cancellation" and
"Region rendering" in [docs/port/PORTING.md](docs/port/PORTING.md).

## How it works

Three routes go through the code. They all meet at one format-neutral CSS box tree
and one backend-independent paint interface, the `Device` trait.

```text
 DOCX · HTML · Markdown · text       ┌────────────────────────────┐
 CSV/TSV · XLSX/XLS · RTF · PPTX     │  one CSS layout engine     │     Device (omnidoc-render)
 EPUB · PNG/JPEG/HEIC · http(s) URLs │  (omnidoc-layout-css)      │     ├─ raster   → PNG · JPEG · WebP
   frontends lower to a shared  ───▶ │  blocks · inlines ·        │ ──▶ ├─ pdfwrite → PDF
   box tree (BoxNode)                │  floats · tables ·         │     │  (selectable text)
                                     │  flex · grid ·             │     └─ svgwrite → SVG
        │                            │  paged media               │
        │                            └────────────────────────────┘
        └───▶ structure writers walk the box tree, not pixels:
              Markdown · text · HTML · DOCX · RTF · PPTX · EPUB · CSV/TSV · XLSX

 PDF ──▶ parse (omnidoc-pdf) ──▶ filters ──▶ interpret (omnidoc-content) ──▶ Device
              └───▶ extraction (omnidoc crate, extract module): positioned glyphs + ruling lines
                    → reading order (XY-cut) + table recognition → the same box tree
```

- **The PDF pipeline** parses and interprets real-world PDFs: classic and stream
  cross-reference tables, object streams, repair of broken files, RC4, AES-128 and
  AES-256 encryption, the filters (Flate, LZW, CCITT G3/G4, DCT, JBIG2 and others),
  embedded TrueType, CFF, Type 1 and CID fonts, blend modes, shadings, clipping and
  inline images.
- **The reflow engine** is a CSS 2.1+ layout engine: cascade, floats, absolute
  positioning, Appendix E stacking, the two table border models, multi-line flexbox,
  grid, web fonts (WOFF1 and WOFF2), CSS counters, bidirectional text (UAX #9) with
  Arabic shaping, and CSS Paged Media (`@page`, margin boxes, named pages, running
  headers and footers). DOCX lowers into this engine. It does not have a separate
  renderer.
- **The structure writers** convert by a walk of the box tree. Thus the headings and
  tables that omnidoc recovers from a PDF become Markdown headings and pipe tables,
  and `pdf → xlsx` extracts tables that a spreadsheet can use.

The raster backend is `vello_cpu`. The HTTP loader is `ureq` with `rustls`. For the
layers and the crates, see [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

## Office models for editing

Two crates are models for programs that edit files, not only convert them:

- **`omnidoc-xlsx`** reads and edits spreadsheets. `File::edit` opens a workbook
  and `File::save` writes it. The parts that no edit touched keep their stored
  bytes. The editor has typed cell writes, style patches, conditional formats,
  comments, pivot tables, defined names, frozen panes and merges.
- **`omnidoc-docx`** is a document model with a reader and a writer.
  `Document::open_bytes` reads a package into the model, and `Document::to_bytes`
  writes a model as a package.

## Why?

The high-fidelity alternatives (PDFium, MuPDF, Poppler) are C or C++ libraries that
need native bindings, or have copyleft licences, or both. omnidoc implements the full
stack itself: PDF interpretation, font parsing, CSS layout, rasterization and OOXML.
It builds as a single binary and stays MIT. The dependencies have permissive
licences. [docs/DEPENDENCIES.md](docs/DEPENDENCIES.md) lists them with the reason for
each.

The only C code in the build is `ring`, which `rustls` uses for TLS in the HTTP
loader. Thus a cross build needs a C compiler for the target.

omnidoc was made for [tinycld](https://github.com/tinycld). There it makes document
thumbnails, extracts text, and edits xlsx and docx files for the
[calc](https://github.com/tinycld/calc) and [text](https://github.com/tinycld/text)
packages.

## Limitations

A construct that is not supported degrades, it does not crash. You get a skip and a
log line, or a typed error (`ErrorKind::UnsupportedFormat`,
`ErrorKind::PageOutOfRange`, and others). One bad page does not stop a batch. The
gaps to know about:

- **Bidi/RTL is implemented but not complete.** `direction: rtl` mirrors tables,
  flex and grid. Text reorders per UAX #9 (with bracket mirroring). Arabic shapes
  with connected letterforms through the bundled Noto faces. RTL PDFs extract in
  reading order.
- **PDF text with no `/ToUnicode` map.** Type0/CID text in a font with no
  `/ToUnicode` map extracts as unknown characters. It still *renders* correctly.
- **No OCR.** Scanned PDFs rasterize, but they give no text.
- Grid has no subgrid. JPEG 2000 images and PDF tiling patterns are skipped. A
  password-protected PDF opens only if its user password is empty.
- **Pagination splits blocks, tables and lines, but not flex or grid items.** A flex
  or grid item that is taller than a page moves to the next page as one unit. The
  engine sizes these items together, and a split would need a new layout for each
  page.
- **HEIC is stills-only and read-only.** HEIF image *sequences* (`msf1`) and AVIF
  give an error, and omnidoc does not write HEIC. Decoding is intra-only 4:2:0 at
  8 or 10 bits (Main, Main 10, Main Still). P and B slices, range extensions and
  more than 10 bits give an error. omnidoc does not approximate them.
- **XLS is read-only, and reads cached values.** A formula cell has its cached
  result. `Cell::formula` stays empty, because the reader does not decode formula
  tokens to text. Defined names, hyperlinks, notes, conditional formats and charts
  are not read. A password-protected workbook gives `xls: workbook is encrypted`.
- **WebP is stills-only, and writes lossless.** An animated WebP gives an error.
  Output is VP8L, so expect PNG-sized files, not JPEG-sized files.
- **No cancellation and no region rendering** in the API (see "Quick start").

[FEATURES.md](FEATURES.md) is the full list of features.

## Layout of the codebase

The Cargo workspace is at the repository root (`Cargo.toml`, `crates/*`).

| Area | Crates | Responsibility |
|------|--------|----------------|
| PDF | `omnidoc-pdf`, `omnidoc-filter`, `omnidoc-content`, `omnidoc` (`extract` module) | Parse, decode streams, interpret content, recover structure |
| Frontends | `omnidoc-html` + `omnidoc-css`, `omnidoc-docx`, `omnidoc-xlsx`, `omnidoc-xls` + `omnidoc-cfb`, `omnidoc-heif` + `omnidoc-hevc`, `omnidoc-svg`; EPUB, PPTX, RTF and Markdown in `omnidoc` | Parse each format, lower it to the shared box tree |
| Layout | `omnidoc-layout-css`, `omnidoc-inline`, `omnidoc-layout`, `omnidoc-layout-paint` | The box model and the CSS engine, shaping and line breaking, the laid-out pages, the paint of a page |
| Fonts | `omnidoc-font`, `omnidoc-layout-font` | SFNT, WOFF, WOFF2, Type 1 and CFF parsing, system and bundled fonts, fallback for each script |
| Backends | `omnidoc-raster`, `omnidoc-pdfwrite`; the SVG writer (`svgwrite` module) and the structure writers (`write` module) in `omnidoc` | Pixels, PDF, SVG and structure output |
| Support | `omnidoc-render`, `omnidoc-resource`, `omnidoc-xml`, `omnidoc-zip`, `omnidoc-filtereffects`, `omnidoc-svg-draw`, `omnidoc-svg-filter` | The `Device` trait, resource loading, XML and ZIP readers (with the number grammar and the case mapping of the formats), SVG paint and filters |
| API / CLI | `omnidoc`, `omnidoc-cli` (binary `omnidoc`) | Public entry points, format detection, the conversion matrix |
| Tools | `html-bench` | Times the HTML pipeline on one document |

The `omnidoc` crate is the public API. The other crates are engine detail. The table
shows how the work is divided. It does not define an API.

The `Device` trait (crate `omnidoc-render`) is the seam. Parsing, interpretation and
layout do not know which backend they paint into. Thus a new backend does not change
them.

The `Device` trait is **not** an extension point. Each implementation is in this
repository, and no function of the `omnidoc` crate accepts a `Device` from the
caller. The trait has 15 methods. If you want to write a backend, open an issue.
This is a choice about what to promise, not a technical limit.

## Testing

The tests are the unit and integration tests in the crates:

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

[docs/TESTING.md](docs/TESTING.md) has the rules and the traps.

## Contributing and security

Contributions are welcome. [CONTRIBUTING.md](CONTRIBUTING.md) gives the two hard
constraints (no native bindings, and a short list of MIT-compatible dependencies)
and what a change must include. Known open work is in
[docs/BACKLOG.md](docs/BACKLOG.md). [docs/SCOPE.md](docs/SCOPE.md) records what is
out of scope.

This library parses untrusted documents. A crash, a hang or an unbounded allocation
from a malformed file is a vulnerability. Report these privately.
[SECURITY.md](SECURITY.md) has the process and the threat model.

The changes between releases are in [CHANGELOG.md](CHANGELOG.md).

## License

MIT. See [LICENSE](LICENSE).

All code that is compiled into omnidoc has an MIT-compatible licence.

**The bundled fonts are embedded in the binary** (`include_bytes!` in the
`omnidoc-font` crate), and ship with each program built from it. All have
permissive licences, and you can redistribute them:

- TeX Gyre Heros and TeX Gyre Termes: GUST Font License (an LPPL instance).
- Inconsolata, Noto Sans Hebrew and Noto Naskh Arabic: SIL Open Font License 1.1.
  None declares a Reserved Font Name, so they ship with their original names. See
  the `LICENSE-*.txt` files in
  [`crates/font/assets/standard/`](crates/font/assets/standard/).
- The Go fonts (Go Regular, Bold, Italic, Bold Italic) by Bigelow & Holmes: a
  BSD-style licence. See
  [`crates/font/assets/gofont/README`](crates/font/assets/gofont/README).
