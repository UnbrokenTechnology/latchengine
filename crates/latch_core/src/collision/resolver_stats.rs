//! What one resolver tick did.

use std::ops::AddAssign;

/// Counts from one tick, summed over archetypes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ResolverStats {
    pub grains: usize,
    pub regions: usize,
    /// Distinct pairs whose paths come within diameter + margin this tick.
    pub contacts: u64,
    /// Halo grains copied, summed over regions.
    pub halo_grains: usize,
    pub largest_region: usize,
    /// Grains moving faster than the fast threshold.
    pub fast_grains: usize,
    /// Grains asleep this tick (after this tick's wake-ups).
    pub asleep: usize,
    /// Sleeping grains woken at the start of this tick, including those
    /// resting on them.
    pub woken: usize,
}

impl AddAssign for ResolverStats {
    fn add_assign(&mut self, other: Self) {
        self.grains += other.grains;
        self.regions += other.regions;
        self.contacts += other.contacts;
        self.halo_grains += other.halo_grains;
        self.largest_region = self.largest_region.max(other.largest_region);
        self.fast_grains += other.fast_grains;
        self.asleep += other.asleep;
        self.woken += other.woken;
    }
}
