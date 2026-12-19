# Testing

The quality of this project depends on its tests.

## Commands

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

To test one crate, use `cargo test -p <crate>`, for example
`cargo test -p omnidoc-layout-css`.

CI runs the same checks. It runs `cargo test --workspace --locked` on Linux, macOS and
Windows, `cargo check` for `armv7-unknown-linux-gnueabihf`, and `cargo audit`. See
[CONTRIBUTING.md](../CONTRIBUTING.md).

## What the tests are

- **Unit tests** are in the `#[cfg(test)]` module of each source file. They test each
  layer: the PDF parser, the filters, the interpreter, the rasterizer, the CSS cascade
  and the CSS engine, the fonts, the writers.
- **Integration tests** are in `crates/<crate>/tests/`:
  - `crates/content/tests/resources.rs`: the interpreter paths for images, shadings,
    patterns, tint transforms, soft masks and the operator limit, with a `Device` that
    records each call (`tests/support/recorder.rs`).
  - `crates/filter/tests/filter.rs`: the PDF stream filters.
  - `crates/raster/tests/device.rs` and `scale.rs`: the raster device and the DPI of a
    page.
  - `crates/omnidoc/tests/limits.rs`: documents made to use much memory or time. Each
    must open and rasterize in the limits of the layout.
  - `crates/omnidoc/tests/open_url.rs`: `Document::open_url` against a local server.
  - `crates/omnidoc/tests/os_fonts.rs`: the installed fonts and the bundled fonts for a
    document opened from a file.
- **The JSON forms with `arbitrary_precision`** (`tests/serde-arbitrary-precision/`): the
  xlsx and docx models of each fixture, read back by a `serde_json` with the feature
  `arbitrary_precision`, also with the keys of each object in reverse order. The feature
  changes how serde_json gives numbers to a deserializer, and Cargo turns it on for each
  crate of a build, so this crate is not a member of the workspace. Run it with
  `cargo test --manifest-path tests/serde-arbitrary-precision/Cargo.toml`. CI runs it, with
  its own fmt and clippy.
- **Snapshot tests** (`crates/omnidoc/tests/corpus.rs`) open each document of the corpus in
  `testdata/` and compare its rasters, its Markdown and text output and its log with the
  recorded snapshots in `testdata/snapshots/`. A change that must not change output leaves
  them equal; a fix changes only the snapshots of the inputs that it fixes. See
  [testdata/README.md](../testdata/README.md).
- **Reftests** (`crates/omnidoc/tests/wpt.rs`) render about 1,200 CSS reftests of the Web
  Platform Tests in `testdata/wpt/` and their reference pages, and compare the rasters. The
  tests that fail now are in `testdata/wpt/expected-fail.txt`. A test that passed and fails
  is a regression; a test in the list that passes makes the list stale. After a fix, write
  the list again with `OMNIDOC_UPDATE_WPT=1 cargo test -p omnidoc --test wpt` and examine
  the diff: a fix removes lines and adds none.

The differential tests against the Go code were deleted at the cut-over to Rust. Some
crates had their coverage only from those tests, and now have few or no tests:
`omnidoc-docx`, `omnidoc-xls`, `omnidoc-cfb`, `omnidoc-heif`, `omnidoc-hevc` and
`omnidoc-xlsx`. When you change one of these crates, add tests for the behaviour that
you change. [port/PORTING.md](port/PORTING.md) records what the differential tests
measured.

## Rules

- **Tests are hermetic and fast.** They do not use the network. An HTTP test uses a
  local `TcpListener` on `127.0.0.1` (see `crates/omnidoc/tests/open_url.rs`).
- **Make test inputs in the test** when you can, with one input for each feature, so
  that a failure shows the cause. `limits.rs` and `open_url.rs` make their documents
  and images in code. You can commit a real file when you cannot make it in code (a
  complex real-world file, a specific producer). Keep it small, and record its source
  and licence. `crates/layout-font/testdata/PROVENANCE.md` is an example.
- **A test that depends on the system is skipped, not failed, when the system cannot
  run it.** `os_fonts.rs` skips when no common font family is installed. One test in
  `crates/layout-font/src/scan.rs` reads each system font. It is `#[ignore]`. Run it with
  `cargo test -p omnidoc-layout-font -- --ignored`.
- **A new feature gets a test in the same PR.** An unsupported feature must degrade
  (a skip with a log line, or a typed error), and a test must cover that behaviour.
- **Threads.** `Document::rasterize_pages` renders on many threads. The workspace has
  no `unsafe` code, so the compiler rejects data races. There is no race detector
  step.

## Fuzz targets

`fuzz/` holds one cargo-fuzz target for each parser that a host runs on untrusted files
(the list is in [fuzz/README.md](../fuzz/README.md)). It is its own Cargo workspace.
`libfuzzer-sys` is C++ and needs a nightly toolchain, so it is outside the library build.

To install the tools (once):

```sh
rustup toolchain install nightly
cargo install cargo-fuzz
```

To fill the seed corpora from `testdata/`, and to run one target with its dictionary, run
these commands from the repository root (CI runs from the same working directory). CI does not
use the dictionary. Its `Seed corpora` step runs `fuzz/seed.sh`. Its `Seed maker and harness
tests` step runs `cargo +nightly test --manifest-path fuzz/Cargo.toml --lib --bin make_seeds`.
Its `Replay seeds` step replays the seeds of each target with
`-runs=0 -timeout=30 -rss_limit_mb=2048` and no dictionary:

```sh
fuzz/seed.sh
cargo +nightly fuzz run open_docx fuzz/corpus/open_docx -- -dict=fuzz/dict/ooxml.dict -timeout=30 -rss_limit_mb=2048
```

A target is accepted when a long run of it ends with no crash, no hang and no
out-of-memory. Write the length of the run in the pull request.

To add a regression test for a crash input (the file in `fuzz/artifacts/<target>/`):

1. Find the crate whose API the target calls (`open_docx` calls `omnidoc`; `docx_reader`
   calls `omnidoc-docx`).
2. Make the input in the test, in code, when it is small. When it is not, commit a small
   file and record its source (see "Rules").
3. Call the same API as the target. Assert that the call returns (an `Err` is a good
   result) and does not panic or hang.
4. Fix the cause in the parser, not in the target.
5. Do not commit the crash file in `fuzz/`; `artifacts/` is ignored by git.

CI runs the job `fuzz` on each push to `main` and each pull request. It runs
`fuzz/seed.sh`, builds all targets, and replays the seeds of each target once with
`-runs=0`. It finds rot (a target that does not build) and a seed that now crashes. It
does not search for new inputs.

## Images

- **Compare PNGs by decoded pixels, not by raw bytes.** PNG filters (Paeth, Average,
  Sub, Up) work on each row. A byte diff thus reads the filter residuals, where one
  changed pixel changes each byte after it. A difference of 1/255 can look like 7% of
  the file. Decode the two images before you compare them.
- When a fidelity question depends on what resvg *really does*, build resvg and look
  (`cargo` builds it with no setup). To read the resolved tree of `usvg` settled a
  cyclic-mask question in minutes. Days of pixel comparison did not settle it.

## Performance

`html-bench` times the HTML pipeline (parse, boxes, layout, paint and raster) on one
document. It reads linked fonts, images and stylesheets from the directory of the file.
The times are the median of the iterations.

```sh
cargo run --release -p html-bench -- <file.html> [--size WxH] [--iters N] [--png out.png] [--by-kind]
```

- `--size WxH`: the page size (default `1920x480`).
- `--iters N`: the number of iterations (default 9).
- `--png out.png`: write the last render to a PNG file.
- `--by-kind`: also give the time of each kind of item alone, to find what is slow.

## Two lessons that cost time

These come from audit rounds. They apply to the NEXT test, not to finished work.

- **Assert on a specific colour, not on "something was painted."** A group of bugs (a
  `font-family` that could not be resolved deleted text, `sysfont` used the wrong face,
  emphasis elements rendered with no style) had one failure mode: *the engine read
  "cannot resolve" as "draw nothing", and read a wrong answer as a correct one.* Each of
  them passed a full test suite, because an assertion that some ink is there also
  passes on the wrong ink. Sample the expected colour, or count the pixels that are not
  grey. Do not assert on coverage.

- **A correct measurement can give an incorrect cause.** In one report of nine
  findings, three diagnoses pointed at the wrong mechanism. `line-height` failed only in
  its *unitless* form. `margin` was dropped only on *flex children*. The box that "never
  shrink-wraps" was a shrink-to-fit problem, not a `width` problem. Two findings did not
  occur again at all. The pixel measurements were correct in each case. The step from
  them to a cause was wrong. Use a probe that changes one variable only: a
  `line-height: 40px` control beside the unitless case, a block and a flex margin pair.
  This finds the error before you work on the wrong code.
