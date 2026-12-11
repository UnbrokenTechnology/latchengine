//! Tuning of the region resolver.

/// How the resolver partitions and how long it iterates.
#[derive(Clone, Copy, Debug)]
pub struct ResolverConfig {
    /// Gauss-Seidel sweeps over each region per tick.
    pub iterations: usize,
    /// A block is `2^block_shift` cells along each axis (cells are one
    /// diameter wide). 3 gives 8³ = 512 cells, about 600 packed grains.
    pub block_shift: u32,
    /// Adjacent blocks in a row are merged until a region holds this many grains.
    pub target_region_grains: usize,
    /// Upper bound on blocks merged into one region, so sparse areas do not
    /// make a region's local cell table large.
    pub max_region_blocks: usize,
    /// Rows per write-back tile.
    pub writeback_tile_rows: usize,
}

impl Default for ResolverConfig {
    fn default() -> Self {
        Self {
            iterations: 10,
            block_shift: 3,
            target_region_grains: 1_000,
            max_region_blocks: 4,
            writeback_tile_rows: 4_096,
        }
    }
}
