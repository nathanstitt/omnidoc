# Rust dependencies

The rule of `docs/DEPENDENCIES.md` stays, with "pure Go" read as "pure Rust": no C library, no
binding, no GPL/AGPL/MPL. Accepted licences: MIT, BSD, Apache-2.0, Zlib, 0BSD, Unicode-3.0. Record each new direct dependency here with its reason.

| Crate | Licence | Used by | Reason |
| --- | --- | --- | --- |
| `vello_cpu` 0.4 | Apache-2.0 OR MIT | `raster` | Rasterizer. Selected by benchmark over `tiny-skia` (see `PORTING.md`). Features: `std`, `u8_pipeline` only |
| `miniz_oxide` 0.8 | MIT OR Zlib OR Apache-2.0 | `filter`, `font`, `zip` | Inflate (and WOFF 1 tables); deflate for the zip writer of the XLSX editor. The core API with one non-wrapping buffer gives the Go result on corrupt streams |
| `md-5` 0.11, `sha2` 0.11, `aes` 0.9 | MIT OR Apache-2.0 | `pdf` | The Standard security handler. RC4 and CBC are written in `crypt.rs` |
| `libm` 0.2 | MIT | `function`, `svg`, `render` | `pow`, `sin`, `cos`, `atan2`, `log`, `scalbn` that give the same result on each platform (the platform C library does not) |
| `skrifa` 0.50 (feature `type1`) | MIT OR Apache-2.0 | `font` | Reads SFNT, Type 1 and standalone CFF fonts: outlines, metrics, names, character maps. Replaces `textlayout` |
| `hayro-jbig2` 0.4 | Apache-2.0 OR MIT | `raster` | JBIG2 images. Replaces the vendored Go decoder; equal on the fixtures |
| `zune-jpeg` 0.5 | MIT OR Apache-2.0 OR Zlib | `raster` | JPEG images. Chroma interpolation differs from Go `image/jpeg` |
| `html5ever` 0.40 | MIT OR Apache-2.0 | `html` | HTML tokenizer and tree builder. Replaces `x/net/html`. Its dependencies (`markup5ever`, `tendril`, `string_cache`, `web_atoms`, `phf`, `parking_lot`) are MIT or Apache-2.0 |
| `fontdb` 0.23 | MIT | `layout-font` | The list of system fonts and the font matching. Replaces `adrg/sysfont`. `fontconfig-parser` is also a direct dependency on Linux, for the font directories of the scan. It brings `ttf-parser`, `fontconfig-parser`, `roxmltree`, `slotmap` (MIT, Apache-2.0 or Zlib) |
| `harfrust` 0.16 | MIT | `inline` | OpenType shaping (Arabic and its relatives). Replaces the Go HarfBuzz port. It uses the `read-fonts` version of `skrifa` |
| `unicode-bidi` 0.3 | MIT OR Apache-2.0 | `inline` | Bidirectional levels (UAX #9) |
| `png` 0.18 | MIT OR Apache-2.0 | `font`; `raster-bench` (scaffolding) | PNG strikes of colour fonts; reads the Go renders |
| `quick-xml` 0.42 (feature `escape-html`) | MIT | `svg`, `xlsx` | XML tokenizer with namespaces. Replaces `encoding/xml`. A stream reader with no recursion: `roxmltree` 0.20 overflows the stack on a deeply nested document. It brings `memchr` |
| `gif` 0.14 | MIT OR Apache-2.0 | `layout-css` | GIF images (the first frame). Replaces `image/gif`. It brings `weezl` (MIT OR Apache-2.0) and `color_quant` (MIT) |
| `image-webp` 0.2 | MIT OR Apache-2.0 | `layout-css` | WebP images. Replaces `x/image/webp`. A lossy image is converted from the planes of its VP8 decoder with the Go formula, so the result is the Go result. It brings `byteorder-lite` (Unlicense OR MIT) and `quick-error` (MIT OR Apache-2.0) |
| `brotli-decompressor` 5 | BSD-3-Clause OR MIT (used as MIT) | `font` | WOFF2. Replaces `andybalholm/brotli`. It brings `alloc-no-stdlib` and `alloc-stdlib`, which are **BSD-3-Clause only**: permissive, with an attribution clause. Accepted by the owner on 2026-12-03 |
| `comrak` 1.3 (no default features) | BSD-2-Clause | `omnidoc` | Markdown (CommonMark and the GFM table, strikethrough, task-list and autolink extensions). Replaces `goldmark`; the HTML differences are listed in `PORTING.md`. BSD-2-Clause is permissive with an attribution clause. It brings `caseless`, `entities`, `typed-arena` (MIT), `memchr-n`, `rustc-hash` (MIT OR Apache-2.0), `unicode-normalization` (with Unicode-3.0) and `finl_unicode` (with **Unicode-DFS-2016**). The owner accepted BSD-2-Clause and Unicode-DFS-2016 on 2026-12-03 |
| `encoding_rs` 0.8 (feature `alloc` only) | (Apache-2.0 OR MIT) AND BSD-3-Clause | `xls` | The CJK code pages of BIFF5 byte strings (932, 936, 949, 950): the table of each valid two-byte sequence. The decode rules of Go `x/text` are written in `codepage.rs`. The BSD-3-Clause part is the WHATWG index data. It brings `cfg-if` (MIT OR Apache-2.0). The single-byte code pages are tables generated from Go `x/text` |
| `regex` 1.13 (features `std`, `perf`, `unicode-case`) | MIT OR Apache-2.0 | `omnidoc` | The tag scan of EPUB chapters (Go `regexp`). The byte API, with the Go classes written out (`\s`, `[^…]` on bytes, ASCII `\b`), gives the Go matches. It brings `regex-automata`, `regex-syntax`, `aho-corasick` and `memchr` (MIT OR Apache-2.0, or Unlicense OR MIT) |

Planned, not added yet: `unicode-bidi`, `html5ever`, `zip`,
`wuff`, `moxcms`, `rayon`, `clap`.

Rejected: `hayro-font` (it is tied to the PDF object types of `hayro-syntax`, and `skrifa` reads
Type 1 and standalone CFF itself); `cssparser`, `selectors`, `lightningcss` (MPL-2.0); `heic` (AGPL); `tiny-skia` (slower
and coarser antialiasing than `vello_cpu` on the recorded corpus); `hayro-ccitt` and `weezl` (the
Go CCITT and LZW decoders are project code, and a direct port gives the Go result on damaged
streams); `flate2` (its streaming decoder accepts a match distance before the start of the
output).

## Licences of the full tree

62 crates on 2026-12-01: all are MIT, Apache-2.0, Zlib, 0BSD or Unicode-3.0 (the `icu`-family
data crates that `vello_cpu` brings). The owner accepted Zlib, 0BSD and Unicode-3.0 on 2026-12-01:
they are permissive and compatible with the MIT licence of the project. On 2026-12-03 the owner
accepted BSD-3-Clause (`alloc-no-stdlib`, `alloc-stdlib`), BSD-2-Clause (`comrak`) and
Unicode-DFS-2016 (`finl_unicode`).

Follow-up: add `cargo deny` to CI with this allow list.
