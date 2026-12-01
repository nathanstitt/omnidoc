# Rust dependencies

The rule of `docs/DEPENDENCIES.md` stays, with "pure Go" read as "pure Rust": no C library, no
binding, no GPL/AGPL/MPL. Accepted licences: MIT, BSD, Apache-2.0, Zlib, 0BSD, Unicode-3.0. Record each new direct dependency here with its reason.

| Crate | Licence | Used by | Reason |
| --- | --- | --- | --- |
| `vello_cpu` 0.4 | Apache-2.0 OR MIT | `raster` | Rasterizer. Selected by benchmark over `tiny-skia` (see `PORTING.md`). Features: `std`, `u8_pipeline` only |
| `miniz_oxide` 0.8 | MIT OR Zlib OR Apache-2.0 | `filter` | Inflate. The core API with one non-wrapping buffer gives the Go result on corrupt streams |
| `md-5` 0.11, `sha2` 0.11, `aes` 0.9 | MIT OR Apache-2.0 | `pdf` | The Standard security handler. RC4 and CBC are written in `crypt.rs` |
| `libm` 0.2 | MIT | `function` | `pow`, `sin`, `cos`, `atan2`, `log`, `scalbn` that give the same result on each platform (the platform C library does not) |
| `skrifa` 0.50 (feature `type1`) | MIT OR Apache-2.0 | `font` | Reads SFNT, Type 1 and standalone CFF fonts: outlines, metrics, names, character maps. Replaces `textlayout` |
| `hayro-jbig2` 0.4 | Apache-2.0 OR MIT | `raster` | JBIG2 images. Replaces the vendored Go decoder; equal on the fixtures |
| `zune-jpeg` 0.5 | MIT OR Apache-2.0 OR Zlib | `raster` | JPEG images. Chroma interpolation differs from Go `image/jpeg` |
| `png` 0.18 | MIT OR Apache-2.0 | `raster-bench` (scaffolding) | Reads the Go renders |

Planned, not added yet: `harfrust`, `unicode-bidi`, `html5ever`, `comrak`, `quick-xml`, `roxmltree`, `zip`,
`brotli-decompressor`, `wuff`, `image-webp`, `moxcms`, `rayon`, `clap`.

Rejected: `hayro-font` (it is tied to the PDF object types of `hayro-syntax`, and `skrifa` reads
Type 1 and standalone CFF itself); `cssparser`, `selectors`, `lightningcss` (MPL-2.0); `heic` (AGPL); `tiny-skia` (slower
and coarser antialiasing than `vello_cpu` on the recorded corpus); `hayro-ccitt` and `weezl` (the
Go CCITT and LZW decoders are project code, and a direct port gives the Go result on damaged
streams); `flate2` (its streaming decoder accepts a match distance before the start of the
output).

## Licences of the full tree

62 crates on 2026-12-01: all are MIT, Apache-2.0, Zlib, 0BSD or Unicode-3.0 (the `icu`-family
data crates that `vello_cpu` brings). The owner accepted Zlib, 0BSD and Unicode-3.0 on 2026-12-01:
they are permissive and compatible with the MIT licence of the project.

Follow-up: add `cargo deny` to CI with this allow list.
