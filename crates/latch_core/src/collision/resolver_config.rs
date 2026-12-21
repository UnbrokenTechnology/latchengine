//! Tuning of the region resolver.

/// Alternates for issue #63 (a slow push through a long row of light
/// spheres), each on its own switch so they can be measured alone and
/// together. All off: the solver as before. All servers must agree.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Alternates {
    /// A sleeping body takes its share of a push that is too slow to wake it
    /// as a strike, and passes it on. It wakes when what it gathered in the
    /// tick reaches this many units per tick; less is dropped. 0: a sleeper
    /// is a wall for such pushes and takes nothing.
    pub sleepers_pass: i32,
    /// A push too slow to wake a sleeper leaves the pushing body its
    /// momentum (its place is still held back), unless it is above the
    /// sleeper and rests on it. Off: the sleeper is a wall that takes it.
    pub sleepers_keep: bool,
    /// Which bodies keep the part of their velocity below one unit.
    pub remainder: Remainder,
    /// A body that ends a tick slower than this many units per tick on every
    /// axis stops: velocity and remainder are set to zero. 0: no cut-off.
    pub cut_off: i32,
    /// The cut-off also stops bodies that touched something in the tick.
    /// Off: only bodies that touched nothing.
    pub cut_off_in_contact: bool,
    /// The impact estimate stores what it solved and never rounds a group's
    /// velocities towards zero (the remainder holds the part below a unit).
    pub estimate_exact: bool,
    /// The impact estimate moves a struck group for the whole rest of the
    /// tick instead of at most half the contact margin: places follow the
    /// solved velocities, and the passes take out the overlap that makes.
    pub estimate_full_step: bool,
    /// The impact estimate also solves a struck group that holds no heavier
    /// body, so a push keeps travelling through a long row of equal bodies
    /// at `impact_reach` bodies a tick instead of one pair a pass. 1: every
    /// such group; 2: only where the striking body is the rear of a load
    /// that already moves together. The estimate then runs in every scene,
    /// also one of equal bodies. 0: off.
    pub estimate_follows: u8,
}

/// Which bodies keep the part of their velocity below one unit to the next tick.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Remainder {
    /// Every moving body.
    #[default]
    Always,
    /// Only a body that touched another in the tick; a free one rounds.
    InContact,
    /// None: every velocity is rounded to whole units each tick.
    Never,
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
    /// Experiments for issue #63, off by default.
    pub alternates: Alternates,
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
            alternates: Alternates::default(),
        }
    }
}
