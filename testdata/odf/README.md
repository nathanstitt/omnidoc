# ODF corpus

Three real ODF files, which the corpus test (`crates/omnidoc/tests/corpus.rs`) reads. Two sources in
`src/` are corpus inputs too (`sample.csv`, `picture.png`); `sample.fodt`, `sample.fodp` and `make.sh`
are not a known format and are skipped.

| File | Source | Tool |
| --- | --- | --- |
| `sample.odt` | `src/sample.fodt` (flat ODF: headings, a footnote, a bulleted and a numbered list, a table with a header row, and a header and a footer on its master page) | `soffice --headless --convert-to odt` |
| `sample.ods` | `src/sample.csv` | `soffice --headless --convert-to ods` |
| `sample.odp` | `src/sample.fodp` (flat ODF, two pages; the second has a picture, `src/picture.png` in base64) | `soffice --headless --convert-to odp` |

`sample.fodt` replaced the plain-text source `sample.txt`: there is one text sample, `sample.odt`, and it
is the rich one (no separate `sample-rich.odt`).

LibreOffice keeps a linked picture of a flat file linked, so `sample.fodp` holds the picture as
`office:binary-data`; the conversion writes it to `Pictures/` of `sample.odp`.

Tool: LibreOffice 26.8.3.1 (`082986e0cae7a351ff1aec9515dba3c453aec5c0`), macOS. A file that LibreOffice
writes can change with its version, so a new version can change the files and their snapshots.

To make the files again, run `sh testdata/odf/src/make.sh`. With no LibreOffice (`soffice`) it zips the
minimal packages of `src/min/<type>/` instead (the `mimetype` entry first and stored), which are smaller
files with less content: a heading and a paragraph, one sheet, and two pages of text, with no list,
footnote, header, footer or picture.

Licence: the files and their sources are omnidoc's own work, under omnidoc's licence (MIT, `LICENSE` of
the repository).
