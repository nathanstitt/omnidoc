//! Path data (the `d` attribute). Port of Go `pathdata.go`.

use omnidoc_render::Path;

use crate::arc::{arc_segments, ArcTo};
use crate::geom::parse_number;

struct Scanner<'a> {
    s: &'a [u8],
    i: usize,
}

impl Scanner<'_> {
    fn peek(&self) -> Option<u8> {
        self.s.get(self.i).copied()
    }

    fn skip_separators(&mut self) {
        while matches!(
            self.peek(),
            Some(b' ' | b'\t' | b'\n' | b'\r' | 0x0C | b',')
        ) {
            self.i += 1;
        }
    }

    fn digits(&mut self) -> bool {
        let start = self.i;
        while self.peek().is_some_and(|c| c.is_ascii_digit()) {
            self.i += 1;
        }
        self.i > start
    }

    /// A number: a sign, digits with a point, and an exponent if digits
    /// follow the `e`.
    fn number(&mut self) -> Option<f64> {
        self.skip_separators();
        let start = self.i;
        if matches!(self.peek(), Some(b'+' | b'-')) {
            self.i += 1;
        }
        let mut digits = self.digits();
        if self.peek() == Some(b'.') {
            self.i += 1;
            digits |= self.digits();
        }
        if !digits {
            self.i = start;
            return None;
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            let mantissa_end = self.i;
            self.i += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.i += 1;
            }
            if !self.digits() {
                self.i = mantissa_end;
            }
        }
        parse_number(std::str::from_utf8(&self.s[start..self.i]).ok()?)
    }

    fn numbers<const N: usize>(&mut self) -> Option<[f64; N]> {
        let mut out = [0.0; N];
        for slot in &mut out {
            *slot = self.number()?;
        }
        Some(out)
    }

    /// An arc flag: one character, `0` or `1`.
    fn flag(&mut self) -> Option<bool> {
        self.skip_separators();
        let flag = match self.peek()? {
            b'0' => false,
            b'1' => true,
            _ => return None,
        };
        self.i += 1;
        Some(flag)
    }

    fn command(&mut self) -> Option<u8> {
        self.skip_separators();
        let c = self.peek().filter(u8::is_ascii_alphabetic)?;
        self.i += 1;
        Some(c)
    }
}

/// A quadratic curve as a cubic.
fn quad_to(p: &mut Path, (x0, y0): (f64, f64), (qx, qy): (f64, f64), (x2, y2): (f64, f64)) {
    let third = 2.0 / 3.0;
    p.cube_to(
        x0 + third * (qx - x0),
        y0 + third * (qy - y0),
        x2 + third * (qx - x2),
        y2 + third * (qy - y2),
        x2,
        y2,
    );
}

/// The path of a `d` attribute. At an error the path up to the error
/// stays (SVG error handling).
pub fn parse_path_data(d: &str) -> Path {
    let mut p = Path::new();
    let mut sc = Scanner {
        s: d.as_bytes(),
        i: 0,
    };
    // The current command (numbers with no command repeat it), the current
    // point, the start of the subpath, and the last control point of a
    // cubic and of a quadratic curve (for `S` and `T`).
    let mut cmd: Option<u8> = None;
    let (mut cx, mut cy) = (0.0f64, 0.0f64);
    let (mut sx, mut sy) = (0.0f64, 0.0f64);
    let mut last_cubic: Option<(f64, f64)> = None;
    let mut last_quad: Option<(f64, f64)> = None;
    let mut have_move_to = false;
    loop {
        let c = match sc.command() {
            Some(c) => c,
            None => {
                sc.skip_separators();
                match cmd {
                    Some(_) if sc.i >= sc.s.len() => return p,
                    Some(b'M') => b'L',
                    Some(b'm') => b'l',
                    Some(b'Z' | b'z') | None => return p,
                    Some(c) => c,
                }
            }
        };
        let relative = c.is_ascii_lowercase();
        let upper = c.to_ascii_uppercase();
        if upper != b'M' && !have_move_to {
            return p;
        }
        let (prev_cubic, prev_quad) = (last_cubic.take(), last_quad.take());
        let (ox, oy) = if relative { (cx, cy) } else { (0.0, 0.0) };
        match upper {
            b'M' => {
                let Some([x, y]) = sc.numbers() else { return p };
                (cx, cy) = (x + ox, y + oy);
                (sx, sy) = (cx, cy);
                p.move_to(cx, cy);
                have_move_to = true;
            }
            b'L' => {
                let Some([x, y]) = sc.numbers() else { return p };
                (cx, cy) = (x + ox, y + oy);
                p.line_to(cx, cy);
            }
            b'H' => {
                let Some([x]) = sc.numbers() else { return p };
                cx = x + ox;
                p.line_to(cx, cy);
            }
            b'V' => {
                let Some([y]) = sc.numbers() else { return p };
                cy = y + oy;
                p.line_to(cx, cy);
            }
            b'C' => {
                let Some([x1, y1, x2, y2, x, y]) = sc.numbers() else {
                    return p;
                };
                p.cube_to(x1 + ox, y1 + oy, x2 + ox, y2 + oy, x + ox, y + oy);
                last_cubic = Some((x2 + ox, y2 + oy));
                (cx, cy) = (x + ox, y + oy);
            }
            b'S' => {
                let Some([x2, y2, x, y]) = sc.numbers() else {
                    return p;
                };
                // The first control point is the reflection of the last.
                let (c1x, c1y) =
                    prev_cubic.map_or((cx, cy), |(lx, ly)| (2.0 * cx - lx, 2.0 * cy - ly));
                p.cube_to(c1x, c1y, x2 + ox, y2 + oy, x + ox, y + oy);
                last_cubic = Some((x2 + ox, y2 + oy));
                (cx, cy) = (x + ox, y + oy);
            }
            b'Q' => {
                let Some([qx, qy, x, y]) = sc.numbers() else {
                    return p;
                };
                quad_to(&mut p, (cx, cy), (qx + ox, qy + oy), (x + ox, y + oy));
                last_quad = Some((qx + ox, qy + oy));
                (cx, cy) = (x + ox, y + oy);
            }
            b'T' => {
                let Some([x, y]) = sc.numbers() else { return p };
                let q = prev_quad.map_or((cx, cy), |(lx, ly)| (2.0 * cx - lx, 2.0 * cy - ly));
                quad_to(&mut p, (cx, cy), q, (x + ox, y + oy));
                last_quad = Some(q);
                (cx, cy) = (x + ox, y + oy);
            }
            b'A' => {
                let Some([rx, ry, rotation]) = sc.numbers() else {
                    return p;
                };
                let (Some(large), Some(sweep)) = (sc.flag(), sc.flag()) else {
                    return p;
                };
                let Some([x, y]) = sc.numbers() else { return p };
                let arc = ArcTo {
                    rx,
                    ry,
                    phi_deg: rotation,
                    large_arc: large,
                    sweep,
                    x: x + ox,
                    y: y + oy,
                };
                arc_segments(&mut p, (cx, cy), arc);
                (cx, cy) = (x + ox, y + oy);
            }
            b'Z' => {
                p.close();
                (cx, cy) = (sx, sy);
            }
            _ => return p,
        }
        cmd = Some(c);
    }
}
