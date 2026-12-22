//! What a system may know about the tick besides the world state.

use super::key::{mix, Key};
use crate::math::Rng;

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

    /// As many random numbers as `key` needs in this tick, the same ones on
    /// any thread, server or replay. Two systems that both ask get the same
    /// numbers: the second can use [`random`](Self::random) as a seed.
    #[inline]
    pub fn rng(&self, key: Key) -> Rng {
        Rng::new(self.random(key, 0x6C61_7463_682E_726E))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_depend_on_seed_tick_and_key_only() {
        let info = TickInfo { tick: 7, seed: 9 };
        let draw = |info: TickInfo, key| {
            let mut rng = info.rng(Key(key));
            [rng.next_u64(), rng.next_u64(), rng.next_u64()]
        };
        let first = draw(info, 1);
        assert_eq!(first, draw(info, 1));
        let others = [
            draw(info, 2),
            draw(TickInfo { tick: 8, ..info }, 1),
            draw(TickInfo { seed: 8, ..info }, 1),
        ];
        for other in others {
            assert!(first.iter().all(|n| !other.contains(n)));
        }
    }
}
