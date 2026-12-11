//! Square blocks of grid cells covering the grains' bounding box.

/// Maps an absolute grid cell to its block and to its rank inside the block.
///
/// Blocks are `side × side` cells (`side = 2^shift`) and are numbered row by
/// row from the bounding box's lower-left corner. Inside a block, cells are
/// ranked row by row too, so one row of cells is one contiguous rank range.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct BlockGrid {
    origin: [i32; 2],
    shift: u32,
    blocks_x: usize,
    blocks_y: usize,
}

impl BlockGrid {
    /// Cover cells `min_cell..=max_cell`. The block side starts at
    /// `2^shift` and doubles until at most `max_blocks` blocks are needed.
    pub fn fit(min_cell: [i32; 2], max_cell: [i32; 2], shift: u32, max_blocks: usize) -> Self {
        let span = |axis: usize| (i64::from(max_cell[axis]) - i64::from(min_cell[axis]) + 1) as u64;
        let mut shift = shift;
        loop {
            let side = 1u64 << shift;
            let (bx, by) = (span(0).div_ceil(side), span(1).div_ceil(side));
            if bx.saturating_mul(by) <= max_blocks as u64 || shift >= 31 {
                return Self {
                    origin: min_cell,
                    shift,
                    blocks_x: bx as usize,
                    blocks_y: by as usize,
                };
            }
            shift += 1;
        }
    }

    #[inline]
    pub fn side(&self) -> usize {
        1 << self.shift
    }

    #[inline]
    pub fn blocks_x(&self) -> usize {
        self.blocks_x
    }

    #[inline]
    pub fn blocks_y(&self) -> usize {
        self.blocks_y
    }

    #[inline]
    pub fn block_count(&self) -> usize {
        self.blocks_x * self.blocks_y
    }

    /// Cell coordinates relative to the grid origin (both ≥ 0 inside the box).
    #[inline]
    pub fn relative(&self, cell: [i32; 2]) -> [i64; 2] {
        [
            i64::from(cell[0]) - i64::from(self.origin[0]),
            i64::from(cell[1]) - i64::from(self.origin[1]),
        ]
    }

    #[inline]
    pub fn block_of(&self, cell: [i32; 2]) -> usize {
        let [rx, ry] = self.relative(cell);
        ((ry >> self.shift) as usize) * self.blocks_x + (rx >> self.shift) as usize
    }

    #[inline]
    pub fn rank_of(&self, cell: [i32; 2]) -> usize {
        let [rx, ry] = self.relative(cell);
        let mask = (1i64 << self.shift) - 1;
        (((ry & mask) << self.shift) | (rx & mask)) as usize
    }
}
