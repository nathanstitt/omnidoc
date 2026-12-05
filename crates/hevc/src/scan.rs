//! The scan orders of a block (H.265 §6.5.3 to §6.5.5). Port of Go
//! `scan.go`.

use std::sync::OnceLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ScanPos {
    pub x: u8,
    pub y: u8,
}

fn diag(n: usize) -> Vec<ScanPos> {
    let mut out = Vec::with_capacity(n * n);
    for d in 0..=2 * (n - 1) {
        let mut y = d.min(n - 1) as isize;
        while d as isize - y < n as isize && y >= 0 {
            out.push(ScanPos {
                x: (d as isize - y) as u8,
                y: y as u8,
            });
            y -= 1;
        }
    }
    out
}

fn horiz(n: usize) -> Vec<ScanPos> {
    (0..n)
        .flat_map(|y| {
            (0..n).map(move |x| ScanPos {
                x: x as u8,
                y: y as u8,
            })
        })
        .collect()
}

fn vert(n: usize) -> Vec<ScanPos> {
    (0..n)
        .flat_map(|x| {
            (0..n).map(move |y| ScanPos {
                x: x as u8,
                y: y as u8,
            })
        })
        .collect()
}

/// The three orders for the sizes 1, 2, 4 and 8.
struct Orders {
    diag: [Vec<ScanPos>; 4],
    horiz: [Vec<ScanPos>; 4],
    vert: [Vec<ScanPos>; 4],
}

fn orders() -> &'static Orders {
    static ORDERS: OnceLock<Orders> = OnceLock::new();
    ORDERS.get_or_init(|| Orders {
        diag: [1, 2, 4, 8].map(diag),
        horiz: [1, 2, 4, 8].map(horiz),
        vert: [1, 2, 4, 8].map(vert),
    })
}

fn index(n: usize) -> usize {
    n.trailing_zeros() as usize
}

/// The order of `scan_idx` (0 diagonal, 1 horizontal, 2 vertical) for a
/// block of `n` by `n` (1, 2, 4 or 8).
pub(crate) fn scan_order(scan_idx: u32, n: usize) -> &'static [ScanPos] {
    let o = orders();
    match scan_idx {
        1 => &o.horiz[index(n)],
        2 => &o.vert[index(n)],
        _ => &o.diag[index(n)],
    }
}
