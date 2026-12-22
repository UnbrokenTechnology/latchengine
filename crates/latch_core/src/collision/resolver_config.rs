//! Tuning of the region resolver.

/// EXPERIMENT: what the default solver's sweeps compute with. The state
/// they read and write is whole numbers either way (`float_kernel.rs`).
/// All servers of a world must use the same one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kernel {
    /// Whole numbers throughout (`fixed.rs`).
    Fixed,
    /// `f32` inside the sweeps.
    F32,
    /// `f64` inside the sweeps.
    F64,
}

impl Kernel {
    /// `Fixed`, unless the crate is built with the feature `float_inside`
    /// (`F64`) or `float_inside_f32` (`F32`).
    pub const DEFAULT: Self = if cfg!(feature = "float_inside_f32") {
        Self::F32
    } else if cfg!(feature = "float_inside") {
        Self::F64
    } else {
        Self::Fixed
    };
}

/// How the resolver partitions and how long it iterates.
#[derive(Clone, Copy, Debug)]
pub struct ResolverConfig {
    /// Gauss-Seidel sweeps over each region per tick; with `order_free`,
    /// passes over all grains. Use `RegionResolver::copy_distance` for
    /// border copies, since impact estimates need additional neighbours.
    pub iterations: usize,
    /// Maximum number of neighbour steps from a strike for the initial
    /// impact estimate. Zero disables the estimate. All servers must agree.
    pub impact_reach: usize,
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
    /// A grain moving more than this many cells (diameters) per tick on
    /// some axis is "fast": searched along its whole path and copied into
    /// every region its path crosses, instead of deepening every halo
    /// around it. Capped so slow contacts stay within adjacent blocks.
    pub fast_cells: u32,
    /// Locked sleeping (off by default): sleeping grains that touch form one
    /// body that falls together when it loses its support, instead of each
    /// grain waking and being solved. See `docs/locked-sleeping.md`.
    pub lock_sleeping: bool,
    /// Solve so that the result depends on neither the order of entities nor
    /// on which server holds them, so several servers can solve the same
    /// contacts and agree bit for bit (`docs/order-free-solver.md`). Needs a
    /// `Key` on every grain. Off: region-by-region sweeps.
    pub order_free: bool,
    /// EXPERIMENT: arithmetic of the default solver's sweeps. The
    /// order-free solver does not read it.
    pub kernel: Kernel,
}

impl Default for ResolverConfig {
    fn default() -> Self {
        Self {
            iterations: 10,
            impact_reach: 16,
            block_shift: 3,
            target_region_grains: 1_000,
            max_region_blocks: 4,
            writeback_tile_rows: 4_096,
            fast_cells: 2,
            lock_sleeping: false,
            order_free: false,
            kernel: Kernel::DEFAULT,
        }
    }
}
