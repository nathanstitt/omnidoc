# Security policy

## Reporting a vulnerability

Report privately through GitHub's [private vulnerability
reporting](https://github.com/nathanstitt/omnidoc/security/advisories/new). Do not
open a public issue. If you cannot use that, send an email to nathan@stitt.org.

Include the input that causes the problem. A file that shows the problem is more
useful than a description of it. Most problems here depend on exact byte sequences,
and a file lets us make a test from the report.

You get an acknowledgement in one week. This is a small project, so the time to a
fix depends on the severity and on how deep the defect is. You will get a real
answer.

## The threat model

omnidoc parses **untrusted documents**: PDF, DOCX, XLSX, XLS, PPTX, HTML, EPUB, SVG,
RTF, Markdown and images. Each of these formats can be hostile. The design assumes
that an attacker controls the input, and that the process must continue.

These are vulnerabilities:

- A panic, a stack overflow or a crash that a parsed document can cause, and that the
  library does not contain.
- Unbounded memory growth or a hang (a decompression bomb also) from a small input.
- To read a file, open a network connection, or execute anything that the caller did
  not ask for.
- A document that goes out of its resource loader to the local file system.

These are **not** vulnerabilities, but report them as bugs:

- A document that renders incorrectly. [docs/BACKLOG.md](docs/BACKLOG.md) lists the
  fidelity gaps.
- A construct that is not supported, and that omnidoc skips and logs. That is the
  intended degradation.
- Resource use that is proportional to a large input.

## Protections in the code

The Go version had a hardening pass before v1.0 that fuzzed the parsers and fixed each
crash and hang that it found. The Rust port keeps the limits from that pass. If you
look for weak points, look at these edges:

- Depth limits on the PDF object parser (`MAX_OBJECT_DEPTH`), the HTML tree builder
  (`MAX_NESTING_DEPTH`), the Markdown block parser (`MAX_BLOCK_NESTING`), the CSS box
  tree (`MAX_BOX_TREE_DEPTH`), DOCX nesting (`MAX_NESTING`) and RTF list levels
  (`MAX_LIST_LEVEL`).
- Cycle detection in the PDF page tree and in object streams.
- A limit of 512 MB on each decompressed PDF stream (`MAX_DECODED_SIZE`), and a total
  limit for the parts of each DOCX and EPUB archive. Thus a zip bomb cannot expand
  without a limit.
- Overflow-safe bounds checks on image sizes, spreadsheet cell references, table spans
  and grid slots.
- `std::panic::catch_unwind` around the layout and the paint of each page. A panic
  stops only that page, not the batch.

The workspace has no `unsafe` code.

The workspace has 25 cargo-fuzz targets in `fuzz/` (its own Cargo workspace, because
`libfuzzer-sys` is C++ and needs a nightly toolchain). There is one target for each
parser that a host runs on untrusted files: `Document::open_bytes_as` for each input
format, format detection with each writer (`convert_write`), and the reader crates for
DOCX, XLSX, XLS and HTML. Two targets cover the edit paths: the DOCX Editor
(`docx_editor`: `Editor::open`, `set_document`, `save`) and the XLSX `apply_workbook`
(`xlsx_apply_workbook`: `File::edit`, `apply_workbook`, `save`). A target gets bytes only:
no file and no network. Seeds come from `testdata/` with `fuzz/seed.sh`. See
[fuzz/README.md](fuzz/README.md).

The acceptance run of the targets found 20 defects, all fixed (see the CHANGELOG, "Fixed"
and "Performance"; each has a regression test): `open_pdf` 6, `convert_write` 5,
`open_xls` 3, `open_xlsx` 2, `xls_reader` 2, `open_html` 1, `open_webp` 1. At the end, no
target had a finding. Each target ran 1 000 000 executions, except the targets under 50
exec/s, which ran at least 100 000 (the six `open_*` text targets below stopped at the
count shown). `open_pdf` and `convert_write` ran 100 000 on the final code, as 8 workers
of 12 500 each.

| Target | Executions | Exec/s |
| --- | --- | --- |
| `docx_editor` | 1 000 000 | 50 |
| `docx_reader` | 1 000 000 | 94 |
| `html_parse` | 1 000 000 | 231 |
| `open_docx` | 1 000 000 | 37 |
| `open_epub` | 1 000 000 | 399 |
| `open_heic` | 1 000 000 | 1 801 |
| `open_jpeg` | 1 000 000 | 184 |
| `open_png` | 1 000 000 | 230 |
| `open_pptx` | 1 000 000 | 106 |
| `open_svg` | 1 000 000 | 1 119 |
| `open_webp` | 1 000 000 | 494 |
| `open_xls` | 1 000 000 | 12 |
| `open_xlsx` | 1 000 000 | 25 |
| `xls_reader` | 1 000 000 | 1 394 |
| `xlsx_apply_workbook` | 1 000 000 | 49 |
| `xlsx_edit_save` | 1 000 000 | 4 310 |
| `xlsx_reader` | 1 000 000 | 138 |
| `open_csv` | 285 154 | 3 |
| `open_html` | 678 947 | 8 |
| `open_md` | 144 445 | 1 |
| `open_rtf` | 432 859 | 5 |
| `open_tsv` | 260 851 | 3 |
| `open_txt` | 379 202 | 4 |
| `open_pdf` | 100 004 | 13 per worker |
| `convert_write` | 100 008 | 2 per worker |

The CI job `fuzz` builds each target and replays its seeds once. This finds a target that
no longer builds, and a seed that now crashes. It does not search for new inputs.

When a run finds a crash, the input becomes a regression test in the crate whose API the
target calls (not a file in `fuzz/`), together with the fix. See "Fuzz targets" in
[docs/TESTING.md](docs/TESTING.md).

A dependency is checked for its licence and for native code, not for its behaviour on
hostile input. If you find a defect in a dependency, report it here and to its
project. The fix in this repository can be a limit, not a patch.

CI runs [`cargo audit`](https://rustsec.org/) on each push to `main` and on each pull
request. It reports known advisories (RustSec) for the crates in `Cargo.lock`, and an
advisory fails the job.

## HTTP

`Document::open_url`, and a conversion from an `http(s)` URL, fetch the page and its
resources with `ureq` and `rustls`. The TLS roots are the Mozilla roots
(`webpki-roots`), not the roots of the operating system. Each request has a time limit
of 30 s. The loader follows at most 10 redirects. Details are in the section "HTTP
loader" of [docs/port/PORTING.md](docs/port/PORTING.md).

## Supported versions

Only the latest release of the current major version gets fixes. We verify a report
against an older release on the latest release, and the fix goes there. There are no
long-term-support branches. Version 2.0 is the Rust port of the Go module.

## Scope

The library and the `omnidoc` CLI in this repository.
