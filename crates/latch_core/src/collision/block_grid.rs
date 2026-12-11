//! Cubic blocks of grid cells covering the grains' bounding box.

/// Largest block side exponent: three ranks of this many bits fit in a u64.
const MAX_SHIFT: u32 = 21;

/// Maps an absolute grid cell to its block and to its rank inside the block.
///
/// Blocks are `side³` cells (`side = 2^shift`), numbered y-major (then z,
/// then x) from the bounding box's low corner. Inside a block cells are
/// ranked the same way, so one row of cells along x is one contiguous rank
/// range, and so is a whole x-z layer.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct BlockGrid {
    origin: [i32; 3],
    shift: u32,
    /// Blocks per axis (x, y, z).
    blocks: [usize; 3],
}

impl BlockGrid {
    /// Cover cells `min_cell..=max_cell`. The block side starts at
    /// `2^shift` and doubles until at most `max_blocks` blocks are needed,
    /// up to `2^MAX_SHIFT` (ranks must fit in 64 bits).
    pub fn fit(min_cell: [i32; 3], max_cell: [i32; 3], shift: u32, max_blocks: usize) -> Self {
        let span = |axis: usize| (i64::from(max_cell[axis]) - i64::from(min_cell[axis]) + 1) as u64;
        let mut shift = shift;
        loop {
            let side = 1u64 << shift;
            let blocks = [0, 1, 2].map(|a| span(a).div_ceil(side));
            let count = blocks[0].saturating_mul(blocks[1]).saturating_mul(blocks[2]);
            if count <= max_blocks as u64 || shift >= MAX_SHIFT {
                return Self { origin: min_cell, shift, blocks: blocks.map(|b| b as usize) };
            }
            shift += 1;
        }
    }

    #[inline]
    pub fn side(&self) -> usize {
        1 << self.shift
    }

    /// Blocks along each axis (x, y, z).
    #[inline]
    pub fn blocks(&self) -> [usize; 3] {
        self.blocks
    }

    #[inline]
    pub fn block_count(&self) -> usize {
        self.blocks[0] * self.blocks[1] * self.blocks[2]
    }

    /// Index of block `(bx, by, bz)`; the caller checks it is inside the grid.
    #[inline]
    pub fn block_index(&self, b: [usize; 3]) -> usize {
        (b[1] * self.blocks[2] + b[2]) * self.blocks[0] + b[0]
    }

    /// Cell coordinates relative to the grid origin (all ≥ 0 inside the box).
    #[inline]
    pub fn relative(&self, cell: [i32; 3]) -> [i64; 3] {
        [0, 1, 2].map(|a| i64::from(cell[a]) - i64::from(self.origin[a]))
    }

    /// Grid-relative coordinate of absolute cell `cell` on `axis`.
    #[inline]
    pub fn relative_axis(&self, cell: i64, axis: usize) -> i64 {
        cell - i64::from(self.origin[axis])
    }

    /// Grid-relative cell holding the point `pos` (any i64, so points
    /// beyond the i32 range around grains near its edge are fine).
    #[inline]
    pub fn relative_cell_of(&self, pos: [i64; 3], cell_size: i32) -> [i64; 3] {
        [0, 1, 2].map(|a| self.relative_axis(pos[a].div_euclid(i64::from(cell_size)), a))
    }

    #[inline]
    pub fn block_of(&self, cell: [i32; 3]) -> usize {
        let r = self.relative(cell);
        self.block_index(r.map(|v| (v >> self.shift) as usize))
    }

    #[inline]
    pub fn rank_of(&self, cell: [i32; 3]) -> usize {
        let r = self.relative(cell);
        let mask = (1i64 << self.shift) - 1;
        self.rank_in_block([r[0] & mask, r[1] & mask, r[2] & mask].map(|v| v as usize))
    }

    /// Rank of the cell at in-block coordinates `local` (each `< side`).
    #[inline]
    pub fn rank_in_block(&self, local: [usize; 3]) -> usize {
        (((local[1] << self.shift) | local[2]) << self.shift) | local[0]
    }
}
