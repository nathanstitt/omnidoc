//! The omnidoc command line. "convert" converts any
//! supported input (a document file or an http(s) URL) to any supported
//! output, and finds the formats from the content and the extensions;
//! "rasterize" renders pages of a document to images.

mod convert;
mod crop;
mod log;
mod rasterize;

use std::io::Write;
use std::process::ExitCode;

use clap::error::ErrorKind;
use clap::Parser;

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

/// Runs the command of the first argument.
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
                "unknown command {other:?} (want convert, rasterize, version, or help)"
            ))
        }
    }
}

/// The flags of a command. `Ok(None)` is `-h` or `--help`: the help is
/// written to stderr. On an error, the usage goes to stderr and the error
/// text is returned (exit code 1, as for each other error).
pub(crate) fn parse_flags<T: Parser>(args: &[String], io: &mut Io) -> Result<Option<T>, String> {
    // Up to 1.x a long flag could have one dash; say so, not "unexpected
    // argument '-d'" for `-dpi`.
    let command = T::command();
    let shorts: Vec<char> = command
        .get_arguments()
        .filter_map(clap::Arg::get_short)
        .chain(['h'])
        .collect();
    let single_dash = args.iter().take_while(|a| *a != "--").find(|a| {
        a.strip_prefix('-').is_some_and(|name| {
            name.len() > 1
                && name.starts_with(|c: char| c.is_ascii_alphabetic())
                && !name.chars().all(|c| shorts.contains(&c))
        })
    });
    if let Some(a) = single_dash {
        write_help::<T>(io);
        return Err(format!("{a}: a long flag takes two dashes (-{a})"));
    }
    // The first argument is the program name, which clap skips.
    let argv = std::iter::once("omnidoc").chain(args.iter().map(String::as_str));
    let e = match T::try_parse_from(argv) {
        Ok(flags) => return Ok(Some(flags)),
        Err(e) => e,
    };
    let text = e.render().to_string();
    if e.kind() == ErrorKind::DisplayHelp {
        let _ = io.err.write_all(text.as_bytes());
        return Ok(None);
    }
    let (first, rest) = text.split_once('\n').unwrap_or((&text, ""));
    let rest = rest.trim_start();
    if !rest.is_empty() {
        let _ = io.err.write_all(rest.as_bytes());
    }
    Err(first.strip_prefix("error: ").unwrap_or(first).to_string())
}

/// The full help of a command, for an error in its arguments that clap
/// does not check.
pub(crate) fn write_help<T: clap::CommandFactory>(io: &mut Io) {
    let _ = write!(io.err, "{}", T::command().render_help());
}

/// A float flag: a decimal number that is finite.
pub(crate) fn finite(s: &str) -> Result<f64, String> {
    match s.parse::<f64>() {
        Ok(v) if v.is_finite() => Ok(v),
        Ok(_) => Err("the number is not finite".into()),
        Err(e) => Err(e.to_string()),
    }
}

/// The one input document, from `--in` or the one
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
Inputs:  pdf, docx, xlsx, xls, pptx, odt, ods, odp, epub, rtf, html, md, txt,
         csv, tsv, png, jpg, webp, heic, svg, and http(s) URLs.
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

    /// A private scratch directory for this test.
    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("omnidoc-cli-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut b = std::fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
        b.create(&dir).expect("scratch dir");
        dir
    }

    /// Runs the command and returns its result.
    fn run_args(args: &[&str]) -> Result<(), String> {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        run(
            &strings(args),
            &mut Io {
                out: &mut out,
                err: &mut err,
            },
        )
    }

    /// The pixel size of a JPEG: the SOF0 marker (the encoder writes baseline).
    fn jpeg_size(data: &[u8]) -> (u32, u32) {
        let i = data
            .windows(2)
            .position(|w| w == [0xff, 0xc0])
            .expect("SOF0 marker");
        let s = &data[i + 5..i + 9];
        (
            u32::from(u16::from_be_bytes([s[2], s[3]])),
            u32::from(u16::from_be_bytes([s[0], s[1]])),
        )
    }

    fn png_size(path: &std::path::Path) -> (u32, u32) {
        let r = png::Decoder::new(std::io::BufReader::new(
            std::fs::File::open(path).expect("PNG file"),
        ))
        .read_info()
        .expect("PNG header");
        (r.info().width, r.info().height)
    }

    /// A translucent PNG goes to WebP and back through the CLI with each
    /// pixel exact: the CLI takes the pixels from the library, which does not
    /// flatten the alpha on white.
    #[test]
    fn a_translucent_image_round_trips_through_webp() {
        let dir = scratch("alpha");
        let mut buf = Vec::new();
        let mut enc = png::Encoder::new(&mut buf, 37, 23);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut w = enc.write_header().expect("PNG header");
        w.write_image_data(&[200, 30, 60, 128].repeat(37 * 23))
            .expect("PNG data");
        w.finish().expect("PNG end");
        std::fs::write(dir.join("in.png"), buf).expect("input");
        let path = |n: &str| dir.join(n).to_string_lossy().into_owned();
        run_args(&["convert", &path("in.png"), &path("mid.webp")]).expect("to webp");
        run_args(&["convert", &path("mid.webp"), &path("out.png")]).expect("to png");
        let mut r = png::Decoder::new(std::io::BufReader::new(
            std::fs::File::open(dir.join("out.png")).expect("PNG file"),
        ))
        .read_info()
        .expect("PNG header");
        let mut px = vec![0; r.output_buffer_size().expect("PNG size")];
        let info = r.next_frame(&mut px).expect("PNG frame");
        assert_eq!((info.width, info.height), (37, 23));
        assert_eq!(info.color_type, png::ColorType::Rgba);
        assert_eq!(px[..4], [200, 30, 60, 128]);
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    /// An image converted or rasterized to an image keeps its pixel size,
    /// unless `--dpi` asks for another size.
    #[test]
    fn image_to_image_keeps_the_pixel_size() {
        let dir = scratch("pixel-size");
        let input = dir.join("in.png");
        let mut buf = Vec::new();
        let mut enc = png::Encoder::new(&mut buf, 37, 23);
        enc.set_color(png::ColorType::Rgb);
        enc.set_depth(png::BitDepth::Eight);
        let mut w = enc.write_header().expect("PNG header");
        w.write_image_data(&[200, 30, 60].repeat(37 * 23))
            .expect("PNG data");
        w.finish().expect("PNG end");
        std::fs::write(&input, buf).expect("input");
        let path = |n: &str| dir.join(n).to_string_lossy().into_owned();
        let inp = path("in.png");

        let jpg = path("out.jpg");
        run_args(&["convert", &inp, &jpg, "--bundled-fonts"]).expect("convert to jpg");
        let data = std::fs::read(&jpg).expect("jpg");
        assert_eq!(jpeg_size(&data), (37, 23), "convert");

        let out = path("out.png");
        run_args(&["rasterize", &inp, "--out", &out, "--bundled-fonts"]).expect("rasterize");
        assert_eq!(png_size(&dir.join("out.png")), (37, 23), "rasterize");

        let out2 = path("out2.png");
        run_args(&[
            "rasterize",
            &inp,
            "--out",
            &out2,
            "--dpi",
            "144",
            "--bundled-fonts",
        ])
        .expect("rasterize at 144 dpi");
        assert_eq!(png_size(&dir.join("out2.png")), (74, 46), "explicit dpi");

        // A non-image input keeps the 150 dpi default: 96 x 48 pt is 200 x 100.
        let svg = path("in.svg");
        std::fs::write(
            &svg,
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="96" height="48"><rect width="96" height="48" fill="#c81e3c"/></svg>"##,
        )
        .expect("svg");
        let out3 = path("out3.png");
        run_args(&["rasterize", &svg, "--out", &out3, "--bundled-fonts"]).expect("rasterize svg");
        assert_eq!(png_size(&dir.join("out3.png")), (200, 100), "svg");
        std::fs::remove_dir_all(&dir).expect("cleanup");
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
