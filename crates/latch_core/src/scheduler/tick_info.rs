//! What a system may know about the tick besides the world state.

use super::key::{mix, Key};

/// The tick being computed and the simulation's seed: the only values,
/// besides the state and the inputs, that a system may depend on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TickInfo {
    /// Number of the tick being computed (0 for the first tick).
    pub tick: u64,
    /// Seed of the simulation, saved in snapshots.
    pub seed: u64,
}

impl TickInfo {
    /// A pseudo-random number for `key` in this tick. `salt` tells apart
    /// several draws for one entity. Depends only on (seed, tick, key,
    /// salt), so it is the same on any thread, server or replay.
    #[inline]
    pub fn random(&self, key: Key, salt: u64) -> u64 {
        let h = mix(self.seed ^ mix(self.tick));
        mix(h ^ mix(key.0 ^ mix(salt)))
    }
}
