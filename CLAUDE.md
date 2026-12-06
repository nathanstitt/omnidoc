# Omnidoc

Document toolkit in Rust, MIT licence. The goal: convert any document to any other
format, write and sign PDF/DOCX/HTML, and rasterize pages to images. The pipeline
(parse → interpret → raster) works from start to end. It renders real-world PDF,
DOCX, HTML, EPUB and SVG.

The code is a Cargo workspace at the repository root (`Cargo.toml`, `crates/*`). The
library facade is `crates/omnidoc`. The CLI is `crates/omnidoc-cli` (binary
`omnidoc`). The workspace is a port of a Go module. The Go code is deleted.

## Where things are written down

This file holds only how to WORK here. The technical reference is in `docs/`:

| File | What it covers |
| --- | --- |
| [FEATURES.md](FEATURES.md) | The list of everything that has SHIPPED. Keep it current: each feature gets a bullet in the same PR. It is NOT a CHANGELOG. Write the current state, not the history of each feature. |
| [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) | Layers, crates, the pipelines, and the `Device` seam. Read it before you add a crate or cross a boundary. |
| [docs/DEPENDENCIES.md](docs/DEPENDENCIES.md) | The licence and native-code rules, and the approved dependency list. Mandatory. |
| [docs/TESTING.md](docs/TESTING.md) | The tests, the commands, and the traps that cost time before. |
| [docs/SCOPE.md](docs/SCOPE.md) | What is in scope and what is out of scope. |
| [docs/port/PORTING.md](docs/port/PORTING.md) | The record of the port: which Go item became which Rust item, intended differences, Go quirks kept, Go defects not copied, owner decisions. |
| [docs/port/PARITY-CONTRACT.md](docs/port/PARITY-CONTRACT.md) | The contract of the port against the Go output. |

Open work for each subsystem (what is NOT done, and why each item was deferred):

[docs/PDF.md](docs/PDF.md) · [docs/DOCX.md](docs/DOCX.md) · [docs/CSS-LAYOUT.md](docs/CSS-LAYOUT.md) ·
[docs/SVG.md](docs/SVG.md) · [docs/BACKLOG.md](docs/BACKLOG.md) (the one checklist for each
item, across all subsystems, with the reason for each deferral).

These files hold **only open work**. Shipped features go in FEATURES.md. If you find a
"DONE" item in a subsystem file, move it.

## Commands

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo run --release -p html-bench -- <file.html>   # time the HTML pipeline
dist build                                         # a local release archive (cargo-dist)
```

Run all three checks before you push. CI runs them on Linux, and `cargo test` also on
macOS and Windows. CI also runs `cargo check` for `armv7-unknown-linux-gnueabihf` and
`cargo audit`. The toolchain is stable Rust, 1.92 or later.

## Decisions that are fixed

- **No cancellation.** The API has no context, token or deadline (owner decision). See
  "Cancellation" in [docs/port/PORTING.md](docs/port/PORTING.md). Do not add one
  unless a caller needs it.
- **No region rendering.** Go `RasterizePageRegion` is not ported (owner decision).
  See "Region rendering" in [docs/port/PORTING.md](docs/port/PORTING.md).
- The raster backend is `vello_cpu`. The HTTP loader is `ureq` with `rustls`.
- The only C code in the build is `ring` (TLS for the HTTP loader). Do not add native
  code or bindings.

## Working directives

- **Always implement the fullest option, the one nearest to a browser.** When a feature
  has a fidelity or scope choice (which CSS values, how complete the algorithm, edge
  cases), select the fullest behaviour that the specification gives. Do NOT ask which
  subset to do. Ask a question only for a real product decision that you cannot
  infer. Even then, select the fullest option by default.
- **Each feature includes tests.** Add unit or integration tests for each part.
- **Each engine feature or sub-project is its own branch and PR from `main`.** Merge it
  when CI passes. Keep changes additive. Do not change the output for callers that do
  not use the feature (DOCX/PDF, pages that do not use it). The design rationale is in
  the commit and PR history. Read `git log` for the area that you change. Each PR body
  gives the reasons and the alternatives that were rejected.
- **Degrade honestly.** An unsupported case skips with a log line, and a test covers
  that behaviour. If a degradation cannot log (there is no logger on that path), write
  this in FEATURES.md. Do not write that something "degrades with a log" when it is
  silent. That is worse than to tell about the gap.
- **Do not copy Go defects.** The Go defects that the port kept are listed in
  [docs/port/PORTING.md](docs/port/PORTING.md) ("Quirks kept", "Go defects to fix
  after the port"). When you fix one, update that file.
- **Verify claims before you repeat them.** Measure, do not infer. Check a result that
  came from a different source before you act on it. Some bugs in this repository were
  found only because a person checked a passing test or a confident report against the
  real pixels.
