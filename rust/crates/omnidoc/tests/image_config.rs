//! Differential test of the image header readers and the gzip reader
//! against Go. Go `pkg/omnidoc/portimageconfig_test.go` records
//! `image.DecodeConfig` and `gzip.NewReader` + `io.ReadAll` for crafted
//! inputs (each header field, damaged bytes, every prefix of some files):
//!
//!     OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/omnidoc -run TestRecordImageConfig
//!     OMNIDOC_RECORD_DIR=/abs/dir cargo test --release -p omnidoc --test image_config -- --nocapture
//!
//! The results must be equal. One known divergence: the Go text of a
//! corrupt deflate stream has an offset (`flate: corrupt input before
//! offset 12`); the Rust text does not.

use omnidoc::differential::{gzip_read_all, image_config};

fn unhex(s: &str) -> Vec<u8> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &b in data {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xedb8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

#[test]
fn image_config_and_gzip() {
    let Ok(dir) = std::env::var("OMNIDOC_RECORD_DIR") else {
        return;
    };
    let text =
        std::fs::read_to_string(format!("{dir}/image-config.txt")).expect("image-config.txt");
    let (mut images, mut gzips, mut differences, mut flate) = (0, 0, 0, 0);
    for line in text.lines() {
        let mut parts = line.splitn(3, '\t');
        let (kind, input, want) = (
            parts.next().unwrap(),
            unhex(parts.next().unwrap()),
            parts.next().unwrap(),
        );
        let got = if kind == "I" {
            images += 1;
            image_config(&input)
        } else {
            gzips += 1;
            match gzip_read_all(&input, 1 << 20) {
                Ok(data) => format!("ok {} {:08x}", data.len(), crc32(&data)),
                Err(e) => e,
            }
        };
        if got == "read: flate: corrupt input"
            && want.starts_with("read: flate: corrupt input before offset ")
        {
            flate += 1;
            continue;
        }
        if got != want {
            differences += 1;
            eprintln!(
                "{kind} {}:\n  got  {got}\n  want {want}",
                &line.split('\t').nth(1).unwrap()[..line.split('\t').nth(1).unwrap().len().min(80)]
            );
        }
    }
    eprintln!("image_config: {images} image inputs, {gzips} gzip inputs, {differences} differences ({flate} flate texts without the offset)");
    assert_eq!(differences, 0, "the image headers or gzip differ from Go");
}
