//! The box of grid cells a region sees: its own blocks plus a halo.

use super::block_grid::BlockGrid;
use super::region::Region;

/// Cells `origin .. origin + dims` (grid-relative, per axis x, y, z): the
/// region's blocks grown by `halo[axis]` cells on both sides of each axis.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct RegionWindow {
    pub origin: [i64; 3],
    pub dims: [u64; 3],
}

impl RegionWindow {
    pub fn around(grid: &BlockGrid, region: &Region, halo: [u64; 3]) -> Self {
        let side = grid.side() as i64;
        let low = [i64::from(region.bx0), i64::from(region.by), i64::from(region.bz)];
        let origin = [0, 1, 2].map(|a| low[a] * side - halo[a] as i64);
        let extent = [u64::from(region.bx1 - region.bx0) * side as u64, side as u64, side as u64];
        Self { origin, dims: [0, 1, 2].map(|a| extent[a] + 2 * halo[a]) }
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
