//! The box of grid cells a region sees: its own blocks plus a halo.

use super::block_grid::BlockGrid;
use super::region::Region;

/// Cells `origin .. origin + dims` (grid-relative, per axis x, y, z): the
/// region's blocks grown by `halo` cells on every side.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct RegionWindow {
    pub origin: [i64; 3],
    pub dims: [u64; 3],
}

impl RegionWindow {
    pub fn around(grid: &BlockGrid, region: &Region, halo: u64) -> Self {
        let side = grid.side() as i64;
        let h = halo as i64;
        let origin = [
            i64::from(region.bx0) * side - h,
            i64::from(region.by) * side - h,
            i64::from(region.bz) * side - h,
        ];
        let width = u64::from(region.bx1 - region.bx0) * side as u64;
        Self { origin, dims: [width + 2 * halo, side as u64 + 2 * halo, side as u64 + 2 * halo] }
    }

    #[inline]
    pub fn cell_count(&self) -> u64 {
        self.dims[0] * self.dims[1] * self.dims[2]
    }

    /// Window coordinates of a grid-relative cell, or `None` outside.
    #[inline]
    pub fn local(&self, rel_cell: [i64; 3]) -> Option<[u64; 3]> {
        let mut out = [0u64; 3];
        for a in 0..3 {
            let v = rel_cell[a] - self.origin[a];
            if v < 0 || v as u64 >= self.dims[a] {
                return None;
            }
            out[a] = v as u64;
        }
        Some(out)
    }

    /// Index of window cell `w` (y-major, then z, then x, like block ranks).
    #[inline]
    pub fn index(&self, w: [u64; 3]) -> u64 {
        (w[1] * self.dims[2] + w[2]) * self.dims[0] + w[0]
    }
}
