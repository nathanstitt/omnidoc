# Contributing

This file gives the rules that are specific to this repository. If a rule here is
different from what you usually do in a Rust project, this file wins.

## Before you start

Read [docs/SCOPE.md](docs/SCOPE.md). It records what is out of scope, and why. Thus
you do not do work that will be declined on principle.
[docs/BACKLOG.md](docs/BACKLOG.md) is the list of known open work, with a size
estimate and the reason why each item was deferred. You can work on any item there.

For an architectural change, open an issue first. For a bug fix or a backlog item,
you can open a pull request (PR) directly.

The workspace is a Rust port of a Go module. Before you change code that came from
Go, read its section in [docs/port/PORTING.md](docs/port/PORTING.md). That file and
[docs/port/PARITY-CONTRACT.md](docs/port/PARITY-CONTRACT.md) record the intended
differences from Go, the Go behaviour that the port keeps, and the Go defects that
the port does not copy.

## The two hard constraints

The two constraints are mandatory. A change that breaks one fails review, also when
the code is good.

1. **No native bindings.** omnidoc does not link a C or C++ library and has no
   bindings to one. The only C code in the build is `ring`, which `rustls` uses
   for TLS in the HTTP loader. Do not add more.
2. **MIT-compatible licences, and a short dependency list.** See
   [docs/DEPENDENCIES.md](docs/DEPENDENCIES.md) for the approved list and the rule
   that a new dependency must meet. Discuss a new dependency before you add it.
   Record each new direct dependency in that file, with its reason.

An approved dependency is checked for its licence and for native code. It is not
checked for its behaviour on hostile input. If you add a parser, think that its
input comes from an attacker.

## What a change must include

- **One sub-project for each branch, one PR from `main`.** Keep changes additive.
  Do not change the output for callers that you did not intend to change.
- **Each feature includes tests.** Add unit or integration tests for each part.
- **Degrade honestly.** An unsupported case skips with a log line, and a test covers
  that behaviour. If a degradation cannot log (there is no logger on that path),
  write this in FEATURES.md. Do not write that something "degrades with a log" when
  it is silent.
- **Implement the fullest behaviour that the specification gives** when a feature
  has a fidelity choice. Do not ship a subset with a TODO when the full version is
  possible.
- **Update FEATURES.md in the same PR.** It lists what has shipped. It is not a
  changelog.

## Testing

[docs/TESTING.md](docs/TESTING.md) is the full reference. It records traps that
cost time before. Know these two before your first PR:

- **Assert on a specific colour, not on "something was painted."** A test that
  only checks that ink is there also passes on the *wrong* ink. A group of bugs
  passed a full test suite in this way.
- **Compare PNGs by decoded pixels, not by raw bytes.** PNG filters work on each
  row, so one changed pixel changes each byte after it. A difference of 1/255 can
  look like 7% of the file.

Run these commands before you push:

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

The toolchain is stable Rust, 1.92 or later.

CI (`.github/workflows/ci.yml`) runs on each push to `main` and on each PR:

- `cargo fmt --all --check` and `cargo clippy --workspace --all-targets --locked -- -D warnings`
  on Linux.
- `cargo test --workspace --locked` on Linux, macOS and Windows.
- `cargo check --workspace --locked --target armv7-unknown-linux-gnueabihf`. This
  checks the 32-bit embedded target. `ring` compiles C, so this job installs a
  cross C compiler (`gcc-arm-linux-gnueabihf`).
- `cargo audit`, for known advisories (RustSec) in the dependency tree.

## Releases

cargo-dist makes the release archives (`dist-workspace.toml`,
`.github/workflows/release.yml`). The release workflow starts when a version tag is
pushed. Only the `omnidoc-cli` crate (binary `omnidoc`) is in the release. To make
a release archive on your computer, run:

```sh
dist build
```

## Commits and PRs

Tell *why*, not what. The diff already shows what changed. The design rationale is
in the commit and PR history. `git log` for the area that you change is frequently
the fastest way to find why the code is as it is.

Keep PR descriptions short and factual. If you measured something, give the number.
