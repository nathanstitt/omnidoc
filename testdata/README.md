# Test corpus

The input documents of the snapshot test `crates/omnidoc/tests/corpus.rs`.

| Folder | Content |
| --- | --- |
| `external/` | Real DOCX, PDF and XLSX files from other projects; each folder has its licence and source |
| `svg/resvg/` | SVG files from the resvg test suite |
| `htmldoc/` | An HTML page that uses most of the CSS engine, with its fonts and images |
| `pdf-gen/` | Small PDFs, one for each PDF feature (images, masks, shadings, fonts, damaged files) |
| `gen/` | Fonts, HEIF images and other generated inputs |
| `xls/`, `xlsx/`, `fonts/` | Spreadsheets and fonts |
| `odf/` | An ODF text, spreadsheet and presentation made with LibreOffice from the sources in `odf/src/` (see `odf/README.md`) |
| `wpt/` | CSS reftests of the Web Platform Tests, which `crates/omnidoc/tests/wpt.rs` runs (see `wpt/README.md`) |
| `snapshots/` | The recorded outputs of each input (see below) |

The files of `pdf-gen/` and `gen/` were made by Go generators in omnidoc 1.x. The generators are
deleted; the files are now static inputs. The README files in the folders were written for the
Go code of 1.x, and the Go paths that they name do not exist any more.

## Snapshots

For each input, `snapshots/<input>/` holds:

- `p1.png` to `p3.png`: the first pages at 72 dpi, at most 256 px wide;
- `out.md`, `out.txt`: the Markdown and text writers (not for images and SVG);
- `log.txt`: the degradation log;
- `error.txt`: the error, when the input does not open.

A text must be equal. A PNG can differ by floating-point noise between targets: a channel
difference of more than 4 is allowed on at most 0.2 % of the pixels, and no channel may differ by
more than 64.

A change that must not change output leaves all snapshots equal. A fix changes only the
snapshots of the inputs that it fixes. To write the snapshots again:

```sh
OMNIDOC_UPDATE_SNAPSHOTS=1 cargo test -p omnidoc --test corpus
```

Then examine `git diff --stat testdata/snapshots` and each changed PNG before you commit.
