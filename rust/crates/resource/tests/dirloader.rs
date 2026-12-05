//! Differential test of `DirLoader` against Go. Go
//! `pkg/resource/portdirloader_test.go` records `DirLoader.Load` for each
//! working directory, base and reference of a small file tree (1600 cases),
//! and the result for the absolute form of each base.
//! The recording is committed. This test changes the working directory of
//! the process, so it is the only test in this file.
//!
//! Rules:
//! - `dir-relative-base` (Go defect not copied): Go tests a relative base as
//!   text. It cleans the base `.` (and the empty base) to `.` and joins
//!   `fonts/a.ttf` to `fonts/a.ttf`, which does not start with `./`, so every
//!   reference is "not found": a document opened by a relative name in the
//!   working directory loads no fonts, images or style sheets. The base `..`
//!   takes `../../x`, which is outside it. For a relative base, Rust gives
//!   the Go result for the absolute form of the base.
//! - The text of an error other than "not found" is the text of the OS, so
//!   only the class of such an error is compared.

use std::path::PathBuf;

use omnidoc_resource::{DirLoader, LoadError, ResourceLoader};

/// One Go result: 0 loaded, 1 not found, 2 another error.
#[derive(PartialEq)]
struct Outcome {
    class: u8,
    data: Vec<u8>,
    content_type: String,
    text: String,
}

struct Case {
    cwd: String,
    base: String,
    reference: String,
    go: Outcome,
    /// The Go result for the absolute form of the base.
    go_abs: Outcome,
}

struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn take(&mut self, n: usize) -> &[u8] {
        let (head, tail) = self.0.split_at(n);
        self.0 = tail;
        head
    }
    fn len(&mut self) -> usize {
        u32::from_le_bytes(self.take(4).try_into().unwrap()) as usize
    }
    fn string(&mut self) -> String {
        let n = self.len();
        String::from_utf8(self.take(n).to_vec()).unwrap()
    }
    fn outcome(&mut self) -> Outcome {
        Outcome {
            class: self.take(1)[0],
            data: self.string().into_bytes(),
            content_type: self.string(),
            text: self.string(),
        }
    }
}

fn read_cases() -> (Vec<(String, String)>, Vec<Case>) {
    let mut r = Reader(include_bytes!("data/dirloader-cases.bin"));
    assert_eq!(r.take(6), b"ODDL2\0");
    let files = r.len();
    let tree = (0..files).map(|_| (r.string(), r.string())).collect();
    let count = r.len();
    let cases = (0..count)
        .map(|_| Case {
            cwd: r.string(),
            base: r.string(),
            reference: r.string(),
            go: r.outcome(),
            go_abs: r.outcome(),
        })
        .collect();
    assert!(r.0.is_empty());
    (tree, cases)
}

fn expand(s: &str, root: &str, cwd: &str) -> String {
    s.replacen("$ROOT", root, 1).replacen("$CWD", cwd, 1)
}

#[test]
fn differential() {
    let (tree, cases) = read_cases();
    let root = std::env::temp_dir().join(format!("omnidoc-dirloader-{}", std::process::id()));
    for (path, content) in &tree {
        let p = root.join(path);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, content).unwrap();
    }
    let root_s = root.to_string_lossy().into_owned();
    let start = std::env::current_dir().unwrap();

    let (mut differences, mut relative, mut counts) = (Vec::new(), 0, [0; 3]);
    for c in &cases {
        let abs = expand(&c.cwd, &root_s, "");
        std::env::set_current_dir(&abs).unwrap();
        let base = expand(&c.base, &root_s, &abs);
        let rust = DirLoader {
            base: PathBuf::from(&base),
        }
        .load(&c.reference);
        // Rule `dir-relative-base`.
        let want = if base.starts_with('/') {
            &c.go
        } else {
            relative += usize::from(c.go != c.go_abs);
            &c.go_abs
        };
        counts[usize::from(want.class)] += 1;
        let same = match (&rust, want.class) {
            (Ok(r), 0) => r.data == want.data && r.content_type == want.content_type,
            (Err(e @ LoadError::NotFound(_)), 1) => e.to_string() == want.text,
            (Err(LoadError::Io(..)), 2) => true,
            _ => false,
        };
        if !same {
            differences.push(format!(
                "cwd {} base {:?} ref {:?}: go class {} {:?} {:?}, rust {rust:?}",
                c.cwd,
                c.base,
                c.reference,
                want.class,
                String::from_utf8_lossy(&want.data),
                want.text
            ));
        }
    }
    std::env::set_current_dir(start).unwrap();
    std::fs::remove_dir_all(&root).unwrap();
    eprintln!(
        "DirLoader differential: {} cases ({} loaded, {} not found, {} other errors), {} differences; rules: {relative} dir-relative-base",
        cases.len(),
        counts[0],
        counts[1],
        counts[2],
        differences.len()
    );
    for d in differences.iter().take(20) {
        eprintln!("  {d:.300}");
    }
    assert!(differences.is_empty());
}
