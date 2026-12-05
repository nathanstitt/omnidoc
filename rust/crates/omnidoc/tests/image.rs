//! Differential test of the crop and the image output against the Go
//! recording `image.bin` (`TestRecordImage` in
//! `pkg/omnidoc/portimage_test.go`).
//!
//! - Section 1: `crop.ScaleRect` of each source image with each option set:
//!   the rectangle, the error text and the pixels must be the same.
//! - Section 2: `EncodeImageRect` of each source in each format. The
//!   encoders are not the ones of Go, so the files are compared decoded:
//!   PNG and WebP must have the same pixels (and the PNG the same colour
//!   type); a JPEG is compared by luma, mean difference 3 at most, or (for
//!   a small image, where the two encoders lose different detail) the Rust
//!   file is as near to the source as the Go file (rule `jpeg-encode`,
//!   `PARITY-CONTRACT.md`).
//! - Section 3: `WriteImageRect` on pages of PDFs: the same rectangle and
//!   size. The page itself is the rasterizer's (compared in its own tests).
//!
//! Rust sizes are `u32`: a negative Go size is 0 in Rust, and the error
//! text has 0 in place of the Go number (rule `unsigned-size`).

use std::collections::BTreeMap;

use omnidoc::crop::{self, Rect, Strategy, Weights};
use omnidoc::{AlphaKind, Format, ImageOptions, Pixmap};

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> &'a [u8] {
        let (b, tail) = self.0.split_at(n);
        self.0 = tail;
        b
    }
    fn u8(&mut self) -> u8 {
        self.take(1)[0]
    }
    fn bool(&mut self) -> bool {
        self.u8() != 0
    }
    fn u32(&mut self) -> u32 {
        u32::from_le_bytes(self.take(4).try_into().unwrap())
    }
    fn i32(&mut self) -> i32 {
        i32::from_le_bytes(self.take(4).try_into().unwrap())
    }
    fn f64(&mut self) -> f64 {
        f64::from_le_bytes(self.take(8).try_into().unwrap())
    }
    fn bytes(&mut self) -> &'a [u8] {
        let n = self.u32() as usize;
        self.take(n)
    }
    fn string(&mut self) -> String {
        String::from_utf8(self.bytes().to_vec()).unwrap()
    }
    fn rect(&mut self) -> Rect {
        Rect::new(self.i32(), self.i32(), self.i32(), self.i32())
    }
}

struct CropCase {
    name: String,
    opts: crop::Options,
    /// The Go size had a negative value.
    negative: bool,
}

fn read_crop(r: &mut Reader) -> CropCase {
    let name = r.string();
    let strategy = match r.u8() {
        0 => Strategy::Center,
        1 => Strategy::North,
        2 => Strategy::South,
        3 => Strategy::East,
        4 => Strategy::West,
        5 => Strategy::Saliency,
        6 => Strategy::Rect,
        s => panic!("strategy {s}"),
    };
    let (w, h) = (r.i32(), r.i32());
    let rect = r.rect();
    let mut weight = || {
        let set = r.bool();
        let v = r.f64();
        set.then_some(v)
    };
    let weights = Weights {
        edge: weight(),
        saturation: weight(),
        skin: weight(),
        center: weight(),
    };
    CropCase {
        name,
        negative: w < 0 || h < 0,
        opts: crop::Options {
            strategy,
            width: w.max(0) as u32,
            height: h.max(0) as u32,
            rect,
            weights,
        },
    }
}

fn read_error(r: &mut Reader) -> Option<String> {
    let e = r.string();
    (!e.is_empty()).then_some(e)
}

/// The Go error text with the negative sizes of the case as 0.
fn go_error(e: &str, negative: bool) -> String {
    if negative {
        e.replace("crop: -1x", "crop: 0x")
    } else {
        e.to_string()
    }
}

/// A decoded image: the PNG colour type (or "jpeg", "webp") and the RGBA
/// pixels.
fn decode(data: &[u8]) -> Result<(String, u32, u32, Vec<u8>), String> {
    if data.starts_with(b"\x89PNG") {
        let mut r = png::Decoder::new(std::io::Cursor::new(data))
            .read_info()
            .map_err(|e| e.to_string())?;
        let mut buf = vec![0; r.output_buffer_size().ok_or("size")?];
        let info = r.next_frame(&mut buf).map_err(|e| e.to_string())?;
        buf.truncate(info.buffer_size());
        let rgba = match info.color_type {
            png::ColorType::Rgba => buf,
            png::ColorType::Rgb => buf
                .chunks_exact(3)
                .flat_map(|p| [p[0], p[1], p[2], 255])
                .collect(),
            c => return Err(format!("png colour {c:?}")),
        };
        return Ok((
            format!("png {:?}", info.color_type),
            info.width,
            info.height,
            rgba,
        ));
    }
    if data.starts_with(b"RIFF") {
        let mut d =
            image_webp::WebPDecoder::new(std::io::Cursor::new(data)).map_err(|e| e.to_string())?;
        let (w, h) = d.dimensions();
        let mut buf = vec![0; d.output_buffer_size().ok_or("size")?];
        d.read_image(&mut buf).map_err(|e| e.to_string())?;
        let rgba = if d.has_alpha() {
            buf
        } else {
            buf.chunks_exact(3)
                .flat_map(|p| [p[0], p[1], p[2], 255])
                .collect()
        };
        return Ok(("webp".into(), w, h, rgba));
    }
    let mut dec = zune_jpeg::JpegDecoder::new(zune_jpeg::zune_core::bytestream::ZCursor::new(data));
    let px = dec.decode().map_err(|e| e.to_string())?;
    let (w, h) = dec.dimensions().ok_or("dims")?;
    let n = px.len() / (w * h);
    let rgba = px
        .chunks_exact(n)
        .flat_map(|p| match n {
            1 => [p[0], p[0], p[0], 255],
            _ => [p[0], p[1], p[2], 255],
        })
        .collect();
    Ok(("jpeg".into(), w as u32, h as u32, rgba))
}

fn luma(p: &[u8]) -> f64 {
    0.299 * f64::from(p[0]) + 0.587 * f64::from(p[1]) + 0.114 * f64::from(p[2])
}

fn luma_mean(a: &[u8], b: &[u8]) -> f64 {
    let sum: f64 = a
        .chunks_exact(4)
        .zip(b.chunks_exact(4))
        .map(|(x, y)| (luma(x) - luma(y)).abs())
        .sum();
    sum / (a.len() / 4).max(1) as f64
}

/// The mean difference of the colour channels from the source.
fn source_error(img: &[u8], src: &[u8]) -> f64 {
    let sum: u32 = img
        .chunks_exact(4)
        .zip(src.chunks_exact(4))
        .map(|(a, b)| (0..3).map(|c| u32::from(a[c].abs_diff(b[c]))).sum::<u32>())
        .sum();
    f64::from(sum) / (img.len() / 4).max(1) as f64
}

/// Compares two encoded files. Gives the rule that accepted a difference.
/// `src` is the premultiplied source when the file is not cropped.
fn same_file(go: &[u8], rs: &[u8], src: Option<&[u8]>) -> Result<Option<&'static str>, String> {
    let g = decode(go).map_err(|e| format!("go file: {e}"))?;
    let r = decode(rs).map_err(|e| format!("rust file: {e}"))?;
    if (&g.0, g.1, g.2) != (&r.0, r.1, r.2) {
        return Err(format!(
            "kind or size: go {} {}x{}, rust {} {}x{}",
            g.0, g.1, g.2, r.0, r.1, r.2
        ));
    }
    if g.3 == r.3 {
        return Ok(None);
    }
    if g.0 == "jpeg" {
        let m = luma_mean(&g.3, &r.3);
        if m <= 3.0 {
            return Ok(Some("jpeg-encode"));
        }
        // A small image: the two encoders lose different detail. The Rust
        // file must be as near to the source as the Go file.
        if let Some(src) = src {
            let (ge, re) = (source_error(&g.3, src), source_error(&r.3, src));
            if re <= ge {
                return Ok(Some("jpeg-encode"));
            }
            return Err(format!(
                "jpeg luma mean {m:.2}; source error go {ge:.2}, rust {re:.2}"
            ));
        }
        return Err(format!("jpeg luma mean {m:.2}"));
    }
    let i = g.3.iter().zip(&r.3).position(|(a, b)| a != b).unwrap_or(0) / 4;
    Err(format!(
        "pixel {i}: go {:?}, rust {:?}",
        &g.3[i * 4..i * 4 + 4],
        &r.3[i * 4..i * 4 + 4]
    ))
}

#[test]
fn image_matches_go() {
    let Ok(dir) = std::env::var("OMNIDOC_RECORD_DIR") else {
        eprintln!("OMNIDOC_RECORD_DIR is not set; skipped");
        return;
    };
    let data = std::fs::read(format!("{dir}/image.bin")).expect("image.bin");
    let mut r = Reader(&data);
    let mut rules: BTreeMap<&str, usize> = BTreeMap::new();
    let mut failures = Vec::new();
    let mut runs = 0;

    let mut sources = Vec::new();
    for _ in 0..r.u32() {
        let name = r.string();
        let (w, h) = (r.u32(), r.u32());
        let straight = r.bool();
        let mut p = Pixmap::new(
            w,
            h,
            if straight {
                AlphaKind::Straight
            } else {
                AlphaKind::Premultiplied
            },
        );
        p.data = r.bytes().to_vec();
        sources.push((name, p));
    }
    let crops: Vec<CropCase> = (0..r.u32()).map(|_| read_crop(&mut r)).collect();

    // Section 1: crop.
    for (name, src) in &sources {
        for c in &crops {
            runs += 1;
            let what = format!("crop {name} {}", c.name);
            let (err, rect) = (read_error(&mut r), r.rect());
            let pix = err.is_none().then(|| r.bytes());
            match (crop::scale_rect(src, &c.opts), err) {
                (Ok((p, rr)), None) => {
                    if rr != rect {
                        failures.push(format!("{what}: rect go {rect}, rust {rr}"));
                    } else if p.data != pix.unwrap() {
                        failures.push(format!("{what}: pixels"));
                    }
                }
                (Err(e), Some(g)) => {
                    if e.to_string() != go_error(&g, c.negative) {
                        failures.push(format!("{what}: error go {g:?}, rust {:?}", e.to_string()));
                    } else if c.negative {
                        *rules.entry("unsigned-size").or_default() += 1;
                    }
                }
                (Ok(_), Some(g)) => failures.push(format!("{what}: go error {g:?}, rust ok")),
                (Err(e), None) => failures.push(format!("{what}: rust error {e}")),
            }
        }
    }

    // Section 2: encode.
    let encodes: Vec<String> = (0..r.u32()).map(|_| r.string()).collect();
    let options = |name: &str| -> (ImageOptions, bool) {
        let mut o = ImageOptions::default();
        let mut negative = false;
        match name {
            "png" => {}
            "jpeg" => o.format = Format::Jpeg,
            "jpeg-q30" => {
                o.format = Format::Jpeg;
                o.quality = 30;
            }
            "webp" => o.format = Format::WebP,
            "pdf" => o.format = Format::Pdf,
            "webp-saliency" => {
                o.format = Format::WebP;
                o.crop = Some(crop::Options {
                    strategy: Strategy::Saliency,
                    width: 24,
                    height: 16,
                    ..Default::default()
                });
            }
            "png-bad-crop" => {
                negative = true;
                o.crop = Some(crop::Options {
                    width: 0,
                    height: 5,
                    ..Default::default()
                });
            }
            n => panic!("encode case {n}"),
        }
        (o, negative)
    };
    for (name, src) in &sources {
        for e in &encodes {
            runs += 1;
            let what = format!("encode {name} {e}");
            let (err, rect, file) = (read_error(&mut r), r.rect(), r.bytes());
            let (opts, negative) = options(e);
            let mut out = Vec::new();
            match (omnidoc::encode_image_rect(&mut out, src, &opts), err) {
                (Ok(rr), None) => {
                    if rr != rect {
                        failures.push(format!("{what}: rect go {rect}, rust {rr}"));
                        continue;
                    }
                    let premultiplied: Vec<u8> = src
                        .data
                        .chunks_exact(4)
                        .flat_map(|p| {
                            let c = |v: u8| match src.alpha {
                                AlphaKind::Premultiplied => v,
                                AlphaKind::Straight => {
                                    ((u32::from(v) * 0x101 * u32::from(p[3]) / 0xff) >> 8) as u8
                                }
                            };
                            [c(p[0]), c(p[1]), c(p[2]), 255]
                        })
                        .collect();
                    let reference = opts.crop.is_none().then_some(premultiplied.as_slice());
                    match same_file(file, &out, reference) {
                        Ok(Some(rule)) => *rules.entry(rule).or_default() += 1,
                        Ok(None) => {}
                        Err(m) => failures.push(format!("{what}: {m}")),
                    }
                }
                (Err(x), Some(g)) => {
                    if x.to_string() != go_error(&g, negative) {
                        failures.push(format!("{what}: error go {g:?}, rust {:?}", x.to_string()));
                    } else if negative {
                        *rules.entry("unsigned-size").or_default() += 1;
                    }
                }
                (Ok(_), Some(g)) => failures.push(format!("{what}: go error {g:?}, rust ok")),
                (Err(x), None) => failures.push(format!("{what}: rust error {x}")),
            }
        }
    }

    // Section 3: documents.
    for _ in 0..r.u32() {
        runs += 1;
        let name = r.string();
        let pdf = r.bytes().to_vec();
        let (err, rect, file) = (read_error(&mut r), r.rect(), r.bytes());
        assert!(err.is_none(), "{name}: go error {err:?}");
        let doc =
            omnidoc::Document::open_bytes_as(Format::Pdf, pdf, omnidoc::OpenOptions::default())
                .unwrap();
        let opts = ImageOptions {
            raster: omnidoc::RasterOptions {
                dpi: 24.0,
                ..Default::default()
            },
            crop: Some(crop::Options {
                strategy: Strategy::North,
                width: 40,
                height: 30,
                ..Default::default()
            }),
            ..Default::default()
        };
        let mut out = Vec::new();
        let rr = doc.write_image_rect(&mut out, 0, &opts).unwrap();
        let (g, rs) = (decode(file).unwrap(), decode(&out).unwrap());
        if rr != rect || (g.1, g.2) != (rs.1, rs.2) || g.0 != rs.0 {
            failures.push(format!(
                "document {name}: go {rect} {} {}x{}, rust {rr} {} {}x{}",
                g.0, g.1, g.2, rs.0, rs.1, rs.2
            ));
        }
    }
    assert!(r.0.is_empty(), "bytes left in image.bin");

    for f in &failures {
        eprintln!("DIFFER {f}");
    }
    eprintln!(
        "image: {runs} runs, {} differ, rules {rules:?}",
        failures.len()
    );
    assert_eq!(failures.len(), 0);
}
