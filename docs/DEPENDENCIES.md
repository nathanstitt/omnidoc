# Rust dependencies

These rules are mandatory. A change that breaks a rule is wrong, whatever it gives.

- Pure Rust. No C library, no binding, no WASM engine. No PDFium, MuPDF or Poppler.
  One exception: the HTTP loader compiles C code through `ring`. The owner selected `ureq` with
  `rustls` on 2026-12-05 (`port/PORTING.md`, "HTTP loader"); `rustls` uses `ring`. It is the
  feature `http` of `omnidoc-resource`, which `omnidoc` turns on.
- The project licence is MIT. No GPL, AGPL or MPL dependency. Accepted licences: MIT,
  BSD-2-Clause, BSD-3-Clause, Apache-2.0, Zlib, 0BSD, Unicode-3.0, Unicode-DFS-2016, ISC,
  CDLA-Permissive-2.0. The allow list of `deny.toml` and the accepted list of `about.toml` (at
  the repository root) are this list; CI (`cargo deny check`, job `licenses`) refuses a crate
  with another licence.
- Record each new direct dependency here with its reason.

| Crate | Licence | Used by | Reason |
| --- | --- | --- | --- |
| `vello_cpu` 0.4 | Apache-2.0 OR MIT | `raster` | Rasterizer. Selected by benchmark over `tiny-skia` (see `port/PORTING.md`). Features: `std`, `u8_pipeline` only |
| `miniz_oxide` 0.8 | MIT OR Zlib OR Apache-2.0 | `filter`, `font`, `zip`, `pdfwrite` | Inflate (and WOFF 1 tables); deflate for the zip writer of the XLSX editor and for the streams of the PDF writer. The core API with one non-wrapping buffer gives the Go result on corrupt streams |
| `md-5` 0.11, `sha2` 0.11, `aes` 0.9 | MIT OR Apache-2.0 | `pdf`; `sha2` also `omnidoc` | The Standard security handler. RC4 and CBC are written in `crypt.rs`. In `omnidoc`, `sha2` gives the file names of the images that a writer exports to a directory |
| `libm` 0.2 | MIT | `css`, `raster`, `render`, `svg`, `svg-draw`, `svg-filter`, `xml` | `pow`, `sin`, `cos`, `atan2`, `log`, `scalbn` that give the same result on each platform (the platform C library does not) |
| `skrifa` 0.50 (feature `type1`) | MIT OR Apache-2.0 | `font` | Reads SFNT, Type 1 and standalone CFF fonts: outlines, metrics, names, character maps. Replaces `textlayout` |
| `hayro-jbig2` 0.5 | Apache-2.0 OR MIT | `raster` | JBIG2 images. Replaces the vendored Go decoder; equal on the fixtures. 0.5 limits the empty height classes of a symbol dictionary and has the cancel check that gives the work budget of a decode |
| `zune-jpeg` 0.5 | MIT OR Apache-2.0 OR Zlib | `raster`, `layout-css`, `omnidoc` | JPEG images. Chroma interpolation differs from Go `image/jpeg` |
| `html5ever` 0.40 | MIT OR Apache-2.0 | `html` | HTML tokenizer and tree builder. Replaces `x/net/html`. Its dependencies (`markup5ever`, `tendril`, `string_cache`, `web_atoms`, `phf`, `parking_lot`) are MIT or Apache-2.0 |
| `fontdb` 0.23 | MIT | `layout-font` | The list of system fonts and the font matching. Replaces `adrg/sysfont`. `fontconfig-parser` is also a direct dependency on Linux, for the font directories of the scan. It brings `ttf-parser`, `fontconfig-parser`, `roxmltree`, `slotmap` (MIT, Apache-2.0 or Zlib) |
| `harfrust` 0.16 | MIT | `inline` | OpenType shaping (Arabic and its relatives). Replaces the Go HarfBuzz port. It uses the `read-fonts` version of `skrifa` |
| `unicode-bidi` 0.3 | MIT OR Apache-2.0 | `inline` | Bidirectional levels (UAX #9) |
| `png` 0.18 | MIT OR Apache-2.0 | `font`, `layout-css`, `omnidoc`, `omnidoc-cli`, `html-bench` | PNG strikes of colour fonts; PNG images; the PNG encoder of the image outputs |
| `quick-xml` 0.42 (feature `escape-html`) | MIT | `svg`, `xml` (for `xlsx`, `docx` and the other XML readers) | XML tokenizer with namespaces. Replaces `encoding/xml`. A stream reader with no recursion: `roxmltree` 0.20 overflows the stack on a deeply nested document. It brings `memchr` |
| `gif` 0.14 | MIT OR Apache-2.0 | `layout-css` | GIF images (the first frame). Replaces `image/gif`. It brings `weezl` (MIT OR Apache-2.0) and `color_quant` (MIT) |
| `image-webp` 0.2 | MIT OR Apache-2.0 | `layout-css`, `omnidoc` | WebP images. Replaces `x/image/webp`. A lossy image is converted from the planes of its VP8 decoder with the Go formula, so the result is the Go result. In `omnidoc`, the lossless encoder of the WebP output (replaces `nativewebp`). It brings `byteorder-lite` (Unlicense OR MIT) and `quick-error` (MIT OR Apache-2.0) |
| `brotli-decompressor` 5 | BSD-3-Clause OR MIT (used as MIT) | `font` | WOFF2. Replaces `andybalholm/brotli`. It brings `alloc-no-stdlib` and `alloc-stdlib`, which are **BSD-3-Clause only**: permissive, with an attribution clause. Accepted by the owner on 2026-12-03 |
| `comrak` 1.3 (no default features) | BSD-2-Clause | `omnidoc` | Markdown (CommonMark and the GFM table, strikethrough, task-list and autolink extensions). Replaces `goldmark`; the HTML differences are listed in `port/PORTING.md`. BSD-2-Clause is permissive with an attribution clause. It brings `caseless`, `entities`, `typed-arena` (MIT), `memchr-n`, `rustc-hash` (MIT OR Apache-2.0), `unicode-normalization` (with Unicode-3.0) and `finl_unicode` (with **Unicode-DFS-2016**). The owner accepted BSD-2-Clause and Unicode-DFS-2016 on 2026-12-03 |
| `encoding_rs` 0.8 (feature `alloc` only) | (Apache-2.0 OR MIT) AND BSD-3-Clause | `xls` | The CJK code pages of BIFF5 byte strings (932, 936, 949, 950): the table of each valid two-byte sequence. The decode rules of Go `x/text` are written in `codepage.rs`. The BSD-3-Clause part is the WHATWG index data. It brings `cfg-if` (MIT OR Apache-2.0). The single-byte code pages are tables generated from Go `x/text` |
| `regex` 1.13 (features `std`, `perf`, `unicode-case`) | MIT OR Apache-2.0 | `omnidoc` | The tag scan of EPUB chapters (Go `regexp`). The byte API, with the Go classes written out (`\s`, `[^…]` on bytes, ASCII `\b`), gives the Go matches. It brings `regex-automata`, `regex-syntax`, `aho-corasick` and `memchr` (MIT OR Apache-2.0, or Unlicense OR MIT) |
| `image` 0.25 (no default features; feature `jpeg`) | MIT OR Apache-2.0 | `omnidoc` | The JPEG encoder of the image outputs and of the images that the PDF extraction keeps. Replaces Go `image/jpeg` (encoding) |
| `finl_unicode` 1.5 (feature `categories`) | MIT OR Apache-2.0 (with Unicode-DFS-2016) | `omnidoc` | The letter and digit categories of the PDF extraction (Go `unicode.IsLetter`, `unicode.IsDigit`) |
| `ureq` 2.12 (features `tls`, `gzip`) | MIT OR Apache-2.0 | `resource` (optional feature `http`, on by default) | The HTTP(S) loader, with `rustls` and the Mozilla roots of `webpki-roots`. Replaces Go `net/http`. `ring` compiles C code. It brings `rustls` (Apache-2.0 OR ISC OR MIT), `ring` (Apache-2.0 AND ISC) and `webpki-roots` (CDLA-Permissive-2.0), and `untrusted` and `rustls-webpki` (ISC). The owner accepted ISC and CDLA-Permissive-2.0 on 2026-12-06 |
| `tracing` 0.1.44 (no default features; feature `std`) | MIT | the library crates that log, and `omnidoc-cli` | The log of what a call cannot render or convert: a WARN event for each degradation, and a span for each call that works on a document. The caller installs a subscriber. Replaces the Go log callbacks. It brings `tracing-core` (MIT), `pin-project-lite` (Apache-2.0 OR MIT) and `once_cell` (MIT OR Apache-2.0) |
| `thiserror` 2.0.21 | MIT OR Apache-2.0 | the library crates that can fail (`cfb`, `docx`, `filter`, `font`, `heif`, `hevc`, `html`, `layout-css`, `omnidoc`, `pdf`, `pdfwrite`, `raster`, `resource`, `svg`, `xls`, `xlsx`, `xml`, `zip`) | The `Display`, `Error` and `source()` impls of the error enums. A derive macro only; it adds no runtime code. It brings `thiserror-impl`, `proc-macro2`, `quote` and `syn` (MIT OR Apache-2.0) and `unicode-ident` ((MIT OR Apache-2.0) AND Unicode-3.0), at build time only |
| `clap` 4.6.10 (no default features; features `derive`, `error-context`, `help`, `std`, `suggestions`, `usage`) | MIT OR Apache-2.0 | `omnidoc-cli` only | The flags of `convert` and `rasterize`, from derive structs. Replaces the port of Go `flag`. No `color` feature, so no terminal detection. It brings `clap_builder`, `clap_derive`, `clap_lex`, `anstyle`, `heck` (MIT OR Apache-2.0) and `strsim` (MIT) |
| `tracing-subscriber` 0.3.23 (no default features; features `fmt`, `json`, `registry`, `std`) | MIT | `omnidoc-cli` only (and `omnidoc-testlog`, with `registry` and `std` only) | The `-v` report of the command line: text lines, or JSON lines with `--log-format json`. It brings `sharded-slab` (MIT), `thread_local`, `lazy_static`, `cfg-if` (MIT OR Apache-2.0); and for `json`: `tracing-serde` (MIT), `serde`, `serde_core`, `serde_json`, `itoa` (MIT OR Apache-2.0), `zmij` (MIT) and `memchr` |

`base64` 0.22 (MIT OR Apache-2.0), in `omnidoc`: the PNG data URLs of the SVG writer, and the
tests. The crate
`omnidoc-testlog` (not published) collects the messages of the `tracing` events in tests.

Optional, behind the feature `serde` of `omnidoc-docx` and `omnidoc-xlsx` (off by default, so the
default build is unchanged). The reason is one: the Ferrobase `convert` service sends a document
or workbook model across a process pipe and to JavaScript.

- `serde` 1 (MIT OR Apache-2.0; features `derive`, `rc`): `Serialize` and `Deserialize` of the
  model types. `rc` is for `Arc<Style>`. It brings `serde_core` and `serde_derive` (with
  `proc-macro2`, `quote` and `syn`, at build time only).
- `base64` 0.22 (MIT OR Apache-2.0): the byte fields of the model (images, media, raw XML) as
  base64 text. The same version as in `omnidoc`.
- `serde_json` 1 (MIT OR Apache-2.0): a dev-dependency of the two crates only, for the tests of
  the form.

Planned, not added yet: `wuff`, `moxcms`, `rayon`.

Fuzz only, in `fuzz/` (a separate Cargo workspace: the library build and the release archives do
not contain these crates):

| Crate | Licence | Used by | Reason |
| --- | --- | --- | --- |
| `libfuzzer-sys` | MIT OR Apache-2.0 (the libFuzzer C++ code that it builds is Apache-2.0 WITH LLVM-exception) | `fuzz` | The entry point of each cargo-fuzz target. C++, so it is allowed only here, outside the library build |
| `arbitrary` | MIT OR Apache-2.0 | `fuzz` (through `libfuzzer-sys`) | Its dependency. The targets do not use it directly |

Rejected: `hayro-font` (it is tied to the PDF object types of `hayro-syntax`, and `skrifa` reads
Type 1 and standalone CFF itself); `cssparser`, `selectors`, `lightningcss` (MPL-2.0); `heic` (AGPL); `tiny-skia` (slower
and coarser antialiasing than `vello_cpu` on the recorded corpus); `hayro-ccitt` and `weezl` (the
Go CCITT and LZW decoders are project code, and a direct port gives the Go result on damaged
streams); `flate2` (its streaming decoder accepts a match distance before the start of the
output); `zip` 9.9 (it merges entries with the same name, refuses a disk number other than
0, checks a CRC of 0, does not check the data descriptor, and changes the bytes that the
writers give; see `port/PORTING.md`, "Own code where a crate exists").

## Licences of the full tree

62 crates on 2026-12-01: all are MIT, Apache-2.0, Zlib, 0BSD or Unicode-3.0 (the `icu`-family
data crates that `vello_cpu` brings). The owner accepted Zlib, 0BSD and Unicode-3.0 on 2026-12-01:
they are permissive and compatible with the MIT licence of the project. On 2026-12-03 the owner
accepted BSD-3-Clause (`alloc-no-stdlib`, `alloc-stdlib`), BSD-2-Clause (`comrak`) and
Unicode-DFS-2016 (`finl_unicode`). On 2026-12-06 the owner accepted ISC (`ring`, `rustls`,
`rustls-webpki`, `untrusted`) and CDLA-Permissive-2.0 (`webpki-roots`).

200 crates from crates.io in `Cargo.lock` on 2026-12-06 (all platforms): each licence expression is
satisfied by the accepted list. CI checks this with `cargo deny check` (`deny.toml`) and
writes `THIRD-PARTY-LICENSES.html` with `cargo about` (`about.toml`, `about.hbs`), an artifact
of the `licenses` job in `.github/workflows/ci.yml`. Each release archive of `dist`
holds it too: `.github/build-setup.yml` writes it before each build (`github-build-setup` in
`dist-workspace.toml`), and `include` adds it to the archive. After a change to these files,
run `dist generate` (dist 0.34.0) to write `release.yml` again.

## Data files in the repository

The generators of the generated tables read these files. Each file names its source and
licence in its header.

| File | Source | Licence |
| --- | --- | --- |
| `crates/xml/data/CaseFolding.txt` | Unicode 16.0.0 (from the `caseless` 0.2.2 crate) | Unicode-3.0 |
| `crates/font/data/glyphlist.txt` | Adobe Glyph List 2.0 (from `read-fonts` 0.47.0) | BSD-3-Clause |
| `crates/font/data/latin-encodings.txt` | ISO 32000-1 Annex D codes (from `hayro-font` 0.5.0) | MIT OR Apache-2.0 |
| `crates/xls/data/dos-code-pages.txt` | `golang.org/x/text` v0.42.0 `encoding/charmap` | BSD-3-Clause |

The Unicode tables of `crates/inline` are generated from the `icu_properties` crate (a
dev-dependency, Unicode-3.0).
