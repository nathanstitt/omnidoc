# ODF corpus

Three real ODF files, which the corpus test (`crates/omnidoc/tests/corpus.rs`) reads. The sources in
`src/` are corpus inputs too (`sample.txt`, `sample.csv`); `sample.fodp` and `make.sh` are not a known
format and are skipped.

| File | Source | Tool |
| --- | --- | --- |
| `sample.odt` | `src/sample.txt` | `soffice --headless --convert-to odt` |
| `sample.ods` | `src/sample.csv` | `soffice --headless --convert-to ods` |
| `sample.odp` | `src/sample.fodp` (flat ODF, two pages) | `soffice --headless --convert-to odp` |

Tool: LibreOffice 26.8.3.1 (`082986e0cae7a351ff1aec9515dba3c453aec5c0`), macOS. A file that LibreOffice
writes can change with its version, so a new version can change the files and their snapshots.

To make the files again, run `sh testdata/odf/src/make.sh`. With no LibreOffice (`soffice`) it zips the
minimal packages of `src/min/<type>/` instead (the `mimetype` entry first and stored), which are smaller
files with the same kind of content.

Licence: the files and their sources are omnidoc's own work, under omnidoc's licence (MIT, `LICENSE` of
the repository).
