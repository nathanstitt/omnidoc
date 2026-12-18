# Fuzz targets

cargo-fuzz targets for each parser that a host runs on untrusted files. This
directory is its own Cargo workspace (the root workspace excludes it), because
`libfuzzer-sys` is C++ and needs a nightly toolchain.

Targets send bytes only: no file, no network, `OpenOptions::new()`.

| Target | Calls | Dictionary |
| --- | --- | --- |
| `open_docx`, `open_xlsx`, `open_pptx` | `Document::open_bytes_as`, then the text writer | `ooxml.dict` |
| `open_xls` | same | none |
| `open_pdf` | same | `pdf.dict` |
| `open_rtf` | same | `rtf.dict` |
| `open_html`, `open_svg`, `open_epub`, `open_md`, `open_txt` | same (`open_txt` opens as plain text and writes Markdown) | `html.dict` |
| `open_csv`, `open_tsv`, `open_png`, `open_jpeg`, `open_webp`, `open_heic` | same | none |
| `convert_write` | `Document::open_bytes` (format detection), then the writer that byte 0 selects (`b % 15`) | none |
| `docx_reader` | `omnidoc_docx::Document::open_bytes`, then `to_bytes` | `ooxml.dict` |
| `xlsx_reader` | `omnidoc_xlsx::Workbook::open_bytes` | `ooxml.dict` |
| `xlsx_edit_save` | `omnidoc_xlsx::File::edit`, then `save` | `ooxml.dict` |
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

`corpus/`, `artifacts/`, `target/` and `coverage/` are gitignored. A crash
input that a run finds becomes a regression file in the crate whose API the
target calls (see the fuzz plan), not a file here.
