//! Differential test of the layout geometry against Go (parity unit 3). Go
//! `pkg/internal/layout/portcases_test.go` records the functions on 400
//! generated inputs. The recording is committed.

use omnidoc_layout::{
    append_rounded_rect, BackgroundGradient, BackgroundImageItem, BgSizeKind, CornerRadii,
    GradientKind,
};
use omnidoc_render::{Path, Segment};

struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn take(&mut self, n: usize) -> &[u8] {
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
    fn f64s<const N: usize>(&mut self) -> [f64; N] {
        std::array::from_fn(|_| f64::from_le_bytes(self.take(8).try_into().unwrap()))
    }
    fn radii(&mut self) -> CornerRadii {
        let v: [f64; 8] = self.f64s();
        CornerRadii {
            tl: [v[0], v[1]],
            tr: [v[2], v[3]],
            br: [v[4], v[5]],
            bl: [v[6], v[7]],
        }
    }
}

/// PARITY-CONTRACT.md: a float can differ in its last bits.
fn near(a: f64, b: f64) -> bool {
    a == b || (a - b).abs() <= 1e-12 * a.abs().max(b.abs()).max(1.0)
}

fn near_radii(a: CornerRadii, b: CornerRadii) -> bool {
    [(a.tl, b.tl), (a.tr, b.tr), (a.br, b.br), (a.bl, b.bl)]
        .iter()
        .all(|(x, y)| near(x[0], y[0]) && near(x[1], y[1]))
}

#[test]
fn differential() {
    let mut r = Reader(include_bytes!("data/layout-cases.bin"));
    assert_eq!(r.take(6), b"OLYV1\0");
    let cases = r.u32();
    let (mut exact, mut differences) = (0, Vec::new());
    for i in 0..cases {
        let mut differ = |what: &str| differences.push(format!("case {i}: {what}"));
        let radii = r.radii();
        let [x, y, w, h]: [f64; 4] = r.f64s();
        let [top, right, bottom, left]: [f64; 4] = r.f64s();
        if (r.u8() != 0) != radii.is_zero() {
            differ("is_zero");
        }
        let corrected = radii.correct(w, h);
        let go_corrected = r.radii();
        if !near_radii(corrected, go_corrected) {
            differ("correct");
        }
        exact += usize::from(corrected == go_corrected);
        if !near_radii(radii.inset(top, right, bottom, left), r.radii()) {
            differ("inset");
        }

        let mut path = Path::new();
        append_rounded_rect(&mut path, x, y, w, h, go_corrected, |x, y| {
            (x * 2.0 + 1.0, 500.0 - y)
        });
        let segments = r.u32() as usize;
        let mut same = segments == path.segments.len();
        for s in 0..segments {
            let (kind, v): (u8, [f64; 6]) = (r.u8(), r.f64s());
            let rust: (u8, Vec<f64>) = match path.segments.get(s) {
                Some(Segment::MoveTo(p)) => (0, vec![p.x, p.y]),
                Some(Segment::LineTo(p)) => (1, vec![p.x, p.y]),
                Some(Segment::CubeTo { c1, c2, to, .. }) => {
                    (2, vec![c1.x, c1.y, c2.x, c2.y, to.x, to.y])
                }
                Some(Segment::Close) => (3, vec![]),
                None => (255, vec![]),
            };
            same &= kind == rust.0 && rust.1.iter().zip(&v).all(|(a, b)| near(*a, *b));
        }
        if !same {
            differ("rounded rectangle");
        }

        let [iw, ih, ow, oh, sw, sh]: [f64; 6] = r.f64s();
        let size_kind = [
            BgSizeKind::Auto,
            BgSizeKind::Cover,
            BgSizeKind::Contain,
            BgSizeKind::Explicit,
        ][i as usize % 4];
        let bg = BackgroundImageItem {
            intrinsic_w: iw,
            intrinsic_h: ih,
            origin_w: ow,
            origin_h: oh,
            size_kind,
            size_w: sw,
            size_h: sh,
            ..Default::default()
        };
        let [tw, th]: [f64; 2] = r.f64s();
        let tile = bg.tile_size();
        // 0 / 0 gives NaN in the two.
        let near_or_nan = |a: f64, b: f64| near(a, b) || (a.is_nan() && b.is_nan());
        if !(near_or_nan(tile.0, tw) && near_or_nan(tile.1, th)) {
            differ("tile size");
        }

        let [x0, y0, x1, y1, rx, ry, lo, hi]: [f64; 8] = r.f64s();
        let kind = if i % 2 == 0 {
            GradientKind::Linear
        } else {
            GradientKind::Radial
        };
        let mut g = BackgroundGradient {
            kind,
            x0,
            y0,
            x1,
            y1,
            rx,
            ry,
            ..Default::default()
        };
        g.reparameterize(lo, hi);
        let go: [f64; 6] = r.f64s();
        if ![g.x0, g.y0, g.x1, g.y1, g.rx, g.ry]
            .iter()
            .zip(&go)
            .all(|(a, b)| near(*a, *b))
        {
            differ("reparameterize");
        }
    }
    assert!(r.0.is_empty());
    eprintln!(
        "layout differential: {cases} cases of 6 functions ({exact} corrected radii have equal bits), {} differences",
        differences.len()
    );
    for d in differences.iter().take(20) {
        eprintln!("  {d}");
    }
    assert!(differences.is_empty());
}
