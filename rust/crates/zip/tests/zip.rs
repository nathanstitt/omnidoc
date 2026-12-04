//! Differential test of the zip reader against Go `archive/zip`. Go
//! `pkg/omnidoc/portzip_test.go` records a text transcript of `NewReader`,
//! the file list and `File.Open` read with three limits for each input:
//!
//!     OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/omnidoc -run TestRecordZip
//!     OMNIDOC_RECORD_DIR=/abs/dir cargo test -p omnidoc-zip --test zip -- --nocapture
//!
//! With no `OMNIDOC_RECORD_DIR` the test does nothing.

use std::fmt::Write;

use omnidoc_gostd::quote_bytes;
use omnidoc_zip::Archive;

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn bytes(&mut self) -> &'a [u8] {
        let (n, tail) = self.0.split_at(4);
        let n = u32::from_le_bytes(n.try_into().unwrap()) as usize;
        let (head, tail) = tail.split_at(n);
        self.0 = tail;
        head
    }
}

fn fnv64a(data: &[u8]) -> u64 {
    data.iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// The Go `zipTranscript`.
fn transcript(data: &[u8]) -> String {
    let mut b = String::new();
    let a = match Archive::new(data) {
        Ok(a) => a,
        Err(e) => {
            let _ = writeln!(b, "open: {e}");
            return b;
        }
    };
    let _ = writeln!(
        b,
        "comment {}, {} files",
        quote_bytes(&a.comment),
        a.files.len()
    );
    for f in &a.files {
        let _ = writeln!(
            b,
            "file {} method={} flags={:#x} crc={:08x} sizes={}/{}",
            quote_bytes(&f.name),
            f.method,
            f.flags,
            f.crc32,
            f.compressed_size,
            f.uncompressed_size
        );
        for limit in [1u64 << 26, 64, 1] {
            let r = match a.read(f, limit) {
                Ok(got) => format!("{} bytes {:016x}", got.len(), fnv64a(&got)),
                Err(e) => e.to_string(),
            };
            let _ = writeln!(b, "  read {limit}: {r}");
        }
    }
    b
}

#[test]
fn zip() {
    let Ok(dir) = std::env::var("OMNIDOC_RECORD_DIR") else {
        return;
    };
    let data = std::fs::read(format!("{dir}/zip-cases.bin")).expect("zip-cases.bin");
    let n = u32::from_le_bytes(data[..4].try_into().unwrap());
    let mut r = Reader(&data[4..]);
    let (mut opened, mut differences) = (0, 0);
    for _ in 0..n {
        let name = String::from_utf8_lossy(r.bytes()).into_owned();
        let input = r.bytes();
        let want = String::from_utf8_lossy(r.bytes()).into_owned();
        let got = transcript(input);
        if !want.starts_with("open:") {
            opened += 1;
        }
        if got != want {
            differences += 1;
            if differences <= 8 {
                let line = got
                    .lines()
                    .zip(want.lines())
                    .find(|(g, w)| g != w)
                    .map(|(g, w)| format!("got  {g}\nwant {w}"))
                    .unwrap_or_else(|| {
                        format!(
                            "got {} lines, want {}",
                            got.lines().count(),
                            want.lines().count()
                        )
                    });
                eprintln!("{name}:\n{line}");
            }
        }
    }
    eprintln!("zip: {n} inputs ({opened} opened by Go), {differences} differences");
    assert_eq!(differences, 0, "the zip reads differ from Go");
}
