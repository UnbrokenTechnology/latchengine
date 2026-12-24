//! What a system may know about the tick besides the world state.

/// The tick being computed and the simulation's seed: the only values,
/// besides the state and the inputs, that a system may depend on. Random
/// numbers come from a declared
/// [`RandomStream`](super::RandomStream).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TickInfo {
    /// Number of the tick being computed (0 for the first tick).
    pub tick: u64,
    /// Seed of the simulation, saved in snapshots.
    pub seed: u64,
}
