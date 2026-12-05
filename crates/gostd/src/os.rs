//! The text of Go `*os.PathError` (`open <path>: no such file or
//! directory`): omnidoc error messages hold it, and callers can match it.

/// The Go text of an operating-system error: the C `strerror` text with a
/// small first letter (Go `syscall.Errno.Error` on macOS and Linux), without
/// the `(os error N)` of Rust.
pub fn errno_text(e: &std::io::Error) -> String {
    let s = e.to_string();
    let s = match s.rfind(" (os error ") {
        Some(i) if e.raw_os_error().is_some() => &s[..i],
        _ => &s,
    };
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_lowercase().chain(c).collect(),
        None => String::new(),
    }
}

/// Go `(&os.PathError{Op: op, Path: path, Err: e}).Error()`.
pub fn path_error(op: &str, path: &str, e: &std::io::Error) -> String {
    format!("{op} {path}: {}", errno_text(e))
}

/// Go `os.ReadFile`: the error is the Go text. A directory fails at the
/// read, as in Go.
pub fn read_file(path: &str) -> Result<Vec<u8>, String> {
    std::fs::read(path).map_err(|e| {
        let op = if e.kind() == std::io::ErrorKind::IsADirectory {
            "read"
        } else {
            "open"
        };
        path_error(op, path, &e)
    })
}

/// Go `os.Create`.
pub fn create(path: &str) -> Result<std::fs::File, String> {
    std::fs::File::create(path).map_err(|e| path_error("open", path, &e))
}

/// Go `os.WriteFile` (the error of the open or of the write).
pub fn write_file(path: &str, data: &[u8]) -> Result<(), String> {
    use std::io::Write;
    let mut f = create(path)?;
    f.write_all(data).map_err(|e| path_error("write", path, &e))
}

/// Go `os.MkdirAll` (the error names the directory that was asked for).
pub fn mkdir_all(path: &str) -> Result<(), String> {
    std::fs::create_dir_all(path).map_err(|e| path_error("mkdir", path, &e))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn go_texts() {
        let dir = std::env::temp_dir().join(format!("gostd-os-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let d = dir.to_string_lossy().into_owned();
        let missing = format!("{d}/missing.txt");
        assert_eq!(
            read_file(&missing).unwrap_err(),
            format!("open {missing}: no such file or directory")
        );
        assert_eq!(
            read_file(&d).unwrap_err(),
            format!("read {d}: is a directory")
        );
        let nodir = format!("{d}/nodir/out.txt");
        assert_eq!(
            create(&nodir).unwrap_err(),
            format!("open {nodir}: no such file or directory")
        );
        let file = format!("{d}/file");
        write_file(&file, b"x").unwrap();
        assert_eq!(read_file(&file).unwrap(), b"x");
        assert_eq!(
            mkdir_all(&format!("{file}/sub")).unwrap_err(),
            format!("mkdir {file}/sub: not a directory")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
