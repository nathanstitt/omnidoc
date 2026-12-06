//! The tile grid and the CTB scan conversions (H.265 §6.5.1). Port of Go
//! `tiles.go`.

use crate::pps::Pps;
use crate::sps::Sps;

#[derive(Debug, Clone, Default)]
pub(crate) struct TileInfo {
    /// The boundaries in CTBs: `cols + 1` and `rows + 1` entries.
    pub col_bd: Vec<usize>,
    pub row_bd: Vec<usize>,
    pub rs_to_ts: Vec<usize>,
    pub ts_to_rs: Vec<usize>,
    /// The tile of each CTB, by raster address.
    pub tile_of: Vec<usize>,
}

pub(crate) fn build_tile_info(s: &Sps, p: &Pps) -> TileInfo {
    let (cols, rows) = if p.tiles_enabled {
        (p.num_tile_columns, p.num_tile_rows)
    } else {
        (1, 1)
    };
    let (pw, ph) = (s.pic_width_ctbs as usize, s.pic_height_ctbs as usize);
    let size = s.pic_size_ctbs as usize;
    let mut t = TileInfo {
        col_bd: vec![0; cols + 1],
        row_bd: vec![0; rows + 1],
        rs_to_ts: vec![0; size],
        ts_to_rs: vec![0; size],
        tile_of: vec![0; size],
    };
    if p.tiles_enabled && !p.uniform_spacing {
        for i in 0..cols - 1 {
            t.col_bd[i + 1] = t.col_bd[i] + p.tile_column_widths[i] as usize;
        }
        for j in 0..rows - 1 {
            t.row_bd[j + 1] = t.row_bd[j] + p.tile_row_heights[j] as usize;
        }
    } else {
        for (i, bd) in t.col_bd.iter_mut().enumerate().take(cols).skip(1) {
            *bd = i * pw / cols;
        }
        for (j, bd) in t.row_bd.iter_mut().enumerate().take(rows).skip(1) {
            *bd = j * ph / rows;
        }
    }
    t.col_bd[cols] = pw;
    t.row_bd[rows] = ph;
    let mut ts = 0;
    for tj in 0..rows {
        for ti in 0..cols {
            let tile = tj * cols + ti;
            for y in t.row_bd[tj]..t.row_bd[tj + 1] {
                for x in t.col_bd[ti]..t.col_bd[ti + 1] {
                    let rs = y * pw + x;
                    t.rs_to_ts[rs] = ts;
                    t.ts_to_rs[ts] = rs;
                    t.tile_of[rs] = tile;
                    ts += 1;
                }
            }
        }
    }
    t
}
