//! The omnidoc command line (Go `cmd/omnidoc`). "convert" converts any
//! supported input (a document file or an http(s) URL) to any supported
//! output, and finds the formats from the content and the extensions;
//! "rasterize" renders pages of a document to images.

mod convert;
mod crop;
mod flag;
mod log;
mod rasterize;

use std::io::Write;
use std::process::ExitCode;

/// The version, the commit and the date: set at build time by the
/// environment variables `OMNIDOC_VERSION`, `OMNIDOC_COMMIT` and
/// `OMNIDOC_DATE`. Without `OMNIDOC_VERSION` the version is the package
/// version.
const VERSION: &str = match option_env!("OMNIDOC_VERSION") {
    Some(v) => v,
    None => env!("CARGO_PKG_VERSION"),
};
const COMMIT: Option<&str> = option_env!("OMNIDOC_COMMIT");
const DATE: &str = match option_env!("OMNIDOC_DATE") {
    Some(d) => d,
    None => "unknown",
};

/// The outputs of a command. Each write to `err` goes straight to the
/// stream, as the log lines of the library do.
pub(crate) struct Io<'a> {
    pub out: &'a mut dyn Write,
    pub err: &'a mut dyn Write,
}

/// The text of an error and of each of its causes, `a: b: c`.
pub(crate) fn chain(e: &dyn std::error::Error) -> String {
    std::iter::successors(Some(e), |e| e.source())
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(": ")
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    let mut out = std::io::BufWriter::new(std::io::stdout());
    let mut err = std::io::stderr();
    let result = run(
        &args,
        &mut Io {
            out: &mut out,
            err: &mut err,
        },
    );
    let flushed = out.flush();
    match result.and(flushed.map_err(|e| format!("write stdout: {e}"))) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            let _ = writeln!(err, "error: {e}");
            ExitCode::FAILURE
        }
    }
}

/// Go `run`: the command of the first argument.
fn run(args: &[String], io: &mut Io) -> Result<(), String> {
    let Some(command) = args.first() else {
        usage(io.err);
        return Err("no command given".into());
    };
    match command.as_str() {
        "convert" => convert::convert_cmd(&args[1..], io),
        "rasterize" => rasterize::rasterize_cmd(&args[1..], io),
        "version" | "-v" | "--version" => {
            let _ = match COMMIT {
                Some(commit) => writeln!(io.out, "omnidoc {VERSION} ({commit}, {DATE})"),
                None => writeln!(io.out, "omnidoc {VERSION}"),
            };
            Ok(())
        }
        "help" | "-h" | "--help" => {
            usage(io.err);
            Ok(())
        }
        other => {
            usage(io.err);
            Err(format!(
                "unknown command {} (want convert, rasterize, version, or help)",
                omnidoc_gostd::quote(other)
            ))
        }
    }
}

/// Go `resolveInput`: the one input document, from `--in` or the one
/// positional argument.
fn resolve_input(in_flag: &str, positional: &[String]) -> Result<String, String> {
    match (in_flag.is_empty(), positional.len()) {
        (false, n) if n > 0 => {
            Err("give the input via either --in or a positional argument, not both".into())
        }
        (false, _) => Ok(in_flag.to_string()),
        (true, 1) => Ok(positional[0].clone()),
        (true, 0) => {
            Err("no input document given (use --in <file> or a positional argument)".into())
        }
        (true, n) => Err(format!("expected exactly one input document, got {n}")),
    }
}

fn usage(w: &mut dyn Write) {
    let _ = w.write_all(
        br#"omnidoc - pure-Rust document toolkit

usage:
  omnidoc convert   <input> <output> [flags]   (any format to any other)
  omnidoc rasterize <input> --out file.png [flags]
  omnidoc version
  omnidoc help

"convert" detects the input format from content and extension (--from overrides)
and takes the output format from the output extension (--to overrides).
Inputs:  pdf, docx, xlsx, xls, pptx, epub, rtf, html, md, txt, csv, tsv, png,
         jpg, webp, heic, svg, and http(s) URLs.
Outputs: pdf, docx, xlsx, pptx, epub, rtf, html, md, txt, csv, tsv, png, jpg,
         webp (lossless), svg.
CSV/TSV/XLSX output carries the document's tables (prose is dropped). SVG output
is vector (paths, clips, gradients; text as glyph outlines) and holds one page
per file, so multi-page input needs a numbered output name, as image output
does. Converting a document to its own format is not supported.

"rasterize" renders one page, or a --pages range, of any input to PNG, JPEG, or
WebP. The input may be given via --in or as a positional argument.

run "omnidoc convert -h" or "omnidoc rasterize -h" for the flags.
"#,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn input() {
        assert_eq!(resolve_input("a", &[]), Ok("a".into()));
        assert_eq!(resolve_input("", &strings(&["b"])), Ok("b".into()));
        assert!(resolve_input("a", &strings(&["b"]))
            .unwrap_err()
            .contains("not both"));
        assert!(resolve_input("", &[]).unwrap_err().contains("no input"));
        assert_eq!(
            resolve_input("", &strings(&["a", "b"])),
            Err("expected exactly one input document, got 2".into())
        );
    }
}
