//! What one resolver tick did.

use std::ops::AddAssign;

/// Counts from one tick, summed over archetypes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ResolverStats {
    pub grains: usize,
    pub regions: usize,
    /// Distinct overlapping pairs (centre distance ≤ diameter) in the snapshot.
    pub contacts: u64,
    /// Halo grains copied, summed over regions.
    pub halo_grains: usize,
    pub largest_region: usize,
}

impl AddAssign for ResolverStats {
    fn add_assign(&mut self, other: Self) {
        self.grains += other.grains;
        self.regions += other.regions;
        self.contacts += other.contacts;
        self.halo_grains += other.halo_grains;
        self.largest_region = self.largest_region.max(other.largest_region);
    }
}
