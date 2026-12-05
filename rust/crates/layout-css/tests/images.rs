//! Differential test of the image decoders against Go (parity unit 3). Go
//! `pkg/internal/layout/css/portimage_test.go` records `decodeImageBytes` on
//! GIF and WebP files (fixtures, generated images, damaged variants) and on
//! PNG and JPEG files with no content type:
//!
//!     OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/internal/layout/css -run TestRecordImages
//!     OMNIDOC_RECORD_DIR=/abs/dir cargo test -p omnidoc-layout-css --test images -- --nocapture
//!
//! A decode that fails in both must give the Go error text, with two rules:
//!
//! - `decoder-detail`: a damaged or cut file that fails inside its
//!   compressed data has the text of the Rust decoder. The Go texts come
//!   from the Go decoders, which are not ported. The checks before the
//!   compressed data (the signature, the header, the container) are the Go
//!   checks, so a Rust text that is not one of their texts shows that the
//!   file passed them. A cut file for which Go gives "unexpected EOF" must
//!   give it in Rust too. Go decodes the data of an `ALPH` chunk at that
//!   chunk, before it checks the chunks after it; Rust decodes it with the
//!   image. So a damaged WebP file with an `ALPH` chunk can fail a later
//!   check in Rust and the alpha data in Go.
//! - `webp-animated-sniff`: Go `image.Decode` (no content type) gives
//!   "webp: invalid format" for an animated WebP; Rust gives the text of
//!   the WebP content type, "webp: animated images are not supported".
//!
//! With no `OMNIDOC_RECORD_DIR` the test does nothing.

use omnidoc_layout_css::decode_image_bytes;

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> &'a [u8] {
        let (head, tail) = self.0.split_at(n);
        self.0 = tail;
        head
    }
    fn u32(&mut self) -> u32 {
        u32::from_le_bytes(self.take(4).try_into().unwrap())
    }
    fn bytes(&mut self) -> &'a [u8] {
        let n = self.u32() as usize;
        self.take(n)
    }
}

/// The mean difference of the luma of two images (PARITY-CONTRACT.md: the
/// JPEG decoders differ in their chroma).
fn luma_difference(a: &[u8], b: &[u8]) -> f64 {
    let luma =
        |p: &[u8]| 0.299 * f64::from(p[0]) + 0.587 * f64::from(p[1]) + 0.114 * f64::from(p[2]);
    let n = a.len() / 4;
    a.chunks_exact(4)
        .zip(b.chunks_exact(4))
        .map(|(p, q)| (luma(p) - luma(q)).abs())
        .sum::<f64>()
        / n.max(1) as f64
}

/// A cut file: the recorder cuts the even damaged variants.
fn is_cut(name: &str) -> bool {
    name.contains("jpeg-cut")
        || ["#damaged0", "#damaged2", "#damaged4"]
            .iter()
            .any(|d| name.ends_with(d))
}

/// A Go error text of the checks before the compressed data.
fn is_container_text(text: &str) -> bool {
    text.starts_with("riff:")
        || text.starts_with("gif: reading header")
        || text.starts_with("gif: can't recognize format")
        || [
            "webp: invalid format",
            "invalid JPEG format: missing SOI marker",
            "png: invalid format: not a PNG file",
        ]
        .contains(&text)
}

#[test]
fn images() {
    let Some(dir) = std::env::var_os("OMNIDOC_RECORD_DIR") else {
        eprintln!("images: skipped (OMNIDOC_RECORD_DIR is not set)");
        return;
    };
    let data =
        std::fs::read(std::path::Path::new(&dir).join("image-cases.bin")).expect("image-cases.bin");
    let mut r = Reader(&data);
    let (mut valid, mut decoded, mut differences) = (0, 0, Vec::new());
    let (mut damaged, mut damaged_same_class, mut damaged_same_pixels) = (0, 0, 0);
    let (mut texts, mut text_differences) = (0, Vec::new());
    let (mut decoder_detail, mut animated_sniff) = (0, 0);
    for _ in 0..r.u32() {
        let name = std::str::from_utf8(r.bytes()).unwrap();
        let content_type = std::str::from_utf8(r.bytes()).unwrap();
        let src = r.bytes();
        let is_damaged = r.take(1)[0] == 1;
        let (want, want_err) = if r.take(1)[0] == 1 {
            let (w, h) = (r.u32(), r.u32());
            (
                Some((w, h, r.take(w as usize * h as usize * 4).to_vec())),
                None,
            )
        } else {
            (
                None,
                Some(std::str::from_utf8(r.bytes()).unwrap().to_string()),
            )
        };
        let result = decode_image_bytes(src, content_type);
        if let (Some(want), Err(got)) = (&want_err, &result) {
            texts += 1;
            if want == got {
            } else if (name.contains("#damaged") || name.contains("jpeg-cut"))
                && !(is_cut(name) && want == "unexpected EOF")
                && (!is_container_text(got) || src.windows(4).any(|w| w == b"ALPH"))
            {
                decoder_detail += 1;
            } else if name.ends_with(".webp#sniff") && got.contains("animated") {
                animated_sniff += 1;
            } else {
                text_differences.push(format!("{name}: go {want:?}, rust {got:?}"));
            }
        }
        let got = result.ok();
        let same_class = want.is_some() == got.is_some();
        let same = match (&want, &got) {
            (Some((w, h, px)), Some(img)) => {
                let size = (*w, *h) == (img.width, img.height);
                // JPEG: the chroma interpolation differs (PARITY-CONTRACT.md).
                if name.contains(".jpg") {
                    size && luma_difference(px, &img.data) <= 3.0
                } else {
                    size && *px == img.data
                }
            }
            (None, None) => true,
            _ => false,
        };
        if is_damaged {
            damaged += 1;
            damaged_same_class += usize::from(same_class);
            damaged_same_pixels += usize::from(same);
            continue;
        }
        valid += 1;
        decoded += usize::from(want.is_some());
        if !same {
            let what = match (&want, &got) {
                (Some(_), None) => "go decodes, rust does not".to_string(),
                (None, Some(_)) => "rust decodes, go does not".to_string(),
                (Some((w, h, px)), Some(img)) => {
                    let diff = px.iter().zip(&img.data).filter(|(a, b)| a != b).count();
                    format!(
                        "go {w}x{h}, rust {}x{}; {diff} channel values differ",
                        img.width, img.height
                    )
                }
                _ => unreachable!(),
            };
            differences.push(format!("{name}: {what}"));
        }
    }
    eprintln!(
        "images: {valid} inputs ({decoded} decoded by Go), {} differences; {damaged} damaged: {damaged_same_class} with the result class of Go, {damaged_same_pixels} with the pixels of Go",
        differences.len()
    );
    for d in &differences {
        eprintln!("  {d}");
    }
    eprintln!(
        "images: {texts} errors of both, {} with other text; rules: decoder-detail {decoder_detail}, webp-animated-sniff {animated_sniff}",
        text_differences.len()
    );
    for d in &text_differences {
        eprintln!("  {d}");
    }
    assert!(
        text_differences.is_empty(),
        "{} error texts differ from Go",
        text_differences.len()
    );
    assert!(
        differences.is_empty(),
        "{} images differ from Go",
        differences.len()
    );
}
