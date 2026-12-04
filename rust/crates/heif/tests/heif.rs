//! Differential test of the HEIF and HEVC decoders against Go (parity
//! unit 3). Go `pkg/heif/portheif_test.go` records `heif.Decode` on each
//! committed HEVC payload (as a HEIF file), the HEIF fixtures, files built
//! with the test builder, and damaged variants:
//!
//!     OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/heif -run TestRecordHEIF
//!     OMNIDOC_RECORD_DIR=/abs/dir cargo test -p omnidoc-heif --test heif -- --nocapture
//!
//! With no `OMNIDOC_RECORD_DIR` the test does nothing. A damaged file must
//! give the result class and the pixels of Go: the decoders are ports.

use omnidoc_heif::{decode, Error, Image};

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> &'a [u8] {
        let (head, tail) = self.0.split_at(n);
        self.0 = tail;
        head
    }
    fn u8(&mut self) -> u8 {
        self.take(1)[0]
    }
    fn u32(&mut self) -> u32 {
        u32::from_le_bytes(self.take(4).try_into().unwrap())
    }
    fn bytes(&mut self) -> &'a [u8] {
        let n = self.u32() as usize;
        self.take(n)
    }
}

/// The class of a result, as Go `portClass`.
fn class(r: &Result<Image, Error>) -> u8 {
    match r {
        Ok(_) => 0,
        Err(Error::Invalid(_)) => 1,
        Err(Error::Unsupported(_)) => 2,
        Err(Error::Hevc(omnidoc_hevc::Error::Invalid(_))) => 3,
        Err(Error::Hevc(omnidoc_hevc::Error::Unsupported(_))) => 4,
    }
}

/// The pixels as Go stores them: 8 bits, or 16 bits big-endian.
fn pixel_bytes(img: &Image) -> (u8, usize, usize, Vec<u8>) {
    match img {
        Image::Rgba8 {
            width,
            height,
            data,
        } => (8, *width, *height, data.clone()),
        Image::Rgba16 {
            width,
            height,
            data,
        } => (
            16,
            *width,
            *height,
            data.iter().flat_map(|v| v.to_be_bytes()).collect(),
        ),
    }
}

#[test]
fn heif() {
    let Some(dir) = std::env::var_os("OMNIDOC_RECORD_DIR") else {
        eprintln!("heif: skipped (OMNIDOC_RECORD_DIR is not set)");
        return;
    };
    let data =
        std::fs::read(std::path::Path::new(&dir).join("heif-cases.bin")).expect("heif-cases.bin");
    let only = std::env::var("HEIF_CASE").ok();
    let mut r = Reader(&data);
    let (mut valid, mut decoded, mut damaged) = (0, 0, 0);
    let mut differences = Vec::new();
    for _ in 0..r.u32() {
        let name = std::str::from_utf8(r.bytes()).unwrap().to_string();
        let src = r.bytes();
        let is_damaged = r.u8() == 1;
        let want_class = r.u8();
        let want = (want_class == 0).then(|| {
            let kind = r.u8();
            let (w, h) = (r.u32() as usize, r.u32() as usize);
            let n = w * h * if kind == 8 { 4 } else { 8 };
            (kind, w, h, r.take(n).to_vec())
        });
        if only.as_deref().is_some_and(|o| o != name) {
            continue;
        }
        let got = decode(src);
        if is_damaged {
            damaged += 1;
        } else {
            valid += 1;
            decoded += usize::from(want.is_some());
        }
        let got_class = class(&got);
        if got_class != want_class {
            differences.push(format!(
                "{name}: go class {want_class}, rust {got_class} ({:?})",
                got.as_ref().err()
            ));
            continue;
        }
        if let (Some(want), Ok(img)) = (&want, &got) {
            let got = pixel_bytes(img);
            if (want.0, want.1, want.2) != (got.0, got.1, got.2) {
                differences.push(format!(
                    "{name}: go {}-bit {}x{}, rust {}-bit {}x{}",
                    want.0, want.1, want.2, got.0, got.1, got.2
                ));
            } else if want.3 != got.3 {
                let n = want.3.iter().zip(&got.3).filter(|(a, b)| a != b).count();
                let first = want.3.iter().zip(&got.3).position(|(a, b)| a != b).unwrap();
                differences.push(format!(
                    "{name}: {n} bytes differ, the first at {first} (go {}, rust {})",
                    want.3[first], got.3[first]
                ));
            }
        }
    }
    eprintln!(
        "heif: {valid} files ({decoded} decoded by Go) and {damaged} damaged files, {} differences",
        differences.len()
    );
    for d in differences.iter().take(40) {
        eprintln!("  {d:.300}");
    }
    assert!(
        differences.is_empty(),
        "{} files differ from Go",
        differences.len()
    );
}
