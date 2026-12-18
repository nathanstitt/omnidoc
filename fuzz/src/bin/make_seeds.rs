//! Writes seed files for the formats that `testdata/` holds no file of
//! (rtf, pptx, epub, csv, tsv), and for more WebP seeds than `testdata/`
//! holds (one file), by converting fixed `testdata/` files with the writers
//! of omnidoc. The file lists are sorted, so the output is the
//! same on each run.
//!
//! Usage: `make_seeds <repo root> <corpus dir>`

use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use omnidoc::{convert, ConvertOptions, Format};

/// Sources for each pair; a few files give a corpus that mutation can use.
const MAX_SOURCES: usize = 8;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    let [_, root, corpus] = args.as_slice() else {
        eprintln!("usage: make_seeds <repo root> <corpus dir>");
        return ExitCode::FAILURE;
    };
    let root = Path::new(root);
    let corpus = Path::new(corpus);
    let docx = sources(&root.join("testdata"), "docx");
    let xlsx = sources(&root.join("testdata"), "xlsx");
    let png = sources(&root.join("testdata"), "png");
    let jpeg = sources(&root.join("testdata"), "jpg");
    let svg = sources(&root.join("testdata"), "svg");
    // The tag keeps the file names of the jobs for one target apart.
    let jobs = [
        (&docx, Format::Docx, Format::Rtf, "open_rtf", "rtf", "docx"),
        (
            &docx,
            Format::Docx,
            Format::Pptx,
            "open_pptx",
            "pptx",
            "docx",
        ),
        (
            &docx,
            Format::Docx,
            Format::Epub,
            "open_epub",
            "epub",
            "docx",
        ),
        (&xlsx, Format::Xlsx, Format::Csv, "open_csv", "csv", "xlsx"),
        (&xlsx, Format::Xlsx, Format::Tsv, "open_tsv", "tsv", "xlsx"),
        (&png, Format::Png, Format::WebP, "open_webp", "webp", "png"),
        (
            &jpeg,
            Format::Jpeg,
            Format::WebP,
            "open_webp",
            "webp",
            "jpg",
        ),
        (&svg, Format::Svg, Format::WebP, "open_webp", "webp", "svg"),
        (
            &docx,
            Format::Docx,
            Format::WebP,
            "open_webp",
            "webp",
            "docx",
        ),
    ];
    for (files, from, to, target, ext, tag) in jobs {
        let dir = corpus.join(target);
        if let Err(err) = fs::create_dir_all(&dir) {
            eprintln!("{}: {err}", dir.display());
            return ExitCode::FAILURE;
        }
        let mut written = 0;
        for (i, file) in files.iter().enumerate() {
            match seed(file, from, to) {
                Ok(bytes) => {
                    let out = dir.join(format!("seed-{tag}-{i:03}.{ext}"));
                    if let Err(err) = fs::write(&out, bytes) {
                        eprintln!("{}: {err}", out.display());
                        return ExitCode::FAILURE;
                    }
                    written += 1;
                }
                Err(message) => eprintln!("skip {} -> {ext}: {message}", file.display()),
            }
        }
        if written == 0 {
            eprintln!("no seed for {target}");
            return ExitCode::FAILURE;
        }
    }
    ExitCode::SUCCESS
}

fn seed(file: &Path, from: Format, to: Format) -> Result<Vec<u8>, String> {
    let data = fs::read(file).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    let opts = ConvertOptions {
        from,
        to,
        ..ConvertOptions::default()
    };
    convert(data.as_slice(), &mut out, &opts).map_err(|e| e.to_string())?;
    Ok(out)
}

/// The first files with extension `ext` under `dir`, in sorted path order,
/// without the snapshot copies.
fn sources(dir: &Path, ext: &str) -> Vec<PathBuf> {
    let mut found = Vec::new();
    walk(dir, ext, &mut found);
    found.sort();
    found.truncate(MAX_SOURCES);
    found
}

fn walk(dir: &Path, ext: &str, found: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if path.file_name().is_some_and(|n| n == "snapshots") {
                continue;
            }
            walk(&path, ext, found);
        } else if path.extension().is_some_and(|e| e == ext) {
            found.push(path);
        }
    }
}
