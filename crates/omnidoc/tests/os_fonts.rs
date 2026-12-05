//! A document opened from a file finds the fonts that are installed (Go
//! does not: rule `os-fonts-with-dir` in `docs/port/PORTING.md`), and with
//! bundled fonts it does not. A font in the directory of the document is
//! found in each mode. The test uses the first of some common families that
//! is installed and that has no bundled substitute; with none, it is skipped.

use std::sync::{Arc, Mutex};

use omnidoc::{Document, OpenOptions};
use omnidoc_font::{standard, Provider};
use omnidoc_layout_font::OsFontProvider;

const FAMILIES: [&str; 6] = [
    "Menlo",
    "DejaVu Sans",
    "Liberation Sans",
    "Noto Sans",
    "Tahoma",
    "Trebuchet MS",
];

fn log_of(path: &str, opts: OpenOptions) -> String {
    let lines = Arc::new(Mutex::new(String::new()));
    let sink = lines.clone();
    let opts = opts.logf(Arc::new(move |m: &str| {
        sink.lock().unwrap().push_str(m);
        sink.lock().unwrap().push('\n');
    }));
    Document::open(path, opts).expect("open");
    let text = lines.lock().unwrap().clone();
    text
}

#[test]
fn installed_family_is_found_for_a_file() {
    // A family with a bundled substitute (Arial, Helvetica) has a face in
    // the bundled mode too, so the test cannot use it.
    let Some((family, data)) = FAMILIES.into_iter().find_map(|f| {
        assert!(standard::lookup_styled(f, false, false).is_none(), "{f}");
        OsFontProvider::new()
            .load_styled(f, false, false)
            .map(|d| (f, d))
    }) else {
        eprintln!("no common family is installed; skipped");
        return;
    };
    let dir = std::env::temp_dir().join(format!("omnidoc-osfonts-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("page.html");
    std::fs::write(dir.join("DocOnlyFace.ttf"), data).unwrap();
    std::fs::write(
        &path,
        format!("<p style=\"font-family: '{family}'\">text</p><p style=\"font-family: DocOnlyFace\">text</p>"),
    )
    .unwrap();
    let path = path.to_str().unwrap();
    let system = log_of(path, OpenOptions::new());
    let bundled = log_of(path, OpenOptions::new().bundled_fonts());
    let _ = std::fs::remove_dir_all(&dir);
    assert!(!system.contains("no face for"), "{family}: {system}");
    assert!(
        bundled.contains(&format!("no face for {family:?}")),
        "{family}: {bundled}"
    );
    assert!(!bundled.contains("DocOnlyFace"), "{bundled}");
}
