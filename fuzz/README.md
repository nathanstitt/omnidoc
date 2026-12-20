# Fuzz targets

cargo-fuzz targets for each parser that a host runs on untrusted files. This
directory is its own Cargo workspace (the root workspace excludes it), because
`libfuzzer-sys` is C++ and needs a nightly toolchain.

Targets send bytes only: no file, no network. The `open_*` targets and
`convert_write` open with `OpenOptions::new().sheet_cell_budget(3_000)`: the
sheets of an XLSX or XLS input may lay out at most 3 000 cells, and a larger
input fails the open with `GridTooLarge`. Each place of the used range of a
sheet is a bordered table cell, and one laid-out cell costs about 1.2 ms in
the fuzz build. The cost is linear in the cells, with no fault in the code,
but the first 128 rows of a 77-column sheet (45 KB, 9856 cells) took 11.7 s
for one run. 3 000 cells is about 3.6 s, under the 5 s bound of one run. The
budget of the targets replaces the default, `omnidoc_xlsx::MAX_GRID_CELLS`
(8 388 608 cells). A CSV or TSV input counts its padded table (rows x the
widest row) against the same budget.

They also open with `image_pixel_limit(9_000_000)`: an image of the structure
of a PDF that declares more than 9 Mpx is dropped with a warning, before any
decode. The cost of an image is linear in its pixels (decode, upright, PNG
encode, about 215 ns a pixel in the fuzz build), and a 9 KB PDF that declared
22550 x 3305 pixels took 16 s for one run. 9 Mpx keeps a US Letter page at
300 dpi (2550 x 3305, 8.4 Mpx), so the scanned page of `jbig2-scan.pdf` and
its variants stay decoded and the JBIG2 decoder stays in `open_pdf`. The
default is 2^27 pixels. The `open_*` targets call `Document::decode_images`
before the write: the text writer drops images and does not decode them, so
without the call `open_pdf` would not run the PDF image decoders.

They also open with `jbig2_dictionary_bytes(16 << 20)` (the default is 32
MiB): the bytes that a JBIG2 image may hold for its dictionaries past four
page bitmaps. A damaged symbol dictionary decodes symbols past the end of its
data until that memory limit, so the cost of such an input follows the
allowance: for a page of 2550 x 3305, one run took 4.0 to 5.4 s in the fuzz
build with 32 MiB and 2.2 s with 16 MiB.

| Target | Calls | Dictionary |
| --- | --- | --- |
| `open_docx`, `open_xlsx`, `open_pptx` | `Document::open_bytes_as`, then the text writer | `ooxml.dict` |
| `open_xls` | same | none |
| `open_pdf` | same | `pdf.dict` |
| `open_rtf` | same | `rtf.dict` |
| `open_html`, `open_svg`, `open_epub`, `open_md`, `open_txt` | same (`open_txt` opens as plain text and writes Markdown) | `html.dict` |
| `open_csv`, `open_tsv`, `open_png`, `open_jpeg`, `open_webp`, `open_heic` | same | none |
| `convert_write` | `detect_format` (as `Document::open_bytes`), then `Document::open_bytes_as`, then the writer that byte 0 selects (`b % 15`); input with no magic bytes (detection gives `Unknown`) opens with the text reader that byte 0 selects (`b / 15 % 4`: Markdown, Text, CSV, TSV), as a host names such a file by its name; the image writers fit the page in 512 x 512 pixels (a page at the default 150 dpi took 3 to 7 s to encode in the fuzz build); the sheet cell budget is 3 000, as for the `open_*` targets | none |
| `docx_reader` | `omnidoc_docx::Document::open_bytes`, then `to_bytes` | `ooxml.dict` |
| `docx_editor` | `omnidoc_docx::Editor::open` of the bytes after byte 0, then `set_document`, then `save`. Byte 0 picks the model: even, the editor's own read model (`document()`), so the parts keep their bytes; odd, `Document::open_bytes` of the same bytes, which keeps no unknown XML, so changed parts are written. `seed.sh` puts each DOCX file in with both bytes | `ooxml.dict` |
| `xlsx_reader` | `omnidoc_xlsx::Workbook::open_bytes` | `ooxml.dict` |
| `xlsx_edit_save` | `omnidoc_xlsx::File::edit`, then `save` | `ooxml.dict` |
| `xlsx_apply_workbook` | `omnidoc_xlsx::Workbook::open_bytes` and `File::edit` of the same bytes, then `apply_workbook` of the model and `save` | `ooxml.dict` |
| `xls_reader` | `omnidoc_xls::open_bytes` | none |
| `html_parse` | `omnidoc_html::Document::parse` | `html.dict` |

## Commands

Run each command from the repository root, as CI does.

```sh
cargo install cargo-fuzz                 # once; needs `rustup toolchain install nightly`
fuzz/seed.sh                             # fills fuzz/corpus/<target>/ from testdata/
cargo +nightly fuzz build                # builds every target
cargo +nightly fuzz run open_docx fuzz/corpus/open_docx -- -dict=fuzz/dict/ooxml.dict
cargo +nightly fuzz run open_docx fuzz/corpus/open_docx -- -runs=0   # replay the seeds once
cargo +nightly fuzz run open_pdf fuzz/corpus/open_pdf -- -dict=fuzz/dict/pdf.dict -timeout=30 -rss_limit_mb=2048
```

The `open_webp` corpus has the one WebP file of `testdata/` and WebP files that
`make_seeds` writes with the WebP writer of omnidoc (lossless only). The
`open_heic` corpus has one seed, the one HEIC file of `testdata/`. omnidoc cannot
write HEIC, and the repository has no generator of HEIF containers (only of raw
HEVC streams, which are not containers), so more HEIC seeds need a new builder.

## Seed size cap

No seed is over 64 KiB. libFuzzer works on small inputs: it mutates them
well and runs each one many times per second. A large input is slow in the
fuzz build (ASan and coverage make it 80 to 140 times slower than a normal
release build). For example, the sheet `testdata/xlsx/google-export.xlsx`
(79 000 cells, 197 KB) took 85 s for one run under ASan, and no step of the
code was at fault. A seed that is not over the cap and takes more than 5 s for
one run in the fuzz build is a finding to fix in the code.

`seed.sh` applies the cap to each target:

- It skips a `testdata/` file over the cap, with a line on stderr.
- `make_seeds` writes a reduced copy of each XLSX file over the cap: the
  first 20 rows of each sheet, with the same styles, shared strings, number
  formats, pivot tables, pivot filters and the merges in those rows
  (`reduced-google-export.xlsx`). It also removes the OLAP hierarchies
  (`cacheHierarchies`) of each pivot cache, which omnidoc does not read
  (`reduced-filter_type.xlsx`). A cell costs about 1 ms in the fuzz build,
  so 40 rows of 77 cells took about 6 s. A reduced copy that is still over the cap
  is skipped, with a line on stderr. A converted seed over the cap is also
  skipped.
- `make_seeds` writes PDF seeds with embedded fonts into `open_pdf`:
  - `seed-font-webfont.pdf`, `seed-font-composite.pdf`: an HTML page in each
    TrueType font of `testdata/fonts/`, converted by the PDF writer of
    omnidoc, which embeds a subset TrueType (Type0, CIDFontType2,
    `/FontFile2`).
  - `seed-cff-type1c.pdf`: a simple font (`/Type1`) with a bare name-keyed
    CFF (`/FontFile3 /Subtype /Type1C`, standard encoding).
  - `seed-cff-cid.pdf`: a Type0 font (Identity-H, `/CIDFontType0`) with a
    CID-keyed CFF (`/FontFile3 /Subtype /CIDFontType0C`: ROS, FDArray,
    FDSelect, a charset that gives the glyphs CIDs other than their glyph
    ids).
  - `seed-cff-opentype.pdf`: the same Type0 font with an OpenType file
    (`/FontFile3 /Subtype /OpenType`: CFF, cmap, head, hhea, hmtx, maxp) of
    the name-keyed CFF.
  - `seed-cff-opentype-cid.pdf`: the same OpenType file of the CID-keyed
    CFF.

  `make_seeds` makes the CFF program itself (`src/bin/make_seeds/cff_pdf.rs`,
  no font file of a third party): four glyphs, drawn with the charstring
  operators rmoveto, rlineto, hlineto, rrcurveto and endchar. Its tests read
  the glyphs back through the font code of omnidoc.
- At the end, a corpus file over the cap or an empty corpus makes it fail.

The full files keep their coverage in the normal test suite: the snapshot
test `crates/omnidoc/tests/corpus.rs` opens each `testdata/` file. A step that
is slow only for inputs larger than the cap is not found by fuzzing.

The files that the cap skips are large PDFs (scans and the embedded-font
files of `testdata/pdf-gen/`), `testdata/htmldoc/index.html` and
`testdata/wpt/tests.txt`. HTML and plain text keep other seeds. The PDF seeds
keep each embedded font format: `testdata/external/pdf/pdflatex-forms.pdf` and
`pdflatex-4-pages.pdf` (under the cap) embed Type 1 fonts (`/FontFile`), and
the seeds above embed TrueType and CFF fonts. The CFF seeds have no
subroutines, hints, seac accents or Type 2 arithmetic operators.

`corpus/`, `artifacts/`, `target/` and `coverage/` are gitignored. A crash
input that a run finds becomes a regression file in the crate whose API the
target calls (see "Fuzz targets" in `docs/TESTING.md`), not a file here.
