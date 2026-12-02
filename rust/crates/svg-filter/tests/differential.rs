//! Differential test of the filter primitives against Go (parity unit 3).
//! Go `pkg/internal/svg/filter/portcases_test.go` records each primitive on
//! generated buffers:
//!
//!     OMNIDOC_RECORD_DIR=/abs/dir go test ./pkg/internal/svg/filter -run TestRecordFilterCases
//!
//! The recording is in `tests/data`, so the test needs no Go toolchain.
//!
//! Tolerance: a float channel can differ by 1e-5, and an 8-bit channel by
//! one step. On arm64 (and not on amd64) Go fuses a multiply and an add, so
//! the last bits of a `f32` expression such as a colour matrix row are not
//! the same on each platform.

use omnidoc_render::{AlphaKind, BlendMode, IRect, Pixmap};
use omnidoc_svg_filter::*;

const TOLERANCE: f32 = 1e-5;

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
    fn f32(&mut self) -> f32 {
        f32::from_le_bytes(self.take(4).try_into().unwrap())
    }
    fn f64(&mut self) -> f64 {
        f64::from_le_bytes(self.take(8).try_into().unwrap())
    }
    fn f32s(&mut self, n: usize) -> Vec<f32> {
        (0..n).map(|_| self.f32()).collect()
    }
    fn rect(&mut self) -> IRect {
        let v: Vec<i32> = (0..4).map(|_| self.u32() as i32).collect();
        IRect {
            min_x: v[0],
            min_y: v[1],
            max_x: v[2],
            max_y: v[3],
        }
    }
    fn space(&mut self) -> ColorSpace {
        [ColorSpace::LinearRgb, ColorSpace::Srgb][usize::from(self.u8())]
    }
    fn buf(&mut self) -> Buffer {
        let rect = self.rect();
        let space = self.space();
        let n = self.u32() as usize;
        let pix = self.f32s(n);
        Buffer {
            pix,
            stride: 4 * rect.width() as usize,
            rect,
            space,
        }
    }
}

fn floats_differ(go: &[f32], rust: &[f32]) -> Option<String> {
    if go.len() != rust.len() {
        return Some(format!("length: go {}, rust {}", go.len(), rust.len()));
    }
    let i = go
        .iter()
        .zip(rust)
        .position(|(a, b)| (a - b).abs() > TOLERANCE || a.is_nan() != b.is_nan())?;
    Some(format!("value {i}: go {}, rust {}", go[i], rust[i]))
}

fn buffers_differ(go: &Buffer, rust: &Buffer) -> Option<String> {
    if go.rect != rust.rect || go.space != rust.space || go.stride != rust.stride {
        return Some(format!(
            "go {:?} {:?}, rust {:?} {:?}",
            go.rect, go.space, rust.rect, rust.space
        ));
    }
    floats_differ(&go.pix, &rust.pix)
}

const MODES: [BlendMode; 16] = [
    BlendMode::Normal,
    BlendMode::Multiply,
    BlendMode::Screen,
    BlendMode::Overlay,
    BlendMode::Darken,
    BlendMode::Lighten,
    BlendMode::ColorDodge,
    BlendMode::ColorBurn,
    BlendMode::HardLight,
    BlendMode::SoftLight,
    BlendMode::Difference,
    BlendMode::Exclusion,
    BlendMode::Hue,
    BlendMode::Saturation,
    BlendMode::Color,
    BlendMode::Luminosity,
];

const OPS: [&str; 14] = [
    "",
    "from_rgba",
    "to_rgba",
    "convert_to",
    "color matrix",
    "flood",
    "offset",
    "crop",
    "alpha_only",
    "composite",
    "merge",
    "blend",
    "gaussian blur",
    "blur_alpha",
];

#[test]
fn differential() {
    let file = include_bytes!("data/svgfilter-cases.bin");
    let mut r = Reader(file);
    assert_eq!(r.take(6), b"OSFV1\0");
    let (mut cases, mut exact_bytes, mut off_by_one) = (0usize, 0usize, 0usize);
    let mut differences = Vec::new();
    loop {
        let op = r.u8();
        if op == 0 {
            break;
        }
        cases += 1;
        let difference = match op {
            1 => {
                let (w, h) = (r.u32(), r.u32());
                let data = r.take((w * h * 4) as usize).to_vec();
                let img = Pixmap {
                    width: w,
                    height: h,
                    alpha: AlphaKind::Premultiplied,
                    data,
                };
                let (region, space) = (r.rect(), r.space());
                buffers_differ(&r.buf(), &Buffer::from_rgba(&img, region, space))
            }
            2 => {
                let b = r.buf();
                let rect = r.rect();
                let go = r.take((rect.width() * rect.height() * 4) as usize);
                let rust = b.to_rgba();
                let worst = go
                    .iter()
                    .zip(&rust.data)
                    .map(|(a, b)| a.abs_diff(*b))
                    .max()
                    .unwrap_or(0);
                exact_bytes += go.iter().zip(&rust.data).filter(|(a, b)| a == b).count();
                off_by_one += go
                    .iter()
                    .zip(&rust.data)
                    .filter(|(a, b)| a.abs_diff(**b) == 1)
                    .count();
                let size_differs = rect != b.rect || go.len() != rust.data.len();
                (size_differs || worst > 1)
                    .then(|| format!("8-bit pixels: largest difference {worst}"))
            }
            3 => {
                let mut b = r.buf();
                let go = r.buf();
                b.convert_to(go.space);
                buffers_differ(&go, &b)
            }
            4 => {
                let b = r.buf();
                let m: ColorMatrix = r.f32s(20).try_into().unwrap();
                let region = r.rect();
                buffers_differ(&r.buf(), &apply_color_matrix(&b, &m, region))
            }
            5 => {
                let region = r.rect();
                let rgba: [f32; 4] = r.f32s(4).try_into().unwrap();
                let space = r.space();
                buffers_differ(&r.buf(), &flood(region, rgba, space))
            }
            6 => {
                let b = r.buf();
                let (dx, dy) = (r.f64(), r.f64());
                let region = r.rect();
                buffers_differ(&r.buf(), &offset(&b, dx, dy, region))
            }
            7 => {
                let b = r.buf();
                let region = r.rect();
                buffers_differ(&r.buf(), &crop(&b, region))
            }
            8 => {
                let b = r.buf();
                buffers_differ(&r.buf(), &alpha_only(&b))
            }
            9 => {
                let (a, b) = (r.buf(), r.buf());
                let operator = [
                    CompositeOperator::Over,
                    CompositeOperator::In,
                    CompositeOperator::Out,
                    CompositeOperator::Atop,
                    CompositeOperator::Xor,
                    CompositeOperator::Arithmetic,
                ][usize::from(r.u8())];
                let k: [f32; 4] = r.f32s(4).try_into().unwrap();
                let region = r.rect();
                buffers_differ(&r.buf(), &composite(&a, &b, operator, k, region))
            }
            10 => {
                let inputs: Vec<Buffer> = (0..r.u32()).map(|_| r.buf()).collect();
                let (region, space) = (r.rect(), r.space());
                buffers_differ(
                    &r.buf(),
                    &merge(&inputs.iter().collect::<Vec<_>>(), region, space),
                )
            }
            11 => {
                let (a, b) = (r.buf(), r.buf());
                let mode = MODES[usize::from(r.u8())];
                let region = r.rect();
                let d = buffers_differ(&r.buf(), &blend(&a, &b, mode, region));
                d.map(|d| format!("{mode:?}: {d}"))
            }
            12 => {
                let b = r.buf();
                let (sdx, sdy) = (r.f64(), r.f64());
                let region = r.rect();
                buffers_differ(&r.buf(), &gaussian_blur(&b, sdx, sdy, region))
            }
            13 => {
                let (w, h) = (r.u32() as usize, r.u32() as usize);
                let src = r.f32s(w * h);
                let (sdx, sdy) = (r.f64(), r.f64());
                let go = r.f32s(w * h);
                floats_differ(
                    &go,
                    &blur_alpha(&src, w, h, sdx, sdy).expect("a size above 0"),
                )
            }
            other => panic!("unknown op {other}"),
        };
        if let Some(d) = difference {
            differences.push(format!("case {cases} ({}): {d}", OPS[usize::from(op)]));
        }
    }
    eprintln!(
        "svg-filter differential: {cases} cases, {} differences; 8-bit channels: {exact_bytes} equal, {off_by_one} differ by 1",
        differences.len()
    );
    for d in differences.iter().take(30) {
        eprintln!("  {d}");
    }
    assert!(
        differences.is_empty(),
        "{} cases differ from Go",
        differences.len()
    );
}
