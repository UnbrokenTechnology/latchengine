//! A group of sleeping grains that moves as one body.

/// Sleeping grains that touch each other (directly or through other
/// sleeping grains of the group) and share one velocity. Every member moves
/// by the same whole number of units each tick, so no distance inside ever
/// changes and nothing inside is solved. The cluster's state is stored only
/// in its grains (their velocity and rest counter): this is a description of
/// it, rebuilt from them, never the source of truth.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct LockedCluster {
    /// The smallest entity key in the cluster (`scheduler::Key` if the
    /// grains have one, else the entity id): its name on every machine.
    pub key: u64,
    /// Number of grains, which is also its mass (all grains weigh the same).
    pub grains: u32,
    /// The velocity all its grains share, in units per tick.
    pub velocity: [i16; 3],
}
